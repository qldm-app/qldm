//! Matroska and WebM reader.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufReader, Read, Seek};

use crate::bytes::Bytes;
use crate::codec::{self, Codec, Format};
use crate::timeline::Timeline;
use crate::{Error, Kind, LONGEST_PACKET, Packet, Result, Source, Track};

pub const EBML: u32 = 0x1A45_DFA3;
pub const SEGMENT: u32 = 0x1853_8067;
pub const INFO: u32 = 0x1549_A966;
pub const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
pub const TRACKS: u32 = 0x1654_AE6B;
pub const TRACK_ENTRY: u32 = 0xAE;
pub const TRACK_NUMBER: u32 = 0xD7;
pub const TRACK_UID: u32 = 0x73C5;
pub const TRACK_TYPE: u32 = 0x83;
pub const LANGUAGE: u32 = 0x22_B59C;
pub const LANGUAGE_BCP47: u32 = 0x22_B59D;
pub const CODEC_ID: u32 = 0x86;
pub const CODEC_PRIVATE: u32 = 0x63A2;
pub const DEFAULT_DURATION: u32 = 0x23_E383;
pub const VIDEO: u32 = 0xE0;
pub const WIDTH: u32 = 0xB0;
pub const HEIGHT: u32 = 0xBA;
pub const AUDIO: u32 = 0xE1;
pub const RATE: u32 = 0xB5;
pub const CHANNELS: u32 = 0x9F;
pub const CLUSTER: u32 = 0x1F43_B675;
pub const TIMESTAMP: u32 = 0xE7;
pub const SIMPLE_BLOCK: u32 = 0xA3;
pub const BLOCK_GROUP: u32 = 0xA0;
pub const BLOCK: u32 = 0xA1;
pub const BLOCK_DURATION: u32 = 0x9B;
const REFERENCE: u32 = 0xFB;
const ENCODINGS: u32 = 0x6D80;
const LACING: u32 = 0x9C;
const DEFAULT: u32 = 0x88;
const NAME: u32 = 0x536E;

struct Inner {
    number: u64,
    duration: u64,
}

pub struct Matroska {
    file: BufReader<File>,
    len: u64,
    unit: u64,
    cluster: i64,
    tracks: Vec<Track>,
    inner: Vec<Inner>,
    ready: VecDeque<Packet>,
    timeline: Timeline,
}

/// Reads an EBML variable-length integer.
fn number(first: u8, mut rest: impl FnMut() -> Result<u8>, keep_marker: bool) -> Result<Option<u64>> {
    let more = first.leading_zeros();
    if more > 7 {
        return Err(Error::Damaged("invalid number"));
    }
    let mask = if keep_marker {
        0xFF
    } else {
        0x7Fu8.checked_shr(more).unwrap_or(0)
    };
    let mut value = u64::from(first & mask);
    let mut ones = !keep_marker && first & mask == mask;
    for _ in 0..more {
        let b = rest()?;
        ones &= b == 0xFF;
        value = value << 8 | u64::from(b);
    }
    Ok((!ones).then_some(value))
}

fn number_in(b: &mut Bytes) -> Result<u64> {
    let first = b.u8()?;
    number(first, || b.u8(), false)?.ok_or(Error::Damaged("invalid number"))
}

pub fn elements(data: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut b = Bytes(data);
    std::iter::from_fn(move || {
        let first = b.u8().ok()?;
        let id = number(first, || b.u8(), true).ok()??;
        let size = number_in(&mut b).ok()?;
        Some((id as u32, b.take(size as usize).ok()?))
    })
}

pub fn unsigned(data: &[u8]) -> u64 {
    data.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b))
}

pub fn float(data: &[u8]) -> f64 {
    match data.len() {
        4 => f32::from_bits(unsigned(data) as u32).into(),
        8 => f64::from_bits(unsigned(data)),
        _ => 0.0,
    }
}

pub fn find(data: &[u8], id: u32) -> Option<&[u8]> {
    elements(data).find(|(i, _)| *i == id).map(|(_, b)| b)
}

/// The identifier, the size and the length of the header of an element
pub fn head(data: &[u8]) -> Option<(u32, Option<u64>, usize)> {
    let mut b = Bytes(data);
    let first = b.u8().ok()?;
    let id = number(first, || b.u8(), true).ok()??;
    let first = b.u8().ok()?;
    let size = number(first, || b.u8(), false).ok()?;
    Some((id as u32, size, data.len() - b.0.len()))
}

impl Matroska {
    pub fn open(file: File) -> Result<Matroska> {
        let len = file.metadata()?.len();
        let mut m = Matroska {
            file: BufReader::with_capacity(256 << 10, file),
            len,
            unit: 1_000_000,
            cluster: 0,
            tracks: Vec::new(),
            inner: Vec::new(),
            ready: VecDeque::new(),
            timeline: Timeline::new(0, None),
        };
        while m.tracks.is_empty() {
            if !m.step()? {
                return Err(Error::Damaged("it has no description"));
            }
        }
        Ok(m)
    }

    fn byte(&mut self) -> Result<u8> {
        let mut b = [0];
        self.file.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn step(&mut self) -> Result<bool> {
        let at = self.file.stream_position()?;
        if at >= self.len {
            return Ok(false);
        }
        let first = self.byte()?;
        let id = number(first, || self.byte(), true)?.unwrap_or(0) as u32;
        let first = self.byte()?;
        let size = number(first, || self.byte(), false)?;
        if matches!(id, SEGMENT | CLUSTER) {
            return Ok(true);
        }
        let size = size.ok_or(Error::Damaged("a part of it has no length"))?;
        let here = self.file.stream_position()?;
        if !matches!(id, INFO | TRACKS | TIMESTAMP | SIMPLE_BLOCK | BLOCK_GROUP) {
            self.file.seek_relative(size.min(self.len - here) as i64)?;
            return Ok(true);
        }
        if size > LONGEST_PACKET || size > self.len - here {
            return Err(Error::Damaged("it ends too early"));
        }
        let mut body = vec![0; size as usize];
        self.file.read_exact(&mut body)?;
        match id {
            INFO => {
                if let Some(u) = find(&body, TIMESTAMP_SCALE) {
                    self.unit = unsigned(u).max(1);
                }
            }
            TRACKS if self.tracks.is_empty() => {
                for (_, entry) in elements(&body).filter(|(i, _)| *i == TRACK_ENTRY) {
                    if let Some((track, inner)) = read_track(entry)? {
                        self.tracks.push(track);
                        self.inner.push(inner);
                    }
                }
                self.timeline = Timeline::new(self.tracks.len(), None);
            }
            TIMESTAMP => self.cluster = unsigned(&body) as i64,
            SIMPLE_BLOCK => self.block(&body, None, None)?,
            BLOCK_GROUP => {
                if let Some(block) = find(&body, BLOCK) {
                    let key = find(&body, REFERENCE).is_none();
                    let duration = find(&body, BLOCK_DURATION).map(unsigned);
                    self.block(block, Some(key), duration)?;
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn block(&mut self, block: &[u8], key: Option<bool>, duration: Option<u64>) -> Result<()> {
        let mut b = Bytes(block);
        let number = number_in(&mut b)?;
        let time = self.cluster + i64::from(b.u16()? as i16);
        let flags = b.u8()?;
        let Some(track) = self.inner.iter().position(|t| t.number == number) else {
            return Ok(());
        };
        let frames = unlace(b, flags >> 1 & 3)?;
        let each = match duration {
            Some(d) => d * self.unit / frames.len().max(1) as u64,
            None => self.inner[track].duration,
        };
        let codec = self.tracks[track].codec();
        for (i, data) in frames.into_iter().enumerate() {
            let each = match codec {
                Codec::Opus => u64::from(codec::opus_samples(data)) * 1_000_000_000 / 48_000,
                _ => each,
            };
            let nanos = time as f64 * self.unit as f64 + (each * i as u64) as f64;
            let shift = self.timeline.shift(track, nanos / 1e9, each as f64 / 1e9);
            let time = (nanos + shift * 1e9).round() as i64;
            self.ready.push_back(Packet {
                track,
                dts: time,
                pts: time,
                duration: each.min(u64::from(u32::MAX)) as u32,
                key: key.unwrap_or(flags & 0x80 != 0) || codec.kind() == Kind::Sound,
                format: 0,
                data: data.to_vec(),
            });
        }
        Ok(())
    }
}

/// Splits a block that contains several frames.
fn unlace(mut b: Bytes<'_>, how: u8) -> Result<Vec<&[u8]>> {
    if how == 0 {
        return Ok(vec![b.0]);
    }
    let count = usize::from(b.u8()?) + 1;
    let mut sizes = Vec::with_capacity(count);
    match how {
        1 => {
            for _ in 1..count {
                let mut size = 0;
                loop {
                    let n = usize::from(b.u8()?);
                    size += n;
                    if n < 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        2 => sizes = vec![b.0.len() / count; count - 1],
        _ => {
            let mut size = number_in(&mut b)? as i64;
            for i in 1..count {
                if i > 1 {
                    let first = b.0.first().copied().unwrap_or(0);
                    let middle = (1i64 << (7 * (i64::from(first.leading_zeros()) + 1) - 1)) - 1;
                    size += number_in(&mut b)? as i64 - middle;
                }
                sizes.push(usize::try_from(size).map_err(|_| Error::Damaged("a packet has no length"))?);
            }
        }
    }
    let mut frames = sizes.into_iter().map(|n| b.take(n)).collect::<Result<Vec<_>>>()?;
    frames.push(b.0);
    Ok(frames)
}

impl Source for Matroska {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn has_common_clock(&self) -> bool {
        true
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        while self.ready.is_empty() {
            if !self.step()? {
                return Ok(None);
            }
        }
        Ok(self.ready.pop_front())
    }
}

fn read_track(entry: &[u8]) -> Result<Option<(Track, Inner)>> {
    let text = |id: u32| find(entry, id).map(|t| String::from_utf8_lossy(t).trim_end_matches('\0').to_string());
    if find(entry, ENCODINGS).is_some() {
        return Err(Error::Protected);
    }
    let Some(codec) = text(CODEC_ID).and_then(|c| Codec::by_matroska_name(&c)) else {
        return Ok(None);
    };
    let config = find(entry, CODEC_PRIVATE).map(<[u8]>::to_vec).unwrap_or_default();
    let mut format = match codec {
        Codec::Aac if !config.is_empty() => codec::aac(config)?,
        Codec::Vp9 => Format::new(codec, Vec::new()),
        _ => Format::new(codec, config),
    };
    if let Some(v) = find(entry, VIDEO) {
        format.width = find(v, WIDTH).map_or(0, unsigned) as u32;
        format.height = find(v, HEIGHT).map_or(0, unsigned) as u32;
    }
    if let Some(a) = find(entry, AUDIO) {
        format.rate = find(a, RATE).map_or(8000.0, float) as u32;
        format.channels = find(a, CHANNELS).map_or(1, unsigned) as u16;
    }
    let mut raw = Vec::new();
    for (id, body) in elements(entry) {
        if !matches!(
            id,
            TRACK_NUMBER | TRACK_UID | TRACK_TYPE | LANGUAGE | LANGUAGE_BCP47 | LACING | DEFAULT | NAME
        ) {
            raw.extend(crate::mkv_out::element(id, body));
        }
    }
    format.matroska = Some(raw);
    let track = Track {
        kind: codec.kind(),
        scale: 1_000_000_000,
        language: text(LANGUAGE_BCP47).or_else(|| text(LANGUAGE)).filter(|l| l != "und"),
        formats: vec![format],
    };
    let inner = Inner {
        number: find(entry, TRACK_NUMBER).map_or(0, unsigned),
        duration: find(entry, DEFAULT_DURATION).map_or(0, unsigned),
    };
    Ok(Some((track, inner)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_that_share_a_block() {
        let of = |how, data: &'static [u8]| unlace(Bytes(data), how).unwrap();
        assert_eq!(of(0, b"abc"), [b"abc"]);
        assert_eq!(of(1, b"\x02\x01\x02abbccc"), [&b"a"[..], b"bb", b"ccc"]);
        assert_eq!(of(2, b"\x01aabb"), [b"aa", b"bb"]);
        assert_eq!(of(3, b"\x02\x82\xC0aabbbc"), [&b"aa"[..], b"bbb", b"c"]);
        assert!(unlace(Bytes(b"\x02\x09"), 1).is_err());
    }
}
