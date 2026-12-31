//! Free disk space.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub free: u64,
    pub total: u64,
}

#[cfg(windows)]
pub fn room(path: &Path) -> Option<Room> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let there = path.ancestors().find(|p| p.is_dir())?;
    let wide: Vec<u16> = there.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0, 0);
    // SAFETY: zero-terminated text and two numbers to write to.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some(Room { free, total })
}

#[cfg(unix)]
pub fn room(path: &Path) -> Option<Room> {
    use std::os::unix::ffi::OsStrExt;
    let there = path.ancestors().find(|p| p.is_dir())?;
    let path = std::ffi::CString::new(there.as_os_str().as_bytes()).ok()?;
    let mut about = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path is zero-terminated; the structure is read only after success.
    let about = unsafe {
        if libc::statvfs(path.as_ptr(), about.as_mut_ptr()) != 0 {
            return None;
        }
        about.assume_init()
    };
    let block = about.f_frsize as u64;
    Some(Room {
        free: about.f_bavail as u64 * block,
        total: about.f_blocks as u64 * block,
    })
}

/// The top folder of the drive that contains this path.
#[cfg(unix)]
pub fn root(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let device = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
    let there = path.ancestors().filter(|p| p.is_absolute()).find(|p| p.exists())?;
    let on = device(there)?;
    let same = there.ancestors().take_while(|p| device(p) == Some(on));
    same.last().map(Path::to_owned)
}

/// The top folder of the drive that contains this path.
#[cfg(windows)]
pub fn root(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let mut root = prefix.as_os_str().to_owned();
    root.push("\\");
    Some(root.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_of_this_folder_has_room() {
        let here = std::env::current_dir().unwrap();
        let room = room(&here.join("not there").join("either")).unwrap();
        assert!(room.total > 0 && room.free <= room.total);
        assert_eq!(super::room(Path::new("relative and not there")), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_root_is_where_the_drive_begins() {
        #[cfg(target_os = "linux")]
        assert_eq!(root(Path::new("/proc/self/not there")), Some(PathBuf::from("/proc")));
        #[cfg(target_os = "macos")]
        assert_eq!(root(Path::new("/dev/not there")), Some(PathBuf::from("/dev")));
        assert_eq!(root(Path::new("/not there/either")), Some(PathBuf::from("/")));
        assert_eq!(root(Path::new("relative")), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_root_is_the_drive_or_the_share() {
        assert_eq!(root(Path::new(r"D:\a\b")), Some(PathBuf::from(r"D:\")));
        assert_eq!(
            root(Path::new(r"\\server\share\a")),
            Some(PathBuf::from(r"\\server\share\"))
        );
    }
}
