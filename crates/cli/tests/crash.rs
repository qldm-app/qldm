use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use testkit::{MB, Serve, Server, folder, noise, send_file};

#[test]
fn a_killed_download_goes_on_and_ends_with_the_right_file() {
    let body = Arc::new(noise(40 * MB, 21));
    let asked_for = Arc::new(AtomicU64::new(0));
    let rate = Arc::new(AtomicUsize::new(MB / 2));
    let (b, a, r) = (body.clone(), asked_for.clone(), rate.clone());
    let s = Server::start(move |asked, out| {
        if asked.headers.get("range").is_some_and(|r| r == "bytes=0-") {
            a.fetch_add(1, SeqCst);
        }
        send_file(
            asked,
            out,
            &b,
            Serve {
                etag: Some("\"v\""),
                rate: r.load(SeqCst),
                ..Default::default()
            },
        )
    });
    let dir = folder("crash", "killed");
    let get = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_qldm"));
        c.args(["get", &s.url("/big.bin"), "--quiet", "-x", "4", "-d"])
            .arg(&*dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    };
    let mut kept = 0;
    for round in 0..3 {
        let mut running = get().spawn().unwrap();
        let began = Instant::now();
        while journaled(&dir) <= kept {
            assert!(
                running.try_wait().unwrap().is_none(),
                "finished before it could be killed"
            );
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "round {round}: nothing new in the journal after {kept} bytes"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(round * 400));
        running.kill().unwrap();
        running.wait().unwrap();
        kept = journaled(&dir);
    }
    rate.store(0, SeqCst);
    let out = get().output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        std::fs::read(dir.join("big.bin")).unwrap() == *body,
        "the finished file is damaged"
    );
    assert_eq!(
        std::fs::read_dir(&*dir).unwrap().count(),
        1,
        "nothing is left beside it"
    );
    assert_eq!(asked_for.load(SeqCst), 4, "one look a run");
}

fn journaled(dir: &std::path::Path) -> u64 {
    qldm_engine::Saved::read(&dir.join("big.bin.qlpart.json")).map_or(0, |s| s.done())
}
