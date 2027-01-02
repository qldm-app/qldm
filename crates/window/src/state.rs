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
    pub invited: Option<Box<qldm_ipc::Invited>>,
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
    /// Completed members, in the order of the playlist.
    pub completed: Vec<i64>,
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

/// A row of a list in which the downloads of a playlist are together
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Line {
    One(i64),
    Group(Pack),
    Season(String, u32),
    Member(i64),
}

/// The downloads of a playlist that a list shows
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pack {
    pub url: String,
    pub ids: Vec<i64>,
    /// The one whose place in the list the playlist takes.
    pub first: i64,
    pub is_open: bool,
}

impl Line {
    /// The download of a row
    pub fn id(&self) -> Option<i64> {
        match self {
            Line::One(id) | Line::Member(id) => Some(*id),
            _ => None,
        }
    }

    /// All downloads in the order of the rows, also those of closed playlists.
    pub fn all(lines: &[Line]) -> Vec<i64> {
        let ids = lines.iter().flat_map(|line| match line {
            Line::One(id) => std::slice::from_ref(id),
            Line::Group(pack) => &pack.ids,
            _ => &[],
        });
        ids.copied().collect()
    }
}

/// A playlist as if it were one download, for sorting and for the columns of the table
pub fn whole(members: &[&Download]) -> Download {
    let mut d = members[0].clone();
    let unfinished = || members.iter().filter(|d| d.state != Doing::Done);
    let has = |state: Doing| members.iter().any(|d| d.state == state);
    let states = [Doing::Running, Doing::Queued, Doing::Paused, Doing::Failed];
    d.id = 0;
    d.state = states.into_iter().find(|s| has(*s)).unwrap_or(Doing::Done);
    d.to = Some(qldm_ipc::Destination {
        name: d.list.as_ref().map(|l| l.title.clone()),
        ..Default::default()
    });
    (d.file, d.video, d.step, d.error, d.retry_at) = (None, None, None, None, None);
    (d.asks, d.moving) = (false, false);
    d.total = members
        .iter()
        .map(|d| d.total.or((d.state == Doing::Done).then_some(d.done)))
        .sum();
    d.done = members.iter().map(|d| d.done).sum();
    d.speed = members
        .iter()
        .filter(|d| d.state == Doing::Running)
        .map(|d| d.speed)
        .sum();
    d.connections = members.iter().map(|d| d.connections).sum();
    d.priority = unfinished().map(|d| d.priority).max().unwrap_or_default();
    d.position = unfinished().map(|d| d.position).min().unwrap_or_default();
    d.added_at = members.iter().map(|d| d.added_at).max().unwrap_or_default();
    d.finished_at = members.iter().filter_map(|d| d.finished_at).max();
    if d.state != Doing::Done {
        d.finished_at = None;
    }
    d
}

impl State {
    /// The playlists with several downloads, by their address
    pub fn playlists(&self) -> HashMap<&str, Vec<&Download>> {
        let mut all: HashMap<&str, Vec<&Download>> = HashMap::new();
        for d in self.downloads.values() {
            if let Some(list) = &d.list {
                all.entry(&list.url).or_default().push(d);
            }
        }
        // A video that is downloaded again counts once.
        let number = |d: &&Download| d.list.as_ref().map(|l| l.number);
        all.retain(|_, members| members.iter().any(|d| number(d) != number(&members[0])));
        all
    }

    /// Puts the downloads of each playlist together, at the place of the first of them in `ids`. They are in the order
    /// of the playlist, or in that of `ids` if `is_sorted`.
    pub fn gathered(&self, ids: &[i64], is_sorted: bool, is_open: impl Fn(&str) -> bool) -> Vec<Line> {
        let playlists = self.playlists();
        let mut packs: HashMap<&str, Vec<&Download>> = HashMap::new();
        let member = |id: &i64| {
            let d = self.downloads.get(id)?;
            let (url, _) = playlists.get_key_value(d.list.as_ref()?.url.as_str())?;
            Some((*url, d))
        };
        for (url, d) in ids.iter().filter_map(member) {
            packs.entry(url).or_default().push(d);
        }
        let mut lines = Vec::with_capacity(ids.len());
        for id in ids {
            let Some((url, _)) = member(id) else {
                lines.push(Line::One(*id));
                continue;
            };
            let Some(mut members) = packs.remove(url) else {
                continue;
            };
            if !is_sorted {
                members.sort_by_key(|d| in_playlist(d));
            }
            let open = is_open(url);
            lines.push(Line::Group(Pack {
                url: url.into(),
                ids: members.iter().map(|d| d.id).collect(),
                first: *id,
                is_open: open,
            }));
            if !open {
                continue;
            }
            let season = |d: &Download| d.list.as_ref().and_then(|l| l.season);
            let all = &playlists[url];
            let has_seasons = !is_sorted && all.iter().any(|d| season(d) != season(all[0]));
            let mut last = None;
            for d in members {
                if let Some(season) = season(d).filter(|s| has_seasons && last != Some(*s)) {
                    lines.push(Line::Season(url.into(), season));
                    last = Some(season);
                }
                lines.push(Line::Member(d.id));
            }
        }
        lines
    }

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
            self.invited = status.invited;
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
        // The completed ones of a playlist are in its row.
        let listed: HashSet<&str> = parts.lists.iter().map(|g| g.url.as_str()).collect();
        let is_listed = |d: &Download| d.list.as_ref().is_some_and(|l| listed.contains(l.url.as_str()));
        finished.retain(|d| !shared(d) && !is_listed(d));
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
        let mut completed = done.clone();
        completed.sort_by_key(|d| in_playlist(d));
        let numbers: HashSet<u32> = done.iter().filter_map(|d| Some(d.list.as_ref()?.number)).collect();
        (numbers.len() > 1).then(|| Group {
            url: list.url.clone(),
            title: list.title.clone(),
            last_done: done.iter().max_by_key(|d| d.finished_at).map(|d| d.id),
            completed: completed.iter().map(|d| d.id).collect(),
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
                g.completed.push(d.id);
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
            g.completed.sort_by_key(|id| self.downloads.get(id).map(in_playlist));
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
        // The downloads of a playlist take the place of the whole playlist.
        let playlists = self.playlists();
        let wholes: HashMap<&str, Download> = playlists.iter().map(|(url, all)| (*url, whole(all))).collect();
        let of = |d: &&Download| d.list.as_ref().and_then(|l| wholes.get(l.url.as_str()));
        match order {
            Order::Newest => {}
            Order::Name => found.sort_by_cached_key(|d| text::name(of(d).unwrap_or(d)).to_lowercase()),
            Order::Largest => found.sort_by_key(|d| std::cmp::Reverse(of(d).unwrap_or(d).done)),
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

/// The place in the playlist
fn in_playlist(d: &Download) -> (u32, u32, i64) {
    let place = |l: &qldm_ipc::video::InList| (l.season.unwrap_or_default(), l.number, d.id);
    d.list.as_ref().map_or((0, 0, d.id), place)
}

pub fn fits(d: &Download, words: &str) -> bool {
    if words.trim().is_empty() {
        return true;
    }
    let list = d.list.as_ref().map_or("", |l| &l.title);
    let all = format!("{} {} {list}", text::name(d), text::source(d)).to_lowercase();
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
    fn the_downloads_of_a_playlist_are_together() {
        let mut s = State::default();
        let member = |id: i64, number: u32, season: Option<u32>, list: &str| Download {
            list: Some(qldm_ipc::video::InList {
                url: list.into(),
                title: list.into(),
                number,
                season,
                ..Default::default()
            }),
            ..download(id, "done")
        };
        s.take(changes(vec![
            download(1, "done"),
            member(2, 2, Some(1), "waves"),
            member(3, 1, Some(1), "waves"),
            download(4, "done"),
            member(5, 3, Some(2), "waves"),
            member(6, 1, None, "alone"),
        ]));
        let pack = |ids: &[i64], first, is_open| {
            Line::Group(Pack {
                url: "waves".into(),
                ids: ids.into(),
                first,
                is_open,
            })
        };
        let ids = [6, 5, 4, 3, 2, 1];
        let closed = s.gathered(&ids, false, |_| false);
        assert_eq!(
            closed,
            [Line::One(6), pack(&[3, 2, 5], 5, false), Line::One(4), Line::One(1)]
        );
        assert_eq!(Line::all(&closed), [6, 3, 2, 5, 4, 1]);
        let season = |n| Line::Season("waves".into(), n);
        let open = s.gathered(&ids, false, |url| url == "waves");
        let inside = [season(1), Line::Member(3), Line::Member(2), season(2), Line::Member(5)];
        assert_eq!(open[2..7], inside);
        assert_eq!(Line::all(&open), Line::all(&closed));
        // Only those that match a filter, in the order of a sorted column
        assert_eq!(
            s.gathered(&[5, 3], true, |_| true),
            [pack(&[5, 3], 5, true), Line::Member(5), Line::Member(3)]
        );
        assert!(fits(&s.downloads[&2], "WAVES a.org") && !fits(&s.downloads[&4], "waves"));
        assert_eq!(whole(&[&s.downloads[&2], &s.downloads[&3]]).done, 20);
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
