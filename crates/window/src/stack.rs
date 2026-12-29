//! Animated list changes.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

const GLIDE: Duration = Duration::from_millis(220);

pub struct Stack<K> {
    rows: Vec<Row<K>>,
    height: f32,
    moved: Option<Instant>,
}

struct Row<K> {
    key: K,
    height: f32,
    top: f32,
    from: Option<f32>,
}

pub struct Seen<K> {
    pub key: K,
    pub top: f32,
    pub height: f32,
    pub there: f32,
}

impl<K> Default for Stack<K> {
    fn default() -> Self {
        Stack {
            rows: Vec::new(),
            height: 0.0,
            moved: None,
        }
    }
}

fn ease(part: f32) -> f32 {
    1.0 - (1.0 - part.clamp(0.0, 1.0)).powi(3)
}

impl<K: Clone + Eq + Hash> Stack<K> {
    pub fn set(&mut self, rows: impl IntoIterator<Item = (K, f32)>, glide: bool) {
        let rows: Vec<(K, f32)> = rows.into_iter().collect();
        let same = |r: &Row<K>, n: &(K, f32)| r.key == n.0 && r.height == n.1;
        if rows.len() == self.rows.len() && self.rows.iter().zip(&rows).all(|(r, n)| same(r, n)) {
            return;
        }
        let glide = glide && !self.rows.is_empty();
        let part = self.part();
        let place = |r: &Row<K>| (r.key.clone(), r.from.map_or(r.top, |f| f + (r.top - f) * part));
        let old: HashMap<K, f32> = if glide {
            self.rows.iter().map(place).collect()
        } else {
            HashMap::new()
        };
        self.height = 0.0;
        self.rows = rows
            .into_iter()
            .map(|(key, height)| {
                let top = self.height;
                self.height += height;
                let from = if glide { old.get(&key).copied() } else { Some(top) };
                Row { key, height, top, from }
            })
            .collect();
        self.moved = glide.then(Instant::now);
    }

    fn part(&self) -> f32 {
        self.moved
            .map_or(1.0, |m| ease(m.elapsed().as_secs_f32() / GLIDE.as_secs_f32()))
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn is_moving(&self) -> bool {
        self.moved.is_some_and(|m| m.elapsed() < GLIDE)
    }

    pub fn seen(&self, from: f32, to: f32) -> Vec<Seen<K>> {
        let part = self.part();
        let row = |r: &Row<K>| {
            let top = r.from.map_or(r.top, |f| f + (r.top - f) * part);
            let there = if r.from.is_some() { 1.0 } else { part };
            (top + r.height > from && top < to).then(|| Seen {
                key: r.key.clone(),
                top,
                height: r.height,
                there,
            })
        };
        if self.is_moving() {
            return self.rows.iter().filter_map(row).collect();
        }
        let first = self.rows.partition_point(|r| r.top + r.height <= from);
        self.rows[first..]
            .iter()
            .map_while(|r| (r.top < to).then(|| row(r)).flatten())
            .collect()
    }

    pub fn place(&self, key: &K) -> Option<(f32, f32)> {
        self.find(|k| k == key)
    }

    pub fn find(&self, is: impl Fn(&K) -> bool) -> Option<(f32, f32)> {
        self.rows.iter().find(|r| is(&r.key)).map(|r| (r.top, r.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_visible_ones() {
        let mut s = Stack::default();
        s.set((0..10_000).map(|i| (i, 38.0)), true);
        assert!(!s.is_moving(), "at the beginning nothing glides");
        let seen = s.seen(380.0, 456.0);
        assert_eq!(seen.iter().map(|r| r.key).collect::<Vec<_>>(), [10, 11]);
        assert_eq!((s.height(), s.place(&2)), (380_000.0, Some((76.0, 38.0))));
        assert!(s.seen(-500.0, -10.0).is_empty());
    }

    #[test]
    fn a_change_glides() {
        let mut s = Stack::default();
        s.set([(1, 10.0), (2, 10.0)], true);
        s.set([(2, 10.0), (3, 10.0), (1, 10.0)], true);
        assert!(s.is_moving());
        let seen = s.seen(0.0, 100.0);
        assert!(seen[0].top > 5.0 && seen[2].top < 15.0, "still near the old places");
        assert!(seen[1].there < 0.5);
        std::thread::sleep(GLIDE);
        let tops: Vec<f32> = s.seen(0.0, 100.0).iter().map(|r| r.top).collect();
        assert_eq!((tops, s.is_moving()), (vec![0.0, 10.0, 20.0], false));
        s.set([(1, 10.0), (2, 10.0)], false);
        assert_eq!((s.seen(0.0, 5.0)[0].top, s.is_moving()), (0.0, false));
    }
}
