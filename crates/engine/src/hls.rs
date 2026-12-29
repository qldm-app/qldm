//! Parser for HLS playlists (RFC 8216).

use url::Url;

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub url: String,
    pub range: Option<(u64, u64)>,
    pub seconds: f64,
    pub key: Option<Key>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub url: String,
    pub iv: [u8; 16],
}

#[derive(Debug, PartialEq)]
pub enum Playlist {
    Parts(Vec<Part>),
    Variants(Vec<(u64, String)>),
}

const MOST_PARTS: usize = 200_000;

pub fn parse(text: &str, base: &str) -> Result<Playlist, String> {
    let base = Url::parse(base).map_err(|e| format!("invalid address ({e})"))?;
    let address = |relative: &str| match base.join(relative.trim()) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => Ok(u.to_string()),
        _ => Err("the playlist contains an invalid address".to_string()),
    };
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    if !lines.next().is_some_and(|l| l.starts_with("#EXTM3U")) {
        return Err("the server did not send a playlist".into());
    }
    let (mut parts, mut variants) = (Vec::<Part>::new(), Vec::new());
    let (mut number, mut seconds, mut complete, mut gap) = (0u128, 0.0, false, false);
    let (mut range, mut bandwidth): (Option<&str>, Option<u64>) = (None, None);
    let mut key: Option<(String, Option<[u8; 16]>)> = None;
    let key_of = |key: &Option<(String, Option<[u8; 16]>)>, number: u128| {
        key.as_ref().map(|(url, iv)| Key {
            url: url.clone(),
            iv: iv.unwrap_or(number.to_be_bytes()),
        })
    };
    let place = |text: &str, url: &str, parts: &[Part]| -> Result<(u64, u64), String> {
        let (len, start) = text.split_once('@').map_or((text, None), |(l, s)| (l, Some(s)));
        let before = parts.last().filter(|p| p.url == url).and_then(|p| p.range);
        let start = match start {
            Some(s) => s.trim().parse().ok(),
            None => before.map(|(from, len)| from + len),
        };
        let len: Option<u64> = len.trim().parse().ok();
        match (start, len) {
            (Some(s), Some(l)) if l > 0 && u64::checked_add(s, l).is_some() => Ok((s, l)),
            _ => Err("the playlist is damaged".into()),
        }
    };
    for line in lines {
        if let Some((tag, value)) = line.strip_prefix('#').map(|l| l.split_once(':').unwrap_or((l, ""))) {
            match tag {
                "EXTINF" => {
                    seconds = value
                        .split(',')
                        .next()
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0.0)
                }
                "EXT-X-BYTERANGE" => range = Some(value),
                "EXT-X-MEDIA-SEQUENCE" => number = value.parse::<u64>().unwrap_or(0).into(),
                "EXT-X-ENDLIST" => complete = true,
                "EXT-X-PLAYLIST-TYPE" => complete |= value == "VOD",
                "EXT-X-GAP" => gap = true,
                "EXT-X-STREAM-INF" => {
                    bandwidth = Some(attribute(value, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0));
                }
                "EXT-X-KEY" => {
                    key = match attribute(value, "METHOD") {
                        Some("NONE") => None,
                        Some("AES-128") if attribute(value, "KEYFORMAT").is_none_or(|f| f == "identity") => {
                            let url = attribute(value, "URI").ok_or("the playlist is damaged")?;
                            let iv = attribute(value, "IV").map(|iv| {
                                let digits = iv.trim_start_matches("0x").trim_start_matches("0X");
                                u128::from_str_radix(digits, 16).map(u128::to_be_bytes)
                            });
                            let iv = iv.transpose().map_err(|_| "the playlist is damaged")?;
                            Some((address(url)?, iv))
                        }
                        _ => return Err(PROTECTED.into()),
                    }
                }
                "EXT-X-MAP" => {
                    let url = address(attribute(value, "URI").ok_or("the playlist is damaged")?)?;
                    let range = attribute(value, "BYTERANGE").map(|r| place(r, &url, &[])).transpose()?;
                    let key = key_of(&key, number);
                    let part = Part {
                        url,
                        range,
                        seconds: 0.0,
                        key,
                    };
                    if !parts.contains(&part) {
                        parts.push(part);
                    }
                }
                _ => {}
            }
        } else if !line.is_empty() {
            let url = address(line)?;
            if let Some(b) = bandwidth.take() {
                variants.push((b, url));
                continue;
            }
            let range = range.take().map(|r| place(r, &url, &parts)).transpose()?;
            if !std::mem::take(&mut gap) {
                let key = key_of(&key, number);
                parts.push(Part {
                    url,
                    range,
                    seconds,
                    key,
                });
            }
            number += 1;
            if parts.len() > MOST_PARTS {
                return Err("the playlist is too long".into());
            }
        }
    }
    if !variants.is_empty() {
        return Ok(Playlist::Variants(variants));
    }
    if !complete {
        return Err("live streams can be downloaded only after they end".into());
    }
    if parts.is_empty() {
        return Err("the playlist is empty".into());
    }
    Ok(Playlist::Parts(parts))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub renditions: Vec<Rendition>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variant {
    pub url: String,
    pub bandwidth: u64,
    pub average: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub codecs: String,
    pub hdr: bool,
    pub audio: Option<String>,
    pub subtitles: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rendition {
    pub is_subtitles: bool,
    pub group: String,
    pub name: String,
    pub language: Option<String>,
    pub is_default: bool,
    pub channels: Option<u32>,
    pub url: Option<String>,
}

const MOST_CHOICES: usize = 1000;

/// Returns `None` if the playlist is a media playlist.
pub fn master(text: &str, base: &str) -> Result<Option<Master>, String> {
    let base = Url::parse(base).map_err(|e| format!("invalid address ({e})"))?;
    let address = |relative: &str| {
        let url = base.join(relative.trim()).ok()?;
        matches!(url.scheme(), "http" | "https").then(|| url.to_string())
    };
    let mut found = Master::default();
    let mut next: Option<Variant> = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        let some = |v: &str, name: &str| attribute(v, name).filter(|a| !a.is_empty()).map(str::to_string);
        match line.split_once(':') {
            Some(("#EXT-X-STREAM-INF", v)) => {
                let size = attribute(v, "RESOLUTION").and_then(|r| r.split_once(['x', 'X']));
                next = Some(Variant {
                    url: String::new(),
                    bandwidth: attribute(v, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0),
                    average: attribute(v, "AVERAGE-BANDWIDTH").and_then(|b| b.parse().ok()),
                    width: size.and_then(|(w, _)| w.trim().parse().ok()),
                    height: size.and_then(|(_, h)| h.trim().parse().ok()),
                    fps: attribute(v, "FRAME-RATE").and_then(|f| f.parse().ok()),
                    codecs: some(v, "CODECS").unwrap_or_default(),
                    hdr: attribute(v, "VIDEO-RANGE").is_some_and(|r| r != "SDR"),
                    audio: some(v, "AUDIO"),
                    subtitles: some(v, "SUBTITLES"),
                });
            }
            Some(("#EXT-X-MEDIA", v)) => {
                let kind = attribute(v, "TYPE");
                if matches!(kind, Some("AUDIO" | "SUBTITLES")) {
                    found.renditions.push(Rendition {
                        is_subtitles: kind == Some("SUBTITLES"),
                        group: some(v, "GROUP-ID").unwrap_or_default(),
                        name: some(v, "NAME").unwrap_or_default(),
                        language: some(v, "LANGUAGE"),
                        is_default: attribute(v, "DEFAULT") == Some("YES"),
                        channels: attribute(v, "CHANNELS")
                            .and_then(|c| c.split('/').next())
                            .and_then(|c| c.parse().ok()),
                        url: attribute(v, "URI").and_then(address),
                    });
                }
            }
            Some(("#EXT-X-SESSION-KEY", v)) => {
                let is_open = attribute(v, "KEYFORMAT").is_none_or(|f| f == "identity");
                if !(is_open && matches!(attribute(v, "METHOD"), Some("AES-128" | "NONE"))) {
                    return Err(PROTECTED.into());
                }
            }
            _ if line.is_empty() || line.starts_with('#') => {}
            _ => {
                if let (Some(v), Some(url)) = (next.take(), address(line)) {
                    let same = |o: &Variant| {
                        (o.bandwidth, o.height, &o.codecs, &o.audio) == (v.bandwidth, v.height, &v.codecs, &v.audio)
                    };
                    if !found.variants.iter().any(same) {
                        found.variants.push(Variant { url, ..v });
                    }
                }
            }
        }
        if found.variants.len() + found.renditions.len() > MOST_CHOICES {
            return Err("the playlist is too long".into());
        }
    }
    Ok((!found.variants.is_empty()).then_some(found))
}

pub const PROTECTED: &str = "this video is DRM-protected";

fn attribute<'a>(list: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = list;
    loop {
        let (key, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (value, next) = quoted.split_once('"')?;
                (value, next.trim_start_matches(','))
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if key.trim() == name {
            return Some(value.trim());
        }
        rest = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<Part> {
        match parse(text, "https://a.example/v/list.m3u8?t=1").unwrap() {
            Playlist::Parts(p) => p,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_plain_list() {
        let p = parts(
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\n1.ts?x=1\n\n#EXTINF:2.5,name\r\n/other/2.ts\n#EXT-X-ENDLIST\n",
        );
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].url.as_str(), p[0].seconds), ("https://a.example/v/1.ts?x=1", 4.0));
        assert_eq!((p[1].url.as_str(), p[1].seconds), ("https://a.example/other/2.ts", 2.5));
        assert!(p.iter().all(|p| p.key.is_none() && p.range.is_none()));
    }

    #[test]
    fn keys_and_their_ivs() {
        let p = parts(
            "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXTINF:1,\na\n#EXT-X-KEY:METHOD=AES-128,URI=\"k?a=1,b=2\"\n#EXTINF:1,\nb\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x000000000000000000000000000000fF\n#EXTINF:1,\nc\n#EXT-X-KEY:METHOD=NONE\n\
             #EXTINF:1,\nd\n#EXT-X-ENDLIST",
        );
        let mut iv = [0; 16];
        iv[15] = 8;
        let b = p[1].key.as_ref().unwrap();
        assert_eq!(
            (b.url.as_str(), b.iv),
            ("https://a.example/v/k?a=1,b=2", iv),
            "the number of the part"
        );
        iv[15] = 255;
        assert_eq!(p[2].key.as_ref().unwrap().iv, iv);
        assert!(p[0].key.is_none() && p[3].key.is_none());
    }

    #[test]
    fn parts_of_one_file_and_what_they_share() {
        let p = parts(
            "#EXTM3U\n#EXT-X-MAP:URI=\"f.mp4\",BYTERANGE=\"100@0\"\n#EXT-X-BYTERANGE:50@100\n#EXTINF:1,\nf.mp4\n\
             #EXT-X-BYTERANGE:60\n#EXTINF:1,\nf.mp4\n#EXT-X-ENDLIST",
        );
        assert_eq!(
            p.iter().map(|p| p.range).collect::<Vec<_>>(),
            [Some((0, 100)), Some((100, 50)), Some((150, 60))]
        );
        let e = parse(
            "#EXTM3U\n#EXT-X-BYTERANGE:60\n#EXTINF:1,\nf\n#EXT-X-ENDLIST",
            "https://a/",
        )
        .unwrap_err();
        assert!(e.contains("damaged"), "{e}");
    }

    #[test]
    fn what_cannot_be_downloaded_says_so() {
        let e = |t: &str| parse(t, "https://a.example/").unwrap_err();
        assert!(e("<html>").contains("did not send a playlist"));
        assert!(e("#EXTM3U\n#EXTINF:1,\na").contains("live"));
        assert!(e("#EXTM3U\n#EXT-X-ENDLIST").contains("empty"));
        for method in [
            "SAMPLE-AES",
            "SAMPLE-AES-CTR",
            "AES-128,KEYFORMAT=\"com.apple.streamingkeydelivery\"",
        ] {
            let list = format!("#EXTM3U\n#EXT-X-KEY:METHOD={method},URI=\"skd://x\"\n#EXTINF:1,\na\n#EXT-X-ENDLIST");
            assert_eq!(e(&list), PROTECTED);
        }
        assert!(e("#EXTM3U\n#EXTINF:1,\nfile:///c:/x\n#EXT-X-ENDLIST").contains("address"));
    }

    #[test]
    fn all_that_a_master_says() {
        let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,CHANNELS=\"2\",URI=\"en.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"de.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=900,AVERAGE-BANDWIDTH=800,RESOLUTION=1920x1080,FRAME-RATE=59.94,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\",SUBTITLES=\"s\"\nhigh.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=900,AVERAGE-BANDWIDTH=800,RESOLUTION=1920x1080,FRAME-RATE=59.94,CODECS=\"avc1.64,mp4a.40.2\",AUDIO=\"a\",SUBTITLES=\"s\"\nhttps://backup.example/high.m3u8\n";
        let m = master(text, "https://a.example/v/m.m3u8").unwrap().unwrap();
        assert_eq!(m.variants.len(), 1);
        let v = &m.variants[0];
        assert_eq!(
            (v.url.as_str(), v.height, v.fps),
            ("https://a.example/v/high.m3u8", Some(1080), Some(59.94))
        );
        assert_eq!((v.audio.as_deref(), v.average), (Some("a"), Some(800)));
        assert_eq!(m.renditions[0].url.as_deref(), Some("https://a.example/v/en.m3u8"));
        assert!(m.renditions[0].is_default && m.renditions[1].is_subtitles);
        assert_eq!(
            master("#EXTM3U\n#EXTINF:1,\na\n#EXT-X-ENDLIST", "https://a/").unwrap(),
            None
        );
        let locked = "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,KEYFORMAT=\"com.apple.streamingkeydelivery\",URI=\"skd://x\"\n";
        assert_eq!(master(locked, "https://a/").unwrap_err(), PROTECTED);
    }

    #[test]
    fn a_choice_of_playlists() {
        let text =
            "#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"a,b\",BANDWIDTH=100\nlow\n#EXT-X-STREAM-INF:BANDWIDTH=900\nhigh";
        let Playlist::Variants(v) = parse(text, "https://a/").unwrap() else {
            panic!()
        };
        assert_eq!(v, [(100, "https://a/low".to_string()), (900, "https://a/high".into())]);
    }
}
