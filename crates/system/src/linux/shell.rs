//! Opens files, moves them to the trash and manages the startup entry.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::image;

/// The name of the desktop entry, which also belongs to the windows and notifications.
pub const APP_ID: &str = "qldm";

/// Sends a request on the session bus.
async fn ask<B>(to: &str, path: &str, interface: &str, method: &str, body: &B) -> zbus::Result<zbus::Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let bus = zbus::Connection::session().await?;
    bus.call_method(Some(to), path, Some(interface), method, body).await
}

/// Starts a program that opens something, and reports an error only if it fails at once.
fn start(mut command: Command) -> io::Result<()> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn()?;
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(3) {
        if let Some(status) = child.try_wait()? {
            return match status.success() {
                true => Ok(()),
                false => Err(io::Error::other("No application is set for this file type.")),
            };
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn open(what: &OsStr) -> io::Result<()> {
    let mut command = image::command("xdg-open");
    command.arg(what);
    start(command)
}

/// Starts a program that keeps running, with a page to open.
pub fn run(program: &Path, page: Option<&str>) -> io::Result<()> {
    let mut child = image::command(&program.to_string_lossy())
        .args(page)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The address of a file.
pub fn address(file: &Path) -> String {
    let mut address = String::from("file://");
    for b in file.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => address.push(*b as char),
            b => address += &format!("%{b:02X}"),
        }
    }
    address
}

/// The path of a file from its address.
pub fn path_of(address: &str) -> Option<String> {
    let rest = address.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let (mut bytes, mut left) = (Vec::new(), path.as_bytes());
    while let [first, after @ ..] = left {
        let digits = after.get(..2).filter(|_| *first == b'%');
        let coded = digits.and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok());
        bytes.push(coded.unwrap_or(*first));
        left = if coded.is_some() { &after[2..] } else { after };
    }
    String::from_utf8(bytes).ok()
}

pub fn reveal(file: &Path) -> io::Result<()> {
    let folder = file.parent().unwrap_or(file);
    if !file.exists() {
        return open(folder.as_os_str());
    }
    let manager = "org.freedesktop.FileManager1";
    let body = (vec![address(file)], "");
    let shown = ask(manager, "/org/freedesktop/FileManager1", manager, "ShowItems", &body);
    match pollster::block_on(shown) {
        Ok(_) => Ok(()),
        // Not all file managers can select a file.
        Err(_) => open(folder.as_os_str()),
    }
}

/// Moves a file to the trash, as the Trash Specification of freedesktop.org describes.
pub fn recycle(file: &Path) -> io::Result<()> {
    let failed = |e: io::Error| io::Error::other(format!("{} could not be moved to the trash: {e}", file.display()));
    let file = std::path::absolute(file)?;
    let home = qldm_ipc::xdg("XDG_DATA_HOME", ".local/share")?.join("Trash");
    std::fs::create_dir_all(&home).map_err(failed)?;
    let device = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.dev());
    if device(&file).map_err(failed)? == device(&home).map_err(failed)? {
        return put(&file, &home, &file).map_err(failed);
    }
    let top = crate::disks::root(&file).ok_or_else(|| failed(io::Error::other("its drive is unknown")))?;
    // SAFETY: a plain question.
    let user = unsafe { libc::getuid() };
    let shared = top.join(".Trash");
    let is_safe = std::fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0);
    let trash = match is_safe {
        true => shared.join(user.to_string()),
        false => top.join(format!(".Trash-{user}")),
    };
    put(&file, &trash, file.strip_prefix(&top).unwrap_or(&file)).map_err(failed)
}

/// The description is created first: its name is then reserved for the file.
fn put(file: &Path, trash: &Path, known_as: &Path) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::DirBuilderExt;
    let (files, infos) = (trash.join("files"), trash.join("info"));
    for folder in [&files, &infos] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    let name = file.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let path = address(known_as).split_off("file://".len());
    let text = format!("[Trash Info]\nPath={path}\nDeletionDate={}\n", local_time()?);
    for number in 1..10_000 {
        let mut chosen = name.to_owned();
        if number > 1 {
            chosen.push(format!(".{number}"));
        }
        let mut info = chosen.clone();
        info.push(".trashinfo");
        let (info, target) = (infos.join(info), files.join(chosen));
        let mut made = match std::fs::File::create_new(&info) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            made => made?,
        };
        if std::fs::symlink_metadata(&target).is_ok() {
            let _ = std::fs::remove_file(&info);
            continue;
        }
        let moved = made
            .write_all(text.as_bytes())
            .and_then(|()| std::fs::rename(file, &target));
        if moved.is_err() {
            let _ = std::fs::remove_file(&info);
        }
        return moved;
    }
    Err(io::Error::other("the trash is full"))
}

fn local_time() -> io::Result<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = now.as_secs() as libc::time_t;
    let mut t = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both structures live as long as the call; the result is read only after success.
    let t = unsafe {
        if libc::localtime_r(&seconds, t.as_mut_ptr()).is_null() {
            return Err(io::Error::last_os_error());
        }
        t.assume_init()
    };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    ))
}

/// Waits for a process, also for one that has ended but was not collected by its parent.
pub fn wait_for_end(pid: u32, patience: Duration) {
    // SAFETY: the descriptor is checked and closed; the structure lives as long as the call.
    unsafe {
        let process = libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) as libc::c_int;
        if process >= 0 {
            let mut waiting = libc::pollfd {
                fd: process,
                events: libc::POLLIN,
                revents: 0,
            };
            libc::poll(&mut waiting, 1, patience.as_millis() as libc::c_int);
            libc::close(process);
        }
    }
}

/// Plays a WAV file, or the sound of the system.
pub fn play(file: Option<&Path>) {
    let own = file.map(Path::to_path_buf);
    std::thread::spawn(move || {
        let quiet = |command: &mut Command| {
            let command = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.status().is_ok_and(|s| s.success())
        };
        let played = |file: &Path| {
            let mut players = ["pw-play", "paplay", "aplay"].into_iter();
            players.any(|player| quiet(Command::new(player).arg(file)))
        };
        let _ = own.is_some_and(|file| played(&file))
            || quiet(Command::new("canberra-gtk-play").args(["-i", "complete"]))
            || played(Path::new("/usr/share/sounds/freedesktop/stereo/complete.oga"));
    });
}

/// Shows an error with a dialog program of the desktop, or else as a notification.
pub fn error_box(text: &str) {
    eprintln!("{text}");
    let shown = |command: &mut Command| command.stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok();
    let _ = shown(image::command("zenity").args(["--error", "--no-markup", "--title=QLDM", "--text", text]))
        || shown(image::command("kdialog").args(["--title", "QLDM", "--error", text]))
        || shown(image::command("notify-send").args(["-u", "critical", "-i", "dialog-error", "QLDM", text]));
}

pub fn take_identity() {}

/// Makes the application and its icon known to the desktop, unless a package has done so.
pub fn introduce(icon: &[u8]) -> io::Result<()> {
    image::unpack_extension()?;
    if is_packaged() {
        return Ok(());
    }
    let data = crate::links::usual()?;
    let file = Path::new(&data).join("icons/hicolor/256x256/apps/qldm.png");
    if !std::fs::read(&file).is_ok_and(|old| old == icon) {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
        std::fs::write(&file, icon)?;
    }
    crate::links::offer(&data, &image::desktop()?)
}

/// Whether a package of the distribution contains the desktop entry.
pub fn is_packaged() -> bool {
    let program = std::env::current_exe().unwrap_or_default();
    program.starts_with("/usr")
        || program.starts_with("/opt/qldm") && Path::new("/usr/share/applications/qldm.desktop").exists()
}

fn startup_entry() -> io::Result<PathBuf> {
    Ok(qldm_ipc::xdg("XDG_CONFIG_HOME", ".config")?
        .join("autostart")
        .join(crate::links::ENTRY))
}

pub fn starts_at_login() -> bool {
    let text = startup_entry().and_then(std::fs::read_to_string);
    let off = |line: &str| {
        let line = line.replace(' ', "").to_ascii_lowercase();
        line == "hidden=true" || line == "x-gnome-autostart-enabled=false"
    };
    let ours = image::desktop().map(|p| crate::links::command(&p, "--tray"));
    text.is_ok_and(|t| !t.lines().any(off) && ours.is_ok_and(|c| t.lines().any(|l| l == format!("Exec={c}"))))
}

pub fn start_at_login(on: bool) -> io::Result<()> {
    let file = startup_entry()?;
    if !on {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
    let command = crate::links::command(&image::desktop()?, "--tray");
    std::fs::write(
        file,
        format!("[Desktop Entry]\nType=Application\nName=QLDM\nExec={command}\nIcon=qldm\nTerminal=false\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trash_keeps_files_and_their_places() {
        let dir = std::env::temp_dir().join(format!("qldm-trash-{}", std::process::id()));
        let (from, trash) = (dir.join("a ü%"), dir.join("Trash"));
        std::fs::create_dir_all(&from).unwrap();
        let file = from.join("b.txt");
        for text in ["one", "two"] {
            std::fs::write(&file, text).unwrap();
            put(&file, &trash, &file).unwrap();
            assert!(!file.exists());
        }
        let read = |name: &str| std::fs::read_to_string(trash.join(name)).unwrap();
        assert_eq!(
            (read("files/b.txt"), read("files/b.txt.2")),
            ("one".into(), "two".into())
        );
        let info = read("info/b.txt.2.trashinfo");
        let lines: Vec<_> = info.lines().collect();
        assert_eq!(lines[0], "[Trash Info]");
        assert!(
            lines[1].starts_with("Path=/") && lines[1].ends_with("/a%20%C3%BC%25/b.txt"),
            "{info}"
        );
        assert!(
            lines[2].starts_with("DeletionDate=20") && lines[2].len() == 32,
            "{info}"
        );
        assert!(put(&dir.join("not there"), &trash, &dir).is_err());
        assert!(!trash.join("info/not there.trashinfo").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn addresses_and_paths() {
        let path = "/a b/ü%41.torrent";
        let there = address(Path::new(path));
        assert_eq!(there, "file:///a%20b/%C3%BC%2541.torrent");
        assert_eq!(path_of(&there).as_deref(), Some(path));
        assert_eq!(path_of("file://localhost/a%").as_deref(), Some("/a%"));
        assert_eq!(path_of("https://a/b"), None);
    }

    #[test]
    fn the_end_of_a_program_is_noticed() {
        let mut child = Command::new("sleep").arg("0.2").spawn().unwrap();
        let began = std::time::Instant::now();
        wait_for_end(child.id(), Duration::from_secs(20));
        assert!((0.1..10.0).contains(&began.elapsed().as_secs_f32()));
        child.wait().unwrap();
    }
}
