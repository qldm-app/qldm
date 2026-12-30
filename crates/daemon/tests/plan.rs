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

#[test]
fn the_list_and_the_settings_move_to_another_computer() {
    let s = server(0);
    let (one, two, dir) = (folder("plan", "from"), folder("plan", "to"), folder("plan", "moved"));
    let mut d = start(&one, None);
    d.settings(
        json!({ "max_active": 7, "proxy_password": "secret", "queues": [{ "id": 4, "name": "Night" }],
        "download_dir": dir.to_path_buf() }),
    );
    let new = |name: &str| NewDownload {
        url: s.url(&format!("/{name}.bin")),
        dir: Some(dir.to_path_buf()),
        cookie: Some("pass=1".into()),
        queue: Some(4),
        ..Default::default()
    };
    d.add_as(new("a"));
    d.until("the file", all_done);
    d.add_as(NewDownload {
        paused: true,
        ..new("b")
    });
    let path = one.join("backup.json");
    let export = Request::Export {
        path: path.clone(),
        prefs: json!({ "theme": "dark" }),
    };
    assert!(matches!(d.call(export), Reply::Count(2)));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("secret") && !text.contains("pass=1"), "{text}");

    let mut other = start(&two, None);
    for added in [2, 0] {
        let Reply::Imported(found) = other.call(Request::Import(path.clone())) else {
            panic!()
        };
        assert_eq!((found.added, found.prefs["theme"].as_str()), (added, Some("dark")));
    }
    let all = other.list();
    let find = |name: &str| all.iter().find(|d| d.url.ends_with(name)).unwrap();
    let (a, b) = (find("a.bin"), find("b.bin"));
    assert_eq!((a.state, b.state), (State::Done, State::Paused));
    assert!(a.file.as_ref().unwrap().exists() && a.finished_at.is_some());
    assert_eq!((b.queue, b.dir.clone()), (4, dir.to_path_buf()));
    let Reply::Settings(settings) = other.call(Request::Settings) else {
        panic!()
    };
    assert_eq!((settings.max_active, settings.queues.len()), (7, 1));
}

#[test]
fn single_files_of_an_archive_behind_a_sign_in() {
    const ARCHIVE: &[u8] = include_bytes!("../../video/tests/files/small.zip");
    let s = Server::start(|asked, out| match asked.headers.get("cookie").map(String::as_str) {
        Some("pass=1") => send_file(asked, out, ARCHIVE, Serve::default()),
        _ => testkit::send_status(out, 403),
    });
    let (data, dir) = (folder("plan", "archive-data"), folder("plan", "archive"));
    let mut d = start(&data, None);
    let whole = d.add_as(NewDownload {
        url: s.url("/small.zip"),
        dir: Some(dir.to_path_buf()),
        cookie: Some("pass=1".into()),
        paused: true,
        ..Default::default()
    });
    let Reply::Archive(all) = d.call(Request::Archive { id: whole }) else {
        panic!()
    };
    let one = all.iter().find(|m| m.name == "notes/tides.txt").unwrap();
    let new = |url: String| NewDownload {
        url,
        dir: Some(dir.to_path_buf()),
        like: Some(whole),
        video: Some(qldm_ipc::video::Wish {
            title: Some(one.file_name().into()),
            member: Some(one.clone()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = d.add_as(new(s.url("/small.zip")));
    d.until("the file", |all| {
        all.iter().any(|d| d.id == id && d.state == State::Done)
    });
    assert_eq!(std::fs::metadata(dir.join("tides.txt")).unwrap().len(), one.size);

    let mut other = common::connect(&data).unwrap();
    let elsewhere = other.call(Request::Add(Box::new(new("http://127.0.0.1:9/small.zip".into()))));
    assert!(elsewhere.is_err(), "cookies are only sent to the same link");
}

#[test]
fn new_items_of_a_feed() {
    let published = Arc::new(Mutex::new(vec!["one"]));
    let (items, body) = (published.clone(), noise(MB / 4, 3));
    let s = Server::start(move |asked, out| {
        if asked.path != "/feed" {
            return send_file(asked, out, &body, Serve::default());
        }
        let items: String = items
            .lock()
            .unwrap()
            .iter()
            .map(|i| {
                let path = &i[..3];
                format!("<item><title>{i}</title><enclosure url=\"/{path}.bin\"/></item>")
            })
            .collect();
        let feed = format!("<rss><channel><title>News</title>{items}</channel></rss>");
        testkit::send_plain(out, feed.as_bytes(), 0);
    });
    let (data, dir) = (folder("plan", "feed-data"), folder("plan", "feed"));
    let mut d = start(&data, None);
    d.settings(json!({ "download_dir": dir.to_path_buf(), "feeds": [
        { "id": 1, "url": s.url("/feed"), "automatic": true, "words": "-large" }] }));
    let read = |d: &mut Daemon| {
        let Reply::Feed(found) = d.call(Request::Feed { id: 1, again: true }) else {
            panic!()
        };
        let items = found
            .items
            .iter()
            .map(|i| (i.title.clone(), i.added))
            .collect::<Vec<_>>();
        (found.title, items)
    };
    assert_eq!(read(&mut d), ("News".into(), vec![("one".into(), false)]));
    assert!(d.list().is_empty(), "items from before are not downloaded");

    *published.lock().unwrap() = vec!["large-two", "three: a/b", "one"];
    let wanted = [("large-two", false), ("three: a/b", true), ("one", false)].map(|(t, a)| (t.to_owned(), a));
    assert_eq!(read(&mut d).1, wanted);
    assert_eq!(read(&mut d).1, wanted);
    let all = d.until("the file", |all| all_done(all) && !all.is_empty());
    assert_eq!((all.len(), all[0].url.ends_with("/thr.bin")), (1, true));

    let name = all[0].file.as_ref().unwrap().file_name().unwrap().to_string_lossy();
    assert!(name.starts_with("three") && name.ends_with("b.bin"), "{name}");
    d.call(Request::TakeItems {
        id: 1,
        urls: vec![s.url("/one.bin")],
    });
    assert!(read(&mut d).1[2].1);
    d.until("the file that was asked for", |all| all.len() == 2 && all_done(all));
}
