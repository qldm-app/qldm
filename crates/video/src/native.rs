//! Finds videos in the page itself, without yt-dlp: direct files, HLS and DASH.

use qldm_engine::hls::{self, PROTECTED};
use qldm_engine::{Glance, Source, Unfound, glance};
use qldm_ipc::video::Page;
use roxmltree::{Document, Node};
use url::Url;

use crate::look::{Format, Fragment, Track, Video, no};

const LONGEST: usize = 16 << 20;
const TRIES: usize = 8;
const MOST_PARTS: usize = 200_000;

pub enum Seen {
    Video(Video),
    Page(Glance),
}

fn source(url: &str, page: &Page) -> Source {
    let origin = |u: &str| Url::parse(u).map(|u| u.origin()).ok();
    Source {
        url: url.into(),
        referer: page.referer.clone(),
        user_agent: page.user_agent.clone(),
        cookie: page.cookie.clone().filter(|_| origin(url) == origin(&page.url)),
        ..Default::default()
    }
}

pub fn read(url: &str, page: &Page) -> Result<Seen, Unfound> {
    let seen = glance(source(url, page), LONGEST)?;
    let kind = seen.content_type.as_deref().unwrap_or_default().to_ascii_lowercase();
    let text = String::from_utf8_lossy(&seen.start);
    let begin = text.trim_start_matches('\u{feff}').trim_start();
    if begin.starts_with("#EXTM3U") {
        return hls_video(&text, &seen.url, page).map(Seen::Video);
    }
    if begin.starts_with('<') && text.contains("<MPD") {
        return dash_video(&text, &seen.url, page).map(Seen::Video);
    }
    match file_kind(&seen.start, &kind, &seen.url) {
        Some(ext) => Ok(Seen::Video(file_video(ext, &seen, page))),
        None if begin.starts_with('<') || kind.contains("html") => Ok(Seen::Page(seen)),
        None => Err(no("no video found at this address", false)),
    }
}

/// Detects the file type from the first bytes, the content type and the URL.
fn file_kind(start: &[u8], kind: &str, url: &str) -> Option<&'static str> {
    let has = |text: &[u8]| {
        start
            .iter()
            .take(100)
            .collect::<Vec<_>>()
            .windows(text.len())
            .any(|w| w.iter().zip(text).all(|(a, b)| **a == *b))
    };
    let ending = Url::parse(url)
        .ok()
        .and_then(|u| Some(u.path().rsplit_once('.')?.1.to_ascii_lowercase()));
    let is_media = kind.starts_with("video/") || kind.starts_with("audio/");
    Some(match start {
        [_, _, _, _, b'f', b't', b'y', b'p', b'M', b'4', b'A' | b'B', ..] => "m4a",
        [_, _, _, _, b'f', b't', b'y', b'p', b'q', b't', ..] => "mov",
        [_, _, _, _, b'f', b't', b'y', b'p', b, ..] if !matches!(b, b'h' | b'a') || is_media => "mp4",
        [_, _, _, _, b'm', b'o', b'o', b'v', ..] | [_, _, _, _, b's', b't', b'y', b'p', ..] => "mp4",
        [0x1A, 0x45, 0xDF, 0xA3, ..] => {
            if has(b"webm") {
                "webm"
            } else {
                "mkv"
            }
        }
        [b'O', b'g', b'g', b'S', ..] => {
            if has(b"OpusHead") {
                "opus"
            } else if kind.starts_with("video/") {
                "ogv"
            } else {
                "ogg"
            }
        }
        [b'I', b'D', b'3', ..] => "mp3",
        [b'f', b'L', b'a', b'C', ..] => "flac",
        [b'F', b'L', b'V', 1, ..] => "flv",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'A', b'V', b'I', ..] => "avi",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', ..] => "wav",
        [0x47, ..] if start.get(188) == Some(&0x47) => "ts",
        [0xFF, second, ..] if is_media && second & 0xF6 == 0xF0 => "aac",
        [0xFF, second, ..] if is_media && second & 0xE0 == 0xE0 => "mp3",
        _ if is_media && !start.is_empty() => {
            const KNOWN: [&str; 14] = [
                "mp4", "m4v", "m4a", "webm", "mkv", "mov", "mp3", "ogg", "ogv", "flv", "avi", "wmv", "mpg", "3gp",
            ];
            KNOWN
                .into_iter()
                .find(|k| ending.as_deref() == Some(k))
                .unwrap_or("mp4")
        }
        _ => return None,
    })
}

fn stem(url: &str) -> String {
    let url = Url::parse(url).ok();
    let name = url
        .as_ref()
        .and_then(|u| u.path_segments()?.rfind(|s| !s.is_empty()).map(str::to_string));
    let name = name
        .map(|n| qldm_engine::names::from_url(&format!("http://x/{n}")).unwrap_or(n))
        .unwrap_or_default();
    name.rsplit_once('.').map_or(name.as_str(), |(n, _)| n).to_string()
}

fn title(page: &Page, url: &str) -> String {
    const NOTHING: [&str; 12] = [
        "",
        "master",
        "index",
        "playlist",
        "manifest",
        "main",
        "video",
        "stream",
        "hls",
        "dash",
        "chunklist",
        "media",
    ];
    let own = page.title.clone().filter(|t| !t.trim().is_empty());
    own.unwrap_or_else(|| {
        let name = stem(url);
        if !NOTHING.contains(&name.to_ascii_lowercase().as_str()) {
            return name;
        }
        let parsed = Url::parse(url).ok();
        let folder = parsed
            .as_ref()
            .and_then(|u| u.path_segments()?.rev().nth(1).map(str::to_string));
        folder.filter(|f| f.len() > 3).unwrap_or_else(|| "Video".into())
    })
}

fn asked_as(mut f: Format, page: &Page) -> Format {
    let origin = |u: &str| Url::parse(u).map(|u| u.origin()).ok();
    for (name, value) in [("Referer", &page.referer), ("User-Agent", &page.user_agent)] {
        if let Some(v) = value {
            f.http_headers.insert(name.into(), v.clone());
        }
    }
    if origin(&f.url) == origin(&page.url)
        && let (Some(cookie), Some(host)) = (
            &page.cookie,
            Url::parse(&f.url).ok().and_then(|u| u.host_str().map(str::to_string)),
        )
    {
        let each: Vec<String> = cookie.split("; ").map(|c| format!("{c}; Domain={host}")).collect();
        f.cookies = Some(each.join("; "));
    }
    f
}

fn file_video(ext: &str, seen: &Glance, page: &Page) -> Video {
    let is_sound = matches!(ext, "m4a" | "mp3" | "opus" | "ogg" | "flac" | "wav" | "aac");
    let format = Format {
        id: "file".into(),
        url: seen.url.clone(),
        ext: ext.into(),
        protocol: "https".into(),
        vcodec: is_sound.then(|| "none".into()),
        acodec: match ext {
            "mp3" | "opus" | "flac" | "aac" => Some(ext.into()),
            "m4a" => Some("mp4a".into()),
            _ => None,
        },
        filesize: seen.total.map(|n| n as f64),
        ..Default::default()
    };
    Video {
        url: page.url.clone(),
        title: title(page, &seen.url),
        formats: vec![asked_as(format, page)],
        ..Default::default()
    }
}

fn codecs(all: &str) -> (Option<String>, Option<String>) {
    const PICTURES: [&str; 11] = [
        "avc", "hvc", "hev", "dvh", "dav1", "av01", "vp8", "vp9", "vp08", "vp09", "mp4v",
    ];
    let list = || all.split(',').map(str::trim).filter(|c| !c.is_empty());
    let is_picture = |c: &&str| PICTURES.iter().any(|p| c.starts_with(p));
    let is_text = |c: &&str| c.starts_with("wvtt") || c.starts_with("stpp");
    let picture = list().find(is_picture);
    let sound = list().find(|c| !is_picture(c) && !is_text(c));
    let or_none = |c: Option<&str>| Some(c.unwrap_or("none").to_string());
    if picture.is_none() && sound.is_none() {
        (None, None)
    } else {
        (or_none(picture), or_none(sound))
    }
}

fn measured(parts: &[hls::Part], page: &Page) -> Option<f64> {
    const ASKED: usize = 5;
    let rate = |bytes: u64, seconds: f64| (seconds > 0.0 && bytes > 0).then_some(bytes as f64 * 8.0 / seconds);
    if parts.iter().all(|p| p.range.is_some()) {
        let bytes = parts.iter().filter_map(|p| p.range).map(|(_, len)| len).sum();
        return rate(bytes, parts.iter().map(|p| p.seconds).sum());
    }
    let n = parts.len().min(ASKED);
    let some: Vec<&hls::Part> = (0..n).map(|i| &parts[(2 * i + 1) * parts.len() / (2 * n)]).collect();
    let sizes = qldm_engine::sizes(some.iter().map(|p| source(&p.url, page)).collect());
    let told: Vec<(u64, f64)> = some
        .iter()
        .zip(sizes)
        .filter_map(|(p, s)| Some((s?, p.seconds)))
        .collect();
    if 2 * told.len() < n {
        return None;
    }
    rate(told.iter().map(|t| t.0).sum(), told.iter().map(|t| t.1).sum())
}

fn hls_video(text: &str, url: &str, page: &Page) -> Result<Video, Unfound> {
    let bad = |e: String| no(e, false);
    let mut video = Video {
        url: page.url.clone(),
        title: title(page, url),
        ..Default::default()
    };
    let stream = |id: String, url: &str| Format {
        id,
        url: url.into(),
        ext: "mp4".into(),
        protocol: "m3u8_native".into(),
        ..Default::default()
    };
    let Some(master) = hls::master(text, url).map_err(bad)? else {
        let hls::Playlist::Parts(parts) = hls::parse(text, url).map_err(bad)? else {
            return Err(no("the playlist contains no video", false));
        };
        video.seconds = Some(parts.iter().map(|p| p.seconds).sum()).filter(|s| *s > 0.0);
        let only = Format {
            tbr: measured(&parts, page).map(|r| r / 1000.0),
            ..stream("hls".into(), url)
        };
        video.formats.push(asked_as(only, page));
        return Ok(video);
    };
    let mut variants = master.variants;
    variants.sort_by_key(|v| (v.height, v.bandwidth));
    let best = variants.last();
    let url_of_best = best.map(|v| v.url.clone()).unwrap_or_default();
    let (at, list) = qldm_engine::fetch_small(source(&url_of_best, page), LONGEST)?;
    let mut real = 1.0;
    if let hls::Playlist::Parts(parts) = hls::parse(&String::from_utf8_lossy(&list), &at).map_err(bad)? {
        video.seconds = Some(parts.iter().map(|p| p.seconds).sum()).filter(|s| *s > 0.0);
        if let Some(v) = best.filter(|v| v.average.is_none() && v.bandwidth > 0)
            && let Some(rate) = measured(&parts, page)
        {
            let sound = if v.audio.is_some() { 128_000.0 } else { 0.0 };
            real = ((rate + sound) / v.bandwidth as f64).clamp(0.05, 1.5);
        }
    }
    for r in master.renditions.iter().filter(|r| !r.is_subtitles) {
        let Some(url) = &r.url else { continue };
        let goes_with = variants.iter().find(|v| v.audio.as_ref() == Some(&r.group));
        let codec = goes_with.and_then(|v| codecs(&v.codecs).1).filter(|c| c != "none");
        video.formats.push(asked_as(
            Format {
                vcodec: Some("none".into()),
                acodec: Some(codec.unwrap_or_else(|| "mp4a".into())),
                ext: "m4a".into(),
                language: r.language.clone(),
                language_name: Some(r.name.clone()).filter(|n| !n.is_empty()),
                language_preference: Some(if r.is_default { 1.0 } else { 0.0 }),
                audio_channels: r.channels.map(f64::from),
                is_counted: true,
                ..stream(format!("sound-{}-{}", r.group, r.name), url)
            },
            page,
        ));
    }
    for v in &variants {
        let (picture, sound) = codecs(&v.codecs);
        let apart = v.audio.as_ref().is_some_and(|g| {
            let mut group = master.renditions.iter().filter(|r| !r.is_subtitles && r.group == *g);
            group.clone().next().is_some() && group.all(|r| r.url.is_some())
        });
        let only_sound = picture.as_deref() == Some("none") && v.height.is_none();
        if only_sound && apart {
            continue;
        }
        video.formats.push(asked_as(
            Format {
                width: v.width.map(f64::from),
                height: v.height.map(f64::from),
                fps: v.fps,
                vcodec: if only_sound {
                    Some("none".into())
                } else {
                    picture.filter(|p| p != "none")
                },
                acodec: if apart { Some("none".into()) } else { sound },
                tbr: Some(v.average.map_or(v.bandwidth as f64 * real, |a| a as f64) / 1000.0).filter(|t| *t > 0.0),
                dynamic_range: v.hdr.then(|| "HDR".into()),
                ..stream(format!("hls-{}-{}", v.height.unwrap_or(0), v.bandwidth), &v.url)
            },
            page,
        ));
    }
    for r in master.renditions.iter().filter(|r| r.is_subtitles) {
        let language = r.language.clone().unwrap_or_else(|| r.name.clone());
        if let Some(url) = &r.url
            && !video.subtitles.iter().any(|t| t.language == language)
        {
            video.subtitles.push(Track {
                name: if r.name.is_empty() {
                    language.clone()
                } else {
                    r.name.clone()
                },
                language,
                automatic: false,
                url: url.clone(),
                ext: "vtt".into(),
            });
        }
    }
    Ok(video)
}

fn duration(text: &str) -> Option<f64> {
    let (mut seconds, mut number, mut in_time) = (0.0, String::new(), false);
    for c in text.strip_prefix('P')?.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' | '.' => number.push(c),
            _ => {
                let unit = match (c, in_time) {
                    ('D', _) => 86400.0,
                    ('H', true) => 3600.0,
                    ('M', true) => 60.0,
                    ('S', true) => 1.0,
                    _ => return None,
                };
                seconds += std::mem::take(&mut number).parse::<f64>().ok()? * unit;
            }
        }
    }
    Some(seconds).filter(|s| s.is_finite())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn fill_in(template: &str, id: &str, bandwidth: &str, number: u64, time: u64) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('$') {
        out += before;
        let Some((name, next)) = after.split_once('$') else {
            rest = after;
            break;
        };
        rest = next;
        let (name, width) = name.split_once('%').unwrap_or((name, ""));
        let width = width
            .trim_end_matches(['d', 'x', 'u'])
            .trim_start_matches('0')
            .parse::<usize>()
            .unwrap_or(1);
        match name {
            "" => out.push('$'),
            "RepresentationID" => out += id,
            "Bandwidth" => out += bandwidth,
            "Number" => out += &format!("{number:0w$}", w = width.min(40)),
            "Time" => out += &format!("{time:0w$}", w = width.min(40)),
            _ => {}
        }
    }
    out + rest
}

fn dash_parts(levels: &[Node<'_, '_>], base: &Url, seconds: Option<f64>) -> Result<Option<Vec<Fragment>>, Unfound> {
    let damaged = || no("the video manifest is damaged", false);
    let (id, bandwidth) = (
        levels[0].attribute("id").unwrap_or_default(),
        levels[0].attribute("bandwidth").unwrap_or_default(),
    );
    let of = |name: &'static str| -> Vec<Node<'_, '_>> { levels.iter().filter_map(|l| child(*l, name)).collect() };
    let join = |relative: &str| base.join(relative).map(|u| u.to_string()).map_err(|_| damaged());
    let part = |url: String, duration: f64| Fragment {
        url: Some(url),
        path: None,
        duration: Some(duration),
    };
    let mut parts = Vec::new();
    let templates = of("SegmentTemplate");
    if !templates.is_empty() {
        let attribute = |name: &str| templates.iter().find_map(|t| t.attribute(name));
        let number = |name: &str| attribute(name).and_then(|v| v.parse::<u64>().ok());
        let scale = number("timescale").filter(|s| *s > 0).unwrap_or(1) as f64;
        let mut count = number("startNumber").unwrap_or(1);
        if let Some(first) = attribute("initialization") {
            parts.push(part(join(&fill_in(first, id, bandwidth, 0, 0))?, 0.0));
        }
        let media = attribute("media").ok_or_else(damaged)?;
        if let Some(line) = templates.iter().find_map(|t| child(*t, "SegmentTimeline")) {
            let end = seconds.map(|s| (s * scale) as u64 + number("presentationTimeOffset").unwrap_or(0));
            let mut time = 0u64;
            let all: Vec<_> = line.children().filter(|c| c.tag_name().name() == "S").collect();
            for (i, s) in all.iter().enumerate() {
                let get = |name: &str| s.attribute(name).and_then(|v| v.parse::<i64>().ok());
                time = get("t").and_then(|t| u64::try_from(t).ok()).unwrap_or(time);
                let each = get("d")
                    .and_then(|d| u64::try_from(d).ok())
                    .filter(|d| *d > 0)
                    .ok_or_else(damaged)?;
                let more = match get("r").unwrap_or(0) {
                    ..0 => {
                        let next = all
                            .get(i + 1)
                            .and_then(|n| n.attribute("t")?.parse::<u64>().ok())
                            .or(end);
                        next.ok_or_else(damaged)?
                            .saturating_sub(time)
                            .div_ceil(each)
                            .saturating_sub(1)
                    }
                    r => r as u64,
                };
                for _ in 0..=more {
                    parts.push(part(
                        join(&fill_in(media, id, bandwidth, count, time))?,
                        each as f64 / scale,
                    ));
                    (count, time) = (count + 1, time.saturating_add(each));
                    if parts.len() > MOST_PARTS {
                        return Err(damaged());
                    }
                }
            }
        } else {
            let each = number("duration").filter(|d| *d > 0).ok_or_else(damaged)? as f64 / scale;
            let last = attribute("endNumber").and_then(|n| n.parse::<u64>().ok());
            let many = match (last, seconds) {
                (Some(n), _) => n.saturating_sub(count) + 1,
                (None, Some(s)) => ((s - 0.001) / each).ceil().max(1.0) as u64,
                _ => return Err(damaged()),
            };
            if many > MOST_PARTS as u64 {
                return Err(damaged());
            }
            for i in 0..many {
                let time = number("duration").unwrap_or(0).saturating_mul(i);
                parts.push(part(join(&fill_in(media, id, bandwidth, count + i, time))?, each));
            }
        }
        return Ok(Some(parts));
    }
    if let Some(list) = of("SegmentList").first() {
        let scale: f64 = list.attribute("timescale").and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let each = list
            .attribute("duration")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            / scale.max(1.0);
        if let Some(first) = child(*list, "Initialization").and_then(|i| i.attribute("sourceURL")) {
            parts.push(part(join(first)?, 0.0));
        }
        for s in list
            .children()
            .filter(|c| c.tag_name().name() == "SegmentURL")
            .take(MOST_PARTS)
        {
            let media = s
                .attribute("media")
                .ok_or_else(|| no("unsupported video protocol", false))?;
            parts.push(part(join(media)?, each));
        }
        return if parts.is_empty() {
            Err(damaged())
        } else {
            Ok(Some(parts))
        };
    }
    Ok(None)
}

fn dash_video(text: &str, url: &str, page: &Page) -> Result<Video, Unfound> {
    let bad = |_| no("the video manifest is damaged", false);
    let document = Document::parse(text.trim_start_matches('\u{feff}').trim_start()).map_err(bad)?;
    let mpd = document.root_element();
    if mpd.attribute("type") == Some("dynamic") {
        return Err(no("live streams can be downloaded only after they end", false));
    }
    let base_of = |base: &Url, n: Node<'_, '_>| -> Url {
        let relative = child(n, "BaseURL").and_then(|b| b.text().map(|t| t.trim().to_string()));
        relative
            .and_then(|r| base.join(&r).ok())
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .unwrap_or_else(|| base.clone())
    };
    let base = base_of(&Url::parse(url).map_err(|_| no("invalid address", false))?, mpd);
    let whole = mpd.attribute("mediaPresentationDuration").and_then(duration);
    let mut video = Video {
        url: page.url.clone(),
        title: title(page, url),
        ..Default::default()
    };
    let periods: Vec<_> = mpd.children().filter(|c| c.tag_name().name() == "Period").collect();
    let (mut protected, mut total) = (false, 0.0);
    for (n, period) in periods.iter().enumerate() {
        let start = |p: &Node<'_, '_>| p.attribute("start").and_then(duration);
        let end = periods.get(n + 1).and_then(start).or(whole);
        let seconds = period
            .attribute("duration")
            .and_then(duration)
            .or(end.map(|e| e - start(period).unwrap_or(total)));
        total += seconds.unwrap_or(0.0);
        let base = base_of(&base, *period);
        for set in period.children().filter(|c| c.tag_name().name() == "AdaptationSet") {
            let base = base_of(&base, set);
            for r in set.children().filter(|c| c.tag_name().name() == "Representation") {
                if [set, r].iter().any(|n| child(*n, "ContentProtection").is_some()) {
                    protected = true;
                    continue;
                }
                let get = |name: &str| r.attribute(name).or_else(|| set.attribute(name));
                let mime = get("mimeType").or_else(|| get("contentType")).unwrap_or_default();
                let base = base_of(&base, r);
                let language = set.attribute("lang").map(str::to_string);
                let label = child(set, "Label").and_then(|l| l.text()).map(|t| t.trim().to_string());
                if mime.starts_with("text") {
                    let language = language.unwrap_or_else(|| "und".into());
                    if mime == "text/vtt" && n == 0 && child(r, "BaseURL").is_some() {
                        video.subtitles.push(Track {
                            name: label.unwrap_or_else(|| language.clone()),
                            language,
                            automatic: false,
                            url: base.to_string(),
                            ext: "vtt".into(),
                        });
                    }
                    continue;
                }
                let is_sound = mime.starts_with("audio");
                if !is_sound && !mime.starts_with("video") {
                    continue;
                }
                let (picture, sound) = codecs(get("codecs").unwrap_or_default());
                let bandwidth: Option<f64> = r.attribute("bandwidth").and_then(|b| b.parse().ok());
                let id = r.attribute("id").unwrap_or_default().to_string();
                let parts = dash_parts(&[r, set, *period], &base, seconds)?;
                let is_file = parts.is_none();
                let number = |name: &str| get(name).and_then(|v| v.parse::<f64>().ok());
                let format = Format {
                    id: if id.is_empty() {
                        format!("dash-{}", video.formats.len())
                    } else {
                        id
                    },
                    url: base.to_string(),
                    ext: match (mime, is_sound) {
                        ("audio/webm" | "video/webm", _) => "webm",
                        (_, true) => "m4a",
                        _ => "mp4",
                    }
                    .into(),
                    protocol: if is_file { "https" } else { "http_dash_segments" }.into(),
                    width: number("width"),
                    height: number("height"),
                    fps: get("frameRate").and_then(|f| {
                        let (a, b) = f.split_once('/').unwrap_or((f, "1"));
                        Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok().filter(|b| *b > 0.0)?)
                    }),
                    vcodec: if is_sound {
                        Some("none".into())
                    } else {
                        picture.filter(|p| p != "none")
                    },
                    acodec: if is_sound {
                        sound.or_else(|| Some("mp4a".into()))
                    } else {
                        sound.or_else(|| Some("none".into()))
                    },
                    tbr: bandwidth.map(|b| b / 1000.0),
                    language: language.filter(|l| l != "und"),
                    language_name: label,
                    fragments: parts,
                    ..Default::default()
                };
                if n == 0 {
                    video.formats.push(asked_as(format, page));
                } else if let Some(before) = video.formats.iter_mut().find(|f| {
                    f.id == format.id
                        || (f.height, &f.vcodec, &f.acodec, &f.language)
                            == (format.height, &format.vcodec, &format.acodec, &format.language)
                }) && let (Some(all), Some(more)) = (&mut before.fragments, format.fragments)
                {
                    all.extend(more);
                }
            }
        }
    }
    video.seconds = whole.or(Some(total)).filter(|s| *s > 0.0);
    video.formats.sort_by(|a, b| {
        let key = |f: &Format| (f.height.unwrap_or(0.0), f.tbr.unwrap_or(0.0));
        key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    if video.formats.is_empty() {
        return Err(no(
            if protected {
                PROTECTED
            } else {
                "no video found on this page"
            },
            false,
        ));
    }
    Ok(video)
}

struct Tag<'a> {
    name: String,
    attributes: Vec<(String, String)>,
    after: &'a str,
}

impl Tag<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let entity = rest[1..].split_once(';').map(|(e, _)| e).filter(|e| e.len() <= 8);
        let found = entity.and_then(|e| match e {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            _ => {
                let n = e.strip_prefix('#')?;
                let n = n
                    .strip_prefix(['x', 'X'])
                    .map_or(n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
                char::from_u32(n)
            }
        });
        match (found, entity) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn tags(html: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut rest = html;
    std::iter::from_fn(move || {
        loop {
            let at = rest.find('<')?;
            rest = &rest[at + 1..];
            let len = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            if len == 0 {
                continue;
            }
            let name = rest[..len].to_ascii_lowercase();
            let mut body = &rest[len..];
            let mut attributes = Vec::new();
            loop {
                body = body.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
                if body.is_empty() || body.starts_with('>') || attributes.len() > 100 {
                    break;
                }
                let end = body
                    .find(|c: char| c.is_whitespace() || matches!(c, '=' | '>'))
                    .unwrap_or(body.len());
                let key = body[..end].to_ascii_lowercase();
                body = body[end..].trim_start();
                let Some(value) = body.strip_prefix('=').map(str::trim_start) else {
                    attributes.push((key, String::new()));
                    body = if end == 0 {
                        body.get(1..).unwrap_or_default()
                    } else {
                        body
                    };
                    continue;
                };
                let (value, next) = match value.chars().next() {
                    Some(q @ ('"' | '\'')) => value[1..].split_once(q).unwrap_or((&value[1..], "")),
                    _ => value.split_at(
                        value
                            .find(|c: char| c.is_whitespace() || c == '>')
                            .unwrap_or(value.len()),
                    ),
                };
                attributes.push((key, plain(value)));
                body = next;
            }
            let after = body.strip_prefix('>').unwrap_or(body);
            rest = after;
            return Some(Tag {
                name,
                attributes,
                after,
            });
        }
    })
}

#[derive(Debug, PartialEq)]
struct Mention {
    url: String,
    height: Option<f64>,
}

fn mentions(html: &str, base: &Url) -> (Option<String>, Vec<Mention>) {
    let (mut title, mut heading) = (None, None);
    let mut files: Vec<Mention> = Vec::new();
    let add = |list: &mut Vec<Mention>, address: &str, height: Option<f64>| {
        if let Ok(url) = base.join(address.trim())
            && matches!(url.scheme(), "http" | "https")
            && (!is_at_home(&url) || is_at_home(base))
            && !address.trim().is_empty()
            && !list.iter().any(|m| m.url == url.as_str())
        {
            list.push(Mention {
                url: url.into(),
                height,
            });
        }
    };
    let size = |t: &Tag<'_>| {
        ["label", "size", "res", "title", "data-res"].iter().find_map(|a| {
            let digits: String = t
                .get(a)?
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<f64>().ok().filter(|n| (100.0..=4320.0).contains(n))
        })
    };
    let mut in_video = false;
    for t in tags(html) {
        match t.name.as_str() {
            "video" | "audio" => {
                in_video = true;
                if let Some(src) = t.get("src").or_else(|| t.get("data-src")) {
                    add(&mut files, src, size(&t));
                }
            }
            "source" if in_video => {
                if let Some(src) = t.get("src").or_else(|| t.get("data-src")) {
                    add(&mut files, src, size(&t));
                }
            }
            "meta" => {
                let name = t.get("property").or_else(|| t.get("name")).unwrap_or_default();
                let content = t.get("content").unwrap_or_default();
                match name {
                    "og:title" => title = Some(content.to_string()),
                    "og:video" | "og:video:url" | "og:video:secure_url" | "twitter:player:stream" | "og:audio" => {
                        add(&mut files, content, None);
                    }
                    _ => {}
                }
            }
            "title" if heading.is_none() => heading = t.after.split_once('<').map(|(h, _)| plain(h).trim().to_string()),
            _ => {}
        }
    }
    let text = html
        .replace("\\/", "/")
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\u0026", "&")
        .replace("&amp;", "&");
    let mut streams = Vec::new();
    for ending in [".m3u8", ".mpd", ".mp4", ".webm"] {
        for (at, _) in text.match_indices(ending).take(200) {
            let is_end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '\\' | '`' | '(' | ')');
            let from = text[..at]
                .rfind(is_end)
                .map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
            let to = text[at..].find(is_end).map_or(text.len(), |i| at + i);
            let found = &text[from..to];
            let goes_on = text[at + ending.len()..to]
                .chars()
                .next()
                .is_none_or(|c| matches!(c, '?' | '#' | '&'));
            if goes_on && found.len() < 4000 && (found.contains("://") || found.starts_with('/')) {
                add(
                    if ending.starts_with(".m") && ending != ".mp4" {
                        &mut streams
                    } else {
                        &mut files
                    },
                    found,
                    None,
                );
            }
        }
    }
    let is_stream = |m: &Mention| m.url.contains(".m3u8") || m.url.contains(".mpd");
    let (first, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(is_stream);
    let mut all = first;
    for m in streams.into_iter().chain(rest) {
        if !all.contains(&m) {
            all.push(m);
        }
    }
    (title.or(heading).filter(|t| !t.is_empty()), all)
}

fn is_at_home(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => {
            d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || !d.contains('.')
        }
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xFE00) == 0xFC00
                || (ip.segments()[0] & 0xFFC0) == 0xFE80
        }
        None => true,
    }
}

pub fn on_page(seen: &Glance, page: &Page, stopped: &dyn Fn() -> bool) -> Result<Option<Video>, Unfound> {
    let base = Url::parse(&seen.url).map_err(|_| no("invalid address", false))?;
    let (title, all) = mentions(&String::from_utf8_lossy(&seen.start), &base);
    let asked = Page {
        referer: Some(seen.url.clone()),
        title: page.title.clone().or(title),
        ..page.clone()
    };
    let mut problem = None;
    let mut files: Option<Video> = None;
    for m in all.into_iter().take(TRIES) {
        if stopped() {
            return Err(no("stopped", true));
        }
        match read(&m.url, &asked) {
            Ok(Seen::Video(v)) if !v.formats.iter().all(Format::is_file) => return Ok(Some(v)),
            Ok(Seen::Video(mut v)) => {
                for f in &mut v.formats {
                    f.height = m.height;
                }
                match &mut files {
                    None => files = Some(v),
                    Some(all) => {
                        for mut f in v.formats {
                            f.id = format!("file-{}", all.formats.len());
                            if !all.formats.iter().any(|o| o.url == f.url) {
                                all.formats.push(f);
                            }
                        }
                    }
                }
            }
            Ok(Seen::Page(_)) => {}
            Err(e) if e.why == PROTECTED => problem = Some(e),
            Err(_) => {}
        }
    }
    match (files, problem) {
        (Some(mut v), _) => {
            let key = |f: &Format| {
                (
                    f.height.unwrap_or(0.0) as u32,
                    ["webm", "mp4"].iter().position(|e| *e == f.ext),
                )
            };
            v.formats.sort_by_key(key);
            Ok(Some(v))
        }
        (None, Some(e)) => Err(e),
        (None, None) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        Page {
            url: "https://s.example/m.mpd".into(),
            cookie: Some("a=1; b=2".into()),
            ..Default::default()
        }
    }

    fn parts(f: &Format) -> Vec<String> {
        f.source().unwrap().parts.unwrap().into_iter().map(|p| p.url).collect()
    }

    #[test]
    fn times_and_templates() {
        assert_eq!(duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(duration("P1DT0.5S"), Some(86400.5));
        assert_eq!((duration("5"), duration("PTxS")), (None, None));
        assert_eq!(
            fill_in(
                "$RepresentationID$/$Number%05d$-$Time$-$Bandwidth$$$.m4s",
                "v",
                "9",
                7,
                80
            ),
            "v/00007-80-9$.m4s"
        );
        assert_eq!(fill_in("a$b", "", "", 0, 0), "ab");
    }

    #[test]
    fn the_size_of_a_stream_comes_from_its_parts_and_not_from_its_peak() {
        let s = testkit::Server::start(|asked, out| {
            let list = |parts: usize| {
                let parts: String = (0..parts).map(|i| format!("#EXTINF:2,\n/{i}.ts\n")).collect();
                format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n{parts}#EXT-X-ENDLIST\n")
            };
            let variant =
                |about: &str, height: u32| format!("#EXT-X-STREAM-INF:{about},RESOLUTION=100x{height}\n/list.m3u8\n");
            let how = testkit::Serve::default();
            match asked.path.as_str() {
                "/peak.m3u8" => {
                    let text = format!(
                        "#EXTM3U\n{}{}",
                        variant("BANDWIDTH=1000000", 720),
                        variant("BANDWIDTH=500000", 360)
                    );
                    testkit::send_file(asked, out, text.as_bytes(), how)
                }
                "/average.m3u8" => {
                    let text = format!(
                        "#EXTM3U\n{}",
                        variant("BANDWIDTH=1000000,AVERAGE-BANDWIDTH=700000", 720)
                    );
                    testkit::send_file(asked, out, text.as_bytes(), how)
                }
                "/list.m3u8" => testkit::send_file(asked, out, list(50).as_bytes(), how),
                _ => testkit::send_file(asked, out, &vec![7; 100_000], how),
            }
        });
        let rates = |path: &str| {
            let Seen::Video(v) = read(&s.url(path), &Page::default()).unwrap() else {
                panic!()
            };
            assert_eq!(v.seconds, Some(100.0));
            v.formats.iter().map(|f| f.tbr.unwrap().round()).collect::<Vec<_>>()
        };
        assert_eq!(rates("/peak.m3u8"), [200.0, 400.0]);
        assert_eq!(s.asked(), 2 + 5, "a few parts are enough");
        assert_eq!(rates("/average.m3u8"), [700.0]);
        assert_eq!(rates("/list.m3u8"), [400.0]);
    }

    #[test]
    fn a_dash_list() {
        let mpd = r#"<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT9.9S">
          <Period><AdaptationSet mimeType="video/mp4" frameRate="30000/1001"><SegmentTemplate timescale="10" duration="40" startNumber="1"
            initialization="$RepresentationID$/i.mp4" media="$RepresentationID$/$Number%03d$.m4s"/>
            <Representation id="lo" codecs="avc1.4d" width="640" height="360" bandwidth="500000"/>
            <Representation id="hi" codecs="avc1.64" width="1920" height="1080" bandwidth="4000000"/></AdaptationSet>
          <AdaptationSet mimeType="audio/mp4" lang="de" codecs="mp4a.40.2"><SegmentTemplate timescale="10" media="a/$Time$.m4s" initialization="a/i.mp4">
            <SegmentTimeline><S t="5" d="30" r="1"/><S d="39"/></SegmentTimeline></SegmentTemplate><Representation id="a" bandwidth="128000"/></AdaptationSet>
          <AdaptationSet mimeType="audio/mp4" lang="en" codecs="mp4a.40.2"><Representation id="e"><BaseURL>en.mp4</BaseURL><SegmentBase indexRange="1-2"/></Representation></AdaptationSet>
          <AdaptationSet mimeType="text/vtt" lang="fr"><Representation id="t"><BaseURL>fr.vtt</BaseURL></Representation></AdaptationSet>
          </Period></MPD>"#;
        let v = dash_video(mpd, "https://s.example/v/m.mpd?x=1", &page()).unwrap();
        assert_eq!(
            v.formats.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["e", "a", "lo", "hi"]
        );
        assert_eq!(v.seconds, Some(9.9));
        assert_eq!(
            parts(&v.formats[3]),
            ["i.mp4", "001.m4s", "002.m4s", "003.m4s"].map(|p| format!("https://s.example/v/hi/{p}"))
        );
        assert_eq!(
            parts(&v.formats[1]),
            ["i.mp4", "5.m4s", "35.m4s", "65.m4s"].map(|p| format!("https://s.example/v/a/{p}"))
        );
        assert!(v.formats[0].is_file() && v.formats[0].url == "https://s.example/v/en.mp4");
        assert_eq!(v.formats[0].source().unwrap().cookie.as_deref(), Some("a=1; b=2"));
        assert_eq!(v.subtitles[0].url, "https://s.example/v/fr.vtt");
        let locked = mpd
            .replace(
                "<SegmentTemplate",
                "<ContentProtection schemeIdUri=\"x\"/><SegmentTemplate",
            )
            .replace(
                "lang=\"en\"",
                "lang=\"en\"><ContentProtection/></AdaptationSet><AdaptationSet",
            );
        assert_eq!(
            dash_video(&locked, "https://s.example/", &page()).unwrap_err().why,
            PROTECTED
        );
        assert!(
            dash_video(&mpd.replace("static", "dynamic"), "https://s.example/", &page())
                .unwrap_err()
                .why
                .contains("live")
        );
        let long = mpd.replace("PT9.9S", "PT99999999H");
        assert!(
            dash_video(&long, "https://s.example/", &page()).is_err(),
            "not billions of parts"
        );
    }

    #[test]
    fn what_a_page_says() {
        let html = r#"<!doctype html><html><head><title>Ignored &amp; so on</title><meta property="og:title" content="It&#39;s a film">
            <meta property=og:video content=/og.mp4></head><body><p a<b><video poster=x.jpg><source src="v/720.mp4?a=1&amp;b=2" size=720 type=video/mp4>
            <source src='v/1080.mp4' label="1080p"></video><img src="https://cdn.example/x.mp4.jpg">
            <script>player({"file":"https:\/\/cdn.example\/hls\/master.m3u8?t=1\u0026u=2", x: 'http://192.168.0.1/a.mp4'})</script>"#;
        let (title, all) = mentions(html, &Url::parse("https://p.example/a/b").unwrap());
        assert_eq!(title.as_deref(), Some("It's a film"));
        let urls: Vec<_> = all.iter().map(|m| (m.url.as_str(), m.height)).collect();
        assert_eq!(
            urls,
            [
                ("https://cdn.example/hls/master.m3u8?t=1&u=2", None),
                ("https://p.example/og.mp4", None),
                ("https://p.example/a/v/720.mp4?a=1&b=2", Some(720.0)),
                ("https://p.example/a/v/1080.mp4", Some(1080.0)),
            ]
        );
        for broken in [
            "<",
            "<video src=",
            "<video src='",
            "<a =>",
            "&#99999999999;&",
            "\u{fc}.mp4",
            "<video ===>",
        ] {
            mentions(broken, &Url::parse("https://p.example/").unwrap());
        }
    }

    #[test]
    fn kinds_of_files() {
        assert_eq!(file_kind(b"\0\0\0\x20ftypisom", "", ""), Some("mp4"));
        assert_eq!(file_kind(b"\0\0\0\x20ftypheic", "image/heic", ""), None);
        assert_eq!(file_kind(b"\x1a\x45\xdf\xa3....webm", "", ""), Some("webm"));
        assert_eq!(file_kind(b"abc", "video/x-ms-wmv", "https://a/b.WMV?x"), Some("wmv"));
        assert_eq!(file_kind(b"<html>", "text/html", ""), None);
    }

    #[test]
    fn names() {
        let p = Page::default();
        assert_eq!(title(&p, "https://a/b/holiday.m3u8?x"), "holiday");
        assert_eq!(title(&p, "https://a/holiday-2025/master.m3u8"), "holiday-2025");
        assert_eq!(
            title(
                &Page {
                    title: Some("T".into()),
                    ..p
                },
                "https://a/x.mp4"
            ),
            "T"
        );
    }
}
