//! Keeps a client connected to the daemon and delivers its changes.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use qldm_ipc::{Changes, Client, Error, Reply, Request};

pub struct Daemon {
    program: String,
    stopped: AtomicBool,
    pub quitting: AtomicBool,
    client: Mutex<Option<Client>>,
}

pub enum News {
    Changes(Changes),
    Stopped,
    Trouble(String),
}

/// What the client wants to be informed about.
pub struct Interest {
    pub progress: bool,
    pub wait_ms: u32,
    pub pause_ms: u64,
}

fn there(program: &str) -> Result<Client, Error> {
    let gone = || std::io::Error::from(std::io::ErrorKind::NotConnected).into();
    qldm_ipc::running(program)?.ok_or_else(gone)
}

impl Daemon {
    pub fn new(program: impl Into<String>) -> Daemon {
        Daemon {
            program: program.into(),
            stopped: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            client: Mutex::new(None),
        }
    }

    /// Starts the daemon if it is not running.
    pub fn call(&self, request: Request) -> Result<Reply, Error> {
        self.call_with(request, qldm_ipc::started)
    }

    /// For requests that the user did not cause: a daemon that was stopped stays so.
    pub fn call_if_running(&self, request: Request) -> Result<Reply, Error> {
        self.call_with(request, there)
    }

    fn call_with(&self, request: Request, connect: impl Fn(&str) -> Result<Client, Error>) -> Result<Reply, Error> {
        let mut client = self.client.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = client.as_mut()
            && c.call(Request::Status).is_err()
        {
            *client = None;
        }
        if client.is_none() {
            *client = Some(connect(&self.program)?);
            self.stopped.store(false, SeqCst);
        }
        let result = client.as_mut().expect("just made").call(request);
        if matches!(result, Err(Error::Io(_))) {
            *client = None;
        }
        result
    }

    /// Uses a connection of its own, for requests that take long.
    pub fn call_apart(&self, request: Request, start: bool) -> Result<Reply, Error> {
        let mut client = if start {
            qldm_ipc::started(&self.program)?
        } else {
            there(&self.program)?
        };
        self.stopped.store(false, SeqCst);
        client.call(request)
    }

    pub fn shut_down(&self) -> Result<(), Error> {
        self.stopped.store(true, SeqCst);
        let Some(mut client) = qldm_ipc::running(&self.program)? else {
            return Ok(());
        };
        client.call(Request::Shutdown)?;
        crate::shell::wait_for_end(client.daemon.pid, Duration::from_secs(20));
        Ok(())
    }

    pub fn follow(&self, interest: impl Fn() -> Interest, mut tell: impl FnMut(News) -> bool) {
        let mut wait = Duration::from_millis(500);
        while !self.quitting.load(SeqCst) {
            let connected = if self.stopped.load(SeqCst) {
                match qldm_ipc::running(&self.program) {
                    Ok(Some(client)) => Ok(client),
                    _ => {
                        if !tell(News::Stopped) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                }
            } else {
                qldm_ipc::started(&self.program)
            };
            let trouble = match connected {
                Ok(client) => {
                    self.stopped.store(false, SeqCst);
                    wait = Duration::from_millis(500);
                    match self.listen(client, &interest, &mut tell) {
                        Some(e) => e,
                        None => return,
                    }
                }
                Err(e) => e,
            };
            if self.quitting.load(SeqCst) {
                return;
            }
            if qldm_ipc::was_ended() {
                self.stopped.store(true, SeqCst);
            }
            if self.stopped.load(SeqCst) {
                continue;
            }
            if wait > Duration::from_secs(1) && !tell(News::Trouble(trouble.to_string())) {
                return;
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(10));
        }
    }

    fn listen(
        &self,
        mut client: Client,
        interest: impl Fn() -> Interest,
        tell: &mut impl FnMut(News) -> bool,
    ) -> Option<Error> {
        let mut since = 0;
        loop {
            let Interest {
                progress,
                wait_ms,
                pause_ms,
            } = interest();
            let request = Request::Changes {
                since,
                wait_ms,
                progress,
            };
            let changes = match client.call(request) {
                Ok(Reply::Changes(c)) => c,
                Ok(_) => return Some(std::io::Error::other("an unexpected answer").into()),
                Err(e) => return Some(e),
            };
            since = changes.revision;
            let (stopping, more) = (changes.stopping, changes.more);
            if stopping {
                self.stopped.store(true, SeqCst);
            }
            if !tell(News::Changes(changes)) {
                return None;
            }
            if stopping {
                crate::shell::wait_for_end(client.daemon.pid, Duration::from_secs(20));
                return Some(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
            }
            if !more {
                std::thread::sleep(Duration::from_millis(pause_ms));
            }
        }
    }
}
