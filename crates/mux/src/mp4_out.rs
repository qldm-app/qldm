//! MP4 writer.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use crate::codec::{self, Codec, Format};
use crate::subtitles::Cue;
use crate::{
    About, Chapter, Container, Error, Header, Kind, Packet, Result, Sink, Track, is_png, shortened, three_letters,
};

/// Audio and video are interleaved in chunks of about this size.
const LONGEST_CHUNK: usize = 1 << 20;
/// Time units per second in the movie header.
const FILM_SCALE: u32 = 90_000;

/// State of one track.
struct Out {
    kind: Kind,
    scale: u32,
    language: String,
    formats: Vec<Format>,
    first: i64,
    last: i64,
    duration: u32,
    sizes: Vec<u32>,
    /// Run-length encoded: number of samples and their duration.
    durations: Vec<(u32, u32)>,
    /// Run-length encoded: number of samples, and presentation time minus decoding time.
    offsets: Vec<(u32, i32)>,
    keys: Vec<u32>,
    /// Position, number of samples and format of each chunk.
    chunks: Vec<(u64, u32, u32)>,
    /// Data of the current chunk.
    pending: Vec<u8>,
    waiting: u32,
    format: u32,
    chunk_began: i64,
    end: i64,
}

fn count(list: &mut Vec<(u32, u32)>, value: u32) {
    match list.last_mut() {
        Some((n, v)) if *v == value => *n += 1,
        _ => list.push((1, value)),
    }
}

pub struct Mp4 {
    file: BufWriter<File>,
    at: u64,
    data_begins: u64,
    tracks: Vec<Out>,
    subtitles: Vec<(String, String, Vec<Cue>)>,
    title: String,
    about: About,
}

impl Mp4 {
    pub fn new(file: File, header: &Header, container: Container) -> Result<Mp4> {
        let has = |c: Codec| header.tracks.iter().any(|t| t.codec() == c);
        for t in header.tracks {
            if matches!(t.codec(), Codec::Vp8 | Codec::Vorbis) {
                return Err(Error::Unknown(format!("{:?} in MP4", t.codec())));
            }
        }
        let brands: &[&[u8; 4]] = match container {
            Container::M4a => &[b"M4A ", b"mp42", b"isom"],
            _ if has(Codec::Av1) => &[b"isom", b"iso2", b"av01", b"mp41"],
            _ if has(Codec::H264) => &[b"isom", b"iso2", b"avc1", b"mp41"],
            _ => &[b"isom", b"iso2", b"mp41"],
        };
        let mut ftyp = brands[0].to_vec();
        ftyp.extend(512u32.to_be_bytes());
        brands.iter().for_each(|b| ftyp.extend(*b));
        let start = [
            boxed(b"ftyp", ftyp),
            [&1u32.to_be_bytes()[..], b"mdat", &[0; 8]].concat(),
        ]
        .concat();
        let mut file = BufWriter::with_capacity(1 << 20, file);
        file.write_all(&start)?;
        let out = |t: &Track| Out {
            kind: t.kind,
            scale: t.scale,
            language: t.language.as_deref().map_or("und".into(), three_letters),
            formats: t.formats.clone(),
            first: 0,
            last: 0,
            duration: 0,
            sizes: Vec::new(),
            durations: Vec::new(),
            offsets: Vec::new(),
            keys: Vec::new(),
            chunks: Vec::new(),
            pending: Vec::new(),
            waiting: 0,
            format: 0,
            chunk_began: 0,
            end: 0,
        };
        Ok(Mp4 {
            file,
            at: start.len() as u64,
            data_begins: start.len() as u64,
            tracks: header.tracks.iter().map(out).collect(),
            subtitles: header
                .subtitles
                .iter()
                .map(|s| (three_letters(&s.language), s.name.clone(), s.cues.clone()))
                .collect(),
            title: header.title.into(),
            about: header.about.clone(),
        })
    }

    /// Adds the current chunk to the tables.
    fn end_chunk(&mut self, track: usize) -> Result<()> {
        let t = &mut self.tracks[track];
        if t.waiting > 0 {
            t.chunks.push((self.at, t.waiting, t.format));
            self.file.write_all(&t.pending)?;
            self.at += t.pending.len() as u64;
            t.pending.clear();
            t.waiting = 0;
        }
        Ok(())
    }
}

impl Sink for Mp4 {
    fn add_format(&mut self, track: usize, format: &Format) -> Result<()> {
        self.tracks[track].formats.push(format.clone());
        Ok(())
    }

    fn write(&mut self, p: &Packet) -> Result<()> {
        let t = &mut self.tracks[p.track];
        let mut dts = p.dts;
        if t.sizes.is_empty() {
            t.first = dts;
        } else {
            dts = dts.max(t.last + 1);
            let step = u32::try_from(dts - t.last).map_err(|_| Error::Damaged("its times make no sense"))?;
            count(&mut t.durations, step);
        }
        let format = p.format as u32 + 1;
        let is_long = t.pending.len() > LONGEST_CHUNK || dts - t.chunk_began > i64::from(t.scale / 2);
        if is_long || t.format != format {
            self.end_chunk(p.track)?;
        }
        let t = &mut self.tracks[p.track];
        if t.waiting == 0 {
            (t.format, t.chunk_began) = (format, dts);
        }
        t.pending.extend_from_slice(&p.data);
        t.waiting += 1;
        t.sizes.push(p.data.len() as u32);
        if p.key {
            t.keys.push(t.sizes.len() as u32);
        }
        let later = i32::try_from(p.pts - dts).unwrap_or(0);
        match t.offsets.last_mut() {
            Some((n, v)) if *v == later => *n += 1,
            _ => t.offsets.push((1, later)),
        }
        (t.last, t.duration) = (dts, p.duration);
        t.end = t.end.max(p.pts + i64::from(p.duration));
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<f64> {
        for track in 0..self.tracks.len() {
            self.end_chunk(track)?;
        }
        for t in &mut self.tracks {
            if !t.sizes.is_empty() {
                let usual = t.durations.last().map_or(1, |d| d.1);
                let last = if t.duration > 0 { t.duration } else { usual };
                count(&mut t.durations, last);
                t.end = t.end.max(t.last + i64::from(last));
            }
        }
        self.tracks.retain(|t| !t.sizes.is_empty());
        if self.tracks.is_empty() {
            return Err(Error::Damaged("there is nothing in it"));
        }
        let mut traks = Vec::new();
        let mut longest = 0;
        for (i, t) in self.tracks.iter().enumerate() {
            let (trak, end) = write_track(i as u32 + 1, t)?;
            longest = longest.max(end);
            traks.extend(trak);
        }
        let mut id = self.tracks.len() as u32;
        for (i, (language, name, cues)) in self.subtitles.iter().enumerate() {
            id += 1;
            let samples = subtitle_samples(cues);
            let begins = self.at;
            for (_, s) in &samples {
                self.file.write_all(s)?;
                self.at += s.len() as u64;
            }
            traks.extend(write_subtitles(id, i == 0, language, name, begins, &samples));
        }
        let data_ends = self.at;

        let mut mvhd = times(longest, |b| b.extend(FILM_SCALE.to_be_bytes()));
        mvhd.extend([0, 1, 0, 0, 1, 0]);
        mvhd.extend([0; 10]);
        mvhd.extend(MATRIX);
        mvhd.extend([0; 24]);
        mvhd.extend((id + 1).to_be_bytes());
        let mut moov = boxed(b"mvhd", mvhd);
        moov.extend(traks);
        moov.extend(tags(&self.title, &self.about));
        self.file.write_all(&boxed(b"moov", moov))?;
        self.file.seek(SeekFrom::Start(self.data_begins - 8))?;
        self.file
            .write_all(&(data_ends - self.data_begins + 16).to_be_bytes())?;
        self.file.flush()?;
        Ok(longest as f64 / f64::from(FILM_SCALE))
    }
}

/// Identity matrix: no rotation or scaling.
const MATRIX: [u8; 36] = {
    let mut m = [0; 36];
    (m[1], m[17], m[32]) = (1, 1, 0x40);
    m
};

fn boxed(name: &[u8; 4], body: Vec<u8>) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len() + 8);
    b.extend((body.len() as u32 + 8).to_be_bytes());
    b.extend(name);
    b.extend(body);
    b
}

/// Common fields of the header boxes: version, timestamps and duration.
fn times(length: u64, middle: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let wide = length > u64::from(u32::MAX);
    let mut b = vec![u8::from(wide), 0, 0, 0];
    b.extend(vec![0; if wide { 16 } else { 8 }]);
    middle(&mut b);
    if wide {
        b.extend(length.to_be_bytes());
    } else {
        b.extend((length as u32).to_be_bytes());
    }
    b
}

fn table(name: &[u8; 4], count: usize, rows: impl Iterator<Item = u32>) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend((count as u32).to_be_bytes());
    rows.for_each(|n| b.extend(n.to_be_bytes()));
    boxed(name, b)
}

fn in_film_time(n: i64, scale: u32) -> u64 {
    (i128::from(n.max(0)) * i128::from(FILM_SCALE) / i128::from(scale)) as u64
}

/// Writes the `trak` box.
fn write_track(id: u32, t: &Out) -> Result<(Vec<u8>, u64)> {
    let format = &t.formats[0];
    let end = in_film_time(t.end, t.scale);
    let mut edits: Vec<(u64, i64)> = Vec::new();
    if t.first > 0 {
        edits.push((in_film_time(t.first, t.scale), -1));
    }
    edits.push((end - edits.first().map_or(0, |e| e.0).min(end), (-t.first).max(0)));
    let mut elst = vec![1, 0, 0, 0];
    elst.extend((edits.len() as u32).to_be_bytes());
    for (duration, from) in edits {
        elst.extend(duration.to_be_bytes());
        elst.extend(from.to_be_bytes());
        elst.extend([0, 1, 0, 0]);
    }

    let mut stsd = vec![0; 4];
    stsd.extend((t.formats.len() as u32).to_be_bytes());
    for f in &t.formats {
        stsd.extend(entry(f)?);
    }
    let mut stbl = boxed(b"stsd", stsd);
    stbl.extend(table(
        b"stts",
        t.durations.len(),
        t.durations.iter().flat_map(|(n, v)| [*n, *v]),
    ));
    if t.offsets.iter().any(|(_, v)| *v != 0) {
        let mut ctts = table(
            b"ctts",
            t.offsets.len(),
            t.offsets.iter().flat_map(|(n, v)| [*n, *v as u32]),
        );
        ctts[8] = u8::from(t.offsets.iter().any(|(_, v)| *v < 0));
        stbl.extend(ctts);
    }
    if t.keys.len() < t.sizes.len() {
        stbl.extend(table(b"stss", t.keys.len(), t.keys.iter().copied()));
    }
    stbl.extend(chunk_tables(&t.chunks));
    stbl.extend(sizes(&t.sizes));

    let header = match t.kind {
        Kind::Picture => boxed(b"vmhd", vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        Kind::Sound => boxed(b"smhd", vec![0; 8]),
    };
    let (kind, name): (&[u8; 4], &[u8]) = match t.kind {
        Kind::Picture => (b"vide", b"VideoHandler\0"),
        Kind::Sound => (b"soun", b"SoundHandler\0"),
    };
    let length = (t.last - t.first) as u64 + u64::from(t.durations.last().map_or(0, |d| d.1));
    let mdia = media(t.scale, length, &t.language, kind, name, header, stbl);
    let size = match t.kind {
        Kind::Picture => (format.width, format.height),
        Kind::Sound => (0, 0),
    };
    let trak = [
        tkhd(id, end, true, t.kind == Kind::Sound, size),
        boxed(b"edts", boxed(b"elst", elst)),
        mdia,
    ];
    Ok((boxed(b"trak", trak.concat()), end))
}

fn tkhd(id: u32, length: u64, enabled: bool, sound: bool, (width, height): (u32, u32)) -> Vec<u8> {
    let mut b = times(length, |b| {
        b.extend(id.to_be_bytes());
        b.extend([0; 4]);
    });
    b[3] = if enabled { 3 } else { 2 };
    b.extend([0; 10]);
    b.extend(if sound { [0, 1] } else { [0, 0] });
    b.extend(if sound { [1, 0] } else { [0, 0] });
    b.extend([0; 2]);
    b.extend(MATRIX);
    b.extend((width << 16).to_be_bytes());
    b.extend((height << 16).to_be_bytes());
    boxed(b"tkhd", b)
}

fn media(
    scale: u32,
    length: u64,
    language: &str,
    kind: &[u8; 4],
    name: &[u8],
    header: Vec<u8>,
    stbl: Vec<u8>,
) -> Vec<u8> {
    let mut mdhd = times(length, |b| b.extend(scale.to_be_bytes()));
    let packed = language
        .bytes()
        .fold(0u16, |n, c| n << 5 | u16::from(c.wrapping_sub(0x60) & 31));
    mdhd.extend(packed.to_be_bytes());
    mdhd.extend([0; 2]);
    let hdlr = [&[0; 8][..], kind, &[0; 12], name].concat();
    let dinf = boxed(
        b"dref",
        [&[0, 0, 0, 0, 0, 0, 0, 1][..], &boxed(b"url ", vec![0, 0, 0, 1])].concat(),
    );
    let minf = [header, boxed(b"dinf", dinf), boxed(b"stbl", stbl)].concat();
    boxed(
        b"mdia",
        [boxed(b"mdhd", mdhd), boxed(b"hdlr", hdlr), boxed(b"minf", minf)].concat(),
    )
}

fn sizes(all: &[u32]) -> Vec<u8> {
    let mut b = vec![0; 8];
    b.extend((all.len() as u32).to_be_bytes());
    all.iter().for_each(|n| b.extend(n.to_be_bytes()));
    boxed(b"stsz", b)
}

/// Writes `stsc` and `stco` or `co64`.
fn chunk_tables(chunks: &[(u64, u32, u32)]) -> Vec<u8> {
    let mut rows: Vec<[u32; 3]> = Vec::new();
    for (i, (_, n, format)) in chunks.iter().enumerate() {
        if rows.last().is_none_or(|r| r[1..] != [*n, *format]) {
            rows.push([i as u32 + 1, *n, *format]);
        }
    }
    let mut b = table(b"stsc", rows.len(), rows.into_iter().flatten());
    if chunks.last().is_none_or(|c| c.0 <= u64::from(u32::MAX)) {
        b.extend(table(b"stco", chunks.len(), chunks.iter().map(|c| c.0 as u32)));
    } else {
        let both = chunks.iter().flat_map(|c| [(c.0 >> 32) as u32, c.0 as u32]);
        b.extend(table(b"co64", chunks.len(), both));
    }
    b
}

/// Sample description, copied from the source file or created from the codec configuration.
fn entry(f: &Format) -> Result<Vec<u8>> {
    if let Some(e) = &f.mp4 {
        return Ok(e.clone());
    }
    let picture = |name: &[u8; 4], config: Vec<u8>| {
        let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
        b.extend([0; 16]);
        b.extend((f.width as u16).to_be_bytes());
        b.extend((f.height as u16).to_be_bytes());
        b.extend([0, 0x48, 0, 0, 0, 0x48, 0, 0, 0, 0, 0, 0, 0, 1]);
        b.extend([0; 32]);
        b.extend([0, 0x18, 0xFF, 0xFF]);
        b.extend(config);
        boxed(name, b)
    };
    let sound = |name: &[u8; 4], config: Vec<u8>| {
        let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
        b.extend([0; 8]);
        b.extend(f.channels.max(1).to_be_bytes());
        b.extend([0, 16, 0, 0, 0, 0]);
        b.extend((if f.rate < 65536 { f.rate << 16 } else { 0 }).to_be_bytes());
        b.extend(config);
        boxed(name, b)
    };
    let config = |name: &[u8; 4]| boxed(name, f.config.clone());
    Ok(match f.codec {
        Codec::H264 => picture(b"avc1", config(b"avcC")),
        Codec::H265 => picture(b"hvc1", config(b"hvcC")),
        Codec::Av1 => picture(b"av01", config(b"av1C")),
        Codec::Vp9 if f.config.len() < 12 => {
            picture(b"vp09", boxed(b"vpcC", vec![1, 0, 0, 0, 0, 50, 0x82, 2, 2, 2, 0, 0]))
        }
        Codec::Vp9 => picture(b"vp09", config(b"vpcC")),
        Codec::Aac => sound(b"mp4a", boxed(b"esds", codec::write_esds(0x40, &f.config))),
        Codec::Mp3 => sound(b"mp4a", boxed(b"esds", codec::write_esds(0x6B, &[]))),
        Codec::Ac3 => sound(b"ac-3", config(b"dac3")),
        Codec::Opus => sound(b"Opus", boxed(b"dOps", codec::dops(&f.config)?)),
        Codec::Flac => {
            let blocks = f.config.strip_prefix(b"fLaC").unwrap_or(&f.config);
            sound(b"fLaC", boxed(b"dfLa", [&[0; 4], blocks].concat()))
        }
        c => return Err(Error::Unknown(format!("{c:?} in MP4"))),
    })
}

/// Durations and texts in milliseconds. Gaps become empty samples.
fn subtitle_samples(cues: &[Cue]) -> Vec<(u32, Vec<u8>)> {
    let mut all = Vec::new();
    let mut at = 0;
    let mut add = |duration: u64, text: &str| {
        let text = shortened(text, u16::MAX.into());
        let mut s = (text.len() as u16).to_be_bytes().to_vec();
        s.extend(text.as_bytes());
        all.push((duration as u32, s));
    };
    for c in cues {
        if c.start > at {
            add(c.start - at, "");
        }
        if c.end > c.start.max(at) {
            add(c.end - c.start.max(at), &c.text);
            at = c.end;
        }
    }
    all
}

/// Writes a `tx3g` subtitle track.
fn write_subtitles(
    id: u32,
    first: bool,
    language: &str,
    name: &str,
    begins: u64,
    samples: &[(u32, Vec<u8>)],
) -> Vec<u8> {
    let length: u64 = samples.iter().map(|(d, _)| u64::from(*d)).sum();
    let mut tx3g = vec![0, 0, 0, 0, 0, 0, 0, 1];
    tx3g.extend([0, 0, 0, 0, 1, 0xFF, 0, 0, 0, 0]);
    tx3g.extend([0; 8]);
    tx3g.extend([0, 0, 0, 0, 0, 1, 0, 18, 0xFF, 0xFF, 0xFF, 0xFF]);
    tx3g.extend(boxed(b"ftab", vec![0, 1, 0, 1, 5, b'A', b'r', b'i', b'a', b'l']));
    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend(boxed(b"tx3g", tx3g));
    let mut durations = Vec::new();
    samples.iter().for_each(|(d, _)| count(&mut durations, *d));
    let mut stbl = boxed(b"stsd", stsd);
    stbl.extend(table(
        b"stts",
        durations.len(),
        durations.iter().flat_map(|(n, v)| [*n, *v]),
    ));
    let chunks = if samples.is_empty() {
        vec![]
    } else {
        vec![(begins, samples.len() as u32, 1)]
    };
    stbl.extend(chunk_tables(&chunks));
    stbl.extend(sizes(&samples.iter().map(|(_, s)| s.len() as u32).collect::<Vec<_>>()));
    let label = [name.as_bytes(), b"\0"].concat();
    let mdia = media(
        1000,
        length,
        language,
        b"sbtl",
        &label,
        boxed(b"nmhd", vec![0; 4]),
        stbl,
    );
    let mut tkhd = tkhd(id, length * u64::from(FILM_SCALE / 1000), first, false, (0, 0));
    let group = if tkhd[8] == 1 { 8 + 46 } else { 8 + 34 };
    tkhd[group + 1] = 2;
    let udta = boxed(b"udta", boxed(b"name", name.as_bytes().to_vec()));
    boxed(b"trak", [tkhd, mdia, udta].concat())
}

fn tags(title: &str, about: &About) -> Vec<u8> {
    let tag = |name: &[u8; 4], kind: u8, body: &[u8]| {
        let data = [&[0, 0, 0, kind, 0, 0, 0, 0][..], body].concat();
        boxed(name, boxed(b"data", data))
    };
    let mut all = tag(b"\xA9nam", 1, title.as_bytes());
    if let Some(artist) = &about.artist {
        all.extend(tag(b"\xA9ART", 1, artist.as_bytes()));
    }
    if let Some(cover) = &about.cover {
        all.extend(tag(b"covr", if is_png(cover) { 14 } else { 13 }, cover));
    }
    let hdlr = boxed(b"hdlr", [&[0; 8][..], b"mdirappl", &[0; 9]].concat());
    let mut udta = boxed(b"meta", [&[0; 4][..], &hdlr, &boxed(b"ilst", all)].concat());
    if !about.chapters.is_empty() {
        udta.extend(chapters(&about.chapters));
    }
    boxed(b"udta", udta)
}

/// The list of chapters in the format of Nero, which players read
fn chapters(all: &[Chapter]) -> Vec<u8> {
    let all = &all[..all.len().min(255)];
    let mut b = vec![1, 0, 0, 0, 0, 0, 0, 0, all.len() as u8];
    for c in all {
        let title = shortened(&c.title, 255);
        b.extend((c.start * 10_000).to_be_bytes());
        b.push(title.len() as u8);
        b.extend(title.as_bytes());
    }
    boxed(b"chpl", b)
}
