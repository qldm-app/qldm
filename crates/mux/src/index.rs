//! Finds the parts of a file from the index at its start, so that not all of it has to be downloaded.

use std::io::Cursor;

use crate::bytes::Bytes;
use crate::mp4_in::{Mp4, Pieces};
use crate::{Kind, Source};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fragment {
    pub at: u64,
    pub len: u64,
    /// 0 for the header of the file
    pub seconds: f64,
}

/// The header and the fragments of a file, from its first bytes. `None` for files without such an index.
pub fn fragments(start: &[u8], total: Option<u64>) -> Option<Vec<Fragment>> {
    let found = match start.get(4..8)? {
        b"ftyp" | b"styp" => mp4(start),
        _ if start.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) => webm(start, total),
        _ => None,
    }?;
    let ends = found.last().map(|f| f.at + f.len);
    let is_whole = total.zip(ends).is_none_or(|(total, ends)| ends <= total);
    (is_whole && found.len() > 1 && found[1..].iter().all(|f| f.seconds > 0.0 && f.len > 0)).then_some(found)
}

fn mp4(start: &[u8]) -> Option<Vec<Fragment>> {
    let mut at = 0;
    loop {
        let mut b = Bytes(start.get(at..)?);
        let size = b.u32().ok()? as usize;
        let name = b.take(4).ok()?;
        if size < 8 || matches!(name, b"moof" | b"mdat") {
            return None;
        }
        if name != b"sidx" {
            at += size;
            continue;
        }
        let end = at + size;
        let mut b = Bytes(start.get(at + 8..end)?);
        let is_wide = b.u32().ok()? >> 24 == 1;
        b.u32().ok()?;
        let scale = f64::from(b.u32().ok()?.max(1));
        b.long(is_wide).ok()?;
        let mut next = end as u64 + b.long(is_wide).ok()?;
        let count = b.u32().ok()? & 0xFFFF;
        let mut found = vec![Fragment {
            at: 0,
            len: at as u64,
            seconds: 0.0,
        }];
        for _ in 0..count {
            let size = b.u32().ok()?;
            let duration = b.u32().ok()?;
            b.u32().ok()?;
            // An index of further indexes
            if size >> 31 == 1 {
                return None;
            }
            found.push(Fragment {
                at: next,
                len: size.into(),
                seconds: f64::from(duration) / scale,
            });
            next += u64::from(size);
        }
        return Some(found);
    }
}

fn webm(start: &[u8], total: Option<u64>) -> Option<Vec<Fragment>> {
    use crate::mkv_in::{CLUSTER, INFO, SEGMENT, TIMESTAMP_SCALE, elements, find, float, head, unsigned};
    const CUES: u32 = 0x1C53_BB6B;
    const DURATION: u32 = 0x4489;
    const CUE_TIME: u32 = 0xB3;
    const CUE_POSITIONS: u32 = 0xB7;
    const CUE_CLUSTER: u32 = 0xF1;
    let (mut at, mut segment) = (0, None);
    let (mut unit, mut duration) = (1e6, 0.0);
    loop {
        let (id, size, body) = head(start.get(at..)?)?;
        let body = at + body;
        match id {
            SEGMENT => {
                segment = Some(body as u64);
                at = body;
                continue;
            }
            CLUSTER => return None,
            _ => {}
        }
        at = body.checked_add(usize::try_from(size?).ok()?)?;
        let data = start.get(body..at)?;
        match id {
            INFO => {
                unit = find(data, TIMESTAMP_SCALE).map_or(1e6, |u| unsigned(u).max(1) as f64);
                duration = find(data, DURATION).map_or(0.0, float) * unit / 1e9;
            }
            CUES => {
                let place = |cue: &[u8]| {
                    let time = unsigned(find(cue, CUE_TIME)?) as f64 * unit / 1e9;
                    let cluster = find(find(cue, CUE_POSITIONS)?, CUE_CLUSTER)?;
                    Some((segment? + unsigned(cluster), time))
                };
                let mut all: Vec<(u64, f64)> = elements(data).filter_map(|(_, cue)| place(cue)).collect();
                all.dedup_by_key(|(at, _)| *at);
                if !all.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1) {
                    return None;
                }
                let end = (total?, duration);
                let ends = all.iter().skip(1).copied().chain([end]);
                let fragment = |((at, time), (next, until)): ((u64, f64), (u64, f64))| {
                    Some(Fragment {
                        at,
                        len: next.checked_sub(at)?,
                        seconds: until - time,
                    })
                };
                let header = Fragment {
                    at: 0,
                    len: all.first()?.0,
                    seconds: 0.0,
                };
                let parts: Option<Vec<_>> = all.iter().copied().zip(ends).map(fragment).collect();
                return Some([vec![header], parts?].concat());
            }
            _ => {}
        }
    }
}

/// Reads bytes of a file on a server: position and length
type ReadAt<'a> = &'a mut dyn FnMut(u64, u64) -> Option<Vec<u8>>;

/// The pieces of an MP4 file without fragments that contain a part of the video, and the time at which they begin.
/// `None` if nearly all of the file is needed.
pub fn samples(start: &[u8], total: u64, from: f64, to: f64, read: ReadAt) -> Option<(Vec<Fragment>, f64)> {
    const SMALL: u64 = 64 << 10;
    const LONGEST_INDEX: u64 = 64 << 20;
    /// Pieces that are closer to each other are downloaded as one.
    const NEAR: u64 = 256 << 10;
    const LONGEST: u64 = 4 << 20;
    const MARGIN: f64 = 0.5;
    if start.get(4..8)? != b"ftyp" {
        return None;
    }
    let mut get = |at: u64, len: u64| -> Option<Vec<u8>> {
        match start.get(at as usize..(at + len) as usize) {
            Some(there) => Some(there.to_vec()),
            None => read(at, len).filter(|b| b.len() as u64 == len),
        }
    };
    let mut pieces: Vec<(u64, u64)> = Vec::new();
    let mut data = Vec::new();
    let mut at = 0;
    loop {
        if at + 16 > total || pieces.len() > 20 {
            return None;
        }
        let head = get(at, 16)?;
        let mut b = Bytes(&head);
        let mut size = u64::from(b.u32().ok()?);
        let name = b.take(4).ok()?;
        if size == 1 {
            size = b.u64().ok()?;
        }
        if size < 8 || at.checked_add(size)? > total {
            return None;
        }
        let is_index = name == b"moov";
        let len = if is_index || size <= SMALL { size } else { 16 };
        if len > LONGEST_INDEX {
            return None;
        }
        data.extend(get(at, len)?);
        pieces.push((at, len));
        at += size;
        if is_index {
            break;
        }
    }
    let mp4 = Mp4::open(Cursor::new(data), Pieces(pieces.clone())).ok()?;
    if mp4.in_fragments || mp4.samples.is_empty() {
        return None;
    }
    let tracks = mp4.tracks();
    let first_of = |kind| tracks.iter().position(|t| t.kind == kind);
    let (picture, sound) = (first_of(Kind::Picture), first_of(Kind::Sound));
    let time = |s: &crate::mp4_in::Sample, n: i64| n as f64 / f64::from(tracks[s.track].scale);
    let pts = |s: &crate::mp4_in::Sample| time(s, s.dts + s.later);
    let origin = mp4.samples.front().map(pts)?.max(0.0);
    let (from, to) = (from + origin, to + origin);
    let mut keys = mp4.samples.iter().filter(|s| Some(s.track) == picture && s.key);
    let begins = keys
        .rfind(|s| pts(s) <= from)
        .map_or(from, |s| time(s, s.dts).min(from));
    let is_needed = |s: &crate::mp4_in::Sample| {
        let dts = time(s, s.dts);
        let early = if Some(s.track) == picture { 0.0 } else { MARGIN };
        (Some(s.track) == picture || Some(s.track) == sound) && dts >= begins - early && dts <= to + MARGIN
    };
    let mut spans: Vec<(u64, u64)> = Vec::new();
    for s in mp4.samples.iter().filter(|s| is_needed(s)) {
        let end = s.at.checked_add(s.size.into()).filter(|e| *e <= total)?;
        match spans.last_mut() {
            Some((_, last)) if s.at <= *last + NEAR => *last = end.max(*last),
            _ => spans.push((s.at, end)),
        }
    }
    let bytes: u64 = spans.iter().map(|(at, end)| end - at).sum();
    if bytes == 0 || bytes > total / 10 * 9 {
        return None;
    }
    let headers = pieces.len();
    for (at, end) in spans {
        pieces.extend((at..end).step_by(LONGEST as usize).map(|p| (p, LONGEST.min(end - p))));
    }
    let there = Pieces(joined(&pieces));
    let first = mp4.samples.iter().find(|s| there.place(s.at, s.size.into()).is_some());
    let begins = first.map(pts)? - origin;
    let share = (to - from).min(86_400.0) / bytes as f64;
    let fragment = |(i, (at, len)): (usize, &(u64, u64))| Fragment {
        at: *at,
        len: *len,
        seconds: if i < headers { 0.0 } else { *len as f64 * share },
    };
    Some((pieces.iter().enumerate().map(fragment).collect(), begins))
}

/// Joins pieces that follow each other, because samples may cross their borders.
pub fn joined(pieces: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut all: Vec<(u64, u64)> = Vec::new();
    for (at, len) in pieces {
        match all.last_mut() {
            Some((begins, size)) if *begins + *size == *at => *size += len,
            _ => all.push((*at, *len)),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_of_an_mp4_file() {
        let boxed = |name: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat();
        let numbers = |all: &[u32]| all.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
        let index = numbers(&[0, 1, 1000, 0, 16, 2, 500, 4000, 0, 300, 2500, 0]);
        let file = [
            boxed(b"ftyp", b"iso6"),
            boxed(b"moov", &[0; 40]),
            boxed(b"sidx", &index),
        ]
        .concat();
        let all = fragments(&file, None).unwrap();
        let shown: Vec<_> = all.iter().map(|f| (f.at, f.len, f.seconds)).collect();
        let end = file.len() as u64 + 16;
        assert_eq!(shown, [(0, 60, 0.0), (end, 500, 4.0), (end + 500, 300, 2.5)]);
        assert_eq!(fragments(&file, Some(200)), None, "longer than the file");
        assert_eq!(fragments(&file[..70], None), None);
        assert_eq!(fragments(b"nothing of this", None), None);
    }
}
