//! Folders for unfinished downloads.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use qldm_engine::PART_EXT;
use qldm_ipc::{Leftover, NewDownload, Settings, WorkPlace};
use serde::{Deserialize, Serialize};

use crate::store::{Row, now};

const ABOUT: &str = "about.json";
const BESIDE: &str = ".qldm-work";

#[derive(Serialize, Deserialize)]
struct About {
    id: i64,
    list: PathBuf,
    since: i64,
    wanted: NewDownload,
}

pub fn make(settings: &Settings, data_dir: &Path, row: &Row) -> io::Result<PathBuf> {
    let goal = row.goal();
    let beside = || {
        let root = goal.join(BESIDE);
        fs::create_dir_all(&root)?;
        system::hide(&root);
        make_in(&root, data_dir, row)
    };
    match (settings.work, &settings.work_dir) {
        (WorkPlace::Destination, _) => beside(),
        (WorkPlace::OneFolder, Some(root)) => {
            let made = fs::create_dir_all(root).and_then(|()| make_in(root, data_dir, row));
            made.map_err(|e| io::Error::other(format!("the temporary folder cannot be used: {}: {e}", root.display())))
        }
        _ if same_drive(goal, data_dir) => make_in(&usual(data_dir), data_dir, row),
        _ => match system::own_folder_on_drive_of(goal).and_then(|root| make_in(&root, data_dir, row)) {
            Ok(made) => Ok(made),
            Err(_) => beside(),
        },
    }
}

fn usual(data_dir: &Path) -> PathBuf {
    data_dir.join("work")
}

fn make_in(root: &Path, data_dir: &Path, row: &Row) -> io::Result<PathBuf> {
    let names = (0..).map(|n| match n {
        0 => row.id.to_string(),
        n => format!("{}-{n}", row.id),
    });
    for name in names {
        let folder = root.join(name);
        fs::create_dir_all(root)?;
        match fs::create_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound && root.parent().is_some_and(Path::exists) => {
                fs::create_dir_all(&folder)?;
            }
            made => made?,
        }
        describe(&folder, data_dir, row)?;
        return Ok(folder);
    }
    unreachable!("there is always another number")
}

pub fn keep(folder: &Path, data_dir: &Path, row: &Row) -> io::Result<()> {
    if folder.join(ABOUT).is_file() {
        return Ok(());
    }
    fs::create_dir_all(folder)?;
    describe(folder, data_dir, row)
}

fn describe(folder: &Path, data_dir: &Path, row: &Row) -> io::Result<()> {
    let about = About {
        id: row.id,
        list: data_dir.to_path_buf(),
        since: now(),
        wanted: NewDownload {
            url: row.url.clone(),
            dir: Some(row.goal().to_path_buf()),
            name: row
                .to
                .as_ref()
                .and_then(|t| t.name.clone())
                .or_else(|| row.name.clone()),
            category: None,
            referer: row.referer.clone(),
            user_agent: row.user_agent.clone(),
            sha256: row.sha256.clone(),
            connections: row.connections,
            rate_limit: row.rate_limit,
            priority: row.priority,
            video: row.video.clone(),
            ..Default::default()
        },
    };
    fs::write(folder.join(ABOUT), serde_json::to_vec_pretty(&about)?)
}

/// Deletes the folder only if it was created by this program.
pub fn remove(folder: &Path) {
    if !folder.join(ABOUT).is_file() || system::is_link(folder) {
        return;
    }
    for _ in 0..10 {
        match fs::remove_dir_all(folder) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(100)),
            _ => break,
        }
    }
    let root = folder.parent().unwrap_or(Path::new(""));
    if root
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(".qldm-"))
    {
        let _ = fs::remove_dir(root);
    }
}

/// Folders that belong to `data_dir` but not to any download in `known`.
pub fn leftovers(settings: &Settings, data_dir: &Path, known: &[PathBuf]) -> Vec<Leftover> {
    let goals = settings
        .download_dir
        .iter()
        .chain(settings.categories.iter().map(|c| &c.dir));
    let mut roots: Vec<PathBuf> = goals.map(|d| d.join(BESIDE)).collect();
    if let Ok(dir) = qldm_ipc::downloads_folder() {
        roots.push(dir.join(BESIDE));
    }
    roots.push(usual(data_dir));
    roots.extend(settings.work_dir.clone());
    roots.extend(system::own_folders());
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let known: Vec<String> = known.iter().map(|p| key(p)).collect();
    let mut all = Vec::new();
    for entry in roots.iter().filter_map(|r| fs::read_dir(r).ok()).flatten().flatten() {
        let folder = entry.path();
        if known.contains(&key(&folder)) || system::is_link(&folder) {
            continue;
        }
        let Some(about) = read(&folder).filter(|a| key(&a.list) == key(data_dir)) else {
            continue;
        };
        let name = target_in(&folder).and_then(|t| Some(t.file_name()?.to_string_lossy().into_owned()));
        all.push(Leftover {
            size: size_of(&folder),
            since: about.since,
            name: name.or(about.wanted.name).unwrap_or_default(),
            folder,
        });
    }
    all.sort_by(|a, b| a.folder.cmp(&b.folder));
    all.dedup_by(|a, b| a.folder == b.folder);
    all
}

fn read(folder: &Path) -> Option<About> {
    serde_json::from_slice(&fs::read(folder.join(ABOUT)).ok()?).ok()
}

/// Deletes empty folders that remain after a crash.
pub fn sweep(data_dir: &Path, known: &[PathBuf]) {
    let ours = usual(data_dir);
    let shared = system::own_folders()
        .into_iter()
        .map(|r| (r, Duration::from_secs(3600)));
    for (root, age) in shared.chain([(ours, Duration::ZERO)]) {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let (folder, name) = (entry.path(), entry.file_name());
            let made_here = |n: &str| n.starts_with(|c: char| c.is_ascii_digit()) && !n.contains(['.', ' ']);
            let old = entry.metadata().and_then(|m| m.modified()).ok();
            let old = old.is_some_and(|m| m.elapsed().unwrap_or_default() >= age);
            if !old || known.contains(&folder) || system::is_link(&folder) || !name.to_str().is_some_and(made_here) {
                continue;
            }
            let about = folder.join(ABOUT);
            let only = |mut all: fs::ReadDir| all.all(|e| e.is_ok_and(|e| e.path() == about));
            if read(&folder).is_none() && fs::read_dir(&folder).is_ok_and(only) {
                let _ = fs::remove_file(&about);
                let _ = fs::remove_dir(&folder);
            }
        }
    }
}

pub fn adopt(folder: &Path) -> Option<(NewDownload, Option<PathBuf>)> {
    Some((read(folder)?.wanted, target_in(folder)))
}

fn target_in(folder: &Path) -> Option<PathBuf> {
    let part = |p: &PathBuf| p.extension().is_some_and(|e| e == PART_EXT);
    let part = fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).find(part)?;
    Some(part.with_extension(""))
}

fn size_of(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter_map(|e| Some((e.path(), fs::metadata(e.path()).ok()?)))
        .map(|(path, m)| match m.is_dir() {
            true => size_of(&path),
            false if path.file_name().is_some_and(|n| n == ABOUT) => 0,
            false => m.len(),
        })
        .sum()
}

pub fn same_drive(a: &Path, b: &Path) -> bool {
    match (system::drive_of(a), system::drive_of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn nearest_that_exists(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.exists())
}

pub use system::take_permissions_of_folder;

#[cfg(windows)]
mod system {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, ACL_REVISION, DACL_SECURITY_INFORMATION, InitializeAcl, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetLogicalDrives,
        GetVolumePathNameW, SetFileAttributesW,
    };

    const FIXED: u32 = 3;

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    pub fn hide(folder: &Path) {
        // SAFETY: a zero-terminated path.
        unsafe { SetFileAttributesW(wide(folder).as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
    }

    pub fn is_link(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }

    pub fn drive_of(path: &Path) -> Option<String> {
        let path = super::nearest_that_exists(path)?.canonicalize().ok()?;
        let path = wide(path);
        let mut root = vec![0u16; path.len() + 2];
        // SAFETY: the path is zero-terminated, and the length of the buffer is passed on.
        let ok = unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
        let len = root.iter().position(|c| *c == 0)?;
        let root = String::from_utf16_lossy(&root[..len]).to_lowercase();
        (ok != 0).then(|| root.trim_start_matches(r"\\?\").to_string())
    }

    fn own_name() -> io::Result<String> {
        let sid = qldm_ipc::pipe::user_sid()?;
        Ok(format!(".qldm-{}", sid.rsplit('-').next().unwrap_or_default()))
    }

    /// A hidden folder in the root of the drive, accessible only to the current user.
    pub fn own_folder_on_drive_of(path: &Path) -> io::Result<PathBuf> {
        let root = drive_of(path).ok_or(io::ErrorKind::NotFound)?;
        // SAFETY: zero-terminated text.
        if unsafe { GetDriveTypeW(wide(&root).as_ptr()) } != FIXED {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let folder = Path::new(&root).join(own_name()?);
        let sid = qldm_ipc::pipe::user_sid()?;
        if !folder.exists() {
            let list = wide(format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
            let mut access = null_mut();
            // SAFETY: zero-terminated texts; the descriptor is freed after its only use.
            unsafe {
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    list.as_ptr(),
                    SDDL_REVISION_1,
                    &mut access,
                    null_mut(),
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                let attributes = SECURITY_ATTRIBUTES {
                    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: access,
                    bInheritHandle: 0,
                };
                let made = CreateDirectoryW(wide(&folder).as_ptr(), &attributes);
                let error = io::Error::last_os_error();
                LocalFree(access);
                if made == 0 && error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
            hide(&folder);
        }
        if is_link(&folder) || owner_of(&folder)? != sid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(folder)
    }

    fn owner_of(path: &Path) -> io::Result<String> {
        let (mut owner, mut access) = (null_mut(), null_mut());
        // SAFETY: the owner points into the descriptor, which is freed at the end together with the text.
        unsafe {
            let error = GetNamedSecurityInfoW(
                wide(path).as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut access,
            );
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            let mut text = null_mut();
            let ok = ConvertSidToStringSidW(owner, &mut text);
            let sid = (ok != 0).then(|| {
                let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
                LocalFree(text.cast());
                sid
            });
            LocalFree(access);
            sid.ok_or_else(|| io::ErrorKind::InvalidData.into())
        }
    }

    pub fn own_folders() -> Vec<PathBuf> {
        let Ok(name) = own_name() else { return Vec::new() };
        // SAFETY: asks for a number.
        let drives = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| drives & (1 << i) != 0)
            .map(|i| format!("{}:\\", char::from(b'a' + i)))
            // SAFETY: zero-terminated text. (Asking a drive that is not ready can take long: only fixed ones.)
            .filter(|root| unsafe { GetDriveTypeW(wide(root).as_ptr()) } == FIXED)
            .map(|root| Path::new(&root).join(&name))
            .filter(|p| p.is_dir())
            .collect()
    }

    /// A moved file keeps its old permissions. Applies those of the destination folder.
    pub fn take_permissions_of_folder(file: &Path) -> io::Result<()> {
        let file = wide(file.canonicalize()?);
        let mut empty = ACL::default();
        // SAFETY: `empty` is a list without entries and as large as is said; Windows adds the inherited ones to the file.
        let error = unsafe {
            if InitializeAcl(&mut empty, size_of::<ACL>() as u32, ACL_REVISION) == 0 {
                return Err(io::Error::last_os_error());
            }
            SetNamedSecurityInfoW(
                file.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &empty,
                null(),
            )
        };
        match error {
            0 => Ok(()),
            e => Err(io::Error::from_raw_os_error(e as i32)),
        }
    }
}

#[cfg(unix)]
mod system {
    use std::io;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};

    /// Names that begin with a dot are hidden.
    pub fn hide(_: &Path) {}

    pub fn is_link(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
    }

    pub fn drive_of(path: &Path) -> Option<u64> {
        Some(super::nearest_that_exists(path)?.metadata().ok()?.dev())
    }

    fn user() -> u32 {
        // SAFETY: always succeeds.
        unsafe { libc::geteuid() }
    }

    fn own_name() -> String {
        format!(".qldm-{}", user())
    }

    /// Mount points of local drives. Network drives are left out, because they may not answer.
    #[cfg(target_os = "macos")]
    fn drives() -> Vec<PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        let mut all: Vec<libc::statfs> = Vec::new();
        // SAFETY: the first call only counts. The second one fills at most as many entries as there is room for, and
        // their names are zero-terminated.
        unsafe {
            let count = libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT).max(0) as usize + 8;
            all.reserve(count);
            let size = (count * size_of::<libc::statfs>()) as libc::c_int;
            let filled = libc::getfsstat(all.as_mut_ptr(), size, libc::MNT_NOWAIT);
            all.set_len(filled.max(0) as usize);
            let local = all.iter().filter(|d| d.f_flags & libc::MNT_LOCAL as u32 != 0);
            let name = |d: &libc::statfs| std::ffi::CStr::from_ptr(d.f_mntonname.as_ptr()).to_bytes().to_vec();
            local.map(|d| std::ffi::OsStr::from_bytes(&name(d)).into()).collect()
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn drives() -> Vec<PathBuf> {
        drives_in(&std::fs::read_to_string("/proc/self/mounts").unwrap_or_default())
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn drives_in(mounts: &str) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = mounts
            .lines()
            .filter(|l| l.starts_with("/dev/"))
            .filter_map(|l| l.split(' ').nth(1))
            .map(|p| {
                p.replace(r"\040", " ")
                    .replace(r"\011", "\t")
                    .replace(r"\134", r"\")
                    .into()
            })
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// A hidden folder in the root of the drive, accessible only to the current user. Works on drives where the user may
    /// create folders in the root, such as external ones.
    pub fn own_folder_on_drive_of(path: &Path) -> io::Result<PathBuf> {
        let path = super::nearest_that_exists(path)
            .ok_or(io::ErrorKind::NotFound)?
            .canonicalize()?;
        let root = drives()
            .into_iter()
            .filter(|d| path.starts_with(d))
            .max_by_key(|d| d.as_os_str().len());
        let folder = root.ok_or(io::ErrorKind::Unsupported)?.join(own_name());
        match std::fs::DirBuilder::new().mode(0o700).create(&folder) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let about = std::fs::symlink_metadata(&folder)?;
        if !about.is_dir() || about.uid() != user() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(folder)
    }

    pub fn own_folders() -> Vec<PathBuf> {
        let folders = drives().into_iter().map(|d| d.join(own_name()));
        folders
            .filter(|f| std::fs::symlink_metadata(f).is_ok_and(|m| m.is_dir() && m.uid() == user()))
            .collect()
    }

    pub fn take_permissions_of_folder(_: &Path) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_local_drives_are_used() {
        let mounts = "/dev/sda2 / ext4 rw 0 0\nproc /proc proc rw 0 0\n/dev/sdb1 /media/a/My\\040Drive exfat rw 0 0\n\
                      nas:/x /mnt/nas nfs4 rw 0 0\n";
        let expected: [PathBuf; 2] = ["/".into(), "/media/a/My Drive".into()];
        assert_eq!(system::drives_in(mounts), expected);
    }

    #[test]
    fn only_what_was_never_begun_is_swept_away() {
        let data = testkit::folder("daemon", "sweep");
        let work = usual(&data);
        let make = |name: &str, files: &[(&str, &str)]| {
            fs::create_dir_all(work.join(name)).unwrap();
            for (file, text) in files {
                fs::write(work.join(name).join(file), text).unwrap();
            }
        };
        make("1", &[]);
        make("2-1", &[(ABOUT, "")]);
        make("3", &[(ABOUT, "\0\0\0")]);
        make("4", &[]);
        make("5", &[("a.bin.qlpart", "x")]);
        make("6", &[(ABOUT, ""), ("a.bin.qlpart", "x")]);
        make("notes", &[]);
        make("2026 plans", &[]);
        let about = serde_json::json!({"id": 7, "list": &*data, "since": 0, "wanted": {"url": "https://a.org/x"}});
        make("7", &[(ABOUT, &about.to_string())]);
        sweep(&data, &[work.join("4")]);
        let left = fs::read_dir(&work)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap());
        let mut left: Vec<String> = left.collect();
        left.sort();
        assert_eq!(left, ["2026 plans", "4", "5", "6", "7", "notes"]);
    }
}
