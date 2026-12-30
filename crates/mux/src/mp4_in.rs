//! MP4 reader, for regular and fragmented files.

use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};

use crate::bytes::Bytes;
use crate::codec::{self, Codec, Format};
use crate::timeline::Timeline;
use crate::{Error, Kind, LONGEST_PACKET, LONGEST_TABLE, Packet, Result, Source, Track};

pub struct Sample {
    pub track: usize,
    pub at: u64,
    pub size: u32,
    pub dts: i64,
    pub later: i64,
    duration: u32,
    pub key: bool,
    format: usize,
}

/// The parts that a file consists of, if not all of it was downloaded: their positions and lengths in the whole file
#[derive(Clone, Debug, Default)]
pub struct Pieces(pub(crate) Vec<(u64, u64)>);

impl Pieces {
    pub fn new(pieces: &[(u64, u64)]) -> Pieces {
        Pieces(crate::index::joined(pieces))
    }

    /// The position in the incomplete file. `None` for what is missing.
    pub fn place(&self, at: u64, len: u64) -> Option<u64> {
        if self.0.is_empty() {
            return Some(at);
        }
        let end = at.checked_add(len)?;
        let mut before = 0;
        for (begins, size) in &self.0 {
            if at >= *begins && end <= begins + size {
                return Some(before + at - begins);
            }
            before += size;
        }
        None
    }

    fn len(&self) -> Option<u64> {
        self.0.iter().map(|(at, len)| at + len).max()
    }
}

#[derive(Clone, Copy, Default)]
struct Defaults {
    format: u32,
    duration: u32,
    size: u32,
    flags: u32,
}

struct Inner {
    id: u32,
    defaults: Defaults,
    shift: i64,
    next: i64,
    formats: Vec<usize>,
}

pub struct Mp4<F> {
    file: BufReader<F>,
    pieces: Pieces,
    at: u64,
    len: u64,
    tracks: Vec<Track>,
    inner: Vec<Inner>,
    pub samples: VecDeque<Sample>,
    pub in_fragments: bool,
    timeline: Timeline,
}

type Name = [u8; 4];

fn boxes(data: &[u8]) -> impl Iterator<Item = (Name, &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let mut b = Bytes(rest);
        let size = b.u32().ok()? as usize;
        let name: Name = b.take(4).ok()?.try_into().ok()?;
        let (head, size) = match size {
            0 => (8, rest.len()),
            1 => (16, usize::try_from(b.u64().ok()?).ok()?),
            n => (8, n),
        };
        let body = rest.get(head..size)?;
        rest = &rest[size..];
        Some((name, body))
    })
}

fn find<'a>(data: &'a [u8], path: &[&Name]) -> Option<&'a [u8]> {
    path.iter()
        .try_fold(data, |d, name| boxes(d).find(|(n, _)| n == *name).map(|(_, b)| b))
}

const NO_PICTURE: Error = Error::Damaged("the description of a track is missing");

impl<F: Read + Seek> Mp4<F> {
    pub fn open(mut file: F, pieces: Pieces) -> Result<Mp4<F>> {
        let len = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let len = pieces.len().unwrap_or(len);
        let mut mp4 = Mp4 {
            file: BufReader::with_capacity(256 << 10, file),
            pieces,
            at: 0,
            len,
            tracks: Vec::new(),
            inner: Vec::new(),
            samples: VecDeque::new(),
            in_fragments: false,
            timeline: Timeline::new(0, None),
        };
        while mp4.tracks.is_empty() {
            if !mp4.step()? {
                return Err(Error::Damaged("it has no description"));
            }
        }
        Ok(mp4)
    }

    fn step(&mut self) -> Result<bool> {
        if self.at + 8 > self.len {
            return Ok(false);
        }
        if self.pieces.place(self.at, 8).is_none() {
            return Ok(false);
        }
        self.seek(self.at, 8)?;
        let begin = self.at;
        let mut head = [0; 16];
        self.file.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let name: Name = [head[4], head[5], head[6], head[7]];
        let mut head_size = 8;
        if size == 1 {
            self.file.read_exact(&mut head[8..])?;
            size = Bytes(&head[8..]).u64()?;
            head_size = 16;
        } else if size == 0 {
            size = self.len - begin;
        }
        let end = begin.checked_add(size).filter(|_| size >= head_size);
        let end = end.ok_or(Error::Damaged("a part of it has a wrong length"))?;
        self.at = end;
        if !matches!(&name, b"moov" | b"moof") {
            return Ok(true);
        }
        if size > LONGEST_TABLE || end > self.len {
            return Err(Error::Damaged("it ends too early"));
        }
        let mut body = vec![0; (size - head_size) as usize];
        self.file.read_exact(&mut body)?;
        if &name == b"moov" {
            self.header(&body)?;
        } else {
            self.fragment(&body, begin)?;
        }
        Ok(true)
    }

    fn seek(&mut self, to: u64, len: u64) -> Result<()> {
        let to = self.pieces.place(to, len).ok_or(Error::Damaged("it ends too early"))?;
        let now = self.file.stream_position()?;
        self.file.seek_relative(to as i64 - now as i64)?;
        Ok(())
    }

    fn header(&mut self, moov: &[u8]) -> Result<()> {
        let film_scale = match find(moov, &[b"mvhd"]) {
            Some(d) => {
                let mut b = Bytes(d);
                let wide = b.u32()? >> 24 == 1;
                b.long(wide)?;
                b.long(wide)?;
                b.u32()?.max(1)
            }
            None => 1000,
        };
        let is_first = self.tracks.is_empty();
        for (_, trak) in boxes(moov).filter(|(n, _)| n == b"trak") {
            let Some((id, track, shift)) = read_track(trak, film_scale)? else {
                continue;
            };
            let known = self.inner.iter().position(|t| t.id == id);
            let n = match known {
                Some(n) => n,
                None if !is_first => continue,
                None => {
                    self.inner.push(Inner {
                        id,
                        defaults: Defaults::default(),
                        shift: 0,
                        next: 0,
                        formats: Vec::new(),
                    });
                    self.tracks.push(Track {
                        formats: Vec::new(),
                        ..track.clone()
                    });
                    self.tracks.len() - 1
                }
            };
            self.inner[n].shift = shift;
            self.inner[n].formats.clear();
            for f in track.formats {
                let all = &mut self.tracks[n].formats;
                let at = all.iter().position(|a| *a == f).unwrap_or_else(|| {
                    all.push(f);
                    all.len() - 1
                });
                self.inner[n].formats.push(at);
            }
            if let Some(stbl) = find(trak, &[b"mdia", b"minf", b"stbl"]) {
                self.table(stbl, n)?;
            }
        }
        if is_first {
            self.timeline = Timeline::new(self.tracks.len(), None);
        }
        for (_, trex) in boxes(find(moov, &[b"mvex"]).unwrap_or_default()).filter(|(n, _)| n == b"trex") {
            self.in_fragments = true;
            let mut b = Bytes(trex);
            b.u32()?;
            let id = b.u32()?;
            let defaults = Defaults {
                format: b.u32()?,
                duration: b.u32()?,
                size: b.u32()?,
                flags: b.u32()?,
            };
            if let Some(t) = self.inner.iter_mut().find(|t| t.id == id) {
                t.defaults = defaults;
            }
        }
        self.samples.make_contiguous().sort_by_key(|s| s.at);
        Ok(())
    }

    /// Reads the sample tables of a regular file.
    fn table(&mut self, stbl: &[u8], track: usize) -> Result<()> {
        let list = |name: &Name| Bytes(find(stbl, &[name]).and_then(|d| d.get(4..)).unwrap_or_default());
        let is_sound = self.tracks[track].kind == Kind::Sound;
        let mut sizes = list(b"stsz");
        if sizes.0.is_empty() {
            return Ok(());
        }
        let same = sizes.u32()?;
        let count = sizes.u32()? as usize;
        if count == 0 {
            return Ok(());
        }
        if (same == 0 && sizes.0.len() / 4 < count) || count as u64 > self.len {
            return Err(Error::Damaged("a table is too short"));
        }
        let wide = find(stbl, &[b"co64"]).is_some();
        let mut chunks = list(if wide { b"co64" } else { b"stco" });
        let chunk_count = chunks.u32()?;
        let mut groups = list(b"stsc");
        let mut groups_left = groups.u32()?;
        let mut next_group = if groups_left > 0 { Some(groups.u32()?) } else { None };
        let (mut per_chunk, mut format) = (0, 1);
        let mut times = list(b"stts");
        times.u32()?;
        let (mut time_left, mut duration) = (0u32, 0u32);
        let mut offsets = list(b"ctts");
        let has_offsets = offsets.u32().is_ok();
        let (mut offset_left, mut later) = (0u32, 0i64);
        let mut keys = list(b"stss");
        let has_keys = keys.u32().is_ok();
        let mut next_key = keys.u32().ok();
        let inner = &self.inner[track];
        let mut dts = inner.shift;
        let mut n = 0;
        self.samples.reserve(count);
        for chunk in 1..=chunk_count {
            while next_group == Some(chunk) {
                per_chunk = groups.u32()?;
                format = groups.u32()?;
                groups_left -= 1;
                next_group = if groups_left > 0 { Some(groups.u32()?) } else { None };
            }
            let mut at = chunks.long(wide)?;
            for _ in 0..per_chunk {
                if n == count {
                    break;
                }
                n += 1;
                while time_left == 0 {
                    time_left = times.u32()?;
                    duration = times.u32()?;
                }
                time_left -= 1;
                if has_offsets {
                    while offset_left == 0 {
                        offset_left = offsets.u32()?;
                        later = i64::from(offsets.u32()? as i32);
                    }
                    offset_left -= 1;
                }
                let is_key = next_key == Some(n as u32);
                if is_key {
                    next_key = keys.u32().ok();
                }
                let size = if same > 0 { same } else { sizes.u32()? };
                self.samples.push_back(Sample {
                    track,
                    at,
                    size,
                    dts,
                    later,
                    duration,
                    key: is_sound || !has_keys || is_key,
                    format: self.inner[track].formats.get(format as usize - 1).copied().unwrap_or(0),
                });
                at = at.saturating_add(size.into());
                dts += i64::from(duration);
            }
        }
        Ok(())
    }

    /// Reads a `moof` box of a fragmented file.
    fn fragment(&mut self, moof: &[u8], begin: u64) -> Result<()> {
        self.in_fragments = true;
        let mut data_end = begin;
        let mut found = Vec::new();
        for (_, traf) in boxes(moof).filter(|(n, _)| n == b"traf") {
            let mut b = Bytes(find(traf, &[b"tfhd"]).ok_or(NO_PICTURE)?);
            let flags = b.u32()?;
            let id = b.u32()?;
            let Some(track) = self.inner.iter().position(|t| t.id == id) else {
                continue;
            };
            let base = match flags & 1 {
                1 => b.u64()?,
                _ if flags & 0x2_0000 != 0 => begin,
                _ => data_end,
            };
            let mut with = self.inner[track].defaults;
            for (bit, field) in [
                (2, &mut with.format),
                (8, &mut with.duration),
                (0x10, &mut with.size),
                (0x20, &mut with.flags),
            ] {
                if flags & bit != 0 {
                    *field = b.u32()?;
                }
            }
            if let Some(d) = find(traf, &[b"tfdt"]) {
                let mut b = Bytes(d);
                let wide = b.u32()? >> 24 == 1;
                self.inner[track].next = b.long(wide)? as i64;
            }
            let format = with.format.max(1) as usize - 1;
            let format = self.inner[track].formats.get(format).copied().unwrap_or(0);
            let is_sound = self.tracks[track].kind == Kind::Sound;
            let shift = self.inner[track].shift;
            let mut dts = self.inner[track].next;
            let mut at = base;
            for (_, trun) in boxes(traf).filter(|(n, _)| n == b"trun") {
                let mut b = Bytes(trun);
                let flags = b.u32()?;
                let count = b.u32()?;
                if flags & 1 != 0 {
                    at = base.saturating_add_signed(i64::from(b.u32()? as i32));
                }
                let mut first = if flags & 4 != 0 { Some(b.u32()?) } else { None };
                if count as usize > trun.len() && flags & 0xF00 != 0 || u64::from(count) > self.len {
                    return Err(Error::Damaged("a table is too short"));
                }
                for _ in 0..count {
                    let mut has = |bit: u32, usual: u32| if flags & bit != 0 { b.u32() } else { Ok(usual) };
                    let duration = has(0x100, with.duration)?;
                    let size = has(0x200, with.size)?;
                    let marks = has(0x400, with.flags)?;
                    let marks = first.take().unwrap_or(marks);
                    let later = i64::from(has(0x800, 0)? as i32);
                    found.push(Sample {
                        track,
                        at,
                        size,
                        dts: dts + shift,
                        later,
                        duration,
                        key: is_sound || marks & 0x1_0000 == 0,
                        format,
                    });
                    at = at.saturating_add(size.into());
                    dts += i64::from(duration);
                }
            }
            data_end = at;
            self.inner[track].next = dts;
        }
        found.sort_by_key(|s| s.at);
        self.samples.extend(found);
        Ok(())
    }
}

impl<F: Read + Seek> Source for Mp4<F> {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn has_common_clock(&self) -> bool {
        self.in_fragments
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        let s = loop {
            match self.samples.pop_front() {
                Some(s) if self.pieces.place(s.at, s.size.into()).is_some() => break s,
                Some(_) => {}
                None if !self.step()? => return Ok(None),
                None => {}
            }
        };
        if u64::from(s.size) > LONGEST_PACKET || s.at.saturating_add(s.size.into()) > self.len {
            return Err(Error::Damaged("it ends too early"));
        }
        self.seek(s.at, s.size.into())?;
        let mut data = vec![0; s.size as usize];
        self.file.read_exact(&mut data)?;
        let mut dts = s.dts;
        if self.in_fragments {
            let scale = f64::from(self.tracks[s.track].scale);
            let shift = self
                .timeline
                .shift(s.track, dts as f64 / scale, f64::from(s.duration) / scale);
            dts += (shift * scale).round() as i64;
        }
        Ok(Some(Packet {
            track: s.track,
            dts,
            pts: dts + s.later,
            duration: s.duration,
            key: s.key,
            format: s.format,
            data,
        }))
    }
}

fn read_track(trak: &[u8], film_scale: u32) -> Result<Option<(u32, Track, i64)>> {
    let mut b = Bytes(find(trak, &[b"tkhd"]).ok_or(NO_PICTURE)?);
    let wide = b.u32()? >> 24 == 1;
    b.long(wide)?;
    b.long(wide)?;
    let id = b.u32()?;
    let mdia = find(trak, &[b"mdia"]).ok_or(NO_PICTURE)?;
    let kind = match find(mdia, &[b"hdlr"]).and_then(|h| h.get(8..12)) {
        Some(b"vide") => Kind::Picture,
        Some(b"soun") => Kind::Sound,
        _ => return Ok(None),
    };
    let mut b = Bytes(find(mdia, &[b"mdhd"]).ok_or(NO_PICTURE)?);
    let wide = b.u32()? >> 24 == 1;
    b.long(wide)?;
    b.long(wide)?;
    let scale = b.u32()?;
    if scale == 0 {
        return Err(Error::Damaged("a track has no clock"));
    }
    b.long(wide)?;
    let packed = b.u16()?;
    let language: String = [10, 5, 0]
        .map(|s| char::from((packed >> s & 31) as u8 + 0x60))
        .iter()
        .collect();
    let language = (packed != 0 && language != "und").then_some(language);
    let mut b = Bytes(find(mdia, &[b"minf", b"stbl", b"stsd"]).ok_or(NO_PICTURE)?);
    b.u32()?;
    b.u32()?;
    let mut formats = Vec::new();
    for (name, entry) in boxes(b.0) {
        match read_entry(&name, entry) {
            Ok(f) => formats.push(f),
            Err(Error::Unknown(_)) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    if formats.is_empty() {
        return Ok(None);
    }
    let mut shift = 0;
    if let Some(elst) = find(trak, &[b"edts", b"elst"]) {
        let mut b = Bytes(elst);
        let wide = b.u32()? >> 24 == 1;
        for _ in 0..b.u32()? {
            let duration = b.long(wide)?;
            let from = if wide {
                b.u64()? as i64
            } else {
                i64::from(b.u32()? as i32)
            };
            b.u32()?;
            if from < 0 {
                shift += (duration as i128 * scale as i128 / film_scale as i128) as i64;
            } else {
                shift -= from;
                break;
            }
        }
    }
    let track = Track {
        kind,
        scale,
        language,
        formats,
    };
    Ok(Some((id, track, shift)))
}

fn read_entry(name: &Name, entry: &[u8]) -> Result<Format> {
    if matches!(name, b"encv" | b"enca") {
        return Err(Error::Protected);
    }
    let unknown = || Error::Unknown(format!("the codec \"{}\"", String::from_utf8_lossy(name)));
    let mut whole = (entry.len() as u32 + 8).to_be_bytes().to_vec();
    whole.extend(name);
    whole.extend(entry);
    let mut b = Bytes(entry);
    b.take(8)?;
    let is_picture = matches!(
        name,
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"dva1" | b"dvav" | b"av01" | b"vp08" | b"vp09"
    );
    if is_picture {
        b.take(16)?;
        let (width, height) = (b.u16()?.into(), b.u16()?.into());
        b.take(50)?;
        let inside = |name: &Name| find(b.0, &[name]).map(<[u8]>::to_vec).ok_or(NO_PICTURE);
        let mut f = match name {
            b"avc1" | b"avc3" | b"dva1" | b"dvav" => Format::new(Codec::H264, inside(b"avcC")?),
            b"av01" => Format::new(Codec::Av1, inside(b"av1C")?),
            b"vp08" => Format::new(Codec::Vp8, Vec::new()),
            b"vp09" => Format::new(Codec::Vp9, inside(b"vpcC")?),
            _ => Format::new(Codec::H265, inside(b"hvcC")?),
        };
        (f.width, f.height, f.mp4) = (width, height, Some(whole));
        return Ok(f);
    }
    let version = b.u16()?;
    b.take(6)?;
    let (channels, _, _, rate) = (b.u16()?, b.u16()?, b.u32()?, b.u32()?);
    match version {
        1 => drop(b.take(16)?),
        2 => drop(b.take(36)?),
        _ => {}
    }
    let esds = || find(b.0, &[b"esds"]).or_else(|| find(b.0, &[b"wave", b"esds"]));
    let mut f = match name {
        b"mp4a" => match codec::read_esds(esds().ok_or(NO_PICTURE)?)? {
            (0x40 | 0x66..=0x68, config) => codec::aac(config)?,
            (0x69 | 0x6B, _) => Format::new(Codec::Mp3, Vec::new()),
            _ => return Err(unknown()),
        },
        b".mp3" => Format::new(Codec::Mp3, Vec::new()),
        b"Opus" => {
            let head = codec::opus_head(find(b.0, &[b"dOps"]).ok_or(NO_PICTURE)?)?;
            Format::new(Codec::Opus, head)
        }
        b"ac-3" => Format::new(Codec::Ac3, Vec::new()),
        b"ec-3" => Format::new(Codec::Eac3, Vec::new()),
        b"fLaC" => {
            let blocks = find(b.0, &[b"dfLa"]).and_then(|d| d.get(4..)).ok_or(NO_PICTURE)?;
            Format::new(Codec::Flac, [b"fLaC", blocks].concat())
        }
        _ => return Err(unknown()),
    };
    if f.rate == 0 {
        (f.rate, f.channels) = (rate >> 16, channels);
    }
    f.mp4 = Some(whole);
    Ok(f)
}
