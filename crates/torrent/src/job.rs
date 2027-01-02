//! A single torrent download.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use librqbit::limits::LimitsConfig;
use librqbit::storage::StorageFactoryExt;
use librqbit::{AddTorrent, AddTorrentOptions, ManagedTorrent, TorrentStats, TorrentStatsState};
use qldm_engine::check::mark_of_the_web;
use qldm_engine::{Ledger, Phase, Segment, faults, free_space, names, part_of, rename_patiently, write_whole};

use crate::files::{Factory, Files};
use crate::meta::{Info, Magnet};
use crate::session::{Torrents, Use};
use crate::stream::Stream;
use crate::tracker::{Tracker, Trackers};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    pub on: bool,
    pub ratio: f64,
}

#[derive(Clone)]
pub struct Order {
    pub link: String,
    pub chosen: Option<Vec<usize>>,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub ledger: Option<Arc<dyn Ledger>>,
    pub share: Share,
    pub given: u64,
    pub only_look: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Looking,
    Checking,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    pub step: Option<Step>,
    pub total: Option<u64>,
    pub done: u64,
    pub speed: u64,
    pub peers: usize,
    pub seeders: usize,
    pub may_pass: bool,
    pub segments: Vec<Segment>,
    pub sharing: bool,
    pub giving: u64,
    pub given: u64,
}

/// The connected peers and the trackers of a torrent.
#[derive(Clone, Debug, Default)]
pub struct Swarm {
    /// Number of peer addresses found
    pub found: usize,
    pub seeders: usize,
    pub peers: Vec<Peer>,
    pub trackers: Vec<Tracker>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Peer {
    pub address: String,
    pub client: Option<String>,
    pub received: u64,
    pub sent: u64,
    /// In bytes per second
    pub down: u64,
    pub up: u64,
}

#[derive(Default)]
struct Watch {
    trackers: Trackers,
    before: Option<(Instant, HashMap<String, Peer>)>,
}

#[derive(Default)]
struct Now {
    step: Option<Step>,
    done: u64,
    speed: u64,
    peers: usize,
    seeders: usize,
    giving: u64,
    given: u64,
}

struct Book {
    phase: Phase,
    target: Option<PathBuf>,
    info: Option<Arc<Info>>,
    pieces: Vec<u8>,
    now: Now,
    given: u64,
    may_pass: bool,
    sharing: bool,
    busy: bool,
    share: Share,
    peers: Vec<SocketAddr>,
    torrent: Weak<ManagedTorrent>,
    runtime: Option<tokio::runtime::Handle>,
}

struct Shared {
    order: Order,
    magnet: Magnet,
    torrents: Arc<Torrents>,
    book: Mutex<Book>,
    watch: Mutex<Watch>,
    changed: Condvar,
    pause: AtomicBool,
    cancel: AtomicBool,
    limit: AtomicU32,
}

#[derive(Clone)]
pub struct Job(Arc<Shared>);

enum Stop {
    Stopped,
    Failed { why: String, may_pass: bool },
}

fn fail(why: impl Into<String>, may_pass: bool) -> Stop {
    Stop::Failed {
        why: why.into(),
        may_pass,
    }
}

fn disk(path: &Path) -> impl FnOnce(io::Error) -> Stop {
    move |e| match e.kind() {
        io::ErrorKind::StorageFull => fail("not enough disk space", false),
        _ => fail(format!("{}: {e}", path.display()), false),
    }
}

const LOOK_EVERY: Duration = Duration::from_millis(250);
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// How long to search for the metadata of a magnet link.
const LOOK_FOR: Duration = Duration::from_secs(180);
const LONGEST_NAME: usize = 120;
const PARTS: usize = 200;

impl Job {
    pub fn paused(order: Order, torrents: &Arc<Torrents>) -> Result<Job, String> {
        let magnet = Magnet::read(&order.link)?;
        let info = torrents.known(&magnet.hash).map(Arc::new);
        Ok(Job(Arc::new(Shared {
            book: Mutex::new(Book {
                phase: Phase::Paused,
                target: None,
                info,
                pieces: Vec::new(),
                now: Now::default(),
                given: order.given,
                may_pass: false,
                sharing: false,
                busy: false,
                share: order.share,
                peers: Vec::new(),
                torrent: Weak::new(),
                runtime: None,
            }),
            watch: Mutex::default(),
            order,
            magnet,
            torrents: torrents.clone(),
            changed: Condvar::new(),
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            limit: AtomicU32::new(0),
        })))
    }

    pub fn restore(target: &Path, order: Order, torrents: &Arc<Torrents>) -> Result<Job, String> {
        let job = Job::paused(order, torrents)?;
        let shared = &job.0;
        let hash = &shared.magnet.hash;
        let Some(info) = shared.book().info.clone() else {
            if part_of(target).exists() {
                shared.book().target = Some(target.to_path_buf());
            }
            return Ok(job);
        };
        let pieces = std::fs::read(torrents.note(hash)).unwrap_or_default();
        if part_of(target).exists() {
            {
                let mut b = shared.book();
                b.now.done = info.there(&pieces, shared.order.chosen.as_deref());
                (b.target, b.pieces) = (Some(target.to_path_buf()), pieces);
            }
            return Ok(job);
        }
        let named = std::fs::read_to_string(torrents.name(hash)).unwrap_or_default();
        let file = target.with_file_name(names::safe(&named));
        let size = info.size_of(shared.order.chosen.as_deref());
        if !named.is_empty()
            && shared.files(&info, &file, true).are_there()
            && info.there(&pieces, shared.order.chosen.as_deref()) == size
        {
            if let Some(ledger) = &shared.order.ledger {
                ledger.finished(&file, size).map_err(|e| e.to_string())?;
            }
            shared.is_done(&file, size, pieces);
        }
        Ok(job)
    }

    pub fn finished(file: &Path, order: Order, torrents: &Arc<Torrents>) -> Result<Job, String> {
        let job = Job::paused(order, torrents)?;
        let info = job.0.book().info.clone();
        let size = info.map_or(0, |i| i.size_of(job.0.order.chosen.as_deref()));
        let pieces = std::fs::read(torrents.note(&job.0.magnet.hash)).unwrap_or_default();
        job.0.is_done(file, size, pieces);
        Ok(job)
    }

    pub fn set_limit(&self, rate: u32) {
        self.0.limit.store(rate, SeqCst);
    }

    pub fn stop(&self) {
        self.pause();
        let share = self.0.book().share;
        self.share(Share { on: false, ..share });
        self.wait_until_idle();
    }

    pub fn delete(&self) {
        self.stop();
        let (target, info) = (self.target(), self.info());
        if let (Some(target), Some(info)) = (target, info) {
            self.0.files(&info, &target, true).delete();
        }
    }

    pub fn there(&self) -> Vec<(usize, u64)> {
        let b = self.0.book();
        let Some(info) = &b.info else { return Vec::new() };
        info.shown()
            .map(|(i, _)| (i, info.there(&b.pieces, Some(&[i]))))
            .collect()
    }

    pub fn hash(&self) -> &str {
        &self.0.magnet.hash
    }

    pub fn info(&self) -> Option<Arc<Info>> {
        self.0.book().info.clone()
    }

    pub fn target(&self) -> Option<PathBuf> {
        self.0.book().target.clone()
    }

    pub fn phase(&self) -> Phase {
        self.0.book().phase.clone()
    }

    pub fn status(&self) -> Status {
        let b = self.0.book();
        let chosen = self.0.order.chosen.as_deref();
        let running = matches!(b.phase, Phase::Running);
        Status {
            phase: b.phase.clone(),
            step: b.now.step,
            total: b.info.as_ref().map(|i| i.size_of(chosen)),
            done: b.now.done,
            speed: b.now.speed,
            peers: b.now.peers,
            seeders: b.now.seeders,
            may_pass: b.may_pass,
            segments: match &b.info {
                Some(info) if !matches!(b.phase, Phase::Done(_)) => info.segments(&b.pieces, chosen, running),
                _ => Vec::new(),
            },
            sharing: b.sharing,
            giving: b.now.giving,
            given: b.given + b.now.given,
        }
    }

    /// Opens a file for reading while the torrent is active, or `None` if it is not.
    pub fn stream(&self, file: usize) -> io::Result<Option<Stream>> {
        let b = self.0.book();
        let (torrent, runtime) = (b.torrent.upgrade(), b.runtime.clone());
        drop(b);
        match (torrent, runtime) {
            (Some(torrent), Some(runtime)) => Stream::open(&torrent, runtime, file),
            _ => Ok(None),
        }
    }

    /// Trackers are asked only while the torrent is active.
    pub fn swarm(&self) -> Swarm {
        let (torrent, active) = {
            let b = self.0.book();
            (b.torrent.clone(), b.busy && b.info.is_some())
        };
        let mut watch = self.0.watch.lock().unwrap_or_else(|e| e.into_inner());
        let hash = &self.0.magnet.hash;
        let trackers = || {
            let kept = self.0.torrents.bytes(hash).unwrap_or_default();
            let mut all = Info::trackers(&kept);
            all.extend(self.0.magnet.trackers.iter().cloned());
            all
        };
        let route = self.0.torrents.route().filter(|_| active);
        let mut swarm = Swarm {
            trackers: match self.0.book().info {
                Some(_) => watch.trackers.answers(trackers, hash, route),
                None => Vec::new(),
            },
            ..Default::default()
        };
        let Some(live) = torrent.upgrade().and_then(|t| t.live()) else {
            watch.before = None;
            return swarm;
        };
        let counts = live.stats_snapshot().peer_stats;
        (swarm.found, swarm.seeders) = (counts.seen as usize, counts.live_seeders as usize);
        let now = Instant::now();
        let before = watch.before.take();
        let mut peers = HashMap::new();
        for (address, stats) in live.per_peer_stats_snapshot(Default::default()).peers {
            let mut peer = Peer {
                client: stats.client_name,
                received: stats.counters.fetched_bytes,
                sent: stats.counters.uploaded_bytes,
                address,
                ..Default::default()
            };
            if let Some((at, all)) = &before
                && let Some(old) = all.get(&peer.address)
            {
                let seconds = now.duration_since(*at).as_secs_f64().max(0.1);
                let speed = |now: u64, then: u64| (now.saturating_sub(then) as f64 / seconds) as u64;
                (peer.down, peer.up) = (speed(peer.received, old.received), speed(peer.sent, old.sent));
            }
            peers.insert(peer.address.clone(), peer);
        }
        swarm.peers = peers.values().cloned().collect();
        swarm
            .peers
            .sort_by(|a, b| (b.down + b.up, &a.address).cmp(&(a.down + a.up, &b.address)));
        watch.before = Some((now, peers));
        swarm
    }

    pub fn pause(&self) {
        if matches!(self.0.book().phase, Phase::Starting | Phase::Running) {
            self.0.pause.store(true, SeqCst);
        }
    }

    pub fn resume(&self) {
        {
            let mut b = self.0.book();
            if b.busy || !matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
                return;
            }
            b.phase = Phase::Starting;
            b.may_pass = false;
            b.busy = true;
        }
        self.0.pause.store(false, SeqCst);
        let shared = self.0.clone();
        std::thread::spawn(move || {
            let end = shared.run();
            let done = end.is_ok();
            let cancelled = shared.cancel.load(SeqCst);
            if cancelled && !done {
                shared.clear();
            }
            let mut b = shared.book();
            (b.now.step, b.now.speed, b.now.peers, b.now.seeders, b.now.giving) = (None, 0, 0, 0, 0);
            b.phase = match end {
                Ok(file) => Phase::Done(file),
                Err(_) if cancelled => Phase::Cancelled,
                Err(Stop::Stopped) => Phase::Paused,
                Err(Stop::Failed { why, may_pass }) => {
                    b.may_pass = may_pass;
                    Phase::Failed(why)
                }
            };
            b.sharing = done && shared.wants_to_share(&b);
            b.busy = b.sharing;
            let sharing = b.sharing;
            drop(b);
            shared.changed.notify_all();
            if sharing {
                shared.share();
            }
        });
    }

    pub fn share(&self, share: Share) {
        let mut b = self.0.book();
        b.share = share;
        if b.busy || !matches!(b.phase, Phase::Done(_)) || !self.0.wants_to_share(&b) {
            return;
        }
        (b.sharing, b.busy) = (true, true);
        drop(b);
        let shared = self.0.clone();
        std::thread::spawn(move || shared.share());
    }

    pub fn cancel(&self) {
        self.0.cancel.store(true, SeqCst);
        let mut b = self.0.book();
        if !b.busy && matches!(b.phase, Phase::Paused | Phase::Failed(_)) {
            b.phase = Phase::Cancelled;
            drop(b);
            self.0.clear();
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

    pub fn wait_until_idle(&self) {
        let mut b = self.0.book();
        while b.busy {
            b = self.0.changed.wait(b).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Info {
    fn pieces_of(&self, chosen: Option<&[usize]>) -> impl Iterator<Item = (u64, u64)> {
        let mut at = 0;
        self.files.iter().enumerate().flat_map(move |(i, f)| {
            let (start, end) = (at, at + f.size);
            at = end;
            let wanted = f.size > 0 && !f.padding && chosen.is_none_or(|c| c.contains(&i));
            let pieces = if wanted {
                start / self.piece..(end - 1) / self.piece + 1
            } else {
                0..0
            };
            pieces.map(move |p| (p, end.min((p + 1) * self.piece) - start.max(p * self.piece)))
        })
    }

    fn there(&self, pieces: &[u8], chosen: Option<&[usize]>) -> u64 {
        self.pieces_of(chosen)
            .filter(|(p, _)| has(pieces, *p))
            .map(|(_, n)| n)
            .sum()
    }

    fn segments(&self, pieces: &[u8], chosen: Option<&[usize]>, active: bool) -> Vec<Segment> {
        let total = self.size_of(chosen);
        let each = total.div_ceil(PARTS as u64).max(self.piece);
        let mut out: Vec<Segment> = Vec::new();
        let mut at = 0;
        for (piece, bytes) in self.pieces_of(chosen) {
            if out.last().is_none_or(|s| s.end - s.start >= each) {
                out.push(Segment {
                    start: at,
                    end: at,
                    done: 0,
                    active,
                    speed: 0,
                    server: None,
                    waiting: false,
                    helper: None,
                });
            }
            let last = out.last_mut().expect("there is one");
            at += bytes;
            last.end = at;
            last.done += if has(pieces, piece) { bytes } else { 0 };
        }
        out.iter_mut().for_each(|s| s.active &= s.done < s.end - s.start);
        out
    }
}

fn has(pieces: &[u8], piece: u64) -> bool {
    pieces
        .get(piece as usize / 8)
        .is_some_and(|b| b & (0x80 >> (piece % 8)) != 0)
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

    fn files(&self, info: &Info, root: &Path, finished: bool) -> Files {
        let rest = self.torrents.rest(&info.hash);
        Files::new(info, root, &rest, self.order.chosen.as_deref(), finished)
    }

    fn is_done(&self, file: &Path, size: u64, pieces: Vec<u8>) {
        let mut b = self.book();
        b.now.done = size;
        b.pieces = pieces;
        b.target = Some(file.to_path_buf());
        b.phase = Phase::Done(file.to_path_buf());
    }

    fn wants_to_share(&self, b: &Book) -> bool {
        let given = (b.given + b.now.given) as f64;
        b.share.on && !self.cancel.load(SeqCst) && (b.share.ratio <= 0. || given < b.share.ratio * b.now.done as f64)
    }

    fn clear(&self) {
        let (target, info) = {
            let b = self.book();
            (b.target.clone(), b.info.clone())
        };
        if let Some(target) = target {
            let part = part_of(&target);
            match info {
                Some(info) => self.files(&info, &part, false).delete(),
                None => drop(std::fs::remove_dir(&part)),
            }
        }
        self.torrents.forget(&self.magnet.hash);
    }

    fn run(&self) -> Result<PathBuf, Stop> {
        let info = self.what()?;
        self.go_on()?;
        if self.order.only_look {
            return Err(Stop::Stopped);
        }
        std::fs::create_dir_all(&self.order.dir).map_err(disk(&self.order.dir))?;
        let own = self.book().target.clone();
        let target = match own {
            Some(target) => target,
            None => self.claim(&info)?,
        };
        let part = part_of(&target);
        self.has_room(&info)?;
        {
            let mut b = self.book();
            b.phase = Phase::Running;
            b.now.step = Some(Step::Checking);
        }
        self.changed.notify_all();

        let enter = || {
            let user = self.torrents.enter(Some(&info.hash));
            user.map_err(|e| fail(e.to_string(), true))
        };
        let mut user = enter()?;
        loop {
            let files = Arc::new(self.files(&info, &part, false));
            let end = self.fetch(&user, &info, &files);
            self.leave(&user, &files);
            let saved = files.save(&self.torrents.note(&info.hash));
            files.end();
            let all = end?;
            saved.map_err(disk(&part))?;
            if all {
                drop(user);
                return self.finish(&target, &info, &files);
            }
            if user.running().has_changed() {
                drop(user);
                user = enter()?;
            }
        }
    }

    fn what(&self) -> Result<Arc<Info>, Stop> {
        if let Some(info) = self.book().info.clone() {
            self.check_choice(&info)?;
            return Ok(info);
        }
        self.book().now.step = Some(Step::Looking);
        let until = Instant::now() + LOOK_FOR;
        let stopped = || self.stopped() || Instant::now() > until;
        let found = self.torrents.look(&self.order.link, &stopped);
        self.book().now.step = None;
        let info = match found {
            Ok(Some(info)) => Arc::new(info),
            Ok(None) if self.stopped() => return Err(Stop::Stopped),
            Ok(None) => {
                return Err(fail(
                    "no peers found; the torrent may be inactive or blocked by your network",
                    true,
                ));
            }
            Err(why) => return Err(fail(why, true)),
        };
        self.check_choice(&info)?;
        self.book().info = Some(info.clone());
        Ok(info)
    }

    fn check_choice(&self, info: &Info) -> Result<(), Stop> {
        match &self.order.chosen {
            Some(c) if !info.shown().any(|(i, _)| c.contains(&i)) => Err(fail("no files selected", false)),
            _ => Ok(()),
        }
    }

    fn claim(&self, info: &Info) -> Result<PathBuf, Stop> {
        let _ = std::fs::remove_file(self.torrents.note(&info.hash));
        let name = names::safe(self.order.name.as_deref().unwrap_or(&info.name));
        for target in places(&self.order.dir, &name, info.single) {
            let part = part_of(&target);
            if target.exists() || qldm_engine::state_of(&target).exists() {
                continue;
            }
            let made = match info.single {
                true => std::fs::File::create_new(&part).map(drop),
                false => std::fs::create_dir(&part),
            };
            match made {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                made => made.map_err(disk(&part))?,
            }
            faults::at("torrent-claimed");
            if let Some(ledger) = &self.order.ledger
                && let Err(e) = ledger.placed(&target)
            {
                self.files(info, &part, false).delete();
                return Err(fail(e.to_string(), false));
            }
            faults::at("torrent-placed");
            self.book().target = Some(target.clone());
            return Ok(target);
        }
        unreachable!("there is always another number")
    }

    fn has_room(&self, info: &Info) -> Result<(), Stop> {
        let needed = info
            .size_of(self.order.chosen.as_deref())
            .saturating_sub(self.book().now.done);
        match free_space(&self.order.dir) {
            Some(free) if free < needed => {
                let mb = |n: u64| n.div_ceil(1_000_000);
                let (needed, free) = (mb(needed), mb(free));
                let why = format!("not enough disk space: {needed} MB required, {free} MB available");
                Err(fail(why, false))
            }
            _ => Ok(()),
        }
    }

    fn join(&self, user: &Use, info: &Info, files: &Arc<Files>) -> Result<Arc<ManagedTorrent>, String> {
        let running = user.running();
        let mut bytes = self.torrents.bytes(&info.hash).map_err(|e| e.to_string())?;
        if running.route.proxy.is_some() {
            bytes = Info::without_udp(&bytes).map_err(|e| e.to_string())?;
        }
        // librqbit 9.1 does not reject resume data with invalid pieces, so the files are verified here.
        let list = self.torrents.list(&info.hash);
        let noted = std::fs::read(self.torrents.note(&info.hash)).ok();
        let named = std::fs::metadata(self.torrents.name(&info.hash)).and_then(|m| m.modified());
        let changed = files.finished && named.map_or(true, |t| files.changed_since(t));
        match noted.filter(|n| !n.is_empty() && files.are_there() && !changed) {
            Some(noted) => std::fs::write(&list, noted).map_err(|e| e.to_string())?,
            None => drop(std::fs::remove_file(&list)),
        }
        let mut peers = running.peers.clone();
        peers.extend(self.book().peers.iter().copied());
        let options = AddTorrentOptions {
            only_files: self.order.chosen.clone(),
            overwrite: true,
            output_folder: Some(self.order.dir.to_string_lossy().into_owned()),
            initial_peers: Some(peers),
            ratelimits: LimitsConfig {
                download_bps: NonZeroU32::new(self.limit.load(SeqCst)),
                ..Default::default()
            },
            storage_factory: Some(Factory(files.clone()).boxed()),
            ..Default::default()
        };
        let added = running
            .session
            .add_torrent(AddTorrent::from_bytes(bytes), Some(options));
        let added = running.runtime.block_on(added).map_err(|e| format!("{e:#}"))?;
        let torrent = added.into_handle().ok_or("the torrent could not be added")?;
        let mut b = self.book();
        b.torrent = Arc::downgrade(&torrent);
        b.runtime = Some(running.runtime.handle().clone());
        drop(b);
        Ok(torrent)
    }

    fn leave(&self, user: &Use, files: &Files) {
        let running = user.running();
        let Ok(hash) = self.magnet.hash.parse::<librqbit::dht::Id20>() else {
            return;
        };
        if let Some(live) = running.session.get(hash.into()).and_then(|t| t.live()) {
            let known = live.per_peer_stats_snapshot(Default::default()).peers;
            self.book().peers = known.keys().filter_map(|a| a.parse().ok()).take(50).collect();
        }
        let _ = running.runtime.block_on(running.session.delete(hash.into(), false));
        let mut b = self.book();
        b.torrent = Weak::new();
        b.given += std::mem::take(&mut b.now.given);
        b.pieces = files.pieces();
        if let Some(info) = b.info.clone().filter(|_| !files.finished) {
            b.now.done = info.there(&b.pieces, self.order.chosen.as_deref());
        }
    }

    /// `false`: the torrent has to be added again because of a new limit or network.
    fn fetch(&self, user: &Use, info: &Info, files: &Arc<Files>) -> Result<bool, Stop> {
        let limit = self.limit.load(SeqCst);
        let torrent = self
            .join(user, info, files)
            .map_err(|e| fail(files.trouble().unwrap_or(e), false))?;
        let note = self.torrents.note(&info.hash);
        let chosen = self.order.chosen.as_deref();
        let mut started = false;
        let mut saved = (Instant::now(), Vec::new());
        loop {
            let stats = torrent.stats();
            if let TorrentStatsState::Error = stats.state {
                let why = stats.error.unwrap_or_default();
                return Err(fail(files.trouble().unwrap_or(why), false));
            }
            let live = matches!(stats.state, TorrentStatsState::Live);
            if live && !started {
                files.add_pieces(&std::fs::read(self.torrents.list(&info.hash)).unwrap_or_default());
                files.save(&note).map_err(disk(&note))?;
                saved = (Instant::now(), files.pieces());
                started = true;
                faults::at("torrent-started");
            }
            if live {
                let pieces = files.pieces();
                let mut b = self.book();
                b.now = now(&stats);
                b.now.done = info.there(&pieces, chosen);
                b.pieces = pieces;
            }
            if live && stats.finished {
                return Ok(true);
            }
            self.go_on()?;
            if live && self.limit.load(SeqCst) != limit || user.running().has_changed() {
                return Ok(false);
            }
            if started && saved.0.elapsed() > SAVE_EVERY {
                let pieces = files.pieces();
                if pieces != saved.1 {
                    files.save(&note).map_err(disk(&note))?;
                    faults::at("torrent-saved");
                }
                saved = (Instant::now(), pieces);
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }

    fn finish(&self, target: &Path, info: &Info, files: &Files) -> Result<PathBuf, Stop> {
        let part = part_of(target);
        if self.cancel.load(SeqCst) {
            return Err(Stop::Stopped);
        }
        let size = info.size_of(self.order.chosen.as_deref());
        if !files.are_there() {
            return Err(fail("files were removed during the download", false));
        }
        for (file, _) in files.chosen() {
            mark_of_the_web(&file, "about:internet", None);
        }
        let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for to in places(target.parent().unwrap_or(Path::new("")), &name, info.single) {
            if to.exists() {
                continue;
            }
            let new = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let note = self.torrents.name(&info.hash);
            write_whole(&note, new.as_bytes()).map_err(disk(&note))?;
            faults::at("torrent-named");
            match rename_patiently(&part, &to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                renamed => renamed.map_err(disk(&part))?,
            }
            faults::at("torrent-renamed");
            if let Some(ledger) = &self.order.ledger {
                ledger.finished(&to, size).map_err(|e| fail(e.to_string(), false))?;
            }
            faults::at("torrent-told");
            let pieces = files.pieces();
            self.is_done(&to, size, pieces);
            return Ok(to);
        }
        unreachable!("there is always another number")
    }

    fn share(&self) {
        let (file, info) = {
            let b = self.book();
            (b.target.clone(), b.info.clone())
        };
        if let (Some(file), Some(info)) = (file, info) {
            while self.seed(&info, &file) {}
        }
        let mut b = self.book();
        (b.now.peers, b.now.seeders, b.now.giving) = (0, 0, 0);
        (b.sharing, b.busy) = (false, false);
        drop(b);
        self.changed.notify_all();
    }

    /// `true`: the network has changed, and seeding continues with a new session.
    fn seed(&self, info: &Info, file: &Path) -> bool {
        let files = Arc::new(self.files(info, file, true));
        if !files.are_there() {
            return false;
        }
        let user = match self.torrents.enter(Some(&info.hash)) {
            Ok(user) => user,
            Err(e) if e.kind() == io::ErrorKind::NotConnected => {
                std::thread::sleep(4 * LOOK_EVERY);
                return self.wants_to_share(&self.book());
            }
            Err(_) => return false,
        };
        if let Ok(torrent) = self.join(&user, info, &files) {
            while self.wants_to_share(&self.book()) && !user.running().has_changed() {
                let stats = torrent.stats();
                if matches!(stats.state, TorrentStatsState::Error) || files.trouble().is_some() {
                    break;
                }
                if matches!(stats.state, TorrentStatsState::Live) {
                    if !stats.finished {
                        break;
                    }
                    let mut b = self.book();
                    let done = b.now.done;
                    b.now = now(&stats);
                    (b.now.done, b.now.speed) = (done, 0);
                }
                std::thread::sleep(LOOK_EVERY);
            }
        }
        self.leave(&user, &files);
        files.end();
        user.running().has_changed() && self.wants_to_share(&self.book())
    }
}

fn now(stats: &TorrentStats) -> Now {
    let live = stats.live.as_ref();
    Now {
        step: None,
        done: 0,
        speed: live.map_or(0, |l| l.download_speed.as_bytes()),
        peers: live.map_or(0, |l| l.snapshot.peer_stats.live as usize),
        seeders: live.map_or(0, |l| l.snapshot.peer_stats.live_seeders as usize),
        giving: live.map_or(0, |l| l.upload_speed.as_bytes()),
        given: stats.uploaded_bytes,
    }
}

fn places(dir: &Path, name: &str, single: bool) -> impl Iterator<Item = PathBuf> {
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if single && dot > 0 && name.len() - dot < 20 => name.split_at(dot),
        _ => (name, ""),
    };
    let stem: String = stem.chars().take(LONGEST_NAME).collect();
    let (dir, ext) = (dir.to_path_buf(), ext.to_string());
    (1..).map(move |n| match n {
        1 => dir.join(names::safe(&format!("{stem}{ext}"))),
        n => dir.join(names::safe(&format!("{stem} ({n}){ext}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Entry;

    fn info(sizes: &[u64], piece: u64) -> Info {
        let file = |(i, size): (usize, &u64)| Entry {
            path: i.to_string().into(),
            size: *size,
            padding: false,
        };
        Info {
            hash: String::new(),
            name: "t".into(),
            files: sizes.iter().enumerate().map(file).collect(),
            single: false,
            private: false,
            piece,
        }
    }

    #[test]
    fn what_is_there_counts_only_for_chosen_files() {
        let info = info(&[15, 0, 15, 5], 10);
        assert_eq!(info.there(&[0b0100_0000], None), 10);
        assert_eq!(info.there(&[0b0100_0000], Some(&[2])), 5);
        assert_eq!(info.there(&[0b1111_0000], Some(&[0, 3])), 20);
        assert_eq!(info.there(&[], None), 0);
        let segments = info.segments(&[0b1010_0000], Some(&[0, 2]), true);
        let picture: Vec<_> = segments.iter().map(|s| (s.start, s.end, s.done, s.active)).collect();
        assert_eq!(picture, [(0, 10, 10, false), (10, 20, 0, true), (20, 30, 10, false)]);
        let many = self::info(&[1_000_000], 10).segments(&[], None, false);
        assert!(many.len() <= PARTS && many.last().unwrap().end == 1_000_000);
    }

    #[test]
    fn places_for_files_and_folders() {
        let first = |name, single| -> Vec<String> {
            let names = places(Path::new(""), name, single).take(2);
            names.map(|p| p.to_string_lossy().into_owned()).collect()
        };
        assert_eq!(first("a 24.04.iso", true), ["a 24.04.iso", "a 24.04 (2).iso"]);
        assert_eq!(first("a 24.04", false), ["a 24.04", "a 24.04 (2)"]);
        assert_eq!(first(&"x".repeat(300), false)[0].len(), LONGEST_NAME);
    }
}
