use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use testkit::{Folder, MB, Serve, Server, folder, noise, send_file, send_status};

struct Installed {
    program: PathBuf,
    data: PathBuf,
    _dir: Folder,
}

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = self.command(&["daemon", "stop"]).output();
    }
}

fn daemon() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_qldm"))
        .with_file_name("examples")
        .join(exe("qldmd"));
    assert!(
        path.exists(),
        "{} is missing: run all tests of the package, or --examples too",
        path.display()
    );
    path
}

impl Installed {
    fn new(test: &str) -> Installed {
        let dir = folder("cli-queue", test);
        let program = dir.join(exe("qldm"));
        std::fs::copy(env!("CARGO_BIN_EXE_qldm"), &program).unwrap();
        std::fs::copy(daemon(), dir.join(exe("qldmd"))).unwrap();
        Installed {
            program,
            data: dir.join("data"),
            _dir: dir,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.program);
        c.args(args).env("QLDM_DATA", &self.data).stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn list(&self) -> Vec<serde_json::Value> {
        serde_json::from_str(&self.ok(&["queue", "list", "--json"])).unwrap()
    }

    fn until(&self, id: &str, state: &str) -> serde_json::Value {
        let began = Instant::now();
        loop {
            let all = self.list();
            let d = all.iter().find(|d| d["id"] == id.parse::<i64>().unwrap()).unwrap();
            if d["state"] == state {
                return d.clone();
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{d}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn a_download_is_handed_over_and_goes_on_without_the_program() {
    let body = noise(3 * MB, 5);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        if asked.headers.get("cookie").is_none_or(|c| c != "a=b") {
            return send_status(out, 403);
        }
        send_file(
            asked,
            out,
            &served,
            Serve {
                rate: MB,
                ..Default::default()
            },
        );
    });
    let qldm = Installed::new("whole");
    let dir = qldm.data.with_file_name("files");
    let cookie = qldm.data.with_file_name("cookie.txt");
    std::fs::write(&cookie, "a=b\r\n").unwrap();
    let text = |p: &Path| p.to_str().unwrap().to_string();

    assert_eq!(
        qldm.run(&["daemon", "status"]).status.code(),
        Some(3),
        "not running yet"
    );
    let args = [
        "queue",
        "add",
        &s.url("/x.bin"),
        "-d",
        &text(&dir),
        "--cookie-file",
        &text(&cookie),
        "-x",
        "2",
    ];
    let id = qldm.ok(&args).trim().to_string();
    assert!(qldm.ok(&["daemon", "status"]).starts_with("running"));

    qldm.ok(&["queue", "pause", &id]);
    assert!(qldm.ok(&["queue", "list"]).contains("paused"));
    qldm.ok(&["daemon", "stop"]);
    assert_eq!(qldm.run(&["daemon", "status"]).status.code(), Some(3));
    qldm.ok(&["queue", "resume", "--all"]);
    let d = qldm.until(&id, "done");
    assert!(std::fs::read(d["file"].as_str().unwrap()).unwrap() == body);

    qldm.ok(&["queue", "clear"]);
    assert!(qldm.list().is_empty());
}

#[test]
fn the_other_commands_reach_the_daemon() {
    let qldm = Installed::new("commands");
    let add = |priority: &str| {
        let args = [
            "queue",
            "add",
            "http://127.0.0.1:9/x",
            "-d",
            ".",
            "--paused",
            "--priority",
            priority,
        ];
        qldm.ok(&args).trim().to_string()
    };
    let (a, b, c) = std::thread::scope(|scope| {
        let all = [(); 3].map(|()| scope.spawn(|| add("0"))).map(|t| t.join().unwrap());
        all.into()
    });
    let order = || qldm.list().iter().map(|d| d["id"].to_string()).collect::<Vec<_>>();
    assert_eq!(order(), ["1", "2", "3"]);
    let mut ids = [a, b, c];
    ids.sort();
    assert_eq!(ids, ["1", "2", "3"]);
    assert!(Path::new(qldm.list()[0]["dir"].as_str().unwrap()).is_absolute());

    qldm.ok(&["queue", "move", "3", "first"]);
    qldm.ok(&["queue", "set", "2", "--priority", "-1", "--limit", "1M"]);
    assert_eq!(order(), ["3", "1", "2"]);
    assert_eq!(qldm.list()[2]["rate_limit"], 1024 * 1024);
    qldm.ok(&["queue", "remove", "1", "3"]);
    assert_eq!(order(), ["2"]);

    assert!(
        qldm.ok(&["queue", "settings", "max_active", "7"])
            .contains("\"max_active\": 7")
    );
    let wrong = qldm.run(&["queue", "settings", "max_active", "many"]);
    assert_eq!(wrong.status.code(), Some(1));
    let missing = qldm.run(&["queue", "pause", "99"]);
    assert!(String::from_utf8_lossy(&missing.stderr).contains("download 99 not found"));
    assert_eq!(qldm.run(&["queue", "pause"]).status.code(), Some(2), "which ones?");
}

#[test]
fn a_torrent_file_is_shown_and_added() {
    let s = Installed::new("torrent");
    let run = |args: &[&str]| s.command(args).env("QLDM_TORRENT_PEERS", "").output().unwrap();
    let (a, b) = (noise(3000, 1), noise(50_000, 2));
    let bytes = testkit::torrent("Two files", &[(&["a.bin"], &a), (&["sub", "b.bin"], &b)], 16384);
    let file = s.data.with_file_name("two.torrent");
    std::fs::write(&file, bytes).unwrap();
    let file = file.to_str().unwrap();
    let shown = run(&["torrent", "files", file]);
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(shown.starts_with("Two files (51.8 KiB)"), "{shown}");
    assert!(shown.contains("    1    48.8 KiB  sub"), "{shown}");
    let to = s.data.with_file_name("to");
    std::fs::create_dir(&to).unwrap();
    let to = to.to_str().unwrap();
    let added = run(&["queue", "add", file, "--files", "1", "--paused", "--dir", to]);
    assert_eq!(String::from_utf8_lossy(&added.stdout).trim(), "1");
    let of_list = String::from_utf8(run(&["torrent", "files", "1"]).stdout).unwrap();
    assert!(of_list.contains("a.bin  (skipped)"), "{of_list}");
    assert!(!run(&["torrent", "share", "1"]).status.success(), "it is not finished");
    assert!(!run(&["queue", "add", file]).status.success(), "it is there already");
    assert_eq!(s.list()[0]["title"], "Two files");
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}
