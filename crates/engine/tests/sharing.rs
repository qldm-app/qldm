use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_engine::{Download, Hosts, Ledger, Phase, Request, Saved, part_of, state_of};
use testkit::{MB, Serve, Server, folder, noise, send_busy, send_file};

fn done(d: &Download) -> PathBuf {
    match d.wait().phase {
        Phase::Done(p) => p,
        other => panic!("not finished: {other:?}"),
    }
}

#[test]
fn downloads_of_the_same_name_get_a_file_each() {
    let s = Server::start(|asked, out| {
        let seed = asked.path[1..asked.path.rfind('/').unwrap()].parse().unwrap();
        send_file(
            asked,
            out,
            &noise(2 * MB, seed),
            Serve {
                rate: 4 * MB,
                ..Default::default()
            },
        );
    });
    let dir = folder("sharing", "names");
    let all: Vec<_> = (1..=8)
        .map(|i| {
            Download::start(Request {
                url: s.url(&format!("/{i}/same.bin")),
                dir: dir.to_path_buf(),
                ..Default::default()
            })
        })
        .collect();
    for (i, d) in all.iter().enumerate() {
        assert!(
            std::fs::read(done(d)).unwrap() == noise(2 * MB, i as u32 + 1),
            "download {} got another one's file",
            i + 1
        );
    }
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 8);
}

#[test]
fn a_file_that_appears_meanwhile_is_not_replaced() {
    let s = Server::start(|asked, out| {
        send_file(
            asked,
            out,
            &noise(2 * MB, 1),
            Serve {
                rate: 2 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("sharing", "appears");
    let d = Download::start(Request {
        url: s.url("/a.bin"),
        dir: dir.to_path_buf(),
        connections: 1,
        ..Default::default()
    });
    while d.status().done == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(dir.join("a.bin"), "mine").unwrap();
    assert_eq!(done(&d), dir.join("a (2).bin"));
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"mine");
}

/// Whether the other side has not closed the connection
fn is_open(s: &TcpStream) -> bool {
    let _ = s.set_read_timeout(Some(Duration::from_millis(1)));
    let waits = |e: std::io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
    s.peek(&mut [0]).map_or_else(waits, |n| n > 0)
}

#[test]
fn the_limit_for_a_host_holds_and_everybody_gets_a_turn() {
    let most = Arc::new(AtomicUsize::new(0));
    let (all, m) = (Mutex::new(Vec::<TcpStream>::new()), most.clone());
    let body = noise(4 * MB, 3);
    let sent = body.clone();
    let s = Server::start(move |asked, out| {
        {
            // The server notices a closed connection only when it sends again, so ask each one.
            let mut all = all.lock().unwrap();
            all.retain(is_open);
            all.push(out.try_clone().unwrap());
            m.fetch_max(all.len(), SeqCst);
        }
        send_file(
            asked,
            out,
            &sent,
            Serve {
                rate: MB,
                ..Default::default()
            },
        );
    });
    let dir = folder("sharing", "hosts");
    let hosts = Hosts::new(4);
    let start = |i: usize| {
        let req = Request {
            url: s.url(&format!("/{i}.bin")),
            dir: dir.to_path_buf(),
            connections: 4,
            ..Default::default()
        };
        let d = Download::paused(req);
        d.share_hosts(hosts.clone());
        d.resume();
        d
    };
    let first = start(0);
    while first.status().connections < 4 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let rest: Vec<_> = (1..4).map(start).collect();
    // One after the other, the last one would wait for three seconds.
    let began = Instant::now();
    while rest.iter().any(|d| d.status().done == 0) {
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "a download waits though another has connections to spare"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    for d in rest.iter().chain([&first]) {
        assert!(std::fs::read(done(d)).unwrap() == body);
    }
    // A place may be free a moment before its connection is closed.
    assert!(
        most.load(SeqCst) <= 5,
        "{} connections at once with a limit of 4",
        most.load(SeqCst)
    );
}

#[test]
fn a_busy_server_is_given_the_time_it_asks_for() {
    let asked_at = Arc::new(Mutex::new(Vec::new()));
    let a = asked_at.clone();
    let s = Server::start(move |asked, out| {
        a.lock().unwrap().push(Instant::now());
        if asked.n == 0 {
            send_busy(out, 2)
        } else {
            send_file(asked, out, &noise(1000, 1), Serve::default())
        }
    });
    let dir = folder("sharing", "busy");
    done(&Download::start(Request {
        url: s.url("/a"),
        dir: dir.to_path_buf(),
        ..Default::default()
    }));
    let at = asked_at.lock().unwrap();
    assert!(at[1] - at[0] >= Duration::from_secs(2));
}

#[derive(Default)]
struct Notes {
    placed: Mutex<Vec<PathBuf>>,
    finished: Mutex<Vec<(PathBuf, u64)>>,
    refuse: AtomicBool,
}

impl Ledger for Notes {
    fn placed(&self, target: &Path) -> std::io::Result<()> {
        assert_eq!(std::fs::metadata(part_of(target)).unwrap().len(), 0);
        self.placed.lock().unwrap().push(target.into());
        Ok(())
    }
    fn finished(&self, file: &Path, size: u64) -> std::io::Result<()> {
        if self.refuse.load(SeqCst) {
            return Err(std::io::Error::other("the disk is full"));
        }
        self.finished.lock().unwrap().push((file.into(), size));
        Ok(())
    }
}

#[test]
fn a_finish_the_ledger_did_not_take_is_told_again_without_a_download() {
    let s = Server::start(|asked, out| send_file(asked, out, &noise(MB, 1), Serve::default()));
    let dir = folder("sharing", "ledger");
    let notes = Arc::new(Notes::default());
    notes.refuse.store(true, SeqCst);
    let req = Request {
        url: s.url("/a.bin"),
        dir: dir.to_path_buf(),
        ledger: Some(notes.clone()),
        ..Default::default()
    };
    let file = done(&Download::start(req.clone()));
    assert_eq!(*notes.placed.lock().unwrap(), std::slice::from_ref(&file));
    assert!(
        Saved::read(&state_of(&file)).unwrap().finished_as.is_some(),
        "kept, as the ledger does not know yet"
    );

    notes.refuse.store(false, SeqCst);
    let asked = s.asked();
    let again = Download::restore(&file, req).unwrap();
    assert_eq!(again.phase(), Phase::Done(file.clone()));
    assert_eq!(*notes.finished.lock().unwrap(), [(file.clone(), MB as u64)]);
    assert!(!state_of(&file).exists());
    assert_eq!(s.asked(), asked);
}

#[test]
fn a_complete_part_file_needs_no_server() {
    let s = Server::start(|asked, out| {
        send_file(
            asked,
            out,
            &noise(3 * MB, 1),
            Serve {
                rate: 2 * MB,
                ..Default::default()
            },
        )
    });
    let dir = folder("sharing", "complete");
    let req = Request {
        url: s.url("/a.bin"),
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    let d = Download::start(req.clone());
    while d.status().done == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    d.pause();
    d.wait();
    drop(s);
    let target = dir.join("a.bin");
    let mut saved = Saved::read(&state_of(&target)).unwrap();
    saved.pieces.iter_mut().for_each(|p| p.done = p.end - p.start);
    std::fs::write(part_of(&target), noise(3 * MB, 1)).unwrap();
    std::fs::write(state_of(&target), serde_json::to_vec(&saved).unwrap()).unwrap();
    let d = Download::restore(&target, req).unwrap();
    d.resume();
    assert!(std::fs::read(done(&d)).unwrap() == noise(3 * MB, 1));
}
