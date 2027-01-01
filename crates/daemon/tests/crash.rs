mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::{all_done, files, spawn, start};
use qldm_ipc::{NewDownload, Request, State, Which};
use testkit::{MB, Serve, Server, folder, noise, redirect, send_file, send_plain, send_status};

const TEN: [(&str, usize); 10] = [
    ("/etag/1.bin", 9 * MB),
    ("/etag/2.bin", 7 * MB + 1),
    ("/etag/same.bin", 6 * MB),
    ("/bare/same.bin", 6 * MB + 4097),
    ("/bare/5.bin", 8 * MB),
    ("/signed/6.bin", 9 * MB),
    ("/signed/7.bin", 5 * MB + 77),
    ("/cookie/8.bin", 8 * MB),
    ("/plain/9.bin", MB / 2),
    ("/etag/tiny.bin", 10),
];

fn body(i: usize) -> Vec<u8> {
    noise(TEN[i].1, 100 + i as u32)
}

#[test]
fn ten_downloads_survive_being_killed_again_and_again() {
    let (rate, era) = (Arc::new(AtomicUsize::new(MB / 5)), Arc::new(AtomicUsize::new(0)));
    let held = Arc::new(AtomicBool::new(false));
    let (r, e, h) = (rate.clone(), era.clone(), held.clone());
    let bodies: Vec<Vec<u8>> = (0..TEN.len()).map(body).collect();
    let served = bodies.clone();
    let s = Server::start(move |asked, out| {
        while h.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let era = e.load(SeqCst);
        let mut path = asked.path.clone();
        if let Some(rest) = path.strip_prefix("/cdn/") {
            let (token, rest) = rest.split_once('/').unwrap();
            if token != era.to_string() {
                return send_status(out, 403);
            }
            path = format!("/signed/{rest}");
        } else if let Some(name) = path.strip_prefix("/signed/") {
            return redirect(out, &format!("/cdn/{era}/{name}"));
        }
        let Some(i) = TEN.iter().position(|(p, _)| *p == path) else {
            return send_status(out, 404);
        };
        let rate = r.load(SeqCst);
        if path.starts_with("/cookie/") && asked.headers.get("cookie").map(String::as_str) != Some("s=s3cret") {
            return send_status(out, 403);
        }
        if path.starts_with("/plain/") {
            return send_plain(out, &served[i], rate);
        }
        let etag = format!("\"{i}\"");
        let etag = (!path.starts_with("/bare/")).then_some(etag.as_str());
        send_file(
            asked,
            out,
            &served[i],
            Serve {
                etag,
                rate,
                ..Default::default()
            },
        );
    });
    let (data, dir) = (folder("daemon", "ten-data"), folder("daemon", "ten-files"));

    let mut d = start(&data, None);
    d.settings(serde_json::json!({ "max_active": 10, "connections": 4, "connections_per_host": 0 }));
    let mut ids = Vec::new();
    for (i, (path, _)) in TEN.iter().enumerate() {
        let cookie = path.starts_with("/cookie/").then(|| "s=s3cret".to_string());
        ids.push(d.add_as(NewDownload {
            url: s.url(path),
            dir: Some(dir.to_path_buf()),
            cookie,
            priority: i as i32 % 3,
            ..Default::default()
        }));
    }
    let paused = d.add_as(NewDownload {
        url: s.url("/etag/never.bin"),
        dir: Some(dir.to_path_buf()),
        paused: true,
        ..Default::default()
    });

    let mut kept = 0;
    for run in [250, 3100, 60, 2700, 3400] {
        std::thread::sleep(Duration::from_millis(run));
        d.kill();
        era.fetch_add(1, SeqCst);
        // Without new data, the list shows what was saved.
        held.store(true, SeqCst);
        d = start(&data, None);
        let all = d.list();
        held.store(false, SeqCst);
        assert_eq!(all.len(), 11, "an entry was lost or doubled");
        for (i, id) in ids.iter().enumerate() {
            let x = all.iter().find(|x| x.id == *id).unwrap();
            assert_eq!((x.url.as_str(), x.priority), (s.url(TEN[i].0).as_str(), i as i32 % 3));
            assert!(!matches!(x.state, State::Paused | State::Failed), "{x:?}");
        }
        let done = all.iter().map(|x| x.done).sum();
        assert!(done >= kept, "{done} bytes are left of {kept}");
        kept = done;
    }
    assert!(
        kept > 10 * MB as u64,
        "the kills left only {kept} bytes: too little to say that downloads went on"
    );

    rate.store(0, SeqCst);
    let all = d.until("all ten", |all| {
        all.iter().all(|x| x.state == State::Done || x.id == paused)
    });
    for (i, id) in ids.iter().enumerate() {
        let x = all.iter().find(|x| x.id == *id).unwrap();
        assert!(
            std::fs::read(x.file.as_ref().unwrap()).unwrap() == bodies[i],
            "{} is damaged",
            TEN[i].0
        );
    }
    assert_eq!(files(&dir).len(), 10, "nothing else may be left: {:?}", files(&dir));
    assert_eq!(d.get(paused).state, State::Paused);
}

struct Case {
    fault: &'static str,
    asks_again: bool,
}

const fn case(fault: &'static str, asks_again: bool) -> Case {
    Case { fault, asks_again }
}

fn dies_and_goes_on(case: &Case) {
    let bodies = [noise(5 * MB, 1), noise(4 * MB + 5, 2)];
    let served = bodies.clone();
    let s = Server::start(move |asked, out| {
        let i = usize::from(asked.path.starts_with("/b/"));
        send_file(
            asked,
            out,
            &served[i],
            Serve {
                etag: Some("\"v\""),
                rate: MB / 3,
                ..Default::default()
            },
        );
    });
    let test = case.fault.replace(':', "-");
    let (data, dir) = (
        folder("daemon", &format!("{test}-data")),
        folder("daemon", &format!("{test}-files")),
    );
    let mut d = start(&data, Some(case.fault));
    let add = |url: String| {
        Request::Add(Box::new(NewDownload {
            url,
            dir: Some(dir.to_path_buf()),
            connections: 4,
            ..Default::default()
        }))
    };
    let (mut sent, mut accepted) = (0, 0);
    for path in ["/a/x.bin", "/b/x.bin"] {
        sent += 1;
        if d.client.call(add(s.url(path))).is_err() {
            break;
        }
        accepted += 1;
    }
    let began = Instant::now();
    let code = loop {
        if let Some(status) = d.process.try_wait().unwrap() {
            break status.code();
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "{}: the point was never reached",
            case.fault
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(code, Some(99), "{}", case.fault);
    let asked = s.asked();

    let mut d = start(&data, None);
    let listed = d.list().len();
    assert!(
        (accepted..=sent).contains(&listed),
        "{}: {accepted} of {sent} were accepted, {listed} are on the list",
        case.fault
    );
    let all = d.until(case.fault, all_done);
    for x in &all {
        let i = usize::from(x.url.contains("/b/"));
        let file = std::fs::read(x.file.as_ref().unwrap()).unwrap();
        assert!(file == bodies[i], "{}: {} is damaged", case.fault, x.url);
    }
    assert_eq!(files(&dir).len(), listed, "{}: {:?}", case.fault, files(&dir));
    let work = files(&data.join("work"));
    assert!(work.is_empty(), "{}: {work:?}", case.fault);
    if !case.asks_again {
        assert_eq!(s.asked(), asked, "{}: everything was there already", case.fault);
    }
}

#[test]
fn it_goes_on_from_every_point_a_crash_can_come() {
    let cases = [
        case("added", true),
        case("added:2", true),
        case("claimed", true),
        case("claimed:2", true),
        case("placed", true),
        case("placed:2", true),
        case("journal-written", true),
        case("journal-written:4", true),
        case("journaled:3", true),
        case("renamed:2", false),
        case("finished:2", false),
        case("renamed", true),
        case("finished", true),
        case("moving:2", false),
        case("moved:2", false),
        case("delivered:2", false),
    ];
    std::thread::scope(|scope| cases.iter().for_each(|c| drop(scope.spawn(|| dies_and_goes_on(c)))));
}

#[test]
fn a_power_cut_that_loses_what_was_not_flushed_damages_nothing() {
    let cases = [
        case("journaled:power", true),
        case("journaled:3:power", true),
        case("journaled:4:power", true),
        case("journaled:5:power", true),
        case("journal-written:4:power", true),
        case("journal-written:6:power", true),
        case("renamed:power", true),
        case("finished:2:power", false),
    ];
    std::thread::scope(|scope| cases.iter().for_each(|c| drop(scope.spawn(|| dies_and_goes_on(c)))));
}

#[test]
fn a_removal_that_was_interrupted_is_finished() {
    let s = Server::start(|asked, out| {
        send_file(
            asked,
            out,
            &noise(4 * MB, 1),
            Serve {
                rate: MB / 4,
                ..Default::default()
            },
        )
    });
    let (data, dir) = (folder("daemon", "removal-data"), folder("daemon", "removal-files"));
    let mut d = start(&data, None);
    let id = d.add(s.url("/x.bin"), &dir);
    d.until("a part file", |all| all[0].done > 0);
    d.kill();
    let mut d = start(&data, Some("removing"));
    assert!(
        d.client
            .call(Request::Remove {
                ids: vec![id],
                delete_file: false
            })
            .is_err()
    );
    assert_eq!(d.process.wait().unwrap().code(), Some(99));
    let mut d = start(&data, None);
    assert!(d.list().is_empty());
    assert!(files(&dir).is_empty(), "{:?}", files(&dir));
    assert!(files(&data.join("work")).is_empty());
}

fn dies_while_moving(fault: &'static str, far: bool, one_folder: bool) {
    let body = noise(3 * MB, 7);
    let served = body.clone();
    let s = Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"v\""),
            rate: 3 * MB,
            ..Default::default()
        };
        send_file(asked, out, &served, how);
    });
    let test = format!("move-{fault}-{far}-{one_folder}");
    let (data, dir) = (
        folder("daemon", &format!("{test}-data")),
        folder("daemon", &format!("{test}-files")),
    );
    let goal = if far {
        let goal = std::env::temp_dir().join(format!("qldm-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&goal).unwrap();
        goal
    } else {
        dir.join("goal")
    };
    if one_folder {
        let mut d = start(&data, None);
        d.settings(serde_json::json!({ "work": "one_folder", "work_dir": data.join("mine") }));
        d.kill();
    }
    let mut d = start(&data, Some(fault));
    let id = d.add(s.url("/x.bin"), &dir);
    if fault == "carried" {
        d.until("some of it", |all| all[0].done > 0);
    }
    let to = Request::Change {
        id,
        priority: None,
        rate_limit: None,
        address: None,
        place: Some(Box::new(qldm_ipc::Destination {
            dir: Some(goal.clone()),
            name: Some("chosen".into()),
        })),
    };
    d.call(to);
    let began = Instant::now();
    while d.process.try_wait().unwrap().is_none() {
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "{test}: the point was never reached"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(d.process.wait().unwrap().code(), Some(99), "{test}");

    let mut d = start(&data, None);
    let there = goal.join("chosen.bin");
    let x = &d.until("the move", |all| all[0].state == State::Done && all[0].to.is_none())[0];
    assert_eq!(
        (x.file.as_ref(), &x.dir, &x.note),
        (Some(&there), &goal, &None),
        "{test}"
    );
    assert!(std::fs::read(&there).unwrap() == body, "{test}");
    let left: Vec<_> = files(&dir)
        .into_iter()
        .filter(|f| far || !f.starts_with(&goal))
        .collect();
    assert!(left.is_empty(), "{test}: {left:?}");
    assert_eq!(files(&goal).len(), 1, "{test}: {:?}", files(&goal));
    for work in ["work", "mine"].map(|w| data.join(w)).iter().filter(|w| w.exists()) {
        assert!(
            fault == "carried" || files(work).is_empty(),
            "{test}: {:?}",
            files(work)
        );
    }
    if let qldm_ipc::Reply::Leftovers(left) = d.call(Request::Leftovers) {
        assert_eq!(left.len(), usize::from(fault == "carried"), "{test}: {left:?}");
        d.call(Request::RemoveLeftovers(left.into_iter().map(|l| l.folder).collect()));
    }
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: true,
    });
    assert!(!there.exists(), "{test}");
    std::fs::remove_dir(goal).unwrap();
}

#[test]
fn a_file_on_its_way_to_the_chosen_folder_is_neither_lost_nor_doubled() {
    std::thread::scope(|scope| {
        for fault in ["moving", "moved"] {
            scope.spawn(|| dies_while_moving(fault, false, false));
        }
        let drive = |p: &std::path::Path| {
            p.canonicalize()
                .unwrap()
                .components()
                .next()
                .map(|c| c.as_os_str().to_owned())
        };
        if drive(&std::env::temp_dir()) == drive(&folder("daemon", "drive")) {
            return eprintln!("the temporary folder is on the same drive: copying was not tried");
        }
        for fault in ["moving", "copied", "copy-named", "moved"] {
            scope.spawn(|| dies_while_moving(fault, true, true));
        }
        for fault in ["carried", "moved"] {
            scope.spawn(|| dies_while_moving(fault, true, false));
        }
    });
}

#[test]
fn two_daemons_never_work_on_one_list() {
    let data = folder("daemon", "two-data");
    let d = start(&data, None);
    assert_eq!(spawn(&data, None).wait().unwrap().code(), Some(4));
    d.kill();
    drop(start(&data, None));
}

#[test]
fn killed_between_the_two_places_that_keep_a_new_address() {
    let body = noise(4 * MB, 41);
    let (served, has_run_out) = (body.clone(), Arc::new(AtomicBool::new(false)));
    let r = has_run_out.clone();
    let s = Server::start(move |asked, out| {
        if asked.path.starts_with("/old/") && r.load(SeqCst) {
            return send_status(out, 403);
        }
        let how = Serve {
            etag: Some("\"v\""),
            rate: MB,
            ..Default::default()
        };
        send_file(asked, out, &served, how);
    });
    let (data, dir) = (
        folder("daemon", "readdressed-data"),
        folder("daemon", "readdressed-files"),
    );
    let mut d = start(&data, Some("readdressed"));
    d.settings(serde_json::json!({ "retries": 0, "connections": 1 }));
    let id = d.add(s.url("/old/x.bin"), &dir);
    d.until("some of it", |all| all[0].done > MB as u64);
    d.call(Request::Pause(Which::All));
    d.until("the pause", |all| {
        all[0].state == State::Paused && all[0].connections == 0
    });
    has_run_out.store(true, SeqCst);
    d.call(Request::Resume(Which::All));
    let kept = d.until("the failure", |all| all[0].state == State::Failed)[0].done;
    let to = |url: String| Request::Change {
        id,
        priority: None,
        rate_limit: None,
        place: None,
        address: Some(Box::new(qldm_ipc::Address {
            url,
            ..Default::default()
        })),
    };
    assert!(d.client.call(to(s.url("/new/x.bin"))).is_err(), "it should have died");
    assert_eq!(d.process.wait().unwrap().code(), Some(99));

    let mut d = start(&data, None);
    let x = d.get(id);
    assert!(x.url.contains("/old/") && x.state == State::Failed, "{x:?}");
    d.call(to(s.url("/new/x.bin")));
    d.until("the rest", |all| {
        assert!(
            all[0].state != State::Running || all[0].done == 0 || all[0].done >= kept,
            "it began anew"
        );
        all[0].state == State::Done
    });
    assert!(std::fs::read(dir.join("x.bin")).unwrap() == body);
    assert_eq!(files(&dir).len(), 1);
}
