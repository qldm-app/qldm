//! Entry point of `qldmd`.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use qldm_ipc::pipe::Listener;

use crate::{log::Log, queue::Queue, server};

const EXIT_RUNNING: u8 = 4;

/// Held as long as the daemon runs. `None` if another one holds it.
fn lock(data_dir: &Path) -> io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARING_VIOLATION: i32 = 32;
        match options.share_mode(0).open(data_dir.join("qldmd.lock")) {
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => Ok(None),
            lock => lock.map(Some),
        }
    }
    #[cfg(unix)]
    {
        let file = options.open(data_dir.join("qldmd.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

/// The queue as a part of another program, which the Android app is.
pub struct Running {
    queue: Arc<Queue>,
    _lock: File,
}

impl Running {
    pub fn start(data_dir: &Path) -> io::Result<Running> {
        qldm_ipc::make_data_dir(data_dir)?;
        let lock = lock(data_dir)?.ok_or_else(|| io::Error::other("already running"))?;
        #[cfg(unix)]
        crate::secrets::load_key(data_dir)?;
        let queue = Arc::new(Queue::open(data_dir)?);
        queue.watch_releases();
        queue.watch_partners();
        queue.watch_feeds();
        let works = queue.clone();
        std::thread::spawn(move || {
            works.open_to_others();
            works.run();
        });
        Ok(Running { queue, _lock: lock })
    }

    /// Whether this device waits for invitations of other devices, for example while the app is visible.
    pub fn listen(&self, on: bool) {
        self.queue.partners().listen(on);
    }

    /// Lets this device help others over mobile data.
    pub fn offer_mobile(&self, way: Arc<dyn qldm_engine::Route>) {
        let _ = self.queue.mobile.set(way);
    }

    /// Lets all downloads wait while `on` is set.
    pub fn hold(&self, on: bool) {
        self.queue.hold(on);
    }

    /// Answers a request in the JSON format of the protocol.
    pub fn call(&self, request: &str) -> String {
        server::call(request, &self.queue)
    }
}

fn run() -> io::Result<ExitCode> {
    let data_dir = qldm_ipc::data_dir()?;
    qldm_ipc::make_data_dir(&data_dir)?;
    let Some(_lock) = lock(&data_dir)? else {
        eprintln!("qldmd: already running");
        return Ok(ExitCode::from(EXIT_RUNNING));
    };
    #[cfg(unix)]
    crate::secrets::load_key(&data_dir)?;
    let queue = Arc::new(Queue::open(&data_dir)?);
    let listener = Listener::bind(&qldm_ipc::pipe_name(&data_dir)?)?;
    qldm_ipc::note_end(&data_dir, false);
    let served = queue.clone();
    std::thread::spawn(move || server::serve(listener, served));
    let stopped = queue.clone();
    let _ = ctrlc::set_handler(move || stopped.stop());
    queue.watch_releases();
    queue.watch_partners();
    queue.watch_feeds();
    queue.open_to_others();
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
