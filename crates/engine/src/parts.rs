//! Downloads streams that consist of many parts (HLS, DASH).

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::hls::{self, Part, Playlist};
use crate::job::{Meter, on_a_thread, part_of, read_at, rename_patiently, state_of, write_at};
use crate::net::{self, Fail};
use crate::server::{self, Server};
use crate::{Hosts, Limit, Locate, Request, Source, Unfound};

#[derive(Clone)]
pub struct Parts {
    pub target: std::path::PathBuf,
    pub locate: Arc<dyn Locate>,
    pub connections: usize,
    pub limit: Limit,
    pub global: Limit,
    pub hosts: Hosts,
    pub section: Option<Section>,
}

/// Downloads only the segments of a part of the video.
#[derive(Clone)]
pub struct Section {
    /// In seconds
    pub from: f64,
    pub to: f64,
    /// Called before the download with the time at which the first segment begins.
    pub begins: Arc<dyn Fn(f64) -> std::io::Result<()> + Send + Sync>,
}

/// Segments of a playlist are often a little longer or shorter than stated.
const MARGIN: f64 = 0.5;

/// The segments between two times, with the headers they need, and the time at which they begin.
pub fn select(parts: Vec<Part>, from: f64, to: f64) -> (Vec<Part>, f64) {
    let is_header = |p: &Part| p.seconds <= 0.0;
    let has_times = parts.iter().filter(|p| is_header(p)).count() * 2 <= parts.len();
    if !has_times {
        return (parts, 0.0);
    }
    let (mut at, mut begins) = (0.0, None);
    let mut chosen = Vec::new();
    let mut header = None;
    for part in &parts {
        if is_header(part) {
            header = Some(part.clone());
            continue;
        }
        let end = at + part.seconds;
        if end > from - MARGIN && at < to + MARGIN {
            begins.get_or_insert(at);
            chosen.extend(header.take());
            chosen.push(part.clone());
        }
        at = end;
    }
    match begins {
        Some(begins) => (chosen, begins),
        None => (parts, 0.0),
    }
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub speed: AtomicU64,
    pub connections: AtomicUsize,
    pub server: Mutex<Option<Server>>,
}

#[derive(Debug, PartialEq)]
pub enum PartsEnd {
    Stopped,
    Failed { why: String, may_pass: bool },
}

/// Saved state, used to resume after a restart.
#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32,
    shape: String,
    parts: usize,
    bytes: u64,
    last: u64,
}

const VERSION: u32 = 1;
const USUAL: usize = 8;
const MOST_FRUITLESS: u32 = 6;
const LONGEST_PART: u64 = 256 * 1024 * 1024;
/// Limit for parts held in memory until the preceding ones are written.
const MOST_WAITING: u64 = 32 * 1024 * 1024;
const LONGEST_LIST: usize = 32 * 1024 * 1024;
const SAVE_EVERY: Duration = Duration::from_secs(2);

struct List {
    request: Request,
    parts: Vec<Part>,
    age: u32,
}

struct State {
    list: Arc<List>,
    next: usize,
    written: usize,
    ready: BTreeMap<usize, Vec<u8>>,
    waiting: u64,
    refused: Option<(u32, String)>,
    failed: Option<(String, bool)>,
}

struct Shared {
    job: Parts,
    owner: crate::hosts::Owner,
    agent: ureq::Agent,
    state: Mutex<State>,
    changed: Condvar,
    closed: AtomicBool,
    keys: Mutex<HashMap<String, [u8; 16]>>,
    progress: Arc<Progress>,
}

fn failed(why: impl Into<String>, may_pass: bool) -> PartsEnd {
    PartsEnd::Failed {
        why: why.into(),
        may_pass,
    }
}

pub fn fetch_parts(job: &Parts, progress: &Arc<Progress>, stopped: &dyn Fn() -> bool) -> Result<u64, PartsEnd> {
    if !part_of(&job.target).exists()
        && let Ok(m) = std::fs::metadata(&job.target)
    {
        let _ = std::fs::remove_file(state_of(&job.target));
        progress.done.store(m.len(), SeqCst);
        progress.total.store(m.len(), SeqCst);
        return Ok(m.len());
    }
    let agent = net::agent();
    let (list, begins) = find(job, &agent, false, 0, stopped)?;
    if let Some(section) = &job.section {
        (section.begins)(begins).map_err(|e| failed(e.to_string(), false))?;
    }
    let part = part_of(&job.target);
    let disk = |e: std::io::Error| failed(format!("{}: {e}", part.display()), false);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&part)
        .map_err(disk)?;
    let shape = shape(&list.parts);
    let journal = std::fs::read(state_of(&job.target))
        .ok()
        .and_then(|b| serde_json::from_slice::<Journal>(&b).ok())
        .filter(|j| j.version == VERSION && j.shape == shape && j.parts > 0 && j.parts <= list.parts.len())
        .filter(|j| j.last <= j.bytes && file.metadata().is_ok_and(|m| m.len() >= j.bytes));
    let list = Arc::new(list);
    if let Some(j) = &journal {
        match gather(job, &agent, &file, list.clone(), &shape, Some(j), progress, stopped) {
            Err(End::Changed) => {}
            Err(End::Over(e)) => return Err(e),
            Ok(size) => return finish(job, file, size).map_err(disk),
        }
    }
    match gather(job, &agent, &file, list, &shape, None, progress, stopped) {
        Err(End::Changed) => Err(failed("the video keeps changing on the server", false)),
        Err(End::Over(e)) => Err(e),
        Ok(size) => finish(job, file, size).map_err(disk),
    }
}

fn finish(job: &Parts, file: File, size: u64) -> std::io::Result<u64> {
    file.sync_all()?;
    drop(file);
    rename_patiently(&part_of(&job.target), &job.target)?;
    let _ = std::fs::remove_file(state_of(&job.target));
    Ok(size)
}

enum End {
    Over(PartsEnd),
    Changed,
}

#[allow(clippy::too_many_arguments)]
fn gather(
    job: &Parts,
    agent: &ureq::Agent,
    file: &File,
    list: Arc<List>,
    shape_before: &str,
    journal: Option<&Journal>,
    progress: &Arc<Progress>,
    stopped: &dyn Fn() -> bool,
) -> Result<u64, End> {
    let disk = |e: std::io::Error| End::Over(failed(format!("{}: {e}", part_of(&job.target).display()), false));
    let compared = journal.map(|j| j.parts - 1);
    let (mut bytes, mut last) = journal.map_or((0, 0), |j| (j.bytes, j.last));
    file.set_len(bytes).map_err(disk)?;
    let total = list.parts.len();
    let seconds: f64 = list.parts.iter().map(|p| p.seconds).sum();
    let mut seconds_there: f64 = list.parts[..journal.map_or(0, |j| j.parts)]
        .iter()
        .map(|p| p.seconds)
        .sum();
    progress.done.store(bytes, SeqCst);
    let first = compared.unwrap_or(0);
    let shared = Arc::new(Shared {
        owner: crate::hosts::Owner::new(),
        job: job.clone(),
        agent: agent.clone(),
        state: Mutex::new(State {
            list,
            next: first,
            written: first,
            ready: BTreeMap::new(),
            waiting: 0,
            refused: None,
            failed: None,
        }),
        changed: Condvar::new(),
        closed: AtomicBool::new(false),
        keys: Mutex::default(),
        progress: progress.clone(),
    });
    let _closer = Closer(shared.clone());
    let wanted = if job.connections == 0 { USUAL } else { job.connections };
    for i in 0..wanted.min(total - first) {
        let shared = shared.clone();
        thread::spawn(move || work(&shared, i == 0));
    }
    let mut meter = Meter::new();
    let mut saved = (journal.map_or(0, |j| j.parts), Instant::now());
    let mut renewals = 0;
    loop {
        let (at, part, seconds_of_it) = {
            let mut s = shared.state.lock().unwrap();
            let got = loop {
                if s.written == total {
                    break None;
                }
                let at = s.written;
                if let Some(part) = s.ready.remove(&at) {
                    s.waiting -= part.len() as u64;
                    break Some((at, part, s.list.parts[at].seconds));
                }
                if stopped() {
                    drop(s);
                    progress.done.store(bytes, SeqCst);
                    save(job, file, shape_before, saved.0, bytes, last).map_err(disk)?;
                    return Err(End::Over(PartsEnd::Stopped));
                }
                if let Some((why, may_pass)) = s.failed.take() {
                    drop(s);
                    progress.done.store(bytes, SeqCst);
                    save(job, file, shape_before, saved.0, bytes, last).map_err(disk)?;
                    return Err(End::Over(failed(why, may_pass)));
                }
                if let Some((age, why)) = s.refused.clone() {
                    renewals += 1;
                    if renewals > 2 {
                        s.failed = Some((why, false));
                        continue;
                    }
                    drop(s);
                    let (new, _) = find(job, agent, true, age + 1, stopped).map_err(End::Over)?;
                    if shape(&new.parts) != shape_before {
                        return Err(End::Changed);
                    }
                    s = shared.state.lock().unwrap();
                    s.list = Arc::new(new);
                    s.refused = None;
                    shared.changed.notify_all();
                    continue;
                }
                let seen = progress.done.load(SeqCst);
                progress.speed.store(meter.add(seen), SeqCst);
                s = shared.changed.wait_timeout(s, Duration::from_millis(100)).unwrap().0;
            };
            match got {
                Some(got) => got,
                None => break,
            }
        };
        if compared == Some(at) {
            let mut old = vec![0; last as usize];
            read_at(file, &mut old, bytes - last).map_err(disk)?;
            progress.done.fetch_sub(part.len() as u64, SeqCst);
            if old != part {
                return Err(End::Changed);
            }
        } else {
            write_at(file, &part, bytes).map_err(disk)?;
            (bytes, last) = (bytes + part.len() as u64, part.len() as u64);
            seconds_there += seconds_of_it;
            renewals = 0;
        }
        if seconds > 0.0 && seconds_there > 0.0 {
            let estimate = bytes as f64 * (seconds / seconds_there).max(1.0);
            progress.total.store(estimate as u64, SeqCst);
        }
        shared.state.lock().unwrap().written = at + 1;
        shared.changed.notify_all();
        saved.0 = at + 1;
        if saved.1.elapsed() >= SAVE_EVERY {
            save(job, file, shape_before, saved.0, bytes, last).map_err(disk)?;
            saved.1 = Instant::now();
        }
    }
    progress.done.store(bytes, SeqCst);
    progress.total.store(bytes, SeqCst);
    Ok(bytes)
}

struct Closer(Arc<Shared>);

impl Drop for Closer {
    fn drop(&mut self) {
        self.0.closed.store(true, SeqCst);
        self.0.changed.notify_all();
        self.0.progress.connections.store(0, SeqCst);
        self.0.progress.speed.store(0, SeqCst);
    }
}

fn save(job: &Parts, file: &File, shape: &str, parts: usize, bytes: u64, last: u64) -> std::io::Result<()> {
    if parts == 0 {
        return Ok(());
    }
    crate::faults::sync(file)?;
    let journal = Journal {
        version: VERSION,
        shape: shape.into(),
        parts,
        bytes,
        last,
    };
    write_whole(&state_of(&job.target), &serde_json::to_vec(&journal)?)?;
    crate::faults::at("parts-saved");
    Ok(())
}

/// Writes a temporary file and renames it, so that the file is never incomplete.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut out = File::create(&tmp)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&tmp, path)
}

/// Identifies the list of parts independently of expiring URLs.
fn shape(parts: &[Part]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(format!("{:.3} {:?} {};", p.seconds, p.range, p.key.is_some()));
    }
    h.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn find(
    job: &Parts,
    agent: &ureq::Agent,
    fresh: bool,
    age: u32,
    stopped: &dyn Fn() -> bool,
) -> Result<(List, f64), PartsEnd> {
    let (locate, agent) = (job.locate.clone(), agent.clone());
    let look = move || {
        let mut source = locate.locate(fresh)?;
        if let Some(parts) = source.parts.take() {
            let request = Request::default().at(source);
            return Ok(List { request, parts, age });
        }
        load(&agent, source, age)
    };
    match on_a_thread(stopped, look) {
        None => Err(PartsEnd::Stopped),
        Some(Ok(list)) if list.parts.is_empty() => Err(failed("the video has no segments", false)),
        Some(Ok(mut list)) => {
            let mut begins = 0.0;
            if let Some(s) = &job.section {
                (list.parts, begins) = select(list.parts, s.from, s.to);
            }
            Ok((list, begins))
        }
        Some(Err(Unfound { why, may_pass })) => Err(failed(why, may_pass)),
    }
}

fn load(agent: &ureq::Agent, source: Source, age: u32) -> Result<List, Unfound> {
    let mut request = Request::default().at(source);
    for _ in 0..2 {
        let (url, _, body) = net::whole(agent, &request.url, &request, None).map_err(unfound)?;
        let mut text = Vec::new();
        let read = body.take(LONGEST_LIST as u64).read_to_end(&mut text);
        read.map_err(|e| unfound(Fail::Again(e.to_string())))?;
        let playlist = hls::parse(&String::from_utf8_lossy(&text), &url);
        match playlist.map_err(|e| unfound(Fail::Invalid(e)))? {
            Playlist::Parts(parts) => return Ok(List { request, parts, age }),
            Playlist::Variants(mut v) => {
                v.sort_by_key(|(bandwidth, _)| *bandwidth);
                request = towards(&request, &v.pop().unwrap_or_default().1);
            }
        }
    }
    Err(unfound(Fail::Invalid("the playlist contains no video".into())))
}

fn unfound(f: Fail) -> Unfound {
    Unfound {
        why: f.to_string(),
        may_pass: matches!(f, Fail::Again(_) | Fail::Busy(..)),
    }
}

fn towards(request: &Request, url: &str) -> Request {
    let origin = |u: &str| url::Url::parse(u).map(|u| u.origin()).ok();
    let same = origin(&request.url).is_some_and(|o| Some(o) == origin(url));
    Request {
        url: url.into(),
        cookie: request.cookie.clone().filter(|_| same),
        ..request.clone()
    }
}

fn work(shared: &Shared, first: bool) {
    let closed = || shared.closed.load(SeqCst);
    let mut slot: Option<crate::hosts::Slot> = None;
    while !closed() {
        let (at, list) = {
            let mut s = shared.state.lock().unwrap();
            loop {
                if closed() || s.next >= s.list.parts.len() || s.failed.is_some() {
                    return;
                }
                if s.waiting < MOST_WAITING && s.refused.is_none() {
                    break;
                }
                s = shared.changed.wait_timeout(s, Duration::from_millis(200)).unwrap().0;
            }
            s.next += 1;
            (s.next - 1, s.list.clone())
        };
        let mut list = list;
        let mut tries = 0;
        let part = loop {
            let host = net::host_of(&list.parts[at].url);
            if slot.as_ref().is_none_or(|s| s.host != host)
                || (!first && slot.as_ref().is_some_and(|s| shared.job.hosts.is_wanted(s)))
            {
                drop(slot.take());
                slot = if first {
                    shared.job.hosts.take(&host, shared.owner, closed)
                } else {
                    loop {
                        match shared.job.hosts.try_take(&host, shared.owner) {
                            None if !closed() => thread::sleep(Duration::from_millis(100)),
                            slot => break slot,
                        }
                    }
                };
            }
            if closed() {
                return;
            }
            shared.progress.connections.fetch_add(1, SeqCst);
            let mut counted = 0;
            let got = fetch(shared, &list, at, &mut counted);
            if !closed() {
                shared.progress.connections.fetch_sub(1, SeqCst);
            }
            let fail = match got {
                Ok(part) => break part,
                Err(f) => f,
            };
            if closed() {
                return;
            }
            shared.progress.done.fetch_sub(counted, SeqCst);
            tries += 1;
            let mut s = shared.state.lock().unwrap();
            match &fail {
                Fail::Refused(_) => {
                    if s.list.age == list.age {
                        s.refused = Some((list.age, fail.to_string()));
                        shared.changed.notify_all();
                    }
                    while s.refused.is_some() && s.failed.is_none() && !closed() {
                        s = shared.changed.wait_timeout(s, Duration::from_millis(200)).unwrap().0;
                    }
                    list = s.list.clone();
                }
                Fail::Invalid(why) => s.failed = Some((why.clone(), false)),
                Fail::Changed => s.failed = Some((fail.to_string(), false)),
                Fail::Again(_) | Fail::Busy(..) if tries >= MOST_FRUITLESS => s.failed = Some((fail.to_string(), true)),
                Fail::Again(_) | Fail::Busy(..) => {
                    drop(s);
                    let asked = if let Fail::Busy(_, Some(wait)) = &fail {
                        *wait
                    } else {
                        Duration::ZERO
                    };
                    let until = Instant::now() + asked.max(Duration::from_millis(500 << tries.min(5)));
                    while Instant::now() < until && !closed() {
                        thread::sleep(Duration::from_millis(50));
                    }
                    continue;
                }
            }
            if s.failed.is_some() {
                shared.changed.notify_all();
                return;
            }
        };
        let mut s = shared.state.lock().unwrap();
        s.waiting += part.len() as u64;
        s.ready.insert(at, part);
        shared.changed.notify_all();
    }
}

fn fetch(shared: &Shared, list: &List, at: usize, counted: &mut u64) -> Result<Vec<u8>, Fail> {
    let part = &list.parts[at];
    let request = towards(&list.request, &part.url);
    let (url, len, mut body) = net::whole(&shared.agent, &part.url, &request, part.range)?;
    *shared.progress.server.lock().unwrap() = Some(Server {
        host: net::host_of(&url),
        encrypted: url.starts_with("https:"),
        address: server::asked(),
        software: None,
    });
    let len = part.range.map(|(_, len)| len).or(len);
    if len.is_some_and(|l| l > LONGEST_PART) {
        return Err(Fail::Invalid("a video segment is too large".into()));
    }
    let mut bytes = Vec::with_capacity(len.unwrap_or(1 << 20) as usize);
    let mut buf = vec![0; 128 * 1024];
    let closed = || shared.closed.load(SeqCst);
    loop {
        let room = net::read_size(buf.len(), &shared.job.global, &shared.job.limit);
        let n = body.read(&mut buf[..room]).map_err(|e| Fail::Again(e.to_string()))?;
        if n == 0 {
            break;
        }
        if closed() || !shared.job.global.charge(&shared.job.limit, n, closed) {
            return Err(Fail::Again("stopped".into()));
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() as u64 > LONGEST_PART {
            return Err(Fail::Invalid("a video segment is too large".into()));
        }
        *counted += n as u64;
        shared.progress.done.fetch_add(n as u64, SeqCst);
    }
    if len.is_some_and(|l| l != bytes.len() as u64) {
        return Err(Fail::Again("a video segment is incomplete".into()));
    }
    let Some(key) = &part.key else { return Ok(bytes) };
    let known = shared.keys.lock().unwrap().get(&key.url).copied();
    let secret = match known {
        Some(secret) => secret,
        None => {
            let request = towards(&list.request, &key.url);
            let (_, _, body) = net::whole(&shared.agent, &key.url, &request, None)?;
            let mut secret = Vec::new();
            body.take(17)
                .read_to_end(&mut secret)
                .map_err(|e| Fail::Again(e.to_string()))?;
            let secret = <[u8; 16]>::try_from(secret)
                .map_err(|_| Fail::Invalid("the server did not send the decryption key".into()))?;
            shared.keys.lock().unwrap().insert(key.url.clone(), secret);
            secret
        }
    };
    let clear = decrypt(&secret, &key.iv, bytes).ok_or_else(|| Fail::Again("a video segment is damaged".into()))?;
    shared.progress.done.fetch_sub(*counted - clear.len() as u64, SeqCst);
    *counted = clear.len() as u64;
    Ok(clear)
}

fn decrypt(key: &[u8; 16], iv: &[u8; 16], mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    use aws_lc_rs::cipher::{AES_128, DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey};
    let key = PaddedBlockDecryptingKey::cbc_pkcs7(UnboundCipherKey::new(&AES_128, key).ok()?).ok()?;
    let len = key.decrypt(&mut bytes, DecryptionContext::Iv128(iv.into())).ok()?.len();
    bytes.truncate(len);
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_of_a_section() {
        let part = |url: &str, seconds| Part {
            url: url.into(),
            range: None,
            seconds,
            key: None,
        };
        let names = |parts: &[Part]| parts.iter().map(|p| p.url.clone()).collect::<String>();
        let all: Vec<Part> = [("H", 0.0), ("a", 4.0), ("b", 4.0), ("I", 0.0), ("c", 4.0), ("d", 4.0)]
            .map(|(url, seconds)| part(url, seconds))
            .into();
        let chosen = |from, to| {
            let (parts, begins) = select(all.clone(), from, to);
            (names(&parts), begins)
        };
        assert_eq!(chosen(5.0, 6.0), ("Hb".into(), 4.0));
        assert_eq!(chosen(5.0, 9.0), ("HbIc".into(), 4.0));
        assert_eq!(chosen(13.0, 99.0), ("Id".into(), 12.0));
        assert_eq!(chosen(0.0, 1.0), ("Ha".into(), 0.0));
        assert_eq!(chosen(50.0, 60.0), ("HabIcd".into(), 0.0), "outside of the video");
        let unknown = vec![part("a", 0.0), part("b", 0.0)];
        assert_eq!(select(unknown.clone(), 1.0, 2.0), (unknown, 0.0));
    }
}
