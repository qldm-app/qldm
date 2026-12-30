use std::collections::HashSet;
use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_engine::{
    Download, Hosts, Limit, Locate, Parts, PartsEnd, Phase, Progress, Request, Source, Unfound, fetch_parts, part_of,
    state_of,
};
use testkit::{Asked, MB, Serve, Server, folder, noise, send_file, send_plain, send_status};

struct Moving {
    base: String,
    number: AtomicUsize,
    asked: Mutex<Vec<bool>>,
    most_at_once: u64,
}

impl Moving {
    fn new(base: String, most_at_once: u64) -> Arc<Moving> {
        Arc::new(Moving {
            base,
            number: AtomicUsize::new(1),
            asked: Mutex::default(),
            most_at_once,
        })
    }
}

impl Locate for Moving {
    fn locate(&self, fresh: bool) -> Result<Source, Unfound> {
        self.asked.lock().unwrap().push(fresh);
        let n = self.number.fetch_add(usize::from(fresh), SeqCst) + usize::from(fresh);
        Ok(Source {
            url: format!("{}?link={n}", self.base),
            cookie: Some("pass=1".into()),
            headers: vec![("X-Player".into(), "yes".into()), ("Range".into(), "bytes=5-6".into())],
            most_at_once: self.most_at_once,
            ..Default::default()
        })
    }
}

fn link(asked: &Asked) -> usize {
    asked.path.rsplit("link=").next().unwrap().parse().unwrap()
}

#[test]
fn an_address_that_runs_out_is_looked_up_again_and_nothing_is_fetched_twice() {
    let dir = folder("video", "expires");
    let body = noise(12 * MB, 3);
    let (served, sent) = (body.clone(), Arc::new(AtomicUsize::new(0)));
    let count = sent.clone();
    let began = Instant::now();
    let s = Server::start(move |asked, out| {
        assert_eq!(asked.headers.get("cookie").map(String::as_str), Some("pass=1"));
        assert_eq!(asked.headers.get("x-player").map(String::as_str), Some("yes"));
        if link(asked) == 1 && began.elapsed() > Duration::from_millis(500) {
            return send_status(out, 403);
        }
        count.fetch_add(1, SeqCst);
        let how = Serve {
            headers: "",
            etag: Some("\"v\""),
            rate: 4 * MB,
            cut_after: (link(asked) == 1).then_some(MB),
        };
        send_file(asked, out, &served, how);
    });
    let moving = Moving::new(s.url("/v.mp4"), 0);
    let d = Download::start(Request {
        url: "https://page.example/watch#1".into(),
        dir: dir.to_path_buf(),
        name: Some("v.mp4".into()),
        connections: 2,
        locate: Some(moving.clone()),
        ..Default::default()
    });
    let end = d.wait();
    assert_eq!(end.phase, Phase::Done(dir.join("v.mp4")), "{end:?}");
    assert!(std::fs::read(dir.join("v.mp4")).unwrap() == body);
    let asked = moving.asked.lock().unwrap().clone();
    assert!(
        !asked[0] && asked[1..].iter().all(|fresh| *fresh) && asked.len() >= 2,
        "{asked:?}"
    );
}

#[test]
fn a_restart_goes_on_with_a_new_address() {
    let dir = folder("video", "restart");
    let body = noise(8 * MB, 4);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        send_file(
            asked,
            out,
            &served,
            Serve {
                etag: Some("\"v\""),
                rate: MB,
                ..Default::default()
            },
        );
    });
    let request = |base: &str| Request {
        url: "https://page.example/watch#1".into(),
        dir: dir.to_path_buf(),
        name: Some("v.mp4".into()),
        connections: 4,
        locate: Some(Moving::new(s.url(base), 0)),
        ..Default::default()
    };
    let d = Download::start(request("/old"));
    while d.status().done < 2 * MB as u64 {
        std::thread::sleep(Duration::from_millis(10));
    }
    d.pause();
    d.wait();
    let there = d.status().done;
    let journal = std::fs::read_to_string(state_of(&dir.join("v.mp4"))).unwrap();
    assert!(journal.contains("https://page.example/watch#1"), "{journal}");
    drop(d);
    let d = Download::restore(&dir.join("v.mp4"), request("/new")).unwrap();
    assert_eq!(d.status().done, there);
    d.resume();
    assert_eq!(d.wait().phase, Phase::Done(dir.join("v.mp4")));
    assert!(std::fs::read(dir.join("v.mp4")).unwrap() == body);
}

#[test]
fn no_request_is_longer_than_the_server_likes() {
    let dir = folder("video", "chunks");
    let body = noise(9 * MB + 77, 5);
    let (served, longest) = (body.clone(), Arc::new(AtomicUsize::new(0)));
    let seen = longest.clone();
    let s = Server::start(move |asked, out| {
        let (from, to) = asked.headers["range"]
            .strip_prefix("bytes=")
            .unwrap()
            .split_once('-')
            .unwrap();
        let len = to.parse::<usize>().expect("an end") + 1 - from.parse::<usize>().unwrap();
        seen.fetch_max(len, SeqCst);
        send_file(asked, out, &served, Serve::default());
    });
    for connections in [1, 0] {
        let name = format!("{connections}.mp4");
        let d = Download::start(Request {
            url: "https://page.example/watch#1".into(),
            dir: dir.to_path_buf(),
            name: Some(name.clone()),
            connections,
            locate: Some(Moving::new(s.url("/v"), MB as u64)),
            ..Default::default()
        });
        let end = d.wait();
        assert_eq!(end.phase, Phase::Done(dir.join(&name)), "{end:?}");
        assert!(std::fs::read(dir.join(&name)).unwrap() == body);
    }
    assert_eq!(longest.load(SeqCst), MB);
}

#[test]
fn a_pause_does_not_wait_for_the_look_up() {
    struct Slow;
    impl Locate for Slow {
        fn locate(&self, _: bool) -> Result<Source, Unfound> {
            std::thread::sleep(Duration::from_secs(8));
            Err(Unfound {
                why: "late".into(),
                may_pass: false,
            })
        }
    }
    let dir = folder("video", "slow");
    let d = Download::start(Request {
        url: "https://page.example/".into(),
        dir: dir.to_path_buf(),
        locate: Some(Arc::new(Slow)),
        ..Default::default()
    });
    std::thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    d.pause();
    assert_eq!(d.wait().phase, Phase::Paused);
    assert!(began.elapsed() < Duration::from_secs(1));
}

fn cut(count: usize) -> Vec<Vec<u8>> {
    (0..count).map(|i| noise(60_000 + i * 1777, i as u32 + 1)).collect()
}

fn playlist(parts: &[Vec<u8>], extra: &str) -> String {
    let list: String = (0..parts.len()).map(|i| format!("#EXTINF:2.0,\n{i}.ts\n")).collect();
    format!("#EXTM3U\n{extra}{list}#EXT-X-ENDLIST\n")
}

fn number(asked: &Asked) -> Option<usize> {
    asked.path.rsplit('/').next()?.split('.').next()?.parse().ok()
}

fn job(target: &Path, locate: Arc<dyn Locate>) -> Parts {
    Parts {
        target: target.to_path_buf(),
        locate,
        connections: 0,
        limit: Limit::new(0),
        global: Limit::new(0),
        hosts: Hosts::default(),
        section: None,
    }
}

fn run(job: &Parts) -> Result<u64, PartsEnd> {
    fetch_parts(job, &Arc::default(), &|| false)
}

fn serve(
    parts: &[Vec<u8>],
    extra: &str,
    first: impl Fn(&Asked, &mut TcpStream) -> bool + Send + Sync + 'static,
) -> Server {
    let (parts, list) = (parts.to_vec(), playlist(parts, extra));
    Server::start(move |asked, out| {
        if first(asked, out) {
            return;
        }
        match number(asked) {
            Some(i) => send_plain(out, &parts[i], 0),
            None => send_plain(out, list.as_bytes(), 0),
        }
    })
}

#[test]
fn parts_are_put_together_in_order_whatever_happens_to_them() {
    let dir = folder("video", "parts");
    let parts = cut(40);
    let once = Mutex::new(HashSet::new());
    let s = serve(&parts, "", move |asked, out| {
        let Some(i) = number(asked) else { return false };
        std::thread::sleep(Duration::from_millis((i as u64 * 37) % 50));
        if !once.lock().unwrap().insert(i) {
            return false;
        }
        match i % 9 {
            3 => {
                let _ = out.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 60000\r\nConnection: close\r\n\r\nshort");
            }
            5 => send_status(out, 500),
            _ => return false,
        }
        true
    });
    let target = dir.join("v.ts");
    let size = run(&job(&target, Moving::new(s.url("/list.m3u8"), 0))).unwrap();
    let all = parts.concat();
    assert_eq!(size, all.len() as u64);
    assert!(std::fs::read(&target).unwrap() == all);
    assert!(!part_of(&target).exists() && !state_of(&target).exists());
    let asked = s.asked();
    assert_eq!(run(&job(&target, Moving::new(s.url("/list.m3u8"), 0))).unwrap(), size);
    assert_eq!(s.asked(), asked);
}

fn stop_and_go_on(name: &str, change: impl FnOnce(&AtomicBool)) -> (Vec<u8>, Vec<u8>, Vec<usize>) {
    let dir = folder("video", name);
    let parts = cut(30);
    let (other, changed) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
    let (is_other, seen, replaced) = (other.clone(), changed.clone(), cut(31));
    let s = serve(&parts, "", move |asked, out| {
        let Some(i) = number(asked) else { return false };
        seen.lock().unwrap().push(i);
        std::thread::sleep(Duration::from_millis(40));
        if is_other.load(SeqCst) {
            let mut body = replaced[i].clone();
            body.reverse();
            send_plain(out, &body, 0);
            return true;
        }
        false
    });
    let target = dir.join("v.ts");
    let progress = Arc::new(Progress::default());
    let enough = || progress.done.load(SeqCst) > 1_000_000;
    let mut job = job(&target, Moving::new(s.url("/list.m3u8"), 0));
    job.connections = 3;
    assert_eq!(fetch_parts(&job, &progress, &enough), Err(PartsEnd::Stopped));
    assert!(state_of(&target).exists());
    std::thread::sleep(Duration::from_millis(200));
    changed.lock().unwrap().clear();
    change(&other);
    let old = parts.concat();
    run(&job).unwrap();
    let asked = changed.lock().unwrap().clone();
    (std::fs::read(&target).unwrap(), old, asked)
}

#[test]
fn a_pause_keeps_the_parts() {
    let (got, want, asked) = stop_and_go_on("pause", |_| {});
    assert!(got == want);
    assert!(!asked.contains(&3) && asked.len() < 25, "{asked:?}");
}

#[test]
fn another_version_on_the_server_is_noticed() {
    let (got, _, asked) = stop_and_go_on("version", |other| other.store(true, SeqCst));
    let want: Vec<u8> = cut(30).into_iter().flat_map(|mut p| (p.reverse(), p).1).collect();
    assert!(got == want, "nothing of the old one is in it");
    assert!(asked.contains(&0), "{asked:?}");
}

#[test]
fn refused_links_are_renewed_and_a_missing_part_ends_it() {
    let dir = folder("video", "refused");
    let parts = cut(20);
    let count = AtomicUsize::new(0);
    let body = parts.clone();
    let s = Server::start(move |asked, out| match number(asked) {
        None => {
            let list: String = (0..20)
                .map(|i| format!("#EXTINF:2,\n/{}/{i}.ts\n", link(asked)))
                .collect();
            send_plain(out, format!("#EXTM3U\n{list}#EXT-X-ENDLIST").as_bytes(), 0);
        }
        Some(_) if asked.path.starts_with("/1/") && count.fetch_add(1, SeqCst) > 6 => send_status(out, 403),
        Some(i) => send_plain(out, &body[i], 0),
    });
    let moving = Moving::new(s.url("/list"), 0);
    run(&job(&dir.join("v.ts"), moving.clone())).unwrap();
    assert!(std::fs::read(dir.join("v.ts")).unwrap() == parts.concat());
    assert_eq!(*moving.asked.lock().unwrap(), [false, true]);

    let s = serve(&parts, "", |asked, out| {
        let missing = number(asked) == Some(11);
        if missing {
            send_status(out, 404);
        }
        missing
    });
    let end = run(&job(&dir.join("w.ts"), Moving::new(s.url("/list"), 0))).unwrap_err();
    let PartsEnd::Failed { why, may_pass: false } = end else {
        panic!("{end:?}")
    };
    assert!(why.contains("404"), "{why}");
    assert!(!dir.join("w.ts").exists(), "an incomplete video is not given its name");
}

#[test]
fn encrypted_parts() {
    use aws_lc_rs::cipher::{AES_128, EncryptionContext, PaddedBlockEncryptingKey, UnboundCipherKey};
    let dir = folder("video", "encrypted");
    let parts = cut(5);
    let secret = [7u8; 16];
    let sealed: Vec<Vec<u8>> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let key = PaddedBlockEncryptingKey::cbc_pkcs7(UnboundCipherKey::new(&AES_128, &secret).unwrap()).unwrap();
            let mut bytes = p.clone();
            let iv = (i as u128 + 3).to_be_bytes();
            key.less_safe_encrypt(&mut bytes, EncryptionContext::Iv128((&iv).into()))
                .unwrap();
            bytes
        })
        .collect();
    let extra = "#EXT-X-MEDIA-SEQUENCE:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"secret\"\n";
    let s = serve(&sealed, extra, move |asked, out| {
        let key = asked.path == "/secret";
        if key {
            send_plain(out, &secret, 0);
        }
        key
    });
    let size = run(&job(&dir.join("v.ts"), Moving::new(s.url("/list"), 0))).unwrap();
    assert!(std::fs::read(dir.join("v.ts")).unwrap() == parts.concat());
    assert_eq!(size, parts.concat().len() as u64);
}

#[test]
fn the_speed_limit_and_the_places_for_connections_hold_for_parts() {
    let dir = folder("video", "limits");
    let parts: Vec<_> = (0..12).map(|i| noise(MB / 4, i)).collect();
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (n, m) = (now.clone(), most.clone());
    let served = parts.clone();
    let list = playlist(&parts, "");
    let s = Server::start(move |asked, out| match number(asked) {
        None => send_plain(out, list.as_bytes(), 0),
        Some(i) => {
            m.fetch_max(n.fetch_add(1, SeqCst) + 1, SeqCst);
            send_plain(out, &served[i], 4 * MB);
            n.fetch_sub(1, SeqCst);
        }
    });
    let mut job = job(&dir.join("v.ts"), Moving::new(s.url("/list"), 0));
    job.global = Limit::new(MB as u32);
    job.hosts = Hosts::new(2);
    let began = Instant::now();
    run(&job).unwrap();
    let took = began.elapsed().as_secs_f64();
    assert!((2.6..5.0).contains(&took), "3 MB at 1 MB/s took {took} s");
    assert!(most.load(SeqCst) <= 4, "{} at once", most.load(SeqCst));
}
