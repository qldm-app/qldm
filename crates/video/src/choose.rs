//! Selects formats from the information of yt-dlp.

use qldm_ipc::video::{Audio, Choice, Found, Kind, Subtitles, Wish};

use crate::look::{Format, Video};

/// The tracks to download and the resulting file.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    pub formats: Vec<String>,
    pub ext: String,
    pub as_it_is: bool,
}

fn known_as(codec: &str) -> &'static str {
    const NAMES: [(&str, &str); 19] = [
        ("avc", "H.264"),
        ("h264", "H.264"),
        ("hvc1", "H.265"),
        ("hev1", "H.265"),
        ("h265", "H.265"),
        ("hevc", "H.265"),
        ("dvh", "H.265"),
        ("av01", "AV1"),
        ("av1", "AV1"),
        ("vp9", "VP9"),
        ("vp09", "VP9"),
        ("vp8", "VP8"),
        ("mp4a.40.34", "MP3"),
        ("mp4a", "AAC"),
        ("aac", "AAC"),
        ("opus", "Opus"),
        ("vorbis", "Vorbis"),
        ("mp3", "MP3"),
        ("flac", "FLAC"),
    ];
    let codec = codec.to_ascii_lowercase();
    NAMES.iter().find(|(c, _)| codec.starts_with(c)).map_or("", |(_, n)| n)
}

fn picture(f: &Format) -> Option<&'static str> {
    match f.vcodec.as_deref() {
        Some("none") => None,
        Some(c) => Some(known_as(c)),
        None if matches!(
            f.ext.as_str(),
            "m4a" | "mp3" | "opus" | "ogg" | "oga" | "aac" | "wav" | "flac" | "weba"
        ) =>
        {
            None
        }
        None => Some(""),
    }
}

fn sound(f: &Format) -> Option<&'static str> {
    match f.acodec.as_deref() {
        Some("none") => None,
        Some(c) => Some(known_as(c)),
        None => Some(""),
    }
}

fn size(f: &Format) -> Option<u32> {
    let note = f.format_note.as_deref().unwrap_or_default();
    let said: Option<u32> = note
        .split_once('p')
        .and_then(|(n, _)| n.parse().ok())
        .filter(|n| (100..9000).contains(n));
    let (w, h) = (f.width.unwrap_or(0.0), f.height.unwrap_or(0.0));
    let short = if w > 0.0 && w < h { w } else { h };
    let by_width = if w > h { w * 9.0 / 16.0 } else { 0.0 };
    said.or_else(|| {
        let n = if w > h && by_width > short * 1.1 {
            by_width
        } else {
            short
        };
        (n > 0.0).then_some(n.round() as u32)
    })
}

fn rate(f: &Format) -> Option<u32> {
    f.fps.filter(|n| *n > 0.0 && *n < 1000.0).map(|n| n.round() as u32)
}

fn is_hdr(f: &Format) -> bool {
    f.dynamic_range.as_deref().is_some_and(|d| d != "SDR")
}

fn bytes(f: &Format, seconds: Option<f64>) -> Option<(u64, bool)> {
    let by_rate = || Some(f.tbr.filter(|t| *t > 0.0)? * 125.0 * seconds?);
    match f.filesize {
        Some(n) if n > 0.0 => Some((n as u64, false)),
        _ => f.filesize_approx.or_else(by_rate).map(|n| (n as u64, true)),
    }
}

fn best_sound<'a>(video: &'a Video, wanted: &[&str]) -> Option<&'a Format> {
    let only = video
        .formats
        .iter()
        .filter(|f| picture(f).is_none() && sound(f).is_some_and(|s| !s.is_empty()));
    let quality = |f: &&Format| {
        let note = f.format_note.as_deref().unwrap_or_default();
        let has = |n: f64| f.audio_channels.is_none_or(|c| c <= n);
        (
            wanted
                .iter()
                .rev()
                .position(|w| sound(f) == Some(w))
                .map_or(0, |p| p + 1),
            f.language_preference.unwrap_or(-1.0) as i64,
            !note.contains("DRC") && !f.id.ends_with("-drc"),
            has(2.0),
            f.is_file(),
        )
    };
    only.max_by_key(quality)
}

fn spoken(video: &Video) -> Vec<Audio> {
    let mut all: Vec<(i64, Audio)> = Vec::new();
    for f in video.formats.iter().filter(|f| sound(f).is_some()) {
        let Some(language) = f.language.clone().filter(|l| !l.is_empty()) else {
            continue;
        };
        let rank = f.language_preference.unwrap_or(-1.0) as i64;
        match all.iter_mut().find(|(_, a)| a.language == language) {
            Some((r, _)) => *r = rank.max(*r),
            None => all.push((
                rank,
                Audio {
                    language,
                    name: f.language_name.clone().unwrap_or_default(),
                    main: false,
                },
            )),
        }
    }
    all.sort_by_key(|(rank, _)| -rank);
    if all.len() < 2 {
        return Vec::new();
    }
    all[0].1.main = true;
    all.into_iter().map(|(_, a)| a).collect()
}

fn in_language(video: &Video, language: &str) -> Video {
    let fits = |f: &&Format| sound(f).is_none() || f.language.as_deref().is_none_or(|l| l == language);
    let is_there = |f: &Format| sound(f).is_some() && f.language.as_deref() == Some(language);
    let formats: Vec<_> = video.formats.iter().filter(fits).cloned().collect();
    let has_picture = |all: &[Format]| all.iter().any(|f| picture(f).is_some());
    if !video.formats.iter().any(is_there) || has_picture(&formats) != has_picture(&video.formats) {
        return video.clone();
    }
    Video {
        formats,
        ..video.clone()
    }
}

fn all(video: &Video) -> Vec<(Choice, Plan)> {
    let mut found: Vec<(Choice, Plan)> = Vec::new();
    let mut heights: Vec<Option<u32>> = video
        .formats
        .iter()
        .filter(|f| picture(f).is_some())
        .map(size)
        .collect();
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    for height in heights {
        let here = || {
            video
                .formats
                .iter()
                .filter(|f| picture(f).is_some() && size(f) == height)
        };
        let plain = here().rfind(|f| picture(f) == Some("H.264"));
        let other = here().rfind(|f| picture(f) != Some("H.264"));
        let calm = plain
            .filter(|p| rate(p).is_some_and(|r| r > 30))
            .and_then(|_| here().rfind(|f| picture(f) == Some("H.264") && rate(f).is_some_and(|r| r <= 30)));
        let first: Vec<&Format> = [plain, other, calm].into_iter().flatten().collect();
        let kind = |f: &Format| (picture(f), rate(f), is_hdr(f));
        let mut more: Vec<&Format> = Vec::new();
        for f in here().rev() {
            if !first.iter().chain(&more).any(|o| kind(o) == kind(f)) {
                more.push(f);
            }
        }
        for (list, is_more) in [(first, false), (more, true)] {
            let made = list.into_iter().filter_map(|f| with_sound(video, f, height));
            found.extend(made.map(|(c, p)| (Choice { more: is_more, ..c }, p)));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    let sounds = video.formats.iter().filter(|f| picture(f).is_none());
    for f in sounds.clone().rev() {
        let codec = sound(f).unwrap_or_default();
        if codec.is_empty() || seen.contains(&codec) {
            continue;
        }
        seen.push(codec);
        let Some(f) = best_sound(video, &[codec]).filter(|b| sound(b) == Some(codec)) else {
            continue;
        };
        let is_file = |ext: &str| f.is_file() && f.ext == ext;
        let ext = match codec {
            "AAC" => "m4a",
            "Opus" => "opus",
            "Vorbis" if is_file("ogg") => "ogg",
            "Vorbis" => "webm",
            "MP3" => "mp3",
            "FLAC" if is_file("flac") => "flac",
            "FLAC" => "m4a",
            _ => continue,
        };
        found.push(only_sound(
            video,
            f,
            ext,
            codec,
            f.is_file() && f.ext == ext && ext != "m4a",
        ));
    }
    let source = best_sound(video, &["AAC", "Opus"]).or_else(|| {
        let whole = || video.formats.iter().filter(|f| sound(f).is_some());
        whole()
            .rfind(|f| size(f).is_some_and(|h| h <= 480))
            .or_else(|| whole().next())
    });
    // Android has no encoder for MP3.
    if let Some(f) = source.filter(|_| !seen.contains(&"MP3") && cfg!(not(target_os = "android"))) {
        found.push(only_sound(video, f, "mp3", "MP3", false));
    }
    found
}

fn with_sound(video: &Video, f: &Format, height: Option<u32>) -> Option<(Choice, Plan)> {
    let codec = picture(f)?;
    let web = matches!(codec, "VP8" | "VP9");
    let mut formats = vec![f];
    let voice = match sound(f) {
        Some(s) => s,
        None => {
            let wanted: &[&str] = if web { &["Opus", "Vorbis"] } else { &["AAC", "MP3"] };
            let s = best_sound(video, wanted);
            formats.extend(s);
            s.and_then(sound).unwrap_or("")
        }
    };
    let alone = formats.len() == 1;
    let as_it_is = alone && f.is_file() && sound(f).is_some() && f.ext != "ts";
    let ext = if as_it_is {
        f.ext.clone()
    } else if web && matches!(voice, "Opus" | "Vorbis" | "") {
        "webm".into()
    } else if !web && matches!(voice, "AAC" | "MP3" | "") {
        "mp4".into()
    } else {
        "mkv".into()
    };
    let counted = formats.iter().filter(|f| !f.is_counted);
    let sizes: Option<Vec<_>> = counted.map(|f| bytes(f, video.seconds)).collect();
    let choice = Choice {
        kind: Kind::Video,
        sound: match sizes.as_deref() {
            Some([_, (sound, _)]) => Some(*sound),
            _ => None,
        },
        height,
        fps: rate(f),
        hdr: is_hdr(f),
        ext: ext.clone(),
        codec: codec.into(),
        bytes: sizes.as_ref().map(|s| s.iter().map(|(n, _)| n).sum()),
        about: sizes.is_some_and(|s| s.iter().any(|(_, about)| *about)),
        formats: formats.iter().map(|f| f.id.clone()).collect(),
        more: false,
    };
    let plan = Plan {
        kind: Kind::Video,
        formats: choice.formats.clone(),
        ext,
        as_it_is,
    };
    Some((choice, plan))
}

fn only_sound(video: &Video, f: &Format, ext: &str, codec: &str, as_it_is: bool) -> (Choice, Plan) {
    let size = bytes(f, video.seconds).filter(|_| sound(f) == Some(codec));
    let choice = Choice {
        kind: Kind::Audio,
        ext: ext.into(),
        codec: codec.into(),
        bytes: size.map(|(n, _)| n).or_else(|| {
            video
                .seconds
                .map(|s| (s * if ext == "mp3" { 24_000.0 } else { 16_000.0 }) as u64)
        }),
        about: size.is_none_or(|(_, about)| about),
        formats: vec![f.id.clone()],
        ..Default::default()
    };
    let plan = Plan {
        kind: Kind::Audio,
        formats: choice.formats.clone(),
        ext: ext.into(),
        as_it_is,
    };
    (choice, plan)
}

pub fn found(video: &Video) -> Found {
    Found {
        url: video.url.clone(),
        title: video.title.clone(),
        seconds: video.seconds,
        choices: all(video).into_iter().map(|(c, _)| c).collect(),
        audio: spoken(video),
        subtitles: video
            .subtitles
            .iter()
            .map(|t| Subtitles {
                language: t.language.clone(),
                name: t.name.clone(),
                automatic: t.automatic,
            })
            .collect(),
        entries: video
            .entries
            .iter()
            .map(|e| qldm_ipc::video::Entry {
                url: e.url.clone(),
                title: e.title.clone(),
                seconds: e.seconds,
                number: e.number,
                season: e.season,
                episode: e.episode,
                part: e.part.clone(),
                untitled: e.untitled,
            })
            .collect(),
        chapters: video.chapters.clone(),
    }
}

pub fn plan(video: &Video, wish: &Wish) -> Option<Plan> {
    let translated = wish.audio.as_deref().map(|language| in_language(video, language));
    let video = translated.as_ref().unwrap_or(video);
    let mut all: Vec<_> = all(video).into_iter().filter(|(c, _)| c.kind == wish.kind).collect();
    let same = |c: &Choice| match wish.audio {
        Some(_) if wish.kind == Kind::Video => c.formats.first() == wish.formats.first(),
        _ => c.formats == wish.formats,
    };
    let exact = |(c, _): &(Choice, Plan)| !wish.formats.is_empty() && same(c) && c.ext == wish.ext;
    let same_picture = |(c, _): &(Choice, Plan)| {
        c.kind == Kind::Video && c.ext == wish.ext && c.formats.first().is_some_and(|f| wish.formats.first() == Some(f))
    };
    if let Some(i) = all.iter().position(exact).or_else(|| all.iter().position(same_picture)) {
        return Some(all.swap_remove(i).1);
    }
    all.retain(|(c, _)| !c.more);
    if wish.kind == Kind::Video {
        if wish.ext == "mp4" && all.iter().any(|(c, _)| c.ext == "mp4") {
            all.retain(|(c, _)| c.ext == "mp4");
        }
        let fits = |h: Option<u32>| h.is_none() || wish.height.is_none_or(|most| h <= Some(most));
        let best = all.iter().map(|(c, _)| c.height).filter(|h| fits(*h)).max();
        let best = best.or_else(|| all.iter().map(|(c, _)| c.height).min());
        all.retain(|(c, _)| Some(c.height) == best);
    }
    let same = all.iter().position(|(c, _)| c.ext == wish.ext).unwrap_or(0);
    (!all.is_empty()).then(|| all.swap_remove(same).1)
}

impl Plan {
    /// Selects a kind of file that a part of a video can be written to.
    pub fn for_a_part(&mut self) {
        self.as_it_is = false;
        if qldm_mux::Container::by_ending(&self.ext).is_none() {
            self.ext = match (self.kind, self.ext.as_str()) {
                (Kind::Video, _) => "mkv",
                (Kind::Audio, "flac") => "m4a",
                (Kind::Audio, _) => "webm",
            }
            .into();
        }
    }
}

/// Finds the selected format again after the links were refreshed.
pub fn same_format<'a>(video: &'a Video, id: &str, like: Option<&Format>) -> Option<&'a Format> {
    let by_id = video.formats.iter().find(|f| f.id == id);
    by_id.or_else(|| {
        let like = like?;
        let is = |f: &&Format| {
            (picture(f), sound(f), size(f), &f.ext, f.is_file())
                == (picture(like), sound(like), size(like), &like.ext, like.is_file())
        };
        video.formats.iter().rfind(is)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(formats: &[&str]) -> Video {
        let one = |line: &&str| {
            let w: Vec<&str> = line.split_whitespace().collect();
            let some = |t: &str| (t != "-").then(|| t.to_string());
            Format {
                id: w[0].into(),
                ext: w[1].into(),
                protocol: w[2].into(),
                height: w[3].parse().ok(),
                vcodec: some(w[4]),
                acodec: some(w[5]),
                filesize: w[6].parse::<f64>().ok().map(|m| m * 1e6),
                tbr: Some(800.0),
                ..Default::default()
            }
        };
        Video {
            formats: formats.iter().map(one).collect(),
            seconds: Some(100.0),
            ..Default::default()
        }
    }

    fn lines(v: &Video) -> Vec<String> {
        let line = |c: &Choice| {
            format!(
                "{} {} {} {} {}{}{}",
                c.height.map_or("-".into(), |h| h.to_string()),
                c.ext,
                c.codec,
                c.formats.join("+"),
                if c.about { "~" } else { "" },
                c.bytes.map_or("?".into(), |b| (b / 1_000_000).to_string()),
                if c.more { " more" } else { "" }
            )
        };
        found(v).choices.iter().map(line).collect()
    }

    fn big_site() -> Video {
        video(&[
            "139 m4a https - none mp4a.40.5 4",
            "140-drc m4a https - none mp4a.40.2 10",
            "140 m4a https - none mp4a.40.2 10",
            "251 webm https - none opus 9",
            "258 m4a https - none ec-3 30",
            "773 m4a https - - - 26",
            "18 mp4 https 360 avc1.42 mp4a.40.2 30",
            "134 mp4 https 360 avc1.4d none 19",
            "299h mp4 m3u8_native 1080 avc1.64 none -",
            "299 mp4 https 1080 avc1.64 none 282",
            "303 webm https 1080 vp9 none 260",
            "399 mp4 https 1080 av01.0 none 135",
            "315 webm https 2160 vp9 none 1468",
            "401 mp4 https 2160 av01.0 none 701",
        ])
    }

    #[test]
    fn a_site_with_everything_apart() {
        assert_eq!(
            lines(&big_site()),
            [
                "2160 mp4 AV1 401+140 711",
                "2160 webm VP9 315+251 1477 more",
                "1080 mp4 H.264 299+140 292",
                "1080 mp4 AV1 399+140 145",
                "1080 webm VP9 303+251 269 more",
                "360 mp4 H.264 134+140 29",
                "- opus Opus 251 9",
                "- m4a AAC 140 10",
                "- mp3 MP3 140 ~2",
            ]
        );
    }

    #[test]
    fn other_kinds_of_sites() {
        let v = video(&["0 ogv https 300 - - 46", "1 mp4 https 360 - - 61"]);
        assert_eq!(lines(&v), ["360 mp4  1 61", "300 ogv  0 46", "- mp3 MP3 1 ~2"]);
        assert!(
            plan(
                &v,
                &Wish {
                    formats: vec!["1".into()],
                    ext: "mp4".into(),
                    ..Default::default()
                }
            )
            .unwrap()
            .as_it_is
        );
        let v = video(&[
            "720 mp4 m3u8_native 720 avc1.64 mp4a.40.2 -",
            "w webm http_dash_segments 480 vp9 none -",
            "o webm http_dash_segments - none opus -",
        ]);
        assert_eq!(
            lines(&v),
            [
                "720 mp4 H.264 720 ~10",
                "480 webm VP9 w+o ~20",
                "- opus Opus o ~10",
                "- mp3 MP3 o ~2"
            ]
        );
        assert!(
            !plan(&v, &Wish::default()).unwrap().as_it_is,
            "a stream is put into a proper file"
        );
        assert_eq!(lines(&video(&["1 mp4 https 720 avc1 none 5"])), ["720 mp4 H.264 1 5"]);
        assert_eq!(
            lines(&video(&["1 mp4 https 720 avc1 none 5", "2 webm https - none opus 1"]))[0],
            "720 mkv H.264 1+2 6"
        );
        let v = video(&["h mp3 m3u8_native - none mp3 -", "f mp3 https - none mp3 3"]);
        assert_eq!(lines(&v), ["- mp3 MP3 f 3"]);
        assert!(
            plan(
                &v,
                &Wish {
                    kind: Kind::Audio,
                    ..Default::default()
                }
            )
            .unwrap()
            .as_it_is
        );
    }

    #[test]
    fn sizes_as_people_call_them() {
        let f = |w: f64, h: f64, note: &str| {
            size(&Format {
                width: Some(w),
                height: Some(h),
                format_note: Some(note.into()),
                ..Default::default()
            })
        };
        assert_eq!(f(1920.0, 1080.0, ""), Some(1080));
        assert_eq!(f(1080.0, 1920.0, ""), Some(1080), "upright");
        assert_eq!(f(1920.0, 800.0, ""), Some(1080), "a wide film");
        assert_eq!(f(640.0, 480.0, ""), Some(480));
        assert_eq!(f(1920.0, 960.0, "1080p60"), Some(1080), "what the site says");
        assert_eq!(size(&Format::default()), None);
    }

    #[test]
    fn a_wish_for_a_video_that_nobody_looked_at() {
        let wish = |height, ext: &str| {
            let w = Wish {
                height,
                ext: ext.into(),
                ..Default::default()
            };
            plan(&big_site(), &w).unwrap().formats.join("+")
        };
        assert_eq!(wish(None, ""), "401+140");
        assert_eq!(wish(Some(1080), "mp4"), "299+140");
        assert_eq!(wish(Some(720), "mp4"), "134+140", "the next smaller one");
        assert_eq!(wish(Some(100), "mp4"), "134+140", "the smallest there is");
        let audio = |ext: &str| {
            let w = Wish {
                kind: Kind::Audio,
                ext: ext.into(),
                ..Default::default()
            };
            plan(&big_site(), &w).unwrap().ext
        };
        assert_eq!((audio("mp3").as_str(), audio("m4a").as_str()), ("mp3", "m4a"));
        assert!(
            plan(
                &video(&["1 mp4 https 720 avc1 none 5"]),
                &Wish {
                    kind: Kind::Audio,
                    ..Default::default()
                }
            )
            .is_none()
        );
    }

    #[test]
    fn languages_and_frame_rates() {
        let mut v = big_site();
        let sound = |id: &str, language: &str, rank: f64| Format {
            language: Some(language.into()),
            language_preference: Some(rank),
            ..Format {
                id: id.into(),
                ..v.formats[2].clone()
            }
        };
        let (en, de) = (sound("140-1", "en", 10.0), sound("140-0", "de", -1.0));
        v.formats
            .retain(|f| f.id != "140" && f.id != "140-drc" && f.id != "251" && f.id != "139");
        v.formats.extend([de, en]);
        let slow = Format {
            id: "298".into(),
            fps: Some(30.0),
            ..v.formats.iter().find(|f| f.id == "299").unwrap().clone()
        };
        v.formats
            .iter_mut()
            .filter(|f| f.id == "299")
            .for_each(|f| f.fps = Some(60.0));
        v.formats.insert(0, slow);

        let audio = found(&v).audio;
        assert_eq!(
            audio.iter().map(|a| (a.language.as_str(), a.main)).collect::<Vec<_>>(),
            [("en", true), ("de", false)]
        );
        let rates: Vec<_> = found(&v)
            .choices
            .iter()
            .filter(|c| c.height == Some(1080) && c.codec == "H.264")
            .map(|c| (c.fps, c.more))
            .collect();
        assert_eq!(rates[0], (Some(60), false));
        assert!(rates.contains(&(Some(30), false)), "{rates:?}");
        let mut wish = Wish {
            formats: vec!["298".into(), "140-1".into()],
            ext: "mp4".into(),
            ..Default::default()
        };
        assert_eq!(plan(&v, &wish).unwrap().formats, ["298", "140-1"]);
        wish.audio = Some("de".into());
        assert_eq!(plan(&v, &wish).unwrap().formats, ["298", "140-0"]);
        wish.audio = Some("fr".into());
        assert_eq!(
            plan(&v, &wish).unwrap().formats,
            ["298", "140-1"],
            "one that is not there"
        );
        assert!(found(&big_site()).audio.is_empty());
    }

    #[test]
    fn a_format_with_a_new_name() {
        let (old, new) = (
            video(&["hls-1200 mp4 m3u8 720 avc1 mp4a 5"]),
            video(&["x mp4 m3u8 360 avc1 mp4a 5", "hls-1207 mp4 m3u8 720 avc1 mp4a 5"]),
        );
        let like = &old.formats[0];
        assert_eq!(same_format(&new, "hls-1200", Some(like)).unwrap().id, "hls-1207");
        assert_eq!(same_format(&new, "x", Some(like)).unwrap().id, "x");
        assert!(same_format(&new, "gone", None).is_none());
    }
}
