#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use qldm_engine::{Hosts, Ledger, Limit, Phase, part_of};
use qldm_ipc::video::{Kind, Page, Wish};
use qldm_video::job::Common;
use qldm_video::{Job, Looker, Order, Programs, programs, tidy_up};
use serde_json::{Value, json};
use testkit::{Asked, Folder, MB, Serve, Server, folder, media, send_file, send_page, send_plain, send_status};

const ARCHIVE: &[u8] = include_bytes!("files/small.zip");
const COVER: &[u8] = b"\xFF\xD8\xFF\xE0 a picture";

fn stand_in() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let mut places = test.ancestors().map(|a| a.join("examples/stand-in.exe"));
    places
        .find(|p| p.exists())
        .expect("the stand-in is missing: run all tests of the package, or --examples too")
}

fn picture() -> Vec<u8> {
    media::picture(5 * MB)
}

fn sound() -> Vec<u8> {
    media::sound(MB)
}

fn stream() -> Vec<u8> {
    media::stream(3 * MB)
}

#[derive(Default)]
struct Trouble {
    looks: AtomicUsize,
    strict: AtomicBool,
    rate: AtomicUsize,
    quick_allowed: AtomicUsize,
    no_subtitles: AtomicBool,
    seen: Mutex<Vec<String>>,
    ranges: Mutex<Vec<String>>,
}

fn site(trouble: &Arc<Trouble>) -> Server {
    let t = trouble.clone();
    let (picture, sound, stream) = (picture(), sound(), stream());
    Server::start(move |asked, out| {
        let base = format!("http://{}", asked.headers.get("host").cloned().unwrap_or_default());
        let path = asked.path.as_str();
        if path.starts_with("/watch") {
            if !asked.headers.contains_key("x-command-line") {
                return send_page(
                    out,
                    "<!doctype html><title>A page</title><p>Nothing to see for a simple reader.",
                );
            }
            let n = t.looks.fetch_add(1, SeqCst) + 1;
            t.seen.lock().unwrap().push(format!("{:?}", asked.headers));
            if path == "/watch/scripts" {
                std::thread::sleep(Duration::from_millis(300));
                let mut all = page(path, &base, n);
                if asked.headers["x-command-line"].contains("player_skip=js") {
                    let formats = all["formats"].as_array_mut().unwrap();
                    formats.remove(0);
                    for f in formats {
                        f["url"] = format!("{}&quick", f["url"].as_str().unwrap()).into();
                    }
                }
                return send_page(out, &all.to_string());
            }
            return send_page(out, &page(path, &base, n).to_string());
        }
        let how = Serve {
            etag: Some("\"1\""),
            rate: t.rate.load(SeqCst),
            ..Default::default()
        };
        if let Some(range) = asked.headers.get("range") {
            t.ranges.lock().unwrap().push(range.clone());
        }
        let small = asked.headers.get("range").is_some_and(|r| r == "bytes=0-0");
        if path.ends_with("&quick") && !small {
            let left = t.quick_allowed.try_update(SeqCst, SeqCst, |n| n.checked_sub(1));
            if left.is_err() {
                return send_status(out, 403);
            }
        }
        let old = path
            .split_once("?n=")
            .is_some_and(|(_, n)| n.trim_end_matches("&quick") != t.looks.load(SeqCst).to_string());
        match path.split('?').next().unwrap() {
            _ if old && t.strict.load(SeqCst) => send_status(out, 403),
            "/p.mp4" | "/whole.mp4" => {
                assert!(cookies_fit(asked), "{:?}", asked.headers);
                send_file(asked, out, &picture, how)
            }
            "/s.m4a" => send_file(asked, out, &sound, how),
            "/files.zip" => send_file(asked, out, ARCHIVE, how),
            "/cover.jpg" => send_plain(out, COVER, 0),
            "/list.m3u8" => send_plain(out, b"#EXTM3U\n#EXTINF:4,\n0.ts\n#EXTINF:4,\n1.ts\n#EXT-X-ENDLIST\n", 0),
            "/0.ts" => send_plain(out, &stream[..MB], how.rate),
            "/1.ts" => send_plain(out, &stream[MB..], how.rate),
            "/en.vtt" if !t.no_subtitles.load(SeqCst) => {
                send_plain(out, b"WEBVTT\n\n00:00.500 --> 00:01.000\nhello there\n", 0)
            }
            "/html.mp4" => send_page(out, "<html>please sign in</html>"),
            "/broken.mp4" => send_plain(out, b"BROKEN file", 0),
            _ => send_status(out, 404),
        }
    })
}

fn cookies_fit(asked: &Asked) -> bool {
    asked.headers.get("cookie").map(String::as_str) == Some("pass=1")
        && asked.headers.get("user-agent").map(String::as_str) == Some("Player")
}

fn page(path: &str, base: &str, n: usize) -> Value {
    let file = |id: &str, name: &str, ext: &str, v: &str, a: &str, size: usize| {
        json!({"format_id": id, "url": format!("{base}/{name}?n={n}"), "ext": ext, "protocol": "http", "vcodec": v, "acodec": a,
               "height": if v == "none" { Value::Null } else { json!(720) }, "filesize": size,
               "http_headers": {"User-Agent": "Player"}, "cookies": "pass=1; Domain=127.0.0.1; Path=/"})
    };
    let formats = match path {
        "/watch/whole" | "/watch/whole-chapters" => json!([file("w", "whole.mp4", "mp4", "avc1", "mp4a", 5 * MB)]),
        "/watch/html" => json!([file("w", "html.mp4", "mp4", "avc1", "mp4a", 5 * MB)]),
        "/watch/broken" => json!([
            file("w", "broken.mp4", "mp4", "avc1", "none", 11),
            file("s", "s.m4a", "m4a", "none", "mp4a", MB)
        ]),
        "/watch/huge" => json!([file("w", "whole.mp4", "mp4", "avc1", "mp4a", 1 << 60)]),
        "/watch/scripts" => json!([
            file("rare", "s.m4a", "m4a", "none", "mp4a.40.2", MB),
            file("s", "s.m4a", "m4a", "none", "mp4a.40.2", MB),
            file("p", "p.mp4", "mp4", "avc1", "none", 5 * MB)
        ]),
        "/watch/stream" => json!([{"format_id": "h", "url": format!("{base}/list.m3u8?n={n}"), "ext": "mp4",
                                   "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "mp4a", "height": 720}]),
        _ => json!([
            file("s", "s.m4a", "m4a", "none", "mp4a.40.2", MB),
            file("p", "p.mp4", "mp4", "avc1", "none", 5 * MB)
        ]),
    };
    let mut all = json!({"_type": "video", "title": "A: film?", "duration": 60, "formats": formats, "webpage_url": format!("{base}{path}"),
           "subtitles": {"en": [{"ext": "vtt", "url": format!("{base}/en.vtt"), "name": "English"}]}});
    if path.ends_with("chapters") {
        all["duration"] = 2.into();
        all["uploader"] = "Someone".into();
        all["chapters"] = json!([
            {"start_time": 0, "end_time": 1.6, "title": "Start"},
            {"start_time": 1.6, "end_time": 2.0, "title": "End"},
        ]);
        all["thumbnails"] = json!([
            {"url": format!("{base}/cover.jpg")},
            {"url": format!("{base}/missing.jpg")},
            {"url": format!("{base}/cover.webp"), "width": 640},
            {"url": format!("{base}/large.jpg"), "width": 4000},
        ]);
    }
    all
}

struct Place {
    dir: Folder,
    common: Common,
    trouble: Arc<Trouble>,
    site: Server,
    told: Arc<Told>,
}

#[derive(Default)]
struct Told(Mutex<Vec<String>>);

impl Ledger for Told {
    fn placed(&self, target: &Path) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("placed {}", target.file_name().unwrap().display()));
        Ok(())
    }
    fn finished(&self, file: &Path, size: u64) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("finished {} {size}", file.file_name().unwrap().display()));
        Ok(())
    }
}

impl Place {
    fn new(test: &str) -> Place {
        let dir = folder("video-job", test);
        testkit::stand_in::install(&stand_in(), &dir.join("programs"));
        let looker = Arc::new(Looker::new(Programs::new(&dir.join("programs"), &dir)));
        let trouble = Arc::new(Trouble::default());
        Place {
            common: Common {
                looker,
                bandwidth: Limit::new(0),
                hosts: Hosts::new(0),
                converter: stand_in(),
                decorates: true,
            },
            site: site(&trouble),
            trouble,
            told: Arc::default(),
            dir,
        }
    }

    fn files(&self) -> PathBuf {
        self.dir.join("files")
    }

    fn order(&self, path: &str, wish: Wish) -> Order {
        Order {
            page: Page {
                url: self.site.url(path),
                ..Default::default()
            },
            wish,
            dir: self.files(),
            name: None,
            list: None,
            connections: 4,
            ledger: Some(self.told.clone()),
        }
    }

    fn start(&self, path: &str, wish: Wish) -> Job {
        let job = Job::paused(self.order(path, wish), self.common.clone());
        job.resume();
        job
    }

    fn forget(&mut self) {
        self.common.looker = Arc::new(Looker::new(self.common.looker.programs.clone()));
    }

    fn names(&self) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(self.files())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    }
}

fn until(job: &Job, what: impl Fn(&qldm_video::Status) -> bool) {
    let began = Instant::now();
    while !what(&job.status()) {
        assert!(began.elapsed() < Duration::from_secs(20), "{:?}", job.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn picture_sound_and_subtitles_become_one_file() {
    let p = Place::new("join");
    let job = p.start(
        "/watch/1",
        Wish {
            subtitles: vec!["en".into()],
            ..Default::default()
        },
    );
    let end = job.wait();
    let file = p.files().join("A_ film_.mp4");
    assert_eq!(end.phase, Phase::Done(file.clone()), "{end:?}");
    media::check(&file);
    let size = std::fs::metadata(&file).unwrap().len();
    assert_eq!((end.done, end.total, end.about), (size, Some(size), false));
    let bytes = std::fs::read(&file).unwrap();
    let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(has("hello there") && has("English") && has("A: film?"));
    assert!(
        end.note.as_ref().is_some_and(|n| n.contains("0:02, expected 1:00")),
        "{end:?}"
    );
    assert_eq!(p.names(), ["A_ film_.mp4"], "nothing is left over");
    assert_eq!(
        *p.told.0.lock().unwrap(),
        [
            "placed A_ film_.mp4".to_string(),
            format!("finished A_ film_.mp4 {size}")
        ]
    );
    let zone = std::fs::read_to_string(format!("{}:Zone.Identifier", file.display())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");

    let again = p.start("/watch/1", Wish::default());
    assert_eq!(again.wait().phase, Phase::Done(p.files().join("A_ film_ (2).mp4")));
}

#[test]
fn a_single_file_is_taken_as_it_is_and_a_stream_is_put_into_a_file() {
    let p = Place::new("single");
    let end = p.start("/watch/whole", Wish::default()).wait();
    let Phase::Done(file) = &end.phase else {
        panic!("{end:?}")
    };
    assert!(std::fs::read(file).unwrap() == picture());

    let end = p.start("/watch/stream", Wish::default()).wait();
    let Phase::Done(file) = &end.phase else {
        panic!("{end:?}")
    };
    media::check(file);

    let end = p
        .start(
            "/watch/1",
            Wish {
                kind: Kind::Audio,
                ext: "mp3".into(),
                ..Default::default()
            },
        )
        .wait();
    assert_eq!(end.phase, Phase::Done(p.files().join("A_ film_.mp3")), "{end:?}");
    let mp3 = std::fs::read(p.files().join("A_ film_.mp3")).unwrap();
    assert!(
        mp3.starts_with(b"ID3") && (44_000..56_000).contains(&mp3.len()),
        "{}",
        mp3.len()
    );
    assert_eq!(p.names().iter().filter(|n| n.ends_with(".qlpart")).count(), 0);
}

#[test]
fn pause_restart_and_links_that_ran_out() {
    let mut p = Place::new("restart");
    p.trouble.rate.store(MB / 2, SeqCst);
    let job = p.start("/watch/1", Wish::default());
    until(&job, |s| s.done > MB as u64);
    let s = job.status();
    assert_eq!((s.total, s.about), (Some(6 * MB as u64), false), "{s:?}");
    assert!(s.segments.last().is_some_and(|l| l.end == 6 * MB as u64), "{s:?}");
    job.pause();
    assert_eq!(job.wait().phase, Phase::Paused);
    let there = job.status().done;
    let target = job.target().unwrap();
    drop(job);

    p.forget();
    p.trouble.strict.store(true, SeqCst);
    p.trouble.looks.fetch_add(5, SeqCst);
    p.trouble.rate.store(0, SeqCst);
    let job = Job::restore(&target, p.order("/watch/1", Wish::default()), p.common.clone()).unwrap();
    let s = job.status();
    assert_eq!((s.phase, s.done, s.total), (Phase::Paused, there, Some(6 * MB as u64)));
    job.resume();
    assert_eq!(job.wait().phase, Phase::Done(target.clone()));
    media::check(&target);
}

fn careful(p: &Place) -> Looker {
    let mut looker = Looker::new(p.common.looker.programs.clone());
    looker.is_careful = |_| true;
    looker
}

#[test]
fn a_site_with_slow_scripts_is_asked_without_them_first() {
    let p = Place::new("scripts");
    p.trouble.quick_allowed.store(100, SeqCst);
    let looker = careful(&p);
    let page = p.order("/watch/scripts", Wish::default()).page;
    let look = |wanted: &[&str]| {
        let wanted: Vec<String> = wanted.iter().map(|w| w.to_string()).collect();
        let video = looker.look(&page, Duration::from_secs(60), &wanted, &|| false).unwrap();
        (video.formats.len(), p.trouble.looks.load(SeqCst))
    };
    std::thread::scope(|scope| {
        let all = [(); 4].map(|_| scope.spawn(|| look(&[])));
        assert_eq!(all.map(|t| t.join().unwrap()), [(2, 1); 4]);
    });
    assert_eq!(look(&["p", "s"]), (2, 1), "it is known already");
    assert_eq!(look(&["rare"]), (3, 3), "once more without, then with them");
    assert_eq!(look(&[]), (3, 3), "and now everything is known");
}

#[test]
fn a_video_is_shown_before_its_addresses_are_checked() {
    let p = Place::new("unchecked");
    let looker = careful(&p);
    let page = p.order("/watch/scripts", Wish::default()).page;
    let find = || {
        let video = looker.find(page.clone(), &|| false).unwrap();
        (video.formats.len(), video.unchecked, p.trouble.looks.load(SeqCst))
    };
    assert_eq!(find(), (2, true, 1));
    // The server refuses the addresses, so the other ones replace them.
    looker.check(page.clone(), &|| false);
    assert_eq!(find(), (3, false, 2));
    looker.check(page.clone(), &|| false);
    assert_eq!(find(), (3, false, 2), "checked only once");

    let looker = careful(&p);
    p.trouble.quick_allowed.store(100, SeqCst);
    looker.find(page.clone(), &|| false).unwrap();
    looker.check(page.clone(), &|| false);
    assert_eq!(looker.find(page.clone(), &|| false).unwrap().formats.len(), 2);
}

#[test]
fn refused_addresses_of_the_quick_look_lead_to_the_thorough_one() {
    let mut p = Place::new("refused");
    let looker = careful(&p);
    let page = p.order("/watch/scripts", Wish::default()).page;
    let video = looker.look(&page, Duration::from_secs(60), &[], &|| false).unwrap();
    assert_eq!(
        (video.formats.len(), p.trouble.looks.load(SeqCst)),
        (3, 2),
        "seen while looking"
    );

    p.trouble.quick_allowed.store(1, SeqCst);
    p.trouble.looks.store(0, SeqCst);
    p.common.looker = Arc::new(careful(&p));
    let job = p.start("/watch/scripts", Wish::default());
    let Phase::Done(file) = job.wait().phase else {
        panic!("{:?}", job.status().phase)
    };
    media::check(&file);
    assert_eq!(
        p.trouble.looks.load(SeqCst),
        2,
        "one thorough look for picture and sound together"
    );
}

#[test]
fn cancelled_ones_leave_nothing() {
    let p = Place::new("cancel");
    p.trouble.rate.store(MB / 4, SeqCst);
    let job = p.start("/watch/1", Wish::default());
    until(&job, |s| s.done > 0);
    job.cancel();
    assert_eq!(job.wait().phase, Phase::Cancelled);
    assert!(p.names().is_empty(), "{:?}", p.names());

    let job = p.start("/watch/stream", Wish::default());
    until(&job, |s| s.done > 0);
    job.pause();
    job.wait();
    assert_eq!(p.names().len(), 1);
    job.cancel();
    assert_eq!(job.wait().phase, Phase::Cancelled);
    assert!(p.names().is_empty(), "{:?}", p.names());
}

#[test]
fn failures_say_why_and_can_be_tried_again() {
    let p = Place::new("failures");
    let why = |path: &str| match p.start(path, Wish::default()).wait().phase {
        Phase::Failed(why) => why,
        other => panic!("{other:?}"),
    };
    assert!(why("/watch/html").contains("web page"));
    assert!(why("/watch/broken").contains("this file type is not supported"));
    assert!(why("/watch/huge").contains("not enough disk space"));

    p.trouble.no_subtitles.store(true, SeqCst);
    let end = p
        .start(
            "/watch/1",
            Wish {
                subtitles: vec!["en".into()],
                ..Default::default()
            },
        )
        .wait();
    assert!(matches!(end.phase, Phase::Done(_)), "{end:?}");
    assert!(
        end.note
            .is_some_and(|n| n.contains("Subtitles not available (English)"))
    );

    std::fs::remove_dir_all(p.dir.join("programs")).unwrap();
    assert!(why("/watch/another").contains("reinstall QLDM"));
}

#[test]
fn what_the_browser_said_is_used_and_not_on_a_command_line() {
    let p = Place::new("cookies");
    let mut page = Page {
        url: p.site.url("/watch/1"),
        ..Default::default()
    };
    p.common.looker.remember(Page {
        cookie: Some("sid=it's s3cret; b=2".into()),
        user_agent: Some("Browser/1".into()),
        ..page.clone()
    });
    page = p.common.looker.completed(page);
    p.common.looker.look(&page, Duration::ZERO, &[], &|| false).unwrap();
    let seen = p.trouble.seen.lock().unwrap().join("\n");
    assert!(
        seen.contains("sid=it's s3cret; b=2") && seen.contains("Browser/1"),
        "{seen}"
    );
    assert_eq!(seen.matches("s3cret").count(), 1, "only as the cookie: {seen}");
}

#[test]
fn a_crash_after_the_rename_is_finished_later() {
    let p = Place::new("renamed");
    let job = p.start("/watch/whole", Wish::default());
    let Phase::Done(file) = job.wait().phase else { panic!() };
    let folder = part_of(&file);
    std::fs::create_dir(&folder).unwrap();
    let url = p.site.url("/watch/whole");
    let journal = json!({"version": 1, "url": url, "title": "t", "seconds": 1.0, "kind": "video", "ext": "mp4", "as_it_is": true,
        "tracks": [{"file": "picture.mp4", "format": "w", "whole": true, "bytes": 5}], "subtitles": [],
        "finished_as": ["A_ film_.mp4", 5 * MB]});
    std::fs::write(folder.join("job.json"), journal.to_string()).unwrap();
    let job = Job::restore(&file, p.order("/watch/whole", Wish::default()), p.common.clone()).unwrap();
    assert_eq!(job.phase(), Phase::Done(file.clone()));
    assert!(!folder.exists());

    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("job.json"), journal.to_string()).unwrap();
    tidy_up(&file, "http://another/", &file);
    assert!(folder.exists(), "another video's folder stays");
    tidy_up(&file, &url, &file);
    assert!(!folder.exists() && file.exists());

    std::fs::create_dir(&folder).unwrap();
    let evil = journal.to_string().replace("picture.mp4", "../../x.mp4");
    std::fs::write(folder.join("job.json"), evil).unwrap();
    let job = Job::restore(&file, p.order("/watch/whole", Wish::default()), p.common.clone()).unwrap();
    assert_eq!(job.phase(), Phase::Paused);
}

#[test]
fn without_any_other_program() {
    let p = Place::new("alone");
    std::fs::remove_dir_all(p.dir.join("programs")).unwrap();
    let stream = stream();
    let site = Server::start(move |asked, out| {
        match asked.path.split('?').next().unwrap() {
        "/page" => send_page(
            out,
            "<!doctype html><meta property='og:title' content='Holiday &amp; sea'><video></video>\
             <script>play(\"\\/v\\/master.m3u8?a=1\\u0026b=2\")</script>",
        ),
        "/files" => send_page(
            out,
            "<!doctype html><title>Two sizes</title><video><source src=small.mp4 size=360><source src=big.mp4 size=720></video>",
        ),
        "/empty" => send_page(out, "<!doctype html><title>Nothing</title>"),
        "/v/master.m3u8" => send_plain(
            out,
            b"#EXTM3U\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"de.m3u8\"\n\
              #EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=1280x720,CODECS=\"avc1.64,mp4a.40.2\",SUBTITLES=\"s\"\nhigh.m3u8\n",
            0,
        ),
        "/v/high.m3u8" => send_plain(out, b"#EXTM3U\n#EXTINF:1,\n0.ts\n#EXTINF:1,\n1.ts\n#EXT-X-ENDLIST\n", 0),
        "/v/de.m3u8" => send_plain(out, b"#EXTM3U\n#EXTINF:1,\n0.vtt\n#EXTINF:1,\n1.vtt\n#EXT-X-ENDLIST\n", 0),
        "/v/0.vtt" => send_plain(out, "WEBVTT\n\n00:00.000 --> 00:01.500\nGrüße\n".as_bytes(), 0),
        "/v/1.vtt" => send_plain(out, "WEBVTT\n\n00:00.000 --> 00:01.500\nGrüße\n\n00:01.500 --> 00:02.000\nEnde\n".as_bytes(), 0),
        "/v/0.ts" => send_plain(out, &stream[..MB], 0),
        "/v/1.ts" => send_plain(out, &stream[MB..], 0),
        "/small.mp4" => send_plain(out, &media::picture(MB), 0),
        "/big.mp4" => send_file(asked, out, &media::picture(2 * MB), Serve::default()),
        _ => send_status(out, 404),
    }
    });
    let order = |path: &str, wish: Wish| Order {
        page: Page {
            url: site.url(path),
            ..Default::default()
        },
        ..p.order("/", wish)
    };
    let wish = Wish {
        subtitles: vec!["de".into()],
        ..Default::default()
    };
    let video = p
        .common
        .looker
        .find(order("/page", wish.clone()).page, &|| false)
        .unwrap();
    let found = qldm_video::choose::found(&video);
    assert_eq!((found.title.as_str(), found.seconds), ("Holiday & sea", Some(2.0)));
    assert_eq!(
        (found.choices[0].height, found.choices[0].codec.as_str()),
        (Some(720), "H.264")
    );
    assert_eq!(found.subtitles[0].name, "Deutsch");
    let job = Job::paused(order("/page", wish), p.common.clone());
    job.resume();
    let file = p.files().join("Holiday & sea.mp4");
    assert_eq!(job.wait().phase, Phase::Done(file.clone()));
    media::check(&file);
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(
        bytes.windows(7).filter(|w| *w == "Grüße".as_bytes()).count(),
        1,
        "once, not in both parts"
    );

    let sizes = p
        .common
        .looker
        .look(&order("/files", Wish::default()).page, Duration::ZERO, &[], &|| false)
        .unwrap();
    let found = qldm_video::choose::found(&sizes);
    let heights: Vec<_> = found.choices.iter().map(|c| (c.height, c.bytes)).collect();
    assert_eq!(
        heights[..2],
        [(Some(720), Some(2 * MB as u64)), (Some(360), Some(MB as u64))]
    );
    let job = Job::paused(
        order(
            "/files",
            Wish {
                height: Some(400),
                ..Default::default()
            },
        ),
        p.common.clone(),
    );
    job.resume();
    assert_eq!(job.wait().phase, Phase::Done(p.files().join("Two sizes.mp4")));
    assert_eq!(
        std::fs::metadata(p.files().join("Two sizes.mp4")).unwrap().len(),
        MB as u64
    );

    let why = p
        .common
        .looker
        .look(&order("/empty", Wish::default()).page, Duration::ZERO, &[], &|| false)
        .unwrap_err()
        .why;
    assert_eq!(why, programs::NOT_THERE);
}

fn has(file: &Path, text: &[u8]) -> bool {
    std::fs::read(file).unwrap().windows(text.len()).any(|w| w == text)
}

#[test]
fn chapters_and_a_cover_are_added() {
    let mut p = Place::new("chapters");
    for (path, kind, ext) in [
        ("/watch/chapters", Kind::Video, "mp4"),
        ("/watch/whole-chapters", Kind::Video, "mp4"),
        ("/watch/chapters", Kind::Audio, "m4a"),
    ] {
        let wish = Wish {
            kind,
            ext: ext.into(),
            ..Default::default()
        };
        let end = p.start(path, wish).wait();
        let Phase::Done(file) = &end.phase else {
            panic!("{end:?}")
        };
        assert_eq!(end.note, None);
        for text in [COVER, b"Start", b"End", b"Someone"] {
            assert!(has(file, text), "{path} {ext}");
        }
        if path == "/watch/chapters" && kind == Kind::Video {
            media::check(file);
        }
    }
    p.common.decorates = false;
    let end = p.start("/watch/whole-chapters", Wish::default()).wait();
    let Phase::Done(file) = &end.phase else {
        panic!("{end:?}")
    };
    assert!(
        std::fs::read(file).unwrap() == picture(),
        "without them it is taken as it is"
    );
}

#[test]
fn only_a_part_is_downloaded() {
    let p = Place::new("part");
    let wish = |kind, from, to| Wish {
        kind,
        part: Some((from, to)),
        ext: if kind == Kind::Audio { "mp3" } else { "mp4" }.into(),
        ..Default::default()
    };
    for (path, wish, name) in [
        ("/watch/chapters", wish(Kind::Video, 1.6, 2.0), "A_ film_ - End.mp4"),
        (
            "/watch/whole-chapters",
            wish(Kind::Video, 1.6, 1.8),
            "A_ film_ (00.01-00.01).mp4",
        ),
        (
            "/watch/chapters",
            wish(Kind::Audio, 1.6, 9.0),
            "A_ film_ (00.01-00.02).mp3",
        ),
    ] {
        p.trouble.ranges.lock().unwrap().clear();
        let end = p.start(path, wish).wait();
        let file = p.files().join(name);
        assert_eq!(end.phase, Phase::Done(file.clone()), "{end:?}");
        assert_eq!(end.note, None);
        assert!(std::fs::metadata(&file).unwrap().len() < 30_000);
        let ranges = p.trouble.ranges.lock().unwrap();
        for range in ranges.iter().filter(|r| *r != "bytes=0-1048575") {
            let end = range.rsplit_once('-').and_then(|(_, n)| n.parse::<usize>().ok());
            assert!(end.is_some_and(|n| n < 20_000), "{path}: {ranges:?}");
        }
    }
    let end = p.start("/watch/chapters", wish(Kind::Video, 5.0, 9.0)).wait();
    assert!(
        matches!(&end.phase, Phase::Failed(why) if why.contains("outside")),
        "{end:?}"
    );
}

#[test]
fn a_part_of_a_stream() {
    let p = Place::new("part-stream");
    let wish = Wish {
        part: Some((0.0, 1.0)),
        ..Default::default()
    };
    let end = p.start("/watch/stream", wish).wait();
    assert!(matches!(&end.phase, Phase::Done(_)), "{end:?}");
    let asked = p.trouble.seen.lock().unwrap().len();
    assert_eq!(asked, 1);
}

#[test]
fn single_files_of_an_archive() {
    let p = Place::new("archive");
    let source = qldm_engine::Source {
        url: p.site.url("/files.zip"),
        ..Default::default()
    };
    let all = qldm_video::zip::list(source).map_err(|e| e.why).unwrap();
    let names: Vec<_> = all.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["notes/tides.txt", "charts/north.bin", "LICENSE"]);
    let wish = |i: usize| Wish {
        title: Some(all[i].file_name().into()),
        member: Some(all[i].clone()),
        ..Default::default()
    };
    for (i, member) in all.iter().enumerate() {
        let end = p.start("/files.zip", wish(i)).wait();
        let file = p.files().join(member.file_name());
        assert_eq!(end.phase, Phase::Done(file.clone()), "{end:?}");
        assert_eq!(std::fs::metadata(file).unwrap().len(), member.size);
    }
    let text = std::fs::read_to_string(p.files().join("tides.txt")).unwrap();
    assert!(text.starts_with("High water at noon.\nHigh"));
    assert_eq!(p.trouble.looks.load(SeqCst), 0, "no page is read");

    let mut changed = wish(0);
    changed.member.as_mut().unwrap().at += 1;
    let end = p.start("/files.zip", changed).wait();
    assert!(
        matches!(&end.phase, Phase::Failed(why) if why.contains("changed")),
        "{end:?}"
    );
}
