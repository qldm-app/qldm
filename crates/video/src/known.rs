//! Checks the information sent by the browser extension.

use qldm_ipc::video::{Known, KnownFormat, Page};

use crate::look::{Format, Track, Video};

const MOST: usize = 500;
const LONGEST: usize = 200;

pub fn video(page: &Page, known: &Known) -> Option<Video> {
    let mut formats: Vec<Format> = known.formats.iter().take(MOST).filter_map(format).collect();
    let codec = |f: &Format| {
        let order = ["avc", "vp9", "vp09", "av01"];
        let name = f.vcodec.as_deref().unwrap_or_default();
        order.iter().position(|c| name.starts_with(c))
    };
    let number = |n: Option<f64>| n.unwrap_or(0.0) as u64;
    formats.sort_by_key(|f| {
        (
            number(f.height),
            number(f.fps),
            f.dynamic_range.is_some(),
            codec(f),
            number(f.audio_channels),
            number(f.tbr),
        )
    });
    if formats.is_empty() {
        return None;
    }
    let subtitles = known.subtitles.iter().take(MOST).filter(|s| is_word(&s.language));
    Some(Video {
        url: page.url.clone(),
        title: page.title.clone().unwrap_or_default(),
        seconds: known.seconds.filter(|s| s.is_finite() && *s > 0.0),
        formats,
        subtitles: subtitles
            .map(|s| Track {
                language: s.language.clone(),
                name: short(&s.name),
                automatic: s.automatic,
                url: String::new(),
                ext: "vtt".into(),
            })
            .collect(),
        partial: true,
        ..Default::default()
    })
}

fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(LONGEST).collect()
}

fn is_word(text: &str) -> bool {
    (1..=60).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn format(f: &KnownFormat) -> Option<Format> {
    let positive = |n: Option<f64>| n.filter(|n| n.is_finite() && *n > 0.0);
    let (kind, rest) = f.mime.split_once(';').unwrap_or((&f.mime, ""));
    let (media, container) = kind.trim().split_once('/')?;
    let codecs = rest.split_once("codecs=").map(|(_, c)| c.trim().trim_matches('"'))?;
    let mut codecs = codecs.split(',').map(|c| c.trim().to_string());
    let none = || Some("none".to_string());
    let (vcodec, acodec) = match media {
        "video" => (codecs.next(), codecs.next().or_else(none)),
        "audio" => (none(), codecs.next()),
        _ => return None,
    };
    let ext = match (media, container) {
        ("audio", "mp4") => "m4a",
        (_, "mp4") => "mp4",
        (_, "webm") => "webm",
        _ => return None,
    };
    is_word(&f.id).then(|| Format {
        id: format!("{}{}", f.id, if f.evened { "-drc" } else { "" }),
        ext: ext.into(),
        protocol: "https".into(),
        width: positive(f.width),
        height: positive(f.height),
        fps: positive(f.fps),
        vcodec,
        acodec,
        filesize: positive(f.bytes),
        tbr: positive(f.rate).map(|r| r / 1000.0),
        dynamic_range: f.hdr.then(|| "HDR".into()),
        format_note: f.label.as_deref().map(short),
        language: f.language.clone().filter(|l| is_word(l)),
        language_name: f.language_name.as_deref().map(short),
        language_preference: Some(if f.main { 10.0 } else { -1.0 }),
        audio_channels: positive(f.channels),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::choose;
    use qldm_ipc::video::{Subtitles, Wish};

    const SAID: &[&str] = &[
        "315 video/webm;vp9 3840 2160 60 1468852876 18517889",
        "401 video/mp4;av01.0.13M.08 3840 2160 60 701544095 8844395",
        "299 video/mp4;avc1.64002A 1920 1080 60 282209171 3557822",
        "303 video/webm;vp9 1920 1080 60 260930709 3289564",
        "399 video/mp4;av01.0.09M.08 1920 1080 60 135906768 1713382",
        "136 video/mp4;avc1.4D401F 1280 720 30 94822632 1195432",
        "247 video/webm;vp9 1280 720 30 82044010 1034332",
        "298 video/mp4;avc1.4D4020 1280 720 60 159981757 2016896",
        "398 video/mp4;av01.0.08M.08 1280 720 60 69635267 877894",
        "140 audio/mp4;mp4a.40.2 0 0 0 10271496 129481",
        "251 audio/webm;opus 0 0 0 10206682 128668",
        "17 video/3gpp;mp4v 176 144 6 1 1",
        "<b> video/mp4;avc1 176 144 6 1 1",
    ];

    fn said() -> Known {
        let one = |line: &&str| {
            let w: Vec<&str> = line.split(' ').collect();
            let n = |i: usize| w[i].parse::<f64>().ok();
            let (mime, codec) = w[1].split_once(';').unwrap();
            KnownFormat {
                id: w[0].into(),
                mime: format!("{mime}; codecs=\"{codec}\""),
                width: n(2),
                height: n(3),
                fps: n(4),
                bytes: n(5),
                rate: n(6),
                channels: (w[1].starts_with("audio")).then_some(2.0),
                ..Default::default()
            }
        };
        Known {
            seconds: Some(634.0),
            formats: SAID.iter().map(one).collect(),
            subtitles: vec![Subtitles {
                language: "en".into(),
                name: "English".into(),
                automatic: true,
            }],
        }
    }

    #[test]
    fn the_choice_is_that_of_a_look() {
        let page = Page {
            title: Some("Bunny".into()),
            ..Default::default()
        };
        let mut said = said();
        let quiet = KnownFormat {
            evened: true,
            ..said.formats[9].clone()
        };
        said.formats.push(quiet);
        let found = choose::found(&video(&page, &said).unwrap());
        let main = found.choices.iter().filter(|c| !c.more);
        let lines: Vec<_> = main
            .map(|c| {
                format!(
                    "{:?} {:?} {} {}",
                    c.height.unwrap_or(0),
                    c.fps.unwrap_or(0),
                    c.codec,
                    c.formats.join("+")
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                "2160 60 AV1 401+140",
                "1080 60 H.264 299+140",
                "1080 60 AV1 399+140",
                "720 60 H.264 298+140",
                "720 60 AV1 398+140",
                "720 30 H.264 136+140",
                "0 0 AAC 140",
                "0 0 Opus 251",
                "0 0 MP3 140",
            ]
        );
        let calm = found.choices.iter().find(|c| c.formats[0] == "136").unwrap();
        assert_eq!(
            (calm.bytes, calm.sound, calm.about),
            (Some(105_094_128), Some(10_271_496), false)
        );
        assert_eq!((found.title.as_str(), found.subtitles.len()), ("Bunny", 1));
        assert!(video(&page, &Known::default()).is_none());
    }

    #[test]
    fn a_look_that_names_the_sound_differently_finds_the_picture_again() {
        let mut said = said();
        for f in said.formats.iter_mut().filter(|f| f.id == "140") {
            f.id = "140-9".into();
        }
        let wish = Wish {
            formats: vec!["136".into(), "140".into()],
            ext: "mp4".into(),
            ..Default::default()
        };
        let plan = choose::plan(&video(&Page::default(), &said).unwrap(), &wish).unwrap();
        assert_eq!(plan.formats, ["136", "140-9"]);
    }
}
