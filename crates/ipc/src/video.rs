//! Protocol types for videos.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub url: String,
    pub title: Option<String>,
    pub list: bool,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known: Option<Box<Known>>,
    /// Addresses of entries of the playlist whose title, season and episode are wanted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<String>,
    /// Links that the browser found on the page.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::Link>,
}

/// Information from the page's video player. Shown until the lookup is complete; never used as a URL.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub seconds: Option<f64>,
    pub formats: Vec<KnownFormat>,
    pub subtitles: Vec<Subtitles>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownFormat {
    pub id: String,
    pub mime: String,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub label: Option<String>,
    pub fps: Option<f64>,
    pub hdr: bool,
    pub bytes: Option<f64>,
    pub rate: Option<f64>,
    pub channels: Option<f64>,
    pub language: Option<String>,
    pub language_name: Option<String>,
    pub main: bool,
    pub evened: bool,
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page").field("list", &self.list).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub url: String,
    pub title: String,
    pub seconds: Option<f64>,
    pub choices: Vec<Choice>,
    pub audio: Vec<Audio>,
    pub subtitles: Vec<Subtitles>,
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
}

/// A named part of a video. Times are in seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Video,
    Audio,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub kind: Kind,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub hdr: bool,
    pub ext: String,
    pub codec: String,
    pub bytes: Option<u64>,
    pub sound: Option<u64>,
    pub about: bool,
    pub formats: Vec<String>,
    pub more: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    pub language: String,
    pub name: String,
    pub main: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subtitles {
    pub language: String,
    pub name: String,
    pub automatic: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub seconds: Option<f64>,
    /// Position in the playlist, from 1.
    pub number: u32,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Name of the section, if the entries come from several playlists of the site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The site did not name the video in its playlist.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub untitled: bool,
}

/// The playlist or series that a download belongs to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InList {
    /// Address of the playlist. Downloads with the same address are shown together.
    pub url: String,
    pub title: String,
    /// Position in the playlist, from 1.
    pub number: u32,
    pub count: u32,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Saves the file in a folder with the name of the playlist, and in one for the season.
    pub folder: bool,
    /// Puts the number, or season and episode, in front of the file name.
    pub numbered: bool,
}

impl InList {
    pub fn season_folder(season: u32) -> String {
        format!("Season {season:02}")
    }

    /// The file name for `title`. Season and episode are used if the list does not contain them.
    pub fn name(&self, title: &str, season: Option<u32>, episode: Option<u32>) -> String {
        if !self.numbered {
            return title.into();
        }
        let number = match (self.season.or(season), self.episode.or(episode)) {
            (Some(s), Some(e)) => format!("S{s:02}E{e:02}"),
            _ => {
                let width = self.count.max(10).to_string().len();
                format!("{:0width$}", self.number)
            }
        };
        if title.to_uppercase().contains(&number) && number.starts_with('S') {
            return title.into();
        }
        format!("{number} - {title}")
    }
}

/// The selected format, or a rule for selecting one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    pub kind: Kind,
    pub title: Option<String>,
    pub height: Option<u32>,
    pub ext: String,
    pub formats: Vec<String>,
    pub subtitles: Vec<String>,
    pub audio: Option<String>,
    /// Downloads only the part between two times, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<(f64, f64)>,
    /// The address belongs to a ZIP archive, and only this file of it is downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<crate::archive::Member>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Looking,
    Joining,
    Unpacking,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Component {
    pub name: String,
    pub version: String,
    pub purpose: String,
    pub license: String,
    pub site: String,
}

/// The downloads for a file from each chapter, which are shown together and saved in `folder`.
pub fn each_chapter(url: &str, folder: &str, chapters: &[Chapter], wish: &Wish) -> Vec<(Wish, InList)> {
    let one = |(i, c): (usize, &Chapter)| {
        let wish = Wish {
            title: Some(c.title.clone()),
            part: Some((c.start, c.end)),
            ..wish.clone()
        };
        let list = InList {
            url: url.into(),
            title: folder.into(),
            number: i as u32 + 1,
            count: chapters.len() as u32,
            folder: true,
            numbered: true,
            ..Default::default()
        };
        (wish, list)
    };
    chapters.iter().enumerate().map(one).collect()
}

/// The end of a part that goes to the end of the video, in seconds
pub const END: f64 = 1e6;

/// Reads a time such as `1:02:03`, `2:30.5` or `90`.
pub fn seconds_of(time: &str) -> Option<f64> {
    let parts: Vec<&str> = time.trim().split(':').collect();
    let is_number = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if parts.len() > 3 || !parts.iter().all(is_number) {
        return None;
    }
    let add = |all: f64, part: &&str| Some(all * 60.0 + part.parse::<f64>().ok()?);
    parts.iter().try_fold(0.0, add)
}

/// Whether the address probably belongs to a page with a video.
pub fn is_page(address: &str) -> bool {
    let rest = address.split_once("://").map_or("", |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h).to_ascii_lowercase();
    let path = rest
        .find('/')
        .map_or("", |i| &rest[i..])
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let on = |site: &str| host == site || host.strip_suffix(site).is_some_and(|h| h.ends_with('.'));
    let first = parts.first().copied().unwrap_or_default();
    let list = path.to_ascii_lowercase();
    if list.ends_with(".m3u8") || list.ends_with(".mpd") {
        return true;
    }
    match () {
        _ if on("youtube.com") || on("youtube-nocookie.com") => {
            matches!(first, "watch" | "shorts" | "live" | "playlist" | "embed")
        }
        _ if on("youtu.be") || on("dai.ly") || on("streamable.com") => !first.is_empty(),
        _ if on("vimeo.com") => parts.last().is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit())),
        _ if on("dailymotion.com") || on("bilibili.com") => first == "video" && parts.len() > 1,
        _ if on("twitch.tv") => {
            (first == "videos" && parts.len() > 1) || (parts.get(1) == Some(&"clip") && parts.len() > 2)
        }
        _ if on("tiktok.com") => first.starts_with('@') && parts.get(1) == Some(&"video"),
        _ if on("twitter.com") || on("x.com") => parts.get(1) == Some(&"status"),
        _ if on("instagram.com") => matches!(first, "reel" | "reels" | "tv"),
        _ if on("facebook.com") => matches!(first, "watch" | "reel") || parts.contains(&"videos"),
        _ if on("soundcloud.com") => parts.len() > 1,
        _ if on("ted.com") => first == "talks" && parts.len() > 1,
        _ if on("archive.org") => first == "details" && parts.len() > 1,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        let all = ["90", " 2:30.5", "1:02:03", "", "1:", "a", "1:2:3:4", "-5", "1.2.3"].map(seconds_of);
        let none = None;
        assert_eq!(
            all,
            [
                Some(90.0),
                Some(150.5),
                Some(3723.0),
                none,
                none,
                none,
                none,
                none,
                none
            ]
        );
    }

    #[test]
    fn names_of_a_list() {
        let list = |number, count| InList {
            number,
            count,
            numbered: true,
            ..Default::default()
        };
        assert_eq!(list(3, 8).name("Intro", None, None), "03 - Intro");
        assert_eq!(list(3, 120).name("Intro", None, None), "003 - Intro");
        assert_eq!(list(3, 8).name("Intro", Some(1), Some(4)), "S01E04 - Intro");
        assert_eq!(
            list(3, 8).name("Show s01e04 Intro", Some(1), Some(4)),
            "Show s01e04 Intro"
        );
        let known = InList {
            season: Some(2),
            episode: Some(11),
            ..list(3, 8)
        };
        assert_eq!(known.name("Intro", Some(1), Some(4)), "S02E11 - Intro");
        let plain = InList {
            numbered: false,
            ..known
        };
        assert_eq!(plain.name("Intro", None, None), "Intro");
        assert_eq!(InList::season_folder(3), "Season 03");
    }
}
