//! Reads and writes media containers (MP4, Matroska/WebM, MPEG-TS, Ogg) without re-encoding.

#![forbid(unsafe_code)]

mod bytes;
mod codec;
mod frames;
mod mkv_in;
mod mkv_out;
mod mp4_in;
mod mp4_out;
mod ogg_out;
pub mod subtitles;
mod timeline;
mod ts_in;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub use codec::Codec;
use codec::Format;

#[derive(Debug)]
pub enum Error {
    Stopped,
    Protected,
    Unknown(String),
    Damaged(&'static str),
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        match e.kind() {
            io::ErrorKind::UnexpectedEof => Error::Damaged("unexpected end of file"),
            _ => Error::Io(e),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Stopped => write!(f, "stopped"),
            Error::Protected => write!(f, "this video is DRM-protected"),
            Error::Unknown(what) => write!(f, "{what} is not supported"),
            Error::Damaged(why) => write!(f, "the file is damaged: {why}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Sound,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub kind: Kind,
    pub scale: u32,
    pub language: Option<String>,
    pub(crate) formats: Vec<Format>,
}

impl Track {
    pub fn codec(&self) -> Codec {
        self.formats[0].codec
    }
}

/// One encoded frame. Times are in seconds.
#[derive(Clone, Debug)]
pub struct Packet {
    pub track: usize,
    pub dts: i64,
    pub pts: i64,
    pub duration: u32,
    pub key: bool,
    pub format: usize,
    pub data: Vec<u8>,
}

pub trait Source {
    fn tracks(&self) -> &[Track];
    fn next(&mut self) -> Result<Option<Packet>>;
    fn has_common_clock(&self) -> bool {
        false
    }
}

pub(crate) const LONGEST_PACKET: u64 = 128 << 20;
pub(crate) const LONGEST_TABLE: u64 = 512 << 20;

pub fn open(path: &Path) -> Result<Box<dyn Source>> {
    let mut file = File::open(path)?;
    let mut start = Vec::new();
    file.by_ref().take(64 << 10).read_to_end(&mut start)?;
    file.seek(SeekFrom::Start(0))?;
    let kind = start.get(4..8).unwrap_or_default();
    if matches!(
        kind,
        b"ftyp" | b"styp" | b"moov" | b"sidx" | b"free" | b"skip" | b"mdat" | b"wide"
    ) {
        return Ok(Box::new(mp4_in::Mp4::open(file)?));
    }
    if start.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Ok(Box::new(mkv_in::Matroska::open(file)?));
    }
    if ts_in::looks_like_it(&start) {
        return Ok(Box::new(ts_in::Transport::open(file)?));
    }
    if let Some(sound) = frames::Bare::open(file, &start)? {
        return Ok(Box::new(sound));
    }
    Err(Error::Unknown("this file type".into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Mp4,
    M4a,
    WebM,
    Matroska,
    Opus,
    Mp3,
}

impl Container {
    pub fn by_ending(ext: &str) -> Option<Container> {
        Some(match ext {
            "mp4" => Container::Mp4,
            "m4a" => Container::M4a,
            "webm" => Container::WebM,
            "mkv" => Container::Matroska,
            "opus" => Container::Opus,
            "mp3" => Container::Mp3,
            _ => return None,
        })
    }
}

pub struct Order {
    pub files: Vec<PathBuf>,
    pub only_sound: bool,
    pub subtitles: Vec<SubtitleFile>,
    pub container: Container,
    pub title: String,
    pub to: PathBuf,
}

pub struct SubtitleFile {
    pub path: PathBuf,
    pub language: String,
    pub name: String,
}

pub(crate) struct Header<'a> {
    pub tracks: &'a [Track],
    pub subtitles: &'a [Subtitles],
    pub title: &'a str,
}

pub(crate) struct Subtitles {
    pub language: String,
    pub name: String,
    pub cues: Vec<subtitles::Cue>,
}

pub(crate) trait Sink {
    fn add_format(&mut self, _track: usize, _format: &Format) -> Result<()> {
        Err(Error::Unknown("a format change within the stream".into()))
    }
    fn write(&mut self, packet: &Packet) -> Result<()>;
    fn finish(self: Box<Self>) -> Result<f64>;
}

struct Input {
    source: Box<dyn Source>,
    becomes: Vec<Option<usize>>,
    scales: Vec<u32>,
    ahead: Option<Packet>,
    start: f64,
}

impl Input {
    fn advance(&mut self) -> Result<()> {
        loop {
            self.ahead = self.source.next()?;
            match &self.ahead {
                Some(p) if self.becomes[p.track].is_none() => {}
                _ => return Ok(()),
            }
        }
    }

    fn time(&self) -> f64 {
        let at = |p: &Packet| p.dts as f64 / self.scales[p.track] as f64 - self.start;
        self.ahead.as_ref().map_or(f64::INFINITY, at)
    }
}

/// Merges the inputs into one file and returns its duration in seconds.
pub fn join(order: &Order, stopped: &dyn Fn() -> bool) -> Result<f64> {
    let mut inputs = Vec::new();
    let mut tracks: Vec<Track> = Vec::new();
    let mut has_picture = order.only_sound;
    for path in &order.files {
        let source = open(path)?;
        let all = source.tracks();
        let mut becomes = vec![None; all.len()];
        let mut take = |i: usize| {
            becomes[i] = Some(tracks.len());
            tracks.push(all[i].clone());
        };
        let picture = all
            .iter()
            .position(|t| t.kind == Kind::Picture)
            .filter(|_| !has_picture);
        if let Some(i) = picture {
            has_picture = true;
            take(i);
        }
        if (picture.is_none() || order.files.len() == 1)
            && let Some(i) = all.iter().position(|t| t.kind == Kind::Sound)
        {
            take(i);
        }
        inputs.push(Input {
            scales: all.iter().map(|t| t.scale).collect(),
            becomes,
            ahead: None,
            start: 0.0,
            source,
        });
    }
    if tracks.is_empty() {
        return Err(Error::Damaged(if order.only_sound {
            "no audio track found"
        } else {
            "no video or audio track found"
        }));
    }
    for input in &mut inputs {
        input.advance()?;
        let first = |p: &Packet| p.pts as f64 / input.scales[p.track] as f64;
        input.start = input.ahead.as_ref().map_or(0.0, first).max(0.0);
        if !input.source.has_common_clock() && input.start < 1.0 {
            input.start = 0.0;
        }
    }
    let first = inputs.iter().map(|i| i.start).fold(f64::INFINITY, f64::min);
    let last = inputs.iter().map(|i| i.start).fold(0.0, f64::max);
    if last - first < 10.0 {
        inputs.iter_mut().for_each(|i| i.start = first);
    }

    let mut subs = Vec::new();
    for s in &order.subtitles {
        let cues = subtitles::parse(&String::from_utf8_lossy(&std::fs::read(&s.path)?));
        subs.push(Subtitles {
            language: s.language.clone(),
            name: s.name.clone(),
            cues,
        });
    }
    let header = Header {
        tracks: &tracks,
        subtitles: &subs,
        title: &order.title,
    };
    let file = File::create(&order.to)?;
    let mut sink: Box<dyn Sink> = match order.container {
        Container::Mp4 | Container::M4a => Box::new(mp4_out::Mp4::new(file, &header, order.container)?),
        Container::WebM | Container::Matroska => Box::new(mkv_out::Matroska::new(file, &header)?),
        Container::Opus => Box::new(ogg_out::Opus::new(file, &header)?),
        Container::Mp3 => Box::new(frames::Mp3Out::new(file, &header)?),
    };
    let mut count = 0u32;
    let mut formats: Vec<usize> = tracks.iter().map(|t| t.formats.len()).collect();
    loop {
        let next = inputs
            .iter_mut()
            .filter(|i| i.ahead.is_some())
            .min_by(|a, b| a.time().total_cmp(&b.time()));
        let Some(input) = next else { break };
        if let Some(mut packet) = input.ahead.take() {
            let scale = input.scales[packet.track] as f64;
            let shift = (input.start * scale).round() as i64;
            packet.dts -= shift;
            packet.pts -= shift;
            let from = packet.track;
            packet.track = input.becomes[from].unwrap_or(0);
            while formats[packet.track] <= packet.format {
                let format = &input.source.tracks()[from].formats[formats[packet.track]];
                sink.add_format(packet.track, format)?;
                formats[packet.track] += 1;
            }
            sink.write(&packet)?;
        }
        input.advance()?;
        count = count.wrapping_add(1);
        if count.is_multiple_of(256) && stopped() {
            return Err(Error::Stopped);
        }
    }
    sink.finish()
}

pub(crate) fn three_letters(language: &str) -> String {
    const KNOWN: &str = "ar ara bg bul bn ben ca cat cs ces da dan de deu el ell en eng es spa et est fa fas fi fin fr fra he heb \
                         hi hin hr hrv hu hun id ind it ita ja jpn ko kor lt lit lv lav ms msa nl nld no nor pl pol pt por ro ron \
                         ru rus sk slk sl slv sr srp sv swe ta tam te tel th tha tr tur uk ukr ur urd vi vie zh zho";
    let short = language
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let known: Vec<&str> = KNOWN.split_whitespace().collect();
    let found = known.as_chunks::<2>().0.iter().find(|pair| pair[0] == short);
    match found {
        Some(pair) => pair[1].into(),
        None if short.len() == 3 && short.bytes().all(|b| b.is_ascii_lowercase()) => short,
        None => "und".into(),
    }
}
