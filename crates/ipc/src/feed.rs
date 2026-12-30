//! RSS and Atom feeds whose new items are downloaded.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feed {
    pub id: u32,
    /// Empty: the title of the feed
    pub name: String,
    pub url: String,
    /// Downloads new items without being asked.
    pub automatic: bool,
    /// Selects the items for automatic downloads, see `fits`.
    pub words: String,
    pub dir: Option<PathBuf>,
    pub queue: u32,
    /// Largest height of videos
    pub height: Option<u32>,
    /// Downloads only the sound of videos.
    pub sound: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub title: String,
    pub url: String,
    /// When it was published, in seconds since 1970
    pub at: Option<i64>,
    pub size: Option<u64>,
    /// `url` is a page with a video, not a file.
    pub is_page: bool,
    /// `url` is a torrent file.
    pub is_torrent: bool,
    /// It was added to the list of downloads.
    pub added: bool,
}

/// What a feed contained when it was read
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contents {
    pub title: String,
    pub items: Vec<Item>,
    pub read_at: Option<i64>,
    pub error: Option<String>,
}

/// Whether a title has all words. `-word` excludes titles, and `one|two` stands for one of several words.
pub fn fits(words: &str, title: &str) -> bool {
    let title = title.to_lowercase();
    words.to_lowercase().split_whitespace().all(|word| {
        let (wanted, word) = match word.strip_prefix('-') {
            Some(word) => (false, word),
            None => (true, word),
        };
        let mut any = word.split('|').filter(|w| !w.is_empty()).peekable();
        any.peek().is_none() || any.any(|w| title.contains(w)) == wanted
    })
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn words_of_titles() {
        let title = "Harbour News S02E05 1080p WEB";
        for yes in ["", "harbour 1080p", "NEWS 720p|1080p", "news -720p", "-", "|"] {
            assert!(fits(yes, title), "{yes}");
        }
        for no in ["harbour 720p", "news -web", "480p|720p", "-720p|1080p"] {
            assert!(!fits(no, title), "{no}");
        }
    }
}
