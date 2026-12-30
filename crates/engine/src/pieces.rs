//! Segments of a file and the saved state of a download.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::net::Identity;

/// Smaller segments are not worth a connection.
pub const MIN_PIECE: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub start: u64,
    pub end: u64,
    pub done: u64,
}

impl Piece {
    pub fn next(&self) -> u64 {
        self.start + self.done
    }
    pub fn left(&self) -> u64 {
        self.end.saturating_sub(self.next())
    }
    pub fn finished(&self) -> bool {
        self.left() == 0
    }
}

pub fn plan(total: u64, connections: usize) -> Vec<Piece> {
    let n = (total / MIN_PIECE).clamp(1, connections.max(1) as u64);
    let size = total / n;
    (0..n)
        .map(|i| {
            let start = i * size;
            let end = if i + 1 == n { total } else { start + size };
            Piece { start, end, done: 0 }
        })
        .collect()
}

/// The size of the parts in which data is fetched for a player, and how many of them at the same time.
const AHEAD: u64 = 4 << 20;
const LANES: usize = 6;

/// The end of the data without a gap after a position
pub fn reach(pieces: &[Piece], at: u64) -> u64 {
    let mut at = at;
    while let Some(p) = pieces.iter().find(|p| p.start <= at && at < p.next()) {
        at = p.next();
    }
    at
}

/// Finds or splits off a segment close after a position that no connection works on.
pub fn front(pieces: &mut Vec<Piece>, busy: &[bool], at: u64) -> Option<usize> {
    let mut at = reach(pieces, at);
    for _ in 0..LANES {
        at = reach(pieces, at);
        let i = pieces.iter().position(|p| p.start <= at && at < p.end)?;
        let p = pieces[i];
        let from = match at.saturating_sub(p.next()) >= MIN_PIECE {
            true => at,
            false if !busy[i] => return Some(i),
            false => p.next() + AHEAD,
        };
        if p.end >= from + MIN_PIECE {
            pieces[i].end = from;
            pieces.push(Piece {
                start: from,
                end: p.end,
                done: 0,
            });
            return Some(pieces.len() - 1);
        }
        at = p.end;
    }
    None
}

/// Whether the connection of a segment would be more useful close after a position.
pub fn is_far(pieces: &[Piece], busy: &[bool], at: u64, ix: usize) -> bool {
    let at = reach(pieces, at);
    let p = pieces[ix];
    let is_near = p.next() < at + (LANES as u64 + 2) * AHEAD && p.end > at;
    !is_near && front(&mut pieces.to_vec(), busy, at).is_some()
}

/// Contents of the journal file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub version: u32,
    pub url: String,
    /// URL after redirects. Often expires, so `url` is tried first.
    #[serde(default)]
    pub location: Option<String>,
    pub name: String,
    pub total: u64,
    pub pieces: Vec<Piece>,
    #[serde(default)]
    pub identity: Identity,
    #[serde(default)]
    pub content_type: Option<String>,
    /// Set before the file is renamed. If the part file is missing, the rename was completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_as: Option<String>,
    /// Previous URL, until the new one is verified to provide the same file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

impl Saved {
    pub const VERSION: u32 = 1;

    pub fn read(path: &Path) -> std::io::Result<Saved> {
        let saved: Saved = serde_json::from_slice(&std::fs::read(path)?).map_err(std::io::Error::other)?;
        if saved.version != Saved::VERSION {
            return Err(std::io::Error::other(format!(
                "unsupported journal version {}",
                saved.version
            )));
        }
        if !saved.covers_the_file() {
            return Err(std::io::Error::other("the journal is damaged"));
        }
        Ok(saved)
    }

    /// The segments must cover the file without gaps or overlaps.
    fn covers_the_file(&self) -> bool {
        let mut pieces = self.pieces.clone();
        pieces.sort_by_key(|p| (p.start, p.end));
        let mut at = 0;
        for p in &pieces {
            if p.start != at || p.end < p.start || p.done > p.end - p.start {
                return false;
            }
            at = p.end;
        }
        at == self.total
    }

    pub fn done(&self) -> u64 {
        self.pieces.iter().map(|p| p.done).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_gets_the_data_after_its_position_first() {
        const MB: u64 = 1 << 20;
        let mut pieces = plan(160 * MB, 4);
        let mut busy = vec![true; 4];
        (pieces[0].done, pieces[1].done) = (3 * MB, 2 * MB);
        let mut starts = Vec::new();
        while let Some(i) = front(&mut pieces, &busy, 0) {
            assert_eq!(i, busy.len(), "all others are busy");
            starts.push(pieces[i].start / MB);
            busy.push(true);
        }
        assert_eq!(starts, [7, 11, 15, 19, 23, 27]);
        assert_eq!(reach(&pieces, 0), 3 * MB);
        let mut sorted = pieces.clone();
        sorted.sort_by_key(|p| p.start);
        assert!(sorted.windows(2).all(|w| w[0].end == w[1].start), "{sorted:?}");
        assert_eq!(sorted.last().unwrap().end, 160 * MB);

        assert!(!is_far(&pieces, &busy, 0, 3), "enough connections are near");
        busy[5] = false;
        assert!(is_far(&pieces, &busy, 0, 3));
        assert!(!is_far(&pieces, &busy, 0, 0));
        assert_eq!(front(&mut pieces, &busy, 0), Some(5));

        // A jump into a segment whose connection is far behind
        let mut one = vec![Piece {
            start: 0,
            end: 160 * MB,
            done: MB,
        }];
        assert_eq!(front(&mut one, &[true], 100 * MB), Some(1));
        assert_eq!((one[0].end, one[1].start), (100 * MB, 100 * MB));
        let mut last = vec![Piece {
            start: 0,
            end: 10 * MB,
            done: 9 * MB,
        }];
        assert_eq!(front(&mut last, &[true], 9 * MB), None);
        assert_eq!(front(&mut last, &[false], 10 * MB), None);
    }

    #[test]
    fn a_file_is_split_into_pieces_worth_a_connection() {
        assert_eq!(
            plan(500, 8),
            vec![Piece {
                start: 0,
                end: 500,
                done: 0
            }],
            "small: one piece"
        );
        let p = plan(10 * MIN_PIECE + 3, 4);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].start, 0);
        assert_eq!(p.last().unwrap().end, 10 * MIN_PIECE + 3);
        assert!(p.windows(2).all(|w| w[0].end == w[1].start), "no gap, no overlap");
        assert_eq!(plan(3 * MIN_PIECE, 8).len(), 3, "no piece under the minimum");
        assert_eq!(
            plan(0, 4),
            vec![Piece {
                start: 0,
                end: 0,
                done: 0
            }]
        );
    }

    #[test]
    fn a_journal_must_cover_the_whole_file() {
        let piece = |start, end, done| Piece { start, end, done };
        let with = |pieces| Saved {
            version: Saved::VERSION,
            url: String::new(),
            location: None,
            name: String::new(),
            total: 10,
            pieces,
            identity: Identity::default(),
            content_type: None,
            finished_as: None,
            was: None,
        };
        assert!(
            with(vec![piece(5, 10, 0), piece(0, 5, 5)]).covers_the_file(),
            "in any order"
        );
        assert!(!with(vec![piece(0, 4, 0), piece(5, 10, 0)]).covers_the_file(), "a gap");
        assert!(
            !with(vec![piece(0, 6, 0), piece(5, 10, 0)]).covers_the_file(),
            "an overlap"
        );
        assert!(!with(vec![piece(0, 10, 11)]).covers_the_file(), "more than it holds");
        assert!(!with(vec![piece(0, 9, 0)]).covers_the_file(), "too short");
        assert!(!with(vec![]).covers_the_file());
    }
}
