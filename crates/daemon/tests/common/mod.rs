#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use qldm_ipc::{Client, Download, Error, NewDownload, Reply, Request, State, pipe_name};

pub struct Daemon {
    pub process: Child,
    pub client: Client,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

pub fn spawn(data: &Path, fault: Option<&str>) -> Child {
    spawn_for(data, fault, "")
}

pub fn stand_in() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let name = format!("examples/daemon-stand-in{}", std::env::consts::EXE_SUFFIX);
    let mut around = test.ancestors().map(|a| a.join(&name));
    around
        .find(|p| p.exists())
        .expect("the stand-in is missing: run all tests of the package, or --examples too")
}

fn spawn_for(data: &Path, fault: Option<&str>, peers: &str) -> Child {
    let mut c = Command::new(env!("CARGO_BIN_EXE_qldmd"));
    c.env("QLDM_DATA", data)
        .env("QLDM_TORRENT_PEERS", peers)
        .env("QLDM_REMOTE_ADDRESS", "127.0.0.1")
        .env("QLDM_COMPONENTS", data.join("programs"))
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    match fault {
        Some(f) => c.env("QLDM_FAULT", f),
        None => c.env_remove("QLDM_FAULT"),
    };
    c.spawn().unwrap()
}

pub fn connect(data: &Path) -> Result<Client, Error> {
    Client::connect(&pipe_name(data)?, "test", Duration::from_secs(5))
}

pub fn start(data: &Path, fault: Option<&str>) -> Daemon {
    start_for(data, fault, "")
}

pub fn start_for(data: &Path, fault: Option<&str>, peers: &str) -> Daemon {
    start_as(data, spawn_for(data, fault, peers))
}

pub fn start_as(data: &Path, mut process: Child) -> Daemon {
    let began = Instant::now();
    loop {
        match connect(data) {
            Ok(client) if client.daemon.pid == process.id() => return Daemon { process, client },
            _ if began.elapsed() > Duration::from_secs(20) => panic!("the daemon does not answer"),
            _ => assert!(process.try_wait().unwrap().is_none(), "the daemon ended"),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Daemon {
    pub fn kill(mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }

    #[track_caller]
    pub fn call(&mut self, request: Request) -> Reply {
        self.client.call(request).unwrap()
    }

    #[track_caller]
    pub fn add(&mut self, url: String, dir: &Path) -> i64 {
        self.add_as(NewDownload {
            url,
            dir: Some(dir.into()),
            ..Default::default()
        })
    }

    #[track_caller]
    pub fn add_as(&mut self, new: NewDownload) -> i64 {
        let Reply::Download(d) = self.call(Request::Add(Box::new(new))) else {
            panic!()
        };
        d.id
    }

    #[track_caller]
    pub fn list(&mut self) -> Vec<Download> {
        let Reply::Downloads { total, items } = self.call(Request::List { offset: 0, limit: 500 }) else {
            panic!()
        };
        assert_eq!(total, items.len());
        items
    }

    #[track_caller]
    pub fn get(&mut self, id: i64) -> Download {
        let Reply::Download(d) = self.call(Request::Get { id }) else {
            panic!()
        };
        *d
    }

    #[track_caller]
    pub fn settings(&mut self, changes: serde_json::Value) {
        self.call(Request::ChangeSettings(changes.as_object().unwrap().clone()));
    }

    #[track_caller]
    pub fn until(&mut self, what: &str, reached: impl Fn(&[Download]) -> bool) -> Vec<Download> {
        let began = Instant::now();
        loop {
            let all = self.list();
            if reached(&all) {
                return all;
            }
            assert!(
                began.elapsed() < Duration::from_secs(40),
                "waited too long for: {what}\n{all:#?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub fn all_done(all: &[Download]) -> bool {
    all.iter().all(|d| d.state == State::Done)
}

pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    all.sort();
    all
}
