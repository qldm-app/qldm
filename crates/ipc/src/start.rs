//! Starts the daemon if it is not running.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::{Client, Error, data_dir, pipe_name};

fn connect(data_dir: &Path, program: &str) -> Result<Client, Error> {
    Client::connect(&pipe_name(data_dir)?, program, Duration::from_secs(5))
}

pub fn running(program: &str) -> Result<Option<Client>, Error> {
    let data_dir = data_dir()?;
    if !data_dir.exists() {
        return Ok(None);
    }
    match connect(&data_dir, program) {
        Ok(client) => Ok(Some(client)),
        // Linux keeps the socket of a daemon that was killed.
        Err(Error::Io(e)) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Marker file: the daemon was stopped by the user and must not be restarted automatically.
const ENDED: &str = "ended";

pub fn note_end(data_dir: &Path, ended: bool) {
    let note = data_dir.join(ENDED);
    let _ = if ended {
        std::fs::write(note, "")
    } else {
        std::fs::remove_file(note)
    };
}

pub fn was_ended() -> bool {
    data_dir().is_ok_and(|d| d.join(ENDED).exists())
}

pub fn started(program: &str) -> Result<Client, Error> {
    const PATIENCE: Duration = Duration::from_secs(20);
    if let Some(client) = running(program)? {
        return Ok(client);
    }
    let data_dir = data_dir()?;
    crate::make_data_dir(&data_dir)?;
    let mut daemon = spawn(&data_dir)?;
    let began = Instant::now();
    loop {
        match connect(&data_dir, program) {
            Err(Error::Io(_)) if began.elapsed() < PATIENCE => {}
            result => {
                // Linux keeps an entry for a program that has ended until its end is noticed.
                #[cfg(unix)]
                std::thread::spawn(move || daemon.wait());
                return result;
            }
        }
        if let Some(status) = daemon.try_wait()? {
            if status.code() != Some(4) {
                let log = data_dir.join("qldmd.log");
                return Err(io::Error::other(format!("the daemon could not start; see {}", log.display())).into());
            }
            std::thread::sleep(Duration::from_millis(200));
            if let Ok(client) = connect(&data_dir, program) {
                return Ok(client);
            }
            daemon = spawn(&data_dir)?;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn spawn(data_dir: &Path) -> io::Result<std::process::Child> {
    start_beside("qldmd", &[], data_dir)
}

/// Path of a program in the application folder.
pub fn beside(name: &str) -> io::Result<std::path::PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let program = std::env::current_exe()?.with_file_name(name);
    if program.exists() {
        return Ok(program);
    }
    let missing = format!("{} is missing", program.display());
    Err(io::Error::new(io::ErrorKind::NotFound, missing))
}

/// The AppImage that contains this program. Its other files are only there while it runs.
#[cfg(target_os = "linux")]
pub fn app_image() -> Option<std::path::PathBuf> {
    let (image, folder) = (std::env::var_os("APPIMAGE")?, std::env::var_os("APPDIR")?);
    // Programs started by another AppImage inherit its variables.
    let ours = std::env::current_exe().ok()?.starts_with(folder);
    let image = std::path::PathBuf::from(image);
    (ours && image.is_file()).then_some(image)
}

/// The application bundle (`QLDM.app`) that contains this program.
#[cfg(target_os = "macos")]
pub fn bundle() -> Option<std::path::PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = program.parent().filter(|p| p.ends_with("Contents/MacOS"))?;
    Some(folder.parent()?.parent()?.to_path_buf())
}

/// A folder that belongs to the application. A bundle keeps its files apart from its programs.
pub fn resource(name: &str) -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(bundle) = bundle() {
        return bundle.join("Contents/Resources").join(name);
    }
    std::env::current_exe().unwrap_or_default().with_file_name(name)
}

/// Starts a program from the application folder in a session of its own, so that it outlives the calling process.
#[cfg(unix)]
pub fn start_beside(name: &str, args: &[&str], folder: &Path) -> io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut command = Command::new(beside(name)?);
    command
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` may be called between fork and exec.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        })
    };
    command.spawn()
}

/// Starts a program from the application folder, detached from the calling process.
#[cfg(windows)]
pub fn start_beside(name: &str, args: &[&str], folder: &Path) -> io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    };

    let program = beside(name)?;
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: a handle that is missing or invalid makes the call fail, which does not matter here.
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
    let start = |flags| {
        Command::new(&program)
            .args(args)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | flags)
            .spawn()
    };
    const ACCESS_DENIED: i32 = 5;
    match start(CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ACCESS_DENIED) => start(0),
        result => result,
    }
}
