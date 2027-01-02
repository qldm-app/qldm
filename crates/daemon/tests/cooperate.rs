//! Two services that download a file together.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Daemon, start};
use qldm_ipc::{Cooperation, HelpState, Invited, NewDownload, Partner, Reply, Request, Standing, State, Which};
use serde_json::json;
use testkit::{MB, Serve, Server, folder, noise, send_file};

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

fn server(body: &Arc<Vec<u8>>) -> Server {
    let body = body.clone();
    Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"a\""),
            rate: MB,
            ..Default::default()
        };
        send_file(asked, out, &body, how)
    })
}

fn cooperate(d: &mut Daemon, id: i64, on: Option<bool>) -> Cooperation {
    match d.call(Request::Cooperate { id, on }) {
        Reply::Cooperation(c) => c,
        other => panic!("{other:?}"),
    }
}

fn helps(d: &mut Daemon) -> Vec<qldm_ipc::Help> {
    match d.call(Request::Helps) {
        Reply::Helps(all) => all,
        other => panic!("{other:?}"),
    }
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let began = Instant::now();
    while !ok() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn another_device_loads_parts_of_a_download() {
    let body = Arc::new(noise(64 * MB, 9));
    let s = server(&body);
    let (port, files) = (free_port(), folder("cooperate", "files"));
    let (data, others) = (folder("cooperate", "main"), folder("cooperate", "other"));
    let (mut main, mut other) = (start(&data, None), start(&others, None));
    main.settings(json!({ "remote": true, "remote_port": port }));
    let id = main.add(s.url("/film.iso"), &files);
    until("the start", || main.get(id).done > 0);
    assert_eq!(cooperate(&mut main, id, None), Cooperation::default());

    let end = cooperate(&mut main, id, Some(true)).invitation.unwrap();
    assert_eq!(cooperate(&mut main, id, Some(true)).invitation.as_ref(), Some(&end));
    assert!(other.refuses(Request::Help {
        link: format!("http://127.0.0.1:{port}{end}"),
        mobile: false,
    }));
    let link = format!("qldm://127.0.0.1:{port}{end}");
    for _ in 0..2 {
        let (link, mobile) = (link.clone(), false);
        other.call(Request::Help { link, mobile });
    }
    let (again, mobile) = (link.clone(), true);
    assert!(
        other.refuses(Request::Help { link: again, mobile }),
        "computers have no mobile data"
    );
    until("the help", || {
        cooperate(&mut main, id, None)
            .helpers
            .iter()
            .any(|h| h.done > MB as u64)
    });
    // A device that comes back after the end is the same one.
    let before = cooperate(&mut main, id, None).helpers[0].clone();
    cooperate(&mut main, id, Some(false));
    until("the end of the help", || {
        helps(&mut other).iter().all(|h| h.state != HelpState::Active)
    });
    for h in helps(&mut other) {
        other.call(Request::StopHelping { id: h.id });
    }
    let gone = cooperate(&mut main, id, None).helpers;
    assert!(
        gone.len() == 1 && gone[0].is_gone && gone[0].name == before.name,
        "{gone:?}"
    );
    let invitation = cooperate(&mut main, id, Some(true)).invitation.unwrap();
    let link = format!("qldm://127.0.0.1:{port}{invitation}");
    other.call(Request::Help { link, mobile: false });
    until("the return", || {
        let now = cooperate(&mut main, id, None).helpers;
        now.len() == 1 && now[0].connections > 0 && now[0].done > gone[0].done + MB as u64
    });
    let all = helps(&mut other);
    assert_eq!(
        (all.len(), all[0].name.as_str(), &all[0].state),
        (1, "film.iso", &HelpState::Active)
    );
    let helper = cooperate(&mut main, id, None).helpers.remove(0);
    assert!(
        !helper.name.is_empty() && helper.standing == Standing::Good && helper.connections > 0,
        "{helper:?}"
    );
    let Reply::Pieces(pieces) = main.call(Request::Pieces { id }) else {
        panic!()
    };
    assert!(pieces.iter().any(|p| p.helper == Some(0)) && pieces.iter().any(|p| p.helper.is_none()));

    // The help continues after a pause.
    main.call(Request::Pause(Which::Ids(vec![id])));
    until("the pause", || main.get(id).state == State::Paused);
    let before = cooperate(&mut main, id, None).helpers[0].done;
    main.call(Request::Resume(Which::Ids(vec![id])));
    until("the help after the pause", || {
        // The list is empty after the end, which can come between the two requests.
        let helpers = cooperate(&mut main, id, None).helpers;
        helpers.first().is_some_and(|h| h.done > before) || main.get(id).state == State::Done
    });

    until("the end", || main.get(id).state == State::Done);
    assert!(
        std::fs::read(main.get(id).file.unwrap()).unwrap() == *body,
        "the file is wrong"
    );
    until("the end of the help", || helps(&mut other)[0].state == HelpState::Over);
    let id = helps(&mut other)[0].id;
    other.call(Request::StopHelping { id });
    assert!(helps(&mut other).is_empty());
}

fn partners(d: &mut Daemon) -> Vec<Partner> {
    match d.call(Request::Partners) {
        Reply::Partners(all) => all,
        other => panic!("{other:?}"),
    }
}

fn invited(d: &mut Daemon) -> Option<Invited> {
    match d.call(Request::Status) {
        Reply::Status(status) => status.invited.map(|i| *i),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_known_device_is_invited_without_a_link() {
    let body = Arc::new(noise(64 * MB, 11));
    let s = server(&body);
    let (port, files) = (free_port(), folder("cooperate", "known-files"));
    let (data, others) = (folder("cooperate", "known-main"), folder("cooperate", "known-other"));
    let (mut main, mut other) = (start(&data, None), start(&others, None));
    main.settings(json!({ "remote": true, "remote_port": port }));
    let add = |main: &mut Daemon, name: &str| {
        let id = main.add(s.url(name), &files);
        until("the start", || main.get(id).done > 0);
        (id, cooperate(main, id, Some(true)).invitation.unwrap())
    };
    let first = add(&mut main, "/one.iso");
    assert!(partners(&mut main).is_empty());
    let (link, mobile) = (format!("qldm://127.0.0.1:{port}{}", first.1), false);
    other.call(Request::Help { link, mobile });
    until("the connection", || partners(&mut main).iter().any(|p| p.online));

    // Each side knows the other one once, also after a second link.
    let second = add(&mut main, "/two.iso");
    let (link, mobile) = (format!("qldm://127.0.0.1:{port}{}", second.1), false);
    other.call(Request::Help { link, mobile });
    until("the second help", || {
        !cooperate(&mut main, second.0, None).helpers.is_empty()
    });
    let (here, there) = (partners(&mut main), partners(&mut other));
    assert_eq!((here.len(), there.len()), (1, 1), "{here:?} {there:?}");
    assert_eq!(here[0].address, None);
    assert_eq!(there[0].address, Some(format!("127.0.0.1:{port}")));
    let ids = vec![first.0, second.0];
    let delete_file = true;
    main.call(Request::Remove { ids, delete_file });

    // It is still known after a restart.
    drop(other);
    until("the end of the connection", || !partners(&mut main)[0].online);
    let (id, _) = add(&mut main, "/three.iso");
    let invite = Request::Invite {
        id,
        partners: vec![here[0].id],
    };
    main.call(invite.clone());
    assert!(!partners(&mut main)[0].online);
    let mut other = start(&others, None);
    until("the invitation from before", || invited(&mut other).is_some());
    let asked = invited(&mut other).unwrap();
    assert!(!asked.host.is_empty() && asked.name == "three.iso", "{asked:?}");
    assert!(helps(&mut other).is_empty(), "the user has not agreed yet");
    other.call(Request::Decline { id: asked.id });
    assert_eq!(invited(&mut other), None);
    std::thread::sleep(Duration::from_secs(1));
    drop(other);
    until("the end of the connection", || !partners(&mut main)[0].online);
    let mut other = start(&others, None);
    until("the connection after a restart", || partners(&mut main)[0].online);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(invited(&mut other), None, "it was declined");

    let (id, _) = add(&mut main, "/again.iso");
    let invite = Request::Invite {
        id,
        partners: vec![here[0].id],
    };

    main.call(invite.clone());
    until("the withdrawn invitation", || invited(&mut other).is_some());
    cooperate(&mut main, id, Some(false));
    until("the withdrawal", || invited(&mut other).is_none());
    assert!(main.refuses(invite.clone()));

    cooperate(&mut main, id, Some(true));
    main.call(invite);
    until("the next invitation", || invited(&mut other).is_some());
    let (link, mobile) = (invited(&mut other).unwrap().link, false);
    other.call(Request::Help { link, mobile });
    assert_eq!(invited(&mut other), None);
    until("the end", || main.get(id).state == State::Done);
    assert!(
        std::fs::read(main.get(id).file.unwrap()).unwrap() == *body,
        "the file is wrong"
    );
    assert!(helps(&mut other)[0].done > MB as u64);

    // The other device can also invite this one.
    let back = free_port();
    other.settings(json!({ "remote": true, "remote_port": back }));
    let (id, _) = add(&mut other, "/four.iso");
    let partners_there = vec![there[0].id];
    other.call(Request::Invite {
        id,
        partners: partners_there,
    });
    until("the invitation back", || invited(&mut main).is_some());
    let link = invited(&mut main).unwrap().link;
    assert!(link.contains(&format!(":{back}/")), "{link}");
    main.call(Request::Help { link, mobile: false });
    until("the known device that helps", || partners(&mut other)[0].helps == [id]);
    until("the end there", || other.get(id).state == State::Done);
    assert!(
        std::fs::read(other.get(id).file.unwrap()).unwrap() == *body,
        "the file is wrong"
    );
    assert_eq!((partners(&mut main).len(), partners(&mut other).len()), (1, 1));

    // Both devices forget each other.
    other.call(Request::ForgetPartner { id: there[0].id });
    until("the end of the tie", || partners(&mut main).is_empty());
    assert!(partners(&mut other).is_empty());
}

#[test]
fn cookies_stay_on_the_device() {
    let (body, page) = (Arc::new(noise(64 * MB, 12)), noise(MB, 13));
    let file = body.clone();
    let s = Server::start(move |asked, out| {
        let has_cookie = asked.headers.get("cookie").is_some_and(|c| c == "key=s3cret");
        let is_open = has_cookie || asked.path == "/open.iso";
        let how = Serve {
            etag: Some("\"a\""),
            rate: MB,
            ..Default::default()
        };
        send_file(asked, out, if is_open { &file } else { &page }, how)
    });
    let (port, files) = (free_port(), folder("cooperate", "cookie-files"));
    let (data, others) = (folder("cooperate", "cookie-main"), folder("cooperate", "cookie-other"));
    let (mut main, mut other) = (start(&data, None), start(&others, None));
    main.settings(json!({ "remote": true, "remote_port": port }));
    for (path, helps) in [("/open.iso", true), ("/closed.iso", false)] {
        let id = main.add_as(NewDownload {
            url: s.url(path),
            dir: Some(files.to_path_buf()),
            cookie: Some("key=s3cret".into()),
            ..Default::default()
        });
        until("the start", || main.get(id).done > 0);
        let end = cooperate(&mut main, id, Some(true)).invitation.unwrap();
        let (link, mobile) = (format!("qldm://127.0.0.1:{port}{end}"), false);
        other.call(Request::Help { link, mobile });
        until("the answer of the device", || {
            let found = cooperate(&mut main, id, None).helpers;
            found.iter().any(|h| match h.standing {
                Standing::Good => helps && h.done > 0,
                Standing::Bad(_) => !helps && h.done == 0,
                Standing::New => false,
            })
        });
        until("the end", || main.get(id).state == State::Done);
        assert!(
            std::fs::read(main.get(id).file.unwrap()).unwrap() == *body,
            "the file is wrong"
        );
    }
}

#[test]
fn what_cannot_be_shared() {
    let body = Arc::new(noise(32 * MB, 10));
    let s = server(&body);
    let files = folder("cooperate", "not-files");
    let data = folder("cooperate", "not");
    let mut d = start(&data, None);
    let id = d.add(s.url("/film.iso"), &files);
    until("the start", || d.get(id).done > 0);
    let on = Request::Cooperate { id, on: Some(true) };
    assert!(d.refuses(on.clone()), "no other device can connect");
    assert!(d.refuses(Request::Help {
        link: "qldm://x".into(),
        mobile: false,
    }));
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: true,
    });
    assert!(d.refuses(on));
}

/// macOS has only one address for connections within the computer.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_known_device_is_found_at_another_address() {
    let body = Arc::new(noise(32 * MB, 14));
    let s = server(&body);
    let (port, files) = (free_port(), folder("cooperate", "moved-files"));
    let (data, others) = (folder("cooperate", "moved-main"), folder("cooperate", "moved-other"));
    let (mut main, mut other) = (start(&data, None), start(&others, None));
    main.settings(json!({ "remote": true, "remote_port": port }));
    let id = main.add(s.url("/film.iso"), &files);
    until("the start", || main.get(id).done > 0);
    let end = cooperate(&mut main, id, Some(true)).invitation.unwrap();
    let (link, mobile) = (format!("qldm://127.0.0.1:{port}{end}"), false);
    other.call(Request::Help { link, mobile });
    until("the connection", || partners(&mut main).iter().any(|p| p.online));
    let before = partners(&mut other)[0].clone();

    for address in ["127.0.0.2", "127.0.0.3", "127.0.0.1"] {
        drop((main, other));
        (main, other) = (common::start_at(&data, address), common::start_at(&others, address));
        let place = Some(format!("{address}:{port}"));
        until("the connection at another address", || {
            partners(&mut main)[0].online && partners(&mut other)[0].address == place
        });
        let (here, there) = (partners(&mut main), partners(&mut other));
        assert_eq!((here.len(), there.len(), there[0].id), (1, 1, before.id));
    }

    // A device that has forgotten this one is the same device when it comes back.
    other.call(Request::ForgetPartner { id: before.id });
    until("the end of the tie", || partners(&mut main).is_empty());
}

#[test]
fn a_removed_device_can_come_back_with_the_link() {
    let body = Arc::new(noise(64 * MB, 15));
    let s = server(&body);
    let (port, files) = (free_port(), folder("cooperate", "back-files"));
    let (data, others) = (folder("cooperate", "back-main"), folder("cooperate", "back-other"));
    let (mut main, mut other) = (start(&data, None), start(&others, None));
    main.settings(json!({ "remote": true, "remote_port": port }));
    let id = main.add(s.url("/film.iso"), &files);
    until("the start", || main.get(id).done > 0);
    let end = cooperate(&mut main, id, Some(true)).invitation.unwrap();
    let link = format!("qldm://127.0.0.1:{port}{end}");
    for _ in 0..2 {
        other.call(Request::Help {
            link: link.clone(),
            mobile: false,
        });
        until("the help", || {
            let helpers = cooperate(&mut main, id, None).helpers;
            helpers
                .iter()
                .any(|h| !h.is_gone && h.standing == qldm_ipc::Standing::Good && h.connections > 0)
        });
        let all = partners(&mut main);
        assert_eq!((all.len(), cooperate(&mut main, id, None).helpers.len()), (1, 1));
        main.call(Request::ForgetPartner { id: all[0].id });
        until("the end of the help", || {
            cooperate(&mut main, id, None)
                .helpers
                .iter()
                .all(|h| h.connections == 0)
        });
        assert!(partners(&mut main).is_empty());
        until("the end of the tie", || partners(&mut other).is_empty());
    }
}
