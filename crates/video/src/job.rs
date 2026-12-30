//! A single video download: tracks, subtitles, merging and conversion.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use qldm_engine::check::mark_of_the_web;
use qldm_engine::{
    Download, Hosts, Ledger, Limit, Locate, Parts, PartsEnd, Phase, Progress, Request, Saved, Segment, Server, Source,
    Unfound, faults, fetch_parts, fetch_small, free_space, names, part_of, rename_patiently, state_of, write_whole,
};
use qldm_ipc::video::{InList, Kind, Page, Step, Wish};
use qldm_mux::{Container, SubtitleFile};
use serde::{Deserialize, Serialize};

use crate::choose::{self, Plan};
use crate::look::{Format, Looker, RECENT, Track, Video, no};
use crate::run::{Broken, run};

#[derive(Clone)]
pub struct Order {
    pub page: Page,
    pub wish: Wish,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub list: Option<InList>,
    pub connections: usize,
    pub ledger: Option<Arc<dyn Ledger>>,
}

#[derive(Clone)]
pub struct Common {
    pub looker: Arc<Looker>,
    pub bandwidth: Limit,
    pub hosts: Hosts,
    pub converter: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    pub step: Option<Step>,
    pub total: Option<u64>,
    pub about: bool,
    pub done: u64,
    pub speed: u64,
    pub connections: usize,
    pub may_pass: bool,
    pub segments: Vec<Segment>,
    pub note: Option<String>,
    pub server: Option<Server>,
}

/// Saved state, used to resume after a restart.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    version: u32,
    url: String,
    title: String,
    seconds: Option<f64>,
    kind: Kind,
    ext: String,
    as_it_is: bool,
    tracks: Vec<TrackEntry>,
    subtitles: Vec<SubtitleEntry>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    finished_as: Option<(String, u64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TrackEntry {
    file: String,
    format: String,
    whole: bool,
    bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SubtitleEntry {
    file: String,
    language: String,
    name: String,
}

const VERSION: u32 = 1;
const JOURNAL: &str = "job.json";
const OURS: [&str; 5] = ["job.json", "picture.", "sound.", "subtitles-", "joined."];
const LONGEST_NAME: usize = 120;
const LOOK_EVERY: Duration = Duration::from_millis(100);

enum Current {
    File(Download),
    Parts(Arc<Progress>),
}

struct Book {
    phase: Phase,
    step: Option<Step>,
    target: Option<PathBuf>,
    journal: Option<Journal>,
    there: Vec<u64>,
    current: Vec<(usize, Current)>,
    may_pass: bool,
}

struct Shared {
    order: Order,
    common: Common,
    limit: Limit,
    book: Mutex<Book>,
    changed: Condvar,
    pause: AtomicBool,
    cancel: AtomicBool,
    chosen: Mutex<Vec<Format>>,
}

#[derive(Clone)]
pub struct Job(Arc<Shared>);

enum Stop {
    Stopped,
    Failed { why: String, may_pass: bool },
}

impl From<Unfound> for Stop {
    fn from(u: Unfound) -> Stop {
        Stop::Failed {
            why: u.why,
            may_pass: u.may_pass,
        }
    }
}

fn fail(why: impl Into<String>, may_pass: bool) -> Stop {
    Stop::Failed {
        why: why.into(),
        may_pass,
    }
}

fn disk(path: &Path) -> impl FnOnce(io::Error) -> Stop {
    move |e| fail(format!("{}: {e}", path.display()), false)
}

fn read(folder: &Path) -> io::Result<Journal> {
    let journal: Journal = serde_json::from_slice(&std::fs::read(folder.join(JOURNAL))?).map_err(io::Error::other)?;
    let files = journal
        .tracks
        .iter()
        .map(|t| &t.file)
        .chain(journal.subtitles.iter().map(|s| &s.file));
    let sound = files.chain([&journal.ext]).all(|f| names::safe(f) == *f);
    if journal.version != VERSION || journal.tracks.is_empty() || !sound {
        return Err(io::Error::other("the video journal is damaged"));
    }
    Ok(journal)
}

impl Job {
    pub fn paused(mut order: Order, common: Common) -> Job {
        order.page.title = order.page.title.or_else(|| order.wish.title.clone());
        Job(Arc::new(Shared {
            order,
            common,
            limit: Limit::new(0),
            book: Mutex::new(Book {
                phase: Phase::Paused,
                step: None,
                target: None,
                journal: None,
                there: Vec::new(),
                current: Vec::new(),
                may_pass: false,
            }),
            changed: Condvar::new(),
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            chosen: Mutex::default(),
        }))
    }

    pub fn restore(target: &Path, order: Order, common: Common) -> io::Result<Job> {
        let folder = part_of(target);
        let job = Job::paused(order, common);
        let journal = match read(&folder) {
            Ok(j) if j.url != job.0.order.page.url => return Ok(job),
            Ok(j) => j,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::Other) => {
                if folder.is_dir() {
                    job.0.book().target = Some(target.to_path_buf());
                }
                return Ok(job);
            }
            Err(e) => return Err(e),
        };
        if let Some((name, size)) = &journal.finished_as {
            let file = target.with_file_name(names::safe(name));
            let there = std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == *size);
            if there && !folder.join(product(&journal)).exists() {
                job.0.report(target, &file, *size);
                let mut b = job.0.book();
                b.there = vec![*size];
                (b.target, b.journal) = (Some(file.clone()), Some(journal));
                b.phase = Phase::Done(file);
                drop(b);
                return Ok(job);
            }
        }
        let mut b = job.0.book();
        b.there = journal.tracks.iter().map(|t| bytes_there(&folder, t)).collect();
        b.target = Some(target.to_path_buf());
        b.journal = Some(journal);
        drop(b);
        Ok(job)
    }

    pub fn set_limit(&self, rate: u32) {
        self.0.limit.set(rate);
    }

    pub fn target(&self) -> Option<PathBuf> {
        self.0.book().target.clone()
    }

    pub fn status(&self) -> Status {
        let b = self.0.book();
        let mut status = Status {
            phase: b.phase.clone(),
            step: b.step,
            total: None,
            about: false,
            done: b.there.iter().sum(),
            speed: 0,
            connections: 0,
            may_pass: b.may_pass,
            segments: Vec::new(),
            note: b.journal.as_ref().and_then(|j| j.note.clone()),
            server: None,
        };
        let Some(journal) = &b.journal else { return status };
        let (mut at, mut all) = (0, Some(0));
        for (i, track) in journal.tracks.iter().enumerate() {
            let there = b.there.get(i).copied().unwrap_or(0);
            let current = b.current.iter().find(|(n, _)| *n == i).map(|(_, c)| c);
            let (done, total) = match current {
                Some(Current::File(d)) => {
                    let s = d.status();
                    status.speed += s.speed;
                    status.connections += s.connections;
                    status.done += s.done.saturating_sub(there);
                    let moved = s.segments.iter().map(|s| Segment {
                        start: s.start + at,
                        end: s.end + at,
                        ..*s
                    });
                    status.segments.extend(moved);
                    status.server = Some(s.server).filter(|s| !s.host.is_empty()).or(status.server);
                    (s.done, s.total.or(track.bytes))
                }
                Some(Current::Parts(p)) => {
                    let (done, total) = (p.done.load(SeqCst), p.total.load(SeqCst));
                    status.speed += p.speed.load(SeqCst);
                    status.connections += p.connections.load(SeqCst);
                    status.done = status.done - there + done;
                    status.about = true;
                    status.server = p.server.lock().unwrap().clone().or(status.server);
                    (done, Some(total).filter(|t| *t > 0).or(track.bytes))
                }
                None => {
                    status.about |= !track.whole && there == 0;
                    (there, track.bytes)
                }
            };
            all = all.zip(total).map(|(a, t)| a + t.max(done));
            let end = total.unwrap_or(done).max(done);
            if !matches!(current, Some(Current::File(_))) && end > 0 {
                let active = matches!(current, Some(Current::Parts(_)));
                status.segments.push(Segment {
                    start: at,
                    end: at + end,
                    done,
                    active,
                    speed: match current {
                        Some(Current::Parts(p)) => p.speed.load(SeqCst),
                        _ => 0,
                    },
                    server: match current {
                        Some(Current::Parts(p)) => p.server.lock().unwrap().as_ref().and_then(|s| s.address),
                        _ => None,
                    },
                    waiting: false,
                });
            }
            at += end;
        }
        status.total = all.filter(|t| *t > 0);
        status
    }

    pub fn phase(&self) -> Phase {
        self.0.book().phase.clone()
    }

    pub fn pause(&self) {
        if matches!(self.0.book().phase, Phase::Starting | Phase::Running) {
            self.0.pause.store(true, SeqCst);
        }
    }

    pub fn resume(&self) {
        {
            let mut b = self.0.book();
            if !matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
                return;
            }
            b.phase = Phase::Starting;
            b.may_pass = false;
        }
        self.0.pause.store(false, SeqCst);
        let shared = self.0.clone();
        std::thread::spawn(move || {
            let end = shared.run();
            let folder = shared.book().target.as_deref().map(part_of);
            if shared.cancel.load(SeqCst)
                && end.is_err()
                && let Some(folder) = &folder
            {
                clear(folder);
            }
            let mut b = shared.book();
            b.step = None;
            let current = std::mem::take(&mut b.current);
            if let (Some(folder), Some(j)) = (&folder, &mut b.journal)
                && end.is_err()
                && !shared.cancel.load(SeqCst)
            {
                // Sizes that only the server stated. Without them a paused video has no percentage.
                let mut is_new = false;
                for (i, current) in &current {
                    if let (Current::File(d), Some(track)) = (current, j.tracks.get_mut(*i))
                        && let Some(total) = d.status().total.filter(|t| track.bytes != Some(*t))
                    {
                        (track.bytes, is_new) = (Some(total), true);
                    }
                }
                if is_new {
                    let _ = save(folder, j);
                }
            }
            if let (Some(folder), Some(j)) = (&folder, &b.journal)
                && end.is_err()
            {
                b.there = j.tracks.iter().map(|t| bytes_there(folder, t)).collect();
            }
            b.phase = match end {
                Ok(file) => Phase::Done(file),
                Err(_) if shared.cancel.load(SeqCst) => Phase::Cancelled,
                Err(Stop::Stopped) => Phase::Paused,
                Err(Stop::Failed { why, may_pass }) => {
                    b.may_pass = may_pass;
                    Phase::Failed(why)
                }
            };
            shared.changed.notify_all();
        });
    }

    pub fn cancel(&self) {
        self.0.cancel.store(true, SeqCst);
        let mut b = self.0.book();
        if matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
            if let Some(t) = &b.target {
                clear(&part_of(t));
            }
            b.phase = Phase::Cancelled;
            self.0.changed.notify_all();
        }
    }

    pub fn wait(&self) -> Status {
        let mut b = self.0.book();
        while matches!(b.phase, Phase::Starting | Phase::Running) {
            b = self.0.changed.wait(b).unwrap_or_else(|e| e.into_inner());
        }
        drop(b);
        self.status()
    }
}

fn product(journal: &Journal) -> String {
    if journal.as_it_is {
        journal.tracks[0].file.clone()
    } else {
        format!("joined.{}", journal.ext)
    }
}

fn bytes_there(folder: &Path, track: &TrackEntry) -> u64 {
    let file = folder.join(&track.file);
    if let Ok(m) = std::fs::metadata(&file) {
        return m.len();
    }
    if track.whole {
        return Saved::read(&state_of(&file)).map_or(0, |s| s.done());
    }
    let journal = std::fs::read(state_of(&file)).ok();
    let journal = journal.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    journal.and_then(|j| j["bytes"].as_u64()).unwrap_or(0)
}

fn clear(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if OURS.iter().any(|o| name.starts_with(o)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(folder);
}

pub fn tidy_up(target: &Path, url: &str, file: &Path) {
    let folder = part_of(target);
    let name = file.file_name().map(|n| n.to_string_lossy());
    let ours =
        read(&folder).is_ok_and(|j| j.url == url && j.finished_as.as_ref().map(|(n, _)| n.as_str()) == name.as_deref());
    if ours {
        clear(&folder);
    }
}

/// Requests new links from the site when the current ones have expired.
struct Finder {
    shared: Arc<Shared>,
    track: usize,
    id: String,
}

struct There(Source);

impl Locate for There {
    fn locate(&self, _: bool) -> Result<Source, Unfound> {
        Ok(self.0.clone())
    }
}

impl Locate for Finder {
    fn locate(&self, fresh: bool) -> Result<Source, Unfound> {
        let age = if fresh { Duration::ZERO } else { RECENT };
        let video = self.shared.look(age, std::slice::from_ref(&self.id))?;
        let like = self.shared.chosen.lock().unwrap().get(self.track).cloned();
        let format = choose::same_format(&video, &self.id, like.as_ref())
            .ok_or_else(|| no("this quality is no longer available; add the video again", false))?;
        let until = std::time::Instant::now() + format.wait();
        while std::time::Instant::now() < until && !self.shared.stopped() {
            std::thread::sleep(LOOK_EVERY);
        }
        format.source()
    }
}

impl Shared {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopped(&self) -> bool {
        self.pause.load(SeqCst) || self.cancel.load(SeqCst)
    }

    fn go_on(&self) -> Result<(), Stop> {
        if self.stopped() { Err(Stop::Stopped) } else { Ok(()) }
    }

    fn look(&self, age: Duration, wanted: &[String]) -> Result<Arc<Video>, Unfound> {
        self.book().step = Some(Step::Looking);
        let result = self
            .common
            .looker
            .look(&self.order.page, age, wanted, &|| self.stopped());
        self.book().step = None;
        result
    }

    fn run(self: &Arc<Self>) -> Result<PathBuf, Stop> {
        std::fs::create_dir_all(&self.order.dir).map_err(disk(&self.order.dir))?;
        let known = self.book().journal.clone();
        let (target, mut journal) = match known {
            Some(j) => (self.book().target.clone().unwrap_or_default(), j),
            None => self.begin()?,
        };
        self.go_on()?;
        self.book().phase = Phase::Running;
        self.changed.notify_all();
        let folder = part_of(&target);
        self.has_room(&folder, &journal)?;
        self.fetch_tracks(&folder, &mut journal)?;
        self.fetch_subtitles(&folder, &mut journal)?;
        if !journal.as_it_is {
            self.book().step = Some(Step::Joining);
            self.join(&folder, &mut journal)?;
        }
        self.finish(&target, journal)
    }

    fn begin(self: &Arc<Self>) -> Result<(PathBuf, Journal), Stop> {
        let video = self.look(RECENT, &self.order.wish.formats)?;
        self.go_on()?;
        let wish = &self.order.wish;
        if video.formats.is_empty() {
            return Err(fail("this address is a playlist", false));
        }
        let plan = choose::plan(&video, wish).ok_or_else(|| fail("the requested format is not available", false))?;
        let formats: Vec<Format> = plan
            .formats
            .iter()
            .filter_map(|id| video.formats.iter().find(|f| f.id == *id).cloned())
            .collect();
        let journal = self.journal(&video, &plan, &formats);
        *self.chosen.lock().unwrap() = formats;

        let own = self.book().target.clone();
        let target = match own {
            Some(t) => t,
            None => self.claim(&video, &plan.ext)?,
        };
        let folder = part_of(&target);
        save(&folder, &journal).map_err(disk(&folder))?;
        faults::at("video-planned");
        let mut b = self.book();
        b.there = vec![0; journal.tracks.len()];
        (b.target, b.journal) = (Some(target.clone()), Some(journal.clone()));
        Ok((target, journal))
    }

    fn journal(&self, video: &Video, plan: &Plan, formats: &[Format]) -> Journal {
        let wanted = self.order.wish.subtitles.iter();
        let subtitles = wanted
            .filter_map(|language| in_language(&video.subtitles, language))
            .filter(|_| plan.kind == Kind::Video);
        Journal {
            version: VERSION,
            url: self.order.page.url.clone(),
            title: video.title.clone(),
            seconds: video.seconds,
            kind: plan.kind,
            as_it_is: plan.as_it_is && subtitles.clone().next().is_none(),
            ext: plan.ext.clone(),
            tracks: formats
                .iter()
                .enumerate()
                .map(|(i, f)| TrackEntry {
                    file: format!(
                        "{}.{}",
                        if i == 0 && plan.kind == Kind::Video {
                            "picture"
                        } else {
                            "sound"
                        },
                        names::safe(&f.ext)
                    ),
                    format: f.id.clone(),
                    whole: f.is_file(),
                    bytes: f.filesize.or(f.filesize_approx).map(|n| n as u64),
                })
                .collect(),
            subtitles: subtitles
                .enumerate()
                .map(|(i, t)| SubtitleEntry {
                    file: format!("subtitles-{i}.{}", t.ext),
                    language: t.language.clone(),
                    name: t.name.clone(),
                })
                .collect(),
            note: None,
            finished_as: None,
        }
    }

    fn claim(&self, video: &Video, ext: &str) -> Result<PathBuf, Stop> {
        let ending = format!(".{ext}");
        let shown = self.order.wish.title.as_deref().filter(|t| !t.trim().is_empty());
        let list = self.order.list.as_ref();
        let name = match (&self.order.name, shown.unwrap_or(&video.title), list) {
            (Some(name), ..) => name.clone(),
            (None, title, Some(list)) => list.name(title, video.season, video.episode),
            (None, title, None) => title.into(),
        };
        let stem = name.strip_suffix(&ending).unwrap_or(&name);
        let stem: String = names::safe(stem).chars().take(LONGEST_NAME).collect();
        let name = names::safe(&format!("{}{ending}", stem.trim_end_matches(['.', ' '])));
        for target in names::candidates(&self.order.dir, &name) {
            if target.exists() || state_of(&target).exists() {
                continue;
            }
            let folder = part_of(&target);
            match std::fs::create_dir(&folder) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                made => made.map_err(disk(&folder))?,
            }
            faults::at("video-claimed");
            let season = list.filter(|l| l.folder && l.season.is_none()).and(video.season);
            let sorted = |l: &Arc<dyn Ledger>| season.map_or(Ok(()), |s| l.sorted(&InList::season_folder(s)));
            if let Some(l) = &self.order.ledger
                && let Err(e) = sorted(l).and_then(|()| l.placed(&target))
            {
                let _ = std::fs::remove_dir(&folder);
                return Err(fail(e.to_string(), false));
            }
            faults::at("video-placed");
            self.book().target = Some(target.clone());
            return Ok(target);
        }
        unreachable!("there is always another number")
    }

    fn has_room(&self, folder: &Path, journal: &Journal) -> Result<(), Stop> {
        let there: u64 = journal.tracks.iter().map(|t| bytes_there(folder, t)).sum();
        let all: u64 = journal.tracks.iter().filter_map(|t| t.bytes).sum();
        let needed = all.saturating_sub(there) + if journal.as_it_is { 0 } else { all };
        match free_space(folder) {
            Some(free) if free < needed => {
                let mb = |n: u64| n.div_ceil(1_000_000);
                let why = format!(
                    "not enough disk space: {} MB required, {} MB available",
                    mb(needed),
                    mb(free)
                );
                Err(fail(why, false))
            }
            _ => Ok(()),
        }
    }

    fn fetch_tracks(self: &Arc<Self>, folder: &Path, journal: &mut Journal) -> Result<(), Stop> {
        let broken = AtomicBool::new(false);
        let tracks = journal.tracks.clone();
        let journal = Mutex::new(journal);
        let fetch = |i: usize| {
            let bytes = self.fetch(folder, i, &tracks[i], &broken)?;
            let mut journal = journal.lock().unwrap_or_else(|e| e.into_inner());
            journal.tracks[i].bytes = Some(bytes);
            let mut b = self.book();
            b.current.retain(|(n, _)| *n != i);
            b.there.resize(tracks.len(), 0);
            b.there[i] = bytes;
            b.journal = Some(journal.clone());
            drop(b);
            save(folder, &journal).map_err(disk(folder))?;
            faults::at("track-there");
            Ok(())
        };
        let ends: Vec<Result<(), Stop>> = std::thread::scope(|scope| {
            let (fetch, broken) = (&fetch, &broken);
            let one = |i| {
                scope.spawn(move || {
                    let end = fetch(i);
                    broken.fetch_or(end.is_err(), SeqCst);
                    end
                })
            };
            let all: Vec<_> = (0..tracks.len()).map(one).collect();
            let ended = |t: std::thread::ScopedJoinHandle<_>| {
                t.join().unwrap_or_else(|_| Err(fail("the process failed", true)))
            };
            all.into_iter().map(ended).collect()
        });
        let (failed, stopped): (Vec<_>, Vec<_>) = ends
            .into_iter()
            .filter_map(Result::err)
            .partition(|e| matches!(e, Stop::Failed { .. }));
        failed.into_iter().chain(stopped).next().map_or(Ok(()), Err)
    }

    fn fetch(self: &Arc<Self>, folder: &Path, i: usize, track: &TrackEntry, broken: &AtomicBool) -> Result<u64, Stop> {
        let stopped = || self.stopped() || broken.load(SeqCst);
        let file = folder.join(&track.file);
        if let Ok(m) = std::fs::metadata(&file) {
            return Ok(m.len());
        }
        self.go_on()?;
        let locate = Arc::new(Finder {
            shared: self.clone(),
            track: i,
            id: track.format.clone(),
        });
        if !track.whole {
            let parts = Parts {
                target: file,
                locate,
                connections: self.order.connections,
                limit: self.limit.clone(),
                global: self.common.bandwidth.clone(),
                hosts: self.common.hosts.clone(),
            };
            let progress = Arc::new(Progress::default());
            progress.done.store(bytes_there(folder, track), SeqCst);
            self.book().current.push((i, Current::Parts(progress.clone())));
            return fetch_parts(&parts, &progress, &stopped).map_err(|e| match e {
                PartsEnd::Stopped => Stop::Stopped,
                PartsEnd::Failed { why, may_pass } => fail(why, may_pass),
            });
        }
        let request = Request {
            url: format!("{}#qldm-format={}", self.order.page.url, track.format),
            dir: folder.to_path_buf(),
            name: Some(track.file.clone()),
            connections: self.order.connections,
            locate: Some(locate),
            ..Default::default()
        };
        let d = Download::restore(&file, request).map_err(disk(&file))?;
        d.share_limit(self.common.bandwidth.clone());
        d.share_hosts(self.common.hosts.clone());
        self.book().current.push((i, Current::File(d.clone())));
        d.set_limit(self.limit.rate());
        d.resume();
        loop {
            if d.limit() != self.limit.rate() {
                d.set_limit(self.limit.rate());
            }
            if stopped() {
                d.pause();
            }
            let status = d.status();
            match status.phase {
                Phase::Starting | Phase::Running => std::thread::sleep(LOOK_EVERY),
                Phase::Paused | Phase::Cancelled => return Err(Stop::Stopped),
                Phase::Failed(why) => return Err(fail(why, status.may_pass)),
                Phase::Done(_) => {
                    let page = |t: &String| t.trim_start().to_ascii_lowercase().starts_with("text/html");
                    if status.content_type.as_ref().is_some_and(page) {
                        let _ = std::fs::remove_file(&file);
                        return Err(fail("the server sent a web page instead of the video", false));
                    }
                    return Ok(status.done);
                }
            }
        }
    }

    fn fetch_subtitles(&self, folder: &Path, journal: &mut Journal) -> Result<(), Stop> {
        let mut missing = Vec::new();
        let mut there = Vec::new();
        for entry in std::mem::take(&mut journal.subtitles) {
            let file = folder.join(&entry.file);
            let mut tries = 0;
            while !file.exists() {
                self.go_on()?;
                let video = self.look(RECENT, &[]);
                let track = video
                    .ok()
                    .and_then(|v| v.subtitles.iter().find(|t| t.language == entry.language).cloned());
                let Some(track) = track else { break };
                match self.fetch_text(&track.url, &file) {
                    Ok(text) if looks_like_subtitles(&text) => write_whole(&file, &text).map_err(disk(&file))?,
                    Err(e) if e.may_pass && tries < 3 => {
                        tries += 1;
                        for _ in 0..(20 << tries) {
                            self.go_on()?;
                            std::thread::sleep(LOOK_EVERY);
                        }
                    }
                    _ => break,
                }
            }
            if file.exists() {
                there.push(entry)
            } else {
                missing.push(entry.name)
            }
        }
        journal.subtitles = there;
        if !missing.is_empty() {
            note(journal, format!("Subtitles not available ({}).", missing.join(", ")));
        }
        Ok(())
    }

    fn fetch_text(&self, url: &str, file: &Path) -> Result<Vec<u8>, Unfound> {
        let source = Source {
            url: url.into(),
            referer: self.order.page.referer.clone(),
            user_agent: self.order.page.user_agent.clone(),
            ..Default::default()
        };
        let (_, text) = fetch_small(source.clone(), 32 << 20)?;
        if !text.starts_with(b"#EXTM3U") {
            return Ok(text);
        }
        let target = file.with_extension("parts");
        let parts = Parts {
            target: target.clone(),
            locate: Arc::new(There(source)),
            connections: self.order.connections,
            limit: self.limit.clone(),
            global: self.common.bandwidth.clone(),
            hosts: self.common.hosts.clone(),
        };
        fetch_parts(&parts, &Arc::default(), &|| self.stopped()).map_err(|e| match e {
            PartsEnd::Stopped => no("stopped", true),
            PartsEnd::Failed { why, may_pass } => no(why, may_pass),
        })?;
        let all = std::fs::read(&target).map_err(|e| no(e.to_string(), false))?;
        let _ = std::fs::remove_file(&target);
        let all = String::from_utf8_lossy(&all).replace("\r\n", "\n");
        let files: Vec<String> = all.split("WEBVTT").skip(1).map(|f| format!("WEBVTT{f}")).collect();
        Ok(qldm_mux::subtitles::join(&files).into_bytes())
    }

    fn join(&self, folder: &Path, journal: &mut Journal) -> Result<(), Stop> {
        self.go_on()?;
        let mut order = qldm_mux::Order {
            files: journal.tracks.iter().map(|t| folder.join(&t.file)).collect(),
            only_sound: journal.kind == Kind::Audio,
            subtitles: journal
                .subtitles
                .iter()
                .map(|s| SubtitleFile {
                    path: folder.join(&s.file),
                    language: s.language.clone(),
                    name: s.name.clone(),
                })
                .collect(),
            container: Container::by_ending(&journal.ext).unwrap_or(Container::Matroska),
            title: journal.title.clone(),
            to: folder.join(product(journal)),
        };
        let mut result = self.write(&order);
        if order.container == Container::Mp3 && matches!(result, Err(qldm_mux::Error::Unknown(_))) {
            order.files = vec![self.convert(folder, &order)?];
            result = self.write(&order);
        }
        let written = result.map_err(|e| {
            let _ = std::fs::remove_file(&order.to);
            match e {
                qldm_mux::Error::Stopped => Stop::Stopped,
                qldm_mux::Error::Io(e) if e.kind() == io::ErrorKind::StorageFull => {
                    fail("not enough disk space to merge video and audio", false)
                }
                e => fail(format!("video and audio could not be merged: {e}"), false),
            }
        })?;
        if let Some(said) = journal.seconds
            && written > 0.0
            && written < said * 0.95 - 2.0
        {
            let clock = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
            note(
                journal,
                format!("Duration is {}, expected {}.", clock(written), clock(said)),
            );
        }
        faults::at("joined");
        Ok(())
    }

    fn write(&self, order: &qldm_mux::Order) -> qldm_mux::Result<f64> {
        qldm_mux::join(order, &|| self.stopped())
    }

    fn convert(&self, folder: &Path, order: &qldm_mux::Order) -> Result<PathBuf, Stop> {
        let (from, to) = (folder.join("joined.before.m4a"), folder.join("joined.before.mp3"));
        let before = qldm_mux::Order {
            files: order.files.clone(),
            only_sound: true,
            subtitles: Vec::new(),
            container: Container::M4a,
            title: String::new(),
            to: from.clone(),
        };
        let made = self.write(&before).map_err(|e| match e {
            qldm_mux::Error::Stopped => Stop::Stopped,
            e => fail(format!("the audio could not be read: {e}"), false),
        });
        let result = made.and_then(|_| {
            let mut command = crate::mp3::command(&self.common.converter, &from, &to);
            let output = run(&mut command, b"", Duration::from_secs(4 * 3600), 1 << 20, &|| {
                self.stopped()
            });
            match output {
                Ok(o) if o.ok => Ok(to),
                Ok(o) => Err(fail(format!("MP3 conversion failed: {}", o.err.trim()), false)),
                Err(Broken::Stopped) => Err(Stop::Stopped),
                Err(Broken::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(fail(crate::mp3::MISSING, false)),
                Err(e) => Err(fail(format!("MP3 conversion failed: {e:?}"), false)),
            }
        });
        let _ = std::fs::remove_file(&from);
        result
    }

    fn finish(&self, target: &Path, mut journal: Journal) -> Result<PathBuf, Stop> {
        let folder = part_of(target);
        let file = folder.join(product(&journal));
        if self.cancel.load(SeqCst) {
            return Err(Stop::Stopped);
        }
        let flushed = std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .and_then(|f| f.sync_all().map(|()| f));
        let size = flushed.and_then(|f| f.metadata()).map_err(disk(&file))?.len();
        mark_of_the_web(&file, &self.order.page.url, None);
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for to in names::candidates(target.parent().unwrap_or(Path::new("")), &name) {
            if to.exists() {
                continue;
            }
            let new = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            journal.finished_as = Some((new, size));
            save(&folder, &journal).map_err(disk(&folder))?;
            faults::at("video-named");
            match rename_patiently(&file, &to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                renamed => renamed.map_err(disk(&to))?,
            }
            faults::at("video-renamed");
            self.report(target, &to, size);
            let mut b = self.book();
            b.there = vec![size];
            journal.tracks.truncate(1);
            journal.tracks[0].bytes = Some(size);
            (b.target, b.journal) = (Some(to.clone()), Some(journal));
            return Ok(to);
        }
        unreachable!("there is always another number")
    }

    fn report(&self, target: &Path, file: &Path, size: u64) {
        if self
            .order
            .ledger
            .as_ref()
            .is_none_or(|l| l.finished(file, size).is_ok())
        {
            faults::at("video-finished");
            clear(&part_of(target));
        }
    }
}

fn save(folder: &Path, journal: &Journal) -> io::Result<()> {
    write_whole(&folder.join(JOURNAL), &serde_json::to_vec(journal)?)
}

fn note(journal: &mut Journal, text: String) {
    let note = journal.note.get_or_insert_default();
    if !note.contains(&text) {
        *note = format!("{note} {text}").trim().to_string();
    }
}

/// The subtitles in a language, or in a variant of it such as `en-US` for `en`.
fn in_language<'a>(all: &'a [Track], language: &str) -> Option<&'a Track> {
    let base = |l: &str| l.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    let variant = |t: &&Track| !language.contains(['-', '_']) && base(&t.language) == base(language);
    all.iter()
        .find(|t| t.language == language)
        .or_else(|| all.iter().find(variant))
}

fn looks_like_subtitles(text: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&text[..text.len().min(4096)]).into_owned();
    let start = start.trim_start_matches('\u{feff}').trim_start();
    start.starts_with("WEBVTT") || start.contains("-->")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert!(looks_like_subtitles(b"\xef\xbb\xbfWEBVTT\n") && !looks_like_subtitles(b"<html>"));
        assert!(free_space(&std::env::temp_dir()).is_some_and(|n| n > 0));
    }

    #[test]
    fn only_its_own_files_are_deleted() {
        let dir = testkit::folder("video-job", "clear");
        let folder = dir.join("v.mp4.qlpart");
        std::fs::create_dir(&folder).unwrap();
        for f in ["job.json", "picture.mp4.qlpart", "joined.mp4", "mine.txt"] {
            std::fs::write(folder.join(f), "x").unwrap();
        }
        clear(&folder);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_file(folder.join("mine.txt")).unwrap();
        clear(&folder);
        assert!(!folder.exists());
    }
}
