//! Entry point of `qldmd`.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use qldm_ipc::pipe::Listener;

use crate::{log::Log, queue::Queue, server};

const EXIT_RUNNING: u8 = 4;

fn lock(data_dir: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .share_mode(0)
        .open(data_dir.join("qldmd.lock"))
}

fn run() -> io::Result<ExitCode> {
    let data_dir = qldm_ipc::data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    const SHARING_VIOLATION: i32 = 32;
    let _lock = match lock(&data_dir) {
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
            eprintln!("qldmd: already running");
            return Ok(ExitCode::from(EXIT_RUNNING));
        }
        lock => lock?,
    };
    let queue = Arc::new(Queue::open(&data_dir)?);
    let listener = Listener::bind(&qldm_ipc::pipe_name(&data_dir)?)?;
    qldm_ipc::note_end(&data_dir, false);
    let served = queue.clone();
    std::thread::spawn(move || server::serve(listener, served));
    let stopped = queue.clone();
    let _ = ctrlc::set_handler(move || stopped.stop());
    queue.watch_releases();
    queue.run();
    Ok(ExitCode::SUCCESS)
}

pub fn main() -> ExitCode {
    if let Some(end) = qldm_video::mp3::main() {
        return end;
    }
    if std::env::args().nth(1).is_some() {
        eprintln!(
            "qldmd {}: the QLDM daemon. It takes no arguments; use `qldm queue`.",
            env!("CARGO_PKG_VERSION")
        );
        return ExitCode::from(2);
    }
    run().unwrap_or_else(|e| {
        eprintln!("qldmd: {e}");
        if let Ok(dir) = qldm_ipc::data_dir() {
            Log::new(&dir).write(format!("could not run: {e}"));
        }
        ExitCode::FAILURE
    })
}
