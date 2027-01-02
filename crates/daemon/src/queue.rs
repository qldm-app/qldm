//! The download queue: scheduling, state changes and client requests.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use qldm_engine::{Download, Hosts, Ledger, Limit, Phase, Request, faults};
use qldm_ipc::plan::{Ending, ProxyUse, Speeds, Then, Traffic};
use qldm_ipc::torrent::{self, Contents, Link, Swarm, Torrent};
use qldm_ipc::video::{InList, Page, Wish};
use qldm_ipc::{
    self as ipc, Ask, Code, Decision, Destination, Exception, Folder, Happened, NewDownload, Place, Problem,
    ReleaseStep, Settings, State, Suggestions, Which, Why, WorkPlace,
};
use qldm_torrent::{Magnet, Network, Options, Proxy, Share, Torrents};
use qldm_video::job::Common;
use qldm_video::programs::NOT_THERE;
use qldm_video::{Looker, Order, Programs, choose, known, programs};

use crate::backup;
use crate::folders;
use crate::log::Log;
use crate::media::Media;
use crate::moving;
use crate::news::News;
use crate::partners::Partners;
use crate::plan::{self, Clock, Counted, NOTICE, Pulse};
use crate::secrets::Secrets;
use crate::store::{Row, Sharing, Store, Want, download_folder, now};
use crate::update::Updates;
use crate::web::{Attempt, Web};
use crate::work::{Status, Work};

type Answer<T> = Result<T, Problem>;

struct Job {
    row: Row,
    download: Option<Work>,
    failures: u32,
    /// Progress at the last failure. Further progress resets `failures`.
    done_at_failure: u64,
    retry_at: Option<Instant>,
    retry_time: i64,
    active: bool,
    at_once: bool,
    /// Paused because the confirmation is still open.
    held: bool,
    /// The unfinished files have to be moved to another drive.
    carry: bool,
    /// When the uploaded amount of a torrent was last saved.
    noted: Instant,
    /// A torrent with more than one file.
    folder: bool,
    /// A torrent with a video or audio file.
    plays: bool,
    /// A torrent that starts when this is connected.
    waits_for: Option<Link>,
    /// Started by the user although its queue is closed.
    forced: bool,
    pulse: Pulse,
    /// The part of the progress that is already in the statistics.
    counted: u64,
    /// Other devices can help.
    open: Option<crate::crew::Open>,
    /// What the log contains about the devices that help
    helpers: HashMap<String, (ipc::Standing, usize, Option<String>)>,
}

const NOTE_EVERY: Duration = Duration::from_secs(30);

/// How often to look whether the VPN is connected while torrents wait for it.
const LOOK_FOR_LINK: Duration = Duration::from_secs(1);

/// How long a canceled download can be restored.
const UNDO_FOR: i64 = 600;

impl Job {
    fn is_to_move(&self) -> bool {
        let row = &self.row;
        row.want == Want::Done
            && !self.active
            && row.to.is_some()
            && !row.asks
            && row.dropped_at.is_none()
            && (row.work.is_none() || row.error.is_none())
    }

    fn may_start(&self) -> bool {
        self.row.want == Want::Queued
            && !self.active
            && !self.carry
            && self.row.dropped_at.is_none()
            && !(self.row.asks && self.held)
    }

    fn new(row: Row) -> Job {
        Job {
            row,
            download: None,
            failures: 0,
            done_at_failure: 0,
            retry_at: None,
            retry_time: 0,
            active: false,
            at_once: false,
            held: false,
            carry: false,
            noted: Instant::now(),
            folder: false,
            plays: false,
            waits_for: None,
            open: None,
            helpers: HashMap::new(),
            forced: false,
            pulse: Pulse::default(),
            counted: 0,
        }
    }
}

/// State protected by the queue's lock.
struct Inner {
    jobs: BTreeMap<i64, Job>,
    settings: Settings,
    stopping: bool,
    /// ID of the download whose file is being moved.
    moving: Option<i64>,
    counted: Counted,
    ending: Option<(Ending, Instant)>,
    /// Whether there was a download since `Settings::when_done` last applied.
    worked: bool,
}

pub struct Queue {
    store: Arc<Store>,
    log: Log,
    state: Mutex<Inner>,
    changed: Condvar,
    noticed: Condvar,
    news: Mutex<News>,
    bandwidth: Limit,
    hosts: Hosts,
    looker: Arc<Looker>,
    torrents: Arc<Torrents>,
    updates: Updates,
    cut: AtomicI32,
    /// No download may use the network, see `hold`.
    held: AtomicBool,
    data_dir: PathBuf,
    web: Web,
    /// The help with downloads of other devices
    helps: Mutex<Vec<(i64, Arc<crate::crew::Help>)>>,
    /// Connects over mobile data, on a phone.
    pub mobile: std::sync::OnceLock<Arc<dyn qldm_engine::Route>>,
    pub(crate) feeds: crate::feeds::Feeds,
}

struct Entry {
    id: i64,
    store: Arc<Store>,
}

impl Ledger for Entry {
    fn placed(&self, target: &Path) -> io::Result<()> {
        self.store.placed(self.id, target)
    }
    fn finished(&self, file: &Path, size: u64) -> io::Result<()> {
        self.store.finished(self.id, file, size)
    }
    fn sorted(&self, folder: &str) -> io::Result<()> {
        self.store.sorted(self.id, folder)
    }
}

fn device_name(name: &str) -> Answer<String> {
    let name: String = name.trim().chars().take(100).collect();
    match name.is_empty() {
        true => Err(invalid("the name is empty")),
        false => Ok(name),
    }
}

fn standing(s: qldm_engine::Standing) -> ipc::Standing {
    use qldm_engine::Standing;
    match s {
        Standing::New | Standing::Checking => ipc::Standing::New,
        Standing::Good => ipc::Standing::Good,
        Standing::Bad(why) => ipc::Standing::Bad(why),
    }
}

fn internal(e: io::Error) -> Problem {
    Problem::new(Code::Internal, e.to_string())
}

fn invalid(why: impl Into<String>) -> Problem {
    Problem::new(Code::Invalid, why)
}

const LONGEST_FIELD: usize = 32 * 1024;

impl Queue {
    /// Loads the list and completes operations interrupted by a crash.
    pub fn open(data_dir: &Path) -> io::Result<Queue> {
        let store = Arc::new(Store::open(&data_dir.join("qldm.db"))?);
        let settings = store.settings()?;
        let bandwidth = Limit::new(settings.rate_limit);
        use_proxy(&settings);
        let looker = Looker::new(Programs::new(&programs::folder(), data_dir));
        let queue = Queue {
            log: Log::new(data_dir),
            updates: Updates::new(data_dir, bandwidth.clone()),
            bandwidth,
            looker: Arc::new(looker),
            torrents: Torrents::new(&data_dir.join("torrents"), torrent_options(&settings)),
            hosts: Hosts::new(settings.connections_per_host as usize),
            state: Mutex::new(Inner {
                moving: None,
                counted: Counted::default(),
                ending: None,
                worked: false,
                jobs: BTreeMap::new(),
                settings,
                stopping: false,
            }),
            changed: Condvar::new(),
            noticed: Condvar::new(),
            news: Mutex::new(News::new()),
            cut: AtomicI32::new(0),
            held: AtomicBool::new(false),
            data_dir: data_dir.to_path_buf(),
            web: Web::new(store.devices()?, Partners::open(store.clone())?)?,
            helps: Mutex::default(),
            mobile: Default::default(),
            feeds: Default::default(),
            store,
        };
        let mut jobs = BTreeMap::new();
        for row in queue.store.all()? {
            let mut job = Job::new(row);
            if job.row.want == Want::Removing {
                queue.remove_files(&mut job, false);
                queue.store.delete(&[job.row.id])?;
                continue;
            }
            if job.row.want != Want::Done
                && job.row.file.is_some()
                && queue.make_download(&mut job).is_ok()
                && let Some(status) = job.download.as_ref().map(Work::status)
                && let Phase::Done(_) = status.phase
            {
                let (content_type, note) = (status.content_type.as_deref(), status.note.as_deref());
                queue.store.describe(job.row.id, content_type, note)?;
                if let Some(row) = queue.store.get(job.row.id)? {
                    job.row = row;
                }
            }
            queue.tidy_up(&mut job.row);
            if job.row.want == Want::Done {
                job.download = None;
            }
            let info = hash_of(&job.row).and_then(|hash| queue.torrents.known(&hash));
            job.plays = info.as_ref().is_some_and(|i| plays(i, &job.row));
            job.folder = info.is_some_and(|i| !i.single);
            jobs.insert(job.row.id, job);
        }
        let hashes = jobs.values().filter_map(|j| hash_of(&j.row)).collect();
        queue.torrents.forget_others(&hashes);
        queue
            .log
            .write(format!("started, {} downloads in the list", jobs.len()));
        let mut state = queue.lock();
        state.jobs = jobs;
        let known = known_folders(&state);
        folders::sweep(data_dir, &known);
        for left in folders::leftovers(&state.settings, data_dir, &known) {
            if left.size == 0 {
                folders::remove(&left.folder);
            }
        }
        drop(state);
        Ok(queue)
    }

    fn poke(&self) {
        self.changed.notify_all();
        self.noticed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.state.lock().unwrap()
    }

    fn make_download(&self, job: &mut Job) -> io::Result<()> {
        if job.download.as_ref().is_some_and(Work::is_known) {
            return Ok(());
        }
        let row = &job.row;
        let secrets = self
            .store
            .secrets(row.id)
            .map_err(|e| io::Error::other(format!("the stored sign-in cannot be read: {e}")))?;
        let connections = if row.connections > 0 {
            row.connections
        } else {
            self.default_connections()
        } as usize;
        let ledger: Option<Arc<dyn Ledger>> = Some(Arc::new(Entry {
            id: row.id,
            store: self.store.clone(),
        }));
        if let Some(wish) = &row.torrent {
            let settings = self.store.settings()?;
            let order = qldm_torrent::Order {
                link: row.url.clone(),
                chosen: wish.files.clone(),
                dir: row.goal().to_path_buf(),
                name: row.name.clone(),
                ledger,
                share: share(&settings, row.sharing),
                given: row.given,
                only_look: row.asks,
            };
            let made = match &row.file {
                Some(file) if row.want == Want::Done => qldm_torrent::Job::finished(file, order, &self.torrents),
                Some(file) => qldm_torrent::Job::restore(file, order, &self.torrents),
                None => qldm_torrent::Job::paused(order, &self.torrents),
            };
            let torrent = made.map_err(io::Error::other)?;
            torrent.set_limit(row.rate_limit);
            job.download = Some(Work::Torrent(torrent));
            return Ok(());
        }
        if let Some(wish) = &row.video {
            let page = Page {
                url: row.url.clone(),
                title: wish.title.clone(),
                referer: row.referer.clone(),
                user_agent: row.user_agent.clone(),
                cookie: secrets.cookie,
                ..Default::default()
            };
            let order = Order {
                page,
                wish: wish.clone(),
                dir: place(row),
                name: row.name.clone(),
                list: row.list.clone(),
                connections,
                ledger,
            };
            let common = Common {
                looker: self.looker.clone(),
                bandwidth: self.bandwidth.clone(),
                hosts: self.hosts.clone(),
                converter: std::env::current_exe()?,
                decorates: self.store.settings()?.chapters_and_cover,
            };
            let video = match &row.file {
                Some(file) => qldm_video::Job::restore(file, order, common)?,
                None => qldm_video::Job::paused(order, common),
            };
            video.set_limit(row.rate_limit);
            job.download = Some(Work::Video(video));
            return Ok(());
        }
        let req = Request {
            url: row.url.clone(),
            dir: place(row),
            name: row.name.clone(),
            referer: row.referer.clone(),
            cookie: secrets.cookie,
            authorization: secrets.authorization,
            user_agent: row.user_agent.clone(),
            connections,
            fallback_url: row.fallback_url.clone(),
            mirrors: row.mirrors.clone(),
            sha256: row.sha256.clone(),
            ledger,
            ..Default::default()
        };
        let d = match &row.file {
            Some(file) => Download::restore(file, req)?,
            None => Download::paused(req),
        };
        d.share_limit(self.bandwidth.clone());
        d.share_hosts(self.hosts.clone());
        d.set_limit(row.rate_limit);
        job.download = Some(Work::File(d));
        Ok(())
    }

    fn default_connections(&self) -> u32 {
        self.store.settings().map_or(0, |s| s.connections)
    }

    pub fn run(&self) {
        std::thread::scope(|scope| {
            scope.spawn(|| self.move_files());
            scope.spawn(|| self.clean_up());
            self.run_downloads();
        });
        self.log.write("stopped");
    }

    /// Starts, checks and retries downloads until the daemon stops.
    fn run_downloads(&self) {
        let mut state = self.lock();
        let mut looked: Option<(Instant, bool)> = None;
        while !state.stopping {
            let (mut active, mut to_move) = (0, false);
            let Inner {
                jobs,
                settings,
                counted,
                ..
            } = &mut *state;
            let clock = Clock::now();
            let held = self.held.load(SeqCst);
            let before = jobs.values().filter(|j| j.active).count();
            for job in jobs.values_mut().filter(|j| j.active) {
                let is_open = !held && (job.forced || job.row.asks || clock.is_open(job.row.queue, settings));
                if let Some(d) = job.download.clone() {
                    let status = d.status();
                    count(job, &d, &status, counted, clock.day);
                    self.look_at(job, &d, status, settings, is_open);
                }
                active += usize::from(job.active);
                to_move |= job.is_to_move() || (job.carry && !job.active);
            }
            if to_move {
                self.changed.notify_all();
            }
            let sharing = jobs.values_mut().filter(|j| j.row.sharing.is_active());
            let sharing = if held {
                sharing.for_each(|j| self.interrupt_sharing(j));
                0
            } else {
                sharing.map(|j| self.look_after(j, settings)).filter(|s| *s).count()
            };
            self.divide(jobs, clock.limit(settings), settings.upload_limit);
            let mut in_line: HashMap<u32, usize> = HashMap::new();
            for job in jobs.values().filter(|j| j.active) {
                *in_line.entry(settings.queue(job.row.queue).id).or_default() += 1;
            }
            let mut noticed = false;
            let now = Instant::now();
            let mut waiting: Vec<&mut Job> = jobs
                .values_mut()
                .filter(|j| j.may_start() && j.retry_at.is_none_or(|at| at <= now))
                .collect();
            waiting.sort_by_key(|j| (!j.at_once, -j.row.priority, j.row.position));
            let mut left = false;
            // Torrents that wait for the VPN do not keep other downloads from starting.
            let torrents = waiting.iter().any(|j| j.row.torrent.is_some());
            let link = match settings.torrent_vpn {
                true => Link::Vpn,
                false => Link::Adapter,
            };
            if torrents && looked.is_none_or(|(at, _)| at.elapsed() >= LOOK_FOR_LINK) {
                looked = Some((now, self.torrents.is_connected()));
            }
            let link = (torrents && looked.is_some_and(|(_, connected)| !connected)).then_some(link);
            let mut without_link = false;
            for job in waiting {
                let waits_for = link.filter(|_| job.row.torrent.is_some());
                noticed |= job.waits_for != waits_for;
                job.waits_for = waits_for;
                if waits_for.is_some() {
                    (left, without_link) = (true, true);
                    continue;
                }
                let line = settings.queue(job.row.queue);
                let in_line = in_line.entry(line.id).or_default();
                let is_full = line.max_active > 0 && *in_line >= line.max_active as usize;
                let may = job.forced || job.row.asks || clock.is_open(line.id, settings) && !is_full;
                if !held && (job.at_once || may && active < settings.max_active as usize) {
                    let started = usize::from(self.start(job, settings));
                    active += started;
                    *in_line += started;
                    noticed = true;
                } else {
                    left |= may;
                }
            }
            let retrying = jobs.values().any(|j| j.may_start() && j.retry_at.is_some());
            let busy = active > 0 || to_move || left || retrying || state.moving.is_some();
            noticed |= self.look_at_end(&mut state, busy);
            let Inner { jobs, .. } = &mut *state;
            if noticed || active != before {
                self.noticed.notify_all();
            }
            let nap = if active > 0 {
                Duration::from_millis(200)
            } else if sharing > 0 {
                Duration::from_secs(1)
            } else {
                // Those that are due already wait for something else.
                let due = jobs.values().filter(|j| j.may_start()).filter_map(|j| j.retry_at);
                let due = due.filter(|at| *at > now).min();
                due.map_or(Duration::from_secs(3600), |at| {
                    at.saturating_duration_since(now) + Duration::from_millis(10)
                })
            };
            let nap = match state.ending {
                Some((_, at)) => nap.min(at.saturating_duration_since(now) + Duration::from_millis(10)),
                None if !state.settings.schedule.is_empty() => nap.min(Duration::from_secs(15)),
                None => nap,
            };
            let nap = if without_link { nap.min(LOOK_FOR_LINK) } else { nap };
            state = self.changed.wait_timeout(state, nap).unwrap().0;
        }
        self.save_traffic(&mut state);
        let running: Vec<Work> = state.jobs.values().filter_map(|j| j.download.clone()).collect();
        drop(state);
        running.iter().for_each(Work::pause);
        running.iter().for_each(|d| drop(d.wait()));
        let mut state = self.lock();
        for job in state.jobs.values_mut() {
            if let Some(torrent) = job.download.as_ref().and_then(Work::torrent).cloned() {
                torrent.stop();
                self.note_given(job, torrent.status().given);
            }
        }
        self.torrents.stop();
    }

    fn look_after(&self, job: &mut Job, settings: &Settings) -> bool {
        if job.row.want != Want::Done || job.active || job.row.to.is_some() {
            return false;
        }
        if job.download.is_none() {
            if let Err(e) = self.make_download(job) {
                self.log.write(format!("download {}: seeding failed: {e}", job.row.id));
            }
            let torrent = job.download.as_ref().and_then(Work::torrent);
            torrent.inspect(|t| t.share(share(settings, job.row.sharing)));
        }
        let status = job.download.as_ref().and_then(Work::torrent).map(|t| t.status());
        if let Some(s) = &status
            && job.noted.elapsed() > NOTE_EVERY
        {
            self.note_given(job, s.given);
        }
        if status.as_ref().is_some_and(|s| s.sharing) {
            return true;
        }
        self.end_sharing(job, Sharing::default());
        self.changed.notify_all();
        self.noticed.notify_all();
        self.log.write(format!("download {}: seeding stopped", job.row.id));
        false
    }

    /// Seeding goes on when the downloads no longer wait.
    fn interrupt_sharing(&self, job: &mut Job) {
        if job.row.want == Want::Done && !job.active && job.row.to.is_none() {
            self.stop_torrent(job);
            job.download = None;
        }
    }

    fn stop_torrent(&self, job: &mut Job) {
        if let Some(torrent) = job.download.as_ref().and_then(Work::torrent).cloned() {
            torrent.stop();
            self.note_given(job, torrent.status().given);
        }
    }

    fn end_sharing(&self, job: &mut Job, then: Sharing) {
        self.stop_torrent(job);
        if job.row.want == Want::Done {
            job.download = None;
        }
        job.row.sharing = then;
        if let Err(e) = self.store.share(job.row.id, then) {
            self.log.write(format!("{}: {e}", job.row.id));
        }
    }

    fn note_given(&self, job: &mut Job, given: u64) {
        job.noted = Instant::now();
        if given != job.row.given && self.store.gave(job.row.id, given).is_ok() {
            job.row.given = given;
        }
    }

    /// Switches the computer off when everything is completed. Returns whether clients have to know something new.
    fn look_at_end(&self, state: &mut Inner, busy: bool) -> bool {
        if state.counted.is_due() || !busy {
            self.save_traffic(state);
        }
        state.worked |= busy;
        let of_one = state.jobs.values_mut().find(|j| {
            j.row.want == Want::Done
                && !j.active
                && !j.is_to_move()
                && j.row.error.is_none()
                && j.row.then.is_for_computer()
        });
        let mut what = Then::Nothing;
        if let Some(job) = of_one {
            what = std::mem::take(&mut job.row.then);
            if let Err(e) = self.store.assign(job.row.id, job.row.queue, Then::Nothing) {
                self.log.write(format!("{}: {e}", job.row.id));
            }
        } else if !busy && state.worked {
            state.worked = false;
            what = state.settings.when_done;
        }
        if what != Then::Nothing && state.ending.is_none() {
            let at = now() + NOTICE.as_secs() as i64;
            state.ending = Some((Ending { what, at }, Instant::now() + NOTICE));
            self.log.write(format!("computer: {what:?} in {} s", NOTICE.as_secs()));
            self.news.lock().unwrap().note();
            return true;
        }
        if let Some((ending, _)) = state.ending.filter(|(_, at)| *at <= Instant::now()) {
            self.forget_ending(state);
            let done =
                plan::switch_off(ending.what).unwrap_or_else(|e| format!("computer: {:?} failed: {e}", ending.what));
            self.log.write(done);
            return true;
        }
        false
    }

    fn forget_ending(&self, state: &mut Inner) {
        state.ending = None;
        if state.settings.when_done != Then::Nothing {
            state.settings.when_done = Then::Nothing;
            if let Err(e) = self.store.save_settings(&state.settings) {
                self.log.write(format!("settings: {e}"));
            }
        }
        self.news.lock().unwrap().note();
    }

    pub fn stay(&self) -> Answer<()> {
        let mut state = self.lock();
        if state.ending.is_some() {
            self.forget_ending(&mut state);
            self.log.write("computer: stays on");
            drop(state);
            self.poke();
        }
        Ok(())
    }

    fn save_traffic(&self, state: &mut Inner) {
        let counted = state.counted.take();
        if !counted.is_empty()
            && let Err(e) = self.store.count_traffic(&counted)
        {
            self.log.write(format!("statistics: {e}"));
        }
    }

    pub fn traffic(&self, since: i32) -> Answer<Vec<Traffic>> {
        self.save_traffic(&mut self.lock());
        self.store.traffic(since).map_err(internal)
    }

    pub fn speeds(&self, id: i64) -> Answer<Speeds> {
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        Ok(job.pulse.show())
    }

    pub fn assign(&self, ids: &[i64], queue: Option<u32>, then: Option<Then>) -> Answer<()> {
        let mut state = self.lock();
        if let Some(id) = ids.iter().find(|id| !state.jobs.contains_key(id)) {
            return Err(missing(*id));
        }
        if queue.is_some_and(|q| q != ipc::plan::MAIN && state.settings.queue(q).id != q) {
            return Err(invalid("this queue does not exist"));
        }
        for id in ids {
            let Some(job) = state.jobs.get_mut(id) else { continue };
            let (queue, then) = (queue.unwrap_or(job.row.queue), then.unwrap_or(job.row.then));
            self.store.assign(*id, queue, then).map_err(internal)?;
            job.forced &= queue == job.row.queue;
            (job.row.queue, job.row.then) = (queue, then);
        }
        self.poke();
        Ok(())
    }

    pub fn links(&self, page: Page) -> Answer<Vec<ipc::Link>> {
        const LARGEST: usize = 16 << 20;
        let host = check_page(&page)?;
        if let Some(links) = self.looker.links(&page.url) {
            return Ok(links);
        }
        let page = self.looker.completed(page);
        let source = qldm_engine::Source {
            url: page.url,
            referer: page.referer,
            cookie: page.cookie,
            user_agent: page.user_agent,
            ..Default::default()
        };
        let read = qldm_engine::fetch_small(source, LARGEST);
        let (address, bytes) = read.map_err(|e| Problem::new(Code::Failed, e.why))?;
        let address = url::Url::parse(&address).map_err(|e| invalid(e.to_string()))?;
        let links = crate::links::find(&String::from_utf8_lossy(&bytes), &address);
        self.log.write(format!("{} links on a page of {host}", links.len()));
        Ok(links)
    }

    fn divide(&self, jobs: &BTreeMap<i64, Job>, limit: u32, upload_limit: u32) {
        let active = |torrents: bool| jobs.values().any(|j| j.active && j.row.torrent.is_some() == torrents);
        let rate = match active(true) && active(false) {
            true => limit.div_ceil(2),
            false => limit,
        };
        self.bandwidth.set(rate);
        self.torrents.set_limits(rate, upload_limit);
    }

    /// Moves finished files, separately from downloading because copying can take long.
    fn move_files(&self) {
        let mut state = self.lock();
        while !state.stopping {
            if let Some(id) = state.jobs.values().find(|j| j.carry && !j.active).map(|j| j.row.id) {
                state = self.carry(state, id);
                continue;
            }
            let Some(row) = state.jobs.values().find(|j| j.is_to_move()).map(|j| j.row.clone()) else {
                state = self.changed.wait(state).unwrap();
                continue;
            };
            state.moving = Some(row.id);
            self.cut.store(0, SeqCst);
            if let Some(job) = state.jobs.get_mut(&row.id).filter(|j| j.row.torrent.is_some()) {
                self.end_sharing(job, row.sharing);
            }
            drop(state);
            let after = self.relocate(&row);
            state = self.lock();
            state.moving = None;
            if let Some(job) = state.jobs.get_mut(&row.id) {
                match after {
                    Ok(Some(row)) => job.row = row,
                    other => {
                        job.row.to = None;
                        self.log
                            .write(format!("download {}: moving failed: {:?}", row.id, other.err()));
                    }
                }
            }
            self.poke();
        }
    }

    /// Moves an unfinished download to the drive selected for it.
    fn carry<'a>(&'a self, mut state: MutexGuard<'a, Inner>, id: i64) -> MutexGuard<'a, Inner> {
        let settings = state.settings.clone();
        state.moving = Some(id);
        if let Some(job) = state.jobs.get_mut(&id) {
            job.download = None;
        }
        drop(state);
        let carried = (|| -> io::Result<Option<(Row, PathBuf)>> {
            let Some(row) = self.store.get(id)? else {
                return Ok(None);
            };
            let Some(old) = row.work.clone().filter(|_| row.want != Want::Done) else {
                return Ok(None);
            };
            let new = folders::make(&settings, &self.data_dir, &row)?;
            let done = match &row.file {
                Some(file) if qldm_engine::state_of(file).exists() => qldm_engine::carry(file, &new),
                Some(file) => Ok(new.join(file.file_name().unwrap_or_default())),
                None => return self.store.works_in(id, &new, None).map(|()| Some((row, old))),
            };
            let done = done.and_then(|file| {
                faults::at("carried");
                self.store.works_in(id, &new, Some(&file))
            });
            if let Err(e) = done {
                folders::remove(&new);
                return Err(e);
            }
            Ok(Some((row, old)))
        })();
        match carried {
            Ok(Some((_, old))) => folders::remove(&old),
            Ok(None) => {}
            Err(e) => self.log.write(format!(
                "download {id}: temporary file not moved to the destination drive: {e}"
            )),
        }
        let row = self.store.get(id);
        let mut state = self.lock();
        state.moving = None;
        if let Some(job) = state.jobs.get_mut(&id) {
            job.carry = false;
            if let Ok(Some(row)) = row {
                (job.row.work, job.row.file) = (row.work, row.file);
            }
        }
        self.poke();
        state
    }

    /// Deletes canceled downloads after the undo period, and expired unfinished files.
    fn clean_up(&self) {
        let (settings, known) = {
            let state = self.lock();
            (state.settings.clone(), known_folders(&state))
        };
        for left in folders::leftovers(&settings, &self.data_dir, &known) {
            let age = now() - left.since;
            if settings.keep_leftovers > 0 && age > i64::from(settings.keep_leftovers) * 86400 {
                folders::remove(&left.folder);
                self.log.write("deleted leftover files");
            }
        }
        let mut state = self.lock();
        while !state.stopping {
            let dropped = state.jobs.values().filter_map(|j| Some((j.row.dropped_at?, j.row.id)));
            let Some((since, id)) = dropped.min() else {
                state = self.changed.wait(state).unwrap();
                continue;
            };
            let left = since + UNDO_FOR - now();
            if left > 0 {
                let nap = Duration::from_secs(left as u64);
                state = self.changed.wait_timeout(state, nap).unwrap().0;
                continue;
            }
            drop(state);
            if let Err(e) = self.remove(&[id], false) {
                self.log.write(format!("{id}: {e}"));
                std::thread::sleep(Duration::from_secs(1));
            }
            state = self.lock();
        }
    }

    fn relocate(&self, row: &Row) -> io::Result<Option<Row>> {
        let (Some(file), Some(to)) = (&row.file, &row.to) else {
            return Ok(None);
        };
        let there = row.moving_to.as_ref().and_then(|t| moving::arrived(file, t, row.size));
        let moved = there.map_or_else(
            || moving::relocate(file, to, &|target| self.store.moving(row.id, target), &self.cut),
            Ok,
        );
        match moved {
            Ok(moved) => {
                if let Some(work) = &row.work {
                    if let Err(e) = folders::take_permissions_of_folder(&moved.file) {
                        self.log
                            .write(format!("download {}: setting file permissions failed: {e}", row.id));
                    }
                    self.store.moved(row, &moved.file, moved.note)?;
                    faults::at("delivered");
                    folders::remove(work);
                } else {
                    self.store.moved(row, &moved.file, moved.note)?;
                }
                let dir = moved.file.parent().map(|d| d.display().to_string());
                self.happened(row.id, Happened::Finished, dir.as_deref());
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            Err(e) if row.work.is_some() => {
                let why = format!("The download completed, but the file could not be moved to its folder: {e}");
                self.store.stuck(row.id, Some(&why))?;
                self.happened(row.id, Happened::Failed, Some(&why));
            }
            Err(e) => {
                let note = format!("The file could not be moved or renamed: {e}");
                self.store.moved(row, file, Some(&note))?;
            }
        }
        self.store.get(row.id)
    }

    fn stop_moving<'a>(&'a self, mut state: MutexGuard<'a, Inner>, id: i64) -> MutexGuard<'a, Inner> {
        while state.moving == Some(id) {
            self.cut.store(1, SeqCst);
            state = self.changed.wait(state).unwrap();
        }
        state
    }

    pub fn note_end(&self) {
        qldm_ipc::note_end(&self.data_dir, true);
    }

    pub fn stop(&self) {
        self.lock().stopping = true;
        self.cut.store(1, SeqCst);
        self.poke();
    }

    fn make_folder(&self, job: &mut Job, settings: &Settings) -> io::Result<()> {
        match &job.row.work {
            None if job.row.torrent.is_some() => Ok(()),
            Some(folder) => folders::keep(folder, &self.data_dir, &job.row),
            None if job.row.file.is_some() => Ok(()),
            None => {
                let folder = folders::make(settings, &self.data_dir, &job.row)?;
                self.store.works_in(job.row.id, &folder, None)?;
                job.row.work = Some(folder);
                job.download = None;
                Ok(())
            }
        }
    }

    fn start(&self, job: &mut Job, settings: &Settings) -> bool {
        job.retry_at = None;
        job.at_once = false;
        if job.row.torrent.is_some() && job.row.file.is_none() && !job.row.asks && job.row.to.is_some() {
            let settled = self.store.settle(job.row.id).and_then(|()| self.store.get(job.row.id));
            if let Ok(Some(row)) = settled {
                (job.row.dir, job.row.name, job.row.to) = (row.dir, row.name, row.to);
            }
        }
        let goal = job.row.goal().to_path_buf();
        let made = match job.row.asks {
            true => Ok(()),
            false => std::fs::create_dir_all(&goal).map_err(|e| io::Error::other(format!("{}: {e}", goal.display()))),
        };
        let made = made
            .and_then(|()| self.make_folder(job, settings))
            .and_then(|()| self.make_download(job));
        if let Err(e) = made {
            self.fail(job, &e.to_string());
            return false;
        }
        if let Some(d) = &job.download {
            job.counted = d.status().done;
            d.resume();
        }
        job.pulse.begin();
        job.active = true;
        self.happened(job.row.id, Happened::Started, Some(&host_of(&job.row.url)));
        self.log.write(format!(
            "download {}: started, host {}",
            job.row.id,
            host_of(&job.row.url)
        ));
        true
    }

    /// Processes the state of an active download: completion, failure, retry or pause.
    /// Writes larger changes of the devices that help into the log, without their names.
    fn note_helpers(&self, job: &mut Job, helpers: Vec<qldm_engine::Help>) {
        for h in helpers.into_iter().filter(|h| !h.is_gone) {
            let now = (standing(h.standing), h.connections, h.trouble);
            let before = job.helpers.get(&h.id);
            let is_news = before.is_none_or(|(standing, connections, trouble)| {
                let (less, more) = (now.1.min(*connections), now.1.max(*connections));
                *standing != now.0 || *trouble != now.2 || more > less * 2 + 1
            });
            if !is_news {
                continue;
            }
            let (id, number) = (job.row.id, self.partners().with_peer(&h.id).unwrap_or_default());
            let state = match &now.0 {
                ipc::Standing::New => "is checked",
                ipc::Standing::Good if h.no_gain => "helps without gain",
                ipc::Standing::Good => "helps",
                ipc::Standing::Bad(_) => "does not help",
            };
            let trouble = now
                .2
                .as_ref()
                .map(|t| format!(", last problem: {t}"))
                .unwrap_or_default();
            let (connections, done) = (now.1, h.done);
            self.log.write(format!(
                "download {id}: device {number} {state}, {connections} connections, {done} bytes{trouble}"
            ));
            job.helpers.insert(h.id, now);
        }
    }

    fn look_at(&self, job: &mut Job, d: &Work, status: Status, settings: &Settings, is_open: bool) {
        if !matches!(status.phase, Phase::Starting | Phase::Running)
            && let Some(server) = status.server.as_ref().map(server_of)
            && job.row.server.as_ref() != Some(&server)
            && self.store.served(job.row.id, &server).is_ok()
        {
            job.row.server = Some(server);
        }
        match status.phase {
            Phase::Starting | Phase::Running => {
                if let (true, Work::File(file)) = (job.open.is_some(), d) {
                    self.note_helpers(job, file.status().helpers);
                }
                if job.row.asks && !job.held && d.target().is_some() {
                    job.held = settings.fetch_while_asking == 0
                        || (status.resumable && status.done >= settings.fetch_while_asking);
                }
                if job.row.want != Want::Queued
                    || !is_open
                    || job.carry
                    || job.row.dropped_at.is_some()
                    || (job.row.asks && job.held)
                {
                    d.pause();
                }
            }
            Phase::Paused | Phase::Cancelled => {
                job.active = false;
                if let Some(torrent) = d.torrent() {
                    let info = torrent.info();
                    job.plays = info.as_ref().is_some_and(|i| plays(i, &job.row));
                    job.folder = info.is_some_and(|i| !i.single);
                    self.note_given(job, torrent.status().given);
                    job.held |= job.row.asks && torrent.info().is_some();
                }
                if job.row.want == Want::Paused {
                    self.happened(job.row.id, Happened::Paused, None);
                }
            }
            Phase::Done(file) => {
                let told = self
                    .store
                    .finished(job.row.id, &file, status.done)
                    .and_then(|()| {
                        let (content_type, note) = (status.content_type.as_deref(), status.note.as_deref());
                        self.store.describe(job.row.id, content_type, note)
                    })
                    .and_then(|()| self.store.get(job.row.id));
                match told {
                    Ok(row) => {
                        job.active = false;
                        let mut sharing = Sharing::default();
                        if let Some(torrent) = d.torrent() {
                            self.note_given(job, torrent.status().given);
                            sharing.on = settings.share;
                            let _ = self.store.share(job.row.id, sharing);
                        } else {
                            job.download = None;
                        }
                        job.open = None;
                        self.log
                            .write(format!("download {}: completed, {} bytes", job.row.id, status.done));
                        let what = match job.row.work {
                            Some(_) => Happened::Fetched,
                            None => Happened::Finished,
                        };
                        self.happened(job.row.id, what, None);
                        if let Some(row) = row {
                            let given = job.row.given;
                            job.row = Row { given, sharing, ..row };
                            self.tidy_up(&mut job.row);
                        }
                    }
                    Err(e) => self.log.write(format!("{}: {e}", job.row.id)),
                }
            }
            Phase::Failed(why) => {
                job.active = false;
                if job.row.want == Want::Queued && d.torrent().is_some() && !self.torrents.is_connected() {
                    self.log.write(format!("download {}: waiting ({why})", job.row.id));
                    return;
                }
                if status.done > job.done_at_failure {
                    job.failures = 0;
                }
                job.done_at_failure = status.done;
                job.failures += 1;
                if job.row.want != Want::Queued {
                    return;
                }
                if status.may_pass && job.failures <= settings.retries {
                    let wait = Duration::from_secs(u64::from(settings.retry_wait) << (job.failures - 1).min(6));
                    self.log.write(format!(
                        "download {}: failed ({why}), retry in {} s",
                        job.row.id,
                        wait.as_secs()
                    ));
                    self.happened(job.row.id, Happened::Interrupted, Some(&why));
                    job.row.error = Some(why);
                    job.retry_at = Some(Instant::now() + wait);
                    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                    job.retry_time = (since.unwrap_or_default() + wait).as_secs() as i64;
                } else {
                    self.fail(job, &why);
                }
            }
        }
    }

    fn tidy_up(&self, row: &mut Row) {
        if let (Want::Done, Some(target), Some(file)) = (row.want, &row.untidy, &row.file) {
            match row.video {
                Some(_) => qldm_video::tidy_up(target, &row.url, file),
                None if row.torrent.is_some() => {}
                None => qldm_engine::tidy_up(target, &row.url, file),
            }
            if self.store.tidied(row.id).is_ok() {
                row.untidy = None;
            }
        }
    }

    fn fail(&self, job: &mut Job, why: &str) {
        self.log.write(format!("download {}: failed: {why}", job.row.id));
        job.row.want = Want::Failed;
        job.row.error = Some(why.to_string());
        self.happened(job.row.id, Happened::Failed, Some(why));
        if let Err(e) = self.store.want(job.row.id, Want::Failed, Some(why)) {
            self.log.write(format!("{}: {e}", job.row.id));
        }
    }

    /// Uses what the browser has sent for the page of a link.
    fn sign_in_like(&self, new: &mut NewDownload, url: &url::Url) {
        let page = new.referer.as_deref().and_then(|r| url::Url::parse(r).ok());
        let from_browser = new.cookie.is_some() || new.user_agent.is_some();
        let Some(page) = page.filter(|_| !from_browser) else {
            return;
        };
        let known = self.looker.completed(Page {
            url: page.to_string(),
            ..Default::default()
        });
        if known.user_agent.is_none() {
            return;
        }
        new.user_agent = known.user_agent;
        if page.origin() == url.origin() {
            new.cookie = known.cookie;
        } else {
            // As browsers do for other sites
            new.referer = Some(format!("{}/", page.origin().ascii_serialization()));
        }
    }

    pub fn add(&self, mut new: NewDownload) -> Answer<ipc::Download> {
        if is_magnet(&new.url) {
            return self.add_torrent(new);
        }
        new.torrent = None;
        let mut url = check_address(&new.url)?;
        new.url = new.url.trim().to_string();
        if url.scheme() == "ftp" && !url.username().is_empty() {
            // The password belongs in the encrypted part of the list.
            let (user, password) = (decoded(url.username()), decoded(url.password().unwrap_or_default()));
            new.authorization = Some(ipc::basic(&user, &password));
            let _ = url.set_password(None);
            let _ = url.set_username("");
            new.url = url.to_string();
        }
        check_mirrors(&new.mirrors)?;
        let headers = [
            &new.referer,
            &new.user_agent,
            &new.cookie,
            &new.authorization,
            &new.fallback_url,
            &new.name,
        ];
        check_fields(headers.into_iter().flatten().chain([&new.url]))?;
        if let Some(id) = new.like.take() {
            let page = self.page_of(id)?;
            if page.url != new.url {
                return Err(invalid("the other download has a different link"));
            }
            (new.referer, new.user_agent, new.cookie) = (page.referer, page.user_agent, page.cookie);
        }
        if let Some(wish) = &new.video {
            check_wish(wish)?;
            let page = self.looker.completed(Page {
                url: new.url.clone(),
                referer: new.referer.take(),
                user_agent: new.user_agent.take(),
                cookie: new.cookie.take(),
                ..Default::default()
            });
            (new.referer, new.user_agent, new.cookie) = (page.referer, page.user_agent, page.cookie);
        } else {
            new.list = None;
            self.sign_in_like(&mut new, &url);
        }
        if let Some(list) = &new.list {
            check_fields([&list.url, &list.title].into_iter())?;
        }
        if new
            .sha256
            .as_ref()
            .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid("a SHA-256 checksum must have 64 hexadecimal characters"));
        }
        if new.connections > 32 {
            return Err(invalid("connections must be 0 to 32"));
        }
        let mut state = self.lock();
        let host = url.host_str().unwrap_or_default();
        let rules = state.settings.sites.iter().filter(|s| s.covers(host));
        if let Some(rule) = rules.max_by_key(|s| s.site.len()) {
            new.queue = new.queue.or(rule.queue);
            new.user_agent = rule.user_agent.clone().or(new.user_agent);
            if new.connections == 0 {
                new.connections = rule.connections;
            }
            if new.rate_limit == 0 {
                new.rate_limit = rule.rate_limit;
            }
            if new.dir.is_none() && new.category.is_none() {
                new.dir = rule.dir.clone();
            }
        }
        let asks = new.ask && new.video.is_none() && self.has_to_ask(&mut new, &url, &state.settings);
        let mut dir = folder(&mut new, Some(&url), &state.settings)?;
        if let Some(list) = new.list.as_ref().filter(|l| l.folder) {
            dir.push(list_folder(list));
            dir.extend(list.season.map(InList::season_folder));
        }
        let row = self.store.add(&new, &dir, asks).map_err(internal)?;
        faults::at("added");
        self.happened(row.id, Happened::Added, Some(&row.site()));
        self.log.write(format!(
            "download {}: added, host {}",
            row.id,
            url.host_str().unwrap_or_default()
        ));
        Ok(self.enter(&mut state, row, new.at_once))
    }

    fn enter(&self, state: &mut Inner, row: Row, at_once: bool) -> ipc::Download {
        let mut job = Job::new(row);
        job.at_once = at_once || job.row.asks;
        job.forced = at_once;
        let shown = show(&job);
        state.jobs.insert(job.row.id, job);
        self.poke();
        shown
    }

    fn add_torrent(&self, new: NewDownload) -> Answer<ipc::Download> {
        check_fields(new.name.iter().chain([&new.url]))?;
        let magnet = Magnet::read(&new.url).map_err(invalid)?;
        let mut new = NewDownload {
            url: new.url.trim().to_string(),
            dir: new.dir,
            name: new.name.filter(|n| !n.trim().is_empty()),
            category: new.category,
            rate_limit: new.rate_limit,
            priority: new.priority,
            paused: new.paused,
            at_once: new.at_once,
            ask: new.ask,
            torrent: Some(new.torrent.unwrap_or_default()),
            queue: new.queue,
            then: new.then,
            ..Default::default()
        };
        let mut state = self.lock();
        if let Some(there) = state
            .jobs
            .values()
            .find(|j| hash_of(&j.row).as_ref() == Some(&magnet.hash))
        {
            if there.row.dropped_at.is_none() {
                return Err(invalid("this torrent is already in the list"));
            }
            let id = there.row.id;
            drop(state);
            self.undo(id)?;
            return self.get(id);
        }
        let asks = new.ask && state.settings.ask != Ask::Never;
        let dir = match (&new.dir, &new.category) {
            (None, None) => self.store.places().ok().and_then(|p| {
                let of_torrents = p.into_iter().find(|(s, e, _)| s.is_empty() && e == TORRENT);
                of_torrents.map(|(_, _, dir)| dir).filter(|d| d.is_dir())
            }),
            _ => None,
        };
        new.dir = new.dir.or(dir);
        let dir = folder(&mut new, None, &state.settings)?;
        let row = self.store.add(&new, &dir, asks).map_err(internal)?;
        faults::at("added");
        self.happened(row.id, Happened::Added, None);
        self.log.write(format!("download {}: torrent added", row.id));
        Ok(self.enter(&mut state, row, new.at_once))
    }

    pub fn read_torrent(&self, file: &Path) -> Answer<Contents> {
        let failed = |e: io::Error| Problem::new(Code::Failed, e.to_string());
        let size = std::fs::metadata(file).map_err(failed)?.len();
        if size > qldm_torrent::LARGEST as u64 {
            return Err(invalid("the torrent file is too large"));
        }
        self.learn_torrent(&std::fs::read(file).map_err(failed)?)
    }

    /// Keeps the information of a torrent file for when its link is added.
    pub(crate) fn learn_torrent(&self, bytes: &[u8]) -> Answer<Contents> {
        let info = self.torrents.remember(bytes);
        let info = info.map_err(|e| Problem::new(Code::Failed, e.to_string()))?;
        Ok(contents(&info, &[], None))
    }

    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) fn log(&self) -> &Log {
        &self.log
    }

    pub fn swarm(&self, id: i64) -> Answer<Swarm> {
        const MOST: usize = 100;
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        hash_of(&job.row).ok_or_else(|| invalid("not a torrent"))?;
        let torrent = job.download.as_ref().and_then(Work::torrent).cloned();
        drop(state);
        let Some(swarm) = torrent.map(|t| t.swarm()) else {
            return Ok(Swarm::default());
        };
        let peer = |p: qldm_torrent::Peer| torrent::Peer {
            address: p.address,
            client: p.client,
            received: p.received,
            sent: p.sent,
            down: p.down,
            up: p.up,
        };
        let tracker = |t: qldm_torrent::Tracker| {
            let count = t.answer.as_ref().and_then(|a| a.as_ref().ok());
            torrent::Tracker {
                seeders: count.map(|c| c.seeders),
                leechers: count.map(|c| c.leechers),
                name: t.name,
                error: t.answer.and_then(Result::err),
            }
        };
        Ok(Swarm {
            found: swarm.found as u32,
            connected: swarm.peers.len() as u32,
            seeders: swarm.seeders as u32,
            peers: swarm.peers.into_iter().take(MOST).map(peer).collect(),
            trackers: swarm.trackers.into_iter().map(tracker).collect(),
        })
    }

    pub fn contents(&self, id: i64) -> Answer<Contents> {
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        let hash = hash_of(&job.row).ok_or_else(|| invalid("not a torrent"))?;
        let torrent = job.download.as_ref().and_then(Work::torrent).cloned();
        let row = job.row.clone();
        drop(state);
        let info = self
            .torrents
            .known(&hash)
            .ok_or_else(|| Problem::new(Code::Failed, "the file list of this torrent is not available yet"))?;
        let there = torrent
            .filter(|_| row.want != Want::Done)
            .map(|t| t.there())
            .unwrap_or_default();
        let mut contents = contents(&info, &there, row.torrent.and_then(|t| t.files).as_deref());
        if row.want == Want::Done {
            contents
                .files
                .iter_mut()
                .filter(|f| f.wanted)
                .for_each(|f| f.done = f.size);
        }
        Ok(contents)
    }

    pub fn share(&self, id: i64, on: bool) -> Answer<()> {
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        if job.row.torrent.is_none() || job.row.want != Want::Done {
            return Err(invalid("only a completed torrent can be seeded"));
        }
        let then = Sharing {
            on,
            always: on,
            paused: false,
        };
        self.end_sharing(job, then);
        drop(state);
        self.poke();
        Ok(())
    }

    /// The address of a download with its sign-in data
    fn page_of(&self, id: i64) -> Answer<Page> {
        let row = self.lock().jobs.get(&id).ok_or_else(|| missing(id))?.row.clone();
        let secrets = self.store.secrets(id).map_err(internal)?;
        Ok(Page {
            url: row.url,
            referer: row.referer,
            user_agent: row.user_agent,
            cookie: secrets.cookie,
            ..Default::default()
        })
    }

    /// The files in the ZIP archive of a download
    pub fn archive(&self, id: i64) -> Answer<Vec<ipc::archive::Member>> {
        let page = self.page_of(id)?;
        let source = qldm_engine::Source {
            url: page.url,
            referer: page.referer,
            user_agent: page.user_agent,
            cookie: page.cookie,
            ..Default::default()
        };
        qldm_video::zip::list(source).map_err(|e| Problem::new(Code::Failed, e.why))
    }

    pub fn list(&self, offset: usize, limit: usize) -> (usize, Vec<ipc::Download>) {
        let state = self.lock();
        let mut jobs: Vec<&Job> = state.jobs.values().filter(|j| j.row.dropped_at.is_none()).collect();
        jobs.sort_by_key(|j| (j.row.want == Want::Done, -j.row.priority, j.row.position));
        let page = jobs
            .iter()
            .skip(offset)
            .take(limit.min(ipc::MOST_LISTED))
            .map(|j| show(j))
            .collect();
        (jobs.len(), page)
    }

    pub fn get(&self, id: i64) -> Answer<ipc::Download> {
        self.lock().jobs.get(&id).map(show).ok_or_else(|| missing(id))
    }

    /// Waits for changes after revision `since`, up to `wait`.
    pub fn changes(&self, since: u64, wait: Duration, progress: bool) -> ipc::Changes {
        let until = Instant::now() + wait;
        let mut state = self.lock();
        loop {
            let shown = visible(&state);
            let status = self.summary(&shown, &state);
            let (found, last) = {
                let mut news = self.news.lock().unwrap();
                news.update(shown);
                (news.after(since, progress), news.last())
            };
            let left = until.saturating_duration_since(Instant::now());
            if found.is_some() || state.stopping || left.is_zero() {
                return ipc::Changes {
                    status: Some(status),
                    stopping: state.stopping,
                    ..found.unwrap_or(ipc::Changes {
                        revision: if progress { last } else { since },
                        all: false,
                        more: false,
                        items: Vec::new(),
                        removed: Vec::new(),
                        status: None,
                        stopping: false,
                    })
                };
            }
            let busy = status.running > 0 || state.jobs.values().any(|j| j.row.sharing.is_active());
            let nap = if progress && busy {
                left.min(Duration::from_millis(250))
            } else {
                left
            };
            state = self.noticed.wait_timeout(state, nap).unwrap().0;
        }
    }

    pub fn pieces(&self, id: i64) -> Answer<Vec<ipc::Piece>> {
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        let segments = job.download.as_ref().map(|d| d.status().segments);
        let piece = |s: qldm_engine::Segment| ipc::Piece {
            start: s.start,
            end: s.end,
            done: s.done,
            active: s.active,
            speed: s.speed,
            server: s.server,
            waiting: s.waiting,
            helper: s.helper,
        };
        Ok(segments.unwrap_or_default().into_iter().map(piece).collect())
    }

    /// Lets all downloads wait in the queue until this is called with `false`, for example for an unmetered network.
    pub fn hold(&self, on: bool) {
        if self.held.swap(on, SeqCst) != on {
            self.poke();
        }
    }

    /// Whether nothing may use the network
    pub fn is_held(&self) -> bool {
        self.held.load(SeqCst)
    }

    pub fn status(&self) -> ipc::Status {
        let state = self.lock();
        self.summary(&visible(&state), &state)
    }

    fn summary(&self, all: &[ipc::Download], state: &Inner) -> ipc::Status {
        let shown: Vec<_> = all
            .iter()
            .filter(|d| matches!(d.state, State::Running | State::Queued))
            .collect();
        let running = shown.iter().filter(|d| d.state == State::Running).count();
        ipc::Status {
            daemon: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            running,
            queued: shown.len() - running,
            speed: shown.iter().map(|d| d.speed).sum(),
            data_dir: self.data_dir.clone(),
            release: Box::new(self.updates.show()),
            ending: state.ending.map(|(e, _)| e),
            remote_error: self.web.remote_error(),
            visitor: self.web.visitor().map(Box::new),
            invited: self.partners().call().map(Box::new),
        }
    }

    pub fn pause(&self, which: &Which) -> Answer<()> {
        self.want(which, Want::Paused, |w| w == Want::Queued)
    }

    pub fn resume(&self, which: &Which) -> Answer<()> {
        let failed_too = matches!(which, Which::Ids(_));
        self.want(which, Want::Queued, |w| {
            w == Want::Paused || (failed_too && w == Want::Failed) || w == Want::Queued
        })
    }

    fn want(&self, which: &Which, want: Want, applies: impl Fn(Want) -> bool) -> Answer<()> {
        let mut state = self.lock();
        let ids = match which {
            Which::All => state.jobs.keys().copied().collect(),
            Which::Ids(ids) => ids.clone(),
        };
        if let Some(id) = ids.iter().find(|id| !state.jobs.contains_key(id)) {
            return Err(missing(*id));
        }
        for id in ids {
            let Some(job) = state.jobs.get_mut(&id) else { continue };
            if want == Want::Queued && job.row.want == Want::Done && job.row.work.is_some() && job.row.error.is_some() {
                self.store.stuck(id, None).map_err(internal)?;
                job.row.error = None;
            }
            if job.row.want == Want::Done && job.row.sharing.on {
                let paused = want == Want::Paused;
                if job.row.sharing.paused != paused {
                    let then = Sharing {
                        paused,
                        ..job.row.sharing
                    };
                    self.end_sharing(job, then);
                }
                continue;
            }
            if !applies(job.row.want) || job.row.asks {
                continue;
            }
            job.failures = 0;
            job.retry_at = None;
            job.forced = want == Want::Queued && matches!(which, Which::Ids(_));
            if job.row.want != want {
                self.store.want(id, want, None).map_err(internal)?;
                job.row.want = want;
                job.row.error = None;
            }
        }
        self.poke();
        Ok(())
    }

    pub fn remove(&self, ids: &[i64], delete_file: bool) -> Answer<()> {
        let mut going: Vec<Job> = Vec::new();
        let mut torrents: Vec<(String, Option<Work>)> = Vec::new();
        {
            let mut state = self.lock();
            if let Some(id) = ids.iter().find(|id| !state.jobs.contains_key(id)) {
                return Err(missing(*id));
            }
            while let Some(id) = state.moving.filter(|id| ids.contains(id)) {
                state = self.stop_moving(state, id);
            }
            for job in ids.iter().filter_map(|id| state.jobs.get(id)) {
                torrents.extend(hash_of(&job.row).map(|hash| (hash, job.download.clone())));
            }
            for row in self.store.remove(ids, delete_file).map_err(internal)? {
                if let Some(mut job) = state.jobs.remove(&row.id) {
                    if let Some(d) = &job.download {
                        d.cancel();
                    }
                    job.row = row;
                    going.push(job);
                }
            }
            for id in ids {
                state.jobs.remove(id);
            }
        }
        faults::at("removing");
        for job in &mut going {
            self.remove_files(job, delete_file);
        }
        for (hash, work) in torrents {
            if let Some(torrent) = work.as_ref().and_then(Work::torrent) {
                torrent.stop();
            }
            self.torrents.forget(&hash);
        }
        let gone: Vec<i64> = going.iter().map(|j| j.row.id).collect();
        self.store.delete(&gone).map_err(internal)?;
        match gone[..] {
            [] => {}
            [id] => self.log.write(format!("{id} removed")),
            _ => self.log.write(format!("removed {} downloads", gone.len())),
        }
        self.poke();
        Ok(())
    }

    fn remove_files(&self, job: &mut Job, finished_too: bool) {
        if let Some(folder) = job.row.work.clone() {
            if let Some(d) = job.download.take() {
                d.cancel();
                d.wait();
            }
            folders::remove(&folder);
            return;
        }
        if job.row.want == Want::Done && job.row.torrent.is_some() {
            if finished_too && (job.download.is_some() || self.make_download(job).is_ok()) {
                job.download.as_ref().and_then(Work::torrent).inspect(|t| t.delete());
            }
            return;
        }
        if job.row.want == Want::Done {
            if finished_too && let Some(file) = &job.row.file {
                let _ = std::fs::remove_file(file);
            }
            return;
        }
        if job.download.is_none() && job.row.file.is_some() {
            let _ = self.make_download(job);
        }
        if let Some(d) = &job.download {
            d.cancel();
            if let Phase::Done(file) = d.wait()
                && finished_too
            {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    pub fn clear_finished(&self) -> Answer<()> {
        let mut state = self.lock();
        self.store.clear_finished().map_err(internal)?;
        let left: Vec<i64> = self.store.all().map_err(internal)?.iter().map(|r| r.id).collect();
        let (stay, go): (BTreeMap<_, _>, _) = std::mem::take(&mut state.jobs)
            .into_iter()
            .partition(|(id, _)| left.binary_search(id).is_ok());
        state.jobs = stay;
        for hash in go.values().filter_map(|j| hash_of(&j.row)) {
            self.torrents.forget(&hash);
        }
        Ok(())
    }

    pub fn move_to(&self, id: i64, to: Place) -> Answer<()> {
        let mut state = self.lock();
        if !state.jobs.contains_key(&id) {
            return Err(missing(id));
        }
        if !self.store.move_to(id, to).map_err(internal)? {
            return Err(invalid("invalid queue position for this priority"));
        }
        for row in self.store.all().map_err(internal)? {
            if let Some(job) = state.jobs.get_mut(&row.id) {
                job.row.position = row.position;
            }
        }
        self.poke();
        Ok(())
    }

    /// Continues with a new URL. The engine verifies that the file is the same.
    pub fn readdress(&self, id: i64, mut to: ipc::Address) -> Answer<()> {
        to.url = to.url.trim().to_string();
        let url = check_address(&to.url)?;
        let fields = [&to.referer, &to.user_agent, &to.cookie, &to.authorization];
        check_fields(fields.into_iter().flatten().chain([&to.url]))?;
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        let row = self.store.get(id).map_err(internal)?.ok_or_else(|| missing(id))?;
        if row.video.is_some() {
            return Err(invalid("the address of a video is updated automatically"));
        }
        if row.torrent.is_some() {
            return Err(invalid("the address of a torrent cannot be changed"));
        }
        if matches!(row.want, Want::Done | Want::Removing) {
            return Err(invalid("this download is already completed"));
        }
        if job.active {
            return Err(invalid("pause the download first"));
        }
        let mut secrets = self.store.secrets(id).unwrap_or_default();
        if url::Url::parse(&row.url).map_or(true, |old| old.origin() != url.origin()) {
            secrets = Secrets::default();
        } else if to.referer.is_none() && to.user_agent.is_none() {
            (to.referer, to.user_agent) = (row.referer.clone(), row.user_agent.clone());
        }
        if to.cookie.is_some() {
            secrets.cookie = to.cookie.take();
        }
        if to.authorization.is_some() {
            secrets.authorization = to.authorization.take();
        }
        if let Some(file) = &row.file {
            qldm_engine::readdress(file, &row.url, &to.url).map_err(internal)?;
        }
        faults::at("readdressed");
        self.store.readdress(id, &to, &secrets).map_err(internal)?;
        if let Some(row) = self.store.get(id).map_err(internal)? {
            job.row = row;
        }
        (job.download, job.failures, job.retry_at, job.at_once) = (None, 0, None, true);
        self.happened(id, Happened::NewAddress, url.host_str());
        self.log.write(format!(
            "download {id}: link updated, host {}",
            url.host_str().unwrap_or_default()
        ));
        self.poke();
        Ok(())
    }

    pub fn change(&self, id: i64, priority: Option<i32>, rate_limit: Option<u32>) -> Answer<()> {
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        self.store.change(id, priority, rate_limit).map_err(internal)?;
        job.row.priority = priority.unwrap_or(job.row.priority);
        job.row.rate_limit = rate_limit.unwrap_or(job.row.rate_limit);
        if let Some(d) = &job.download {
            d.set_limit(job.row.rate_limit);
        }
        self.poke();
        Ok(())
    }

    /// The mirrors of a download, after replacing them with `urls`.
    pub fn mirrors(&self, id: i64, urls: Option<Vec<String>>) -> Answer<Vec<ipc::Mirror>> {
        if let Some(urls) = &urls {
            check_mirrors(urls)?;
        }
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        let is_file = job.row.video.is_none() && job.row.torrent.is_none();
        if let Some(urls) = urls {
            if !is_file || job.row.want == Want::Done {
                return Err(invalid("only unfinished files can have mirrors"));
            }
            self.store.mirror(id, &urls).map_err(internal)?;
            job.row.mirrors = urls;
            if let Some(Work::File(d)) = &job.download {
                d.set_mirrors(&job.row.mirrors);
            }
        }
        Ok(match &job.download {
            Some(Work::File(d)) => d
                .status()
                .mirrors
                .into_iter()
                .map(|m| ipc::Mirror {
                    url: m.url,
                    standing: standing(m.standing),
                    connections: m.connections as u32,
                })
                .collect(),
            _ => {
                let new = |url: &String| ipc::Mirror {
                    url: url.clone(),
                    standing: ipc::Standing::New,
                    connections: 0,
                };
                job.row.mirrors.iter().map(new).collect()
            }
        })
    }

    /// The devices that help with a download, after starting or ending the cooperative download.
    pub fn cooperate(&self, id: i64, on: Option<bool>) -> Answer<ipc::Cooperation> {
        let is_reachable = self.settings().remote;
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        let (row, download) = (&job.row, &job.download);
        match on {
            Some(true) if job.open.is_none() => {
                if row.video.is_some() || row.torrent.is_some() || row.want == Want::Done {
                    return Err(invalid("only unfinished files can be downloaded together"));
                }
                if !is_reachable {
                    return Err(invalid(
                        "other devices cannot connect; turn on the control from other devices",
                    ));
                }
                // Cookies and passwords stay on this device. Many files load without the cookies of the browser;
                // a device that receives another file does not help.
                let secrets = self.store.secrets(id).map_err(internal)?;
                if secrets.authorization.is_some() {
                    return Err(invalid("downloads with a user name and password cannot be shared"));
                }
                let Some(Work::File(d)) = download else {
                    return Err(invalid("the download has not started yet"));
                };
                let task = crate::crew::Task {
                    name: row.name.clone().unwrap_or_else(|| name_in(&row.url)),
                    url: row.url.clone(),
                    referer: row.referer.clone(),
                    user_agent: row.user_agent.clone(),
                    ..Default::default()
                };
                let own = d.clone();
                let open = self.web.crew.invite(task, move |helper| own.add_helper(helper));
                job.open = Some(open.map_err(internal)?);
            }
            Some(false) => {
                if let (Some(_), Some(Work::File(d))) = (job.open.take(), download) {
                    d.status().helpers.iter().for_each(|h| d.remove_helper(&h.id));
                }
            }
            _ => {}
        }
        let helpers = match &job.download {
            Some(Work::File(d)) => d.status().helpers,
            _ => Vec::new(),
        };
        let shown = |h: qldm_engine::Help| ipc::Helper {
            partner: self.partners().with_peer(&h.id),
            name: h.name,
            is_gone: h.is_gone,
            no_gain: h.no_gain,
            standing: standing(h.standing),
            connections: h.connections as u32,
            done: h.done,
            speed: h.speed,
        };
        Ok(ipc::Cooperation {
            invitation: job.open.as_ref().map(crate::crew::Open::invitation),
            helpers: helpers.into_iter().map(shown).collect(),
        })
    }

    /// Helps another device with its download.
    pub fn help(&self, link: &str, mobile: bool) -> Answer<()> {
        let way = match self.mobile.get() {
            _ if !mobile => None,
            Some(way) => Some(way.clone()),
            None => return Err(invalid("this device has no mobile data")),
        };
        let place = crate::crew::Place::read(link).ok_or_else(|| invalid("this is not an invitation"))?;
        let mut helps = self.helps.lock().unwrap();
        helps.retain(|(_, h)| !h.is_over());
        if let Some(i) = helps.iter().position(|(_, h)| h.place() == &place) {
            let help = &helps[i].1;
            let has_lost_it = help.state() != crate::crew::Helping::Active && !help.task().url.is_empty();
            if !has_lost_it {
                return Ok(());
            }
            // It tries to connect again, but may have been removed there.
            helps.remove(i).1.stop();
        }
        let id = helps
            .iter()
            .map(|(id, _)| id + 1)
            .max()
            .unwrap_or(1)
            .max(crate::store::now());
        let partners = self.web.crew.partners.clone();
        partners.answer(|call| call.link == link);
        helps.push((id, crate::crew::Help::start(place, partners, way).map_err(internal)?));
        Ok(())
    }

    pub fn helps(&self) -> Vec<ipc::Help> {
        use crate::crew::Helping;
        let helps = self.helps.lock().unwrap();
        let shown = |(id, h): &(i64, Arc<crate::crew::Help>)| ipc::Help {
            id: *id,
            name: h.task().name,
            address: h.place().address.clone(),
            state: match h.state() {
                Helping::Connecting => ipc::HelpState::Connecting,
                Helping::Active => ipc::HelpState::Active,
                Helping::Over => ipc::HelpState::Over,
                Helping::Failed(why) => ipc::HelpState::Failed(why),
            },
            done: h.sent(),
            mobile: h.is_over_mobile(),
        };
        helps.iter().map(shown).collect()
    }

    /// The devices that this one has worked with in cooperative downloads
    pub fn partners(&self) -> &Arc<Partners> {
        &self.web.crew.partners
    }

    /// Waits for the invitations of known devices.
    pub fn watch_partners(self: &Arc<Queue>) {
        let queue = Arc::downgrade(self);
        self.partners().watch(move || {
            if let Some(queue) = queue.upgrade() {
                for device in queue.partners().take_gone() {
                    let _ = queue.end_access(Some(device));
                }
                queue.tell_about_status();
            }
        });
    }

    pub fn rename_partner(&self, id: i64, name: &str) -> Answer<()> {
        let all = self.partners().show();
        let known = all.iter().find(|p| p.id == id).ok_or_else(|| missing(id))?;
        let name = device_name(name)?;
        if let Some(device) = known.device {
            self.rename_device(device, &name)?;
        }
        self.partners().change(id, &name, None).map_err(internal)
    }

    pub fn known_devices(&self) -> Vec<ipc::Partner> {
        let mut all = self.partners().show();
        let state = self.lock();
        for (id, job) in &state.jobs {
            let active = job.open.as_ref().map(|o| o.active()).unwrap_or_default();
            let helpers = all.iter_mut().filter(|p| active.contains(&p.id));
            helpers.for_each(|p| p.helps.push(*id));
        }
        all
    }

    /// Introduces this device to one that it controls, so that it can be invited without a link.
    pub fn meet(&self, address: &str, key: &str) -> Answer<Vec<ipc::Partner>> {
        let id = crate::crew::meet(self.partners(), address, key).map_err(internal)?;
        Ok(self.known_devices().into_iter().filter(|p| p.id == id).collect())
    }

    /// Ends the help of a known device with all downloads.
    fn end_help_of(&self, partner: i64) {
        let Some(peer) = self.partners().peer(partner) else {
            return;
        };
        for job in self.lock().jobs.values() {
            if let (Some(open), Some(Work::File(d))) = (&job.open, &job.download) {
                d.remove_helper(&peer);
                open.dismiss(&peer);
            }
        }
    }

    /// Forgets a device, and ends its access if it can control this one.
    pub fn forget_partner(&self, id: i64) -> Answer<()> {
        let all = self.partners().show();
        if let Some(device) = all.iter().find(|p| p.id == id).and_then(|p| p.device) {
            self.end_access(Some(device))?;
        }
        self.end_help_of(id);
        self.partners().forget(id).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => missing(id),
            _ => internal(e),
        })
    }

    /// Invites known devices to a cooperative download.
    pub fn invite(&self, id: i64, partners: &[i64]) -> Answer<()> {
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        let open = job.open.as_ref();
        let open = open.ok_or_else(|| invalid("the cooperative download is not active"))?;
        let (invitation, active) = (open.invitation(), open.active());
        let partners: Vec<i64> = partners.iter().filter(|p| !active.contains(p)).copied().collect();
        let name = job.row.name.clone().unwrap_or_else(|| name_in(&job.row.url));
        let port = state.settings.remote_port;
        match self.partners().invite(&partners, &invitation, &name, port) {
            true => Ok(()),
            false => Err(invalid("the device is not known")),
        }
    }

    pub fn stop_helping(&self, id: i64) -> Answer<()> {
        let mut helps = self.helps.lock().unwrap();
        let at = helps.iter().position(|(i, _)| *i == id).ok_or_else(|| missing(id))?;
        helps.remove(at).1.stop();
        Ok(())
    }

    pub fn destine(&self, id: i64, to: ipc::Destination) -> Answer<()> {
        let to = checked(to)?;
        let mut state = self.lock();
        let Inner { jobs, settings, .. } = &mut *state;
        let job = jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        self.store.destine(id, &to).map_err(internal)?;
        if job.row.work.is_some() && job.row.error.is_some() && job.row.want == Want::Done {
            self.store.stuck(id, None).map_err(internal)?;
        }
        self.take_note(job, settings)?;
        drop(state);
        self.poke();
        Ok(())
    }

    fn take_note(&self, job: &mut Job, settings: &Settings) -> Answer<()> {
        let id = job.row.id;
        let row = self.store.get(id).map_err(internal)?.ok_or_else(|| missing(id))?;
        let done = job.row.want == Want::Done;
        if done {
            job.row.error = row.error;
        }
        (job.row.to, job.row.asks) = (row.to, row.asks);
        if let Some(work) = &job.row.work
            && !done
            && settings.work == WorkPlace::SameDrive
            && job.row.video.is_none()
            && !folders::same_drive(work, job.row.goal())
        {
            job.carry = true;
        }
        Ok(())
    }

    /// Whether the download confirmation is shown, according to the settings.
    fn has_to_ask(&self, new: &mut NewDownload, url: &url::Url, settings: &Settings) -> bool {
        let site = site_of(new.referer.as_deref(), &new.url);
        let extension = extension_of(name_of(new, url));
        let is = |rule: &Option<String>, value: &str| rule.as_ref().is_none_or(|r| r.eq_ignore_ascii_case(value));
        let excepted = settings
            .ask_except
            .iter()
            .find(|e| is(&e.site, &site) && is(&e.extension, &extension));
        if let Some(e) = excepted {
            new.dir = new.dir.take().or_else(|| e.dir.clone());
            return false;
        }
        match settings.ask {
            Ask::Always => true,
            Ask::Never => false,
            Ask::Large => new.size.is_none_or(|s| s == 0 || s > settings.ask_above),
            Ask::New => {
                let places = self.store.places().unwrap_or_default();
                let known = places.into_iter().find(|(s, e, _)| *s == site && *e == extension);
                let Some((_, _, dir)) = known else { return true };
                new.dir = new.dir.take().or(Some(dir));
                false
            }
        }
    }

    pub fn decide(
        &self,
        id: i64,
        answer: Decision,
        place: Destination,
        always: bool,
        files: Option<Vec<usize>>,
    ) -> Answer<()> {
        let place = checked(place)?;
        let mut state = self.lock();
        let Inner { jobs, settings, .. } = &mut *state;
        let job = jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        if !job.row.asks {
            return Err(invalid("this download is not waiting for confirmation"));
        }
        if files.as_ref().is_some_and(|f| f.is_empty()) && answer == Decision::Download {
            return Err(invalid("select at least one file"));
        }
        if answer == Decision::Cancel {
            self.store.drop_or_not(id, Some(now())).map_err(internal)?;
            job.row.dropped_at = Some(now());
            drop(state);
            self.poke();
            return Ok(());
        }
        let want = if answer == Decision::Download {
            Want::Queued
        } else {
            Want::Paused
        };
        if let Some(wish) = &mut job.row.torrent {
            wish.files = files;
            self.store.choose(id, wish).map_err(internal)?;
            if let Some(d) = job.download.take() {
                d.pause();
                d.wait();
            }
            job.active = false;
        }
        self.store.answered(id, &place, want).map_err(internal)?;
        faults::at("answered");
        self.store.drop_or_not(id, None).map_err(internal)?;
        job.row.dropped_at = None;
        if job.row.want != Want::Done {
            (job.row.want, job.row.error) = (want, None);
        }
        (job.failures, job.retry_at, job.held, job.at_once) = (0, None, false, answer == Decision::Download);
        self.take_note(job, settings)?;
        let (site, extension) = (job.row.site(), kind_of(job));
        let dir = job.row.goal().to_path_buf();
        let _ = self.store.went_to(&site, &extension, &dir);
        if always && job.row.torrent.is_none() {
            let mut new = settings.clone();
            let some = |s: String| Some(s).filter(|s| !s.is_empty());
            let rule = Exception {
                site: some(site),
                extension: some(extension),
                dir: Some(dir),
            };
            new.ask_except
                .retain(|e| (&e.site, &e.extension) != (&rule.site, &rule.extension));
            new.ask_except.push(rule);
            self.store.save_settings(&new).map_err(internal)?;
            *settings = new;
        }
        drop(state);
        self.poke();
        Ok(())
    }

    pub fn undo(&self, id: i64) -> Answer<()> {
        let mut state = self.lock();
        let job = state.jobs.get_mut(&id).ok_or_else(|| missing(id))?;
        self.store.drop_or_not(id, None).map_err(internal)?;
        (job.row.dropped_at, job.held) = (None, false);
        job.at_once = true;
        drop(state);
        self.poke();
        Ok(())
    }

    /// Suggests folders based on site, category and history.
    pub fn suggest(&self, id: i64) -> Answer<Suggestions> {
        let places = self.store.places().map_err(internal)?;
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        let (site, extension) = (job.row.site(), kind_of(job));
        let folder = |dir: &Path, why| Folder {
            dir: dir.to_path_buf(),
            why,
            name: None,
        };
        let mut all = vec![folder(job.row.goal(), Why::Set)];
        let of_site = places.iter().filter(|(s, _, _)| *s == site);
        let mut of_site: Vec<_> = of_site.collect();
        of_site.sort_by_key(|(_, e, _)| *e != extension);
        let why = match job.row.torrent {
            Some(_) => Why::Recent,
            None => Why::Site,
        };
        all.extend(of_site.iter().take(3).map(|(_, _, d)| folder(d, why)));
        match &state.settings.download_dir {
            Some(d) => all.push(folder(d, Why::Usual)),
            None => all.extend(ipc::downloads_folder().ok().map(|d| folder(&d, Why::Usual))),
        }
        all.extend(state.settings.categories.iter().map(|c| Folder {
            name: Some(c.name.clone()),
            ..folder(&c.dir, Why::Category)
        }));
        all.extend(places.iter().map(|(_, _, d)| folder(d, Why::Recent)));
        let mut seen = std::collections::HashSet::new();
        all.retain(|f| seen.insert(f.dir.to_string_lossy().to_lowercase()));
        all.truncate(12);

        let shown = show(job);
        let name = shown.file.as_ref().and_then(|f| f.file_name());
        let same = state
            .jobs
            .values()
            .filter(|j| j.row.id != id && j.row.want == Want::Done && j.row.work.is_none());
        let same = same.filter(|j| {
            let file = j.row.file.as_ref().and_then(|f| f.file_name());
            j.row.url == job.row.url && shown.total.is_none_or(|t| j.row.size == Some(t))
                || (name.is_some() && file == name && shown.total.is_some() && j.row.size == shown.total)
        });
        let same = same.filter(|j| j.row.file.as_ref().is_some_and(|f| f.is_file()));
        Ok(Suggestions {
            folders: all,
            same: same.map(|j| j.row.id).max(),
        })
    }

    fn happened(&self, id: i64, what: Happened, detail: Option<&str>) {
        let _ = self.store.happened(id, what, detail.filter(|d| !d.is_empty()));
    }

    pub fn history(&self, id: i64) -> Answer<Vec<ipc::Event>> {
        if !self.lock().jobs.contains_key(&id) {
            return Err(missing(id));
        }
        self.store.history(id).map_err(internal)
    }

    pub fn leftovers(&self) -> Vec<ipc::Leftover> {
        let (settings, known) = {
            let state = self.lock();
            (state.settings.clone(), known_folders(&state))
        };
        let mut all = folders::leftovers(&settings, &self.data_dir, &known);
        all.retain(|l| l.size > 0);
        all
    }

    pub fn remove_leftovers(&self, wanted: &[PathBuf]) -> Vec<ipc::Leftover> {
        for left in self.leftovers().iter().filter(|l| wanted.contains(&l.folder)) {
            folders::remove(&left.folder);
        }
        self.leftovers()
    }

    /// Adds an unfinished download that is not in the list.
    pub fn adopt(&self, folder: &Path) -> Answer<ipc::Download> {
        let is_one = self.leftovers().iter().any(|l| l.folder == folder);
        let found = if is_one { folders::adopt(folder) } else { None };
        let (mut new, file) = found.ok_or_else(|| invalid("this folder contains no unfinished download"))?;
        new.paused = true;
        let url = check_address(&new.url)?;
        let mut state = self.lock();
        let dir = self::folder(&mut new, Some(&url), &state.settings)?;
        let row = self.store.add(&new, &dir, false).map_err(internal)?;
        self.store.works_in(row.id, folder, file.as_deref()).map_err(internal)?;
        let row = self
            .store
            .get(row.id)
            .map_err(internal)?
            .ok_or_else(|| missing(row.id))?;
        self.happened(row.id, Happened::Added, None);
        let mut job = Job::new(row);
        let _ = self.make_download(&mut job);
        let shown = show(&job);
        state.jobs.insert(job.row.id, job);
        self.poke();
        Ok(shown)
    }

    pub fn settings(&self) -> Settings {
        shown(self.lock().settings.clone())
    }

    pub fn change_settings(&self, changes: serde_json::Map<String, serde_json::Value>) -> Answer<Settings> {
        let mut state = self.lock();
        let mut all = serde_json::to_value(&state.settings).map_err(|e| invalid(e.to_string()))?;
        let names_categories = changes.contains_key("categories");
        if let Some(all) = all.as_object_mut() {
            all.extend(changes);
            if all.get("torrent_proxy_password").and_then(|p| p.as_str()) == Some(ipc::HIDDEN) {
                all.insert(
                    "torrent_proxy_password".into(),
                    state.settings.torrent_proxy_password.clone().into(),
                );
            }
            if all.get("proxy_password").and_then(|p| p.as_str()) == Some(ipc::HIDDEN) {
                all.insert("proxy_password".into(), state.settings.proxy_password.clone().into());
            }
        }
        let mut new: Settings = serde_json::from_value(all).map_err(|e| invalid(e.to_string()))?;
        new.check().map_err(invalid)?;
        if !names_categories {
            move_categories(&mut new, &state.settings).map_err(internal)?;
        }
        for old in &state.settings.feeds {
            // An item is only known in the feed that it is from.
            if !new.feeds.iter().any(|f| (f.id, &f.url) == (old.id, &old.url)) {
                self.store.forget_feed(old.id).map_err(internal)?;
            }
        }
        self.store.save_settings(&new).map_err(internal)?;
        self.hosts.set_limit(new.connections_per_host as usize);
        use_proxy(&new);
        self.torrents.set_options(torrent_options(&new));
        for job in state.jobs.values() {
            if let Some(torrent) = job.download.as_ref().and_then(Work::torrent) {
                torrent.share(share(&new, job.row.sharing));
            }
        }
        state.settings = new.clone();
        self.poke();
        Ok(shown(new))
    }

    /// Saves the settings and the list, and returns the number of downloads.
    pub fn export(&self, path: &Path, prefs: serde_json::Value) -> Answer<usize> {
        if !path.is_absolute() {
            return Err(invalid("the path must be absolute"));
        }
        let settings = serde_json::to_value(self.settings()).map_err(|e| internal(e.into()))?;
        let rows = self.store.all().map_err(internal)?;
        backup::write(path, settings, prefs, rows).map_err(|e| Problem::new(Code::Failed, e.to_string()))
    }

    pub fn import(&self, path: &Path) -> Answer<ipc::Imported> {
        let backup = backup::read(path).map_err(|e| Problem::new(Code::Failed, e.to_string()))?;
        let settings = backup::fitting(backup.settings);
        if self.change_settings(settings.clone()).is_err() {
            // One that this version does not accept does not affect the others.
            for (name, value) in settings {
                let _ = self.change_settings([(name, value)].into_iter().collect());
            }
        }
        let mut known = backup::Known::new(self.lock().jobs.values().map(|j| &j.row));
        let mut added = 0;
        for mut item in backup.downloads {
            if !known.learn(&item) {
                continue;
            }
            let new = &mut item.download;
            (new.paused, new.ask, new.at_once) = (true, false, false);
            let result = match &item.done {
                Some(done) => self.add_done(new, done),
                None => {
                    new.dir = new.dir.take().filter(|d| backup::is_usable(d));
                    self.add(item.download).map(drop)
                }
            };
            match result {
                Ok(()) => added += 1,
                Err(e) => self.log.write(format!("a download was not imported: {}", e.message)),
            }
        }
        Ok(ipc::Imported {
            added,
            prefs: backup.prefs,
        })
    }

    fn add_done(&self, new: &NewDownload, done: &backup::Done) -> Answer<()> {
        check_address(&new.url)?;
        let dir = done.file.parent().unwrap_or(Path::new(""));
        if !done.file.is_absolute() {
            return Err(invalid("the file has no absolute path"));
        }
        let mut state = self.lock();
        if let Some(row) = self.store.add_done(new, dir, done).map_err(internal)? {
            self.enter(&mut state, row, false);
        }
        Ok(())
    }

    /// Starts or stops the control page for other devices, as set.
    pub fn open_to_others(self: &Arc<Queue>) {
        let settings = self.settings();
        self.web
            .set_remote(self, settings.remote.then_some(settings.remote_port));
        if let Some(why) = self.web.remote_error() {
            self.log.write(format!("no control from other devices: {why}"));
        }
        // The status contains the error.
        self.tell_about_status();
    }

    pub fn web(&self) -> &Web {
        &self.web
    }

    /// Shows a PIN for a device that wants to connect, and returns the secret of its request.
    pub fn ask_to_connect(&self, from: std::net::IpAddr, name: &str) -> io::Result<Option<String>> {
        let request = self.web.ask(from, name)?;
        self.tell_about_status();
        Ok(request)
    }

    /// Connects a device that sent the PIN, and returns its key.
    pub fn connect(&self, request: &str, pin: &str, name: &str) -> io::Result<Result<String, Attempt>> {
        let attempt = self.web.enter(request, pin);
        self.tell_about_status();
        if attempt != Attempt::Right {
            return Ok(Err(attempt));
        }
        let key = crate::web::new_key()?;
        let hash = crate::web::hash(&key);
        let device = self.store.add_device(name, &hash)?;
        self.web.add_device(device, hash)?;
        Ok(Ok(key))
    }

    /// Refuses a device that wants to connect.
    pub fn reject(&self, id: i64) {
        self.web.reject(id);
        self.tell_about_status();
    }

    pub fn rename_device(&self, id: i64, name: &str) -> Answer<()> {
        let name = device_name(name)?;
        self.store.rename_device(id, &name).map_err(internal)?;
        self.web.rename_device(id, &name);
        for p in self.partners().show().iter().filter(|p| p.device == Some(id)) {
            self.partners().change(p.id, &name, None).map_err(internal)?;
        }
        Ok(())
    }

    /// Forgets a device that can control this one, or all devices.
    pub fn disconnect(&self, id: Option<i64>) -> Answer<()> {
        for p in self.partners().show() {
            if id.is_none() || p.device == id {
                self.end_help_of(p.id);
                self.partners().forget(p.id).map_err(internal)?;
            }
        }
        self.end_access(id)
    }

    fn end_access(&self, id: Option<i64>) -> Answer<()> {
        self.store.forget_devices(id).map_err(internal)?;
        self.web.forget_devices(id);
        Ok(())
    }

    /// The part of the addresses of files for the device with this key.
    pub fn device(&self, key: &str) -> Option<String> {
        let (token, saw) = self.web.device(key)?;
        if let Some((id, at)) = saw {
            let _ = self.store.saw_device(id, at);
        }
        Some(token)
    }

    /// All downloads in the list
    pub fn everything(&self) -> Vec<ipc::Download> {
        visible(&self.lock())
    }

    /// The address where a player on this computer reads a download.
    pub fn play(self: &Arc<Queue>, id: i64, file: Option<usize>) -> Answer<String> {
        let began = Instant::now();
        let name = loop {
            match self.media(id, file)? {
                Some(media) => break media.name,
                None if began.elapsed() > Duration::from_secs(10) => {
                    return Err(Problem::new(Code::Failed, "there is no data yet; try again later"));
                }
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        self.web.address(self, id, file, &name).map_err(internal)
    }

    /// The file of a download for reading, or `None` if it is not there yet. In a torrent it is the file with the
    /// position `file`, or the largest video or audio file.
    pub fn media(&self, id: i64, file: Option<usize>) -> Answer<Option<Media>> {
        let gone = |e: io::Error| Problem::new(Code::Failed, format!("the file cannot be read: {e}"));
        let state = self.lock();
        let job = state.jobs.get(&id).ok_or_else(|| missing(id))?;
        let (row, download) = (job.row.clone(), job.download.clone());
        drop(state);
        if let Some(hash) = hash_of(&row) {
            let Some(info) = self.torrents.known(&hash) else {
                return Ok(None);
            };
            let wanted = row.torrent.as_ref().and_then(|t| t.files.clone());
            let is_wanted = |i: &usize| wanted.as_ref().is_none_or(|w| w.contains(i));
            let playable = info.shown().filter(|(i, f)| {
                is_wanted(i)
                    && file.map_or_else(
                        || ipc::play::media_type(&f.path.to_string_lossy()).is_some(),
                        |file| file == *i,
                    )
            });
            let (number, entry) = playable
                .max_by_key(|(_, f)| f.size)
                .ok_or_else(|| invalid("the torrent has no such video or audio file"))?;
            if row.want == Want::Done {
                let root = row.file.ok_or_else(|| invalid("the torrent has no files"))?;
                let path = if info.single { root } else { root.join(&entry.path) };
                return Media::whole(&path).map(Some).map_err(gone);
            }
            let stream = match download.as_ref().and_then(Work::torrent) {
                Some(torrent) => torrent.stream(number).map_err(gone)?,
                None => None,
            };
            let name = Path::new(&entry.path);
            return Ok(stream.map(|s| Media::torrent(s, name, entry.size)));
        }
        if row.want == Want::Done {
            let path = row.file.ok_or_else(|| invalid("the download has no file"))?;
            return Media::whole(&path).map(Some).map_err(gone);
        }
        match &download {
            _ if row.video.is_some() => Err(invalid("this video can be played when it is completed")),
            Some(Work::File(d)) => Media::part(d).map_err(gone),
            _ => Ok(None),
        }
    }

    fn tell_about_status(&self) {
        let _state = self.lock();
        self.news.lock().unwrap().note();
        self.noticed.notify_all();
    }

    pub fn watch_releases(self: &Arc<Queue>) {
        let queue = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(30));
            queue.updates.tidy_up();
            loop {
                let wanted = queue.lock().settings.look_for_releases && queue.updates.is_due();
                if wanted && queue.updates.begin(ReleaseStep::Looking) {
                    queue.look_for_release(false);
                }
                std::thread::sleep(Duration::from_secs(3600));
            }
        });
    }

    fn look_for_release(&self, asked: bool) {
        if let Err(e) = self.updates.look(asked, &|| self.tell_about_status()) {
            self.log.write(format!("update check failed: {e}"));
        }
    }

    pub fn begin_to_look(self: &Arc<Queue>) {
        if self.updates.begin(ReleaseStep::Looking) {
            let queue = self.clone();
            std::thread::spawn(move || queue.look_for_release(true));
        }
    }

    pub fn begin_to_install(self: &Arc<Queue>) {
        if !self.updates.begin(ReleaseStep::Fetching { done: 0 }) {
            return;
        }
        let queue = self.clone();
        std::thread::spawn(move || {
            if let Err(e) = queue.updates.install(&|| queue.tell_about_status()) {
                queue.log.write(format!("update failed: {e}"));
            }
        });
    }

    pub fn look_up(self: &Arc<Self>, mut page: Page) -> Answer<ipc::video::Found> {
        let host = check_page(&page)?;
        if !page.entries.is_empty() {
            for url in &page.entries {
                check_address(url)?;
            }
            let entries = self.looker.details(page, &|| self.lock().stopping);
            let entries = entries.map_err(|e| Problem::new(Code::Failed, e.why))?;
            return Ok(choose::found(&qldm_video::look::Video {
                entries,
                ..Default::default()
            }));
        }
        let known = page.known.take().and_then(|k| known::video(&page, &k));
        if let Some(video) = known.filter(|_| !page.list) {
            if !self.looker.programs.are_there() {
                return Err(Problem::new(Code::Failed, NOT_THERE));
            }
            let looker = self.looker.clone();
            std::thread::spawn(move || {
                if looker.find(page.clone(), &|| false).is_ok() {
                    looker.check(page, &|| false);
                }
            });
            self.log
                .write(format!("video formats provided by the player on {host}"));
            return Ok(choose::found(&video));
        }
        let found = self.looker.find(page.clone(), &|| self.lock().stopping);
        if found.is_ok() {
            let queue = self.clone();
            std::thread::spawn(move || queue.looker.check(page, &|| queue.lock().stopping));
        }
        let result = if found.is_ok() {
            "found something"
        } else {
            "found nothing"
        };
        self.log.write(format!("video lookup on {host}: {result}"));
        found
            .map(|video| choose::found(&video))
            .map_err(|e| Problem::new(Code::Failed, e.why))
    }

    pub fn remember(&self, page: Page) -> Answer<()> {
        check_page(&page)?;
        self.looker.remember(page);
        Ok(())
    }

    pub fn note(&self, text: impl AsRef<str>) {
        self.log.write(text);
    }
}

/// Category folders inside the download folder move with it when another one is selected.
fn move_categories(new: &mut Settings, old: &Settings) -> io::Result<()> {
    if new.download_dir == old.download_dir {
        return Ok(());
    }
    let (from, to) = (download_folder(old)?, download_folder(new)?);
    for c in &mut new.categories {
        if let Ok(rest) = c.dir.strip_prefix(&from) {
            c.dir = to.join(rest);
        }
    }
    Ok(())
}

const TORRENT: &str = "torrent";

/// A name for a download without a file, from its address.
pub fn name_in(url: &str) -> String {
    let address = url::Url::parse(url).ok();
    let last = address
        .as_ref()
        .and_then(|u| u.path_segments()?.next_back().map(decoded));
    last.filter(|l| !l.is_empty()).unwrap_or_else(|| site_of(None, url))
}

fn is_magnet(url: &str) -> bool {
    url.trim_start()
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
}

fn hash_of(row: &Row) -> Option<String> {
    row.torrent.as_ref()?;
    Magnet::read(&row.url).ok().map(|m| m.hash)
}

fn use_proxy(settings: &Settings) {
    use qldm_engine::{Access, Proxy};
    let access = || Access {
        address: settings.proxy_address.clone(),
        user: settings.proxy_user.clone(),
        password: settings.proxy_password.clone(),
    };
    qldm_engine::set_proxy(match settings.proxy {
        ProxyUse::System => Proxy::System,
        ProxyUse::None => Proxy::None,
        ProxyUse::Http => Proxy::Http(access()),
        ProxyUse::Socks => Proxy::Socks(access()),
    });
}

/// Adds the new progress of a download to the statistics.
fn count(job: &mut Job, d: &Work, status: &Status, counted: &mut Counted, day: i32) {
    let is_checked = d
        .torrent()
        .is_some_and(|t| t.status().step == Some(qldm_torrent::Step::Checking));
    let new = match is_checked {
        true => 0,
        false => status.done.saturating_sub(job.counted),
    };
    job.counted = status.done;
    job.pulse.note(status.speed, new);
    let extension = d
        .target()
        .and_then(|t| Some(t.extension()?.to_str()?.to_ascii_lowercase()));
    let extension = extension.filter(|e| e.len() <= 10).unwrap_or_default();
    let is_done = matches!(status.phase, Phase::Done(_));
    counted.add(day, &job.row.site(), &extension, new, is_done.into());
}

fn torrent_options(settings: &Settings) -> Options {
    let network = Network {
        adapter: settings.torrent_adapter.clone(),
        vpn: settings.torrent_vpn,
        proxy: settings.torrent_proxy.clone().map(|address| Proxy {
            address,
            user: settings.torrent_proxy_user.clone(),
            password: settings.torrent_proxy_password.clone(),
        }),
    };
    let port = settings.let_in.then_some(settings.torrent_port);
    Options::usual(port, settings.encrypt, network)
}

fn shown(mut settings: Settings) -> Settings {
    if !settings.torrent_proxy_password.is_empty() {
        settings.torrent_proxy_password = ipc::HIDDEN.into();
    }
    if !settings.proxy_password.is_empty() {
        settings.proxy_password = ipc::HIDDEN.into();
    }
    settings
}

pub fn adapters() -> Vec<ipc::Adapter> {
    let vpn = qldm_torrent::vpn();
    let shown = |a: qldm_torrent::Adapter| ipc::Adapter {
        vpn: vpn.as_ref().is_some_and(|v| v.name == a.name),
        name: a.name,
        address: a.address.to_string(),
    };
    qldm_torrent::adapters().into_iter().map(shown).collect()
}

fn share(settings: &Settings, noted: Sharing) -> Share {
    Share {
        on: !noted.paused && (noted.always || settings.share),
        ratio: if noted.always { 0. } else { settings.share_ratio },
    }
}

pub fn escaped(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
    let byte = |b: u8| match plain(b) {
        true => char::from(b).to_string(),
        false => format!("%{b:02X}"),
    };
    text.bytes().map(byte).collect()
}

/// Whether a selected file of a torrent is a video or audio file
fn plays(info: &qldm_torrent::Info, row: &Row) -> bool {
    let wanted = row.torrent.as_ref().and_then(|t| t.files.as_ref());
    let mut chosen = info.shown().filter(|(i, _)| wanted.is_none_or(|w| w.contains(i)));
    chosen.any(|(_, f)| ipc::play::media_type(&f.path.to_string_lossy()).is_some())
}

fn contents(info: &qldm_torrent::Info, there: &[(usize, u64)], wanted: Option<&[usize]>) -> Contents {
    let there: std::collections::HashMap<usize, u64> = there.iter().copied().collect();
    let wanted: Option<std::collections::HashSet<usize>> = wanted.map(|w| w.iter().copied().collect());
    Contents {
        link: format!("magnet:?xt=urn:btih:{}&dn={}", info.hash, escaped(&info.name)),
        hash: info.hash.clone(),
        name: info.name.clone(),
        size: info.size(),
        single: info.single,
        files: info
            .shown()
            .map(|(number, f)| ipc::torrent::File {
                number,
                path: f.path.clone(),
                size: f.size,
                done: there.get(&number).copied().unwrap_or(0),
                wanted: wanted.as_ref().is_none_or(|w| w.contains(&number)),
            })
            .collect(),
    }
}

fn place(row: &Row) -> PathBuf {
    row.work.clone().unwrap_or_else(|| row.dir.clone())
}

fn visible(state: &Inner) -> Vec<ipc::Download> {
    let jobs = state.jobs.values().filter(|j| j.row.dropped_at.is_none());
    jobs.map(show).collect()
}

fn known_folders(state: &Inner) -> Vec<PathBuf> {
    state.jobs.values().filter_map(|j| j.row.work.clone()).collect()
}

fn checked(mut to: Destination) -> Answer<Destination> {
    check_fields(to.name.iter())?;
    to.name = to.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if to.dir.as_ref().is_some_and(|d| !d.is_absolute()) {
        return Err(invalid("the folder must be an absolute path"));
    }
    Ok(to)
}

pub fn site_of(page: Option<&str>, url: &str) -> String {
    let host = page
        .map(host_of)
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| host_of(url));
    let host = host.to_ascii_lowercase();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

fn extension_of(name: &str) -> String {
    let end = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    end.filter(|e| (1..=10).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default()
}

fn name_of<'a>(new: &'a NewDownload, url: &'a url::Url) -> &'a str {
    let last = url.path_segments().and_then(|mut s| s.next_back());
    new.name.as_deref().or(last).unwrap_or_default()
}

fn kind_of(job: &Job) -> String {
    match job.row.torrent {
        Some(_) => TORRENT.into(),
        None => extension_of(&shown_name(job)),
    }
}

fn shown_name(job: &Job) -> String {
    let file = show(job).file;
    let name = file.and_then(|f| Some(f.file_name()?.to_string_lossy().into_owned()));
    name.or_else(|| job.row.name.clone()).unwrap_or_else(|| {
        let url = url::Url::parse(&job.row.url).ok();
        let last = url.as_ref().and_then(|u| u.path_segments()?.next_back());
        last.unwrap_or_default().to_string()
    })
}

fn check_address(url: &str) -> Answer<url::Url> {
    let url = url::Url::parse(url.trim()).map_err(|e| invalid(format!("invalid address: {e}")))?;
    if !matches!(url.scheme(), "http" | "https" | "ftp") || !url.has_host() {
        return Err(invalid("only http, https and ftp addresses are supported"));
    }
    Ok(url)
}

fn decoded(text: &str) -> String {
    let pairs = format!("x={}", text.replace('+', "%2B"));
    let found = url::form_urlencoded::parse(pairs.as_bytes()).next();
    found.map_or(String::new(), |(_, value)| value.into_owned())
}

fn check_mirrors(urls: &[String]) -> Answer<()> {
    if urls.len() > ipc::MOST_MIRRORS {
        return Err(invalid("too many mirrors"));
    }
    check_fields(urls.iter())?;
    urls.iter().try_for_each(|url| check_address(url).map(drop))
}

fn check_fields<'a>(mut all: impl Iterator<Item = &'a String>) -> Answer<()> {
    if all.any(|text| text.len() > LONGEST_FIELD || text.chars().any(char::is_control)) {
        return Err(invalid("a field is too long or has control characters"));
    }
    Ok(())
}

fn check_wish(wish: &Wish) -> Answer<()> {
    check_fields(
        wish.title
            .iter()
            .chain(&wish.formats)
            .chain(&wish.subtitles)
            .chain(&wish.audio)
            .chain([&wish.ext])
            .chain(wish.member.iter().map(|m| &m.name)),
    )?;
    if wish.formats.len() > 10 || wish.subtitles.len() > 100 {
        return Err(invalid("too many formats or subtitles"));
    }
    Ok(())
}

fn check_page(page: &Page) -> Answer<String> {
    check_fields(
        [&page.referer, &page.user_agent, &page.cookie, &page.title]
            .into_iter()
            .flatten()
            .chain([&page.url]),
    )?;
    let url = url::Url::parse(&page.url).map_err(|e| invalid(format!("invalid address: {e}")))?;
    match url.host_str() {
        Some(host) if matches!(url.scheme(), "http" | "https") => Ok(host.to_string()),
        _ => Err(invalid("only http and https addresses are supported")),
    }
}

fn missing(id: i64) -> Problem {
    Problem::new(Code::NotFound, format!("download {id} not found"))
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// Destination folder: the requested one, that of the category or file type, or the default.
fn folder(new: &mut NewDownload, url: Option<&url::Url>, settings: &Settings) -> Answer<PathBuf> {
    if let Some(dir) = &new.dir {
        return if dir.is_absolute() {
            Ok(dir.clone())
        } else {
            Err(invalid("the folder must be an absolute path"))
        };
    }
    if let Some(name) = &new.category {
        let known = settings.categories.iter().find(|c| c.name.eq_ignore_ascii_case(name));
        return known
            .map(|c| c.dir.clone())
            .ok_or_else(|| invalid(format!("category {name} not found")));
    }
    let name = url.map_or("", |url| name_of(new, url));
    let member = new.video.as_ref().and_then(|w| w.member.as_ref());
    let extension = match &new.video {
        _ if new.torrent.is_some() => Some(TORRENT),
        _ if member.is_some() => member.and_then(|m| m.file_name().rsplit_once('.').map(|(_, e)| e)),
        Some(wish) if wish.ext.is_empty() => Some("mp4"),
        Some(wish) => Some(wish.ext.as_str()),
        None => name.rsplit_once('.').map(|(_, e)| e),
    };
    if let Some(extension) = extension
        && let Some(c) = settings.categories.iter().find(|c| {
            c.extensions
                .iter()
                .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(extension))
        })
    {
        new.category = Some(c.name.clone());
        return Ok(c.dir.clone());
    }
    download_folder(settings).map_err(internal)
}

fn list_folder(list: &InList) -> String {
    let name: String = qldm_engine::names::safe(&list.title).chars().take(80).collect();
    qldm_engine::names::safe(&name)
}

fn show(job: &Job) -> ipc::Download {
    let row = &job.row;
    let status = job
        .download
        .as_ref()
        .filter(|_| row.want != Want::Done)
        .map(Work::status);
    let torrent = job.download.as_ref().and_then(Work::torrent);
    let details = row.torrent.as_ref().map(|wish| {
        let s = torrent.map(|t| t.status());
        let s = s.as_ref();
        let info = torrent.and_then(|t| t.info());
        Torrent {
            hash: hash_of(row).unwrap_or_default(),
            known: torrent.map_or(row.want == Want::Done, |t| t.info().is_some()),
            plays: info.as_ref().map_or(job.plays, |i| plays(i, &job.row)),
            folder: info.map_or(job.folder, |i| !i.single),
            checking: s.is_some_and(|s| s.step == Some(qldm_torrent::Step::Checking)),
            sharing: match row.sharing {
                _ if row.want != Want::Done => None,
                Sharing { on: false, .. } => None,
                Sharing { paused: true, .. } => Some(ipc::torrent::Sharing::Paused),
                Sharing { always: true, .. } => Some(ipc::torrent::Sharing::UntilStopped),
                _ => Some(ipc::torrent::Sharing::UntilEnough),
            },
            giving: s.map_or(0, |s| s.giving),
            given: s.map_or(row.given, |s| s.given),
            partly: wish.files.is_some(),
            seeders: s.map_or(0, |s| s.seeders as u32),
            waits_for: job.waits_for.filter(|_| job.may_start()),
        }
    });
    let sharing = row.want == Want::Done && torrent.is_some();
    let ours = row.work.is_some();
    let moving = ours && row.want == Want::Done && !row.asks && row.error.is_none();
    let state = match row.want {
        Want::Queued if job.active => State::Running,
        Want::Queued if row.asks && job.held => State::Paused,
        Want::Queued => State::Queued,
        Want::Paused | Want::Removing => State::Paused,
        Want::Done if moving => State::Running,
        Want::Done if ours && row.asks => State::Paused,
        Want::Done if ours => State::Failed,
        Want::Done => State::Done,
        Want::Failed => State::Failed,
    };
    let file = job
        .download
        .as_ref()
        .filter(|_| row.want != Want::Done)
        .and_then(Work::target)
        .or_else(|| row.file.clone());
    let asked = row.to.as_ref().and_then(|t| t.name.as_deref());
    ipc::Download {
        id: row.id,
        url: row.url.clone(),
        dir: if ours { row.goal() } else { &row.dir }.to_path_buf(),
        file: match file {
            Some(f) if ours => Some(row.goal().join(moving::name_for(&f, asked))),
            file => file,
        },
        asks: row.asks,
        work: row.work.clone(),
        moving,
        page: row.referer.clone(),
        state,
        error: row.error.clone(),
        total: row.size.or(status.as_ref().and_then(|s| s.total)),
        content_type: status
            .as_ref()
            .map_or_else(|| row.content_type.clone(), |s| s.content_type.clone()),
        done: row.size.unwrap_or(status.as_ref().map_or(0, |s| s.done)),
        speed: status.as_ref().map_or(0, |s| s.speed),
        connections: match torrent.filter(|_| sharing) {
            Some(t) => t.status().peers as u32,
            None => status.as_ref().map_or(0, |s| s.connections as u32),
        },
        priority: row.priority,
        rate_limit: row.rate_limit,
        category: row.category.clone(),
        added_at: row.added_at,
        finished_at: row.finished_at.filter(|_| state == State::Done),
        position: row.position,
        retry_at: job
            .retry_at
            .filter(|_| row.want == Want::Queued)
            .map(|_| job.retry_time),
        resumable: status.as_ref().filter(|s| s.total.is_some()).map(|s| s.resumable),
        title: match (&row.video, &row.torrent) {
            (Some(v), _) => v.title.clone(),
            (_, Some(_)) => row.name.clone().or_else(|| match torrent.and_then(|t| t.info()) {
                Some(info) => Some(info.name.clone()),
                None => Magnet::read(&row.url).ok().and_then(|m| m.name),
            }),
            _ => None,
        },
        video: row.video.clone(),
        list: row.list.clone(),
        step: status.as_ref().and_then(|s| s.step),
        about: row.size.is_none() && status.as_ref().is_some_and(|s| s.about),
        note: row.note.clone(),
        to: row.to.clone().filter(|_| !ours),
        torrent: details,
        queue: row.queue,
        then: row.then,
        server: status
            .as_ref()
            .and_then(|s| s.server.as_ref().map(server_of))
            .or_else(|| row.server.clone()),
    }
}

fn server_of(s: &qldm_engine::Server) -> ipc::Server {
    ipc::Server {
        host: s.host.clone(),
        encrypted: s.encrypted,
        address: s.address,
        software: s.software.clone(),
    }
}
