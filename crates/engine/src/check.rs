//! Checksums and the Mark of the Web.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

pub fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub fn zone_text(url: &str, referer: Option<&str>) -> String {
    let mut s = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    let clean = |u: &str| {
        (!u.contains('@')
            || !u
                .split("//")
                .nth(1)
                .is_some_and(|rest| rest.split('/').next().is_some_and(|h| h.contains('@'))))
        .then(|| u.to_string())
    };
    if let Some(r) = referer.and_then(clean) {
        s.push_str(&format!("ReferrerUrl={r}\r\n"));
    }
    if let Some(h) = clean(url) {
        s.push_str(&format!("HostUrl={h}\r\n"));
    }
    s
}

/// Marks the file as downloaded from the internet, as browsers do, so that SmartScreen on Windows or
/// Gatekeeper on macOS checks it.
pub fn mark_of_the_web(path: &Path, url: &str, referer: Option<&str>) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, zone_text(url, referer));
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let _ = (url, referer);
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        // "Downloaded, not opened yet", the time, and the program
        let mark = format!("0081;{:08x};QLDM;", since.unwrap_or_default().as_secs());
        if let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) {
            let name = c"com.apple.quarantine";
            // SAFETY: the texts are zero-terminated, and `mark` has the size that is passed on.
            unsafe { libc::setxattr(path.as_ptr(), name.as_ptr(), mark.as_ptr().cast(), mark.len(), 0, 0) };
        }
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = (path, url, referer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_names_the_internet_zone_and_where_the_file_came_from() {
        let t = zone_text("https://example.com/a.zip", Some("https://example.com/page"));
        assert_eq!(
            t,
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.com/page\r\nHostUrl=https://example.com/a.zip\r\n"
        );
        let t = zone_text("https://user:pass@example.com/a.zip", None);
        assert_eq!(t, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }

    #[test]
    fn a_files_sha256() {
        let p = std::env::temp_dir().join(format!("hd-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_of(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(&p);
    }
}
