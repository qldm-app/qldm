//! A single HTTP download: probing, segments, retries, the journal and completion.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::helpers::{Help, Helper, Mate};
use crate::hosts::{Hosts, Owner, Slot};
use crate::net::{self, Fail, Identity};
use crate::pace::{self, Balance, Grower, MOST_CONNECTIONS, Moment, Pace, Part, START_CONNECTIONS};
use crate::pieces::{self, Piece, Saved};
use crate::server::{self, Server};
use crate::{PART_EXT, Request, Unfound, names};

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Starting,
    Running,
    Paused,
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    pub name: Option<String>,
    pub total: Option<u64>,
    pub content_type: Option<String>,
    pub done: u64,
    pub speed: u64,
    pub may_pass: bool,
    pub connections: usize,
    pub resumable: bool,
    pub segments: Vec<Segment>,
    pub server: Server,
    pub mirrors: Vec<Mirror>,
    pub helpers: Vec<Help>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub done: u64,
    pub active: bool,
    pub speed: u64,
    /// The address of the server that sends or sent this part.
    pub server: Option<IpAddr>,
    /// The request is sent, but there is no data yet.
    pub waiting: bool,
    /// The position in `Status::helpers` of the device that loads or loaded this part
    pub helper: Option<usize>,
}

fn segments_of(b: &Book) -> Vec<Segment> {
    if b.pieces.is_empty() {
        let end = b.total.unwrap_or(b.streamed).max(b.streamed);
        return if end == 0 {
            Vec::new()
        } else {
            vec![Segment {
                start: 0,
                end,
                done: b.streamed,
                active: b.phase == Phase::Running,
                speed: b.speed,
                server: b.server.address,
                waiting: b.streamed == 0,
                helper: None,
            }]
        };
    }
    let now = Instant::now();
    let mut out: Vec<Segment> = b
        .pieces
        .iter()
        .enumerate()
        .map(|(i, p)| Segment {
            start: p.start,
            end: p.end,
            done: p.done.min(p.end - p.start),
            active: b.busy.get(i).copied().unwrap_or(false),
            speed: match b.paces.get(i) {
                Some(Some(pace)) if b.busy.get(i) == Some(&true) => pace.speed(now, p.done).unwrap_or(0.0) as u64,
                _ => 0,
            },
            server: b.servers.get(i).copied().flatten(),
            waiting: b.busy.get(i) == Some(&true) && b.paces.get(i).is_none_or(Option::is_none),
            helper: b.sources.get(i).and_then(|s| mate_of(*s)),
        })
        .collect();
    out.sort_by_key(|s| s.start);
    out
}

/// Another address of the same file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mirror {
    pub url: String,
    pub standing: Standing,
    /// Active connections
    pub connections: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    #[default]
    New,
    Checking,
    /// The file is the same.
    Good,
    Bad(String),
}

/// A mirror while the download runs.
struct Twin {
    url: String,
    standing: Standing,
    /// The address after redirects
    location: String,
    identity: Identity,
    /// The server accepts no more connections.
    is_full: bool,
}

/// The server of the main address
const MAIN: usize = 0;
/// The sources from this number on are the helpers.
const HELPERS: usize = 1 << 16;
/// The source of a segment that is about to get one
const UNDECIDED: usize = usize::MAX;

fn mate_of(source: usize) -> Option<usize> {
    source.checked_sub(HELPERS).filter(|_| source != UNDECIDED)
}

struct Book {
    phase: Phase,
    finished: Option<std::time::SystemTime>,
    /// The requested URL. `location` is the URL after redirects.
    url: String,
    was: Option<String>,
    location: Option<String>,
    name: Option<String>,
    /// Path of the finished file.
    target: Option<PathBuf>,
    total: Option<u64>,
    ranges: bool,
    identity: Identity,
    content_type: Option<String>,
    /// Why the workers stop before the file is complete.
    halt: Option<Halt>,
    pieces: Vec<Piece>,
    busy: Vec<bool>,
    paces: Vec<Option<Pace>>,
    servers: Vec<Option<IpAddr>>,
    /// The source of each segment: the main address, the number of the mirror plus one, or `HELPERS` plus the number
    /// of the helper
    sources: Vec<usize>,
    twins: Vec<Twin>,
    mates: Vec<Mate>,
    /// The main address does not answer. The mirrors are used until then.
    main_rests: Option<Instant>,
    /// Where a player reads, and when it last asked
    wanted: Option<(u64, Instant)>,
    server: Server,
    /// Time until the server answers a request.
    setup: Duration,
    /// Bytes received beyond the end of a segment. Compared with the next segment to detect a changed file.
    tails: Vec<(u64, Vec<u8>)>,
    /// Highest speed of a single connection.
    best: f64,
    /// Bytes received from a server without range support.
    streamed: u64,
    workers: usize,
    /// The server rejected additional connections.
    capped: bool,
    last_error: Option<String>,
    may_pass: bool,
    /// Connections given up for other downloads.
    yielded: usize,
    /// Consecutive attempts without progress.
    fruitless: u32,
    speed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Halt {
    Refused,
    Changed,
}

enum End {
    Over(Phase),
    Halted(Halt),
}

struct Shared {
    global: std::sync::OnceLock<crate::Limit>,
    hosts: std::sync::OnceLock<Hosts>,
    owner: Owner,
    limit: crate::Limit,
    req: Request,
    sent: Mutex<Arc<Request>>,
    stale: AtomicBool,
    book: Mutex<Book>,
    changed: Condvar,
    pause: AtomicBool,
    cancel: AtomicBool,
    run: AtomicU64,
    writing: RwLock<()>,
    part: Mutex<Option<(PathBuf, Weak<File>)>>,
}

impl Shared {
    fn new(req: Request) -> Shared {
        Shared {
            owner: Owner::new(),
            global: Default::default(),
            hosts: Default::default(),
            limit: crate::Limit::new(0),
            book: Mutex::new(Book {
                twins: req.mirrors.iter().map(|m| Twin::new(m)).collect(),
                ..Book::new(req.url.clone())
            }),
            sent: Mutex::new(Arc::new(req.clone())),
            stale: AtomicBool::new(false),
            req,
            changed: Condvar::new(),
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            run: AtomicU64::new(0),
            writing: RwLock::new(()),
            part: Mutex::new(None),
        }
    }

    fn open_part(&self, path: PathBuf) -> std::io::Result<Arc<File>> {
        let mut part = self.part.lock().unwrap();
        if let Some((held, file)) = part.as_ref()
            && *held == path
            && let Some(file) = file.upgrade()
        {
            return Ok(file);
        }
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            const FILE_SHARE_DELETE: u32 = 4;
            options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
        }
        let file = options.open(&path)?;
        // Windows denies a second writer when the file is opened. File systems without locks are accepted.
        #[cfg(unix)]
        if let Err(std::fs::TryLockError::WouldBlock) = file.try_lock() {
            return Err(std::io::ErrorKind::ResourceBusy.into());
        }
        let file = Arc::new(file);
        *part = Some((path, Arc::downgrade(&file)));
        Ok(file)
    }

    /// Reserves a free file name by creating the part file.
    fn claim(&self, name: &str) -> std::io::Result<(PathBuf, Arc<File>)> {
        for target in names::candidates(&self.req.dir, name) {
            if target.exists() || state_of(&target).exists() {
                continue;
            }
            let part = part_of(&target);
            match self.open_part(part.clone()) {
                Ok(file) if file.metadata()?.len() == 0 => {
                    crate::faults::at("claimed");
                    if let Some(l) = &self.req.ledger
                        && let Err(e) = l.placed(&target)
                    {
                        drop(file);
                        let _ = std::fs::remove_file(part);
                        return Err(e);
                    }
                    crate::faults::at("placed");
                    return Ok((target, file));
                }
                Ok(_) => {}
                Err(_) if part.exists() => {}
                Err(e) => return Err(e),
            }
        }
        unreachable!("there is always another number")
    }

    fn sent(&self) -> Arc<Request> {
        self.sent.lock().unwrap().clone()
    }

    /// Mirrors get no cookies or credentials.
    fn for_mirror(&self, url: &str) -> Arc<Request> {
        Arc::new(Request {
            url: url.to_owned(),
            user_agent: self.req.user_agent.clone(),
            ..Request::default()
        })
    }

    fn hosts(&self) -> &Hosts {
        self.hosts.get_or_init(Hosts::default)
    }

    fn fail(&self, why: impl Into<String>, may_pass: bool) -> Phase {
        self.book.lock().unwrap().may_pass = may_pass;
        Phase::Failed(why.into())
    }

    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || self.pause.load(Ordering::SeqCst)
    }

    fn book_of(&self, run: u64) -> Option<MutexGuard<'_, Book>> {
        let b = self.book.lock().unwrap();
        (self.run.load(Ordering::SeqCst) == run).then_some(b)
    }

    fn leave_run(&self) {
        let _writing = self.writing.write().unwrap();
        let _book = self.book.lock().unwrap();
        self.run.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct Download {
    shared: Arc<Shared>,
}

/// Attempts without progress before the download fails.
const MAX_FRUITLESS: u32 = 6;
const BUF: usize = 256 * 1024;
const LEAVE_AFTER: Duration = Duration::from_millis(500);
const LOOK_EVERY: Duration = Duration::from_millis(100);
const UNDECIDED_FOR: Duration = Duration::from_secs(5);
const SAVE_EVERY: Duration = Duration::from_secs(2);
const SAVE_AT_LEAST_EVERY: Duration = Duration::from_secs(8);

impl Download {
    pub fn paused(req: Request) -> Download {
        let d = Download::new(req);
        d.shared.book.lock().unwrap().phase = Phase::Paused;
        d
    }

    pub fn start(req: Request) -> Download {
        let d = Download::new(req);
        d.spawn_leader(None);
        d
    }

    /// Continues from a journal, for example after a restart.
    pub fn continue_from(state: &Path, req: Request) -> std::io::Result<Download> {
        let d = Download::paused_from(state, req)?;
        d.resume();
        Ok(d)
    }

    pub fn paused_from(state: &Path, mut req: Request) -> std::io::Result<Download> {
        let saved = Saved::read(state)?;
        if req.url.is_empty() || saved.was.as_ref() != Some(&req.url) {
            req.url = saved.url.clone();
        }
        if req.dir.as_os_str().is_empty() {
            req.dir = state.parent().map(Path::to_path_buf).unwrap_or_default();
        }
        let d = Download::new(req);
        if let Some(name) = &saved.finished_as {
            let file = d.shared.req.dir.join(names::safe(name));
            let part = part_of(state_target(state).as_deref().unwrap_or(&file));
            if !part.exists() && std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == saved.total) {
                report_finished(&d.shared.req, &file, saved.total, state);
                let mut b = d.shared.book.lock().unwrap();
                b.name = file.file_name().map(|n| n.to_string_lossy().into_owned());
                b.target = Some(file.clone());
                b.total = Some(saved.total);
                b.streamed = saved.total;
                b.phase = Phase::Done(file);
                drop(b);
                return Ok(d);
            }
        }
        {
            let name = names::safe(&saved.name);
            let mut b = d.shared.book.lock().unwrap();
            b.phase = Phase::Paused;
            b.target = Some(d.shared.req.dir.join(&name));
            b.name = Some(name);
            b.location = saved.location;
            b.was = saved.was;
            b.total = Some(saved.total);
            b.ranges = true;
            b.identity = saved.identity;
            b.content_type = saved.content_type;
            b.busy = vec![false; saved.pieces.len()];
            b.paces = vec![None; saved.pieces.len()];
            b.servers = vec![None; saved.pieces.len()];
            b.sources = vec![MAIN; saved.pieces.len()];
            b.pieces = saved.pieces;
        }
        Ok(d)
    }

    /// Restores the download of `target` from its journal.
    pub fn restore(target: &Path, req: Request) -> std::io::Result<Download> {
        let state = state_of(target);
        match Saved::read(&state) {
            Ok(saved) if saved.url != req.url && saved.was.as_ref() != Some(&req.url) => {
                return Ok(Download::paused(req));
            }
            Ok(_) => return Download::paused_from(&state, req),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::Other) => {}
            Err(e) => return Err(e),
        }
        let d = Download::paused(req);
        let mut b = d.shared.book.lock().unwrap();
        b.name = target.file_name().map(|n| n.to_string_lossy().into_owned());
        b.target = Some(target.to_path_buf());
        drop(b);
        Ok(d)
    }

    pub fn target(&self) -> Option<PathBuf> {
        self.shared.book.lock().unwrap().target.clone()
    }

    pub fn url(&self) -> String {
        self.shared.book.lock().unwrap().url.clone()
    }

    pub fn finished(&self) -> Option<std::time::SystemTime> {
        self.shared.book.lock().unwrap().finished
    }

    fn new(req: Request) -> Download {
        Download {
            shared: Arc::new(Shared::new(req)),
        }
    }

    pub fn share_limit(&self, global: crate::Limit) {
        let _ = self.shared.global.set(global);
    }

    pub fn share_hosts(&self, hosts: Hosts) {
        let _ = self.shared.hosts.set(hosts);
    }

    pub fn set_limit(&self, rate: u32) {
        self.shared.limit.set(rate);
    }

    pub fn limit(&self) -> u32 {
        self.shared.limit.rate()
    }

    pub fn phase(&self) -> Phase {
        self.shared.book.lock().unwrap().phase.clone()
    }

    pub fn status(&self) -> Status {
        let b = self.shared.book.lock().unwrap();
        Status {
            phase: b.phase.clone(),
            name: b.name.clone(),
            total: b.total,
            content_type: b.content_type.clone(),
            done: b.done(),
            speed: if b.phase == Phase::Running { b.speed } else { 0 },
            may_pass: b.may_pass,
            connections: b.workers,
            resumable: b.ranges && b.total.is_some(),
            segments: segments_of(&b),
            server: b.server.clone(),
            mirrors: b.mirrors(),
            helpers: b.helpers(),
        }
    }

    /// Downloads the data after this position first, for a while.
    pub fn want(&self, at: u64) {
        self.shared.book.lock().unwrap().wanted = Some((at, Instant::now()));
    }

    /// The number of bytes that are downloaded without a gap after a position.
    pub fn available(&self, at: u64) -> u64 {
        let b = self.shared.book.lock().unwrap();
        match (&b.phase, b.total) {
            (Phase::Done(_), Some(total)) => total.saturating_sub(at),
            _ if b.pieces.is_empty() => b.streamed.saturating_sub(at),
            _ => pieces::reach(&b.pieces, at) - at,
        }
    }

    /// The file with the data so far.
    pub fn file(&self) -> Option<PathBuf> {
        let b = self.shared.book.lock().unwrap();
        match &b.phase {
            Phase::Done(file) => Some(file.clone()),
            _ => b.target.as_deref().map(part_of),
        }
    }

    /// Replaces the mirrors. Known ones keep their state.
    pub fn set_mirrors(&self, urls: &[String]) {
        let mut b = self.shared.book.lock().unwrap();
        for twin in &mut b.twins {
            // The positions must not change while the download runs.
            if !urls.contains(&twin.url) {
                twin.standing = Standing::Bad(REMOVED.into());
            }
        }
        for url in urls {
            match b.twins.iter_mut().find(|t| t.url == *url) {
                Some(twin) if matches!(twin.standing, Standing::Bad(_)) => twin.standing = Standing::New,
                Some(_) => {}
                None => b.twins.push(Twin::new(url)),
            }
        }
    }

    /// Lets another device load parts of the file. One that is known or has failed is used again.
    pub fn add_helper(&self, helper: Arc<dyn Helper>) {
        let mut b = self.shared.book.lock().unwrap();
        match b.mates.iter_mut().find(|m| m.helper.id() == helper.id()) {
            Some(mate) => {
                (mate.helper, mate.full, mate.failed, mate.again) = (helper, None, 0, None);
                if mate.standing != Standing::Good {
                    mate.standing = Standing::New;
                }
            }
            None => b.mates.push(Mate::new(helper)),
        }
    }

    /// Its parts go to the others.
    pub fn remove_helper(&self, id: &str) {
        let mut b = self.shared.book.lock().unwrap();
        // The positions must not change while the download runs.
        if let Some(mate) = b.mates.iter_mut().find(|m| m.helper.id() == id) {
            (mate.standing, mate.again) = (Standing::Bad(REMOVED.into()), None);
        }
    }

    pub fn pause(&self) {
        let b = self.shared.book.lock().unwrap();
        if matches!(b.phase, Phase::Running | Phase::Starting) {
            self.shared.pause.store(true, Ordering::SeqCst);
        }
    }

    pub fn resume(&self) {
        let saved = {
            let mut b = self.shared.book.lock().unwrap();
            if !matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
                return;
            }
            b.phase = Phase::Starting;
            b.fruitless = 0;
            b.last_error = None;
            b.may_pass = false;
            b.capped = false;
            b.saved()
        };
        self.shared.pause.store(false, Ordering::SeqCst);
        self.spawn_leader(saved);
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
        let mut b = self.shared.book.lock().unwrap();
        if matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
            if let Some(t) = &b.target {
                remove_part(t);
            }
            b.phase = Phase::Cancelled;
            self.shared.changed.notify_all();
        }
    }

    pub fn wait(&self) -> Status {
        let mut b = self.shared.book.lock().unwrap();
        while matches!(b.phase, Phase::Starting | Phase::Running) {
            b = self.shared.changed.wait(b).unwrap();
        }
        drop(b);
        self.status()
    }

    fn spawn_leader(&self, saved: Option<Saved>) {
        let shared = self.shared.clone();
        thread::spawn(move || {
            let end = run(&shared, saved);
            let mut b = shared.book.lock().unwrap();
            if matches!(end, Phase::Done(_)) {
                b.finished = Some(std::time::SystemTime::now());
            }
            b.phase = end;
            b.workers = 0;
            shared.changed.notify_all();
        });
    }
}

/// A player asks again while it reads.
const WANTED_FOR: Duration = Duration::from_secs(20);
const REMOVED: &str = "removed";

impl Twin {
    fn new(url: &str) -> Twin {
        Twin {
            url: url.to_owned(),
            standing: Standing::New,
            location: url.to_owned(),
            identity: Identity::default(),
            is_full: false,
        }
    }
}

impl Book {
    fn mirrors(&self) -> Vec<Mirror> {
        let shown = self.twins.iter().enumerate();
        let shown = shown.filter(|(_, t)| t.standing != Standing::Bad(REMOVED.into()));
        shown
            .map(|(i, t)| Mirror {
                url: t.url.clone(),
                standing: t.standing.clone(),
                connections: self.load(i + 1),
            })
            .collect()
    }

    fn helpers(&self) -> Vec<Help> {
        let now = Instant::now();
        let speed = |source: usize| {
            let mine = (0..self.pieces.len()).filter(|&i| self.busy[i] && self.sources[i] == source);
            let speeds = mine.filter_map(|i| self.paces[i]?.speed(now, self.pieces[i].done));
            speeds.sum::<f64>() as u64
        };
        let mates = self.mates.iter().enumerate();
        mates
            .map(|(i, m)| Help {
                id: m.helper.id().to_owned(),
                name: m.helper.name().to_owned(),
                is_gone: m.standing == Standing::Bad(REMOVED.into()),
                no_gain: m.no_gain && m.standing == Standing::Good,
                standing: m.standing(),
                connections: self.load(HELPERS + i),
                done: m.done,
                speed: speed(HELPERS + i),
                trouble: m.trouble.clone(),
            })
            .collect()
    }

    /// Separates the finished part of a segment if another device continues it, so that it is known who loaded what.
    fn divide(&mut self, ix: usize, before: usize, source: usize) -> usize {
        let p = self.pieces[ix];
        if p.done == 0 || p.finished() || mate_of(before) == mate_of(source) {
            return ix;
        }
        self.pieces[ix].end = p.next();
        (self.busy[ix], self.sources[ix]) = (false, before);
        self.pieces.push(Piece {
            start: p.next(),
            end: p.end,
            done: 0,
        });
        self.busy.push(true);
        self.paces.push(None);
        self.servers.push(None);
        self.sources.push(UNDECIDED);
        self.pieces.len() - 1
    }

    fn wanted(&self) -> Option<u64> {
        let (at, since) = self.wanted?;
        (since.elapsed() < WANTED_FOR).then_some(at)
    }

    /// Takes a segment near the position that a player reads.
    fn take_wanted(&mut self) -> Option<usize> {
        let at = self.wanted()?;
        let i = pieces::front(&mut self.pieces, &self.busy, at)?;
        if i == self.busy.len() {
            self.busy.push(true);
            self.paces.push(None);
            self.servers.push(None);
            self.sources.push(MAIN);
        }
        self.busy[i] = true;
        Some(i)
    }

    /// Whether the connection of a segment is more useful near the position that a player reads.
    fn should_leave(&self, ix: usize) -> bool {
        self.wanted()
            .is_some_and(|at| pieces::is_far(&self.pieces, &self.busy, at, ix))
    }

    /// The bytes that helpers loaded
    fn helped(&self) -> u64 {
        self.mates.iter().map(|m| m.done).sum()
    }

    fn load(&self, source: usize) -> usize {
        let pieces = self.busy.iter().zip(&self.sources);
        pieces.filter(|(busy, s)| **busy && **s == source).count()
    }

    /// The mirrors that can be used, and the main address if it answers
    fn good_sources(&self) -> Vec<usize> {
        let is_main_good = self.main_rests.is_none_or(|until| until <= Instant::now());
        let twins = self.twins.iter().enumerate();
        let good = twins.filter(|(_, t)| t.standing == Standing::Good && !t.is_full);
        let mut all: Vec<usize> = good.map(|(i, _)| i + 1).collect();
        if is_main_good || all.is_empty() {
            all.insert(0, MAIN);
        }
        all
    }

    /// The source of the next segment of a connection that has used `now`
    fn pick(&self, now: usize) -> usize {
        let all = self.good_sources();
        match all.contains(&now) {
            true => self.better(now).unwrap_or(now),
            false => all.into_iter().min_by_key(|s| self.load(*s)).unwrap_or(MAIN),
        }
    }

    /// The average speed of a connection to a source. Unknown while many of them are new.
    fn speed_of(&self, source: usize) -> Option<f64> {
        let now = Instant::now();
        let mine = (0..self.pieces.len()).filter(|&i| self.busy[i] && self.sources[i] == source);
        let speeds: Vec<Option<f64>> = mine
            .map(|i| self.paces[i].and_then(|p| p.speed(now, self.pieces[i].done)))
            .collect();
        let known: Vec<f64> = speeds.iter().copied().flatten().collect();
        (!known.is_empty() && known.len() * 2 >= speeds.len()).then(|| known.iter().sum::<f64>() / known.len() as f64)
    }

    /// Another source on which one of the connections to `now` is more useful. Every source gets a few connections
    /// to measure its speed; the others go where a connection is faster.
    fn better(&self, now: usize) -> Option<usize> {
        const FEW: usize = 2;
        const CLEARLY: f64 = 1.5;
        if self.twins.is_empty() {
            return None;
        }
        let mine = self.load(now);
        let others: Vec<usize> = self.good_sources().into_iter().filter(|s| *s != now).collect();
        let unknown = |s: &&usize| self.load(**s) < FEW && mine > self.load(**s) + 1;
        if let Some(s) = others.iter().find(unknown) {
            return Some(*s);
        }
        let speed = self.speed_of(now).filter(|_| mine > FEW)?;
        let speeds = others.into_iter().filter_map(|s| Some((s, self.speed_of(s)?)));
        let (best, theirs) = speeds.max_by(|(_, a), (_, b)| a.total_cmp(b))?;
        (theirs > speed * CLEARLY).then_some(best)
    }

    /// The source to which the connection of a segment moves
    fn moves_to(&self, ix: usize) -> Option<usize> {
        const WORTH_MOVING: f64 = 2.0;
        if self.twins.is_empty() {
            return None;
        }
        let speed = self.paces[ix]?.speed(Instant::now(), self.pieces[ix].done)?;
        let seconds = self.pieces[ix].left() as f64 / speed.max(1.0);
        self.better(self.sources[ix]).filter(|_| seconds > WORTH_MOVING)
    }

    /// The address and the identity of a source
    fn route(&self, source: usize) -> (String, Identity) {
        match source.checked_sub(1).and_then(|i| self.twins.get(i)) {
            Some(twin) => (twin.location.clone(), twin.identity.clone()),
            None => (self.location.clone().unwrap_or_default(), self.identity.clone()),
        }
    }

    fn new(url: String) -> Book {
        Book {
            phase: Phase::Starting,
            finished: None,
            url,
            was: None,
            location: None,
            name: None,
            target: None,
            total: None,
            ranges: false,
            identity: Identity::default(),
            content_type: None,
            halt: None,
            pieces: Vec::new(),
            busy: Vec::new(),
            paces: Vec::new(),
            servers: Vec::new(),
            sources: Vec::new(),
            twins: Vec::new(),
            mates: Vec::new(),
            main_rests: None,
            wanted: None,
            server: Server::default(),
            setup: Duration::from_millis(100),
            tails: Vec::new(),
            best: 0.0,
            streamed: 0,
            workers: 0,
            capped: false,
            last_error: None,
            may_pass: false,
            yielded: 0,
            fruitless: 0,
            speed: 0,
        }
    }

    fn done(&self) -> u64 {
        if self.pieces.is_empty() {
            self.streamed
        } else {
            self.pieces.iter().map(|p| p.done).sum()
        }
    }

    fn saved(&self) -> Option<Saved> {
        let total = self.total.filter(|_| self.ranges && !self.pieces.is_empty())?;
        Some(Saved {
            version: Saved::VERSION,
            url: self.url.clone(),
            location: self.location.clone(),
            name: self.name.clone().unwrap_or_default(),
            total,
            pieces: self.pieces.clone(),
            identity: self.identity.clone(),
            content_type: self.content_type.clone(),
            finished_as: None,
            was: self.was.clone(),
        })
    }
}

/// Path of the unfinished file.
pub fn part_of(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_owned();
    s.push(".");
    s.push(PART_EXT);
    PathBuf::from(s)
}

/// Path of the journal.
pub fn state_of(target: &Path) -> PathBuf {
    let mut s = part_of(target).into_os_string();
    s.push(".json");
    PathBuf::from(s)
}

fn state_target(state: &Path) -> Option<PathBuf> {
    let name = state.file_name()?.to_str()?;
    Some(state.with_file_name(name.strip_suffix(&format!(".{PART_EXT}.json"))?))
}

fn report_finished(req: &Request, file: &Path, size: u64, state: &Path) {
    if req.ledger.as_ref().is_none_or(|l| l.finished(file, size).is_ok()) {
        crate::faults::at("finished");
        let _ = std::fs::remove_file(state);
    }
}

/// Removes the journal of a completed download, if it belongs to this URL and file.
pub fn tidy_up(target: &Path, url: &str, file: &Path) {
    let state = state_of(target);
    let name = file.file_name().map(|n| n.to_string_lossy());
    if Saved::read(&state).is_ok_and(|s| s.url == url && s.finished_as.as_deref() == name.as_deref()) {
        let _ = std::fs::remove_file(state);
    }
}

/// Changes the URL stored in the journal.
pub fn readdress(target: &Path, from: &str, to: &str) -> std::io::Result<()> {
    let state = state_of(target);
    let mut saved = match Saved::read(&state) {
        Ok(saved) => saved,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::Other) => return Ok(()),
        Err(e) => return Err(e),
    };
    if saved.url != from && saved.was.as_deref() != Some(from) {
        return Ok(());
    }
    (saved.url, saved.was, saved.location) = (to.into(), Some(from.into()), None);
    write_journal(target, &saved)
}

/// Moves the part file and its journal to another folder.
pub fn carry(target: &Path, to: &Path) -> std::io::Result<PathBuf> {
    let saved = Saved::read(&state_of(target))?;
    let new = to.join(target.file_name().unwrap_or_default());
    let mut from = File::open(part_of(target))?;
    let mut part = OpenOptions::new().write(true).create_new(true).open(part_of(&new))?;
    part.set_len(saved.total)?;
    for p in saved.pieces.iter().filter(|p| p.done > 0) {
        from.seek(SeekFrom::Start(p.start))?;
        part.seek(SeekFrom::Start(p.start))?;
        if std::io::copy(&mut (&mut from).take(p.done), &mut part)? != p.done {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
    }
    part.sync_all()?;
    write_journal(&new, &saved)?;
    Ok(new)
}

fn remove_part(target: &Path) {
    let _ = std::fs::remove_file(part_of(target));
    let _ = std::fs::remove_file(state_of(target));
}

/// Flushes the data before the journal, so that the journal never refers to unwritten data.
fn write_state(target: &Path, saved: &Saved, file: &File) -> std::io::Result<()> {
    crate::faults::sync(file)?;
    write_journal(target, saved)
}

fn write_journal(target: &Path, saved: &Saved) -> std::io::Result<()> {
    let mut tmp = state_of(target).into_os_string();
    tmp.push(".tmp");
    let mut out = File::create(&tmp)?;
    out.write_all(&serde_json::to_vec(saved)?)?;
    out.sync_all()?;
    drop(out);
    crate::faults::at("journal-written");
    std::fs::rename(&tmp, state_of(target))?;
    crate::faults::at("journaled");
    Ok(())
}

#[cfg(windows)]
pub(crate) fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut got = 0;
    while got < buf.len() {
        match f.seek_read(&mut buf[got..], at + got as u64)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => got += n,
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.read_exact_at(buf, at)
}

#[cfg(windows)]
pub(crate) fn write_at(f: &File, mut buf: &[u8], mut at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    crate::faults::wrote(f, at, buf.len());
    while !buf.is_empty() {
        let n = f.seek_write(buf, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn write_at(f: &File, buf: &[u8], at: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    crate::faults::wrote(f, at, buf.len());
    f.write_all_at(buf, at)
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

/// Converts Google Drive share links to direct download links.
fn gdrive_download_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let no_frag = rest.split('#').next().unwrap_or(rest);
    let (path_part, query) = match no_frag.split_once('?') {
        Some((p, q)) => (p, q),
        None => (no_frag, ""),
    };
    let (host, path) = match path_part.split_once('/') {
        Some((h, p)) => (h, p),
        None => (path_part, ""),
    };
    if !host.eq_ignore_ascii_case("drive.google.com") {
        return None;
    }
    let id = if let Some(after) = path.strip_prefix("file/d/") {
        after.split('/').next().filter(|s| !s.is_empty())?
    } else if path == "open" {
        query_param(query, "id").filter(|s| !s.is_empty())?
    } else if path == "uc" {
        if let Some(export) = query_param(query, "export")
            && export != "download"
        {
            return None;
        }
        query_param(query, "id").filter(|s| !s.is_empty())?
    } else {
        return None;
    };
    let mut out = format!("https://drive.usercontent.google.com/download?id={id}&export=download&confirm=t");
    if let Some(rk) = query_param(query, "resourcekey").filter(|s| !s.is_empty()) {
        out.push_str("&resourcekey=");
        out.push_str(rk);
    }
    Some(out)
}

fn prepare_probe(
    url: &str,
    fallback_url: Option<&str>,
    rewrite: impl Fn(&str) -> Option<String>,
) -> (String, Option<String>) {
    match rewrite(url) {
        Some(direct) => (
            direct,
            fallback_url.map(str::to_string).or_else(|| Some(url.to_string())),
        ),
        None => (url.to_string(), fallback_url.map(str::to_string)),
    }
}

fn tries_fallback(tries: u32, has_fallback: bool) -> bool {
    has_fallback && tries >= 2
}

/// Requests the headers, and uses the browser's original URL if the first one fails.
fn probe_with_fallback(
    shared: &Arc<Shared>,
    agent: &ureq::Agent,
    rewrite: impl Fn(&str) -> Option<String>,
) -> Result<(net::Probe, Slot), Phase> {
    let req = &shared.req;
    let mut lookups_left = 2;
    if req.locate.is_some() {
        lookups_left -= 1;
        find(shared, shared.stale.load(Ordering::SeqCst))?;
    }
    let (mut address, fallback, location) = if req.locate.is_some() {
        (shared.sent().url.clone(), None, None)
    } else {
        let b = shared.book.lock().unwrap();
        let (first, fallback) = prepare_probe(&b.url, req.fallback_url.as_deref(), rewrite);
        (first, fallback, b.location.clone())
    };
    let mut others: std::collections::VecDeque<String> =
        fallback.into_iter().chain(location).filter(|u| *u != address).collect();
    if req.locate.is_none() {
        let b = shared.book.lock().unwrap();
        others.extend(b.twins.iter().map(|t| t.url.clone()));
    }
    let mut retried_403 = false;
    loop {
        let Some(mut slot) = shared
            .hosts()
            .take(&net::host_of(&address), shared.owner, || shared.stopped())
        else {
            return Err(stop_early(shared));
        };
        let Some(looked) = probe_or_stop(shared, agent, &address) else {
            return Err(stop_early(shared));
        };
        match looked {
            Ok(p) => {
                let host = net::host_of(&p.url);
                if host != slot.host {
                    let Some(there) = shared.hosts().try_take(&host, shared.owner) else {
                        address = p.url;
                        continue;
                    };
                    slot = there;
                }
                return Ok((p, slot));
            }
            Err(Fail::Refused(_)) if !others.is_empty() => {
                address = others.pop_front().unwrap_or_default();
                continue;
            }
            Err(Fail::Refused(_)) if req.locate.is_some() && lookups_left > 0 => {
                lookups_left -= 1;
                drop(slot);
                find(shared, true)?;
                address = shared.sent().url.clone();
                continue;
            }
            Err(Fail::Refused(403)) if !retried_403 => {
                retried_403 = true;
                if rest(shared, 2) {
                    return Err(stop_early(shared));
                }
                continue;
            }
            Err(f @ (Fail::Refused(_) | Fail::Invalid(_) | Fail::Changed)) => {
                return Err(shared.fail(f.to_string(), false));
            }
            Err(f @ (Fail::Again(_) | Fail::Busy(..))) => {
                drop(slot);
                let e = f.to_string();
                let tries = {
                    let mut b = shared.book.lock().unwrap();
                    b.fruitless += 1;
                    b.last_error = Some(e.clone());
                    b.fruitless
                };
                if tries_fallback(tries, !others.is_empty()) {
                    address = others.pop_front().unwrap_or_default();
                    shared.book.lock().unwrap().fruitless = 0;
                    continue;
                }
                if tries >= MAX_FRUITLESS {
                    return Err(shared.fail(e, true));
                }
                if rest_after(shared, tries, &f) {
                    return Err(stop_early(shared));
                }
            }
        }
    }
}

fn find(shared: &Arc<Shared>, fresh: bool) -> Result<(), Phase> {
    let Some(locate) = shared.req.locate.clone() else {
        return Ok(());
    };
    match on_a_thread(|| shared.stopped(), move || locate.locate(fresh)) {
        None => Err(stop_early(shared)),
        Some(Ok(source)) => {
            shared.stale.store(false, Ordering::SeqCst);
            *shared.sent.lock().unwrap() = Arc::new(shared.req.at(source));
            Ok(())
        }
        Some(Err(Unfound { why, may_pass })) => Err(shared.fail(why, may_pass)),
    }
}

pub(crate) fn on_a_thread<T: Send + 'static>(
    stopped: impl Fn() -> bool,
    f: impl FnOnce() -> Result<T, Unfound> + Send + 'static,
) -> Option<Result<T, Unfound>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(f()));
    loop {
        match rx.recv_timeout(LOOK_EVERY) {
            Ok(result) => return Some(result),
            Err(mpsc::RecvTimeoutError::Timeout) if stopped() => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let why = "internal error".into();
                return Some(Err(Unfound { why, may_pass: false }));
            }
        }
    }
}

fn probe_or_stop(shared: &Shared, agent: &ureq::Agent, url: &str) -> Option<Result<net::Probe, Fail>> {
    let (tx, rx) = mpsc::channel();
    let (agent, url, req) = (agent.clone(), url.to_string(), shared.sent());
    thread::spawn(move || {
        let _ = tx.send(net::probe(&agent, &url, &req));
    });
    loop {
        match rx.recv_timeout(LOOK_EVERY) {
            Ok(looked) => return Some(looked),
            Err(mpsc::RecvTimeoutError::Timeout) if shared.stopped() => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Some(Err(Fail::Again("the first response ended early".into())));
            }
        }
    }
}

fn stop_early(shared: &Shared) -> Phase {
    let target = shared.book.lock().unwrap().target.clone();
    stop_phase(shared, target.as_deref())
}

fn run(shared: &Arc<Shared>, mut saved: Option<Saved>) -> Phase {
    if let Some(s) = saved.as_ref().filter(|s| s.done() == s.total) {
        let target = shared.book.lock().unwrap().target.clone();
        if let Some(target) = target.filter(|t| std::fs::metadata(part_of(t)).is_ok_and(|m| m.len() == s.total))
            && let Ok(file) = shared.open_part(part_of(&target))
        {
            return finish(shared, file, &target);
        }
    }
    let agent = net::agent();
    let is_moved = saved.as_ref().is_some_and(|s| s.was.is_some());
    let (mut lookups, mut changes, mut done_before) = (0, 0, None);
    loop {
        let halt = match lead(shared, &agent, saved.take()) {
            End::Over(phase) => return phase,
            End::Halted(h) => h,
        };
        let (done, kept, error) = {
            let b = shared.book.lock().unwrap();
            (b.done(), b.saved(), b.last_error.clone())
        };
        match halt {
            Halt::Refused => {
                lookups = if done_before.is_some_and(|before| done > before) {
                    0
                } else {
                    lookups + 1
                };
                done_before = Some(done);
                if lookups >= MAX_FRUITLESS {
                    return shared.fail(
                        error.unwrap_or_else(|| "the server rejected the download".into()),
                        false,
                    );
                }
                if lookups > 1 && rest(shared, lookups - 1) {
                    return stop_early(shared);
                }
                shared.stale.store(true, Ordering::SeqCst);
                saved = kept;
            }
            Halt::Changed if is_moved => return shared.fail(OTHER_FILE, false),
            Halt::Changed => {
                changes += 1;
                match changes {
                    1 => {}
                    2 => shared.book.lock().unwrap().capped = true,
                    _ => return shared.fail("the file keeps changing on the server", false),
                }
            }
        }
        let mut b = shared.book.lock().unwrap();
        b.fruitless = 0;
        b.phase = Phase::Starting;
    }
}

const OTHER_FILE: &str = "the new link points to a different file";

fn is_page(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"))
}

/// Controls one attempt: starts workers, shares segments, saves the journal and detects the end.
fn lead(shared: &Arc<Shared>, agent: &ureq::Agent, saved: Option<Saved>) -> End {
    let req = &shared.req;
    let run = shared.run.load(Ordering::SeqCst);
    let stopped = || shared.stopped();

    let (mut probe, slot) = match probe_with_fallback(shared, agent, gdrive_download_url) {
        Ok(found) => found,
        Err(phase) => return End::Over(phase),
    };
    if let Some(s) = &saved
        && is_page(probe.content_type.as_deref())
        && !is_page(s.content_type.as_deref())
    {
        return End::Over(shared.fail(
            "the server sent a web page instead of the file; the link or the sign-in may have expired",
            false,
        ));
    }

    let own = shared.book.lock().unwrap().target.clone();
    let (target, file) = match own.map(|t| (shared.open_part(part_of(&t)), t)) {
        Some((Ok(f), t)) => (t, f),
        Some((Err(e), t)) if saved.is_some() => {
            return End::Over(shared.fail(format!("{}: {e}", part_of(&t).display()), false));
        }
        Some((Err(_), _)) | None => {
            let name = names::safe(req.name.as_deref().or(probe.name.as_deref()).unwrap_or("download"));
            match shared.claim(&name) {
                Ok(claimed) => claimed,
                Err(e) => return End::Over(shared.fail(format!("{}: {e}", req.dir.display()), false)),
            }
        }
    };
    let failed = |e: std::io::Error| End::Over(shared.fail(format!("{}: {e}", part_of(&target).display()), false));
    let total = probe.identity.total;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let is_moved = saved.as_ref().is_some_and(|s| s.was.is_some());
    let kept = saved.filter(|s| probe.ranges && size == s.total && !s.identity.differs(&probe.identity));
    let fresh = kept.is_none();
    if fresh && is_moved {
        return End::Over(shared.fail(OTHER_FILE, false));
    }
    if fresh {
        let _ = std::fs::remove_file(state_of(&target));
        if let Err(e) = file
            .set_len(0)
            .and_then(|()| file.set_len(total.filter(|_| probe.ranges).unwrap_or(0)))
        {
            drop(file);
            remove_part(&target);
            return failed(e);
        }
    }
    let pieces = match (kept, total) {
        (Some(s), _) => s.pieces,
        (None, Some(total)) if probe.ranges => pieces::plan(
            total,
            match req.connections {
                0 => MOST_CONNECTIONS,
                n => n,
            },
        ),
        _ => Vec::new(),
    };
    let journal = {
        let mut b = shared.book.lock().unwrap();
        b.location = Some(probe.url.clone());
        b.was = None;
        b.name = target.file_name().map(|n| n.to_string_lossy().into_owned());
        b.target = Some(target.clone());
        b.total = total;
        b.ranges = probe.ranges;
        b.identity = probe.identity.clone();
        b.content_type = probe.content_type.clone();
        b.halt = None;
        b.yielded = 0;
        b.busy = vec![false; pieces.len()];
        b.paces = vec![None; pieces.len()];
        b.servers = vec![None; pieces.len()];
        b.sources = vec![MAIN; pieces.len()];
        b.main_rests = None;
        for twin in &mut b.twins {
            if matches!(twin.standing, Standing::Checking | Standing::Good) {
                twin.standing = Standing::New;
            }
        }
        for mate in &mut b.mates {
            (mate.workers, mate.full, mate.failed) = (0, None, 0);
            (mate.share, mate.no_gain) = (MOST_CONNECTIONS, false);
            if matches!(mate.standing, Standing::Checking | Standing::Good) {
                mate.standing = Standing::New;
            }
        }
        if req.locate.is_none() && b.twins.is_empty() {
            let found = std::mem::take(&mut probe.duplicates);
            b.twins = found
                .iter()
                .filter(|u| **u != probe.url)
                .map(|u| Twin::new(u))
                .collect();
        }
        b.server = probe.server.clone();
        if fresh {
            b.tails.clear();
        }
        b.pieces = pieces;
        b.streamed = 0;
        b.fruitless = 0;
        b.phase = Phase::Running;
        shared.changed.notify_all();
        b.saved()
    };
    if let Some(s) = &journal
        && let Err(e) = write_state(&target, s, &file)
    {
        return failed(e);
    }

    if !probe.ranges {
        let Some(mut body) = probe.body else {
            return End::Over(shared.fail("the server did not send a file", true));
        };
        shared.book.lock().unwrap().workers = 1;
        let _slot = slot;
        let (tx, rx) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(0);
        let sh = shared.clone();
        thread::spawn(move || {
            loop {
                let global = sh.global.get_or_init(|| crate::Limit::new(0));
                let mut buf = vec![0u8; net::read_size(BUF, global, &sh.limit)];
                let got = body.read(&mut buf).map(|n| {
                    buf.truncate(n);
                    buf
                });
                let more = got.as_ref().is_ok_and(|b| !b.is_empty());
                if tx.send(got).is_err() || !more {
                    break;
                }
            }
        });
        let mut at = 0u64;
        let mut meter = Meter::new();
        loop {
            if stopped() {
                drop(file);
                return End::Over(stop_phase(shared, Some(&target)));
            }
            let global = shared.global.get_or_init(|| crate::Limit::new(0));
            let got = match rx.recv_timeout(LOOK_EVERY) {
                Ok(got) => got,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(std::io::ErrorKind::UnexpectedEof.into()),
            };
            match got {
                Ok(buf) if buf.is_empty() => break,
                Ok(buf) => {
                    if !global.charge(&shared.limit, buf.len(), stopped) {
                        continue;
                    }
                    if let Err(e) = write_at(&file, &buf, at) {
                        return End::Over(shared.fail(e.to_string(), false));
                    }
                    at += buf.len() as u64;
                    let mut b = shared.book.lock().unwrap();
                    b.streamed = at;
                    b.speed = meter.add(at);
                }
                Err(e) => {
                    drop(file);
                    remove_part(&target);
                    return End::Over(shared.fail(
                        format!("the connection was lost, and the server does not support resuming: {e}"),
                        true,
                    ));
                }
            }
        }
        if total.is_some_and(|t| t != at) {
            drop(file);
            remove_part(&target);
            return End::Over(shared.fail("the received file is shorter than expected", true));
        }
        return End::Over(finish(shared, file, &target));
    }
    let mut initial = if fresh { probe.body.take() } else { None };
    drop(probe.body);

    let (count, capped) = {
        let b = shared.book.lock().unwrap();
        (b.pieces.len(), b.capped)
    };
    let first = match req.connections {
        0 => shared.hosts().learned(&slot.host).unwrap_or(START_CONNECTIONS),
        n => n,
    };
    let mut grower = (req.connections == 0).then(|| Grower::new(Instant::now(), first));
    let mut helped = first;
    let n = if capped { 1 } else { first.min(count.max(1)) };
    let claimed_zero = {
        let mut b = shared.book.lock().unwrap();
        b.workers = n;
        if initial.is_some() && !b.pieces.is_empty() && b.pieces[0].next() == 0 {
            b.busy[0] = true;
            true
        } else {
            false
        }
    };
    let mut slot = Some(slot);
    let mut handles = Vec::new();
    for i in 0..n {
        let (shared, file, agent) = (shared.clone(), Arc::downgrade(&file), agent.clone());
        let stream = if i == 0 && claimed_zero {
            initial.take().map(|r| (0usize, r))
        } else {
            None
        };
        let slot = slot.take();
        handles.push(thread::spawn(move || {
            work(&shared, run, &file, &agent, stream, slot, None)
        }));
    }
    let mut mates = Vec::new();
    let mut balance = Balance::new(Instant::now());
    let mut meter = Meter::new();
    let mut saved_at = Instant::now();
    let mut save_every = SAVE_EVERY;
    let mut stopped_at: Option<Instant> = None;
    let look_every = Duration::from_millis(if grower.is_some() { 100 } else { 250 });
    loop {
        let (finished, saved, own, workers, left, capped, halted, setup, mut yielded) = {
            let over = |b: &Book| b.workers == 0 || b.pieces.iter().all(Piece::finished);
            let mut b = shared.book.lock().unwrap();
            if !over(&b) {
                b = shared.changed.wait_timeout(b, look_every).unwrap().0;
            }
            let done = b.done();
            b.speed = meter.add(done);
            (
                over(&b),
                b.saved(),
                done - b.helped().min(done),
                b.workers,
                b.total.map_or(0, |t| t.saturating_sub(done)),
                b.capped,
                b.halt.is_some(),
                b.setup,
                b.yielded,
            )
        };
        let mut moment = Moment {
            now: Instant::now(),
            done: own,
            left,
            workers,
            setup,
            limit: 0,
            others: 0,
        };
        if let Some(g) = grower.as_mut().filter(|_| finished) {
            g.conclude(moment);
        }
        if let Some(n) = grower.as_ref().map(|g| g.helped).filter(|n| *n > helped) {
            helped = n;
            let place = shared.book.lock().unwrap().location.clone();
            shared.hosts().learn(&net::host_of(&place.unwrap_or_default()), n);
        }
        if !finished && !stopped() && !halted && !capped {
            let rates = [
                shared.limit.rate(),
                shared.global.get_or_init(|| crate::Limit::new(0)).rate(),
            ];
            moment.limit = rates.into_iter().filter(|&r| r > 0).min().unwrap_or(0);
            moment.others = shared.hosts().others(shared.owner);
            let grown = grower.as_mut().map_or(0, |g| g.more(moment));
            for _ in 0..grown.max(yielded.min(1)) {
                let host = {
                    let b = shared.book.lock().unwrap();
                    net::host_of(&b.route(b.pick(MAIN)).0)
                };
                // Must not run while the state is locked.
                let Some(slot) = shared.hosts().try_take(&host, shared.owner) else {
                    break;
                };
                {
                    let mut b = shared.book.lock().unwrap();
                    if yielded > 0 {
                        yielded -= 1;
                        b.yielded = b.yielded.saturating_sub(1);
                    }
                    b.workers += 1;
                }
                let (sh, file, agent) = (shared.clone(), Arc::downgrade(&file), agent.clone());
                handles.push(thread::spawn(move || {
                    work(&sh, run, &file, &agent, None, Some(slot), None)
                }));
            }
        }
        if !finished && !stopped() && !halted {
            check_mirrors(shared, run, agent);
            for mate in employ(shared, run, agent, &mut mates, &mut balance, left) {
                let (sh, file, agent) = (shared.clone(), Arc::downgrade(&file), agent.clone());
                handles.push(thread::spawn(move || {
                    work(&sh, run, &file, &agent, None, None, Some(mate))
                }));
            }
        }
        if saved_at.elapsed() >= save_every {
            let began = Instant::now();
            if let Some(s) = saved {
                let _ = write_state(&target, &s, &file);
            }
            save_every = (began.elapsed() * 10).clamp(SAVE_EVERY, SAVE_AT_LEAST_EVERY);
            saved_at = Instant::now();
        }
        if finished {
            break;
        }
        if (stopped() || halted) && stopped_at.get_or_insert_with(Instant::now).elapsed() >= LEAVE_AFTER {
            break;
        }
    }
    let leave_at = stopped_at.unwrap_or_else(Instant::now) + LEAVE_AFTER;
    while handles.iter().any(|h| !h.is_finished()) && Instant::now() < leave_at {
        thread::sleep(Duration::from_millis(5));
    }
    if handles.iter().any(|h| !h.is_finished()) {
        shared.leave_run();
    }
    let (finished, error, saved, halt) = {
        let b = shared.book.lock().unwrap();
        (
            b.pieces.iter().all(Piece::finished),
            b.last_error.clone(),
            b.saved(),
            b.halt,
        )
    };
    if finished {
        let tails = std::mem::take(&mut shared.book.lock().unwrap().tails);
        let fits = |(at, tail): &(u64, Vec<u8>)| {
            let mut written = vec![0; tail.len()];
            read_at(&file, &mut written, *at).is_ok() && written == *tail
        };
        if !tails.iter().all(fits) {
            return End::Halted(Halt::Changed);
        }
        return End::Over(finish(shared, file, &target));
    }
    if halt != Some(Halt::Changed)
        && let Some(s) = &saved
    {
        let _ = write_state(&target, s, &file);
    }
    drop(file);
    if stopped() {
        return End::Over(stop_phase(shared, Some(&target)));
    }
    match halt {
        Some(h) => End::Halted(h),
        None => {
            let may_pass = shared.book.lock().unwrap().may_pass;
            End::Over(shared.fail(error.unwrap_or_else(|| "the download stopped".into()), may_pass))
        }
    }
}

fn stop_phase(shared: &Shared, target: Option<&Path>) -> Phase {
    if shared.cancel.load(Ordering::SeqCst) {
        if let Some(t) = target {
            remove_part(t);
        }
        Phase::Cancelled
    } else {
        Phase::Paused
    }
}

fn rest(shared: &Shared, tries: u32) -> bool {
    rest_for(shared, Duration::from_secs(1 << tries.clamp(1, 4).saturating_sub(1)))
}

fn rest_after(shared: &Shared, tries: u32, fail: &Fail) -> bool {
    match fail {
        Fail::Busy(_, Some(wait)) => rest_for(shared, *wait) || rest(shared, 1),
        _ => rest(shared, tries),
    }
}

fn rest_for(shared: &Shared, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    while Instant::now() < until {
        if shared.stopped() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    shared.stopped()
}

/// The order is required for crash recovery: journal, rename, database, delete journal.
fn finish(shared: &Shared, file: Arc<File>, target: &Path) -> Phase {
    let size = match file.sync_all().and_then(|()| file.metadata()) {
        Ok(m) => m.len(),
        Err(e) => return shared.fail(e.to_string(), false),
    };
    let part = part_of(target);
    if let Some(want) = &shared.req.sha256 {
        match crate::check::sha256_of(&part) {
            Ok(got) if got.eq_ignore_ascii_case(want.trim()) => {}
            Ok(got) => {
                drop(file);
                remove_part(target);
                return shared.fail(format!("checksum mismatch (SHA-256 {got}, expected {want})"), false);
            }
            Err(e) => return shared.fail(e.to_string(), false),
        }
    }
    // Add the Mark of the Web before the rename.
    crate::check::mark_of_the_web(&part, &shared.req.url, shared.req.referer.as_deref());
    let mut saved = {
        let b = shared.book.lock().unwrap();
        b.saved().unwrap_or_else(|| Saved {
            version: Saved::VERSION,
            url: b.url.clone(),
            location: b.location.clone(),
            name: b.name.clone().unwrap_or_default(),
            total: size,
            pieces: vec![Piece {
                start: 0,
                end: size,
                done: size,
            }],
            identity: b.identity.clone(),
            content_type: b.content_type.clone(),
            finished_as: None,
            was: None,
        })
    };
    let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for to in names::candidates(target.parent().unwrap_or(Path::new("")), &name) {
        if to.exists() {
            continue;
        }
        saved.finished_as = to.file_name().map(|n| n.to_string_lossy().into_owned());
        if let Err(e) = write_state(target, &saved, &file) {
            return shared.fail(format!("{}: {e}", state_of(target).display()), false);
        }
        match rename_patiently(&part, &to) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return shared.fail(format!("{}: {e}", to.display()), false),
        }
        crate::faults::at("renamed");
        drop(file);
        report_finished(&shared.req, &to, size, &state_of(target));
        let mut b = shared.book.lock().unwrap();
        b.name = saved.finished_as;
        b.target = Some(to.clone());
        return Phase::Done(to);
    }
    unreachable!("there is always another number")
}

#[cfg(windows)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the path is zero-terminated, `free` outlives the call, and the other two may be left out.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(unix)]
pub fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut about = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path is zero-terminated; the structure is read only after success.
    let about = unsafe {
        if libc::statvfs(path.as_ptr(), about.as_mut_ptr()) != 0 {
            return None;
        }
        about.assume_init()
    };
    Some(about.f_bavail as u64 * about.f_frsize as u64)
}

/// Retries while another program, such as a virus scanner, holds the file open.
pub fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match rename_new(from, to) {
            Err(e)
                if tries < 10
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ResourceBusy
                    ) =>
            {
                tries += 1;
                thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// Renames without replacing an existing file.
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| -> std::io::Result<Vec<u16>> {
        let dir = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        Ok(dir
            .join(p.file_name().unwrap_or_default())
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect())
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: both are zero-terminated and outlive the call.
    match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } {
        0 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let text = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (old, new) = (text(from)?, text(to)?);
    // `renameat2` needs Android 11.
    #[cfg(target_os = "android")]
    let done = {
        let _ = (old, new);
        -1
    };
    // SAFETY: both are zero-terminated and outlive the call.
    #[cfg(target_os = "macos")]
    let done = unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_EXCL) };
    // SAFETY: as above.
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if done != 0 {
        let e = std::io::Error::last_os_error();
        let is_missing = matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP));
        if !is_missing && cfg!(not(target_os = "android")) {
            return Err(e);
        }
        // The file system cannot rename without replacing, so the name is reserved first.
        if from.is_dir() {
            std::fs::create_dir(to)?;
        } else {
            OpenOptions::new().write(true).create_new(true).open(to)?;
        }
        std::fs::rename(from, to)?;
    }
    // Makes the new name survive a power failure, like MOVEFILE_WRITE_THROUGH.
    for folder in [to.parent(), from.parent()].into_iter().flatten() {
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        let _ = File::open(folder).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// Bytes requested again when resuming, to verify that the file on the server is the same.
const OVERLAP: u64 = 16 * 1024;

fn same_as_written(body: &mut impl Read, file: &File, at: u64, len: usize) -> Result<bool, Fail> {
    let (mut new, mut old) = (vec![0; len], vec![0; len]);
    body.read_exact(&mut new).map_err(|e| Fail::Again(e.to_string()))?;
    read_at(file, &mut old, at).map_err(|e| Fail::Again(e.to_string()))?;
    Ok(new == old)
}

const TAIL: u64 = 4 * 1024;

fn keep_tail(shared: &Shared, run: u64, body: &mut impl Read, at: u64) -> u64 {
    let len = {
        let Some(b) = shared.book_of(run) else { return at };
        if b.identity.is_named() {
            return at;
        }
        b.total.unwrap_or(at).saturating_sub(at).min(TAIL)
    };
    let mut tail = vec![0; len as usize];
    if len == 0 || body.read_exact(&mut tail).is_err() {
        return at;
    }
    if let Some(mut b) = shared.book_of(run) {
        b.tails.push((at, tail));
    }
    at + len
}

/// Closes an additional connection if another download needs it.
fn give_up_for_others(shared: &Shared, run: u64) -> bool {
    let Some(mut b) = shared.book_of(run) else { return false };
    if b.workers < 2 {
        return false;
    }
    b.workers -= 1;
    b.yielded += 1;
    true
}

/// Leaves a mirror that fails, or the main address if there is a mirror. Returns false if there is no other source.
fn give_up_source(shared: &Shared, run: u64, source: usize, why: &Fail) -> bool {
    let Some(mut b) = shared.book_of(run) else { return false };
    let Some(i) = source.checked_sub(1) else {
        let may_rest = matches!(why, Fail::Refused(_) | Fail::Again(_) | Fail::Busy(..));
        let is_good = b.twins.iter().any(|t| t.standing == Standing::Good);
        if may_rest && is_good {
            b.main_rests = Some(Instant::now() + MAIN_RESTS);
        }
        return may_rest && is_good;
    };
    let others = b.load(source) > 1;
    let twin = &mut b.twins[i];
    match why {
        Fail::Busy(..) | Fail::Refused(403) if others => twin.is_full = true,
        why => twin.standing = Standing::Bad(why.to_string()),
    }
    true
}

const MAIN_RESTS: Duration = Duration::from_secs(30);
/// Smaller files are complete before a mirror is checked.
const WORTH_MIRRORS: u64 = 4 << 20;
const SAMPLE: u64 = 16 * 1024;

/// Compares new mirrors with the main address, one thread for each.
fn check_mirrors(shared: &Arc<Shared>, run: u64, agent: &ureq::Agent) {
    let Some(mut b) = shared.book_of(run) else { return };
    let Some(total) = b.total.filter(|t| *t >= WORTH_MIRRORS) else {
        return;
    };
    for i in 0..b.twins.len() {
        if b.twins[i].standing != Standing::New {
            continue;
        }
        b.twins[i].standing = Standing::Checking;
        let (shared, agent, url) = (shared.clone(), agent.clone(), b.twins[i].url.clone());
        let main = b.route(MAIN);
        thread::spawn(move || {
            let compared = compare(&shared, &agent, &url, main, total);
            let Some(mut b) = shared.book_of(run) else { return };
            let Some(twin) = b.twins.get_mut(i).filter(|t| t.standing == Standing::Checking) else {
                return;
            };
            match compared {
                Ok((location, identity)) => {
                    (twin.location, twin.identity) = (location, identity);
                    (twin.standing, twin.is_full) = (Standing::Good, false);
                }
                Err(why) => twin.standing = Standing::Bad(why),
            }
        });
    }
}

/// Checks the size and samples of a mirror.
fn compare(
    shared: &Shared,
    agent: &ureq::Agent,
    url: &str,
    (main, known): (String, Identity),
    total: u64,
) -> Result<(String, Identity), String> {
    let req = shared.for_mirror(url);
    let found = net::probe(agent, url, &req).map_err(|e| e.to_string())?;
    if found.identity.total != Some(total) {
        return Err(OTHER_SIZE.into());
    }
    if !found.ranges {
        return Err("the server does not support partial downloads".into());
    }
    if found.url == main {
        return Err("same address as the download".into());
    }
    drop(found.body);
    same_samples(shared, agent, (main, known), total, |from, to| {
        net::fetch(agent, &found.url, &req, from, to, &found.identity).map_err(|e| e.to_string())
    })?;
    Ok((found.url, found.identity))
}

/// Compares parts of the file from another source with the main address.
fn same_samples(
    shared: &Shared,
    agent: &ureq::Agent,
    (main, known): (String, Identity),
    total: u64,
    other: impl Fn(u64, u64) -> Result<net::Body, String>,
) -> Result<(), String> {
    let sent = shared.sent();
    let read = |mut body: net::Body| {
        let mut bytes = vec![0; SAMPLE as usize];
        body.read_exact(&mut bytes).map_err(|e| e.to_string())?;
        Ok::<_, String>(bytes)
    };
    for from in [0, (total - SAMPLE) / 2, total - SAMPLE] {
        let to = from + SAMPLE;
        let ours = net::fetch(agent, &main, &sent, from, to, &known).map_err(|e| e.to_string())?;
        if read(other(from, to)?)? != read(ours)? {
            return Err(ANOTHER_FILE.into());
        }
    }
    Ok(())
}

/// Checks new helpers, and returns one entry for each connection that a helper should open.
fn employ(
    shared: &Arc<Shared>,
    run: u64,
    agent: &ureq::Agent,
    growers: &mut Vec<Option<(Grower, usize)>>,
    balance: &mut Balance,
    left: u64,
) -> Vec<(usize, Arc<dyn Helper>)> {
    let mut hired = Vec::new();
    let Some(mut b) = shared.book_of(run) else { return hired };
    let Some(total) = b.total.filter(|t| *t >= WORTH_MIRRORS) else {
        return hired;
    };
    growers.resize_with(b.mates.len(), || None);
    let now = Instant::now();
    let parts: Vec<Part> = b.mates.iter().map(Mate::part).collect();
    let own = b.done().saturating_sub(b.helped());
    if let Some((i, share)) = balance.look(now, own, &parts) {
        b.mates[i].share = share;
    }
    for (i, mate) in b.mates.iter_mut().enumerate() {
        mate.no_gain = balance.is_without_gain(i, mate.share);
    }
    let (main, setup) = (b.route(MAIN), b.setup);
    for (i, grower) in growers.iter_mut().enumerate() {
        let mate = &mut b.mates[i];
        if matches!(mate.standing, Standing::Bad(_)) && mate.workers == 0 && mate.is_due() {
            (mate.standing, mate.failed) = (Standing::New, 0);
        }
        match mate.standing {
            Standing::New => {
                mate.standing = Standing::Checking;
                *grower = None;
                let (shared, agent, main, helper) = (shared.clone(), agent.clone(), main.clone(), mate.helper.clone());
                thread::spawn(move || {
                    let checked = match helper.find() {
                        Ok(size) if size == total => same_samples(&shared, &agent, main, total, |from, to| {
                            helper.fetch(from, to).map_err(|e| e.why)
                        }),
                        Ok(_) => Err(OTHER_SIZE.into()),
                        Err(e) => Err(e.why),
                    };
                    let Some(mut b) = shared.book_of(run) else { return };
                    // The device may have a new connection by now, which is checked on its own.
                    let is_same = |m: &&mut Mate| m.standing == Standing::Checking && Arc::ptr_eq(&m.helper, &helper);
                    if let Some(mate) = b.mates.get_mut(i).filter(is_same) {
                        match checked {
                            Ok(()) => mate.standing = Standing::Good,
                            Err(why) if why == OTHER_SIZE || why == ANOTHER_FILE => mate.standing = Standing::Bad(why),
                            Err(why) => mate.fail(why),
                        }
                    }
                });
            }
            Standing::Good if mate.workers == 0 && !balance.is_ready(now) => {}
            Standing::Good => {
                let (most, moment) = (
                    mate.most(),
                    Moment {
                        now,
                        done: mate.done,
                        left,
                        workers: mate.workers,
                        setup,
                        limit: 0,
                        others: 0,
                    },
                );
                let goal = match grower {
                    Some((grower, goal)) if mate.workers > 0 => {
                        if mate.workers == *goal {
                            *goal += grower.more(moment);
                        }
                        *goal
                    }
                    _ => {
                        *grower = Some((Grower::new(now, START_CONNECTIONS), START_CONNECTIONS));
                        START_CONNECTIONS
                    }
                };
                while mate.workers < goal.min(most) {
                    mate.workers += 1;
                    hired.push((i, mate.helper.clone()));
                }
            }
            Standing::Checking | Standing::Bad(_) => {}
        }
    }
    hired
}

/// Why another source of the file is never used
const OTHER_SIZE: &str = "the file has another size";
const ANOTHER_FILE: &str = "the file is different";

/// How long a connection rests that the server refused, and how often it tries again while helpers leave room
const REFUSED_RESTS: Duration = Duration::from_secs(1);
const MOST_REFUSED: u32 = 5;

/// Takes a connection from the helper with the most, as a server can count all devices of a network together.
/// Returns false if no helper can spare one.
fn helpers_yield(shared: &Shared, run: u64) -> bool {
    let Some(mut b) = shared.book_of(run) else { return false };
    let Some(most) = b.mates.iter_mut().filter(|m| m.workers > 1).max_by_key(|m| m.workers) else {
        return false;
    };
    // Several connections can be refused at once, although one place is enough.
    if most.full.is_none_or(|(_, at)| at.elapsed() >= REFUSED_RESTS) {
        most.has_one_less();
    }
    true
}

/// Notes that a helper did not deliver. Returns whether its connection tries again.
fn let_down(
    shared: &Shared,
    run: u64,
    (mate, helper): &(usize, Arc<dyn Helper>),
    why: crate::Unhelped,
    refused: u32,
) -> bool {
    const PATIENCE: u32 = 3;
    let Some(mut b) = shared.book_of(run) else { return false };
    let mate = &mut b.mates[*mate];
    if !mate.employs(helper) {
        return false;
    }
    if why.is_full && mate.workers > 1 {
        mate.trouble = Some(why.why);
        // A connection that has just ended can still count on the server.
        if refused > 1 {
            mate.has_one_less();
        }
        return refused <= 1;
    }
    mate.failed += 1;
    if mate.failed >= PATIENCE && mate.standing == Standing::Good {
        mate.fail(why.why);
    } else {
        mate.trouble = Some(why.why);
    }
    mate.standing == Standing::Good
}

/// Worker thread: downloads segments over one connection until none are left. With `mate`, a helper loads them.
fn work(
    shared: &Arc<Shared>,
    run: u64,
    file: &Weak<File>,
    agent: &ureq::Agent,
    initial_claim: Option<(usize, net::Body)>,
    mut slot: Option<Slot>,
    mate: Option<(usize, Arc<dyn Helper>)>,
) {
    let helper = mate.as_ref();
    let stopped = || shared.stopped() || shared.run.load(Ordering::SeqCst) != run;
    let mut buf = vec![0u8; BUF];
    let (mut claimed_ix, mut initial) = match initial_claim {
        Some((ix, r)) => (Some(ix), Some(r)),
        None => (None, None),
    };
    let mut initial_at: u64 = 0;
    let mut waiting_since: Option<Instant> = None;
    let mut source = helper.map_or(MAIN, |(m, _)| HELPERS + m);
    let mut counted = true;
    // Consecutive refusals, because the server accepts no more connections
    let mut refused = 0;
    'pieces: loop {
        if stopped() {
            if let Some(ix) = claimed_ix.take() {
                let Some(mut b) = shared.book_of(run) else { return };
                b.busy[ix] = false;
                shared.changed.notify_all();
            }
            break;
        }
        let (ix, url, identity, own, from, to, overlap) = {
            let Some(mut b) = shared.book_of(run) else { return };
            let is_surplus = helper.is_some_and(|(m, _)| b.mates[*m].leaves());
            counted = counted && !is_surplus;
            let is_dismissed = is_surplus || helper.is_some_and(|(m, h)| !b.mates[*m].employs(h));
            if b.fruitless >= MAX_FRUITLESS || b.halt.is_some() || is_dismissed {
                if let Some(ix) = claimed_ix.take() {
                    b.busy[ix] = false;
                    shared.changed.notify_all();
                }
                break;
            }
            let ix = if let Some(ix) = claimed_ix.take() {
                ix
            } else if helper.is_none()
                && let Some(ix) = b.take_wanted()
            {
                ix
            } else {
                let undecided = initial.is_some()
                    && (0..b.pieces.len())
                        .any(|i| b.busy[i] && b.pieces[i].start == initial_at && b.pieces[i].done == 0);
                if undecided && waiting_since.get_or_insert_with(Instant::now).elapsed() < UNDECIDED_FOR {
                    let _ = shared.changed.wait_timeout(b, Duration::from_millis(20)).unwrap();
                    continue;
                }
                waiting_since = None;
                let free = if initial.is_some() {
                    (0..b.pieces.len())
                        .find(|&i| !b.busy[i] && !b.pieces[i].finished() && b.pieces[i].next() == initial_at)
                        .or_else(|| (0..b.pieces.len()).find(|&i| !b.busy[i] && !b.pieces[i].finished()))
                } else {
                    (0..b.pieces.len()).rfind(|&i| !b.busy[i] && !b.pieces[i].finished())
                };
                match free {
                    Some(i) => {
                        b.busy[i] = true;
                        i
                    }
                    None => {
                        if let Some(mut stream) = initial.take() {
                            drop(b);
                            keep_tail(shared, run, &mut stream, initial_at);
                            continue;
                        }
                        if b.pieces.iter().all(Piece::finished) {
                            break;
                        }
                        let global = shared.global.get_or_init(|| crate::Limit::new(0));
                        let unlimited = global.rate() == 0 && shared.limit.rate() == 0;
                        let Book {
                            pieces,
                            paces,
                            setup,
                            best,
                            ..
                        } = &mut *b;
                        match pace::share(pieces, paces, *setup, *best, unlimited, Instant::now()) {
                            Some(i) => {
                                b.busy.push(true);
                                b.paces.push(None);
                                b.servers.push(None);
                                b.sources.push(source);
                                i
                            }
                            None => {
                                let _ = shared.changed.wait_timeout(b, LOOK_EVERY).unwrap();
                                // Must not run while the state is locked.
                                if slot.as_ref().is_some_and(|s| shared.hosts().is_wanted(s))
                                    && give_up_for_others(shared, run)
                                {
                                    counted = false;
                                    break;
                                }
                                continue;
                            }
                        }
                    }
                }
            };
            // A segment is not counted before its source is chosen.
            let before = std::mem::replace(&mut b.sources[ix], UNDECIDED);
            source = match initial.is_some() {
                _ if helper.is_some() => source,
                true => MAIN,
                false => b.pick(source),
            };
            let ix = b.divide(ix, before, source);
            b.sources[ix] = source;
            let (location, identity) = b.route(source);
            let p = b.pieces[ix];
            let beyond = if b.identity.is_named() { 0 } else { TAIL };
            (
                ix,
                location,
                identity,
                source
                    .checked_sub(1)
                    .filter(|_| helper.is_none())
                    .map(|i| shared.for_mirror(&b.twins[i].url)),
                p.next(),
                (p.end + beyond).min(b.total.unwrap_or(p.end)),
                p.done.min(OVERLAP),
            )
        };
        let sent = own.unwrap_or_else(|| shared.sent());
        let to = match sent.most_at_once {
            0 => to,
            most => to.min(from - overlap + most.max(2 * OVERLAP)),
        };
        let release = || {
            let Some(mut b) = shared.book_of(run) else { return };
            b.busy[ix] = false;
            if let Some(speed) = b.paces[ix]
                .take()
                .and_then(|p| p.speed(Instant::now(), b.pieces[ix].done))
            {
                b.best = b.best.max(speed);
            }
            shared.changed.notify_all();
        };
        let use_initial = initial.is_some() && from == initial_at;
        let mut fetched = if use_initial {
            None
        } else {
            if let Some(mut stream) = initial.take() {
                keep_tail(shared, run, &mut stream, initial_at);
            }
            let host = net::host_of(&url);
            if helper.is_none() && slot.as_ref().is_none_or(|s| s.host != host) {
                slot = shared.hosts().try_take(&host, shared.owner);
                if slot.is_none() {
                    if give_up_for_others(shared, run) {
                        release();
                        counted = false;
                        break;
                    }
                    slot = shared.hosts().take(&host, shared.owner, || {
                        stopped() || shared.book.lock().unwrap().halt.is_some()
                    });
                    if slot.is_none() {
                        release();
                        break;
                    }
                }
            }
            let asked_at = Instant::now();
            let asked = match helper {
                Some((_, helper)) => helper.fetch(from - overlap, to).map_err(|e| match e.is_full {
                    true => Fail::Busy(503, None),
                    false => Fail::Again(e.why),
                }),
                None => net::fetch(agent, &url, &sent, from - overlap, to, &identity),
            };
            let answer = asked.and_then(|mut body| {
                if let Some(mut b) = shared.book_of(run).filter(|_| helper.is_none()) {
                    b.setup = (b.setup + asked_at.elapsed()) / 2;
                }
                let Some(file) = file.upgrade() else {
                    return Err(Fail::Again("left behind".into()));
                };
                if same_as_written(&mut body, &file, from - overlap, overlap as usize)? {
                    Ok(body)
                } else {
                    Err(Fail::Changed)
                }
            });
            match answer {
                Ok(r) => {
                    refused = 0;
                    Some(r)
                }
                Err(f) if let Some(helper) = helper => {
                    release();
                    let is_full = matches!(f, Fail::Busy(..));
                    refused = if is_full { refused + 1 } else { 0 };
                    if let_down(shared, run, helper, f.into(), refused) {
                        thread::sleep(if is_full { REFUSED_RESTS } else { LOOK_EVERY });
                        continue;
                    }
                    break;
                }
                Err(Fail::Refused(403) | Fail::Busy(..)) if refused < MOST_REFUSED && helpers_yield(shared, run) => {
                    refused += 1;
                    release();
                    thread::sleep(REFUSED_RESTS);
                    continue;
                }
                Err(f) if give_up_source(shared, run, source, &f) => {
                    release();
                    slot = None;
                    continue;
                }
                Err(f) => {
                    let throttle = matches!(f, Fail::Refused(403) | Fail::Busy(..));
                    let is_full = matches!(f, Fail::Busy(..));
                    let (shed, tries) = {
                        let Some(mut b) = shared.book_of(run) else { return };
                        if throttle && b.workers > 1 {
                            if is_full {
                                b.yielded += 1;
                            } else {
                                b.capped = true;
                            }
                            b.workers -= 1;
                            (true, 0)
                        } else {
                            b.last_error = Some(f.to_string());
                            b.may_pass = matches!(f, Fail::Again(_) | Fail::Busy(..));
                            match f {
                                Fail::Changed => b.halt = Some(Halt::Changed),
                                Fail::Refused(_) => b.halt = b.halt.or(Some(Halt::Refused)),
                                Fail::Invalid(_) => b.fruitless = MAX_FRUITLESS,
                                Fail::Again(_) | Fail::Busy(..) => b.fruitless += 1,
                            }
                            (false, b.fruitless)
                        }
                    };
                    release();
                    if shed {
                        counted = false;
                        if is_full && let Some(slot) = slot.take() {
                            shared.hosts().refused(slot);
                        }
                        break 'pieces;
                    }
                    if shared.book_of(run).is_none_or(|b| b.halt.is_some())
                        || tries >= MAX_FRUITLESS
                        || rest_after(shared, tries, &f)
                    {
                        break;
                    }
                    continue;
                }
            }
        };
        let mut brought = false;
        let mut cut = false;
        let mut looked = Instant::now();
        if let Some(mut b) = shared.book_of(run) {
            b.paces[ix] = Some(Pace::new(Instant::now(), b.pieces[ix].done));
            b.servers[ix] = if use_initial { b.server.address } else { server::asked() };
            if helper.is_some() {
                b.servers[ix] = None;
            }
        }
        loop {
            if stopped() {
                release();
                break 'pieces;
            }
            let (at, end) = {
                let Some(mut b) = shared.book_of(run) else { return };
                if b.halt.is_some() {
                    drop(b);
                    release();
                    break 'pieces;
                }
                if brought && looked.elapsed() > LOOK_EVERY {
                    looked = Instant::now();
                    let is_surplus = helper.is_some_and(|(m, _)| b.mates[*m].leaves());
                    counted = counted && !is_surplus;
                    if is_surplus || helper.is_some_and(|(m, h)| !b.mates[*m].employs(h)) {
                        drop(b);
                        release();
                        break 'pieces;
                    }
                    if helper.is_none() && b.should_leave(ix) {
                        drop(b);
                        release();
                        continue 'pieces;
                    }
                    if !use_initial
                        && helper.is_none()
                        && let Some(other) = b.moves_to(ix)
                    {
                        source = other;
                        (b.sources[ix], b.paces[ix]) = (other, None);
                        claimed_ix = Some(ix);
                        continue 'pieces;
                    }
                }
                (b.pieces[ix].next(), b.pieces[ix].end)
            };
            if at >= end {
                if let Some(body) = &mut fetched {
                    let got_to = keep_tail(shared, run, body, end);
                    if got_to == to {
                        let _ = body.read(&mut [0]);
                    }
                }
                break;
            }
            if slot.as_ref().is_some_and(|s| shared.hosts().is_wanted(s)) && give_up_for_others(shared, run) {
                release();
                counted = false;
                break 'pieces;
            }
            let room = usize::try_from(end - at).unwrap_or(usize::MAX).min(buf.len());
            let global = shared.global.get_or_init(|| crate::Limit::new(0));
            // The limit applies to the connection of this device to the internet.
            let room = match helper {
                Some(_) => room,
                None => net::read_size(room, global, &shared.limit),
            };
            let read_res = if use_initial {
                initial.as_mut().unwrap().read(&mut buf[..room])
            } else {
                fetched.as_mut().unwrap().read(&mut buf[..room])
            };
            match read_res {
                Ok(0) => {
                    if use_initial {
                        initial = None;
                    }
                    if brought && sent.most_at_once > 0 {
                        claimed_ix = Some(ix);
                        continue 'pieces;
                    }
                    cut = true;
                    break;
                }
                Ok(n) => {
                    brought = true;
                    if helper.is_none() && !global.charge(&shared.limit, n, stopped) {
                        continue;
                    }
                    if use_initial {
                        initial_at += n as u64;
                    }
                    let written = {
                        let _writing = shared.writing.read().unwrap();
                        if shared.run.load(Ordering::SeqCst) != run {
                            return;
                        }
                        let Some(file) = file.upgrade() else { return };
                        write_at(&file, &buf[..n], at)
                    };
                    if let Err(e) = written {
                        let Some(mut b) = shared.book_of(run) else { return };
                        b.last_error = Some(e.to_string());
                        b.may_pass = false;
                        b.fruitless = MAX_FRUITLESS;
                        b.busy[ix] = false;
                        shared.changed.notify_all();
                        break 'pieces;
                    }
                    let Some(mut b) = shared.book_of(run) else { return };
                    let p = &mut b.pieces[ix];
                    let new = (n as u64).min(p.end.saturating_sub(p.next()));
                    p.done += new;
                    let done = p.done;
                    if let Some((mate, _)) = helper {
                        let mate = &mut b.mates[*mate];
                        mate.done += new;
                        (mate.failed, mate.again) = (0, None);
                    }
                    if let Some(pace) = &mut b.paces[ix] {
                        pace.note(Instant::now(), done);
                    }
                    b.fruitless = 0;
                }
                Err(e) => {
                    if use_initial {
                        initial = None;
                    }
                    let Some(mut b) = shared.book_of(run) else { return };
                    b.last_error = Some(e.to_string());
                    b.may_pass = true;
                    cut = true;
                    break;
                }
            }
        }
        release();
        if let Some(helper) = helper.filter(|_| cut) {
            let why = "the connection was lost".into();
            if !brought && !let_down(shared, run, helper, crate::Unhelped { why, is_full: false }, 0) {
                break;
            }
            continue;
        }
        if cut && !brought {
            if give_up_source(shared, run, source, &Fail::Again("the connection was lost".into())) {
                slot = None;
                continue;
            }
            let tries = {
                let Some(mut b) = shared.book_of(run) else { return };
                b.fruitless += 1;
                b.fruitless
            };
            if tries < MAX_FRUITLESS && rest(shared, tries) {
                break;
            }
        }
    }
    if counted {
        let Some(mut b) = shared.book_of(run) else { return };
        let workers = match helper {
            Some((mate, _)) => &mut b.mates[*mate].workers,
            None => &mut b.workers,
        };
        *workers = workers.saturating_sub(1);
        shared.changed.notify_all();
    }
}

pub(crate) struct Meter {
    samples: std::collections::VecDeque<(Instant, u64)>,
}

impl Meter {
    pub(crate) fn new() -> Meter {
        Meter {
            samples: std::collections::VecDeque::new(),
        }
    }

    pub(crate) fn add(&mut self, total: u64) -> u64 {
        let now = Instant::now();
        self.samples.push_back((now, total));
        while self.samples.len() > 2 && now.duration_since(self.samples[0].0) > Duration::from_secs(4) {
            self.samples.pop_front();
        }
        let (t0, b0) = self.samples[0];
        let secs = now.duration_since(t0).as_secs_f64();
        if secs < 0.2 {
            0
        } else {
            (total.saturating_sub(b0) as f64 / secs) as u64
        }
    }
}

#[cfg(test)]
mod fallback_tests {
    #[test]
    fn an_address_that_never_answers_gives_way_to_the_browsers_own() {
        assert!(!super::tries_fallback(1, true), "one failure may be a lost packet");
        assert!(super::tries_fallback(2, true));
        assert!(super::tries_fallback(5, true));
        assert!(!super::tries_fallback(2, false), "nothing to turn to");
    }
}

#[cfg(test)]
mod gdrive_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn rewrites_file_d_share_links() {
        let want = "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t";
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123/view?usp=sharing").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123/view").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123/edit").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123/preview#top").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123/").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/file/d/1AbC_dEf-123").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url(
                "https://drive.google.com/file/d/1AbC_dEf-123/view?usp=drive_link&resourcekey=0-xyz_12"
            )
            .as_deref(),
            Some(
                "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t&resourcekey=0-xyz_12"
            ),
        );
    }

    #[test]
    fn rewrites_open_share_links() {
        let want = "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t";
        assert_eq!(
            gdrive_download_url("https://drive.google.com/open?id=1AbC_dEf-123").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/open?usp=drive_fs&id=1AbC_dEf-123").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/open?id=1AbC_dEf-123&resourcekey=0-rk99").as_deref(),
            Some(
                "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t&resourcekey=0-rk99"
            ),
        );
    }

    #[test]
    fn rewrites_uc_share_links() {
        let want = "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t";
        assert_eq!(
            gdrive_download_url("https://drive.google.com/uc?id=1AbC_dEf-123").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/uc?id=1AbC_dEf-123&export=download").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/uc?export=download&id=1AbC_dEf-123").as_deref(),
            Some(want)
        );
        assert_eq!(
            gdrive_download_url("https://drive.google.com/uc?export=download&id=1AbC_dEf-123&resourcekey=0-ucKey")
                .as_deref(),
            Some(
                "https://drive.usercontent.google.com/download?id=1AbC_dEf-123&export=download&confirm=t&resourcekey=0-ucKey"
            ),
        );
    }

    #[test]
    fn leaves_other_urls_untouched() {
        for url in [
            "https://example.com/file/d/123/view",
            "https://drive.google.com.evil.com/file/d/123/view",
            "https://user@drive.google.com/file/d/123/view",
            "https://drive.usercontent.google.com/download?id=123&export=download&confirm=t",
            "https://drive.google.com/drive/folders/123",
            "https://drive.google.com/drive/u/0/folders/123",
            "https://docs.google.com/document/d/123/edit",
            "https://drive.google.com/open?authuser=0",
            "https://drive.google.com/open?id=",
            "https://drive.google.com/uc?export=download",
            "https://drive.google.com/uc?id=123&export=view",
            "https://drive.google.com/file/d//view",
            "http://drive.google.com/file/d/123/view",
        ] {
            assert_eq!(gdrive_download_url(url), None, "should not rewrite {url}");
        }
    }

    #[test]
    fn prepare_probe_keeps_pasted_url_as_fallback() {
        let orig = "https://drive.google.com/file/d/1AbC/view?usp=sharing";
        let (first, fb) = prepare_probe(orig, None, gdrive_download_url);
        assert_eq!(
            first,
            "https://drive.usercontent.google.com/download?id=1AbC&export=download&confirm=t"
        );
        assert_eq!(fb.as_deref(), Some(orig));

        let browser_fb = "https://example.com/final";
        let (first, fb) = prepare_probe(orig, Some(browser_fb), gdrive_download_url);
        assert_eq!(
            first,
            "https://drive.usercontent.google.com/download?id=1AbC&export=download&confirm=t"
        );
        assert_eq!(fb.as_deref(), Some(browser_fb));

        let plain = "https://example.com/archive.zip";
        let (first, fb) = prepare_probe(plain, None, gdrive_download_url);
        assert_eq!(first, plain);
        assert_eq!(fb, None);
    }

    fn serve_routes(
        routes: Vec<(&'static str, u16, &'static [u8])>,
    ) -> (u16, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_bg = seen.clone();
        let handle = thread::spawn(move || {
            let mut count = 0usize;
            while count < 4 {
                let Ok((mut stream, _)) = listener.accept() else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("").to_string();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                }
                seen_bg.lock().unwrap().push(path.clone());
                let (status, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path)
                    .map(|(_, s, b)| (*s, *b))
                    .unwrap_or((404, b""));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
                count += 1;
                if status == 200 {
                    break;
                }
            }
        });
        (port, seen, handle)
    }

    #[test]
    fn refused_rewritten_url_falls_back_to_original_once() {
        let (port, seen, handle) = serve_routes(vec![("/direct", 403, b""), ("/orig", 200, b"ok")]);
        let orig = format!("http://127.0.0.1:{port}/orig");
        let direct = format!("http://127.0.0.1:{port}/direct");
        let shared = Arc::new(Shared::new(Request {
            url: orig.clone(),
            ..Default::default()
        }));
        let agent = net::agent();
        let direct_for_closure = direct.clone();
        let (probe, _) = probe_with_fallback(&shared, &agent, move |u| {
            (u == orig).then(|| direct_for_closure.clone())
        })
        .unwrap();
        assert_eq!(probe.url, format!("http://127.0.0.1:{port}/orig"));
        handle.join().unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["/direct", "/orig"]);
    }

    #[test]
    fn refused_rewritten_and_original_url_fails_without_looping() {
        let (port, seen, handle) = serve_routes(vec![("/direct", 403, b""), ("/orig", 404, b"")]);
        let orig = format!("http://127.0.0.1:{port}/orig");
        let direct = format!("http://127.0.0.1:{port}/direct");
        let shared = Arc::new(Shared::new(Request {
            url: orig.clone(),
            ..Default::default()
        }));
        let agent = net::agent();
        let direct_for_closure = direct.clone();
        let err = probe_with_fallback(&shared, &agent, move |u| {
            (u == orig).then(|| direct_for_closure.clone())
        })
        .err()
        .unwrap();
        assert!(matches!(err, Phase::Failed(ref msg) if msg.contains("404")), "{err:?}");
        drop(handle);
        assert_eq!(*seen.lock().unwrap(), vec!["/direct", "/orig"]);
    }
}
