use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use qldm_ipc::{Client, Reply, Request, State};
use serde_json::{Value, json};
use testkit::{Folder, MB, Serve, Server, folder, media, noise, send_file, send_page, send_plain, send_status};

struct Installed {
    dir: Folder,
}

impl Drop for Installed {
    fn drop(&mut self) {
        if let Ok(mut client) = self.daemon() {
            let _ = client.call(Request::Shutdown);
            while client.call(Request::Status).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

impl Installed {
    fn new(test: &str) -> Installed {
        let dir = folder("host", test);
        let host = Path::new(env!("CARGO_BIN_EXE_qldm-host"));
        std::fs::copy(host, dir.join(exe("qldm-host"))).unwrap();
        let daemon = host.with_file_name("examples").join(exe("daemon-for-host-tests"));
        std::fs::copy(daemon, dir.join(exe("qldmd"))).expect("run all tests of the package, or --examples too");
        Installed { dir }
    }

    fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    fn daemon(&self) -> Result<Client, qldm_ipc::Error> {
        let pipe = qldm_ipc::pipe_name(&self.data())?;
        Client::connect(&pipe, "test", Duration::from_secs(5))
    }

    fn ready(test: &str, settings: Value) -> Installed {
        let i = Installed::new(test);
        let missing = i.ask(json!({"type": "add", "url": "sftp://x/"}));
        assert_eq!(missing["ok"], false, "{missing}");
        let mut all = json!({"download_dir": *i.dir, "categories": [], "retries": 0, "ask": "never"});
        all.as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        let changes = all.as_object().unwrap().clone();
        i.daemon().unwrap().call(Request::ChangeSettings(changes)).unwrap();
        i
    }

    fn start(&self) -> Child {
        let mut c = Command::new(self.dir.join(exe("qldm-host")));
        c.arg(format!("chrome-extension://{}/", qldm_host::OWN_ID));
        c.env("QLDM_DATA", self.data());
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
    }

    fn ask(&self, message: Value) -> Value {
        let mut host = self.start();
        qldm_ipc::write(&mut host.stdin.take().unwrap(), &message, MB).unwrap();
        let mut out = host.stdout.take().unwrap();
        let answer = qldm_ipc::read(&mut out, MB).unwrap().unwrap();
        assert!(qldm_ipc::read::<Value>(&mut out, MB).unwrap().is_none());
        assert!(host.wait().unwrap().success());
        answer
    }

    fn list(&self) -> Vec<qldm_ipc::Download> {
        let Reply::Downloads { items, .. } = self
            .daemon()
            .unwrap()
            .call(Request::List { offset: 0, limit: 500 })
            .unwrap()
        else {
            panic!()
        };
        items
    }

    #[track_caller]
    fn until_done(&self, id: i64) -> Vec<u8> {
        let began = Instant::now();
        loop {
            let d = self.list().into_iter().find(|d| d.id == id).unwrap();
            if d.state == State::Done {
                return std::fs::read(d.file.unwrap()).unwrap();
            }
            assert!(began.elapsed() < Duration::from_secs(30), "{d:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn files(&self) -> Vec<String> {
        let names = std::fs::read_dir(&*self.dir).unwrap().map(|e| e.unwrap().file_name());
        let ours = ["data".to_string(), exe("qldm-host"), exe("qldmd")];
        names
            .map(|n| n.into_string().unwrap())
            .filter(|n| !ours.contains(n))
            .collect()
    }
}

#[test]
fn a_signed_in_download_is_taken() {
    let body = noise(3 * MB, 1);
    let copy = body.clone();
    let server = Server::start(move |a, out| {
        let sent = |name: &str| a.headers.get(name).cloned().unwrap_or_default();
        if sent("cookie") == "sid=1; b=2" && sent("referer") == "http://shop/" && sent("user-agent") == "Browser/1" {
            send_file(a, out, &copy, Serve::default());
        } else {
            send_page(out, "sign in");
        }
    });
    let i = Installed::ready("signed-in", json!({}));
    let offer = |cookie: &str| {
        json!({"type": "add", "held": true, "url": server.url("/a.bin"), "finalUrl": server.url("/a.bin"), "name": "a.bin",
            "referrer": "http://shop/", "cookie": cookie, "userAgent": "Browser/1", "size": body.len(), "other": 1})
    };
    let refused = i.ask(offer(""));
    assert_eq!(refused["ok"], false, "{refused}");
    let (list, files) = (i.list(), i.files());
    let log = std::fs::read_to_string(i.data().join("qldmd.log"));
    assert!(
        list.is_empty() && files.is_empty(),
        "{refused} {list:?} {files:?} {log:?}"
    );
    let taken = i.ask(offer("sid=1; b=2"));
    assert_eq!(taken["ok"], true, "{taken}");
    assert!(i.until_done(taken["id"].as_i64().unwrap()) == body);
    assert_eq!(i.files(), ["a.bin"]);
}

#[test]
fn a_link_that_worked_once_is_left_to_the_browser() {
    let server = Server::start(|_, out| send_status(out, 410));
    let i = Installed::ready("one-time", json!({}));
    let answer = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin"), "size": 5 * MB}));
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(i.list().is_empty() && i.files().is_empty());
}

#[test]
fn another_file_is_not_taken_for_the_browsers() {
    let server = Server::start(|a, out| {
        send_file(
            a,
            out,
            &noise(2 * MB, 2),
            Serve {
                rate: MB,
                ..Default::default()
            },
        )
    });
    let i = Installed::ready("another", json!({}));
    let answer = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin"), "size": 2 * MB + 1}));
    assert!(answer["error"].as_str().unwrap().contains("another file"), "{answer}");
    assert!(i.list().is_empty() && i.files().is_empty());
}

#[test]
fn a_download_that_the_user_is_asked_about_is_taken() {
    let body = noise(3 * MB, 3);
    let copy = body.clone();
    let server = Server::start(move |a, out| {
        let how = Serve {
            rate: MB,
            ..Default::default()
        };
        send_file(a, out, &copy, how)
    });
    let i = Installed::ready("asked", json!({"ask": "always", "fetch_while_asking": 0}));
    let taken = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin"), "size": body.len()}));
    assert_eq!(taken["ok"], true, "{taken}");
    let list = i.list();
    assert!(list[0].asks && i.files().is_empty(), "{list:?}");
    let id = list[0].id;
    let decide = Request::Decide {
        id,
        answer: qldm_ipc::Decision::Download,
        place: Default::default(),
        always: false,
        files: None,
    };
    i.daemon().unwrap().call(decide).unwrap();
    assert!(i.until_done(id) == body);
    let refused = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin"), "size": 1}));
    assert!(refused["error"].as_str().unwrap().contains("another file"), "{refused}");
}

#[test]
fn a_held_download_begins_at_once() {
    let body = noise(MB, 3);
    let copy = body.clone();
    let server = Server::start(move |a, out| {
        let rate = if a.path == "/slow.bin" { MB / 8 } else { 0 };
        send_file(
            a,
            out,
            &copy,
            Serve {
                rate,
                ..Default::default()
            },
        );
    });
    let i = Installed::ready("at-once", json!({"max_active": 1, "connections": 1}));
    let slow = i.ask(json!({"type": "add", "held": true, "url": server.url("/slow.bin")}));
    assert_eq!(slow["ok"], true, "{slow}");
    let menu = i.ask(json!({"type": "add", "url": server.url("/menu.bin")}));
    let held = i.ask(json!({"type": "add", "held": true, "url": server.url("/held.bin")}));
    assert_eq!(
        (&menu["ok"], &held["ok"]),
        (&json!(true), &json!(true)),
        "{menu} {held}"
    );
    assert!(i.until_done(held["id"].as_i64().unwrap()) == body);
    let state = |id: &Value| i.list().iter().find(|d| id == d.id).unwrap().state;
    assert_eq!(
        (state(&slow["id"]), state(&menu["id"])),
        (State::Running, State::Queued)
    );
}

#[test]
fn a_new_download_can_be_dropped() {
    let server = Server::start(|_, out| send_plain(out, &noise(MB, 4), 0));
    let i = Installed::ready("drop", json!({}));
    let taken = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin")}));
    i.until_done(taken["id"].as_i64().unwrap());
    assert_eq!(i.ask(json!({"type": "drop", "id": taken["id"]}))["ok"], true);
    assert!(i.list().is_empty() && i.files().is_empty());
}

#[test]
fn looking_does_not_start_the_daemon() {
    let i = Installed::new("prepare");
    let answer = i.ask(json!({"type": "look", "url": "http://127.0.0.1:9/x", "prepare": true}));
    assert_eq!(answer["ok"], false);
    assert!(i.daemon().is_err(), "nobody had asked for it");
    let i = Installed::new("looking");
    let hello = i.ask(json!({"type": "hello"}));
    assert_eq!((&hello["ok"], &hello["running"]), (&json!(true), &json!(false)));
    assert_eq!(i.ask(json!({"type": "list"}))["downloads"], json!([]));
    assert!(!i.data().exists());
}

#[test]
fn each_answer_tells_the_look_of_the_window() {
    let i = Installed::new("appearance");
    std::fs::create_dir_all(i.data()).unwrap();
    let set = |text: &str| std::fs::write(i.data().join("desktop.json"), text).unwrap();
    set(r#"{"theme": "midnight", "accent": "blue", "glass": false, "transparency": 30}"#);
    let look = i.ask(json!({"type": "hello"}))["look"].clone();
    assert_eq!(
        (&look["dark"], &look["glass"], &look["transparency"]),
        (&json!(true), &json!(false), &json!(30))
    );
    assert_eq!(
        (&look["colors"]["key"], &look["colors"]["bg"]),
        (&json!("#5ea8ff"), &json!("#0f1626"))
    );
    assert_eq!(i.ask(json!({"type": "unknown"}))["look"], look);
    set(r#"{"theme": "light", "glass": false}"#);
    assert_eq!(i.ask(json!({"type": "hello"}))["look"]["dark"], false);
    set("damaged");
    assert_eq!(i.ask(json!({"type": "hello"}))["ok"], true);
}

#[test]
fn the_list_has_no_addresses() {
    let slow = Serve {
        rate: MB / 8,
        ..Default::default()
    };
    let server = Server::start(move |a, out| send_file(a, out, &noise(MB, 5), slow));
    let i = Installed::ready("list", json!({}));
    let taken = i.ask(json!({"type": "add", "held": true, "url": server.url("/a.bin?token=t0ken"), "name": "a.bin"}));
    assert_eq!(taken["ok"], true, "{taken}");
    let list = i.ask(json!({"type": "list"}));
    assert_eq!(list["downloads"][0]["name"], "a.bin");
    assert!(!list.to_string().contains("t0ken"), "{list}");
}

#[test]
fn without_a_daemon_there_is_an_answer() {
    let i = Installed::new("no-daemon");
    std::fs::remove_file(i.dir.join(exe("qldmd"))).unwrap();
    let answer = i.ask(json!({"type": "add", "held": true, "url": "http://127.0.0.1:9/a"}));
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("missing"), "{answer}");
    assert_eq!(i.ask(json!({"type": "fly"}))["ok"], false);

    let mut host = i.start();
    let _ = qldm_ipc::write(
        &mut host.stdin.take().unwrap(),
        &json!({"type": "x".repeat(MB)}),
        2 * MB,
    );
    assert!(!host.wait().unwrap().success());
}

#[test]
fn a_video_is_looked_at_and_taken() {
    let i = Installed::ready("video", json!({}));
    let s = Server::start(|asked, out| match asked.path.as_str() {
        _ if asked.headers.get("cookie").map(String::as_str) != Some("sid=1") => send_status(out, 403),
        "/live/list.m3u8" => send_plain(
            out,
            b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=1280x720,CODECS=\"avc1.64,mp4a.40.2\"\n720.m3u8\n",
            0,
        ),
        "/live/720.m3u8" => send_plain(out, b"#EXTM3U\n#EXTINF:2,\n0.ts\n#EXT-X-ENDLIST\n", 0),
        "/live/0.ts" => send_plain(out, &media::stream(MB), 0),
        _ => send_page(out, "<!doctype html><title>x</title>"),
    });
    let page = |path: &str| json!({"url": s.url(path), "title": "A lesson", "cookie": "sid=1", "referrer": s.url("/")});
    let mut look = page("/live/list.m3u8");
    look["type"] = "look".into();
    let answer = i.ask(look);
    assert_eq!(
        (&answer["ok"], &answer["found"]["title"]),
        (&json!(true), &json!("A lesson")),
        "{answer}"
    );
    assert_eq!(
        answer["folders"][0]["dir"],
        json!(*i.dir),
        "the usual folder comes first: {answer}"
    );
    let choice = &answer["found"]["choices"][0];
    assert_eq!((&choice["height"], &choice["codec"]), (&json!(720), &json!("H.264")));
    let wish = json!({"kind": "video", "title": "A lesson", "ext": choice["ext"], "formats": choice["formats"]});
    let answer = i.ask(json!({"type": "take", "page": page("/live/list.m3u8"), "wish": wish,
                              "place": {"dir": i.dir.join("Lessons"), "name": "First: 1"}}));
    let id = answer["id"].as_i64().unwrap_or_else(|| panic!("{answer}"));
    i.until_done(id);
    media::check(&i.dir.join("Lessons").join("First_ 1.mp4"));

    let chapters = json!([{"start": 0, "end": 1, "title": "One"}, {"start": 1, "end": 2, "title": "Two"}]);
    let answer = i.ask(json!({"type": "take", "page": page("/live/list.m3u8"), "wish": wish, "chapters": chapters}));
    let first = answer["id"].as_i64().unwrap_or_else(|| panic!("{answer}"));
    let all = i.list();
    let all = all.iter().filter(|d| d.id >= first);
    let mut parts: Vec<_> = all
        .map(|d| (d.list.clone().unwrap(), d.video.clone().unwrap()))
        .map(|(list, wish)| (list.number, list.title, wish.title.unwrap(), wish.part.unwrap()))
        .collect();
    parts.sort_by_key(|p| p.0);
    let part = |n, title: &str, from, to| (n, "A lesson".to_owned(), title.to_owned(), (from, to));
    assert_eq!(parts, [part(1, "One", 0.0, 1.0), part(2, "Two", 1.0, 2.0)]);

    let mut look = page("/other");
    look["type"] = "look".into();
    let answer = i.ask(look);
    assert_eq!(answer["ok"], false);
    assert!(answer["error"].as_str().unwrap().contains("yt-dlp"), "{answer}");
}

#[test]
fn a_download_that_failed_goes_on_when_the_browser_has_a_new_link() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    let (body, other) = (noise(6 * MB, 31), noise(6 * MB, 32));
    let (has_run_out, sent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let (b, r, n) = (body.clone(), has_run_out.clone(), sent.clone());
    let server = Server::start(move |a, out| {
        let how = |etag| Serve {
            etag,
            rate: 3 * MB,
            ..Default::default()
        };
        match a.path.as_str() {
            "/1/film.mkv" if !r.load(SeqCst) => send_file(a, out, &b, how(Some("\"v\""))),
            "/2/film.mkv" => send_file(a, out, &other, how(Some("\"w\""))),
            "/3/film.mkv" if a.headers.get("cookie").is_some_and(|c| c == "sid=3") => {
                n.fetch_add(1, SeqCst);
                send_file(a, out, &b, how(Some("\"v\"")));
            }
            _ => send_status(out, 403),
        }
    });
    let i = Installed::ready("new-link", json!({"connections": 2}));
    let offer = |n: u32| {
        i.ask(
            json!({"type": "add", "held": true, "url": server.url(&format!("/{n}/film.mkv")), "name": "film.mkv",
            "size": 6 * MB, "cookie": format!("sid={n}"), "referrer": "http://shop/"}),
        )
    };
    let first = offer(1);
    assert_eq!(first["ok"], true, "{first}");
    let id = first["id"].as_i64().unwrap();
    let shown = || i.list().into_iter().find(|d| d.id == id).unwrap();
    let until = |what: &str, is: &dyn Fn(&qldm_ipc::Download) -> bool| {
        let began = Instant::now();
        while !is(&shown()) {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}: {:?}", shown());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    until("some of it", &|d| d.done > 2 * MB as u64);
    let mut daemon = i.daemon().unwrap();
    daemon.call(Request::Pause(qldm_ipc::Which::Ids(vec![id]))).unwrap();
    until("the pause", &|d| d.state == State::Paused && d.connections == 0);
    has_run_out.store(true, SeqCst);
    daemon.call(Request::Resume(qldm_ipc::Which::Ids(vec![id]))).unwrap();
    until("the failure", &|d| d.state == State::Failed);
    let kept = shown().done;
    assert!(kept > 2 * MB as u64);

    let second = offer(2);
    assert_eq!(second["ok"], true, "{second}");
    assert!(second["continued"].is_null() && second["id"] != first["id"], "{second}");
    assert_eq!((shown().state, shown().done), (State::Failed, kept));

    let third = offer(3);
    assert_eq!(
        (&third["continued"], &third["id"]),
        (&json!(true), &first["id"]),
        "{third}"
    );
    assert!(i.until_done(id) == body);
    assert!(sent.load(SeqCst) > 0);
    assert_eq!(i.list().len(), 2);
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}
