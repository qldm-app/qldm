//! The list of downloads as the window shows it.

use qldm_language::t;
use std::collections::{BTreeMap, HashMap, HashSet};

use qldm_ipc::{Changes, Download, Piece, Release, Settings, State as Doing};

use crate::text::{self, Kind};

pub const COLOURS: usize = 6;
pub const REST: usize = COLOURS;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Live {
    #[default]
    Connecting,
    Yes,
    Stopped,
    Trouble(String),
}

#[derive(Default)]
pub struct State {
    pub live: Live,
    pub downloads: BTreeMap<i64, Download>,
    pub settings: Settings,
    pub release: Release,
    /// The computer is about to be switched off.
    /// Why other devices cannot connect
    pub remote_error: Option<String>,
    pub visitor: Option<Box<qldm_ipc::Visitor>>,
    pub ending: Option<qldm_ipc::plan::Ending>,
    pub pieces: HashMap<i64, Vec<Piece>>,
    pub missing: HashSet<i64>,
    colours: HashMap<i64, usize>,
}

/// The downloads that are not completed. Those of a playlist are in `lists`, not in `needs`, `next` or `paused`.
#[derive(Debug, Default, PartialEq)]
pub struct Now {
    pub needs: Vec<i64>,
    pub running: Vec<i64>,
    pub lists: Vec<Group>,
    pub next: Vec<i64>,
    pub paused: Vec<i64>,
    /// The whole queue, with playlists.
    pub queue: Vec<i64>,
    pub sharing: Vec<i64>,
    /// Completed downloads, newest first.
    pub finished: Vec<i64>,
    /// How many of them were completed today.
    pub today: usize,
}

/// A playlist or series that is not completed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub url: String,
    pub title: String,
    /// Members that are not completed, in the order of the queue.
    pub ids: Vec<i64>,
    pub last_done: Option<i64>,
    pub done: usize,
    pub queued: usize,
    pub running: usize,
    pub failed: usize,
    pub speed: u64,
    /// From 0 to 1.
    pub progress: f32,
}

impl Group {
    pub fn all(&self) -> usize {
        self.done + self.ids.len()
    }

    /// The state of the whole playlist.
    pub fn state(&self) -> Doing {
        match () {
            _ if self.ids.is_empty() => Doing::Done,
            _ if self.running > 0 => Doing::Running,
            _ if self.queued > 0 => Doing::Queued,
            _ if self.failed == self.ids.len() => Doing::Failed,
            _ => Doing::Paused,
        }
    }

    /// Such as `4 of 6 completed, 1 failed`.
    pub fn amount(&self) -> String {
        let done = t!("{} of {} completed", self.done, self.all());
        match self.failed {
            0 => done,
            n => crate::text::list([&done, &t!("{n} failed")]),
        }
    }
}

impl State {
    pub fn take(&mut self, changes: Changes) {
        if changes.all {
            self.downloads.clear();
            self.pieces.clear();
        }
        for id in &changes.removed {
            self.downloads.remove(id);
            self.missing.remove(id);
        }
        for d in changes.items {
            if d.state != Doing::Done {
                self.missing.remove(&d.id);
            }
            self.downloads.insert(d.id, d);
        }
        if let Some(status) = changes.status {
            self.release = *status.release;
            self.ending = status.ending;
            self.remote_error = status.remote_error;
            self.visitor = status.visitor;
        }
        self.live = Live::Yes;
        self.give_colours();
    }

    pub fn is_running(&self, id: i64) -> bool {
        self.downloads.get(&id).is_some_and(|d| d.state == Doing::Running)
    }

    fn give_colours(&mut self) {
        let Self {
            colours,
            downloads,
            pieces,
            ..
        } = self;
        let running = |id: &i64| downloads.get(id).is_some_and(|d| d.state == Doing::Running);
        colours.retain(|id, _| downloads.get(id).is_some_and(|d| d.state != Doing::Done));
        pieces.retain(|id, _| downloads.get(id).is_some_and(|d| d.state != Doing::Done));
        let mut taken = [false; COLOURS];
        let mut without = Vec::new();
        let mut order: Vec<&Download> = downloads.values().filter(|d| d.state == Doing::Running).collect();
        order.sort_by_key(|d| (!colours.contains_key(&d.id), in_queue(d)));
        for d in order {
            match colours.get(&d.id) {
                Some(c) if *c < COLOURS && !taken[*c] => taken[*c] = true,
                _ => without.push(d.id),
            }
        }
        for id in without {
            let free = taken.iter().position(|t| !t);
            if let Some(c) = free {
                taken[c] = true;
            }
            colours.insert(id, free.unwrap_or(REST));
        }
        debug_assert!(colours.keys().filter(|id| running(id)).count() <= downloads.len());
    }

    pub fn colour(&self, id: i64) -> Option<usize> {
        self.colours.get(&id).copied().filter(|_| self.is_running(id))
    }

    pub fn speeds(&self) -> Vec<(i64, usize, u64)> {
        let mut rest = 0;
        let mut all: Vec<_> = Vec::new();
        for d in self.downloads.values().filter(|d| d.state == Doing::Running) {
            match self.colour(d.id) {
                Some(c) if c < COLOURS => all.push((d.id, c, d.speed)),
                _ => rest += d.speed,
            }
        }
        if rest > 0 {
            all.push((0, REST, rest));
        }
        all
    }

    pub fn speed(&self) -> u64 {
        self.downloads
            .values()
            .filter(|d| d.state == Doing::Running)
            .map(|d| d.speed)
            .sum()
    }

    pub fn giving(&self) -> u64 {
        let torrents = self.downloads.values().filter_map(|d| d.torrent.as_ref());
        torrents.map(|t| t.giving).sum()
    }

    pub fn progress(&self) -> Option<u64> {
        let running = || self.downloads.values().filter(|d| d.state == Doing::Running);
        let whole: Option<u64> = running().map(|d| d.total).sum();
        let whole = whole.filter(|w| *w > 0)?;
        Some(running().map(|d| d.done).sum::<u64>() * 100 / whole)
    }

    /// The remaining times of all running downloads together, as in "about 12 min left".
    pub fn left(&self) -> Option<String> {
        let running = self.downloads.values().filter(|d| d.state == Doing::Running);
        // Rounded like the single times, so that the sum matches the column.
        let times: Vec<f64> = running
            .filter_map(crate::text::left)
            .map(crate::text::rounded)
            .collect();
        let sum = crate::text::duration(times.iter().sum());
        match times.len() {
            0 => None,
            1 => Some(t!("about {} left", sum)),
            _ => Some(t!("about {} left in total", sum)),
        }
    }

    pub fn now(&self, now: i64) -> Now {
        let mut parts = Now::default();
        let mut queue: Vec<&Download> = self.downloads.values().filter(|d| d.state != Doing::Done).collect();
        queue.sort_by_key(|d| in_queue(d));
        parts.lists = self.lists(&queue);
        parts.queue = queue
            .iter()
            .filter(|d| d.state == Doing::Queued)
            .map(|d| d.id)
            .collect();
        let hidden: HashSet<i64> = parts.lists.iter().flat_map(|g| g.ids.iter().copied()).collect();
        for d in queue {
            let part = match d.state {
                _ if d.asks => &mut parts.needs,
                _ if d.state != Doing::Running && hidden.contains(&d.id) => continue,
                Doing::Failed => &mut parts.needs,
                Doing::Running => &mut parts.running,
                Doing::Queued => &mut parts.next,
                _ => &mut parts.paused,
            };
            part.push(d.id);
        }
        let asking = |id: &&i64| self.is_running(**id);
        let held: Vec<i64> = parts.needs.iter().filter(asking).copied().collect();
        parts.running.extend(held);
        let mut finished = self.finished();
        let shared = |d: &Download| d.torrent.as_ref().is_some_and(|t| t.sharing.is_some());
        parts.sharing = finished.iter().filter(|d| shared(d)).map(|d| d.id).collect();
        finished.retain(|d| !shared(d));
        parts.today = finished
            .iter()
            .take_while(|d| text::days_ago(d.finished_at.unwrap_or(d.added_at), now) == 0)
            .count();
        parts.finished = finished.iter().map(|d| d.id).collect();
        parts
    }

    /// The part of the queue in which a download is moved: its neighbors in the list, or the whole queue for a playlist.
    pub fn beside(&self, id: i64) -> Vec<i64> {
        let now = self.now(text::now());
        if now.next.contains(&id) { now.next } else { now.queue }
    }

    /// The playlist of a download, also if it is completed.
    pub fn group_of(&self, id: i64) -> Option<Group> {
        let list = self.downloads.get(&id)?.list.as_ref()?;
        let is_member = |d: &&Download| d.list.as_ref().is_some_and(|l| l.url == list.url);
        let (done, mut rest): (Vec<&Download>, Vec<_>) = self
            .downloads
            .values()
            .filter(is_member)
            .partition(|d| d.state == Doing::Done);
        rest.sort_by_key(|d| in_queue(d));
        if !rest.is_empty() {
            return self.lists(&rest).pop();
        }
        let numbers: HashSet<u32> = done.iter().filter_map(|d| Some(d.list.as_ref()?.number)).collect();
        (numbers.len() > 1).then(|| Group {
            url: list.url.clone(),
            title: list.title.clone(),
            last_done: done.iter().max_by_key(|d| d.finished_at).map(|d| d.id),
            done: numbers.len(),
            progress: 1.0,
            ..Default::default()
        })
    }

    fn lists(&self, unfinished: &[&Download]) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut at: HashMap<&str, usize> = HashMap::new();
        // A video that is downloaded again counts once.
        let mut counted: HashSet<(usize, u32)> = HashSet::new();
        for d in unfinished {
            let Some(list) = &d.list else { continue };
            let i = *at.entry(&list.url).or_insert(groups.len());
            if i == groups.len() {
                groups.push(Group {
                    url: list.url.clone(),
                    title: list.title.clone(),
                    ..Default::default()
                });
            }
            let g = &mut groups[i];
            g.ids.push(d.id);
            counted.insert((i, list.number));
            g.queued += usize::from(d.state == Doing::Queued);
            g.running += usize::from(d.state == Doing::Running);
            g.failed += usize::from(d.state == Doing::Failed);
            g.speed += if d.state == Doing::Running { d.speed } else { 0 };
            g.progress += text::progress(d).unwrap_or(0.0);
        }
        if groups.is_empty() {
            return groups;
        }
        for d in self.downloads.values().filter(|d| d.state == Doing::Done) {
            let Some(list) = &d.list else { continue };
            if let Some(i) = at.get(list.url.as_str()) {
                let g = &mut groups[*i];
                if counted.insert((*i, list.number)) {
                    g.done += 1;
                    g.progress += 1.0;
                }
                let newest = |id: i64| self.downloads.get(&id).map(|d| d.finished_at);
                if g.last_done.is_none_or(|last| newest(last) <= newest(d.id)) {
                    g.last_done = Some(d.id);
                }
            }
        }
        groups.retain(|g| g.all() > 1);
        for g in &mut groups {
            g.progress /= g.all() as f32;
        }
        groups
    }

    pub fn finished(&self) -> Vec<&Download> {
        let mut all: Vec<&Download> = self.downloads.values().filter(|d| d.state == Doing::Done).collect();
        all.sort_by_key(|d| std::cmp::Reverse((d.finished_at.unwrap_or(d.added_at), d.id)));
        all
    }

    pub fn library(&self, kind: Option<Kind>, words: &str, order: Order, now: i64) -> Vec<(String, Vec<i64>)> {
        let mut found = self.finished();
        found.retain(|d| kind.is_none_or(|k| k.covers(Kind::of_download(d))) && fits(d, words));
        match order {
            Order::Newest => {}
            Order::Name => found.sort_by_cached_key(|d| text::name(d).to_lowercase()),
            Order::Largest => found.sort_by_key(|d| std::cmp::Reverse(d.done)),
        }
        let mut days: Vec<(String, Vec<i64>)> = Vec::new();
        for d in found {
            let day = match order {
                Order::Newest => text::day(d.finished_at.unwrap_or(d.added_at), now),
                _ => String::new(),
            };
            match days.last_mut() {
                Some((last, ids)) if *last == day => ids.push(d.id),
                _ => days.push((day, vec![d.id])),
            }
        }
        days
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Newest,
    Name,
    Largest,
}

fn in_queue(d: &Download) -> (i32, i64, i64) {
    (-d.priority, d.position, d.id)
}

pub fn fits(d: &Download, words: &str) -> bool {
    if words.trim().is_empty() {
        return true;
    }
    let all = format!("{} {}", text::name(d), text::source(d)).to_lowercase();
    words.to_lowercase().split_whitespace().all(|w| all.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn download(id: i64, state: &str) -> Download {
        serde_json::from_value(json!({
            "id": id, "url": format!("https://a.org/file{id}.zip"), "dir": "C:\\", "state": state, "done": 10, "total": 100,
            "speed": if state == "running" { 10 } else { 0 }, "connections": 1, "priority": 0, "rate_limit": 0,
            "added_at": 1000 + id, "position": id,
        }))
        .unwrap()
    }

    fn changes(items: Vec<Download>) -> Changes {
        let (removed, status) = (Vec::new(), None);
        Changes {
            revision: 1,
            all: false,
            more: false,
            items,
            removed,
            status,
            stopping: false,
        }
    }

    #[test]
    fn a_running_download_keeps_its_colour() {
        let mut s = State::default();
        s.take(changes(vec![
            download(1, "running"),
            download(2, "running"),
            download(3, "queued"),
        ]));
        assert_eq!((s.colour(1), s.colour(2), s.colour(3)), (Some(0), Some(1), None));
        s.take(changes(vec![download(1, "done"), download(3, "running")]));
        assert_eq!((s.colour(1), s.colour(2), s.colour(3)), (None, Some(1), Some(0)));
        s.take(changes(vec![download(2, "paused")]));
        assert_eq!(s.colour(2), None);
        s.take(changes(vec![download(2, "running")]));
        assert_eq!((s.colour(2), s.colour(3)), (Some(1), Some(0)));
    }

    #[test]
    fn the_time_left_is_the_sum_of_the_single_times() {
        let mut s = State::default();
        assert_eq!(s.left(), None);
        s.take(changes(vec![download(1, "running"), download(2, "queued")]));
        assert_eq!(s.left().unwrap(), "about 9 s left");
        let minutes = |id, minutes: f64| Download {
            total: Some((minutes * 600.0) as u64),
            done: 0,
            speed: 10,
            ..download(id, "running")
        };
        // Shown as 11, 3 and 4 min
        s.take(changes(vec![minutes(1, 11.4), minutes(2, 3.4), minutes(3, 4.4)]));
        assert_eq!(s.left().unwrap(), "about 18 min left in total");
    }

    #[test]
    fn beyond_six_they_share_one() {
        let mut s = State::default();
        s.take(changes((1..=9).map(|i| download(i, "running")).collect()));
        assert_eq!(
            (s.colour(6), s.colour(7), s.colour(9)),
            (Some(5), Some(REST), Some(REST))
        );
        let speeds = s.speeds();
        assert_eq!((speeds.len(), speeds[6]), (7, (0, REST, 30)));
        assert_eq!((s.speed(), s.left()), (90, Some("about 1 min left in total".into())));
        s.take(changes(vec![download(2, "done")]));
        assert_eq!([7, 8, 9].iter().filter(|i| s.colour(**i) == Some(1)).count(), 1);
    }

    #[test]
    fn the_parts_of_now() {
        let mut s = State::default();
        let mut asks = download(5, "running");
        asks.asks = true;
        let mut first = download(4, "queued");
        first.priority = 1;
        let items = vec![
            download(1, "failed"),
            download(2, "running"),
            download(3, "queued"),
            first,
            asks,
        ];
        s.take(changes(items));
        let mut old = download(6, "done");
        old.finished_at = Some(5000);
        s.take(changes(vec![old, download(7, "paused")]));
        let now = s.now(5000 + 40 * 86400);
        assert_eq!((now.needs, now.running), (vec![1, 5], vec![2, 5]));
        assert_eq!((now.next, now.paused), (vec![4, 3], vec![7]));
        assert_eq!((now.finished, now.today), (vec![6], 0));
        assert_eq!(s.now(5000).today, 1);
        let mut shared = download(8, "done");
        let torrent = json!({"hash": "0", "sharing": "until_enough", "giving": 5});
        shared.torrent = serde_json::from_value(torrent).unwrap();
        s.take(changes(vec![shared]));
        let now = s.now(5000);
        assert_eq!((now.sharing, now.finished, s.giving()), (vec![8], vec![6], 5));
    }

    #[test]
    fn all_completed_downloads_are_listed() {
        let mut s = State::default();
        let done = |id: i64, at| Download {
            finished_at: Some(at),
            ..download(id, "done")
        };
        let day = 86400;
        let old = (1..=30).map(|i| done(i, i));
        s.take(changes(old.chain((31..=50).map(|i| done(i, 40 * day + i))).collect()));
        let now = s.now(40 * day + 100);
        assert_eq!((now.finished.len(), now.today), (50, 20));
        assert_eq!((now.finished[0], now.finished[49]), (50, 1));
    }

    #[test]
    fn a_playlist_is_one_group() {
        let mut s = State::default();
        let member = |id, state: &str, list: &str| {
            let list = qldm_ipc::video::InList {
                url: format!("https://a.org/{list}"),
                title: list.into(),
                number: id as u32,
                ..Default::default()
            };
            Download {
                list: Some(list),
                finished_at: Some(id),
                ..download(id, state)
            }
        };
        s.take(changes(vec![
            member(1, "done", "waves"),
            member(2, "running", "waves"),
            download(3, "queued"),
            member(4, "queued", "waves"),
            member(5, "failed", "waves"),
            member(6, "queued", "alone"),
            download(7, "paused"),
        ]));
        let now = s.now(0);
        let g = &now.lists[0];
        assert_eq!((now.lists.len(), &*g.title, g.all(), g.done), (1, "waves", 4, 1));
        assert_eq!((g.running, g.queued, g.failed, g.speed), (1, 1, 1, 10));
        assert_eq!((&g.ids, g.last_done), (&vec![2, 4, 5], Some(1)));
        assert!((g.progress - 1.3 / 4.0).abs() < 1e-6, "{}", g.progress);
        assert_eq!(
            (g.state(), g.amount()),
            (Doing::Running, "1 of 4 completed, 1 failed".into())
        );
        assert_eq!(s.group_of(1).as_ref(), Some(g));
        assert_eq!((s.group_of(3), s.group_of(6)), (None, None));
        assert_eq!((now.needs, now.running), (vec![], vec![2]));
        assert_eq!((now.next, now.paused, now.queue), (vec![3, 6], vec![7], vec![3, 4, 6]));
        s.take(changes([2, 4, 5].map(|id| member(id, "done", "waves")).into()));
        assert!(s.now(0).lists.is_empty());
        let done = s.group_of(1).unwrap();
        assert_eq!((done.state(), done.all(), done.last_done), (Doing::Done, 4, Some(5)));
        let mut again = member(8, "running", "waves");
        again.list.as_mut().unwrap().number = 2;
        s.take(changes(vec![again]));
        assert_eq!(s.now(0).lists[0].amount(), "3 of 4 completed");
    }

    #[test]
    fn the_library_by_day_kind_and_words() {
        let mut s = State::default();
        let at = |id, days: i64| Download {
            finished_at: Some(100 * 86400 - days * 86400),
            ..download(id, "done")
        };
        s.take(changes(vec![at(1, 0), at(2, 1), at(3, 1)]));
        let now = 100 * 86400;
        let days = s.library(None, "", Order::Newest, now);
        assert_eq!(days, [("Today".into(), vec![1]), ("Yesterday".into(), vec![3, 2])]);
        assert_eq!(
            s.library(Some(Kind::Archive), "A.ORG file2", Order::Newest, now).len(),
            1
        );
        assert!(s.library(Some(Kind::Video), "", Order::Newest, now).is_empty());
        assert_eq!(s.library(None, "", Order::Name, now), [(String::new(), vec![1, 2, 3])]);
    }
}
