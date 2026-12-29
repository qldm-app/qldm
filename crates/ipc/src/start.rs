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
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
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
    std::fs::create_dir_all(&data_dir)?;
    let mut daemon = spawn(&data_dir)?;
    let began = Instant::now();
    loop {
        match connect(&data_dir, program) {
            Err(Error::Io(_)) if began.elapsed() < PATIENCE => {}
            result => return result,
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
    start_beside("qldmd.exe", &[], data_dir)
}

/// Starts a program from the application folder, detached from the calling process.
pub fn start_beside(name: &str, args: &[&str], folder: &Path) -> io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    };

    let program = std::env::current_exe()?.with_file_name(name);
    if !program.exists() {
        let missing = format!("{} is missing", program.display());
        return Err(io::Error::new(io::ErrorKind::NotFound, missing));
    }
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
