//! Raw audio streams: ADTS (AAC), MP3, AC-3 and E-AC-3.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};

use crate::codec::{self, Codec, Format};
use crate::{About, Error, Header, Kind, Packet, Result, Sink, Source, Track, is_png, shortened};

pub struct Frame {
    pub len: usize,
    pub head: usize,
    pub samples: u32,
    pub rate: u32,
    pub format: Format,
}

/// Parses the frame header at the beginning of `b`.
pub fn frame(codec: Codec, b: &[u8]) -> Option<Frame> {
    match codec {
        Codec::Aac => {
            let b: &[u8; 7] = b.first_chunk()?;
            if b[0] != 0xFF || b[1] & 0xF6 != 0xF0 {
                return None;
            }
            let format = codec::aac_from_header(b[2] >> 6, b[2] >> 2 & 15, (b[2] & 1) << 2 | b[3] >> 6).ok()?;
            let len = usize::from(b[3] & 3) << 11 | usize::from(b[4]) << 3 | usize::from(b[5] >> 5);
            let head = if b[1] & 1 == 1 { 7 } else { 9 };
            (len > head).then_some(Frame {
                len,
                head,
                samples: 1024 * (u32::from(b[6] & 3) + 1),
                rate: format.rate,
                format,
            })
        }
        Codec::Mp3 => {
            const RATES: [u32; 3] = [44100, 48000, 32000];
            const BIG: [usize; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
            const SMALL: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
            let b: &[u8; 4] = b.first_chunk()?;
            if b[0] != 0xFF || b[1] & 0xE6 != 0xE2 {
                return None;
            }
            let version = b[1] >> 3 & 3;
            let slower = match version {
                3 => 1,
                2 => 2,
                0 => 4,
                _ => return None,
            };
            let rate = RATES.get(usize::from(b[2] >> 2 & 3))? / slower;
            let bits = *if version == 3 { BIG } else { SMALL }.get(usize::from(b[2] >> 4))?;
            let samples = if version == 3 { 1152 } else { 576 };
            let len = samples as usize / 8 * bits * 1000 / rate as usize + usize::from(b[2] >> 1 & 1);
            let format = Format {
                rate,
                channels: if b[3] >> 6 == 3 { 1 } else { 2 },
                ..Format::new(codec, Vec::new())
            };
            (bits > 0).then_some(Frame {
                len,
                head: 0,
                samples,
                rate,
                format,
            })
        }
        Codec::Ac3 => {
            const BITS: [usize; 19] = [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
            ];
            let b: &[u8; 7] = b.first_chunk()?;
            if b[..2] != [0x0B, 0x77] || b[5] >> 3 > 10 {
                return None;
            }
            let bits = *BITS.get(usize::from(b[4] >> 1 & 31))?;
            let (rate, len) = match b[4] >> 6 {
                0 => (48000, bits * 4),
                1 => (44100, 2 * (bits * 96000 / 44100 + usize::from(b[4] & 1))),
                2 => (32000, bits * 6),
                _ => return None,
            };
            let mode = b[6] >> 5;
            let mut at = 3;
            if mode & 1 == 1 && mode != 1 {
                at += 2;
            }
            if mode & 4 != 0 || mode == 2 {
                at += 2;
            }
            let bass = if at < 8 { b[6] >> (7 - at) & 1 } else { 0 };
            let channels = [2, 1, 2, 3, 3, 4, 4, 5][usize::from(mode)] + u16::from(bass);
            let packed = u32::from(b[4] >> 6) << 22
                | u32::from(b[5] >> 3) << 17
                | u32::from(b[5] & 7) << 14
                | u32::from(mode) << 11
                | u32::from(bass) << 10
                | u32::from(b[4] >> 1 & 31) << 5;
            let format = Format {
                rate,
                channels,
                ..Format::new(codec, packed.to_be_bytes()[1..].to_vec())
            };
            Some(Frame {
                len,
                head: 0,
                samples: 1536,
                rate,
                format,
            })
        }
        _ => None,
    }
}

fn tag(b: &[u8]) -> Option<usize> {
    let b: &[u8; 10] = b.first_chunk()?;
    let size = b[6..].iter().fold(0, |n, b| n << 7 | usize::from(b & 0x7F));
    b.starts_with(b"ID3").then_some(10 + size)
}

fn clock(tag: &[u8]) -> Option<f64> {
    const NAME: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
    let at = tag.windows(NAME.len()).position(|w| w == NAME)? + NAME.len();
    let time: [u8; 8] = tag.get(at..at + 8)?.try_into().ok()?;
    Some((u64::from_be_bytes(time) & 0x1_FFFF_FFFF) as f64 / 90_000.0)
}

pub struct Bare {
    file: BufReader<File>,
    buffer: Vec<u8>,
    at: usize,
    codec: Codec,
    track: [Track; 1],
    time: i64,
    has_clock: bool,
}

impl Bare {
    pub fn open(file: File, start: &[u8]) -> Result<Option<Bare>> {
        let mut at = 0;
        let mut first = None;
        while let Some(n) = start.get(at..).and_then(tag) {
            if first.is_none() {
                first = start.get(at..(at + n).min(start.len())).and_then(clock);
            }
            at += n;
        }
        let found = match start.get(at..) {
            None => Some(Codec::Mp3),
            Some(rest) => [Codec::Aac, Codec::Mp3, Codec::Ac3]
                .into_iter()
                .find(|c| frame(*c, rest).is_some_and(|f| rest.len() <= f.len || frame(*c, &rest[f.len..]).is_some())),
        };
        let Some(codec) = found else { return Ok(None) };
        let mut bare = Bare {
            file: BufReader::with_capacity(256 << 10, file),
            buffer: Vec::new(),
            at: 0,
            codec,
            track: [Track {
                kind: Kind::Sound,
                scale: 1,
                language: None,
                formats: Vec::new(),
            }],
            time: 0,
            has_clock: first.is_some(),
        };
        let Some(f) = bare.find()? else { return Ok(None) };
        bare.track[0].scale = f.rate;
        bare.track[0].formats.push(f.format);
        bare.time = (first.unwrap_or(0.0) * f64::from(f.rate)).round() as i64;
        Ok(Some(bare))
    }

    fn fill(&mut self, n: usize) -> Result<bool> {
        if self.buffer.len() - self.at < n {
            self.buffer.drain(..self.at);
            self.at = 0;
            let more = n.max(64 << 10) as u64;
            self.file.by_ref().take(more).read_to_end(&mut self.buffer)?;
        }
        Ok(self.buffer.len() - self.at >= n)
    }

    fn find(&mut self) -> Result<Option<Frame>> {
        loop {
            self.fill(16)?;
            let here = &self.buffer[self.at..];
            if here.len() < 7 {
                return Ok(None);
            }
            if let Some(n) = tag(here) {
                if !self.fill(n)? {
                    return Ok(None);
                }
                self.at += n;
            } else if let Some(f) = frame(self.codec, here) {
                return Ok(self.fill(f.len)?.then_some(f));
            } else {
                self.at += 1;
            }
        }
    }
}

impl Source for Bare {
    fn tracks(&self) -> &[Track] {
        &self.track
    }

    fn has_common_clock(&self) -> bool {
        self.has_clock
    }

    fn next(&mut self) -> Result<Option<Packet>> {
        let Some(f) = self.find()? else { return Ok(None) };
        let data = self.buffer[self.at + f.head..self.at + f.len].to_vec();
        self.at += f.len;
        let time = self.time;
        self.time += i64::from(f.samples);
        Ok(Some(Packet {
            track: 0,
            dts: time,
            pts: time,
            duration: f.samples,
            key: true,
            format: 0,
            data,
        }))
    }
}

pub struct Mp3Out {
    file: BufWriter<File>,
    samples: u64,
    rate: u32,
}

impl Mp3Out {
    pub fn new(file: File, header: &Header) -> Result<Mp3Out> {
        let track = &header.tracks[0];
        if track.codec() != Codec::Mp3 {
            return Err(Error::Unknown(format!("{:?} in an MP3 file", track.codec())));
        }
        let mut file = BufWriter::with_capacity(1 << 20, file);
        file.write_all(&id3(header.title, header.about))?;
        Ok(Mp3Out {
            file,
            samples: 0,
            rate: track.formats[0].rate.max(1),
        })
    }
}

/// An ID3v2.4 tag
pub fn id3(title: &str, about: &About) -> Vec<u8> {
    let size = |n: usize| [21, 14, 7, 0].map(|s| (n >> s) as u8 & 0x7F);
    let frame = |name: &[u8; 4], body: &[u8]| [name, &size(body.len())[..], &[0, 0], body].concat();
    let text = |name: &[u8; 4], text: &str| frame(name, &[&[3], shortened(text, 4000).as_bytes()].concat());
    let mut all = text(b"TIT2", title);
    if let Some(artist) = &about.artist {
        all.extend(text(b"TPE1", artist));
    }
    let chapters = &about.chapters[..about.chapters.len().min(255)];
    if !chapters.is_empty() {
        let mut list = vec![b't', b'o', b'c', 0, 3, chapters.len() as u8];
        (0..chapters.len()).for_each(|i| list.extend(format!("c{i}\0").bytes()));
        all.extend(frame(b"CTOC", &list));
    }
    for (i, c) in chapters.iter().enumerate() {
        let mut b = format!("c{i}\0").into_bytes();
        b.extend((c.start as u32).to_be_bytes());
        b.extend((c.end as u32).to_be_bytes());
        b.extend([0xFF; 8]);
        b.extend(text(b"TIT2", &c.title));
        all.extend(frame(b"CHAP", &b));
    }
    if let Some(cover) = &about.cover {
        let kind = if is_png(cover) { "image/png" } else { "image/jpeg" };
        all.extend(frame(b"APIC", &[&[3], kind.as_bytes(), &[0, 3, 0], cover].concat()));
    }
    [b"ID3\x04\0\0", &size(all.len())[..], &all].concat()
}

impl Sink for Mp3Out {
    fn write(&mut self, p: &Packet) -> Result<()> {
        self.samples += frame(Codec::Mp3, &p.data).map_or(0, |f| f.samples.into());
        Ok(self.file.write_all(&p.data)?)
    }

    fn finish(mut self: Box<Self>) -> Result<f64> {
        self.file.flush()?;
        Ok(self.samples as f64 / f64::from(self.rate))
    }
}
