//! WebVTT and SRT subtitles.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

pub fn parse(text: &str) -> Vec<Cue> {
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut cues: Vec<Cue> = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some((start, end)) = lines.next().and_then(|l| l.split_once("-->")) else {
            continue;
        };
        let time = |t: &str| t.split_whitespace().next().and_then(milliseconds);
        let (Some(start), Some(end)) = (time(start), time(end)) else {
            continue;
        };
        let text: Vec<String> = lines.map(plain).filter(|l| !l.trim().is_empty()).collect();
        if !text.is_empty() && end > start {
            cues.push(Cue {
                start,
                end,
                text: text.join("\n"),
            });
        }
    }
    cues.sort_by_key(|c| c.start);
    cues
}

pub fn join(files: &[String]) -> String {
    let offset = |text: &str| {
        let map = text
            .lines()
            .take(10)
            .find_map(|l| l.trim().strip_prefix("X-TIMESTAMP-MAP="))?;
        let get = |name: &str| map.split(',').find_map(|p| p.trim().strip_prefix(name));
        let film = get("MPEGTS:")?.trim().parse::<i64>().ok()? / 90;
        film.checked_sub(i64::try_from(milliseconds(get("LOCAL:")?)?).ok()?)
    };
    let first = files.iter().find_map(|f| offset(f)).unwrap_or(0);
    let mut all: Vec<Cue> = Vec::new();
    for file in files {
        let shift = offset(file).map_or(0, |o| o - first);
        for mut cue in parse(file) {
            let moved = |t: u64| t.saturating_add_signed(shift);
            (cue.start, cue.end) = (moved(cue.start), moved(cue.end));
            match all
                .iter_mut()
                .rev()
                .take(20)
                .find(|c| c.text == cue.text && c.end >= cue.start && cue.end >= c.start)
            {
                Some(c) => (c.start, c.end) = (c.start.min(cue.start), c.end.max(cue.end)),
                None => all.push(cue),
            }
        }
    }
    all.sort_by_key(|c| c.start);
    let clock = |t: u64| {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            t / 3_600_000,
            t / 60_000 % 60,
            t / 1000 % 60,
            t % 1000
        )
    };
    let signs = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let cues = all
        .iter()
        .map(|c| format!("{} --> {}\n{}\n\n", clock(c.start), clock(c.end), signs(&c.text)));
    format!("WEBVTT\n\n{}", cues.collect::<String>())
}

fn milliseconds(t: &str) -> Option<u64> {
    let (clock, parts) = t.split_once(['.', ',']).unwrap_or((t, "0"));
    let seconds = clock
        .split(':')
        .try_fold(0u64, |n, p| n.checked_mul(60)?.checked_add(p.trim().parse().ok()?))?;
    let parts: String = parts.chars().chain("000".chars()).take(3).collect();
    seconds.checked_mul(1000)?.checked_add(parts.parse().ok()?)
}

/// Removes markup.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find('<') {
        out += &rest[..at];
        rest = match rest[at..].find('>') {
            Some(end) => &rest[at + end + 1..],
            None => {
                out += &rest[at..];
                ""
            }
        };
    }
    out += rest;
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
        ("&lrm;", ""),
        ("&rlm;", ""),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(out, |t, (from, to)| t.replace(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_files_become_one() {
        let file =
            |film: i64, cues: &str| format!("WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:{film},LOCAL:00:00:00.000\n\n{cues}");
        let all = [
            file(900_000, "00:01.000 --> 00:05.000\na & b\n\n00:03.000 --> 00:04.000\nc"),
            file(900_000, "00:01.000 --> 00:07.000\na &amp; b"),
            file(900_000 + 10 * 90_000, "00:01.000 --> 00:02.000\nd"),
        ];
        let cues: Vec<_> = parse(&join(&all))
            .into_iter()
            .map(|c| (c.start, c.end, c.text))
            .collect();
        assert_eq!(
            cues,
            [
                (1000, 7000, "a & b".into()),
                (3000, 4000, "c".into()),
                (11000, 12000, "d".to_string())
            ]
        );
        assert!(parse(&join(&["<html>".into()])).is_empty());
    }

    #[test]
    fn both_kinds() {
        let vtt = "\u{feff}WEBVTT\nKind: captions\n\nNOTE x\n\n1\n00:01.500 --> 00:00:03.000 align:start\n<c.white>Tom &amp;</c> <00:00:02.0>Jerry\r\n\r\n01:00:00.000 --> 01:00:01.000\n \n\nbad --> 1\nx";
        assert_eq!(
            parse(vtt),
            [Cue {
                start: 1500,
                end: 3000,
                text: "Tom & Jerry".into()
            }]
        );
        let srt = "2\n00:00:05,000 --> 00:00:06,5\nb < c\n\n1\n00:00:01,000 --> 00:00:02,000\na\nb\n";
        let cues = parse(srt);
        assert_eq!((cues[0].text.as_str(), cues[1].text.as_str()), ("a\nb", "b < c"));
        assert_eq!(cues[1].end, 6500);
        assert!(parse("99999999999999999999:00 --> 1:00\nx").is_empty());
    }
}
