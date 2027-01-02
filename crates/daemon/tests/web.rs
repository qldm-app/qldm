mod common;

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::{Daemon, all_done, give, link, start, start_for};
use qldm_ipc::{Reply, Request, State};
use serde_json::{Value, json};
use testkit::{MB, Serve, Server, folder, noise, send_file, torrent};

struct Answer {
    status: u16,
    head: String,
    body: Vec<u8>,
}

fn ask_with(address: &str, method: &str, headers: &str, body: &str, most: usize) -> Answer {
    let rest = address.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut out = TcpStream::connect(host).unwrap();
    out.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let length = body.len();
    write!(
        out,
        "{method} /{path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
    )
    .unwrap();
    let (mut got, mut buffer) = (Vec::new(), vec![0; 65536]);
    let end = |got: &[u8]| got.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    while end(&got).is_none_or(|end| got.len() - end < most) {
        match out.read(&mut buffer).unwrap() {
            0 => break,
            n => got.extend(&buffer[..n]),
        }
    }
    let body = got.split_off(end(&got).unwrap());
    let head = String::from_utf8(got).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Answer { status, head, body }
}

fn get(address: &str, range: &str) -> Answer {
    ask_with(address, "GET", &format!("Range: bytes={range}\r\n"), "", usize::MAX)
}

fn play(d: &mut Daemon, id: i64, file: Option<usize>) -> String {
    match d.call(Request::Play { id, file }) {
        Reply::Play(address) => address,
        other => panic!("{other:?}"),
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[test]
fn a_player_reads_a_running_download() {
    let body = Arc::new(noise(48 * MB, 3));
    let (served, rate) = (body.clone(), Arc::new(AtomicUsize::new(3 * MB)));
    let now = rate.clone();
    let s = Server::start(move |asked, out| {
        // The middle arrives slowly, so the download is not finished before the player has read both ends.
        let from = asked
            .headers
            .get("range")
            .and_then(|r| r.strip_prefix("bytes=")?.split('-').next()?.parse().ok());
        let middle = from.is_some_and(|from: usize| (8 * MB..46 * MB).contains(&from));
        let rate = match now.load(SeqCst) {
            0 => 0,
            rate if middle => rate / 12,
            rate => rate,
        };
        let how = Serve {
            etag: Some("\"v\""),
            rate,
            ..Default::default()
        };
        send_file(asked, out, &served, how);
    });
    let (data, dir) = (folder("web", "play-data"), folder("web", "play-files"));
    let mut d = start(&data, None);
    let id = d.add(s.url("/a film.mp4"), &dir);
    let address = play(&mut d, id, None);
    assert!(
        address.starts_with("http://127.0.0.1:") && address.ends_with("/a%20film.mp4"),
        "{address}"
    );

    // The end of the file first, then the beginning, as players do
    let tail = get(&address, &format!("{}-", 47 * MB));
    assert_eq!(tail.status, 206);
    assert!(tail.body == body[47 * MB..]);
    assert!(tail.head.contains("Content-Type: video/mp4\r\n"), "{}", tail.head);
    assert!(tail.head.contains(&format!(
        "Content-Range: bytes {}-{}/{}\r\n",
        47 * MB,
        48 * MB - 1,
        48 * MB
    )));
    let start = ask_with(&address, "GET", "", "", 6 * MB);
    assert_eq!(start.status, 200);
    assert!(start.body[..6 * MB] == body[..6 * MB]);
    assert_eq!(d.get(id).state, State::Running, "it was read while it was downloaded");

    assert_eq!(get(&address, &format!("{}-", 48 * MB)).status, 416);
    let head = ask_with(&address, "HEAD", "", "", usize::MAX);
    assert!(
        head.status == 200 && head.body.is_empty() && head.head.contains(&format!("Content-Length: {}\r\n", 48 * MB))
    );
    let token = address.split('/').nth(4).unwrap();
    let wrong = address.replace(token, &token.chars().rev().collect::<String>());
    assert_eq!(get(&wrong, "0-9").status, 404);
    assert_eq!(
        get(&address.replace("/play/", "/api/"), "0-9").status,
        404,
        "no control here"
    );

    rate.store(0, SeqCst);
    d.until("the end", all_done);
    assert!(get(&address, "").body.is_empty());
    let whole = ask_with(&address, "GET", "", "", usize::MAX);
    assert!(whole.body == *body, "the same address after the end");
}

#[test]
fn a_file_of_a_running_torrent_is_played() {
    let dir = folder("web", "torrent");
    let (film, extra) = (noise(6 * MB, 1), noise(MB, 2));
    let all: &[(&[&str], &[u8])] = &[
        (&["b.txt"], &extra),
        (&["disc", "film.mkv"], &film),
        (&["small.mp4"], b"small"),
    ];
    let giver = give(&dir, all, torrent("A film", all, 32768));
    giver.torrents.set_limits(0, 2 * MB as u32);

    let mut d = start_for(&dir.join("data"), None, &giver.peers);
    let id = d.add(link(&giver.info), &dir.join("taken"));
    d.until("some data", |all| all[0].done > 0);
    let address = play(&mut d, id, None);
    let tail = get(&address, &format!("{}-", 5 * MB));
    assert_eq!((tail.status, tail.body == film[5 * MB..]), (206, true), "{}", tail.head);
    assert!(tail.head.contains("video/x-matroska"));
    assert_eq!(d.get(id).state, State::Running, "it was read while it was downloaded");
    let small = play(&mut d, id, Some(2));
    assert_eq!(ask_with(&small, "GET", "", "", usize::MAX).body, b"small");
    giver.torrents.set_limits(0, 0);
    d.until("the end", all_done);
    assert!(ask_with(&address, "GET", "", "", usize::MAX).body == film);
}

#[test]
fn other_devices_control_the_list_after_a_pin() {
    let body = noise(MB, 5);
    let served = body.clone();
    let s = Server::start(move |asked, out| send_file(asked, out, &served, Serve::default()));
    let (data, dir) = (folder("web", "remote-data"), folder("web", "remote-files"));
    let mut d = start(&data, None);
    let port = free_port();
    d.settings(json!({ "remote": true, "remote_port": port, "download_dir": dir.to_path_buf(), "ask": "always" }));
    let settings = |d: &mut Daemon| match d.call(Request::Settings) {
        Reply::Settings(s) => *s,
        other => panic!("{other:?}"),
    };
    let devices = |d: &mut Daemon| match d.call(Request::Devices) {
        Reply::Devices(all) => all,
        other => panic!("{other:?}"),
    };
    let base = format!("http://127.0.0.1:{port}");
    let ask = |key: &str, what: &str, order: Option<Value>| {
        let method = if order.is_some() { "POST" } else { "GET" };
        let order = order.map(|o| o.to_string()).unwrap_or_default();
        let headers = format!("Authorization: Bearer {key}\r\n");
        let answer = ask_with(&format!("{base}/api/{what}"), method, &headers, &order, usize::MAX);
        (answer.status, serde_json::from_slice::<Value>(&answer.body).unwrap())
    };

    let visitor = |d: &mut Daemon| match d.call(Request::Status) {
        Reply::Status(s) => s.visitor,
        other => panic!("{other:?}"),
    };
    let request = || {
        let (status, got) = ask("", "ask", Some(json!({})));
        assert_eq!(status, 200);
        got["request"].as_str().unwrap().to_owned()
    };

    assert!(devices(&mut d).is_empty() && visitor(&mut d).is_none());
    assert_eq!(ask("", "connect", Some(json!({ "request": "", "pin": "" }))).0, 410);
    assert_eq!(ask("", "connect", Some(json!({}))).0, 410);
    let foreign = "Origin: https://example.org\r\n";
    let answer = ask_with(&format!("{base}/api/ask"), "POST", foreign, "{}", usize::MAX);
    assert_eq!(answer.status, 403);
    assert!(visitor(&mut d).is_none(), "other web sites cannot ask");
    let asked = request();
    let shown = visitor(&mut d).unwrap();
    let pin = shown.pin;
    assert_eq!(shown.address, "127.0.0.1");
    let wrong = if pin == "000000" { "000001" } else { "000000" };
    let with = |request: &str, pin: &str| Some(json!({ "request": request, "pin": pin }));
    assert_eq!(ask("", "connect", with(&asked, wrong)).0, 403);
    assert_eq!(ask("", "connect", with("", &pin)).0, 410, "the PIN is for one device");
    assert_eq!(ask(&pin, "list", None).0, 401, "a PIN is not a key");
    assert_eq!(ask(&asked, "list", None).0, 401);
    let (status, got) = ask("", "connect", with(&asked, &pin));
    assert_eq!(status, 200);
    let key = got["key"].as_str().unwrap().to_owned();
    assert_eq!(key.len(), 22);
    assert_eq!(ask("", "connect", with(&asked, &pin)).0, 410, "it works once");
    assert!(visitor(&mut d).is_none() && devices(&mut d).len() == 1);

    // The device introduces itself with the key, and can be invited to cooperative downloads.
    let mut peer = start(&folder("web", "remote-other"), None);
    let partners = |d: &mut Daemon| match d.call(Request::Partners) {
        Reply::Partners(all) => all,
        other => panic!("{other:?}"),
    };
    let meet = |key: &str| Request::Meet {
        address: format!("127.0.0.1:{port}"),
        key: key.into(),
    };
    assert!(peer.refuses(meet("x")) && partners(&mut d).is_empty());
    for _ in 0..2 {
        peer.call(meet(&key));
    }
    let began = Instant::now();
    while !partners(&mut d)[0].online {
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!((partners(&mut d).len(), partners(&mut peer).len()), (1, 1));
    assert!(d.refuses(meet(&key)), "the device itself");
    let known = partners(&mut d).remove(0);
    assert!(known.address.is_none() && known.device == Some(devices(&mut d)[0].id));
    assert_eq!(known.name, devices(&mut d)[0].name);

    // Both lists show the same device, with the same name.
    let (id, name) = (known.id, "Tablet".to_owned());
    d.call(Request::RenamePartner { id, name });
    assert_eq!(devices(&mut d)[0].name, "Tablet");
    let (id, name) = (devices(&mut d)[0].id, "Phone".to_owned());
    d.call(Request::RenameDevice { id, name });
    assert_eq!(partners(&mut d)[0].name, "Phone");

    let page = ask_with(&format!("{base}/"), "GET", "", "", usize::MAX);
    assert!(page.status == 200 && page.head.contains("default-src 'self'"));
    assert!(!String::from_utf8_lossy(&page.body).contains(&key));
    for path in ["/app.js", "/app.css", "/icon.png", "/app.webmanifest"] {
        assert_eq!(
            ask_with(&format!("{base}{path}"), "GET", "", "", usize::MAX).status,
            200,
            "{path}"
        );
    }
    assert_eq!(
        ask_with(&format!("{base}/../qldm.db"), "GET", "", "", usize::MAX).status,
        404
    );
    assert_eq!(ask("", "list", None).0, 401);
    assert_eq!(ask("x", "add", Some(json!({ "url": s.url("/a.mp3") }))).0, 401);
    assert!(d.list().is_empty());

    assert_eq!(ask(&key, "add", Some(json!({ "url": s.url("/song.mp3") }))).0, 200);
    assert_eq!(ask(&key, "add", Some(json!({ "url": s.url("/page.html") }))).0, 200);
    assert_eq!(ask(&key, "add", Some(json!({ "url": "file:///C:/x" }))).0, 400);
    d.until("the end", all_done);
    let (_, list) = ask(&key, "list", None);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(!list.to_string().contains(&*dir.to_string_lossy()), "no folders");
    let find = |name: &str| items.iter().find(|i| i["name"] == name).unwrap();
    let (song, html) = (find("song.mp3"), find("page.html"));
    let read = |path: &Value| ask_with(&format!("{base}{}", path.as_str().unwrap()), "GET", "", "", usize::MAX);
    let heard = read(&song["play"]);
    assert!(heard.body == body && heard.head.contains("audio/mpeg"));
    assert!(html["play"].is_null());
    let saved = read(&html["get"]);
    assert!(saved.body == body && saved.head.contains("attachment") && !saved.head.contains("text/html"));

    let ids = json!({ "ids": [song["id"]], "file": true });
    assert_eq!(ask(&key, "remove", Some(ids)).0, 200);
    assert!(!dir.join("Music/song.mp3").exists() && d.list().len() == 1);
    ask(&key, "limit", Some(json!({ "limit": MB })));
    assert!(
        !ask(&key, "list", None).1["name"].as_str().unwrap().is_empty(),
        "the name of this computer"
    );
    assert_eq!(settings(&mut d).rate_limit, MB as u32);

    // The downloads of a playlist say that they belong together.
    let member = |name: &str, number: u32, list: &str| qldm_ipc::NewDownload {
        url: s.url(name),
        paused: true,
        video: Some(qldm_ipc::video::Wish::default()),
        list: Some(qldm_ipc::video::InList {
            url: format!("https://example.org/{list}"),
            title: list.into(),
            number,
            ..Default::default()
        }),
        ..Default::default()
    };
    let members = [
        member("/1.mp3", 1, "Waves"),
        member("/2.mp3", 2, "Waves"),
        member("/3.mp3", 1, "Alone"),
    ];
    let members = members.map(|new| d.add_as(new));
    let list = ask(&key, "list", None).1;
    let of = |id: i64| {
        &list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .unwrap()["list"]
    };
    assert_eq!(
        (&of(members[1])["title"], &of(members[1])["count"]),
        (&json!("Waves"), &json!(2))
    );
    assert_eq!(of(members[0])["completed"], 0);
    assert!(of(members[2]).is_null(), "a single one has no row of its own");
    ask(&key, "remove", Some(json!({ "ids": members })));

    let asked = request();
    let pin = visitor(&mut d).unwrap().pin;
    let second = ask("", "connect", with(&asked, &pin)).1["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let page = &ask(&second, "list", None).1["items"][0]["get"];
    let (address, other) = (page.as_str().unwrap().to_owned(), html["get"].as_str().unwrap());
    assert!(address != other, "each device has its own addresses");
    let id = devices(&mut d)[1].id;
    let rename = |name: &str| Request::RenameDevice { id, name: name.into() };
    d.call(rename(" My phone "));
    assert!(d.client.call(rename(" ")).is_err(), "a name is required");
    assert_eq!(devices(&mut d)[1].name, "My phone");
    drop(d);
    let mut d = start(&data, None);
    let all = devices(&mut d);
    assert_eq!(all.len(), 2, "they are connected after a restart");
    assert_eq!(all[1].name, "My phone");
    let list = ask(&second, "list", None).1;
    let address = &list["items"][0]["get"];
    assert_eq!(read(address).status, 200);
    d.call(Request::Disconnect { id: Some(all[1].id) });
    assert_eq!(ask(&second, "list", None).0, 401);
    assert_eq!(read(address).status, 404, "its addresses end, too");
    assert_eq!(ask(&key, "list", None).0, 200, "others stay connected");
    // If a device removes this one, its access ends here, too.
    let began = Instant::now();
    while !partners(&mut d)[0].online {
        assert!(began.elapsed() < Duration::from_secs(40));
        std::thread::sleep(Duration::from_millis(50));
    }
    let id = partners(&mut peer)[0].id;
    peer.call(Request::ForgetPartner { id });
    while !partners(&mut d).is_empty() || !devices(&mut d).is_empty() {
        assert!(began.elapsed() < Duration::from_secs(50));
        std::thread::sleep(Duration::from_millis(50));
    }
    d.call(Request::Disconnect { id: None });
    assert_eq!(ask(&key, "list", None).0, 401);
    assert!(devices(&mut d).is_empty());
    let asked = request();
    let shown = visitor(&mut d).unwrap();
    d.call(Request::Reject { id: shown.id });
    assert_eq!(ask("", "connect", with(&asked, &shown.pin)).0, 410);
    assert_eq!(ask("", "ask", Some(json!({}))).0, 429, "it was rejected");
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    d.settings(json!({ "remote_port": taken.local_addr().unwrap().port() }));
    let Reply::Status(status) = d.call(Request::Status) else {
        panic!()
    };
    assert!(status.remote_error.unwrap().contains("used by another program"));
    d.settings(json!({ "remote": false }));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn a_slow_request_ends() {
    let mut d = start(&folder("web", "slow-data"), None);
    let port = free_port();
    d.settings(json!({ "remote": true, "remote_port": port }));
    let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    client.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let began = Instant::now();
    client.write_all(b"GET / HTTP/1.1\r\nX: ").unwrap();
    // A client that always sends something would otherwise stay connected.
    let is_open = |client: &mut TcpStream| match client.read(&mut [0; 16]) {
        Ok(n) => n > 0,
        Err(e) => matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
    };
    while is_open(&mut client) && client.write_all(b"x").is_ok() {
        assert!(began.elapsed() < Duration::from_secs(25));
    }
    assert!(began.elapsed() > Duration::from_secs(10));
}
