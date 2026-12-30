//! Matroska and WebM writer.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use crate::codec::{Codec, Format};
use crate::mkv_in as id;
use crate::subtitles::Cue;
use crate::{Chapter, Container, Error, Header, Kind, Packet, Result, Sink, is_png, three_letters};

const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const VOID: u32 = 0xEC;
const DURATION: u32 = 0x4489;
const TITLE: u32 = 0x7BA9;
const MUXING_APP: u32 = 0x4D80;
const WRITING_APP: u32 = 0x5741;
const TRACK_NAME: u32 = 0x536E;
const FLAG_LACING: u32 = 0x9C;
const FLAG_DEFAULT: u32 = 0x88;
const CHAPTERS: u32 = 0x1043_A770;
const ATTACHMENTS: u32 = 0x1941_A469;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER: u32 = 0xF1;

/// Space reserved for the seek head, which is written at the end.
const SEEK_ROOM: usize = 128;
/// Milliseconds. Block times are 16-bit offsets within the cluster.
const LONGEST_CLUSTER: i64 = 5000;
const BIGGEST_CLUSTER: usize = 5 << 20;

pub fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let mut e = head(id, body.len());
    e.extend(body);
    e
}

fn head(id: u32, size: usize) -> Vec<u8> {
    let mut e: Vec<u8> = id.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
    let bytes = (1..8).find(|n| (size as u64) < (1 << (7 * n)) - 1).unwrap_or(8);
    e.extend(&(1 << (7 * bytes) | size as u64).to_be_bytes()[8 - bytes as usize..]);
    e
}

fn number(id: u32, n: u64) -> Vec<u8> {
    let bytes: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
    element(id, if bytes.is_empty() { &[0] } else { &bytes })
}

fn text(id: u32, t: &str) -> Vec<u8> {
    element(id, t.as_bytes())
}

fn float(id: u32, f: f64) -> Vec<u8> {
    element(id, &f.to_be_bytes())
}

pub struct Matroska {
    file: BufWriter<File>,
    at: u64,
    segment: u64,
    duration_at: u64,
    /// The parts at the start of the file and their positions
    parts: Vec<(u32, u64)>,
    scales: Vec<u32>,
    kinds: Vec<Kind>,
    cluster: Option<(i64, Vec<u8>)>,
    index: Vec<(i64, usize, u64)>,
    subtitles: Vec<(usize, std::vec::IntoIter<Cue>, Option<Cue>)>,
    is_webm: bool,
    end: i64,
}

impl Matroska {
    pub fn new(file: File, header: &Header, container: Container) -> Result<Matroska> {
        let web = |c: Codec| matches!(c, Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis);
        // WebM files cannot contain a cover.
        let cover = header.about.cover.as_ref().filter(|_| container == Container::Matroska);
        let is_webm = cover.is_none() && header.tracks.iter().all(|t| web(t.codec()));
        let mut ebml = Vec::new();
        for (id, n) in [(0x4286, 1), (0x42F7, 1), (0x42F2, 4), (0x42F3, 8)] {
            ebml.extend(number(id, n));
        }
        ebml.extend(text(0x4282, if is_webm { "webm" } else { "matroska" }));
        ebml.extend(number(0x4287, 4));
        ebml.extend(number(0x4285, 2));
        let mut out = element(id::EBML, &ebml);
        out.extend(id::SEGMENT.to_be_bytes());
        out.extend([1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        let segment = out.len() as u64;
        out.extend(element(VOID, &[0; SEEK_ROOM - 2]));

        let at = out.len() as u64;
        let mut info = number(id::TIMESTAMP_SCALE, 1_000_000);
        let app = concat!("qldm-mux ", env!("CARGO_PKG_VERSION"));
        info.extend([text(TITLE, header.title), text(MUXING_APP, app), text(WRITING_APP, app)].concat());
        info.extend(float(DURATION, 0.0));
        out.extend(element(id::INFO, &info));
        let duration_at = out.len() as u64 - 8;

        let tracks_at = out.len() as u64;
        let mut tracks = Vec::new();
        for (i, t) in header.tracks.iter().enumerate() {
            if t.formats.len() > 1 {
                return Err(Error::Unknown("a stream that changes its format on the way".into()));
            }
            let n = i as u64 + 1;
            let mut e = [number(id::TRACK_NUMBER, n), number(id::TRACK_UID, n)].concat();
            e.extend(number(id::TRACK_TYPE, if t.kind == Kind::Picture { 1 } else { 2 }));
            e.extend(number(FLAG_LACING, 0));
            let language = t.language.as_deref().map_or("und".into(), three_letters);
            e.extend(text(id::LANGUAGE, &language));
            e.extend(match &t.formats[0].matroska {
                Some(raw) => raw.clone(),
                None => description(&t.formats[0]),
            });
            tracks.extend(element(id::TRACK_ENTRY, &e));
        }
        let mut subtitles = Vec::new();
        for (i, s) in header.subtitles.iter().enumerate() {
            let n = header.tracks.len() + i + 1;
            let mut e = [number(id::TRACK_NUMBER, n as u64), number(id::TRACK_UID, n as u64)].concat();
            e.extend(
                [
                    number(id::TRACK_TYPE, 17),
                    number(FLAG_LACING, 0),
                    number(FLAG_DEFAULT, 0),
                ]
                .concat(),
            );
            e.extend(text(id::LANGUAGE, &three_letters(&s.language)));
            e.extend(text(id::LANGUAGE_BCP47, &s.language));
            e.extend(text(TRACK_NAME, &s.name));
            e.extend(text(
                id::CODEC_ID,
                if is_webm { "D_WEBVTT/SUBTITLES" } else { "S_TEXT/UTF8" },
            ));
            tracks.extend(element(id::TRACK_ENTRY, &e));
            let mut cues = s.cues.clone().into_iter();
            let first = cues.next();
            subtitles.push((n, cues, first));
        }
        out.extend(element(id::TRACKS, &tracks));
        let mut parts = vec![(id::INFO, at - segment), (id::TRACKS, tracks_at - segment)];
        if !header.about.chapters.is_empty() {
            parts.push((CHAPTERS, out.len() as u64 - segment));
            out.extend(chapters(&header.about.chapters));
        }
        if let Some(cover) = cover {
            parts.push((ATTACHMENTS, out.len() as u64 - segment));
            out.extend(attachment(cover));
        }
        let mut file = BufWriter::with_capacity(1 << 20, file);
        file.write_all(&out)?;
        Ok(Matroska {
            file,
            at: out.len() as u64,
            segment,
            duration_at,
            parts,
            scales: header.tracks.iter().map(|t| t.scale).collect(),
            kinds: header.tracks.iter().map(|t| t.kind).collect(),
            cluster: None,
            index: Vec::new(),
            subtitles,
            is_webm,
            end: 0,
        })
    }

    fn close_cluster(&mut self) -> Result<()> {
        if let Some((time, blocks)) = self.cluster.take() {
            let mut c = number(id::TIMESTAMP, time as u64);
            c.extend(blocks);
            let c = element(id::CLUSTER, &c);
            self.file.write_all(&c)?;
            self.at += c.len() as u64;
        }
        Ok(())
    }

    fn write_subtitles(&mut self, until: i64) -> Result<()> {
        for i in 0..self.subtitles.len() {
            while let Some(cue) = self.subtitles[i].2.take_if(|c| c.start as i64 <= until) {
                let n = self.subtitles[i].0;
                let start = cue.start as i64;
                let time = self.cluster.as_ref().map_or(start, |c| c.0);
                if self.cluster.is_none() || !(-30_000..30_000).contains(&(start - time)) {
                    self.close_cluster()?;
                    self.cluster = Some((start, Vec::new()));
                }
                let time = self.cluster.as_ref().map_or(start, |c| c.0);
                let body = if self.is_webm {
                    format!("\n\n{}", cue.text)
                } else {
                    cue.text
                };
                let mut block = vec![0x80 | n as u8];
                block.extend(((start - time) as i16).to_be_bytes());
                block.push(0);
                block.extend(body.as_bytes());
                let mut group = element(id::BLOCK, &block);
                group.extend(number(id::BLOCK_DURATION, cue.end.saturating_sub(cue.start)));
                if let Some(c) = &mut self.cluster {
                    c.1.extend(element(id::BLOCK_GROUP, &group));
                }
                self.end = self.end.max(cue.end as i64);
                self.subtitles[i].2 = self.subtitles[i].1.next();
            }
        }
        Ok(())
    }
}

fn chapters(all: &[Chapter]) -> Vec<u8> {
    let mut edition = Vec::new();
    for (i, c) in all.iter().enumerate() {
        let shown = [text(0x85, &c.title), text(0x437C, "und")].concat();
        let atom = [
            number(0x73C4, i as u64 + 1),
            number(0x91, c.start * 1_000_000),
            number(0x92, c.end * 1_000_000),
            element(0x80, &shown),
        ];
        edition.extend(element(0xB6, &atom.concat()));
    }
    element(CHAPTERS, &element(0x45B9, &edition))
}

fn attachment(cover: &[u8]) -> Vec<u8> {
    let (name, kind) = if is_png(cover) {
        ("cover.png", "image/png")
    } else {
        ("cover.jpg", "image/jpeg")
    };
    let file = [
        text(0x466E, name),
        text(0x4660, kind),
        element(0x465C, cover),
        number(0x46AE, 1),
    ];
    element(ATTACHMENTS, &element(0x61A7, &file.concat()))
}

fn description(f: &Format) -> Vec<u8> {
    let mut e = text(id::CODEC_ID, f.codec.matroska_name());
    if !f.config.is_empty() && f.codec != Codec::Vp9 {
        e.extend(element(id::CODEC_PRIVATE, &f.config));
    }
    match f.codec.kind() {
        Kind::Picture => {
            let size = [number(id::WIDTH, f.width.into()), number(id::HEIGHT, f.height.into())];
            e.extend(element(id::VIDEO, &size.concat()));
        }
        Kind::Sound => {
            let sound = [float(id::RATE, f.rate.into()), number(id::CHANNELS, f.channels.into())];
            e.extend(element(id::AUDIO, &sound.concat()));
        }
    }
    if f.codec == Codec::Opus {
        // Pre-roll and pre-skip (RFC 7845)
        let skip = f
            .config
            .get(10..12)
            .map_or(0, |b| u64::from(b[0]) | u64::from(b[1]) << 8);
        e.extend(number(0x56AA, skip * 1_000_000_000 / 48_000));
        e.extend(number(0x56BB, 80_000_000));
    }
    e
}

impl Sink for Matroska {
    fn write(&mut self, p: &Packet) -> Result<()> {
        let scale = i128::from(self.scales[p.track]);
        let ms = |n: i64| ((i128::from(n) * 1000 + scale / 2).div_euclid(scale)) as i64;
        if self.kinds[p.track] == Kind::Sound && ms(p.pts) < -100 {
            return Ok(());
        }
        let time = ms(p.pts).max(0);
        self.write_subtitles(time)?;
        let is_picture = self.kinds[p.track] == Kind::Picture;
        let begins = (is_picture && p.key) || !self.kinds.contains(&Kind::Picture);
        let full = self.cluster.as_ref().is_none_or(|(t, blocks)| {
            let long = time - t;
            blocks.len() > BIGGEST_CLUSTER || !(-30_000..30_000).contains(&long) || (begins && long > LONGEST_CLUSTER)
        });
        if full {
            self.close_cluster()?;
            self.cluster = Some((time, Vec::new()));
        }
        if begins && self.index.last().is_none_or(|i| time - i.0 >= 500) {
            self.index.push((time, p.track + 1, self.at - self.segment));
        }
        let Some((start, blocks)) = &mut self.cluster else {
            return Ok(());
        };
        blocks.extend(head(id::SIMPLE_BLOCK, p.data.len() + 4));
        blocks.push(0x80 | (p.track as u8 + 1));
        blocks.extend(((time - *start) as i16).to_be_bytes());
        blocks.push(if p.key { 0x80 } else { 0 });
        blocks.extend(&p.data);
        self.end = self.end.max(ms(p.pts + i64::from(p.duration)));
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<f64> {
        self.write_subtitles(i64::MAX)?;
        self.close_cluster()?;
        let cues_at = self.at - self.segment;
        let mut cues = Vec::new();
        for (time, track, cluster) in &self.index {
            let mut c = number(CUE_TIME, *time as u64);
            let place = [number(CUE_TRACK, *track as u64), number(CUE_CLUSTER, *cluster)].concat();
            c.extend(element(CUE_POSITIONS, &place));
            cues.extend(element(CUE_POINT, &c));
        }
        let cues = element(CUES, &cues);
        self.file.write_all(&cues)?;
        self.at += cues.len() as u64;

        self.file.seek(SeekFrom::Start(self.segment - 7))?;
        let size = (self.at - self.segment).to_be_bytes();
        self.file.write_all(&size[1..])?;
        let mut seeks = Vec::new();
        for (id, at) in self.parts.iter().copied().chain([(CUES, cues_at)]) {
            let s = [element(SEEK_ID, &id.to_be_bytes()), number(SEEK_POSITION, at)].concat();
            seeks.extend(element(SEEK, &s));
        }
        let mut seeks = element(SEEK_HEAD, &seeks);
        seeks.extend(element(VOID, &vec![0; SEEK_ROOM - seeks.len() - 2]));
        self.file.write_all(&seeks)?;
        self.file.seek(SeekFrom::Start(self.duration_at))?;
        self.file.write_all(&(self.end as f64).to_be_bytes())?;
        self.file.flush()?;
        Ok(self.end as f64 / 1000.0)
    }
}
