//! Paths and names shared by the daemon and its clients.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("QLDM_DATA").filter(|d| !d.is_empty()) {
        return std::path::absolute(dir);
    }
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?;
        Ok(PathBuf::from(local).join("QLDM"))
    }
    #[cfg(target_os = "macos")]
    return Ok(home()?.join("Library/Application Support/QLDM"));
    #[cfg(target_os = "linux")]
    return Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("qldm"));
    #[cfg(target_os = "android")]
    Err(io::Error::other("QLDM_DATA is not set"))
}

/// Creates the data folder. On Linux and macOS other users must not read it, because it tells what was downloaded.
pub fn make_data_dir(dir: &std::path::Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let about = std::fs::metadata(dir)?.permissions();
        if about.mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700))?;
        }
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "android")))]
fn home() -> io::Result<PathBuf> {
    std::env::home_dir().ok_or_else(|| io::Error::other("HOME is not set"))
}

/// A folder of the XDG Base Directory Specification. Relative paths must be ignored.
#[cfg(target_os = "linux")]
pub fn xdg(variable: &str, usual: &str) -> io::Result<PathBuf> {
    match std::env::var_os(variable).map(PathBuf::from) {
        Some(folder) if folder.is_absolute() => Ok(folder),
        _ => Ok(home()?.join(usual)),
    }
}

#[cfg(windows)]
pub fn pipe_name(data_dir: &Path) -> io::Result<String> {
    let dir = data_dir.canonicalize()?.to_string_lossy().to_lowercase();
    let hash: String = Sha256::digest(dir.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!(r"\\.\pipe\qldm-{}-{hash}", crate::pipe::user_sid()?))
}

/// Path of the socket: in the folder of the login session, or in the data folder if there is none.
#[cfg(unix)]
pub fn pipe_name(data_dir: &Path) -> io::Result<String> {
    use std::os::unix::ffi::OsStrExt;
    let data_dir = data_dir.canonicalize()?;
    let hash: String = Sha256::digest(data_dir.as_os_str().as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // macOS allows 104 bytes for the path, and others are formed by adding to this one.
    #[cfg(target_os = "macos")]
    let session = (data_dir.as_os_str().len() > 80).then(std::env::temp_dir);
    #[cfg(not(target_os = "macos"))]
    let session = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let path = match session.filter(|d| d.is_absolute() && d.is_dir()) {
        Some(session) => session.join(format!("qldm-{hash}.sock")),
        None => data_dir.join("qldmd.sock"),
    };
    path.into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("the path of the socket is not valid text"))
}

/// The app names the public folder of the device.
#[cfg(target_os = "android")]
pub fn downloads_folder() -> io::Result<PathBuf> {
    let folder = std::env::var_os("QLDM_DOWNLOADS").ok_or_else(|| io::Error::other("QLDM_DOWNLOADS is not set"))?;
    Ok(folder.into())
}

#[cfg(target_os = "macos")]
pub fn downloads_folder() -> io::Result<PathBuf> {
    Ok(home()?.join("Downloads"))
}

/// Reads `user-dirs.dirs`, which xdg-user-dirs creates in the language of the user.
#[cfg(target_os = "linux")]
pub fn downloads_folder() -> io::Result<PathBuf> {
    let home = home()?;
    let named = std::fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config")?.join("user-dirs.dirs")).unwrap_or_default();
    Ok(named_folder(&named, "XDG_DOWNLOAD_DIR", &home).unwrap_or_else(|| home.join("Downloads")))
}

#[cfg(target_os = "linux")]
fn named_folder(text: &str, name: &str, home: &Path) -> Option<PathBuf> {
    let line = text
        .lines()
        .find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))?;
    let quoted = line.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut value = String::new();
    let mut letters = quoted.chars();
    while let Some(c) = letters.next() {
        value.push(if c == '\\' { letters.next()? } else { c });
    }
    let folder = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    // The home folder itself means that the folder is not used.
    (folder.is_absolute() && folder != home).then_some(folder)
}

#[cfg(windows)]
pub fn downloads_folder() -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    let mut path = std::ptr::null_mut();
    // SAFETY: on success the path is a zero-terminated string; it is freed in both cases, as documented.
    unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut path);
        let found = (result == 0).then(|| {
            let len = (0..).take_while(|&i| *path.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, len)).into()
        });
        CoTaskMemFree(path.cast());
        found.ok_or_else(|| io::Error::other("Windows does not say where the Downloads folder is"))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_downloads_folder_is_read_from_the_settings_of_the_desktop() {
        let home = Path::new("/home/a");
        let of = |text: &str| named_folder(text, "XDG_DOWNLOAD_DIR", home);
        let text =
            "# comment\nXDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"\nXDG_DOWNLOAD_DIR=\"$HOME/Meine \\\"Downloads\"\n";
        assert_eq!(of(text), Some("/home/a/Meine \"Downloads".into()));
        assert_eq!(of("XDG_DOWNLOAD_DIR=\"/data/in\""), Some("/data/in".into()));
        for unused in [
            "",
            "XDG_DOWNLOAD_DIR=\"$HOME/\"",
            "XDG_DOWNLOAD_DIR=\"in\"",
            "XDG_DOWNLOAD_DIR=x",
        ] {
            assert_eq!(of(unused), None, "{unused}");
        }
    }
}
