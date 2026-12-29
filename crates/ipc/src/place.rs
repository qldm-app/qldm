//! Paths and names shared by the daemon and its clients.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub fn data_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("QLDM_DATA").filter(|d| !d.is_empty()) {
        return std::path::absolute(dir);
    }
    let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?;
    Ok(PathBuf::from(local).join("QLDM"))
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
