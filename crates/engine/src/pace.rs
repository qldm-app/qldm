//! Speed measurement, segment sharing and the number of connections.

use std::time::{Duration, Instant};

use crate::pieces::Piece;

/// Speed of one connection over the last second.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    began: Instant,
    since: Instant,
    from: u64,
    last: Option<f64>,
    moved: Instant,
}

const WINDOW: Duration = Duration::from_secs(1);
const STALLED: Duration = Duration::from_secs(5);

impl Pace {
    pub fn new(now: Instant, done: u64) -> Pace {
        Pace {
            began: now,
            since: now,
            from: done,
            last: None,
            moved: now,
        }
    }

    pub fn note(&mut self, now: Instant, done: u64) {
        self.moved = now;
        let over = now.duration_since(self.since);
        if over >= WINDOW {
            self.last = Some(done.saturating_sub(self.from) as f64 / over.as_secs_f64());
            self.since = now;
            self.from = done;
        }
    }

    pub fn speed(&self, now: Instant, done: u64) -> Option<f64> {
        let over = now.duration_since(self.since);
        let current = || done.saturating_sub(self.from) as f64 / over.as_secs_f64();
        if over >= WINDOW * 2 {
            return Some(current());
        }
        self.last.or_else(|| (over >= Duration::from_millis(300)).then(current))
    }
}

const LEAST: u64 = 128 * 1024;
const LEAST_UNKNOWN: u64 = 1 << 20;
const WORTH: f64 = 4.0;
const YOUNG: u32 = 6;

/// Splits the segment that would finish last, or takes over a stalled one. Returns the index of the new
/// segment.
pub fn share(
    pieces: &mut Vec<Piece>,
    paces: &[Option<Pace>],
    setup: Duration,
    best: f64,
    may_stall: bool,
    now: Instant,
) -> Option<usize> {
    let pace = |i: usize| paces.get(i).copied().flatten();
    let speeds: Vec<Option<f64>> = (0..pieces.len())
        .map(|i| {
            let p = pace(i)?;
            let speed = p.speed(now, pieces[i].done);
            let young = now.duration_since(p.began) < (setup * YOUNG).max(WINDOW);
            let expected = speed.unwrap_or(0.0).max(best);
            if young {
                (expected > 0.0).then_some(expected)
            } else {
                speed
            }
        })
        .collect();
    let known: Vec<f64> = speeds.iter().copied().flatten().collect();
    let usual = (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64);

    if may_stall
        && let Some(i) = (0..pieces.len())
            .find(|&i| !pieces[i].finished() && pace(i).is_some_and(|p| now.duration_since(p.moved) >= STALLED))
    {
        let rest = Piece {
            start: pieces[i].next(),
            end: pieces[i].end,
            done: 0,
        };
        pieces[i].end = rest.start;
        pieces.push(rest);
        return Some(pieces.len() - 1);
    }

    let setup = setup.as_secs_f64();
    let (i, secs) = (0..pieces.len())
        .filter(|&i| pieces[i].left() >= 2 * LEAST)
        .map(|i| {
            let secs = speeds[i].or(usual).map(|s| pieces[i].left() as f64 / s.max(1.0));
            (i, secs.unwrap_or(f64::INFINITY))
        })
        .max_by(|(i, a), (k, b)| a.total_cmp(b).then(pieces[*i].left().cmp(&pieces[*k].left())))?;
    let worth = if secs.is_finite() {
        secs >= WORTH * setup
    } else {
        pieces[i].left() >= 2 * LEAST_UNKNOWN
    };
    if !worth {
        return None;
    }
    let p = pieces[i];
    let head_start = if secs.is_finite() { setup / secs } else { 0.0 };
    let new = ((p.left() as f64 * (1.0 - head_start) / 2.0) as u64).max(LEAST);
    let mid = p.end - new;
    pieces[i].end = mid;
    pieces.push(Piece {
        start: mid,
        end: p.end,
        done: 0,
    });
    Some(pieces.len() - 1)
}

pub const START_CONNECTIONS: usize = 8;
pub const MOST_CONNECTIONS: usize = 16;
/// Minimum speed increase that justifies more connections.
const GAIN: f64 = 0.3;
const CHANGED: f64 = 0.3;
const ENOUGH: Duration = Duration::from_millis(250);
const WATCHED: Duration = Duration::from_secs(2);
const STANDS: Duration = Duration::from_secs(4);
const ASKED_AGAIN: Duration = Duration::from_secs(60);

/// Adds connections as long as they increase the total speed.
pub struct Grower {
    since: Instant,
    settled: Option<(Instant, u64)>,
    before: Option<(f64, f64)>,
    missed: bool,
    over: Option<Over>,
    pub helped: usize,
    stepped_to: usize,
}

#[derive(Clone, Copy)]
struct Over {
    at: Instant,
    speed: f64,
    others: usize,
}

#[derive(Clone, Copy)]
pub struct Moment {
    pub now: Instant,
    pub done: u64,
    pub left: u64,
    pub workers: usize,
    pub setup: Duration,
    pub limit: u32,
    pub others: usize,
}

impl Grower {
    pub fn new(now: Instant, first: usize) -> Grower {
        Grower {
            since: now,
            settled: None,
            before: None,
            missed: false,
            over: None,
            helped: first,
            stepped_to: first,
        }
    }

    fn asks_again(&mut self, m: &Moment, over: Over) -> bool {
        let (start, from) = *self.settled.get_or_insert((m.now, m.done));
        let time = m.now.duration_since(start);
        if time < WATCHED {
            return false;
        }
        self.settled = None;
        let speed = m.done.saturating_sub(from) as f64 / time.as_secs_f64();
        let changed = (speed - over.speed).abs() > over.speed * CHANGED;
        let others_left = over.others > 0 && m.others * 2 <= over.others;
        let stood = m.now.duration_since(over.at);
        m.workers < MOST_CONNECTIONS && stood >= STANDS && (changed || others_left || stood >= ASKED_AGAIN)
    }

    pub fn conclude(&mut self, m: Moment) {
        if let (Some((start, from)), Some((before, ideal))) = (self.settled, self.before) {
            let time = m.now.duration_since(start);
            let speed = m.done.saturating_sub(from) as f64 / time.as_secs_f64();
            if self.over.is_none() && time >= ENOUGH && speed >= before * (1.0 + (ideal - 1.0) * GAIN) {
                self.helped = self.stepped_to;
            }
        }
    }

    pub fn more(&mut self, m: Moment) -> usize {
        if m.workers == 0 {
            return 0;
        }
        if let Some(over) = self.over {
            if self.asks_again(&m, over) {
                (self.over, self.before, self.missed) = (None, None, false);
            }
            return 0;
        }
        let settling = (m.setup * 4).clamp(Duration::from_millis(250), Duration::from_secs(4));
        let measured = (m.setup * 5).clamp(Duration::from_millis(500), Duration::from_secs(1));
        if m.now.duration_since(self.since) < settling {
            return 0;
        }
        let (start, from) = *self.settled.get_or_insert((m.now, m.done));
        let time = m.now.duration_since(start);
        if time < if self.before.is_some() { measured } else { ENOUGH } {
            return 0;
        }
        let speed = m.done.saturating_sub(from) as f64 / time.as_secs_f64();
        let over = Over {
            at: m.now,
            speed,
            others: m.others,
        };
        self.settled = None;
        if let Some((before, ideal)) = self.before {
            if speed < before * (1.0 + (ideal - 1.0) * GAIN) {
                self.over = self.missed.then_some(over);
                self.missed = true;
                return 0;
            }
            self.helped = m.workers;
        }
        let little_left = (m.left as f64) < speed * (settling + measured).as_secs_f64();
        let held_back = m.limit > 0 && speed > f64::from(m.limit) * 0.8;
        if speed <= 0.0 || little_left || held_back {
            return 0;
        }
        let more = m.workers.min(MOST_CONNECTIONS.saturating_sub(m.workers));
        if more == 0 {
            self.over = Some(over);
            return 0;
        }
        self.before = Some((speed, (m.workers + more) as f64 / m.workers as f64));
        self.missed = false;
        self.since = m.now;
        self.stepped_to = m.workers + more;
        more
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn piece(start: u64, end: u64, done: u64) -> Piece {
        Piece {
            start: start * MB,
            end: end * MB,
            done: done * MB,
        }
    }

    fn pace(now: Instant, done: u64) -> Option<Pace> {
        let mut p = Pace::new(now - Duration::from_secs(2), 0);
        p.note(now, done * MB);
        Some(p)
    }

    fn cover(pieces: &[Piece], end: u64) {
        let mut p = pieces.to_vec();
        p.sort_by_key(|p| p.start);
        assert!(p.windows(2).all(|w| w[0].end == w[1].start), "{p:?}");
        assert_eq!((p[0].start, p.last().unwrap().end), (0, end * MB));
    }

    #[test]
    fn the_slowest_piece_is_shared_not_the_biggest() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut p = vec![piece(0, 50, 20), piece(50, 72, 2)];
        let i = share(
            &mut p,
            &[pace(now, 20), pace(now, 2)],
            Duration::from_millis(100),
            0.0,
            true,
            now,
        )
        .unwrap();
        assert_eq!((p[0].end, p[i].end), (50 * MB, 72 * MB));
        assert!(p[i].start > 62 * MB, "a little less than half, as it starts later");
        cover(&p, 72);
    }

    #[test]
    fn nothing_is_shared_that_is_done_sooner_without_help() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut p = vec![piece(0, 30, 20)];
        assert_eq!(
            share(&mut p, &[pace(now, 20)], Duration::from_millis(600), 0.0, true, now),
            None
        );
        assert_eq!(p, [piece(0, 30, 20)]);
        assert!(share(&mut p, &[pace(now, 20)], Duration::from_millis(50), 0.0, true, now).is_some());
        let young = |best| {
            let mut p = vec![piece(0, 30, 0)];
            let paces = [Some(Pace::new(now - Duration::from_millis(500), 0))];
            share(&mut p, &paces, Duration::from_millis(200), best, true, now)
        };
        assert_eq!(young(50.0 * MB as f64), None);
        assert!(young(10.0 * MB as f64).is_some());
        let mut p = vec![Piece {
            start: 0,
            end: 200_000,
            done: 0,
        }];
        assert_eq!(share(&mut p, &[None], Duration::ZERO, 0.0, true, now), None);
    }

    #[test]
    fn a_dead_connections_piece_is_taken_over() {
        let now = Instant::now() + Duration::from_secs(60);
        let mut dead = Pace::new(now - Duration::from_secs(9), 0);
        dead.note(now - Duration::from_secs(6), MB);
        let mut p = vec![piece(0, 2, 1), piece(2, 40, 2)];
        let paces = [Some(dead), pace(now, 2)];
        assert_eq!(
            share(&mut p.clone(), &paces, Duration::ZERO, 0.0, false, now),
            Some(2),
            "shared, not taken"
        );
        assert_eq!(share(&mut p, &paces, Duration::ZERO, 0.0, true, now), Some(2));
        assert!(p[0].finished());
        assert_eq!(p[2], piece(1, 2, 0));
        cover(&p, 40);
    }

    fn grow(
        first: usize,
        seconds: u64,
        speed: impl Fn(usize, f64) -> u64,
        limit: u32,
        others: impl Fn(f64) -> usize,
    ) -> (usize, Duration, usize) {
        let start = Instant::now();
        let (mut g, mut workers, mut done, mut last) = (Grower::new(start, first), first, 0, Duration::ZERO);
        for step in 1..seconds * 10 {
            let t = Duration::from_millis(step * 100);
            done += speed(workers, t.as_secs_f64()) / 10;
            let more = g.more(Moment {
                now: start + t,
                done,
                left: 10_000 * MB,
                workers,
                setup: Duration::from_millis(50),
                limit,
                others: others(t.as_secs_f64()),
            });
            if more > 0 {
                (workers, last) = (workers + more, t);
            }
        }
        (workers, last, g.helped)
    }

    #[test]
    fn connections_are_doubled_while_that_helps() {
        let alone = |_| 0;
        let (n, when, helped) = grow(4, 20, |n, _| n as u64 * 3 * MB, 0, alone);
        assert_eq!((n, helped), (MOST_CONNECTIONS, MOST_CONNECTIONS));
        assert!(when < Duration::from_secs(2), "{when:?}");
        let (n, _, helped) = grow(4, 20, |_, _| 20 * MB, 0, alone);
        assert_eq!((n, helped), (8, 4), "the line is the limit: one try");
        let (n, _, helped) = grow(4, 20, |n, _| (n as u64 * 3 * MB).min(20 * MB), 0, alone);
        assert_eq!((n, helped), (16, 8), "8 helped, 16 did not");
        assert_eq!(grow(4, 20, |_, _| MB, MB as u32, alone).0, 4, "held back by a limit");
        assert_eq!(grow(4, 20, |_, _| 0, 0, alone).0, 4);
    }

    #[test]
    fn it_is_tried_again_when_something_has_changed() {
        let faster = |n: usize, t: f64| (n as u64 * 3 * MB).min(if t < 10.0 { 6 * MB } else { 48 * MB });
        let (n, when, helped) = grow(4, 20, faster, 0, |_| 0);
        assert_eq!((n, helped), (16, 16));
        assert!(
            when > Duration::from_secs(10) && when < Duration::from_secs(15),
            "{when:?}"
        );
        let shared = |n: usize, t: f64| if t < 10.0 { 6 * MB } else { n as u64 * MB };
        let (n, when, _) = grow(4, 20, shared, 0, |t| if t < 10.0 { 16 } else { 0 });
        assert_eq!(n, 16);
        assert!(
            when > Duration::from_secs(10) && when < Duration::from_secs(15),
            "{when:?}"
        );
        assert_eq!(grow(4, 55, |_, _| 6 * MB, 0, |_| 8).0, 8);
    }

    #[test]
    fn no_connection_is_added_near_the_end() {
        let start = Instant::now();
        let mut g = Grower::new(start, 4);
        for step in 1..50 {
            let m = Moment {
                now: start + Duration::from_millis(step * 100),
                done: step * MB,
                left: 6 * MB,
                workers: 4,
                setup: Duration::from_millis(50),
                limit: 0,
                others: 0,
            };
            assert_eq!(g.more(m), 0);
        }
    }
}
