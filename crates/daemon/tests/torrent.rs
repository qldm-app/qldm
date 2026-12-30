mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Daemon, all_done, files, start_for};
use qldm_ipc::torrent::{Contents, Sharing};
use qldm_ipc::{Decision, Destination, Error, NewDownload, Reply, Request, State, Which};
use qldm_torrent::{Info, Job, Options, Order, Share, Torrents};
use testkit::{Folder, MB, folder, noise, torrent};

struct Giver {
    torrents: Arc<Torrents>,
    job: Job,
    info: Info,
    peers: String,
    file: PathBuf,
}

fn giver(dir: &Folder) -> Giver {
    let (a, b) = (noise(3 * MB, 1), noise(MB, 2));
    let all: &[(&[&str], &[u8])] = &[(&["a.bin"], &a), (&["sub", "b.bin"], &b), (&["c.txt"], b"text")];
    let bytes = torrent("Three files", all, 32768);
    let file = dir.join("three.torrent");
    std::fs::write(&file, &bytes).unwrap();
    let options = Options {
        listen: Some("127.0.0.1:0".parse().unwrap()),
        search: false,
        ..Default::default()
    };
    let torrents = Torrents::new(&dir.join("giver"), options);
    let info = torrents.remember(&bytes).unwrap();
    let root = dir.join("given");
    for (path, content) in all {
        let file = root.join(path.iter().collect::<PathBuf>());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    let share = Share { on: true, ratio: 0. };
    let order = Order {
        link: link(&info),
        chosen: None,
        dir: dir.to_path_buf(),
        name: None,
        ledger: None,
        share,
        given: 0,
        only_look: false,
    };
    let job = Job::finished(&root, order, &torrents).unwrap();
    job.share(share);
    let began = Instant::now();
    let address = loop {
        if let Some(a) = torrents.address() {
            break a;
        }
        assert!(began.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    };
    Giver {
        torrents,
        job,
        info,
        peers: address.to_string(),
        file,
    }
}

fn link(info: &Info) -> String {
    format!("magnet:?xt=urn:btih:{}", info.hash)
}

fn new(url: String, dir: &Path) -> NewDownload {
    NewDownload {
        url,
        dir: Some(dir.into()),
        ..Default::default()
    }
}

#[track_caller]
fn contents(d: &mut Daemon, request: Request) -> Contents {
    let Reply::Contents(c) = d.call(request) else { panic!() };
    *c
}

#[track_caller]
fn refused(d: &mut Daemon, request: Request) -> String {
    match d.client.call(request) {
        Err(Error::Refused(p)) => p.message,
        other => panic!("not refused: {other:?}"),
    }
}

fn notes(data: &Path) -> usize {
    let all = std::fs::read_dir(data.join("torrents")).into_iter().flatten().flatten();
    all.filter(|e| e.file_name() != "session").count()
}

#[test]
fn the_question_comes_before_anything_is_fetched() {
    let dir = folder("daemon-torrent", "ask");
    let (g, data, to) = (giver(&dir), dir.join("data"), dir.join("to"));
    std::fs::create_dir(&to).unwrap();
    let mut d = start_for(&data, None, &g.peers);
    let id = d.add_as(NewDownload {
        ask: true,
        ..new(link(&g.info) + "&dn=A+name", &to)
    });
    assert_eq!(d.get(id).title.as_deref(), Some("A name"));
    d.until("what is in it", |all| all[0].torrent.as_ref().unwrap().known);
    let all = d.until("the question", |all| all[0].state == State::Paused);
    assert!(all[0].asks && all[0].file.is_none());
    assert_eq!(
        (all[0].title.as_deref(), all[0].total),
        (Some("Three files"), Some(4 * MB as u64 + 4))
    );
    let c = contents(&mut d, Request::Contents { id });
    let shown: Vec<_> = c.files.iter().map(|f| (f.number, f.size, f.done, f.wanted)).collect();
    assert_eq!(
        shown,
        [(0, 3 * MB as u64, 0, true), (1, MB as u64, 0, true), (2, 4, 0, true)]
    );
    assert_eq!(c.files[1].path, Path::new("sub").join("b.bin"));
    assert!(
        files(&to).is_empty() && g.job.status().given == 0,
        "nothing before the answer"
    );
    let again = refused(&mut d, Request::Add(Box::new(new(link(&g.info), &to))));
    assert!(again.contains("already"), "{again}");

    let decide = |files| Request::Decide {
        id,
        answer: Decision::Download,
        place: Destination {
            dir: Some(to.join("deeper")),
            name: Some("Mine 1.5".into()),
        },
        always: false,
        files,
    };
    assert!(refused(&mut d, decide(Some(vec![]))).contains("at least one"));
    d.call(decide(Some(vec![1, 2])));
    let all = d.until("the files", all_done);
    let root = to.join("deeper").join("Mine 1.5");
    let mine = &all[0];
    assert_eq!(
        (mine.file.as_ref(), mine.total, mine.done),
        (Some(&root), Some(MB as u64 + 4), MB as u64 + 4)
    );
    assert!(mine.torrent.as_ref().is_some_and(|t| t.partly && t.folder));
    assert!(std::fs::read(root.join("sub/b.bin")).unwrap() == noise(MB, 2));
    assert_eq!(files(&root).len(), 2, "c.txt and sub");
    assert_eq!(files(&to.join("deeper")).len(), 1);
    let c = contents(&mut d, Request::Contents { id });
    assert_eq!(c.files.iter().map(|f| f.done).collect::<Vec<_>>(), [0, MB as u64, 4]);

    let sharing = |d: &mut Daemon| d.get(id).torrent.unwrap().sharing;
    assert_eq!(sharing(&mut d), Some(Sharing::UntilEnough));
    d.call(Request::Pause(Which::All));
    assert_eq!(sharing(&mut d), Some(Sharing::Paused));
    assert!(d.get(id).torrent.unwrap().folder);
    d.call(Request::Shutdown);
    d.process.wait().unwrap();
    let mut d = start_for(&data, None, &g.peers);
    assert_eq!(sharing(&mut d), Some(Sharing::Paused));
    assert!(d.get(id).torrent.unwrap().folder);
    d.call(Request::Resume(Which::All));
    assert_eq!(sharing(&mut d), Some(Sharing::UntilEnough));
    d.call(Request::ClearFinished);
    assert_eq!(d.list().len(), 1, "it is not finished with it");
    d.settings(serde_json::json!({"share": false}));
    d.until("the end of sharing", |all| {
        all[0].torrent.as_ref().unwrap().sharing.is_none()
    });
    d.call(Request::Share { id, on: true });
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(sharing(&mut d), Some(Sharing::UntilStopped));

    let place = Destination {
        name: Some("Yours".into()),
        ..Default::default()
    };
    let change = Request::Change {
        id,
        priority: None,
        rate_limit: None,
        address: None,
        place: Some(Box::new(place)),
    };
    d.call(change);
    let yours = to.join("deeper").join("Yours");
    d.until("its new name", |all| all[0].file.as_ref() == Some(&yours));
    assert!(!root.exists() && yours.join("sub/b.bin").exists());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(sharing(&mut d), Some(Sharing::UntilStopped));

    d.call(Request::Share { id, on: false });
    let away = to.join("away");
    std::fs::rename(&yours, &away).unwrap();
    std::fs::rename(&away, &yours).unwrap();

    std::fs::write(yours.join("sub/other.txt"), "x").unwrap();
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: true,
    });
    assert!(d.list().is_empty());
    assert_eq!((files(&yours).len(), files(&yours.join("sub")).len()), (1, 1));
    assert_eq!(notes(&data), 0);
}

#[test]
fn torrents_wait_for_the_vpn_and_nothing_else_does() {
    use qldm_ipc::torrent::Link;
    if let Some(vpn) = qldm_torrent::vpn() {
        println!("skipped: a VPN is connected ({})", vpn.name);
        return;
    }
    let dir = folder("daemon-torrent", "vpn");
    let (g, to) = (giver(&dir), dir.join("to"));
    std::fs::create_dir(&to).unwrap();
    let mut d = start_for(&dir.join("data"), None, &g.peers);
    d.settings(serde_json::json!({"torrent_vpn": true, "max_active": 1, "retries": 0}));
    let id = d.add_as(new(link(&g.info), &to));
    let waits_for = |d: &mut Daemon| d.get(id).torrent.unwrap().waits_for;
    d.until("the wait", |all| {
        all[0].torrent.as_ref().unwrap().waits_for == Some(Link::Vpn)
    });

    let body = noise(MB, 3);
    let server = testkit::Server::start(move |asked, out| testkit::send_file(asked, out, &body, Default::default()));
    let file = d.add_as(new(server.url("/file.bin"), &to));
    d.until("the other download", |all| {
        all.iter().any(|x| x.id == file && x.state == State::Done)
    });
    std::thread::sleep(Duration::from_secs(3));
    let one = d.get(id);
    assert_eq!((one.state, one.error, one.done), (State::Queued, None, 0));
    assert_eq!((waits_for(&mut d), g.job.status().given), (Some(Link::Vpn), 0));

    d.settings(serde_json::json!({"torrent_adapter": "no such adapter", "torrent_vpn": false}));
    d.until("the adapter", |all| {
        all.iter()
            .any(|x| x.torrent.as_ref().is_some_and(|t| t.waits_for == Some(Link::Adapter)))
    });
    d.settings(serde_json::json!({"torrent_adapter": null}));
    d.until("the torrent", all_done);
    assert_eq!(waits_for(&mut d), None);
}

/// A running torrent stops when its connection is gone, and goes on from there.
#[test]
fn a_running_torrent_goes_back_to_waiting() {
    if qldm_torrent::vpn().is_some() {
        println!("skipped: a VPN is connected");
        return;
    }
    let dir = folder("daemon-torrent", "vpn-lost");
    let (g, to) = (giver(&dir), dir.join("to"));
    std::fs::create_dir(&to).unwrap();
    let mut d = start_for(&dir.join("data"), None, &g.peers);
    d.settings(serde_json::json!({"rate_limit": 500_000, "retries": 0}));
    let id = d.add_as(new(link(&g.info), &to));
    d.until("the start", |all| all[0].done > 0);
    d.settings(serde_json::json!({"torrent_vpn": true}));
    d.until("the wait", |all| all[0].torrent.as_ref().unwrap().waits_for.is_some());
    let (one, given) = (d.get(id), g.job.status().given);
    assert_eq!((one.state, one.error), (State::Queued, None));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(g.job.status().given, given, "nothing is transferred without the VPN");
    d.settings(serde_json::json!({"torrent_vpn": false, "rate_limit": 0}));
    d.until("the torrent", all_done);
}

#[test]
fn a_torrent_file_a_kill_and_the_way_on() {
    let dir = folder("daemon-torrent", "kill");
    let (g, data, to) = (giver(&dir), dir.join("data"), dir.join("to"));
    g.torrents.set_limits(0, MB as u32);
    let mut d = start_for(&data, None, &g.peers);
    let c = contents(&mut d, Request::ReadTorrent(g.file.clone()));
    assert_eq!((c.name.as_str(), c.files.len(), c.single), ("Three files", 3, false));
    let why = refused(&mut d, Request::ReadTorrent(std::env::current_exe().unwrap()));
    assert!(
        why.contains("Invalid torrent file") || why.contains("too large"),
        "{why}"
    );
    d.call(Request::ClearFinished);
    let id = d.add(c.link, &to);
    d.until("some of it", |all| all[0].done > MB as u64);
    assert!(to.join("Three files.qlpart").is_dir());
    let pieces = d.call(Request::Pieces { id });
    assert!(matches!(pieces, Reply::Pieces(p) if p.iter().map(|p| p.done).sum::<u64>() > 0));
    d.kill();

    let mut d = start_for(&data, None, &g.peers);
    g.torrents.set_limits(0, 0);
    d.until("the files", all_done);
    let root = to.join("Three files");
    assert!(std::fs::read(root.join("a.bin")).unwrap() == noise(3 * MB, 1));
    assert_eq!((files(&to).len(), files(&root).len()), (1, 3));

    d.call(Request::Remove {
        ids: vec![id],
        delete_file: false,
    });
    assert!(root.join("a.bin").exists());
    assert_eq!(notes(&data), 0);
    d.call(Request::Shutdown);
    d.process.wait().unwrap();
}

#[test]
fn one_that_is_taken_off_the_list_midway_leaves_nothing() {
    let dir = folder("daemon-torrent", "remove");
    let (g, data, to) = (giver(&dir), dir.join("data"), dir.join("to"));
    g.torrents.set_limits(0, MB as u32);
    let mut d = start_for(&data, None, &g.peers);
    let id = d.add(link(&g.info), &to);
    d.until("some of it", |all| all[0].done > 0);
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: false,
    });
    assert!(files(&to).is_empty(), "{:?}", files(&to));
    assert_eq!(notes(&data), 0);
    let ask = NewDownload {
        ask: true,
        ..new(link(&g.info), &to)
    };
    let id = d.add_as(ask.clone());
    d.until("the question", |all| all[0].state == State::Paused);
    d.call(Request::Decide {
        id,
        answer: Decision::Cancel,
        place: Destination::default(),
        always: false,
        files: None,
    });
    assert!(d.list().is_empty());
    assert_eq!(d.add_as(ask), id);
    assert!(d.list()[0].asks);
}
