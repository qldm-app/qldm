mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Daemon, all_done, connect, files, spawn, start};
use qldm_ipc::{Code, Error, NewDownload, Place, Reply, Request, State, Which};
use serde_json::json;
use testkit::{MB, Serve, Server, folder, noise, send_file, send_plain, send_status};

fn code_of(e: Error) -> Code {
    match e {
        Error::Refused(p) => p.code,
        Error::Io(e) => panic!("{e}"),
    }
}

fn one_file(len: usize, rate: Arc<AtomicUsize>) -> (Vec<u8>, Server) {
    let body = noise(len, 7);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"v\""),
            rate: rate.load(SeqCst),
            ..Default::default()
        };
        send_file(asked, out, &served, how);
    });
    (body, s)
}

#[test]
fn downloads_start_by_priority_then_position_and_never_too_many() {
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = order.clone();
    let body = noise(MB / 4, 1);
    let s = Server::start(move |asked, out| {
        let mut seen = seen.lock().unwrap();
        if !seen.contains(&asked.path) {
            seen.push(asked.path.clone());
        }
        drop(seen);
        send_file(
            asked,
            out,
            &body,
            Serve {
                rate: MB,
                ..Default::default()
            },
        );
    });
    let (data, dir) = (folder("queue", "order-data"), folder("queue", "order-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "max_active": 1, "connections": 1 }));
    let mut add = |name: &str, priority| {
        let url = s.url(&format!("/{name}"));
        d.add_as(NewDownload {
            url,
            dir: Some(dir.to_path_buf()),
            priority,
            paused: true,
            ..Default::default()
        })
    };
    let (_a, b, c, e, _f) = (add("a", 0), add("b", 0), add("c", 0), add("e", 5), add("f", -1));
    d.call(Request::Move {
        id: c,
        to: Place::First,
    });
    d.call(Request::Move { id: b, to: Place::Up });
    d.call(Request::Change {
        id: e,
        priority: Some(3),
        address: None,
        place: None,
        rate_limit: None,
    });
    d.kill();
    let mut d = start(&data, None);
    d.call(Request::Resume(Which::All));
    let began = Instant::now();
    while !all_done(&d.list()) {
        let running = d
            .list()
            .iter()
            .filter(|x| x.state == State::Running && !x.moving)
            .count();
        assert!(running <= 1, "{running} at once");
        assert!(began.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*order.lock().unwrap(), ["/e", "/c", "/b", "/a", "/f"]);
}

#[test]
fn a_paused_download_stays_paused_over_a_restart_and_keeps_its_bytes() {
    let rate = Arc::new(AtomicUsize::new(MB));
    let (body, s) = one_file(6 * MB, rate.clone());
    let (data, dir) = (folder("queue", "pause-data"), folder("queue", "pause-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "connections": 2 }));
    let id = d.add(s.url("/x.bin"), &dir);
    d.until("some bytes", |all| all[0].done > MB as u64);
    d.call(Request::Pause(Which::Ids(vec![id])));
    let paused = d.until("a standstill", |all| all[0].connections == 0 && all[0].speed == 0)[0].clone();
    assert_eq!(paused.state, State::Paused);
    std::thread::sleep(Duration::from_millis(300));

    d.call(Request::Shutdown);
    assert_eq!(d.process.wait().unwrap().code(), Some(0));
    let asked = s.asked();
    let mut d = start(&data, None);
    std::thread::sleep(Duration::from_millis(400));
    let again = d.get(id);
    assert_eq!((again.state, again.total), (State::Paused, Some(body.len() as u64)));
    assert!(
        again.done >= paused.done.saturating_sub(MB as u64 / 2) && again.done > 0,
        "{} of {}",
        again.done,
        paused.done
    );
    assert_eq!(s.asked(), asked, "a paused download asks for nothing");

    rate.store(0, SeqCst);
    for _ in 0..5 {
        d.call(Request::Resume(Which::Ids(vec![id])));
        d.call(Request::Pause(Which::All));
    }
    d.call(Request::Resume(Which::All));
    let all = d.until("the file", all_done);
    assert!(std::fs::read(all[0].file.as_ref().unwrap()).unwrap() == body);
    d.call(Request::Pause(Which::Ids(vec![id])));
    d.call(Request::Resume(Which::Ids(vec![id])));
    assert_eq!(d.get(id).state, State::Done);
}

#[test]
fn removing_deletes_what_is_unfinished_and_only_that() {
    let rate = Arc::new(AtomicUsize::new(0));
    let (_, s) = one_file(3 * MB, rate.clone());
    let (data, dir) = (folder("queue", "remove-data"), folder("queue", "remove-files"));
    let mut d = start(&data, None);
    let (a, b, c) = (
        d.add(s.url("/a.bin"), &dir),
        d.add(s.url("/b.bin"), &dir),
        d.add(s.url("/c.bin"), &dir),
    );
    d.until("all three", all_done);
    rate.store(MB / 4, SeqCst);
    let running = d.add(s.url("/d.bin"), &dir);
    d.until("some of d", |all| all.iter().any(|x| x.id == running && x.done > 0));
    assert_eq!(files(&dir).len(), 3, "nothing unfinished among the user's files");
    let work = d.get(running).work.unwrap();
    assert!(files(&work).len() >= 3, "{:?}", files(&work));

    let refused = d
        .client
        .call(Request::Remove {
            ids: vec![running, 999],
            delete_file: false,
        })
        .unwrap_err();
    assert_eq!(code_of(refused), Code::NotFound);
    assert_eq!(d.list().len(), 4, "all or none");

    d.call(Request::Remove {
        ids: vec![running, a],
        delete_file: false,
    });
    d.call(Request::Remove {
        ids: vec![b],
        delete_file: true,
    });
    let left = |dir: &std::path::Path| -> Vec<String> {
        files(dir)
            .iter()
            .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(left(&dir), ["a.bin", "c.bin"]);
    assert!(!work.exists());
    assert_eq!(d.list().iter().map(|x| x.id).collect::<Vec<_>>(), [c]);
    d.call(Request::ClearFinished);
    assert!(d.list().is_empty());
    assert_eq!(left(&dir), ["a.bin", "c.bin"]);
    d.kill();
    let mut d = start(&data, None);
    assert!(d.add(s.url("/e.bin"), &dir) > running);
}

#[test]
fn passing_failures_are_tried_again_and_others_wait_for_a_person() {
    let (cut, there) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
    let (c, t) = (cut.clone(), there.clone());
    let body = noise(MB, 3);
    let served = body.clone();
    let s = Server::start(move |asked, out| match asked.path.as_str() {
        "/flaky.bin" if c.fetch_add(1, SeqCst) < 6 => send_status(out, 500),
        "/gone.bin" if !t.load(SeqCst) => send_status(out, 404),
        "/gone.bin" => send_plain(out, &served, 0),
        _ => send_file(asked, out, &served, Serve::default()),
    });
    let (data, dir) = (folder("queue", "retry-data"), folder("queue", "retry-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "retry_wait": 0, "retries": 20 }));
    let flaky = d.add(s.url("/flaky.bin"), &dir);
    let gone = d.add(s.url("/gone.bin"), &dir);
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, "x").unwrap();
    let nowhere = d.add(s.url("/n.bin"), &blocked);

    d.until("the end of each", |all| {
        all.iter()
            .all(|x| x.state == if x.id == flaky { State::Done } else { State::Failed })
    });
    let log = std::fs::read_to_string(data.join("qldmd.log")).unwrap();
    assert_eq!(log.matches("retry in").count(), 1, "{log}");
    assert!(cut.load(SeqCst) > 6);
    d.kill();
    let mut d = start(&data, None);
    let failed = d.get(gone);
    assert_eq!(failed.state, State::Failed);
    assert!(failed.error.as_ref().unwrap().contains("404"), "{failed:?}");
    assert!(d.get(nowhere).error.unwrap().contains("blocked"));

    there.store(true, SeqCst);
    std::fs::remove_file(&blocked).unwrap();
    d.call(Request::Resume(Which::All));
    assert_eq!(d.get(gone).state, State::Failed, "\"all\" is not for failures");
    d.call(Request::Resume(Which::Ids(vec![gone, nowhere])));
    for x in d.until("both", all_done) {
        assert!(std::fs::read(x.file.unwrap()).unwrap() == body);
    }
}

#[test]
fn limits_hold_for_all_together_and_for_one() {
    let (_, s) = one_file(2 * MB, Arc::new(AtomicUsize::new(0)));
    let (data, dir) = (folder("queue", "limit-data"), folder("queue", "limit-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "rate_limit": MB }));
    d.kill();
    let mut d = start(&data, None);
    let began = Instant::now();
    d.add(s.url("/a.bin"), &dir);
    d.add(s.url("/b.bin"), &dir);
    d.until("both", all_done);
    let took = began.elapsed().as_secs_f64();
    assert!(took > 2.5, "4 MiB at 1 MiB/s in {took:.1} s");

    d.settings(json!({ "rate_limit": 0 }));
    let url = s.url("/c.bin");
    let id = d.add_as(NewDownload {
        url,
        dir: Some(dir.to_path_buf()),
        rate_limit: 64 * 1024,
        ..Default::default()
    });
    std::thread::sleep(Duration::from_millis(1500));
    let x = d.get(id);
    assert!(x.state == State::Running && x.done < MB as u64, "{x:?}");
    let began = Instant::now();
    d.call(Request::Change {
        id,
        priority: None,
        address: None,
        place: None,
        rate_limit: Some(0),
    });
    d.until("the unlimited rest", all_done);
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_sign_in_is_never_on_disk_as_it_is_and_goes_when_it_has_served() {
    let asked_right = Arc::new(AtomicBool::new(false));
    let right = asked_right.clone();
    let s = Server::start(move |asked, out| {
        let has = |name: &str, value: &str| asked.headers.get(name).is_some_and(|v| v == value);
        if has("cookie", "sid=COOKIE-s3cret") && has("authorization", "Bearer AUTH-s3cret") {
            right.store(true, SeqCst);
            send_file(asked, out, &noise(MB, 1), Serve::default());
        } else {
            send_status(out, 403);
        }
    });
    let (data, dir) = (folder("queue", "secret-data"), folder("queue", "secret-files"));
    let on_disk = |what: &[u8]| {
        files(&data)
            .into_iter()
            .filter(|f| std::fs::read(f).is_ok_and(|b| b.windows(what.len()).any(|w| w == what)))
            .collect::<Vec<_>>()
    };
    let mut d = start(&data, None);
    let id = d.add_as(NewDownload {
        url: s.url("/x.bin?marker=T0KEN"),
        dir: Some(dir.to_path_buf()),
        cookie: Some("sid=COOKIE-s3cret".into()),
        authorization: Some("Bearer AUTH-s3cret".into()),
        paused: true,
        ..Default::default()
    });
    d.kill();
    assert!(!on_disk(b"marker=T0KEN").is_empty(), "the search finds what is there");
    assert_eq!(on_disk(b"s3cret"), Vec::<std::path::PathBuf>::new());
    let log = std::fs::read_to_string(data.join("qldmd.log")).unwrap();
    assert!(!log.contains("T0KEN"), "{log}");

    let mut d = start(&data, None);
    d.call(Request::Resume(Which::Ids(vec![id])));
    d.until("the file", all_done);
    assert!(asked_right.load(SeqCst));
    d.kill();
    assert_eq!(on_disk(b"s3cret"), Vec::<std::path::PathBuf>::new());
    let sealed = qldm_daemon::store::Store::open(&data.join("qldm.db"))
        .unwrap()
        .secrets(id)
        .unwrap();
    assert!(sealed.is_empty(), "nothing is kept once the file is there");
}

#[test]
fn what_makes_no_sense_is_refused_and_the_folder_is_chosen() {
    let (_, s) = one_file(1000, Arc::new(AtomicUsize::new(0)));
    let (data, dir) = (folder("queue", "check-data"), folder("queue", "check-files"));
    let mut d = start(&data, None);
    let good = || NewDownload {
        url: "https://a.example/x".into(),
        dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    let bad = [
        NewDownload {
            url: "file:///C:/Windows/win.ini".into(),
            ..good()
        },
        NewDownload {
            url: "no address".into(),
            ..good()
        },
        NewDownload {
            dir: Some("relative".into()),
            ..good()
        },
        NewDownload {
            cookie: Some("a\r\nX-Injected: 1".into()),
            ..good()
        },
        NewDownload {
            sha256: Some("abc".into()),
            ..good()
        },
        NewDownload {
            connections: 33,
            ..good()
        },
        NewDownload {
            dir: None,
            category: Some("unknown".into()),
            ..good()
        },
    ];
    for new in bad {
        let what = format!("{} {new:?}", new.url);
        assert_eq!(
            code_of(d.client.call(Request::Add(Box::new(new))).unwrap_err()),
            Code::Invalid,
            "{what}"
        );
    }
    for wrong in [
        json!({ "max_active": 0 }),
        json!({ "no_such": 1 }),
        json!({ "download_dir": "relative" }),
        json!({ "torrent_proxy": "no-port" }),
        json!({ "torrent_proxy": "socks5://host:1080" }),
        json!({ "torrent_proxy": "me:secret@host:1080" }),
        json!({ "torrent_adapter": "" }),
    ] {
        let request = Request::ChangeSettings(wrong.as_object().unwrap().clone());
        assert_eq!(code_of(d.client.call(request).unwrap_err()), Code::Invalid, "{wrong}");
    }
    assert!(d.list().is_empty());

    let proxy = json!({
        "torrent_proxy": "[::1]:1080",
        "torrent_proxy_user": "me",
        "torrent_proxy_password": "s3cret",
    });
    let request = Request::ChangeSettings(proxy.as_object().unwrap().clone());
    for request in [request, Request::Settings] {
        let Reply::Settings(settings) = d.call(request) else {
            panic!()
        };
        assert_eq!(settings.torrent_proxy.as_deref(), Some("[::1]:1080"));
        assert_eq!(settings.torrent_proxy_password, qldm_ipc::HIDDEN);
    }
    d.settings(json!({ "torrent_proxy": null, "torrent_proxy_password": "" }));

    d.settings(json!({ "download_dir": dir.join("first") }));
    d.settings(json!({ "download_dir": dir.join("second") }));
    let Reply::Settings(settings) = d.call(Request::Settings) else {
        panic!()
    };
    let torrents = settings.categories.iter().find(|c| c.name == "Torrents").unwrap();
    assert_eq!(torrents.dir, dir.join("second").join("Torrents"));

    d.settings(json!({
        "download_dir": dir.join("usual"),
        "categories": [{ "name": "Video", "dir": dir.join("video"), "extensions": ["mp4", ".MKV"] }],
    }));
    for path in ["/a.txt", "/b.MP4", "/c.mkv?x=1"] {
        d.add_as(NewDownload {
            url: s.url(path),
            ..Default::default()
        });
    }
    d.until("all", all_done);
    assert_eq!(
        (files(&dir.join("usual")).len(), files(&dir.join("video")).len()),
        (1, 2)
    );
}

#[test]
fn it_starts_while_an_earlier_one_is_still_ending() {
    let data = folder("queue", "handover-data");
    let mut d = start(&data, None);
    d.call(Request::Shutdown);
    let began = Instant::now();
    let mut next = spawn(&data, None);
    let mut client = loop {
        assert!(began.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
        if next.try_wait().unwrap().is_some() {
            next = spawn(&data, None);
        } else if let Ok(client) = connect(&data) {
            break client;
        }
    };
    let Reply::Status(status) = client.call(Request::Status).unwrap() else {
        panic!()
    };
    assert_eq!(status.pid, next.id());
    next.kill().unwrap();
    next.wait().unwrap();
}

#[test]
fn a_file_that_finishes_while_it_is_removed_goes_too() {
    let (_, s) = one_file(1000, Arc::default());
    let (data, dir) = (folder("queue", "race-data"), folder("queue", "race-files"));
    let mut d = start(&data, None);
    for n in 0..60 {
        let id = d.add(s.url(&format!("/{n}.bin")), &dir);
        std::thread::sleep(Duration::from_millis(n / 2));
        d.call(Request::Remove {
            ids: vec![id],
            delete_file: true,
        });
        assert_eq!(files(&dir), Vec::<std::path::PathBuf>::new(), "after {} ms", n / 2);
    }
    assert!(d.list().is_empty());
}

#[test]
fn a_client_is_told_what_changes() {
    let (_, s) = one_file(MB, Arc::new(AtomicUsize::new(MB)));
    let (data, dir) = (folder("queue", "news-data"), folder("queue", "news-files"));
    let mut d = start(&data, None);
    let mut watcher = connect(&data).unwrap();
    let mut changes = |since, wait_ms, progress| {
        let request = Request::Changes {
            since,
            wait_ms,
            progress,
        };
        let Reply::Changes(c) = watcher.call(request).unwrap() else {
            panic!()
        };
        c
    };
    let first = changes(0, 0, true);
    assert!(first.all && first.items.is_empty());
    let began = Instant::now();
    let nothing = changes(first.revision, 300, true);
    assert!(nothing.items.is_empty() && began.elapsed() >= Duration::from_millis(300));

    let id = d.add(s.url("/a.bin"), &dir);
    let mut since = first.revision;
    let (mut states, mut progress) = (Vec::new(), 0);
    let began = Instant::now();
    while states.last() != Some(&State::Done) {
        assert!(began.elapsed() < Duration::from_secs(20), "{states:?}");
        let c = changes(since, 5000, true);
        assert!(!c.all);
        since = c.revision;
        for i in c.items {
            assert_eq!(i.id, id);
            progress += usize::from(i.state == State::Running && i.done > 0);
            if states.last() != Some(&i.state) {
                states.push(i.state);
            }
        }
    }
    assert!(progress >= 2, "{progress}");

    let id = d.add(s.url("/b.bin"), &dir);
    let mut answers = 0;
    loop {
        let c = changes(since, 5000, false);
        since = c.revision;
        answers += 1;
        if c.items.iter().any(|i| i.id == id && i.state == State::Done) {
            break;
        }
        assert!(answers < 8, "{:?}", c.items);
    }
    let Reply::Pieces(pieces) = d.call(Request::Pieces { id }) else {
        panic!()
    };
    assert!(pieces.is_empty(), "a finished one has none");
    let by = d.get(id).server.expect("the server stays known");
    assert_eq!((by.host.as_str(), by.encrypted), ("127.0.0.1", false));
    assert_eq!(by.address, Some(std::net::Ipv4Addr::LOCALHOST.into()));

    d.call(Request::Remove {
        ids: vec![id],
        delete_file: true,
    });
    assert_eq!(changes(since, 5000, false).removed, [id]);
    let waiting = std::thread::spawn({
        let mut watcher = connect(&data).unwrap();
        move || {
            watcher.call(Request::Changes {
                since: u64::MAX / 2,
                wait_ms: 0,
                progress: false,
            })
        }
    });
    waiting.join().unwrap().unwrap();
    d.call(Request::Shutdown);
}

#[test]
fn a_long_list_is_removed_in_one_go() {
    let (data, dir) = (folder("queue", "many-data"), folder("queue", "many-files"));
    let mut d = start(&data, None);
    let ids: Vec<i64> = (0..300)
        .map(|i| {
            d.add_as(NewDownload {
                url: format!("http://127.0.0.1:1/{i}.bin"),
                dir: Some(dir.to_path_buf()),
                paused: true,
                ..Default::default()
            })
        })
        .collect();
    let began = std::time::Instant::now();
    d.call(Request::Remove {
        ids,
        delete_file: false,
    });
    let took = began.elapsed();
    assert!(d.list().is_empty());
    println!("300 removed in {took:?}");
    assert!(took < Duration::from_millis(600), "{took:?}");
}

#[test]
fn mirrors_are_kept_and_ftp_passwords_are_not_shown() {
    let data = folder("queue", "mirrors");
    let mut d = start(&data, None);
    let new = NewDownload {
        url: "ftp://me:s%40cret@127.0.0.1:9/pub/a.iso".into(),
        mirrors: vec!["http://127.0.0.1:9/a.iso".into()],
        paused: true,
        ..Default::default()
    };
    let Reply::Download(added) = d.call(Request::Add(Box::new(new))) else {
        panic!()
    };
    assert_eq!(added.url, "ftp://127.0.0.1:9/pub/a.iso");
    let urls = |d: &mut Daemon, urls: Option<Vec<String>>| match d.call(Request::Mirrors { id: added.id, urls }) {
        Reply::Mirrors(all) => all.into_iter().map(|m| m.url).collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(urls(&mut d, None), ["http://127.0.0.1:9/a.iso"]);
    let two = vec![
        "https://127.0.0.1:9/b.iso".to_owned(),
        "ftp://127.0.0.1:9/c.iso".to_owned(),
    ];
    assert_eq!(urls(&mut d, Some(two.clone())), two);
    drop(d);
    let mut d = start(&data, None);
    assert_eq!(urls(&mut d, None), two);
}
