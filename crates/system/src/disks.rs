//! Free disk space.

use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub free: u64,
    pub total: u64,
}

pub fn room(path: &Path) -> Option<Room> {
    let there = path.ancestors().find(|p| p.is_dir())?;
    let wide: Vec<u16> = there.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0, 0);
    // SAFETY: zero-terminated text and two numbers to write to.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some(Room { free, total })
}

pub fn root(path: &Path) -> Option<PathBuf> {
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
        assert_eq!(root(Path::new(r"D:\a\b")), Some(PathBuf::from(r"D:\")));
        assert_eq!(
            root(Path::new(r"\\server\share\a")),
            Some(PathBuf::from(r"\\server\share\"))
        );
    }
}
