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
