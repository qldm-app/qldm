//! Opens files, moves them to the trash and manages the start at login.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use objc2_core_foundation::{CFString, CFUserNotification};
use objc2_foundation::{NSFileManager, NSString, NSURL};

fn opened(command: &mut Command) -> io::Result<()> {
    let done = command.stdin(Stdio::null()).stdout(Stdio::null()).output()?;
    match done.status.success() {
        true => Ok(()),
        false => Err(io::Error::other("No application is set for this file type.")),
    }
}

pub fn open(what: &OsStr) -> io::Result<()> {
    opened(Command::new("/usr/bin/open").arg(what))
}

/// Starts an application, with a page to open.
pub fn run(application: &Path, page: Option<&str>) -> io::Result<()> {
    opened(Command::new("/usr/bin/open").arg("-a").arg(application).args(page))
}

/// The path of a file from its address.
pub fn path_of(address: &str) -> Option<String> {
    address.strip_prefix("file://")?;
    let url = NSURL::URLWithString(&NSString::from_str(address))?;
    Some(url.path()?.to_string())
}

pub fn reveal(file: &Path) -> io::Result<()> {
    if !file.exists() {
        return open(file.parent().unwrap_or(file).as_os_str());
    }
    opened(Command::new("/usr/bin/open").arg("-R").arg(file))
}

/// Moves a file to the trash.
pub fn recycle(file: &Path) -> io::Result<()> {
    let failed = |why: String| io::Error::other(format!("{} could not be moved to the trash: {why}", file.display()));
    let path = std::path::absolute(file)?;
    let path = path
        .to_str()
        .ok_or_else(|| failed("its name is not valid text".into()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| failed(e.localizedDescription().to_string()))
}

/// Waits for a process, also for one that has ended but was not collected by its parent.
pub fn wait_for_end(pid: u32, patience: Duration) {
    // SAFETY: the descriptor is checked and closed; the structures live as long as the calls.
    unsafe {
        let queue = libc::kqueue();
        if queue < 0 {
            return;
        }
        let end = libc::kevent {
            ident: pid as usize,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let patience = libc::timespec {
            tv_sec: patience.as_secs() as libc::time_t,
            tv_nsec: patience.subsec_nanos() as libc::c_long,
        };
        let mut happened = end;
        // Fails at once if there is no such process.
        libc::kevent(queue, &end, 1, &mut happened, 1, &patience);
        libc::close(queue);
    }
}

/// Plays a sound file, or a sound of the system.
pub fn play(file: Option<&Path>) {
    let own = file.map(Path::to_path_buf);
    std::thread::spawn(move || {
        let played = |file: &Path| {
            let mut command = Command::new("/usr/bin/afplay");
            let command = command.arg(file).stdin(Stdio::null()).stdout(Stdio::null());
            command.stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        };
        let _ = own.is_some_and(|file| played(&file)) || played(Path::new("/System/Library/Sounds/Glass.aiff"));
    });
}

/// Shows an error and waits until it is closed. Works on any thread.
pub fn error_box(text: &str) {
    eprintln!("{text}");
    let (title, text) = (CFString::from_static_str("QLDM"), CFString::from_str(text));
    // SAFETY: the texts live as long as the call, and no answer is asked for.
    unsafe {
        CFUserNotification::display_alert(
            0.0,
            0,
            None,
            None,
            None,
            Some(&title),
            Some(&text),
            None,
            None,
            None,
            std::ptr::null_mut(),
        )
    };
}

/// Whether the user allows transparency.
pub fn transparency() -> bool {
    !objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

pub fn take_identity() {}

/// The bundle tells macOS the name and the icon.
pub fn introduce(_: &[u8]) -> io::Result<()> {
    Ok(())
}

/// Whether the application was started from the disk image or from the folder with the downloads. macOS then runs a
/// copy at a path that changes with every start, so browsers could not find it.
pub fn is_out_of_place() -> bool {
    let bundle = qldm_ipc::bundle().unwrap_or_default();
    bundle.starts_with("/Volumes") || bundle.iter().any(|part| part == "AppTranslocation")
}

fn startup_entry() -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("HOME is not set"))?;
    let name = format!("{}.plist", crate::links::BUNDLE);
    Ok(home.join("Library/LaunchAgents").join(name))
}

fn startup_text() -> io::Result<String> {
    let program = qldm_ipc::beside("qldm-desktop")?;
    let program = program.to_string_lossy();
    let program = program.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let name = crate::links::BUNDLE;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{name}</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{name}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{program}</string>
		<string>--tray</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#
    ))
}

pub fn starts_at_login() -> bool {
    let there = startup_entry().and_then(std::fs::read_to_string);
    there.is_ok_and(|there| startup_text().is_ok_and(|text| text == there))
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
    std::fs::write(file, startup_text()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_goes_to_the_trash() {
        let file = std::env::temp_dir().join(format!("qldm trash ü {}.txt", std::process::id()));
        std::fs::write(&file, "a").unwrap();
        recycle(&file).unwrap();
        assert!(!file.exists());
        assert!(recycle(&file).is_err());
        let trashed = std::env::home_dir()
            .unwrap()
            .join(".Trash")
            .join(file.file_name().unwrap());
        let _ = std::fs::remove_file(trashed);
    }

    #[test]
    fn paths_of_addresses() {
        let path = path_of("file:///a%20b/%C3%BC%2541.torrent");
        assert_eq!(path.as_deref(), Some("/a b/ü%41.torrent"));
        assert_eq!(path_of("https://a/b"), None);
    }

    #[test]
    fn the_end_of_a_program_is_noticed() {
        let mut child = Command::new("sleep").arg("0.2").spawn().unwrap();
        let began = std::time::Instant::now();
        wait_for_end(child.id(), Duration::from_secs(20));
        assert!((0.1..10.0).contains(&began.elapsed().as_secs_f32()));
        wait_for_end(child.id(), Duration::from_secs(20));
        child.wait().unwrap();
        wait_for_end(child.id(), Duration::from_secs(20));
        assert!(began.elapsed().as_secs_f32() < 10.0);
    }
}
