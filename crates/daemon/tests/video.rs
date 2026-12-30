mod common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::{Daemon, all_done, files, start};
use qldm_ipc::video::{InList, Kind, Known, KnownFormat, Page, Wish};
use qldm_ipc::{Code, Error, NewDownload, Reply, Request, State};
use serde_json::json;
use testkit::{Folder, MB, Serve, Server, folder, media, send_file, send_page, send_plain, send_status};

fn site() -> Server {
    site_at(2 * MB)
}

fn site_at(rate: usize) -> Server {
    let looks = AtomicUsize::new(0);
    Server::start(move |asked, out| {
        let base = format!("http://{}", asked.headers["host"]);
        let signed_in = asked.headers.get("cookie").map(String::as_str) == Some("sid=s3cret");
        let (path, query) = asked.path.split_once('?').unwrap_or((&asked.path, ""));
        let file = |id: &str,
                    name: &str,
                    ext: &str,
                    v: &str,
                    a: &str,
                    height: Option<u32>,
                    protocol: &str,
                    size: usize| {
            json!({"format_id": id, "url": format!("{base}/{name}?{}", looks.load(SeqCst)), "ext": ext, "protocol": protocol,
                   "vcodec": v, "acodec": a, "height": height, "filesize": size})
        };
        let is_page = matches!(path, "/v" | "/h" | "/v2" | "/l" | "/slow" | "/e") || path.starts_with("/series");
        match path {
            _ if is_page && !asked.headers.contains_key("x-command-line") => send_page(out, "<!doctype html><p>Hello"),
            "/v" | "/h" | "/v2" if !signed_in => send_page(out, "ERROR: [site] 1: Sign in to see this"),
            "/v" | "/v2" | "/slow" => {
                if path == "/slow" {
                    std::thread::sleep(Duration::from_millis(1500));
                }
                looks.fetch_add(1, SeqCst);
                let formats = json!([
                    file("s", "s", "m4a", "none", "mp4a", None, "http", MB),
                    file("p", "p", "mp4", "avc1", "none", Some(720), "http", 3 * MB),
                ]);
                let page = json!({"_type": "video", "title": "Film", "duration": 60, "formats": formats,
                                  "webpage_url": format!("{base}/v")});
                send_page(out, &page.to_string());
            }
            "/h" => {
                looks.fetch_add(1, SeqCst);
                let formats = json!([file(
                    "h",
                    "h.m3u8",
                    "mp4",
                    "avc1",
                    "mp4a",
                    Some(720),
                    "m3u8_native",
                    3 * MB
                )]);
                send_page(
                    out,
                    &json!({"title": "Film", "duration": 60, "formats": formats}).to_string(),
                );
            }
            "/l" => {
                let entry = |n: u32| json!({"_type": "url", "url": format!("{base}/v"), "title": format!("Part {n}")});
                let list = json!({"_type": "playlist", "title": "All", "entries": [entry(1), entry(2)]});
                send_page(out, &list.to_string());
            }
            // A series with two seasons. Only the pages of the episodes tell their titles.
            "/series" => {
                let season = |n: u32| json!({"_type": "url", "ie_key": "SiteSeason", "url": format!("{base}/series/{n}"), "title": format!("Season {n}")});
                if asked.headers["x-command-line"].contains("--flat-playlist") {
                    send_page(
                        out,
                        &json!({"_type": "playlist", "title": "Sea: life", "entries": [season(1), season(2)]})
                            .to_string(),
                    );
                }
            }
            "/series/1" | "/series/2" => {
                let line = &asked.headers["x-command-line"];
                let n: u32 = path[8..].parse().unwrap();
                let first = 1 + u32::from(line.contains("--playlist-items 2 "));
                let entry = |i: u32| match line.contains("--flat-playlist") {
                    true => json!({"_type": "url", "ie_key": "SiteEpisode", "url": format!("{base}/e?{n}{i}")}),
                    false => {
                        json!({"_type": "video", "title": format!("Name {n}{i}"), "playlist_index": i, "season_number": n,
                                    "episode_number": i, "duration": 60})
                    }
                };
                let all: Vec<_> = (first..=2).map(entry).collect();
                send_page(out, &json!({"_type": "playlist", "title": "Sea", "original_url": format!("{base}{path}"), "entries": all}).to_string());
            }
            "/e" => {
                let formats = json!([
                    file("s", "s", "m4a", "none", "mp4a", None, "http", MB),
                    file("p", "p", "mp4", "avc1", "none", Some(720), "http", 3 * MB),
                ]);
                let of = |at: usize| query[at..at + 1].parse::<u32>().unwrap();
                let page = json!({"title": format!("Name {query}"), "original_url": format!("{base}/e?{query}"), "duration": 60, "formats": formats, "season_number": of(0), "episode_number": of(1)});
                send_page(out, &page.to_string());
            }
            "/p" | "/s" | "/h.m3u8" if query != looks.load(SeqCst).to_string() => send_status(out, 403),
            "/p" => send_file(asked, out, &picture(), serve(rate)),
            "/s" => send_file(asked, out, &media::sound(MB), serve(rate)),
            "/h.m3u8" => {
                let mut list = String::from("#EXTM3U\n");
                (0..12).for_each(|n| list += &format!("#EXTINF:5,\npart/{n}\n"));
                send_plain(out, (list + "#EXT-X-ENDLIST\n").as_bytes(), 0);
            }
            _ => match path.strip_prefix("/part/").and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => send_plain(
                    out,
                    &media::stream(3 * MB)[n * MB / 4..(n + 1) * MB / 4],
                    rate / (12 + 2 * n),
                ),
                None => send_status(out, 404),
            },
        }
    })
}

fn serve(rate: usize) -> Serve<'static> {
    Serve {
        headers: "",
        etag: Some("\"1\""),
        rate,
        cut_after: None,
    }
}

fn picture() -> Vec<u8> {
    media::picture(3 * MB)
}

struct Place {
    data: Folder,
    dir: Folder,
}

impl Place {
    fn new(test: &str) -> Place {
        let place = Place {
            data: folder("daemon-video", &format!("{test}-data")),
            dir: folder("daemon-video", &format!("{test}-files")),
        };
        testkit::stand_in::install(&common::stand_in(), &place.data.join("programs"));
        place
    }

    fn video(&self, url: String) -> NewDownload {
        NewDownload {
            url,
            dir: Some(self.dir.to_path_buf()),
            cookie: Some("sid=s3cret".into()),
            video: Some(Wish {
                title: Some("Film".into()),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

fn without_updates(data: &Path) -> Daemon {
    let mut d = start(data, None);
    d.settings(json!({ "retry_wait": 1 }));
    d
}

#[test]
fn looked_up_with_what_the_browser_said_and_put_on_the_list() {
    let (s, p) = (site(), Place::new("list"));
    let mut d = without_updates(&p.data);
    let page = Page {
        url: s.url("/v2"),
        ..Default::default()
    };
    let refused = d.client.call(Request::LookUp(page.clone()));
    assert!(
        matches!(&refused, Err(Error::Refused(e)) if e.code == Code::Failed && e.message.contains("sign-in")),
        "{refused:?}"
    );
    d.call(Request::Remember(Page {
        cookie: Some("sid=s3cret".into()),
        ..page.clone()
    }));
    let Reply::Found(found) = d.call(Request::LookUp(page)) else {
        panic!()
    };
    assert_eq!(
        (found.title.as_str(), found.url.as_str()),
        ("Film", s.url("/v").as_str())
    );
    assert_eq!(found.choices[0].bytes, Some(4 * MB as u64));

    let choice = found.choices[0].clone();
    let id = d.add_as(NewDownload {
        cookie: None,
        video: Some(Wish {
            title: Some(found.title.clone()),
            formats: choice.formats,
            ext: choice.ext,
            ..Default::default()
        }),
        ..p.video(found.url)
    });
    assert_eq!(d.get(id).title.as_deref(), Some("Film"));
    let done = d.until("the video", all_done).remove(0);
    assert_eq!(done.file.as_deref(), Some(p.dir.join("Film.mp4").as_path()));
    let size = std::fs::metadata(p.dir.join("Film.mp4")).unwrap().len();
    assert_eq!(
        (done.total, done.content_type.as_deref()),
        (Some(size), Some("video/mp4"))
    );
    media::check(&p.dir.join("Film.mp4"));
    assert_eq!(files(&p.dir).len(), 1);

    let Reply::Found(list) = d.call(Request::LookUp(Page {
        url: s.url("/l"),
        list: true,
        ..Default::default()
    })) else {
        panic!()
    };
    assert_eq!(
        list.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
        ["Part 1", "Part 2"]
    );

    let log: String = files(&p.data)
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "log"))
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    assert!(
        !log.is_empty() && !log.contains("s3cret") && !log.contains("/v2"),
        "{log}"
    );
}

#[test]
fn a_series_is_saved_by_season_and_episode() {
    let (s, p) = (site(), Place::new("series"));
    let mut d = without_updates(&p.data);
    let mut look = |url: String, entries| match d.call(Request::LookUp(Page {
        url,
        list: true,
        entries,
        ..Default::default()
    })) {
        Reply::Found(found) => *found,
        other => panic!("{other:?}"),
    };
    let found = look(s.url("/series"), Vec::new());
    assert_eq!(found.title, "Sea: life");
    let all: Vec<_> = found
        .entries
        .iter()
        .map(|e| (e.number, e.season, e.untitled, e.part.as_deref()))
        .collect();
    let (one, two) = (Some("Season 1"), Some("Season 2"));
    assert_eq!(
        all,
        [
            (1, Some(1), true, one),
            (2, Some(1), true, one),
            (3, Some(2), true, two),
            (4, Some(2), true, two)
        ]
    );
    let wanted = vec![found.entries[3].url.clone(), s.url("/series/1#qldm-item=2")];
    let details = look(found.url.clone(), wanted.clone()).entries;
    let details: Vec<_> = details
        .iter()
        .map(|e| (e.url.clone(), e.title.as_str(), e.season, e.episode))
        .collect();
    assert_eq!(
        details,
        [
            (wanted[0].clone(), "Name 22", Some(2), Some(2)),
            (wanted[1].clone(), "Name 12", Some(1), Some(2))
        ]
    );

    let list = |number, season, folder| InList {
        url: found.url.clone(),
        title: found.title.clone(),
        number,
        count: 4,
        season,
        folder,
        numbered: true,
        ..Default::default()
    };
    let mut add = |i: usize, title: Option<&str>, list| {
        let new = NewDownload {
            url: found.entries[i].url.clone(),
            dir: Some(p.dir.to_path_buf()),
            video: Some(Wish {
                title: title.map(Into::into),
                ..Default::default()
            }),
            list: Some(list),
            ..Default::default()
        };
        d.call(Request::Add(Box::new(new)));
    };
    // The season is known from the list, only from the video, or not wanted.
    add(1, None, list(2, Some(1), true));
    add(2, None, list(3, None, true));
    add(3, Some("Own"), list(4, None, false));
    let done = d.until("the episodes", all_done);
    assert!(done.iter().all(|d| d.list.as_ref().is_some_and(|l| l.count == 4)));
    let mut names: Vec<_> = done
        .iter()
        .map(|d| d.file.as_deref().unwrap())
        .inspect(|f| assert!(f.is_file()))
        .map(|f| {
            f.strip_prefix(&*p.dir)
                .unwrap()
                .display()
                .to_string()
                .replace('/', r"\")
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            r"S02E02 - Own.mp4",
            r"Sea_ life\Season 01\S01E02 - Name 12.mp4",
            r"Sea_ life\Season 02\S02E01 - Name 21.mp4"
        ]
    );
    assert!(done.iter().all(|d| d.file.as_deref().unwrap().parent() == Some(&d.dir)));
}

#[test]
fn what_the_page_knows_is_shown_at_once() {
    let (s, p) = (site(), Place::new("known"));
    let mut d = without_updates(&p.data);
    let format = |id: &str, mime: &str, height: Option<f64>, mib: usize| KnownFormat {
        id: id.into(),
        mime: mime.into(),
        height,
        bytes: Some((mib * MB) as f64),
        ..Default::default()
    };
    let page = Page {
        url: s.url("/slow"),
        title: Some("What the player calls it".into()),
        cookie: Some("sid=s3cret".into()),
        known: Some(Box::new(Known {
            seconds: Some(60.0),
            formats: vec![
                format("p", "video/mp4; codecs=\"avc1.4d401f\"", Some(720.0), 3),
                format("s", "audio/mp4; codecs=\"mp4a.40.2\"", None, 1),
            ],
            ..Default::default()
        })),
        ..Default::default()
    };
    let began = Instant::now();
    let Reply::Found(found) = d.call(Request::LookUp(page)) else {
        panic!()
    };
    assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
    let choice = &found.choices[0];
    assert_eq!(
        (choice.height, choice.bytes, choice.sound),
        (Some(720), Some(4 << 20), Some(1 << 20))
    );
    let id = d.add_as(NewDownload {
        video: Some(Wish {
            title: Some(found.title.clone()),
            formats: choice.formats.clone(),
            ext: choice.ext.clone(),
            ..Default::default()
        }),
        ..p.video(found.url)
    });
    let done = d.until("the video", all_done).remove(0);
    assert_eq!(
        (done.id, done.file),
        (id, Some(p.dir.join("What the player calls it.mp4")))
    );
    media::check(&p.dir.join("What the player calls it.mp4"));
    let pages = s.paths().iter().filter(|path| *path == "/slow").count();
    assert_eq!(pages, 2, "QLDM itself and yt-dlp, once each");
}

#[test]
fn what_makes_no_sense_is_refused() {
    let p = Place::new("refused");
    let mut d = without_updates(&p.data);
    for url in ["file:///c:/x", "nonsense", "ftp://a/b"] {
        let page = Page {
            url: url.into(),
            ..Default::default()
        };
        let result = d.client.call(Request::LookUp(page));
        assert!(
            matches!(&result, Err(Error::Refused(e)) if e.code == Code::Invalid),
            "{result:?}"
        );
    }
    let new = NewDownload {
        video: Some(Wish {
            title: Some("a\nb".into()),
            ..Default::default()
        }),
        ..p.video("https://page.example/".into())
    };
    assert!(d.client.call(Request::Add(Box::new(new))).is_err());

    let Reply::Components(all) = d.call(Request::Components) else {
        panic!()
    };
    assert_eq!((all[0].name.as_str(), all[0].version.as_str()), ("yt-dlp", "2026.1.1"));
    std::fs::remove_dir_all(p.data.join("programs")).unwrap();
    let s = site();
    let page = Page {
        url: s.url("/v"),
        ..Default::default()
    };
    let refused = d.client.call(Request::LookUp(page));
    assert!(
        matches!(&refused, Err(Error::Refused(e)) if e.code == Code::Failed && e.message.contains("yt-dlp")),
        "{refused:?}"
    );
    let id = d.add_as(p.video(s.url("/v")));
    let all = d.until("the failure", |all| all[0].state == State::Failed);
    assert!(all[0].error.as_ref().unwrap().contains("reinstall QLDM"), "{all:?}");
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: false,
    });
    assert!(files(&p.dir).is_empty());
}

#[test]
fn killed_at_every_step() {
    let points = [
        ("/v", "video-claimed"),
        ("/v", "video-placed"),
        ("/v", "video-planned"),
        ("/v", "track-there"),
        ("/v", "track-there:2"),
        ("/v", "joined"),
        ("/v", "video-named"),
        ("/v", "video-renamed"),
        ("/v", "video-finished"),
        ("/v", "journaled:2:power"),
        ("/h", "parts-saved"),
        ("/h", "parts-saved:2:power"),
        ("/h", "track-there"),
        ("/h", "video-renamed"),
    ];
    for group in points.chunks(5) {
        let work: Vec<_> = group
            .iter()
            .map(|(path, point)| {
                let (path, point) = (path.to_string(), point.to_string());
                std::thread::spawn(move || {
                    let s = if point.starts_with("journaled") {
                        site_at(MB / 16)
                    } else {
                        site()
                    };
                    let p = Place::new(&format!("{}-{}", &path[1..], point.replace(':', "-")));
                    without_updates(&p.data).kill();
                    let mut d = start(&p.data, Some(&point));
                    let id = d.add_as(p.video(s.url(&path)));
                    let began = Instant::now();
                    let code = loop {
                        match d.process.try_wait().unwrap() {
                            Some(status) => break status.code(),
                            None => assert!(began.elapsed().as_secs() < 30, "{point} was not reached"),
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    };
                    assert_eq!(code, Some(99), "{point}");
                    drop(d);
                    let mut d = start(&p.data, None);
                    let all = d.until(&point, all_done);
                    assert_eq!((all.len(), all[0].id), (1, id), "{point}");
                    let file = all[0].file.clone().unwrap();
                    media::check(&file);
                    assert_eq!(files(&p.dir), [file], "{point}: something is left over");
                    assert!(
                        files(&p.data.join("work")).is_empty(),
                        "{point}: something is left over"
                    );
                })
            })
            .collect();
        for w in work {
            w.join().unwrap();
        }
    }
}

#[test]
fn removed_while_it_runs_and_only_sound() {
    let (s, p) = (site(), Place::new("removed"));
    let mut d = without_updates(&p.data);
    let id = d.add_as(p.video(s.url("/h")));
    let all = d.until("some progress", |all| all[0].done > 0);
    assert!(all[0].about || all[0].total.is_some());
    d.call(Request::Remove {
        ids: vec![id],
        delete_file: false,
    });
    assert!(files(&p.dir).is_empty(), "{:?}", files(&p.dir));

    let id = d.add_as(NewDownload {
        video: Some(Wish {
            kind: Kind::Audio,
            ext: "mp3".into(),
            ..Default::default()
        }),
        ..p.video(s.url("/v"))
    });
    if cfg!(unix) && std::process::Command::new("ffmpeg").arg("-version").output().is_err() {
        d.until("the failure", |all| all.iter().any(|d| d.error.is_some()));
        let why = d.get(id).error.unwrap();
        assert!(why.contains("ffmpeg is required for MP3"), "{why}");
        return;
    }
    d.until("the sound", all_done);
    assert_eq!(d.get(id).file, Some(p.dir.join("Film.mp3")));
    assert!(std::fs::read(p.dir.join("Film.mp3")).unwrap().starts_with(b"ID3"));
}
