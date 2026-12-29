//! MPEG transport stream reader.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufReader, Read};

use crate::codec::{self, Codec, Format};
use crate::frames;
use crate::timeline::Timeline;
use crate::{Error, Kind, LONGEST_PACKET, Packet, Result, Source, Track};

const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// Timestamps have a 90 kHz clock and 33 bits.
const CLOCK: u32 = 90_000;
const PROBE: u64 = 16 << 20;
const WRAP: i64 = 1 << 33;
const MOST_FORMATS: usize = 16;

pub fn looks_like_it(start: &[u8]) -> bool {
    begins_at(start).is_some()
}

fn begins_at(start: &[u8]) -> Option<usize> {
    let is = |at: usize| (0..4).all(|i| start.get(at + i * PACKET).is_none_or(|b| *b == SYNC));
    (0..start.len().min(16 << 10)).find(|at| start[*at] == SYNC && start.len() > at + PACKET && is(*at))
}

struct Stream {
    pid: u16,
    codec: Codec,
    /// Packet that is being assembled.
    pes: Vec<u8>,
    /// Set when the format is known.
    track: Option<usize>,
    last: Option<i64>,
    /// Usual duration of a picture.
    step: i64,
    parameters: Parameters,
    film: Film,
    /// Incomplete audio frame from the previous packet.
    rest: Vec<u8>,
    rate: u32,
    end: i64,
    /// Expected time of the next frame.
    next: Option<i64>,
}

#[derive(Default)]
struct Film {
    /// Video data after the last complete NAL unit.
    bytes: Vec<u8>,
    at: u64,
    searched: usize,
    /// Position in the stream, presentation time and decoding time.
    times: VecDeque<(u64, i64, i64)>,
    now: Picture,
}

#[derive(Default)]
struct Picture {
    data: Vec<u8>,
    key: bool,
    has_slice: bool,
    has_begun: bool,
    times: Option<(i64, i64)>,
}

#[derive(Default)]
struct Parameters {
    vps: Vec<Vec<u8>>,
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    changed: bool,
}

pub struct Transport {
    file: BufReader<File>,
    read: u64,
    table: Option<u16>,
    streams: Vec<Stream>,
    tracks: Vec<Track>,
    timeline: Timeline,
    ready: VecDeque<Packet>,
    opening: bool,
    ended: bool,
}

impl Transport {
    pub fn open(file: File) -> Result<Transport> {
        let mut t = Transport {
            file: BufReader::with_capacity(256 << 10, file),
            read: 0,
            table: None,
            streams: Vec::new(),
            tracks: Vec::new(),
            timeline: Timeline::new(0, None),
            ready: VecDeque::new(),
            opening: true,
            ended: false,
        };
        while !t.ended && t.read < PROBE && (t.streams.is_empty() || t.streams.iter().any(|s| s.track.is_none())) {
            t.step()?;
        }
        t.opening = false;
        t.streams.retain(|s| s.track.is_some());
        if t.tracks.is_empty() {
            return Err(Error::Unknown("what this stream has in it".into()));
        }
        t.timeline = Timeline::new(t.tracks.len(), Some(10.0));
        for mut p in std::mem::take(&mut t.ready) {
            t.even(&mut p);
            t.ready.push_back(p);
        }
        Ok(t)
    }

    fn step(&mut self) -> Result<()> {
        let mut packet = [0; PACKET];
        if self.read_packet(&mut packet)? {
            return self.take(&packet);
        }
        self.ended = true;
        for i in 0..self.streams.len() {
            self.finish(i)?;
        }
        Ok(())
    }

    fn read_packet(&mut self, packet: &mut [u8; PACKET]) -> Result<bool> {
        let mut have = 0;
        loop {
            while have < PACKET {
                match self.file.read(&mut packet[have..])? {
                    0 => return Ok(false),
                    n => (have, self.read) = (have + n, self.read + n as u64),
                }
            }
            if packet[0] == SYNC {
                return Ok(true);
            }
            let next = packet[1..].iter().position(|b| *b == SYNC).map_or(PACKET, |p| p + 1);
            packet.copy_within(next.., 0);
            have = PACKET - next;
        }
    }

    fn take(&mut self, p: &[u8; PACKET]) -> Result<()> {
        let pid = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
        let begins = p[1] & 0x40 != 0;
        if p[3] & 0xC0 != 0 {
            return Err(Error::Protected);
        }
        let at = match p[3] >> 4 & 3 {
            1 => 4,
            3 => 5 + usize::from(p[4]),
            _ => return Ok(()),
        };
        let Some(body) = p.get(at..).filter(|b| !b.is_empty()) else {
            return Ok(());
        };
        if pid == 0 || Some(pid) == self.table {
            let section = body.get(1 + usize::from(body[0])..).filter(|_| begins);
            return match section {
                Some(s) if pid == 0 => self.read_programs(s),
                Some(s) => self.read_streams(s),
                None => Ok(()),
            };
        }
        let Some(i) = self.streams.iter().position(|s| s.pid == pid) else {
            return Ok(());
        };
        if begins {
            self.flush(i)?;
        } else if self.streams[i].pes.is_empty() {
            return Ok(());
        }
        let pes = &mut self.streams[i].pes;
        if pes.len() as u64 > LONGEST_PACKET {
            return Err(Error::Damaged("a packet is too long"));
        }
        pes.extend(body);
        Ok(())
    }

    fn read_programs(&mut self, s: &[u8]) -> Result<()> {
        let end = section_end(s);
        let programs = s.get(8..end).unwrap_or_default().as_chunks::<4>().0.iter();
        let table = programs
            .filter(|p| p[..2] != [0, 0])
            .map(|p| u16::from(p[2] & 0x1F) << 8 | u16::from(p[3]))
            .next();
        self.table = table.or(self.table);
        Ok(())
    }

    fn read_streams(&mut self, s: &[u8]) -> Result<()> {
        if s.first() != Some(&2) {
            return Ok(());
        }
        let end = section_end(s);
        let mut rest = s.get(..end).unwrap_or_default();
        let Some(info) = rest.get(10..12) else { return Ok(()) };
        rest = rest
            .get(12 + (usize::from(info[0] & 15) << 8 | usize::from(info[1]))..)
            .unwrap_or_default();
        let mut list = Vec::new();
        while let [kind, a, b, c, d, more @ ..] = rest {
            let pid = u16::from(a & 0x1F) << 8 | u16::from(*b);
            let info = usize::from(c & 15) << 8 | usize::from(*d);
            let described = more.get(..info).unwrap_or_default();
            rest = more.get(info..).unwrap_or_default();
            let codec = match kind {
                0x1B => Codec::H264,
                0x24 => Codec::H265,
                0x0F => Codec::Aac,
                0x03 | 0x04 => Codec::Mp3,
                0x81 => Codec::Ac3,
                0x06 if described.first() == Some(&0x6A) => Codec::Ac3,
                0xDB | 0xCF | 0xC1 => return Err(Error::Protected),
                _ => continue,
            };
            list.push((pid, codec));
        }
        for i in 0..self.streams.len() {
            let is_there = |pid: u16, all: &[Stream]| all.iter().any(|s| s.pid == pid);
            let (pid, codec) = (self.streams[i].pid, self.streams[i].codec);
            if !list.iter().any(|l| l.0 == pid)
                && let Some((new, _)) = list.iter().find(|l| l.1 == codec && !is_there(l.0, &self.streams))
            {
                self.finish(i)?;
                let s = &mut self.streams[i];
                (s.pid, s.last, s.next) = (*new, None, None);
            }
        }
        for (pid, codec) in list {
            if !(self.opening || self.streams.is_empty()) || self.streams.iter().any(|s| s.pid == pid) {
                continue;
            }
            self.streams.push(Stream {
                pid,
                codec,
                pes: Vec::new(),
                track: None,
                last: None,
                step: i64::from(CLOCK / 25),
                parameters: Parameters::default(),
                film: Film::default(),
                rest: Vec::new(),
                rate: 0,
                end: i64::MIN,
                next: None,
            });
        }
        Ok(())
    }

    fn finish(&mut self, i: usize) -> Result<()> {
        self.flush(i)?;
        if self.streams[i].codec.kind() == Kind::Picture {
            self.units(i, true)?;
            self.picture(i)?;
        }
        let film = &mut self.streams[i].film;
        film.at += film.bytes.len() as u64;
        (film.searched, film.now) = (0, Picture::default());
        film.bytes.clear();
        film.times.clear();
        self.streams[i].rest.clear();
        Ok(())
    }

    fn flush(&mut self, i: usize) -> Result<()> {
        let pes = std::mem::take(&mut self.streams[i].pes);
        if pes.len() < 9 || pes[..3] != [0, 0, 1] {
            return Ok(());
        }
        let Some(data) = pes.get(9 + usize::from(pes[8])..).filter(|d| !d.is_empty()) else {
            return Ok(());
        };
        let time = |at: usize| {
            let b = pes.get(at..at + 5)?;
            Some(
                i64::from(b[0] >> 1 & 7) << 30
                    | i64::from(b[1]) << 22
                    | i64::from(b[2] >> 1) << 15
                    | i64::from(b[3]) << 7
                    | i64::from(b[4] >> 1),
            )
        };
        let pts = if pes[7] & 0x80 != 0 { time(9) } else { None };
        let dts = if pes[7] & 0xC0 == 0xC0 { time(14) } else { pts };
        let s = &mut self.streams[i];
        let unwrapped = |t: i64, near: i64| t + (near - t + WRAP / 2).div_euclid(WRAP) * WRAP;
        let dts = dts.map(|t| unwrapped(t, s.last.unwrap_or(t)));
        let pts = pts.map(|t| unwrapped(t, dts.unwrap_or(t)));
        s.last = dts.or(s.last);
        if s.codec.kind() == Kind::Picture {
            let film = &mut self.streams[i].film;
            if let Some((pts, dts)) = pts.zip(dts) {
                film.times.push_back((film.at + film.bytes.len() as u64, pts, dts));
            }
            if (film.bytes.len() + data.len()) as u64 > LONGEST_PACKET {
                return Err(Error::Damaged("a picture is too long"));
            }
            film.bytes.extend(data);
            self.units(i, false)
        } else {
            self.sound(i, data, pts)
        }
    }

    fn add_track(&mut self, i: usize, format: Format, scale: u32) -> usize {
        self.tracks.push(Track {
            kind: format.codec.kind(),
            scale,
            language: None,
            formats: vec![format],
        });
        self.streams[i].track = Some(self.tracks.len() - 1);
        self.tracks.len() - 1
    }

    fn even(&mut self, p: &mut Packet) {
        if self.opening {
            return;
        }
        let scale = f64::from(self.tracks[p.track].scale);
        let shift = self
            .timeline
            .shift(p.track, p.dts as f64 / scale, f64::from(p.duration) / scale);
        let shift = (shift * scale).round() as i64;
        p.dts += shift;
        p.pts += shift;
    }

    fn units(&mut self, i: usize, end: bool) -> Result<()> {
        let mut bytes = std::mem::take(&mut self.streams[i].film.bytes);
        let at = self.streams[i].film.at;
        let mark = |from: usize| (from..bytes.len().saturating_sub(2)).find(|i| bytes[*i..*i + 3] == [0, 0, 1]);
        let has_mark = bytes.starts_with(&[0, 0, 1]);
        let mut begin = if has_mark { Some(0) } else { mark(0) };
        let mut from = if has_mark {
            self.streams[i].film.searched.max(3)
        } else {
            0
        };
        while let Some(b) = begin {
            let next = mark(from.max(b + 3));
            if next.is_none() && !end {
                break;
            }
            let unit = &bytes[b + 3..next.unwrap_or(bytes.len())];
            let len = unit.iter().rposition(|b| *b != 0).map_or(0, |e| e + 1);
            if len > 0 {
                self.unit(i, &unit[..len], at + b as u64)?;
            }
            (begin, from) = (next, 0);
        }
        let film = &mut self.streams[i].film;
        let used = begin.unwrap_or(bytes.len().saturating_sub(2));
        bytes.drain(..used);
        film.at = at + used as u64;
        film.searched = bytes.len().saturating_sub(2);
        film.bytes = bytes;
        Ok(())
    }

    /// Processes one H.264 or H.265 NAL unit.
    fn unit(&mut self, i: usize, unit: &[u8], at: u64) -> Result<()> {
        let s = &self.streams[i];
        let is_265 = s.codec == Codec::H265;
        let kind = if is_265 { unit[0] >> 1 & 63 } else { unit[0] & 31 };
        let (is_slice, is_key) = if is_265 {
            (kind < 32, (16..24).contains(&kind))
        } else {
            ((1..6).contains(&kind), kind == 5)
        };
        let begins = is_slice && unit.get(if is_265 { 2 } else { 1 }).is_some_and(|b| b & 0x80 != 0);
        let is_set = if is_265 {
            matches!(kind, 32..=34)
        } else {
            matches!(kind, 7 | 8)
        };
        let is_marker = if is_265 {
            matches!(kind, 35..=38)
        } else {
            matches!(kind, 9..=12)
        };
        let is_before = is_set || is_marker || kind == if is_265 { 39 } else { 6 };
        if s.film.now.has_slice && (begins || is_before) {
            self.picture(i)?;
        }
        let s = &mut self.streams[i];
        if !s.film.now.has_begun {
            s.film.now.has_begun = true;
            while let Some((_, pts, dts)) = s.film.times.pop_front_if(|t| t.0 <= at + 3) {
                s.film.now.times = Some((pts, dts));
            }
        }
        if is_marker {
            return Ok(());
        }
        if is_set {
            let set = match (is_265, kind) {
                (true, 32) => &mut s.parameters.vps,
                (true, 33) | (false, 7) => &mut s.parameters.sps,
                _ => &mut s.parameters.pps,
            };
            let is_new = !set.iter().any(|p| p == unit);
            if s.track.is_none() {
                if is_new && set.len() < 256 {
                    set.push(unit.to_vec());
                }
                return Ok(());
            }
            s.parameters.changed |= is_new;
            if !s.parameters.changed {
                return Ok(());
            }
        }
        let now = &mut s.film.now;
        (now.key, now.has_slice) = (now.key || is_key, now.has_slice || is_slice);
        now.data.extend((unit.len() as u32).to_be_bytes());
        now.data.extend(unit);
        Ok(())
    }

    fn picture(&mut self, i: usize) -> Result<()> {
        let s = &mut self.streams[i];
        let picture = std::mem::take(&mut s.film.now);
        if !picture.has_slice {
            return Ok(());
        }
        let track = match s.track {
            Some(t) => t,
            None => {
                let p = &s.parameters;
                let format = match (s.codec, p.sps.first(), p.pps.first()) {
                    (Codec::H265, Some(_), Some(_)) => codec::h265_config(&p.vps, &p.sps, &p.pps)?,
                    (Codec::H264, Some(sps), Some(_)) => codec::h264_config(sps, &p.pps)?,
                    _ => return Ok(()),
                };
                self.add_track(i, format, CLOCK)
            }
        };
        let s = &mut self.streams[i];
        let (pts, dts) = match (picture.times, s.next) {
            (Some(t), _) => t,
            (None, Some(n)) => (n, n),
            (None, None) => return Ok(()),
        };
        if let Some(before) = s.next
            && picture.times.is_some()
            && (1..i64::from(CLOCK)).contains(&(dts - before + s.step))
        {
            s.step += dts - before;
        }
        s.next = Some(dts + s.step);
        let mut p = Packet {
            track,
            dts,
            pts,
            duration: s.step as u32,
            key: picture.key,
            format: 0,
            data: picture.data,
        };
        self.even(&mut p);
        self.ready.push_back(p);
        Ok(())
    }

    fn sound(&mut self, i: usize, data: &[u8], pts: Option<i64>) -> Result<()> {
        let s = &mut self.streams[i];
        let codec = s.codec;
        let left = s.rest.len();
        s.rest.extend(data);
        let bytes = std::mem::take(&mut s.rest);
        let mut at = 0;
        let mut pts = pts;
        while at < bytes.len() {
            let Some(f) = frames::frame(codec, &bytes[at..]) else {
                if bytes.len() - at < 16 {
                    break;
                }
                at += 1;
                continue;
            };
            if at + f.len > bytes.len() {
                break;
            }
            let track = match self.streams[i].track {
                Some(t) => t,
                None => self.add_track(i, f.format.clone(), f.rate),
            };
            let formats = &mut self.tracks[track].formats;
            let format = match formats.iter().position(|x| *x == f.format) {
                Some(at) => at,
                None if formats.len() < MOST_FORMATS
                    && frames::frame(codec, &bytes[at + f.len..]).is_none_or(|n| n.format == f.format) =>
                {
                    formats.push(f.format);
                    formats.len() - 1
                }
                None => {
                    at += 1;
                    continue;
                }
            };
            let scale = i64::from(self.tracks[track].scale);
            let rate = i64::from(f.rate);
            let s = &mut self.streams[i];
            if s.rate != f.rate {
                s.next = s.next.map(|n| n * rate / i64::from(s.rate.max(1)));
                s.rate = f.rate;
            }
            if at >= left
                && let Some(t) = pts.take()
            {
                let said = t * rate / i64::from(CLOCK);
                if s.next.is_none_or(|n| (n - said).abs() > rate / 20) {
                    s.next = Some(said);
                }
            }
            if let Some(time) = s.next {
                s.next = Some(time + i64::from(f.samples));
                let time = time * scale / rate;
                let mut p = Packet {
                    track,
                    dts: time,
                    pts: time,
                    duration: (i64::from(f.samples) * scale / rate) as u32,
                    key: true,
                    format,
                    data: bytes[at + f.head..at + f.len].to_vec(),
                };
                self.even(&mut p);
                let end = &mut self.streams[i].end;
                if self.opening || p.dts + i64::from(p.duration / 2) >= *end {
                    *end = if self.opening {
                        *end
                    } else {
                        p.dts + i64::from(p.duration)
                    };
                    self.ready.push_back(p);
                }
            }
            at += f.len;
        }
        self.streams[i].rest = bytes[at..].to_vec();
        Ok(())
    }
}

fn section_end(s: &[u8]) -> usize {
    let len = s
        .get(1..3)
        .map_or(0, |b| usize::from(b[0] & 15) << 8 | usize::from(b[1]));
    (len + 3).saturating_sub(4).min(s.len())
}

impl Source for Transport {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn has_common_clock(&self) -> bool {
        true
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        while self.ready.is_empty() {
            if self.ended {
                return Ok(None);
            }
            self.step()?;
        }
        Ok(self.ready.pop_front())
    }
}
