#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use qldm_torrent::{Info, Job, Options, Order, Share, Torrents};
use testkit::Folder;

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

/// A daemon that accepts other devices at this address of the computer
pub fn start_at(data: &Path, address: &str) -> Daemon {
    start_as(
        data,
        command(data, None, "")
            .env("QLDM_REMOTE_ADDRESS", address)
            .spawn()
            .unwrap(),
    )
}

fn spawn_for(data: &Path, fault: Option<&str>, peers: &str) -> Child {
    command(data, fault, peers).spawn().unwrap()
}

fn command(data: &Path, fault: Option<&str>, peers: &str) -> Command {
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
    c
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
    pub fn refuses(&mut self, request: Request) -> bool {
        self.client.call(request).is_err()
    }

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

/// A torrent that is shared on this computer
pub struct Giver {
    pub torrents: Arc<Torrents>,
    pub job: Job,
    pub info: Info,
    pub peers: String,
    /// The torrent file
    pub file: PathBuf,
}

pub fn link(info: &Info) -> String {
    format!("magnet:?xt=urn:btih:{}", info.hash)
}

/// Shares files, whose torrent is `bytes`.
pub fn give(dir: &Folder, all: &[(&[&str], &[u8])], bytes: Vec<u8>) -> Giver {
    let file = dir.join("given.torrent");
    std::fs::write(&file, &bytes).unwrap();
    let options = Options {
        listen: Some("127.0.0.1:0".parse().unwrap()),
        search: false,
        ..Default::default()
    };
    let torrents = Torrents::new(&dir.join("giver"), options);
    let info = torrents.remember(&bytes).unwrap();
    let root = dir.join("given");
    for (path, content) in all {
        let file = root.join(path.iter().collect::<PathBuf>());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    let share = Share { on: true, ratio: 0. };
    let order = Order {
        link: link(&info),
        chosen: None,
        dir: dir.to_path_buf(),
        name: None,
        ledger: None,
        share,
        given: 0,
        only_look: false,
    };
    let job = Job::finished(&root, order, &torrents).unwrap();
    job.share(share);
    let began = Instant::now();
    let address = loop {
        if let Some(a) = torrents.address() {
            break a;
        }
        assert!(began.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    };
    Giver {
        torrents,
        job,
        info,
        peers: address.to_string(),
        file,
    }
}
