//! Moves finished files to their destination, also to another drive.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};

use qldm_engine::{faults, names, part_of, rename_patiently, state_of};
use qldm_ipc::Destination;

/// Applies the requested name, keeping the file extension.
pub fn name_for(file: &Path, asked: Option<&str>) -> String {
    let own = file.file_name().unwrap_or_default().to_string_lossy();
    let Some(asked) = asked.map(str::trim).filter(|n| !n.is_empty()) else {
        return own.into_owned();
    };
    if file.is_dir() {
        return names::safe(asked);
    }
    let ending = |n: &str| {
        Path::new(n)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
    };
    match file.extension() {
        Some(e) if ending(asked) != ending(&own) => names::safe(&format!("{asked}.{}", e.to_string_lossy())),
        _ => names::safe(asked),
    }
}

pub struct Moved {
    pub file: PathBuf,
    pub note: Option<&'static str>,
}

/// `intend` persists the new path before the file is moved. A nonzero `cut` cancels copying.
pub fn relocate(
    file: &Path,
    to: &Destination,
    intend: &dyn Fn(&Path) -> io::Result<()>,
    cut: &AtomicI32,
) -> io::Result<Moved> {
    let from = file.parent().unwrap_or(Path::new(""));
    let dir = to.dir.as_deref().unwrap_or(from);
    let name = name_for(file, to.name.as_deref());
    let there = |file: PathBuf| Moved { file, note: None };
    if !file.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the file no longer exists"));
    }
    std::fs::create_dir_all(dir)?;
    if dir.canonicalize()? == from.canonicalize()? && file.file_name().is_some_and(|n| n.to_string_lossy() == name) {
        return Ok(there(file.to_path_buf()));
    }
    for target in names::candidates(dir, &name) {
        let own = target.exists() && target.canonicalize()? == file.canonicalize()?;
        if !own && (target.exists() || part_of(&target).exists() || state_of(&target).exists()) {
            continue;
        }
        intend(&target)?;
        faults::at("moving");
        let moved = match rename_patiently(file, &target) {
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices && file.is_dir() => {
                Err(io::Error::other("a torrent folder cannot be moved to another drive"))
            }
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy(file, &target, cut),
            moved => moved.map(|()| None),
        };
        match moved {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            moved => {
                let note = moved?;
                faults::at("moved");
                return Ok(Moved { file: target, note });
            }
        }
    }
    unreachable!("there is always another number")
}

/// Copies to a part file, renames it when it is on disk, then deletes the original.
fn copy(file: &Path, target: &Path, cut: &AtomicI32) -> io::Result<Option<&'static str>> {
    let part = part_of(target);
    if let Err(e) = copy_file(file, &part, cut) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            let _ = std::fs::remove_file(&part);
        }
        return Err(e);
    }
    let copied = Ok(())
        .and_then(|()| std::fs::OpenOptions::new().write(true).open(&part)?.sync_all())
        .and_then(|()| {
            faults::at("copied");
            rename_patiently(&part, target)
        });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    faults::at("copy-named");
    Ok(forget(file))
}

fn forget(original: &Path) -> Option<&'static str> {
    let gone = std::fs::remove_file(original);
    gone.is_err().then_some("The original file could not be deleted.")
}

#[cfg(windows)]
fn copy_file(from: &Path, to: &Path, cut: &AtomicI32) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileExW};
    let to = to
        .parent()
        .unwrap_or(Path::new(""))
        .canonicalize()?
        .join(to.file_name().unwrap_or_default());
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(&from.canonicalize()?), wide(&to));
    // SAFETY: the paths are zero-terminated, and they and `cut`, which Windows only reads, outlive the call.
    let copied = unsafe {
        CopyFileExW(
            from.as_ptr(),
            to.as_ptr(),
            None,
            std::ptr::null(),
            cut.as_ptr(),
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    match copied {
        0 if cut.load(SeqCst) != 0 => Err(io::ErrorKind::Interrupted.into()),
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn copy_file(from: &Path, to: &Path, cut: &AtomicI32) -> io::Result<()> {
    use std::io::{Read, Write};
    let mut from = std::fs::File::open(from)?;
    let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let mut buffer = vec![0; 1 << 20];
    loop {
        if cut.load(SeqCst) != 0 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match from.read(&mut buffer)? {
            0 => break,
            n => to.write_all(&buffer[..n])?,
        }
    }
    // As on Windows, the copy keeps the time of the last change.
    to.set_modified(from.metadata()?.modified()?)
}

/// After a crash: checks whether the file reached `target`, and completes the move if so.
pub fn arrived(file: &Path, target: &Path, size: Option<u64>) -> Option<Moved> {
    if target.is_dir() && !file.exists() {
        return Some(Moved {
            file: target.to_path_buf(),
            note: None,
        });
    }
    let part = part_of(target);
    if file.is_file() && part.is_file() && !state_of(target).exists() {
        let _ = std::fs::remove_file(part);
    }
    let length = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len());
    let there = length(target)?;
    if size.is_some_and(|s| s != there) {
        return None;
    }
    let note = match length(file) {
        None => None,
        Some(_) if file.canonicalize().ok()? == target.canonicalize().ok()? => None,
        Some(l) if l == there && same(file, target).unwrap_or(false) => forget(file),
        Some(_) => return None,
    };
    Some(Moved {
        file: target.to_path_buf(),
        note,
    })
}

fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(b.read(&mut y)? == 0);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_keep_the_ending_of_the_file() {
        let n = |file: &str, asked: &str| name_for(Path::new(file), Some(asked));
        assert_eq!(n("a.mp4", "Lesson 1"), "Lesson 1.mp4");
        assert_eq!(n("a.mp4", "Lesson 1.MP4"), "Lesson 1.MP4");
        assert_eq!(n("a.mp4", "v1.5"), "v1.5.mp4");
        assert_eq!(n("a.mp4", "..\\..\\x"), ".._.._x.mp4");
        assert_eq!(n("README", "notes"), "notes");
        assert_eq!(name_for(Path::new("a.mp4"), None), "a.mp4");
        assert_eq!(n("a.mp4", "  "), "a.mp4");
    }

    #[test]
    fn a_file_is_moved_and_nothing_is_replaced() {
        let dir = testkit::folder("moving", "one");
        let file = dir.join("a.bin");
        std::fs::write(&file, "new").unwrap();
        let other = dir.join("deep").join("er");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("b.bin"), "old").unwrap();
        let to = Destination {
            dir: Some(other.clone()),
            name: Some("b".into()),
        };
        let none = AtomicI32::new(0);
        let at = relocate(&file, &to, &|_| Ok(()), &none).unwrap().file;
        assert_eq!(at, other.join("b (2).bin"));
        assert_eq!((std::fs::read(&at).unwrap(), file.exists()), (b"new".to_vec(), false));
        assert_eq!(std::fs::read(other.join("b.bin")).unwrap(), b"old");
        let same = Destination {
            dir: Some(other.join(".")),
            name: None,
        };
        assert_eq!(
            relocate(&at, &same, &|_| panic!("nothing to do"), &none).unwrap().file,
            at
        );
        let upper = Destination {
            dir: None,
            name: Some("B (2)".into()),
        };
        let at = relocate(&at, &upper, &|_| Ok(()), &none).unwrap().file;
        let names = std::fs::read_dir(&other).unwrap().map(|e| e.unwrap().file_name());
        assert!(names.into_iter().any(|n| n == "B (2).bin"));

        let far = other.join("c.bin");
        let stopped = copy(&at, &far, &AtomicI32::new(1)).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        assert!(at.exists() && !far.exists() && !part_of(&far).exists());
        assert_eq!(copy(&at, &far, &none).unwrap(), None);
        assert!(far.exists() && !at.exists() && !part_of(&far).exists());
    }

    #[test]
    fn after_a_crash_only_the_same_file_counts_as_arrived() {
        let dir = testkit::folder("moving", "crash");
        let (a, b) = (dir.join("a.bin"), dir.join("b.bin"));
        std::fs::write(&a, "one").unwrap();
        assert!(arrived(&a, &b, Some(3)).is_none());
        std::fs::write(&b, "two").unwrap();
        assert!(arrived(&a, &b, Some(3)).is_none() && a.exists());
        std::fs::write(&b, "one").unwrap();
        assert!(arrived(&a, &b, Some(3)).is_some_and(|m| m.file == b) && !a.exists());
        assert!(arrived(&a, &b, Some(3)).is_some());
        assert!(arrived(&a, &b, Some(4)).is_none());
    }
}
