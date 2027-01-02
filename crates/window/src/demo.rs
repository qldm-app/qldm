//! Sample data for `--demo`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use qldm_ipc::archive::Member;
use qldm_ipc::plan::{Does, Ending, Line, MAIN, Rule, Site, Speeds, Then, Traffic};
use qldm_ipc::torrent::{Contents, File, Peer, Sharing, Swarm, Torrent, Tracker};
use qldm_ipc::{
    Changes, Code, Decision, Download, Event, Folder, Happened, Leftover, Link, Mirror, Piece, Problem, Reply, Request,
    Settings, Standing, State, Status, Suggestions, Which, Why, video,
};

use crate::text;

const MB: u64 = 1 << 20;

pub struct Demo {
    downloads: BTreeMap<i64, Made>,
    /// The cooperative download
    shared: Option<i64>,
    settings: Settings,
    changed: Vec<i64>,
    removed: Vec<i64>,
    revision: u64,
    seed: u64,
    seconds: f64,
}

struct Made {
    d: Download,
    pieces: Vec<Piece>,
    pace: f64,
    events: Vec<Event>,
    speeds: Vec<u32>,
}

fn dir(name: &str) -> PathBuf {
    if cfg!(windows) {
        format!("D:\\{name}").into()
    } else {
        format!("/data/{name}").into()
    }
}

/// Some addresses in different countries
const SERVERS: [&str; 8] = [
    "185.125.190.40",
    "151.101.2.132",
    "193.0.6.139",
    "129.132.19.216",
    "133.11.93.1",
    "207.241.224.2",
    "141.76.2.4",
    "130.225.254.116",
];

fn address_of(host: &str, connection: usize) -> std::net::IpAddr {
    let known = match host {
        "releases.ubuntu.com" => Some("185.125.190.40"),
        "archive.org" => Some("207.241.224.2"),
        "github.com" => Some("192.30.255.112"),
        "nodejs.org" => Some("8.8.8.8"),
        "cdimage.debian.org" => Some("194.71.11.173"),
        "download.qgis.org" => Some("129.132.19.216"),
        "example.jp" => Some("133.11.93.1"),
        _ => None,
    };
    if let Some(known) = known.filter(|_| connection % 3 != 2) {
        return known.parse().expect("an address");
    }
    let at = host.bytes().map(usize::from).sum::<usize>() % SERVERS.len();
    // A second server for some of the connections
    let at = at + usize::from(connection % 3 == 2);
    SERVERS[at % SERVERS.len()].parse().expect("an address")
}

fn server_of(host: &str) -> qldm_ipc::Server {
    let host = host.split('/').next().unwrap_or_default().to_owned();
    qldm_ipc::Server {
        address: Some(address_of(&host, 0)),
        encrypted: true,
        software: Some("nginx".into()),
        host,
    }
}

fn feed(id: u32) -> qldm_ipc::feed::Contents {
    let item = |(i, (title, size, is_page, added)): (usize, (&str, u64, bool, bool))| qldm_ipc::feed::Item {
        title: title.into(),
        url: format!("https://example.org/feed/{id}/{i}"),
        at: Some(text::now() - 86_400 * i as i64 - 4000),
        size: Some(size * 1_000_000).filter(|s| *s > 0),
        is_page,
        is_torrent: false,
        added,
    };
    let podcast = [
        ("Episode 48: The night ferry", 61, false, true),
        ("Episode 47: Reading the clouds", 54, false, true),
        ("Episode 46: Letters from the lighthouse", 58, false, false),
        ("Episode 45: Salt", 49, false, false),
    ];
    let films = [
        ("Harbour at dawn, one hour of waves", 0, true, true),
        ("How a tide mill works", 0, true, false),
    ];
    let (title, items): (_, Vec<_>) = match id {
        1 => ("The Coast Podcast", podcast.into_iter().enumerate().map(item).collect()),
        _ => ("Harbour films", films.into_iter().enumerate().map(item).collect()),
    };
    qldm_ipc::feed::Contents {
        title: title.into(),
        items,
        read_at: Some(text::now() - 700),
        error: None,
    }
}

fn traffic() -> Vec<Traffic> {
    let today = text::today();
    let sites = [
        ("releases.ubuntu.com", "iso", 6300),
        ("videos.example.org", "mp4", 900),
        ("github.com", "zip", 420),
        ("archive.org", "flac", 640),
        ("download.qgis.org", "msi", 1240),
        ("example.org", "pdf", 30),
        ("photos.example.net", "jpg", 180),
        ("films.example.org", "webm", 700),
        ("data.example.org", "csv", 90),
    ];
    let mut all = Vec::new();
    for day in 0..400 {
        for (i, (site, extension, megabytes)) in sites.iter().enumerate() {
            let chance = (day * 7 + i as i32 * 13 + day * day % 11) % 10;
            if chance < 3 {
                all.push(Traffic {
                    day: today - day,
                    site: (*site).into(),
                    extension: (*extension).into(),
                    bytes: megabytes * MB * (4 + chance as u64) / 6,
                    files: 1 + chance as u32,
                });
            }
        }
    }
    all
}

fn past(id: i64, pace: f64) -> Vec<u32> {
    let wave = |i: usize| {
        let t = i as f64 + id as f64 * 7.;
        let start = (i as f64 / 9.).min(1.);
        pace * start * (1. + 0.16 * (t * 0.21).sin() + 0.1 * (t * 0.67).cos() + 0.05 * (t * 1.9).sin())
    };
    (0..150).map(|i| wave(i) as u32).collect()
}

impl Demo {
    pub fn new() -> Demo {
        let settings = Settings {
            download_dir: Some(dir("Downloads")),
            max_active: 3,
            queues: vec![
                Line {
                    max_active: 3,
                    ..Line::default()
                },
                Line {
                    id: 1,
                    name: "Night".into(),
                    max_active: 2,
                    stopped: false,
                },
            ],
            feeds: vec![
                qldm_ipc::feed::Feed {
                    id: 1,
                    url: "https://podcasts.example.org/coast.xml".into(),
                    automatic: true,
                    ..Default::default()
                },
                qldm_ipc::feed::Feed {
                    id: 2,
                    url: "https://films.example.org/feed".into(),
                    automatic: true,
                    words: "harbour -trailer".into(),
                    height: Some(1080),
                    ..Default::default()
                },
            ],
            sites: vec![
                Site {
                    site: "archive.org".into(),
                    dir: Some(dir("Music")),
                    connections: 4,
                    ..Default::default()
                },
                Site {
                    site: "films.example.org".into(),
                    queue: Some(1),
                    rate_limit: 2 << 20,
                    ..Default::default()
                },
            ],
            schedule: vec![
                Rule {
                    on: true,
                    days: [true; 7],
                    from: 23 * 60,
                    to: 7 * 60,
                    does: Does::Run(1),
                },
                Rule {
                    on: true,
                    days: [true, true, true, true, true, false, false],
                    from: 9 * 60,
                    to: 17 * 60 + 30,
                    does: Does::Limit(2 * MB as u32),
                },
            ],
            remote: true,
            ..Settings::default()
        };
        let mut demo = Demo {
            downloads: BTreeMap::new(),
            shared: None,
            settings,
            changed: Vec::new(),
            removed: Vec::new(),
            revision: 1,
            seed: 7,
            seconds: 0.0,
        };
        let now = text::now();
        let file = |name: &str, folder: &str| Some(dir(folder).join(name));
        let done: [(&str, &str, &str, u64, i64); 13] = [
            (
                "node-v26.3.0-x64.msi",
                "Programs",
                "nodejs.org",
                31 * MB + 200 * 1024,
                1500,
            ),
            (
                "Lecture 07, sorting networks.mp4",
                "Videos",
                "lectures.example.edu",
                268 * MB,
                9600,
            ),
            (
                "Tide tables, winter 2026.pdf",
                "Documents",
                "example.org",
                4 * MB + 100 * 1024,
                11000,
            ),
            (
                "icons-outline-3.2.zip",
                "Archives",
                "github.com",
                9 * MB + 800 * 1024,
                12000,
            ),
            ("Harbour, short cut.mp4", "Videos", "films.example.org", 96 * MB, 13000),
            ("Over the ridge.webm", "Videos", "films.example.org", 512 * MB, 86400),
            ("Field recordings, vol. 2.flac", "Music", "archive.org", 588 * MB, 87400),
            (
                "debian-13.3.0-amd64-netinst.iso",
                "Discs",
                "cdimage.debian.org",
                702 * MB,
                88400,
            ),
            (
                "godot-4.6-export-templates.7z",
                "Archives",
                "github.com",
                1126 * MB,
                89400,
            ),
            (
                "A history of canals.epub",
                "Documents",
                "example.org",
                2 * MB + 700 * 1024,
                90400,
            ),
            ("inkscape-1.5-x64.exe", "Programs", "inkscape.org", 118 * MB, 4 * 86400),
            (
                "ملف التنزيل الكبير 2026.zip",
                "Archives",
                "example.com",
                88 * MB,
                4 * 86400 + 60,
            ),
            (
                "日本語のファイル名.mp3",
                "Music",
                "example.jp",
                41 * MB,
                4 * 86400 + 120,
            ),
        ];
        for (name, folder, host, size, ago) in done {
            let id = demo.make(name, host, size, State::Done, 0.0);
            let made = demo.downloads.get_mut(&id).expect("just made");
            (made.d.file, made.d.dir, made.d.done) = (file(name, folder), dir(folder), size);
            (made.d.added_at, made.d.finished_at) = (now - ago - 200, Some(now - ago));
            made.events = vec![
                Event {
                    at: now - ago - 200,
                    what: Happened::Added,
                    detail: None,
                },
                Event {
                    at: now - ago - 199,
                    what: Happened::Started,
                    detail: None,
                },
                Event {
                    at: now - ago,
                    what: Happened::Finished,
                    detail: None,
                },
            ];
        }
        let iso = demo.make(
            "ubuntu-26.04-desktop-amd64.iso",
            "releases.ubuntu.com",
            6350 * MB,
            State::Running,
            3.1,
        );
        demo.fill(iso, &[1.0, 1.0, 1.0, 0.86, 1.0, 0.55, 1.0, 0.4, 0.71, 0.22, 0.3, 0.15]);
        let film = "Harbour at dawn, one hour of slow waves.mp4";
        let film = demo.make(film, "videos.example.org/watch", 412 * MB, State::Running, 1.6);
        demo.fill(film, &[1.0, 0.62, 0.55, 0.4, 0.2, 0.18, 0.0, 0.0]);
        let wish = video::Wish {
            height: Some(1080),
            ext: "mp4".into(),
            ..Default::default()
        };
        demo.downloads.get_mut(&film).expect("just made").d.video = Some(wish);
        let msi = demo.make(
            "QGIS-LTR-3.44.11-x64.msi",
            "download.qgis.org",
            1270 * MB,
            State::Running,
            1.1,
        );
        demo.fill(msi, &[1.0, 1.0, 0.9, 1.0, 0.7, 0.6, 0.52, 0.75]);
        let survey = demo.make(
            "survey-data-2026-q3.zip",
            "data.example.org",
            920 * MB,
            State::Failed,
            0.0,
        );
        demo.fill(survey, &[1.0, 1.0, 0.7, 0.14]);
        let d = &mut demo.downloads.get_mut(&survey).expect("just made").d;
        (d.error, d.page) = (Some("HTTP 410".into()), Some("https://data.example.org/surveys".into()));
        demo.make(
            "Annual report 2025.pdf",
            "example.org",
            18 * MB + 400 * 1024,
            State::Queued,
            0.9,
        );
        demo.make(
            "Field recordings, vol. 3.flac",
            "archive.org",
            642 * MB,
            State::Queued,
            2.2,
        );
        for (id, ago) in [
            (iso, 1500),
            (film, 240),
            (msi, 1080),
            (survey, 2700),
            (survey + 1, 180),
            (survey + 2, 120),
        ] {
            demo.added(id, ago);
        }
        let atlas = demo.torrent("Coast atlas 2026", State::Done);
        demo.added(atlas, 9800);
        let made = demo.downloads.get_mut(&atlas).expect("just made");
        made.d.finished_at = Some(now - 7000);
        if let Some(torrent) = &mut made.d.torrent {
            torrent.sharing = Some(Sharing::UntilEnough);
            (torrent.giving, torrent.given) = (420 << 10, 610 * MB);
        }
        demo.changed.clear();
        demo
    }

    /// Torrents only over a VPN
    pub fn only_with_vpn(&mut self, on: bool) {
        self.settings.torrent_vpn = on;
    }

    /// Moves the beginning of a download, 600 seconds ago by default.
    fn added(&mut self, id: i64, ago: i64) {
        let made = self.downloads.get_mut(&id).expect("just made");
        let earlier = ago - 600;
        made.d.added_at -= earlier;
        made.events.iter_mut().for_each(|e| e.at -= earlier);
    }

    fn torrent(&mut self, name: &str, state: State) -> i64 {
        let size = atlas().iter().map(|f| f.size).sum();
        let id = self.make(name, "tracker.example.org", size, state, 2.4);
        let made = self.downloads.get_mut(&id).expect("just made");
        made.d.url = format!("magnet:?xt=urn:btih:{:040x}&dn={}", id, name.replace(' ', "+"));
        made.d.title = Some(name.into());
        (made.d.work, made.d.page) = (None, None);
        if state == State::Done {
            made.d.done = size;
        } else {
            made.d.file = None;
        }
        made.d.torrent = Some(Torrent {
            plays: true,
            hash: format!("{id:040x}"),
            known: state == State::Done,
            folder: true,
            checking: false,
            sharing: None,
            giving: 0,
            given: 0,
            partly: false,
            seeders: 0,
            waits_for: None,
        });
        id
    }

    pub fn playlist(&mut self) {
        let states = [
            State::Done,
            State::Done,
            State::Done,
            State::Running,
            State::Queued,
            State::Failed,
        ];
        let states = states.into_iter().chain([State::Queued; 6]);
        for (i, state) in states.enumerate() {
            let number = i as u32 + 1;
            let size = (180 + self.random(200)) * MB;
            let name = format!("{number:02} - Knots and splices, part {number}.mp4");
            let id = self.make(&name, "videos.example.org/watch", size, state, 2.0);
            if state == State::Running {
                self.fill(id, &[1.0, 0.5, 0.4, 0.1]);
            }
            let d = &mut self.downloads.get_mut(&id).expect("just made").d;
            d.video = Some(video::Wish::default());
            d.list = Some(video::InList {
                url: "https://videos.example.org/playlist?list=knots".into(),
                title: "Knots and splices".into(),
                number,
                count: 12,
                folder: true,
                numbered: true,
                ..Default::default()
            });
            match state {
                State::Done => (d.done, d.finished_at) = (size, Some(text::now() - 900 + i as i64)),
                State::Failed => d.error = Some("HTTP 410".into()),
                _ => {}
            }
        }
        self.changed.clear();
    }

    pub fn crowd(&mut self, count: usize) {
        let ends = ["zip", "mp4", "pdf", "msi", "flac", "jpg", "iso"];
        let now = text::now();
        for i in 0..count {
            let end = ends[self.random(ends.len() as u64) as usize];
            let state = if i % 4 == 0 { State::Queued } else { State::Done };
            let size = (1 + self.random(900)) * MB;
            let name = format!("file {i:05}.{end}");
            let id = self.make(&name, "example.org", size, state, 1.0);
            let d = &mut self.downloads.get_mut(&id).expect("just made").d;
            if state == State::Done {
                (d.done, d.finished_at) = (size, Some(now - 14 * 86400 - i as i64 * 600));
            }
        }
    }

    fn random(&mut self, below: u64) -> u64 {
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.seed >> 33) % below.max(1)
    }

    fn make(&mut self, name: &str, host: &str, size: u64, state: State, pace: f64) -> i64 {
        let id = self.downloads.keys().last().copied().unwrap_or(0) + 1;
        let now = text::now();
        let folder = dir("Downloads");
        let url = if host.contains('/') {
            format!("https://{host}?v=demo{id}")
        } else {
            format!("https://{host}/{name}")
        };
        let d = Download {
            id,
            url,
            file: Some(folder.join(name)),
            dir: folder,
            state,
            error: None,
            total: Some(size),
            content_type: None,
            done: 0,
            speed: 0,
            connections: 0,
            priority: 0,
            rate_limit: 0,
            category: None,
            added_at: now - 600,
            finished_at: None,
            position: id,
            retry_at: None,
            resumable: Some(true),
            title: None,
            list: None,
            video: None,
            step: None,
            about: false,
            note: None,
            to: None,
            asks: false,
            work: Some(dir(".qldm")),
            moving: false,
            page: Some(format!("https://{host}/")),
            torrent: None,
            server: Some(server_of(host)),
            queue: MAIN,
            then: Default::default(),
        };
        let events = vec![
            Event {
                at: now - 600,
                what: Happened::Added,
                detail: Some("from browser".into()),
            },
            Event {
                at: now - 598,
                what: Happened::Started,
                detail: None,
            },
            Event {
                at: now - 420,
                what: Happened::Interrupted,
                detail: Some("connection lost".into()),
            },
            Event {
                at: now - 410,
                what: Happened::Started,
                detail: None,
            },
        ];
        self.downloads.insert(
            id,
            Made {
                d,
                pieces: Vec::new(),
                pace: pace * MB as f64,
                events,
                speeds: past(id, pace * MB as f64),
            },
        );
        self.fill(id, &[0.0; 8]);
        self.changed.push(id);
        id
    }

    fn fill(&mut self, id: i64, parts: &[f64]) {
        let weights: Vec<u64> = (0..parts.len()).map(|i| 6 + (i as u64 * 37) % 5).collect();
        let Some(made) = self.downloads.get_mut(&id) else {
            return;
        };
        let (all, size) = (weights.iter().sum::<u64>(), made.d.total.unwrap_or(0));
        let host = made.d.server.as_ref().map(|s| s.host.clone()).unwrap_or_default();
        let mut start = 0;
        made.pieces = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let end = if i + 1 == parts.len() {
                size
            } else {
                start + size / all * weights[i]
            };
            let done = ((end - start) as f64 * part) as u64;
            made.pieces.push(Piece {
                start,
                end,
                done,
                active: false,
                speed: 0,
                server: (done > 0).then(|| address_of(&host, i)),
                waiting: false,
                helper: None,
            });
            start = end;
        }
        made.d.done = made.pieces.iter().map(|p| p.done).sum();
    }

    pub fn pass(&mut self, seconds: f64) {
        self.seconds += seconds;
        for made in self.downloads.values_mut() {
            let (id, t) = (made.d.id, self.seconds);
            let Some(torrent) = &mut made.d.torrent else { continue };
            if matches!(torrent.sharing, Some(Sharing::UntilEnough | Sharing::UntilStopped)) {
                torrent.giving = (420_000.0 * (1.0 + 0.3 * (t * 0.31).sin())) as u64;
                torrent.given += (torrent.giving as f64 * seconds) as u64;
                self.changed.push(id);
            }
            if !torrent.known && self.seconds > made.pace {
                (torrent.known, made.pace) = (true, 2.4 * MB as f64);
                if made.d.asks {
                    made.d.state = State::Paused;
                }
                self.changed.push(id);
            }
        }
        let running = |m: &Made| m.d.state == State::Running && m.d.torrent.as_ref().is_none_or(|t| t.known);
        let limit = |own: u32, all: u32, count: usize| {
            let share = if all > 0 {
                all as f64 / count.max(1) as f64
            } else {
                f64::INFINITY
            };
            if own > 0 { share.min(own as f64) } else { share }
        };
        let count = self.downloads.values().filter(|m| running(m)).count();
        // At this point of the waves, the total speed rises for the first 20 seconds.
        let (t, all) = (self.seconds + 192.0, self.settings.rate_limit);
        for (id, made) in self.downloads.iter_mut().filter(|(_, m)| running(m)) {
            let k = *id as f64;
            let wave = 1.0 + 0.22 * (t * (0.11 + 0.02 * (k % 4.0)) + k).sin() + 0.09 * (t * 0.53 + k * 2.0).sin();
            let speed = (made.pace * wave).min(limit(made.d.rate_limit, all, count));
            let open: Vec<usize> = (0..made.pieces.len())
                .filter(|i| made.pieces[*i].done < made.pieces[*i].end - made.pieces[*i].start)
                .collect();
            made.pieces.iter_mut().for_each(|p| (p.active, p.speed) = (false, 0));
            let busy = &open[..open.len().min(7)];
            for (n, i) in busy.iter().enumerate() {
                let share = speed / busy.len() as f64 * (0.7 + 0.6 * ((n * 5 + 2) % 7) as f64 / 6.0);
                let p = &mut made.pieces[*i];
                p.done = (p.done + (share * seconds) as u64).min(p.end - p.start);
                (p.active, p.speed) = (true, share as u64);
                p.server = made.d.server.as_ref().map(|s| address_of(&s.host, *i));
            }
            made.d.connections = busy.len() as u32;
            made.d.speed = speed as u64;
            made.speeds.push(speed as u32);
            made.d.done = made.pieces.iter().map(|p| p.done).sum();
            if open.is_empty() {
                (made.d.state, made.d.speed, made.d.connections) = (State::Done, 0, 0);
                if let Some(torrent) = &mut made.d.torrent {
                    torrent.sharing = Some(Sharing::UntilEnough);
                }
                made.d.finished_at = Some(text::now());
                made.events.push(Event {
                    at: text::now(),
                    what: Happened::Finished,
                    detail: None,
                });
            }
            self.changed.push(*id);
        }
        self.start_next();
    }

    fn start_next(&mut self) {
        let running = self
            .downloads
            .values()
            .filter(|m| m.d.state == State::Running && !m.d.asks)
            .count();
        let mut queue: Vec<(i32, i64, i64)> = self
            .downloads
            .values()
            .filter(|m| m.d.state == State::Queued)
            .map(|m| (-m.d.priority, m.d.position, m.d.id))
            .collect();
        queue.sort();
        let free = (self.settings.max_active as usize).saturating_sub(running);
        for (.., id) in queue.into_iter().take(free) {
            self.change(id, |d| d.state = State::Running);
        }
    }

    fn change(&mut self, id: i64, f: impl FnOnce(&mut Download)) -> bool {
        let made = self.downloads.get_mut(&id);
        made.map(|m| f(&mut m.d)).map(|()| self.changed.push(id)).is_some()
    }

    pub fn changes(&mut self, all: bool) -> Changes {
        self.revision += 1;
        let mut ids = std::mem::take(&mut self.changed);
        ids.sort();
        ids.dedup();
        let pick = |id: &i64| self.downloads.get(id).map(|m| m.d.clone());
        let items = if all {
            self.downloads.values().map(|m| m.d.clone()).collect()
        } else {
            ids.iter().filter_map(pick).collect()
        };
        let removed = std::mem::take(&mut self.removed);
        Changes {
            revision: self.revision,
            all,
            more: false,
            items,
            removed,
            status: None,
            stopping: false,
        }
    }

    pub fn call(&mut self, request: Request) -> Result<Reply, Problem> {
        let ids = |which: &Which, all: &BTreeMap<i64, Made>| match which {
            Which::All => all.keys().copied().collect(),
            Which::Ids(ids) => ids.clone(),
        };
        let unknown = || Problem::new(Code::NotFound, "there is no such download");
        match request {
            Request::Get { id } => {
                return self
                    .downloads
                    .get(&id)
                    .map(|m| Reply::Download(Box::new(m.d.clone())))
                    .ok_or_else(unknown);
            }
            Request::Pieces { id } => {
                return self
                    .downloads
                    .get(&id)
                    .map(|m| {
                        let mut pieces = m.pieces.clone();
                        if self.shared == Some(id) {
                            let of = |i: usize| [None, Some(0), Some(0), Some(1)][i % 4];
                            pieces.iter_mut().enumerate().for_each(|(i, p)| p.helper = of(i));
                        }
                        Reply::Pieces(pieces)
                    })
                    .ok_or_else(unknown);
            }
            Request::Cooperate { id, on } => {
                match on {
                    Some(true) => self.shared = Some(id),
                    Some(false) => self.shared = None,
                    None => {}
                }
                let helper = |name: &str, partner, connections| qldm_ipc::Helper {
                    name: name.into(),
                    partner: Some(partner),
                    is_gone: false,
                    no_gain: false,
                    standing: Standing::Good,
                    connections,
                    done: 0,
                    speed: 0,
                };
                return Ok(Reply::Cooperation(qldm_ipc::Cooperation {
                    invitation: self
                        .shared
                        .map(|_| "/help/4f1c09ab77d2e35f#Xb0mZk3vQ9s7TgL2uYpRc8dWfHnJ5aEe".into()),
                    helpers: vec![helper("Galaxy S27", 1, 4), helper("Living room laptop", 2, 2)],
                }));
            }
            Request::Partners => {
                let partner = |id, name: &str, address: Option<&str>, online| qldm_ipc::Partner {
                    id,
                    name: name.into(),
                    address: address.map(Into::into),
                    online,
                    seen_at: text::now() - 90_000,
                    device: None,
                    helps: self.shared.filter(|_| id < 3).into_iter().collect(),
                };
                return Ok(Reply::Partners(vec![
                    partner(1, "Galaxy S27", None, true),
                    partner(2, "Living room laptop", None, true),
                    partner(3, "Tablet", None, false),
                    partner(4, "Office laptop", Some("192.168.1.20:8130"), true),
                ]));
            }
            Request::Helps => {
                let help = |id, name: &str, address: &str, state, done| qldm_ipc::Help {
                    id,
                    name: name.into(),
                    address: address.into(),
                    state,
                    done,
                    mobile: false,
                };
                return Ok(Reply::Helps(vec![
                    help(1, "coast.iso", "192.168.1.20", qldm_ipc::HelpState::Active, 734 * MB),
                    help(2, "harbor.zip", "192.168.1.34", qldm_ipc::HelpState::Over, 120 * MB),
                ]));
            }
            Request::Speeds { id } => {
                let values = self.downloads.get(&id).ok_or_else(unknown)?.speeds.clone();
                let all: u64 = values.iter().map(|v| u64::from(*v)).sum();
                return Ok(Reply::Speeds(Box::new(Speeds {
                    every: 2,
                    average: all / values.len().max(1) as u64,
                    peak: values.iter().copied().max().unwrap_or(0).into(),
                    values,
                })));
            }
            Request::Status => {
                return Ok(Reply::Status(Status {
                    remote_error: None,
                    visitor: Some(Box::new(qldm_ipc::Visitor {
                        id: 1,
                        name: "iPhone, Safari".into(),
                        address: "192.168.1.34".into(),
                        pin: "482913".into(),
                        until: text::now() + 292,
                    })),
                    invited: Some(Box::new(qldm_ipc::Invited {
                        id: 1,
                        host: "Office laptop".into(),
                        name: "coast.iso".into(),
                        link: "qldm://192.168.1.20:8130/help/demo#demo".into(),
                    })),
                    daemon: String::new(),
                    pid: 0,
                    running: 0,
                    queued: 0,
                    speed: 0,
                    data_dir: PathBuf::new(),
                    release: Box::default(),
                    ending: Some(Ending {
                        what: Then::ShutDown,
                        at: text::now() + 52,
                    }),
                }));
            }
            Request::Mirrors { .. } => {
                let mirror = |url: &str, standing, connections| Mirror {
                    url: url.into(),
                    standing,
                    connections,
                };
                return Ok(Reply::Mirrors(vec![
                    mirror("https://mirror.example.net/iso/coast.iso", Standing::Good, 5),
                    mirror("ftp://ftp.example.org/coast.iso", Standing::Good, 2),
                    mirror(
                        "https://old.example.com/coast.iso",
                        Standing::Bad("the file has another size".into()),
                        0,
                    ),
                ]));
            }
            Request::Archive { .. } => {
                let file = |(name, size): (&str, u64)| Member {
                    name: name.into(),
                    size,
                    ..Default::default()
                };
                let mut all: Vec<Member> = [
                    ("Read me first.pdf", 212_000),
                    ("maps/north-coast.png", 18_400_000),
                    ("maps/south-coast.png", 21_900_000),
                    ("films/survey.mp4", 640_000_000),
                ]
                .map(file)
                .into();
                all.extend((1..=9).map(|n| file((&format!("data/2026-{n:02}.csv"), n * 5_300_000))));
                return Ok(Reply::Archive(all));
            }
            Request::Feed { id, .. } => return Ok(Reply::Feed(Box::new(feed(id)))),
            Request::Links(_) => {
                let link = |(url, text): (&str, &str)| Link {
                    url: format!("https://example.org/{url}"),
                    text: text.into(),
                    picture: false,
                };
                let mut all: Vec<Link> = [
                    ("tides/2026-winter.pdf", "Tide tables, winter"),
                    ("tides/2026-summer.pdf", "Tide tables, summer"),
                    ("charts/north-coast.zip", "Charts of the north coast"),
                    ("charts/south-coast.zip", "Charts of the south coast"),
                    ("films/harbour.mp4", "Film: the harbour"),
                    ("about", "About us"),
                    ("contact", "Contact"),
                ]
                .map(link)
                .into();
                all.extend((1..=24).map(|n| link((&format!("photos/coast-{n:02}.jpg"), ""))));
                return Ok(Reply::Links(all));
            }
            Request::Traffic { since } => {
                let mut all = traffic();
                all.retain(|t| t.day >= since);
                return Ok(Reply::Traffic(all));
            }
            Request::Assign { ids, queue, then } => {
                for id in ids {
                    self.change(id, |d| {
                        d.queue = queue.unwrap_or(d.queue);
                        d.then = then.unwrap_or(d.then);
                    });
                }
            }
            Request::History { id } => {
                return self
                    .downloads
                    .get(&id)
                    .map(|m| Reply::History(m.events.clone()))
                    .ok_or_else(unknown);
            }
            Request::Pause(which) => {
                for id in ids(&which, &self.downloads) {
                    self.share(id, Sharing::Paused, |now| now.is_some());
                    let Some(made) = self.downloads.get_mut(&id) else {
                        continue;
                    };
                    made.pieces.iter_mut().for_each(|p| (p.active, p.speed) = (false, 0));
                    if matches!(made.d.state, State::Running | State::Queued) {
                        made.events.push(Event {
                            at: text::now(),
                            what: Happened::Paused,
                            detail: None,
                        });
                        self.change(id, |d| (d.state, d.speed, d.connections) = (State::Paused, 0, 0));
                    }
                }
            }
            Request::Resume(which) => {
                for id in ids(&which, &self.downloads) {
                    self.share(id, Sharing::UntilEnough, |now| now == Some(Sharing::Paused));
                    let waits = self
                        .downloads
                        .get(&id)
                        .is_some_and(|m| matches!(m.d.state, State::Paused | State::Failed));
                    if waits {
                        self.change(id, |d| (d.state, d.error) = (State::Queued, None));
                    }
                }
                self.start_next();
            }
            Request::Remove { ids, .. } => {
                for id in ids
                    .into_iter()
                    .filter(|id| self.downloads.remove(id).is_some())
                    .collect::<Vec<_>>()
                {
                    self.removed.push(id);
                }
            }
            Request::ClearFinished => {
                let gone: Vec<i64> = self
                    .downloads
                    .values()
                    .filter(|m| m.d.state == State::Done)
                    .map(|m| m.d.id)
                    .collect();
                gone.iter().for_each(|id| drop(self.downloads.remove(id)));
                self.removed.extend(gone);
            }
            Request::Move { id, to } => {
                let mut queue: Vec<(i64, i64)> = self
                    .downloads
                    .values()
                    .filter(|m| m.d.state != State::Done)
                    .map(|m| (m.d.position, m.d.id))
                    .collect();
                queue.sort();
                let waiting: Vec<i64> = queue
                    .iter()
                    .map(|q| q.1)
                    .filter(|i| self.downloads[i].d.state == State::Queued)
                    .collect();
                let Some(at) = waiting.iter().position(|i| *i == id) else {
                    return Ok(Reply::Done);
                };
                let other = match to {
                    qldm_ipc::Place::Before(other) => {
                        let there = self.downloads.get(&other).map(|m| m.d.position);
                        let Some(there) = there.filter(|_| other != id) else {
                            return Ok(Reply::Done);
                        };
                        let after: Vec<i64> = queue.iter().filter(|q| q.0 >= there).map(|q| q.1).collect();
                        for later in after {
                            self.change(later, |d| d.position += 1);
                        }
                        self.change(id, |d| d.position = there);
                        None
                    }
                    qldm_ipc::Place::Up => at.checked_sub(1),
                    qldm_ipc::Place::Down => Some(at + 1).filter(|i| *i < waiting.len()),
                    qldm_ipc::Place::First => {
                        self.change(id, |d| d.position = queue[0].0 - 1);
                        None
                    }
                    qldm_ipc::Place::Last => {
                        self.change(id, |d| d.position = queue[queue.len() - 1].0 + 1);
                        None
                    }
                };
                if let Some(other) = other.map(|i| waiting[i]) {
                    let (a, b) = (self.downloads[&id].d.position, self.downloads[&other].d.position);
                    self.change(id, |d| d.position = b);
                    self.change(other, |d| d.position = a);
                }
            }
            Request::Change {
                id,
                priority,
                rate_limit,
                address,
                place,
            } => {
                let found = self.change(id, |d| {
                    d.priority = priority.unwrap_or(d.priority);
                    d.rate_limit = rate_limit.unwrap_or(d.rate_limit);
                    if let Some(place) = place {
                        settle(d, *place);
                    }
                    if let Some(address) = address {
                        (d.url, d.error, d.state) = (address.url, None, State::Queued);
                    }
                });
                found.then_some(()).ok_or_else(unknown)?;
                self.start_next();
            }
            Request::Share { id, on: true } => self.share(id, Sharing::UntilStopped, |_| true),
            Request::Share { id, on: false } => {
                self.change(id, |d| {
                    if let Some(torrent) = &mut d.torrent {
                        (torrent.sharing, torrent.giving) = (None, 0);
                    }
                });
            }
            Request::Contents { id } => {
                let d = &self.downloads.get(&id).ok_or_else(unknown)?.d;
                let mut files = atlas();
                let part = d.done as f64 / d.total.unwrap_or(1).max(1) as f64;
                files.iter_mut().for_each(|f| f.done = (f.size as f64 * part) as u64);
                return Ok(Reply::Contents(Box::new(Contents {
                    link: d.url.clone(),
                    hash: d.torrent.as_ref().map(|t| t.hash.clone()).unwrap_or_default(),
                    name: text::name(d),
                    size: files.iter().map(|f| f.size).sum(),
                    single: false,
                    files,
                })));
            }
            Request::Swarm { id } => {
                let d = &self.downloads.get(&id).ok_or_else(unknown)?.d;
                return Ok(Reply::Swarm(Box::new(swarm(d, self.seconds))));
            }
            Request::Decide {
                id,
                answer,
                place,
                files,
                ..
            } => {
                if answer == Decision::Cancel {
                    self.downloads.remove(&id).ok_or_else(unknown)?;
                    self.removed.push(id);
                } else {
                    self.change(id, |d| {
                        settle(d, place);
                        d.asks = false;
                        if let Some(torrent) = &mut d.torrent {
                            torrent.partly = files.is_some();
                            d.state = State::Running;
                        }
                        if answer == Decision::Later {
                            (d.state, d.speed) = (State::Paused, 0);
                        }
                    });
                }
            }
            Request::Suggest { id } => {
                let d = &self.downloads.get(&id).ok_or_else(unknown)?.d;
                let torrent = d.torrent.is_some();
                let site = text::host(&d.url).split('.').next().unwrap_or_default().to_owned();
                let folder = |path: &str, why, name: Option<&str>| Folder {
                    dir: dir(path),
                    why,
                    name: name.map(Into::into),
                };
                let mut folders = vec![
                    folder("Archives", Why::Category, Some("Archives")),
                    folder("Downloads", Why::Usual, None),
                    folder(&site, Why::Site, None),
                ];
                folders.retain(|f| !torrent || f.why != Why::Site);
                return Ok(Reply::Suggestions(Suggestions { folders, same: None }));
            }
            Request::Add(new) if text::is_magnet(&new.url) => {
                let id = self.torrent(&text::name_in(&new.url), State::Running);
                self.downloads.get_mut(&id).expect("just made").pace = self.seconds + 1.5;
                self.change(id, |d| (d.url, d.asks) = (new.url.clone(), new.ask));
                return Ok(Reply::Download(Box::new(self.downloads[&id].d.clone())));
            }
            Request::Add(new) => {
                let name = text::addresses(&new.url)
                    .first()
                    .map(|u| u.rsplit('/').next().unwrap_or_default().to_owned());
                let name = new
                    .name
                    .clone()
                    .or(name)
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "download.zip".into());
                let size = new.size.unwrap_or(1270 * MB);
                let state = if new.paused { State::Paused } else { State::Queued };
                let id = self.make(&name, &text::host(&new.url), size, state, 5.4);
                self.change(id, |d| {
                    (d.url, d.asks) = (new.url.clone(), new.ask);
                    if new.ask {
                        d.state = State::Running;
                    }
                });
                self.start_next();
                return Ok(Reply::Download(Box::new(self.downloads[&id].d.clone())));
            }
            Request::Settings => return Ok(Reply::Settings(Box::new(self.settings.clone()))),
            Request::ChangeSettings(new) => {
                let mut all = serde_json::to_value(&self.settings).expect("plain data");
                all.as_object_mut().expect("a struct").extend(new);
                let invalid = |e: String| Problem::new(Code::Invalid, e);
                let new: Settings = serde_json::from_value(all).map_err(|e| invalid(e.to_string()))?;
                new.check().map_err(invalid)?;
                self.settings = new;
                self.start_next();
                return Ok(Reply::Settings(Box::new(self.settings.clone())));
            }
            Request::Leftovers => {
                let at = text::now() - 9 * 86400;
                let left = |name: &str, size| Leftover {
                    folder: dir(name),
                    name: name.into(),
                    size,
                    since: at,
                };
                return Ok(Reply::Leftovers(vec![
                    left("terrain-north.tif", 610 * MB),
                    left("Old lecture.mp4", 210 * MB),
                ]));
            }
            Request::Adapters => {
                let adapter = |name: &str, address: &str| qldm_ipc::Adapter {
                    vpn: name == "My VPN",
                    name: name.into(),
                    address: address.into(),
                };
                return Ok(Reply::Adapters(vec![
                    adapter("Ethernet", "192.168.1.20"),
                    adapter("My VPN", "10.8.0.6"),
                ]));
            }
            Request::Devices => {
                let device = |id: i64, name: &str, ago: i64| qldm_ipc::Device {
                    id,
                    name: name.into(),
                    added_at: text::now() - 9 * 86_400,
                    seen_at: text::now() - ago,
                };
                return Ok(Reply::Devices(vec![
                    device(1, "iPhone, Safari", 2),
                    device(2, "Android, Chrome", 90_000),
                ]));
            }
            Request::Components => return Ok(Reply::Components(components())),
            Request::LookUp(page) => return Ok(Reply::Found(Box::new(found(page)))),
            _ => {}
        }
        Ok(Reply::Done)
    }
}

impl Demo {
    fn share(&mut self, id: i64, how: Sharing, which: impl Fn(Option<Sharing>) -> bool) {
        let done = self.downloads.get(&id).filter(|m| m.d.state == State::Done);
        let now = done.and_then(|m| m.d.torrent.as_ref()).map(|t| t.sharing);
        if now.is_some_and(which) {
            self.change(id, |d| {
                if let Some(torrent) = &mut d.torrent {
                    (torrent.sharing, torrent.giving) = (Some(how), 0);
                }
            });
        }
    }
}

fn components() -> Vec<video::Component> {
    serde_json::from_str(include_str!("../../../installer/components.json")).unwrap_or_default()
}

fn swarm(d: &Download, seconds: f64) -> Swarm {
    let tracker = |name: &str, answer: Result<(u32, u32), &str>| Tracker {
        name: name.into(),
        seeders: answer.ok().map(|a| a.0),
        leechers: answer.ok().map(|a| a.1),
        error: answer.err().map(Into::into),
    };
    let trackers = vec![
        tracker("udp://tracker.example.org:1337", Ok((1240, 86))),
        tracker("https://tracker.example.net", Ok((312, 19))),
        tracker("udp://open.example.com:6969", Err("no response")),
    ];
    let active = d.state == State::Running || d.torrent.as_ref().is_some_and(|t| t.giving > 0);
    if !active {
        return Swarm {
            trackers,
            ..Default::default()
        };
    }
    let clients = [
        "qBittorrent 5.2.1",
        "Transmission 4.1",
        "libtorrent 2.1",
        "Deluge 2.2",
        "",
        "qBittorrent 5.1.4",
    ];
    let running = d.state == State::Running;
    let peers = clients.iter().enumerate().map(|(i, client)| {
        let speed = (MB as f64 / (i + 1) as f64 * (1.2 + (seconds + i as f64).sin() * 0.2)) as u64;
        Peer {
            address: format!("203.0.113.{}:{}", 20 + 31 * i, 6881 + 977 * i),
            client: Some(client.to_string()).filter(|c| !c.is_empty()),
            received: if running { speed * 40 } else { 0 },
            sent: speed * 9,
            down: if running { speed } else { 0 },
            up: if i % 2 == 0 { speed / 5 } else { 0 },
        }
    });
    Swarm {
        found: 214,
        connected: 6,
        seeders: if running { 4 } else { 0 },
        peers: peers.collect(),
        trackers,
    }
}

fn atlas() -> Vec<File> {
    let file = |(number, (path, size)): (usize, (&str, u64))| File {
        number,
        path: path.into(),
        size: size * MB / 10,
        done: 0,
        wanted: true,
    };
    let files = [
        ("Read me first.txt", 1),
        ("Maps/01 Northern shore.pdf", 1840),
        ("Maps/02 Lighthouses and harbours.pdf", 2210),
        ("Maps/03 Shoals and sandbanks.pdf", 1475),
        ("Maps/04 Southern shore.pdf", 1930),
        ("Aerial pictures/2026-06, low water.zip", 9120),
        ("Aerial pictures/2026-06, high water.zip", 8860),
        ("Sound/Fog signals.flac", 640),
    ];
    files.into_iter().enumerate().map(file).collect()
}

fn settle(d: &mut Download, place: qldm_ipc::Destination) {
    d.dir = place.dir.unwrap_or_else(|| d.dir.clone());
    let name = place.name.unwrap_or_else(|| text::name(d));
    d.file = Some(d.dir.join(name));
}

fn found(page: video::Page) -> video::Found {
    if page.url.ends_with("/series") {
        return series(page.url);
    }
    let choice = |height, ext: &str, bytes: u64| video::Choice {
        height: Some(height),
        ext: ext.into(),
        codec: if ext == "mp4" { "H.264" } else { "VP9" }.into(),
        bytes: Some(bytes * MB),
        ..Default::default()
    };
    let sound = video::Choice {
        kind: video::Kind::Audio,
        ext: "m4a".into(),
        codec: "AAC".into(),
        bytes: Some(58 * MB),
        ..Default::default()
    };
    video::Found {
        url: page.url,
        title: "Harbour at dawn, one hour of slow waves".into(),
        seconds: Some(3724.0),
        choices: vec![
            choice(2160, "webm", 2900),
            choice(1440, "webm", 1480),
            choice(1080, "mp4", 412),
            choice(720, "mp4", 233),
            choice(480, "mp4", 120),
            choice(360, "mp4", 74),
            choice(240, "mp4", 41),
            choice(144, "mp4", 22),
            sound,
        ],
        chapters: [
            ("First light", 0.0, 740.0),
            ("The boats leave", 740.0, 2110.0),
            ("High tide", 2110.0, 3724.0),
        ]
        .map(|(title, start, end)| video::Chapter {
            start,
            end,
            title: title.into(),
        })
        .into(),
        ..Default::default()
    }
}

fn series(url: String) -> video::Found {
    let titles = [
        "The first lamp",
        "Keepers of the reef",
        "Fog signals",
        "The lens makers",
        "Winter supplies",
        "The last night watch",
        "Building on rock",
        "The lightship",
        "Storm season",
        "Harbour lights",
    ];
    let entry = |(i, title): (usize, &str)| video::Entry {
        url: format!("{url}/{i}"),
        title: title.into(),
        seconds: Some(2700.0 + (i * 137 % 600) as f64),
        number: i as u32 + 1,
        season: Some(i as u32 / 6 + 1),
        episode: Some(i as u32 % 6 + 1),
        ..Default::default()
    };
    video::Found {
        entries: titles.into_iter().enumerate().map(entry).collect(),
        title: "Lighthouses".into(),
        url,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_passes_and_the_next_one_starts() {
        let mut demo = Demo::new();
        let all = demo.changes(true);
        assert!(all.all && all.items.len() == 20);
        demo.pass(0.5);
        let some = demo.changes(false);
        assert_eq!(some.items.iter().filter(|d| d.speed > 0).count(), 3);
        for _ in 0..2000 {
            demo.pass(1.0);
        }
        let end = demo.changes(true).items;
        assert!(end.iter().all(|d| d.state != State::Queued), "the queue has moved on");
        assert!(
            end.iter()
                .filter(|d| d.state == State::Done)
                .all(|d| Some(d.done) == d.total)
        );
    }

    #[test]
    fn plausible() {
        let mut demo = Demo::new();
        let mut speeds = Vec::new();
        for _ in 0..18 {
            demo.pass(1.0);
            speeds.push(demo.downloads.values().map(|m| m.d.speed).sum::<u64>());
        }
        assert!(speeds.is_sorted(), "{speeds:?}");
        for m in demo.downloads.values() {
            assert!(m.d.finished_at.is_none_or(|at| at > m.d.added_at), "{:?}", m.d.file);
            let code = |host| qldm_countries::Country::of(address_of(host, 0)).map(|c| c.code());
            let hosts = [
                "releases.ubuntu.com",
                "archive.org",
                "github.com",
                "nodejs.org",
                "cdimage.debian.org",
                "download.qgis.org",
            ];
            assert_eq!(hosts.map(code), ["GB", "US", "US", "US", "SE", "CH"].map(Some));
        }
    }

    #[test]
    fn it_obeys() {
        let mut demo = Demo::new();
        let new = qldm_ipc::NewDownload {
            url: "https://a.org/x.zip".into(),
            ask: true,
            ..Default::default()
        };
        let Ok(Reply::Download(d)) = demo.call(Request::Add(Box::new(new))) else {
            panic!()
        };
        assert!(d.asks && d.state == State::Running);
        let place = qldm_ipc::Destination {
            dir: Some(dir("Other")),
            name: Some("y.zip".into()),
        };
        demo.call(Request::Decide {
            id: d.id,
            answer: Decision::Later,
            place,
            always: false,
            files: None,
        })
        .unwrap();
        let Ok(Reply::Download(d)) = demo.call(Request::Get { id: d.id }) else {
            panic!()
        };
        assert_eq!((d.state, d.file), (State::Paused, Some(dir("Other").join("y.zip"))));
        demo.call(Request::Remove {
            ids: vec![d.id],
            delete_file: false,
        })
        .unwrap();
        assert_eq!(demo.changes(false).removed, [d.id]);
        let bad = serde_json::json!({"max_active": 0}).as_object().unwrap().clone();
        assert!(demo.call(Request::ChangeSettings(bad)).is_err());
    }
}
