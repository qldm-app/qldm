mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use common::{Daemon, all_done, files, start};
use qldm_ipc::{
    Decision, Destination, Download, Happened, NewDownload, Reply, Request, State, Suggestions, Which, Why,
};
use serde_json::json;
use testkit::{MB, Serve, Server, folder, noise, send_file};

const SIZE: usize = 3 * MB;

fn body() -> Vec<u8> {
    noise(SIZE, 7)
}

fn site(rate: Arc<AtomicUsize>) -> Server {
    Server::start(move |asked, out| {
        let how = Serve {
            etag: Some("\"v\""),
            rate: rate.load(SeqCst),
            ..Default::default()
        };
        send_file(asked, out, &body(), how);
    })
}

struct Place {
    data: testkit::Folder,
    dir: testkit::Folder,
}

impl Place {
    fn new(name: &str) -> Place {
        Place {
            data: folder("asking", &format!("{name}-data")),
            dir: folder("asking", &format!("{name}-files")),
        }
    }

    fn start(&self) -> Daemon {
        let mut d = start(&self.data, None);
        d.settings(json!({ "download_dir": *self.dir, "categories": [] }));
        d
    }

    fn work(&self) -> Vec<PathBuf> {
        let root = self.data.join("work");
        if root.exists() { files(&root) } else { Vec::new() }
    }
}

fn from_browser(d: &mut Daemon, url: String, page: &str) -> i64 {
    d.add_as(NewDownload {
        url,
        referer: Some(page.into()),
        size: Some(SIZE as u64),
        ask: true,
        at_once: true,
        ..Default::default()
    })
}

fn decide(id: i64, answer: Decision, dir: Option<&Path>, name: Option<&str>) -> Request {
    Request::Decide {
        id,
        answer,
        place: Destination {
            dir: dir.map(Into::into),
            name: name.map(Into::into),
        },
        always: false,
        files: None,
    }
}

fn suggestions(d: &mut Daemon, id: i64) -> Suggestions {
    let Reply::Suggestions(s) = d.call(Request::Suggest { id }) else {
        panic!()
    };
    s
}

fn fetched(d: &Download) -> bool {
    d.total.is_some() && Some(d.done) == d.total && d.speed == 0 && d.state != State::Running
}

const PAGE: &str = "https://www.example.org/files";

#[test]
fn nothing_appears_among_the_users_files_before_the_answer() {
    let p = Place::new("wait");
    let s = site(Arc::default());
    let mut d = p.start();
    let id = from_browser(&mut d, s.url("/x.zip"), PAGE);
    let all = d.until("everything to be fetched", |all| fetched(&all[0]));
    assert_eq!((all[0].asks, all[0].state), (true, State::Paused));
    assert_eq!(all[0].file.as_deref(), Some(p.dir.join("x.zip").as_path()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(files(&p.dir).is_empty(), "{:?}", files(&p.dir));
    d.call(Request::Resume(Which::All));
    assert!(d.get(id).asks);

    d.kill();
    let mut d = p.start();
    let x = d.get(id);
    assert!(x.asks && files(&p.dir).is_empty(), "{x:?}");
    let other = p.dir.join("Other");
    let asked = s.asked();
    d.call(decide(id, Decision::Download, Some(&other), Some("mine")));
    let x = d.until("the file", all_done).remove(0);
    assert_eq!(x.file.as_deref(), Some(other.join("mine.zip").as_path()));
    assert!(std::fs::read(x.file.unwrap()).unwrap() == body() && !x.asks && x.work.is_none());
    assert_eq!(s.asked(), asked, "a link that works once would be of no use now");
    assert!(p.work().is_empty(), "{:?}", p.work());

    let Reply::History(h) = d.call(Request::History { id }) else {
        panic!()
    };
    let what: Vec<_> = h.iter().map(|e| e.what).collect();
    assert_eq!(
        what,
        [
            Happened::Added,
            Happened::Started,
            Happened::Fetched,
            Happened::Finished
        ]
    );
    assert_eq!(h[0].detail.as_deref(), Some("example.org"));
    let again = from_browser(&mut d, s.url("/x.zip"), PAGE);
    d.until("the name", |all| all.iter().any(|x| x.id == again && x.file.is_some()));
    let offer = suggestions(&mut d, again);
    assert_eq!(
        (
            offer.folders[0].dir.as_path(),
            offer.folders[1].dir.as_path(),
            offer.folders[1].why
        ),
        (&*p.dir, other.as_path(), Why::Site)
    );
    assert_eq!(offer.same, Some(id), "under another name, but from the same address");
    std::fs::remove_file(other.join("mine.zip")).unwrap();
    assert_eq!(suggestions(&mut d, again).same, None, "its file is gone");
}

#[test]
fn what_is_refused_can_be_taken_back_and_what_is_put_off_waits() {
    let p = Place::new("undo");
    let rate = Arc::new(AtomicUsize::new(MB / 2));
    let s = site(rate.clone());
    let mut d = p.start();
    let id = from_browser(&mut d, s.url("/x.zip"), PAGE);
    d.until("some of it", |all| all[0].done > 0);
    d.call(decide(id, Decision::Cancel, None, None));
    assert!(d.list().is_empty());
    std::thread::sleep(Duration::from_millis(900));
    let kept = d.get(id).done;
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(d.get(id).done, kept, "it is not fetched any more");
    d.kill();
    let mut d = p.start();
    assert!(d.list().is_empty());
    d.call(Request::Undo { id });
    let x = &d.list()[0];
    assert!(x.asks && x.done > 0, "{x:?}");

    d.call(decide(id, Decision::Later, None, Some("later.zip")));
    d.until("a standstill", |all| {
        all[0].state == State::Paused && all[0].speed == 0 && !all[0].asks
    });
    rate.store(0, SeqCst);
    d.call(Request::Resume(Which::Ids(vec![id])));
    let x = d.until("the file", all_done).remove(0);
    assert_eq!(x.file.as_deref(), Some(p.dir.join("later.zip").as_path()));
    assert!(std::fs::read(x.file.unwrap()).unwrap() == body());
    assert!(
        d.client.call(decide(id, Decision::Cancel, None, None)).is_err(),
        "nobody asks any more"
    );
}

#[test]
fn only_as_much_is_fetched_as_was_said() {
    let p = Place::new("little");
    let rate = Arc::new(AtomicUsize::new(MB));
    let s = site(rate.clone());
    let mut d = p.start();
    d.settings(json!({ "fetch_while_asking": MB, "connections": 1 }));
    let id = from_browser(&mut d, s.url("/x.zip"), PAGE);
    let x = d.until("a standstill", |all| all[0].state == State::Paused).remove(0);
    std::thread::sleep(Duration::from_millis(500));
    let done = d.get(id).done;
    assert!((MB as u64..2 * MB as u64 + 1).contains(&done) && x.asks, "{done}");
    d.settings(json!({ "fetch_while_asking": 0 }));
    let look = from_browser(&mut d, s.url("/y.zip"), PAGE);
    let all = d.until("another standstill", |all| {
        all.iter().any(|x| x.id == look && x.state == State::Paused)
    });
    let y = all.iter().find(|x| x.id == look).unwrap();
    assert_eq!(
        (y.total, y.file.as_deref()),
        (Some(SIZE as u64), Some(p.dir.join("y.zip").as_path()))
    );
    assert!(y.done < MB as u64, "{}", y.done);
    rate.store(0, SeqCst);
    for id in [id, look] {
        d.call(decide(id, Decision::Download, None, None));
    }
    d.until("both", all_done);
    for name in ["x.zip", "y.zip"] {
        assert!(std::fs::read(p.dir.join(name)).unwrap() == body(), "{name}");
    }
}

#[test]
fn when_to_ask() {
    let p = Place::new("when");
    let s = site(Arc::default());
    let mut d = p.start();
    let other = p.dir.join("Zips");
    let asked = |d: &mut Daemon, path: &str, page: &str| {
        let id = from_browser(d, s.url(path), page);
        d.get(id).asks
    };
    assert!(asked(&mut d, "/1.zip", PAGE), "always, at first");
    d.settings(json!({ "ask": "never" }));
    assert!(!asked(&mut d, "/2.zip", PAGE));
    d.settings(json!({ "ask": "large", "ask_above": SIZE }));
    assert!(!asked(&mut d, "/3.zip", PAGE));
    d.settings(json!({ "ask_above": SIZE - 1 }));
    assert!(asked(&mut d, "/4.zip", PAGE));

    d.settings(json!({ "ask": "new" }));
    let id = from_browser(&mut d, s.url("/5.zip"), PAGE);
    d.call(decide(id, Decision::Download, Some(&other), None));
    let known = from_browser(&mut d, s.url("/6.zip"), "https://example.org/another");
    assert_eq!((d.get(known).asks, d.get(known).dir), (false, other.clone()));
    assert!(asked(&mut d, "/7.pdf", PAGE), "another kind");
    assert!(asked(&mut d, "/8.zip", "https://example.com/"), "another site");

    d.settings(json!({ "ask": "always" }));
    let id = from_browser(&mut d, s.url("/9.zip"), PAGE);
    d.call(Request::Decide {
        id,
        answer: Decision::Download,
        place: Destination::default(),
        always: true,
        files: None,
    });
    assert!(!asked(&mut d, "/10.zip", PAGE));
    assert!(asked(&mut d, "/11.pdf", PAGE));
    let id = d.add(s.url("/12.pdf"), &p.dir);
    assert!(!d.get(id).asks);
}

#[test]
#[cfg(windows)]
fn a_file_has_the_permissions_of_its_folder() {
    let p = Place::new("permissions");
    let s = site(Arc::default());
    let icacls = |path: &Path, args: &[&str]| {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).replace(&*path.to_string_lossy(), "")
    };
    let shared = p.dir.join("Shared");
    std::fs::create_dir(&shared).unwrap();
    let user = format!("*{}", qldm_ipc::pipe::user_sid().unwrap());
    icacls(
        &shared,
        &[
            "/inheritance:r",
            "/grant",
            &format!("{user}:(OI)(CI)F"),
            "/grant",
            "*S-1-1-0:(OI)(CI)R",
        ],
    );
    let mut d = p.start();
    d.add(s.url("/x.zip"), &shared);
    d.until("the file", all_done);
    std::fs::write(shared.join("new.txt"), "made here").unwrap();
    let list = |name: &str| {
        let text = icacls(&shared.join(name), &[]);
        let mut entries: Vec<String> = text
            .lines()
            .filter(|l| l.contains(":("))
            .map(|l| l.trim().into())
            .collect();
        entries.sort();
        entries
    };
    assert_eq!(list("x.zip"), list("new.txt"));
    assert!(list("x.zip").len() == 2, "{:?}", list("x.zip"));
}

#[test]
fn a_file_that_cannot_get_to_its_folder_is_kept_until_it_can() {
    let p = Place::new("stuck");
    let s = site(Arc::new(AtomicUsize::new(3 * MB)));
    let mut d = p.start();
    let goal = p.dir.join("goal");
    let id = d.add(s.url("/x.zip"), &goal);
    d.until("some of it", |all| all[0].done > 0);
    std::fs::remove_dir(&goal).unwrap();
    std::fs::write(&goal, "in the way").unwrap();
    let x = d.until("the failure", |all| all[0].state == State::Failed).remove(0);
    assert!(
        x.error.as_ref().is_some_and(|e| e.contains("moved to its folder")),
        "{x:?}"
    );
    d.call(Request::ClearFinished);
    d.kill();
    let mut d = p.start();
    assert_eq!(d.get(id).state, State::Failed);
    let asked = s.asked();
    std::fs::remove_file(&goal).unwrap();
    d.call(Request::Resume(Which::Ids(vec![id])));
    let x = d.until("the file", all_done).remove(0);
    assert!(std::fs::read(x.file.unwrap()).unwrap() == body());
    assert_eq!((s.asked(), x.error), (asked, None));
    assert!(p.work().is_empty());
}

#[test]
fn unfinished_files_outlive_the_list() {
    let p = Place::new("leftovers");
    let rate = Arc::new(AtomicUsize::new(MB / 8));
    let s = site(rate.clone());
    let mut d = p.start();
    d.add(s.url("/x.zip"), &p.dir);
    d.add(s.url("/y.zip"), &p.dir);
    d.until("a journal of each", |all| {
        all.iter()
            .all(|x| x.done > 0 && x.work.as_ref().is_some_and(|w| files(w).len() >= 3))
    });
    // The progress is saved every two seconds, or less often on a slow drive.
    let is_saved = |work: &PathBuf| {
        let mut journals = files(work)
            .into_iter()
            .filter(|f| f.extension().is_some_and(|e| e == "json"));
        journals.any(|f| {
            let text = std::fs::read(f).unwrap_or_default();
            let journal: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
            let pieces = journal["pieces"].as_array();
            pieces.is_some_and(|all| all.iter().any(|p| p["done"].as_u64() > Some(0)))
        })
    };
    let works = p.work();
    assert_eq!(works.len(), 2);
    d.until("the progress to be saved", |_| works.iter().all(is_saved));
    d.kill();
    for file in ["qldm.db", "qldm.db-wal", "qldm.db-shm"] {
        let _ = std::fs::remove_file(p.data.join(file));
    }
    let mut d = p.start();
    assert!(d.list().is_empty());
    let left = |d: &mut Daemon| match d.call(Request::Leftovers) {
        Reply::Leftovers(l) => l,
        _ => panic!(),
    };
    let found = left(&mut d);
    let names: Vec<_> = found.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["x.zip", "y.zip"]);
    d.call(Request::RemoveLeftovers(vec![p.dir.to_path_buf()]));
    assert!(p.dir.exists() && d.client.call(Request::Adopt(p.dir.to_path_buf())).is_err());
    d.call(Request::RemoveLeftovers(vec![found[1].folder.clone()]));
    assert!(!found[1].folder.exists());
    let Reply::Download(x) = d.call(Request::Adopt(found[0].folder.clone())) else {
        panic!()
    };
    assert!(x.state == State::Paused && x.done > 0, "{x:?}");
    assert!(left(&mut d).is_empty());
    rate.store(0, SeqCst);
    d.call(Request::Resume(Which::All));
    d.until("the file", all_done);
    assert!(std::fs::read(p.dir.join("x.zip")).unwrap() == body());
    assert!(p.work().is_empty());
}

#[test]
fn the_three_places_for_unfinished_files() {
    let p = Place::new("places");
    let rate = Arc::new(AtomicUsize::new(MB));
    let s = site(rate.clone());
    let mut d = p.start();
    let one = p.data.join("one");
    let mut parents = Vec::new();
    for (i, settings) in [
        json!({}),
        json!({"work": "one_folder", "work_dir": one}),
        json!({"work": "destination"}),
    ]
    .into_iter()
    .enumerate()
    {
        d.settings(settings);
        let id = d.add(s.url(&format!("/{i}.zip")), &p.dir);
        d.until("its folder", |all| all.iter().any(|x| x.id == id && x.work.is_some()));
        parents.push(d.get(id).work.unwrap().parent().unwrap().to_path_buf());
    }
    assert_eq!(parents, [p.data.join("work"), one.clone(), p.dir.join(".qldm-work")]);
    assert!(
        d.client
            .call(Request::ChangeSettings(
                json!({"work_dir": null, "work": "one_folder"})
                    .as_object()
                    .unwrap()
                    .clone()
            ))
            .is_err()
    );
    rate.store(0, SeqCst);
    d.until("all", all_done);
    assert_eq!(files(&p.dir).len(), 3, "{:?}", files(&p.dir));
    assert!(files(&one).is_empty());
}
