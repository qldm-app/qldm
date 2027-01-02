//! The queue inside another program, as in the Android app.

use std::net::TcpListener;
use std::time::{Duration, Instant};

use qldm_daemon::program::Running;
use qldm_torrent::{Job, Options, Order, Share, Torrents};
use serde_json::{Value, json};
use testkit::{MB, Serve, Server, folder, noise, send_file, torrent};

fn call(running: &Running, method: &str, params: Value) -> Value {
    let request = json!({ "id": 7, "method": method, "params": params });
    let answer: Value = serde_json::from_str(&running.call(&request.to_string())).unwrap();
    assert_eq!(answer["id"], 7);
    answer
}

#[track_caller]
fn until(running: &Running, id: &Value, state: &str) -> Value {
    let began = Instant::now();
    loop {
        let download = call(running, "get", json!({ "id": id }))["ok"]["value"].clone();
        if download["state"] == state {
            return download;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "not {state}: {download}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn downloads_wait_and_continue() {
    let body = noise(2 * MB, 5);
    let sent = body.clone();
    let server = Server::start(move |asked, out| {
        let how = Serve {
            rate: MB,
            ..Default::default()
        };
        send_file(asked, out, &sent, how);
    });
    let (data, dir) = (folder("embedded", "data"), folder("embedded", "files"));
    let running = Running::start(&data).unwrap();
    assert!(Running::start(&data).is_err(), "one queue for each data folder");

    let new = json!({ "url": server.url("/a.bin"), "dir": *dir, "connections": 1 });
    let id = call(&running, "add", new.clone())["ok"]["value"]["id"].clone();
    until(&running, &id, "running");
    std::thread::sleep(Duration::from_millis(600));
    running.hold(true);
    let waits = until(&running, &id, "queued");
    assert!(waits["done"].as_u64().unwrap() > 0, "{waits}");
    let more = call(&running, "add", new)["ok"]["value"]["id"].clone();
    let asked = server.asked();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(server.asked(), asked, "nothing uses the network");
    until(&running, &more, "queued");

    running.hold(false);
    for id in [&id, &more] {
        let file = until(&running, id, "done")["file"].as_str().unwrap().to_owned();
        assert!(std::fs::read(file).unwrap() == body);
    }
    assert_eq!(call(&running, "get", json!({ "id": 99 }))["error"]["code"], "not_found");
    assert_eq!(call(&running, "dance", Value::Null)["error"]["code"], "unknown_method");
    assert!(running.call("no json").contains("invalid"));
}

#[test]
fn seeding_waits_as_well() {
    let dir = folder("embedded", "torrent");
    let bytes = torrent(
        "Two files",
        &[(&["a.bin"], &noise(20 * MB, 1)), (&["b.bin"], &noise(MB, 2))],
        32768,
    );
    let peer = |name: &str, port: u16, known: &str| {
        let options = Options {
            listen: Some(([127, 0, 0, 1], port).into()),
            search: false,
            // Without an address, it does not wait for others.
            peers: known.parse().into_iter().collect(),
            ..Default::default()
        };
        Torrents::new(&dir.join(name), options)
    };
    let share = Share { on: true, ratio: 0. };
    let order = |to: &str, link: &str| Order {
        link: link.into(),
        chosen: None,
        dir: dir.join(to),
        name: None,
        ledger: None,
        share,
        given: 0,
        only_look: false,
    };
    let waited = |what: &str, is: &mut dyn FnMut() -> bool| {
        let began = Instant::now();
        while !is() {
            assert!(began.elapsed() < Duration::from_secs(40), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    let first = peer("first", 0, "");
    let link = format!("magnet:?xt=urn:btih:{}", first.remember(&bytes).unwrap().hash);
    let root = dir.join("given");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("a.bin"), noise(20 * MB, 1)).unwrap();
    std::fs::write(root.join("b.bin"), noise(MB, 2)).unwrap();
    let giver = Job::finished(&root, order("given", &link), &first).unwrap();
    giver.share(share);
    waited("the address", &mut || first.address().is_some());
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let peers = format!("{},127.0.0.1:{port}", first.address().unwrap());
    // SAFETY: nothing else in these tests uses the environment of the process.
    unsafe { std::env::set_var("QLDM_TORRENT_PEERS", peers) };
    let running = Running::start(&folder("embedded", "torrent-data")).unwrap();
    let settings = json!({ "share": true, "share_ratio": 0, "upload_limit": 2_000_000 });
    assert!(call(&running, "change_settings", settings)["ok"].is_object());
    let to = dir.join("to");
    std::fs::create_dir(&to).unwrap();
    let id = call(&running, "add", json!({ "url": link, "dir": to }))["ok"]["value"]["id"].clone();
    until(&running, &id, "done");
    giver.stop();
    first.stop();

    let second = peer("second", port, "127.0.0.1:1");
    second.remember(&bytes).unwrap();
    std::fs::create_dir(dir.join("taken")).unwrap();
    let taker = Job::paused(order("taken", &link), &second).unwrap();
    taker.resume();
    waited("the other peer", &mut || second.address().is_some());
    // The queue contacts the peers again when it goes on.
    running.hold(true);
    std::thread::sleep(Duration::from_secs(1));
    running.hold(false);
    waited("the first data", &mut || taker.status().done > 0);
    running.hold(true);
    std::thread::sleep(Duration::from_secs(1));
    let before = taker.status().done;
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(taker.status().done, before, "it was still uploaded");
    assert!(before < 21 * MB as u64, "{before}");
    assert_eq!(until(&running, &id, "done")["torrent"]["sharing"], "until_enough");
    assert!(call(&running, "change_settings", json!({ "upload_limit": 0 }))["ok"].is_object());
    running.hold(false);
    waited("the rest", &mut || taker.status().done == 21 * MB as u64);
}
