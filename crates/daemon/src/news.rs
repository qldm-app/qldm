//! Change tracking for clients that wait for updates.

use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use qldm_ipc::{Changes, Download};

/// Entries per answer. Keeps the answer below the size limit.
const MOST: usize = 2000;
const REMOVED_KEPT: usize = 1000;

struct Seen {
    download: Download,
    any: u64,
    notable: u64,
}

pub struct News {
    last: u64,
    oldest: u64,
    entries: BTreeMap<i64, Seen>,
    removed: VecDeque<(u64, i64)>,
    noted: u64,
}

impl News {
    pub fn new() -> News {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_millis() as u64 * 1000);
        News {
            last: now,
            oldest: now,
            entries: BTreeMap::new(),
            removed: VecDeque::new(),
            noted: 0,
        }
    }

    pub fn note(&mut self) {
        self.noted = self.next();
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub fn update(&mut self, now: Vec<Download>) {
        let gone: Vec<i64> = {
            let ids: std::collections::HashSet<i64> = now.iter().map(|d| d.id).collect();
            self.entries.keys().copied().filter(|id| !ids.contains(id)).collect()
        };
        for id in gone {
            self.entries.remove(&id);
            let n = self.next();
            self.removed.push_back((n, id));
        }
        while self.removed.len() > REMOVED_KEPT {
            self.oldest = self.removed.pop_front().map_or(self.oldest, |(n, _)| n);
        }
        for download in now {
            let old = self.entries.get(&download.id);
            if old.is_some_and(|o| o.download == download) {
                continue;
            }
            let notable = old.is_none_or(|o| without_progress(&o.download) != without_progress(&download));
            let before = old.map_or(0, |o| o.notable);
            let any = self.next();
            let notable = if notable { any } else { before };
            self.entries.insert(download.id, Seen { download, any, notable });
        }
    }

    /// Changes since revision `since`, or `None` if there are none.
    pub fn after(&self, since: u64, progress: bool) -> Option<Changes> {
        let all = since < self.oldest || since > self.last;
        let since = if all { 0 } else { since };
        let number = |s: &Seen| if progress { s.any } else { s.notable };
        let mut changed: Vec<&Seen> = self.entries.values().filter(|s| number(s) > since).collect();
        let removed: Vec<i64> = match all {
            true => Vec::new(),
            false => self
                .removed
                .iter()
                .filter(|(n, _)| *n > since)
                .map(|(_, id)| *id)
                .collect(),
        };
        if changed.is_empty() && removed.is_empty() && !all && self.noted <= since {
            return None;
        }
        changed.sort_by_key(|s| number(s));
        let more = changed.len() > MOST;
        changed.truncate(MOST);
        let revision = match changed.last() {
            Some(s) if more => number(s),
            _ => self.last,
        };
        Some(Changes {
            revision,
            all,
            more,
            items: changed.into_iter().map(|s| s.download.clone()).collect(),
            removed,
            status: None,
            stopping: false,
        })
    }

    pub fn last(&self) -> u64 {
        self.last
    }
}

fn without_progress(d: &Download) -> Download {
    Download {
        done: 0,
        speed: 0,
        connections: 0,
        total: d.total.filter(|_| !d.about),
        torrent: d.torrent.clone().map(|t| qldm_ipc::torrent::Torrent {
            giving: 0,
            given: 0,
            seeders: 0,
            ..t
        }),
        ..d.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qldm_ipc::State;

    fn entry(id: i64, done: u64, state: State) -> Download {
        Download {
            id,
            done,
            state,
            ..serde_json::from_value(
                serde_json::json!({"id": 0, "url": "", "dir": "", "state": "queued", "done": 0, "speed": 0,
                "connections": 0, "priority": 0, "rate_limit": 0, "added_at": 0}),
            )
            .unwrap()
        }
    }

    fn ids(c: &Changes) -> Vec<i64> {
        c.items.iter().map(|d| d.id).collect()
    }

    #[test]
    fn a_client_gets_what_it_has_not_seen() {
        let mut news = News::new();
        news.update(vec![entry(1, 0, State::Running), entry(2, 0, State::Queued)]);
        let first = news.after(0, true).unwrap();
        assert!(first.all && ids(&first) == [1, 2]);
        assert!(news.after(first.revision, true).is_none());

        news.update(vec![entry(1, 50, State::Running), entry(2, 0, State::Queued)]);
        assert!(
            news.after(first.revision, false).is_none(),
            "only progress, which it does not want"
        );
        let progress = news.after(first.revision, true).unwrap();
        assert!(!progress.all && ids(&progress) == [1]);

        news.update(vec![entry(1, 100, State::Done)]);
        let end = news.after(progress.revision, false).unwrap();
        assert_eq!((ids(&end), end.removed), (vec![1], vec![2]));
        assert!(news.after(1, true).unwrap().all, "from an earlier daemon");
        assert!(news.after(u64::MAX, true).unwrap().all, "from nowhere");
    }

    #[test]
    fn a_long_list_comes_in_parts() {
        let mut news = News::new();
        news.update((0..4500).map(|id| entry(id, 0, State::Done)).collect());
        let (mut since, mut got, mut parts) = (0, Vec::new(), 0);
        loop {
            let c = news.after(since, true).unwrap();
            assert_eq!(c.all, parts == 0);
            got.extend(ids(&c));
            since = c.revision;
            parts += 1;
            if !c.more {
                break;
            }
        }
        assert_eq!((got.len(), parts), (4500, 3));
        assert!(news.after(since, true).is_none());
    }
}
