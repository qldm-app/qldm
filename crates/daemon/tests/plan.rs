//! Queues, schedule, rules for sites, proxy, statistics and switching off.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Daemon, all_done, start};
use qldm_ipc::plan::Then;
use qldm_ipc::{NewDownload, Reply, Request, State, Status, Which, video::Page};
use serde_json::json;
use testkit::{MB, Serve, Server, folder, noise, send_file};

fn server(rate: usize) -> Server {
    let body = noise(MB, 3);
    Server::start(move |asked, out| {
        let how = Serve {
            rate,
            ..Default::default()
        };
        send_file(asked, out, &body, how);
    })
}

fn state(d: &mut Daemon, id: i64) -> State {
    d.get(id).state
}

fn status(d: &mut Daemon) -> Status {
    let Reply::Status(status) = d.call(Request::Status) else {
        panic!()
    };
    status
}

#[test]
fn queues_and_their_times() {
    let s = server(MB / 4);
    let (data, dir) = (folder("plan", "queues-data"), folder("plan", "queues-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "connections": 1, "queues": [
        { "id": 1, "name": "One by one", "max_active": 1 },
        { "id": 2, "name": "Later", "stopped": true },
    ]}));
    let add = |d: &mut Daemon, name: &str, queue: u32| {
        d.add_as(NewDownload {
            url: s.url(&format!("/{name}.bin")),
            dir: Some(dir.to_path_buf()),
            queue: Some(queue),
            ..Default::default()
        })
    };
    let one = [add(&mut d, "a", 1), add(&mut d, "b", 1)];
    let later = add(&mut d, "c", 2);
    let main = add(&mut d, "d", 0);
    let is = |all: &[qldm_ipc::Download], id, state| all.iter().any(|d| d.id == id && d.state == state);
    d.until("the queues to run", |all| {
        is(all, one[0], State::Running) && is(all, main, State::Running)
    });
    assert_eq!(state(&mut d, one[1]), State::Queued, "one at a time");
    assert_eq!(state(&mut d, later), State::Queued, "a stopped queue");

    // Started by the user although the queue is stopped
    d.call(Request::Resume(Which::Ids(vec![later])));
    d.until("the third", |all| is(all, later, State::Running));

    // A schedule without a day never applies: the running download goes back to the queue.
    let never = json!({ "on": true, "days": [false, false, false, false, false, false, false],
        "from": 0, "to": 0, "does": { "run": 0 } });
    d.settings(json!({ "schedule": [never] }));
    d.until("the main queue to stop", |all| is(all, main, State::Queued));
    assert_eq!(state(&mut d, later), State::Running);
    d.call(Request::Assign {
        ids: vec![main],
        queue: Some(1),
        then: None,
    });
    assert_eq!(d.get(main).queue, 1);
    let wrong = Request::Assign {
        ids: vec![main],
        queue: Some(7),
        then: None,
    };
    assert!(d.client.call(wrong).is_err());
    d.until("all", all_done);
}

#[test]
fn rules_of_a_site_speeds_and_statistics() {
    let s = server(MB / 2);
    let (data, dir) = (folder("plan", "site-data"), folder("plan", "site-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "sites": [
        { "site": "127.0.0.1", "dir": &*dir, "connections": 2, "rate_limit": MB, "user_agent": "Test" },
    ]}));
    let id = d.add_as(NewDownload {
        url: s.url("/file.zip"),
        ..Default::default()
    });
    let got = d.get(id);
    assert_eq!((got.dir.as_path(), got.rate_limit), (&*dir, MB as u32));
    d.until("the file", all_done);
    let Reply::Speeds(speeds) = d.call(Request::Speeds { id }) else {
        panic!()
    };
    assert!(speeds.peak >= speeds.average && speeds.average > 0, "{speeds:?}");
    let Reply::Traffic(all) = d.call(Request::Traffic { since: 0 }) else {
        panic!()
    };
    let [day] = &all[..] else { panic!("{all:?}") };
    assert_eq!((day.bytes, day.files, day.extension.as_str()), (MB as u64, 1, "zip"));
}

#[test]
fn everything_goes_through_the_proxy() {
    let asked_for = Arc::new(Mutex::new(Vec::new()));
    let seen = asked_for.clone();
    let body = noise(MB / 4, 3);
    let proxy = Server::start(move |asked, out| {
        seen.lock().unwrap().push(asked.path.clone());
        send_file(asked, out, &body, Serve::default());
    });
    let (data, dir) = (folder("plan", "proxy-data"), folder("plan", "proxy-files"));
    let mut d = start(&data, None);
    let address = proxy
        .url("")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    d.settings(json!({ "proxy": "http", "proxy_address": address, "proxy_user": "me", "proxy_password": "s3cret" }));
    let Reply::Settings(settings) = d.call(Request::Settings) else {
        panic!()
    };
    assert_eq!(settings.proxy_password, qldm_ipc::HIDDEN);
    let id = d.add("http://files.invalid/a.bin".into(), &dir);
    d.until("the file", all_done);
    assert_eq!(asked_for.lock().unwrap()[0], "http://files.invalid/a.bin");
    let by = d.get(id).server.unwrap();
    assert_eq!((by.host.as_str(), by.address), ("files.invalid", None));
}

#[test]
fn the_computer_is_switched_off_unless_someone_objects() {
    let s = server(0);
    let (data, dir) = (folder("plan", "off-data"), folder("plan", "off-files"));
    let mut d = start(&data, None);
    d.settings(json!({ "when_done": "shut_down" }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(&mut d).ending, None, "not without a download");
    d.add(s.url("/a.bin"), &dir);
    d.until("the file", all_done);
    let ending = |d: &mut Daemon| {
        (0..100).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            status(d).ending
        })
    };
    assert_eq!(ending(&mut d).unwrap().what, Then::ShutDown);
    d.call(Request::Stay);
    assert_eq!(status(&mut d).ending, None);
    let Reply::Settings(settings) = d.call(Request::Settings) else {
        panic!()
    };
    assert_eq!(settings.when_done, Then::Nothing, "it applies once");

    d.add_as(NewDownload {
        url: s.url("/b.bin"),
        dir: Some(dir.to_path_buf()),
        then: Then::Sleep,
        ..Default::default()
    });
    assert_eq!(ending(&mut d).unwrap().what, Then::Sleep);
    d.call(Request::Stay);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(&mut d).ending, None);
}

#[test]
fn links_on_a_page() {
    let s = Server::start(|_, out| {
        let page = "<a href='a.zip'>A</a><img src=/b.png>";
        testkit::send_plain(out, page.as_bytes(), 0);
    });
    let data = folder("plan", "links-data");
    let mut d = start(&data, None);
    let page = Page {
        url: s.url("/files/"),
        ..Default::default()
    };
    let Reply::Links(links) = d.call(Request::Links(page)) else {
        panic!()
    };
    let urls: Vec<_> = links.iter().map(|l| l.url.clone()).collect();
    assert_eq!(urls, [s.url("/files/a.zip"), s.url("/b.png")]);
}
