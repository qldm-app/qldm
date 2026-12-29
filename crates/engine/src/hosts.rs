//! Limits the number of connections per host across all downloads.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Owner(u64);

impl Owner {
    pub(crate) fn new() -> Owner {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Owner(NEXT.fetch_add(1, Relaxed))
    }
}

#[derive(Default)]
struct Host {
    used: HashMap<Owner, usize>,
    waiting: usize,
    wanting: HashMap<Owner, Instant>,
}

/// How long a rejected request for a first connection stays registered.
const WISH_LASTS: Duration = Duration::from_millis(700);

impl Host {
    fn total(&self) -> usize {
        self.used.values().sum()
    }

    fn of(&self, owner: Owner) -> usize {
        self.used.get(&owner).copied().unwrap_or(0)
    }

    fn is_short(&self, owner: Owner, less: usize) -> bool {
        let mine = self.of(owner);
        let wants =
            |(o, at): (&Owner, &Instant)| *o != owner && at.elapsed() < WISH_LASTS && self.of(*o) + less <= mine;
        self.wanting.iter().any(wants)
    }
}

#[derive(Clone, Copy)]
struct Learned {
    at: Instant,
    helped: usize,
}

/// How long a connection limit learned from a server is used.
const BELIEVED: Duration = Duration::from_secs(30 * 60);
const ALLOWED_FOR: Duration = Duration::from_secs(5 * 60);
const MOST_LEARNED: usize = 200;

#[derive(Default)]
struct State {
    limit: usize,
    hosts: HashMap<String, Host>,
    learned: HashMap<String, Learned>,
    allowed: HashMap<String, (Instant, usize)>,
}

impl State {
    fn limit_of(&self, host: &str) -> usize {
        let allowed = self
            .allowed
            .get(host)
            .filter(|(at, _)| at.elapsed() < ALLOWED_FOR)
            .map(|(_, n)| *n);
        match (self.limit, allowed) {
            (0, allowed) => allowed.unwrap_or(0),
            (limit, allowed) => allowed.map_or(limit, |a| a.min(limit)),
        }
    }

    fn has_room(&self, host: &str) -> bool {
        let limit = self.limit_of(host);
        limit == 0 || self.hosts.get(host).is_none_or(|h| h.total() < limit)
    }
}

#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Clone, Default)]
pub struct Hosts(Arc<Inner>);

pub(crate) struct Slot {
    hosts: Hosts,
    pub host: String,
    owner: Owner,
}

impl Hosts {
    pub fn new(limit: usize) -> Hosts {
        let hosts = Hosts::default();
        hosts.set_limit(limit);
        hosts
    }

    pub fn set_limit(&self, limit: usize) {
        self.0.state.lock().unwrap().limit = limit;
        self.0.changed.notify_all();
    }

    pub(crate) fn try_take(&self, host: &str, owner: Owner) -> Option<Slot> {
        let mut s = self.0.state.lock().unwrap();
        let free = s.has_room(host)
            && s.hosts
                .get(host)
                .is_none_or(|h| h.waiting == 0 && !h.is_short(owner, 1));
        if free {
            return Some(self.occupy(&mut s, host, owner));
        }
        if let Some(h) = s.hosts.get_mut(host) {
            h.wanting.insert(owner, Instant::now());
        }
        None
    }

    pub(crate) fn take(&self, host: &str, owner: Owner, stopped: impl Fn() -> bool) -> Option<Slot> {
        let mut s = self.0.state.lock().unwrap();
        s.hosts.entry(host.to_string()).or_default().waiting += 1;
        let slot = loop {
            if stopped() {
                break None;
            }
            if s.has_room(host) {
                break Some(self.occupy(&mut s, host, owner));
            }
            s = self.0.changed.wait_timeout(s, Duration::from_millis(100)).unwrap().0;
        };
        s.hosts.entry(host.to_string()).or_default().waiting -= 1;
        Self::forget_unused(&mut s, host);
        slot
    }

    /// Whether the host's limit is reached and another download has fewer connections than its share.
    pub(crate) fn is_wanted(&self, slot: &Slot) -> bool {
        let s = self.0.state.lock().unwrap();
        let limit = s.limit_of(&slot.host);
        limit > 0
            && s.hosts.get(&slot.host).is_some_and(|h| {
                let used = h.total();
                used > limit || (used == limit && (h.waiting > 0 || h.is_short(slot.owner, 2)))
            })
    }

    fn occupy(&self, s: &mut State, host: &str, owner: Owner) -> Slot {
        let h = s.hosts.entry(host.to_string()).or_default();
        *h.used.entry(owner).or_default() += 1;
        h.wanting.remove(&owner);
        Slot {
            hosts: self.clone(),
            host: host.to_string(),
            owner,
        }
    }

    fn forget_unused(s: &mut State, host: &str) {
        if s.hosts.get(host).is_some_and(|h| h.used.is_empty() && h.waiting == 0) {
            s.hosts.remove(host);
        }
    }

    pub(crate) fn others(&self, owner: Owner) -> usize {
        let s = self.0.state.lock().unwrap();
        s.hosts.values().map(|h| h.total() - h.of(owner)).sum()
    }

    /// Records that the server rejected an additional connection.
    pub(crate) fn refused(&self, slot: Slot) {
        let host = slot.host.clone();
        drop(slot);
        let mut s = self.0.state.lock().unwrap();
        let left = s.hosts.get(&host).map_or(0, Host::total).max(1);
        s.allowed.retain(|_, (at, _)| at.elapsed() < ALLOWED_FOR);
        s.allowed.insert(host, (Instant::now(), left));
    }

    pub(crate) fn learn(&self, host: &str, n: usize) {
        let mut s = self.0.state.lock().unwrap();
        s.learned.retain(|_, l| l.at.elapsed() < BELIEVED);
        if s.learned.len() >= MOST_LEARNED {
            s.learned.clear();
        }
        let (at, helped) = (Instant::now(), n);
        s.learned.insert(host.to_string(), Learned { at, helped });
    }

    pub(crate) fn learned(&self, host: &str) -> Option<usize> {
        let s = self.0.state.lock().unwrap();
        s.learned
            .get(host)
            .filter(|l| l.at.elapsed() < BELIEVED)
            .map(|l| l.helped)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut s = self.hosts.0.state.lock().unwrap();
        if let Some(h) = s.hosts.get_mut(&self.host)
            && let Some(n) = h.used.get_mut(&self.owner)
        {
            *n -= 1;
            if *n == 0 {
                h.used.remove(&self.owner);
            }
        }
        Hosts::forget_unused(&mut s, &self.host);
        drop(s);
        self.hosts.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_connection_comes_before_an_additional_one() {
        let hosts = Hosts::new(2);
        let (one, two) = (Owner::new(), Owner::new());
        let (a, b) = (hosts.try_take("x", one).unwrap(), hosts.try_take("x", one).unwrap());
        assert!(hosts.try_take("x", one).is_none());
        assert!(hosts.try_take("y", one).is_some(), "another host");
        assert!(!hosts.is_wanted(&a), "nobody else is there");
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| hosts.take("x", two, || false).is_some());
            while !hosts.is_wanted(&a) {
                std::thread::yield_now();
            }
            assert!(hosts.try_take("x", one).is_none());
            drop(a);
            assert!(waiting.join().unwrap());
        });
        drop(b);
        assert!(hosts.take("x", one, || true).is_none(), "stopped before it looked");
        assert!(
            hosts.0.state.lock().unwrap().hosts.is_empty(),
            "nothing is kept about a host without connections"
        );
    }

    #[test]
    fn two_downloads_come_to_the_same_number() {
        let hosts = Hosts::new(8);
        let (old, new) = (Owner::new(), Owner::new());
        let mut olds: Vec<Slot> = (0..8).map(|_| hosts.try_take("x", old).unwrap()).collect();
        let mut news: Vec<Slot> = Vec::new();
        for _ in 0..50 {
            news.extend(hosts.try_take("x", new));
            if hosts.is_wanted(&olds[0]) {
                olds.pop();
                assert!(hosts.try_take("x", old).is_none(), "it is for the other one");
            }
        }
        assert_eq!((olds.len(), news.len()), (4, 4));
        std::thread::sleep(WISH_LASTS);
        assert!(!hosts.is_wanted(&olds[0]) && !hosts.is_wanted(&news[0]));
        assert_eq!(hosts.others(old), 4);
    }

    #[test]
    fn what_a_server_refuses_is_not_asked_for_by_others() {
        let hosts = Hosts::new(16);
        let (one, two) = (Owner::new(), Owner::new());
        let mut slots: Vec<Slot> = (0..6).map(|_| hosts.try_take("x", one).unwrap()).collect();
        for slot in slots.split_off(4) {
            hosts.refused(slot);
        }
        assert!(hosts.try_take("x", two).is_none());
        assert!(hosts.try_take("y", two).is_some());
        assert!(hosts.is_wanted(&slots[0]), "the second download gets its share");
        hosts.learn("x", 16);
        assert_eq!((hosts.learned("x"), hosts.learned("y")), (Some(16), None));
    }
}
