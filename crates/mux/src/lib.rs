//! Reads and writes media containers (MP4, Matroska/WebM, MPEG-TS, Ogg) without re-encoding.

#![forbid(unsafe_code)]

mod bytes;
mod codec;
mod frames;
mod index;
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
pub use index::{Fragment, fragments, samples};
pub use mp4_in::Pieces;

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
    open_pieces(path, Pieces::default())
}

/// Opens a file of which only some pieces are there. They are supported for MP4 files.
fn open_pieces(path: &Path, pieces: Pieces) -> Result<Box<dyn Source>> {
    let mut file = File::open(path)?;
    let mut start = Vec::new();
    file.by_ref().take(64 << 10).read_to_end(&mut start)?;
    file.seek(SeekFrom::Start(0))?;
    let kind = start.get(4..8).unwrap_or_default();
    if matches!(
        kind,
        b"ftyp" | b"styp" | b"moov" | b"sidx" | b"free" | b"skip" | b"mdat" | b"wide"
    ) {
        return Ok(Box::new(mp4_in::Mp4::open(file, pieces)?));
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
    /// For each file that is not complete, the pieces that are there. Missing entries stand for complete files.
    pub pieces: Vec<Pieces>,
    pub only_sound: bool,
    pub subtitles: Vec<SubtitleFile>,
    pub container: Container,
    pub title: String,
    pub about: About,
    pub cut: Option<Cut>,
    pub to: PathBuf,
}

/// More about the content, for players and media libraries
#[derive(Clone, Debug, Default)]
pub struct About {
    pub artist: Option<String>,
    pub chapters: Vec<Chapter>,
    /// A JPEG or PNG picture
    pub cover: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    /// In milliseconds
    pub start: u64,
    pub end: u64,
    pub title: String,
}

/// The part of the video to write, in seconds
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    pub from: f64,
    pub to: f64,
    /// Where each file begins in the video. Missing ones begin at 0.
    pub bases: Vec<f64>,
}

pub(crate) fn is_png(picture: &[u8]) -> bool {
    picture.starts_with(b"\x89PNG")
}

/// Whether the data is a picture that can be a cover
pub fn is_cover(picture: &[u8]) -> bool {
    is_png(picture) || picture.starts_with(&[0xFF, 0xD8, 0xFF])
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
    pub about: &'a About,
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
    formats: Vec<std::rc::Rc<[Format]>>,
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

/// Sets the start of files that begin in the middle of a video, so that their times count from the start of the video.
fn place(inputs: &mut [Input], bases: &[f64]) {
    let mut common: Option<f64> = None;
    for (at, input) in inputs.iter_mut().enumerate() {
        let base = bases.get(at).copied().unwrap_or(0.0);
        let first = |p: &Packet| p.pts as f64 / f64::from(input.scales[p.track]);
        let start = input.ahead.as_ref().map_or(0.0, first) - base;
        input.start = start;
        if input.source.has_common_clock() {
            // The times of segments in playlists are rounded, those in the files are exact.
            let near = |to: &f64| (start - to).abs() < 1.0;
            input.start = Some(0.0).filter(near).or(common.filter(near)).unwrap_or(start);
            common = common.or(Some(input.start));
        }
    }
}

fn packets_end(p: &Packet, tracks: &[Track]) -> f64 {
    (p.pts + i64::from(p.duration)) as f64 / f64::from(tracks[p.track].scale)
}

/// The packets of all inputs in the order of their times
struct Merged<'a> {
    inputs: Vec<Input>,
    stopped: &'a dyn Fn() -> bool,
    count: u32,
}

/// A packet with the formats that are known for its track so far
type Next = (Packet, std::rc::Rc<[Format]>);

impl Merged<'_> {
    fn next(&mut self) -> Result<Option<Next>> {
        self.count = self.count.wrapping_add(1);
        if self.count.is_multiple_of(256) && (self.stopped)() {
            return Err(Error::Stopped);
        }
        let waiting = self.inputs.iter_mut().filter(|i| i.ahead.is_some());
        let Some(input) = waiting.min_by(|a, b| a.time().total_cmp(&b.time())) else {
            return Ok(None);
        };
        let Some(mut packet) = input.ahead.take() else {
            return Ok(None);
        };
        let from = packet.track;
        let shift = (input.start * f64::from(input.scales[from])).round() as i64;
        packet.dts -= shift;
        packet.pts -= shift;
        packet.track = input.becomes[from].unwrap_or(0);
        let all = &input.source.tracks()[from].formats;
        let known = &mut input.formats[from];
        if known.len() != all.len() {
            *known = all.as_slice().into();
        }
        let formats = known.clone();
        input.advance()?;
        Ok(Some((packet, formats)))
    }

    /// Leaves out what is before a time. Returns the packets from the last picture before it that can be shown on its
    /// own.
    fn skip_to(&mut self, from: f64, tracks: &[Track]) -> Result<Vec<Next>> {
        let has_picture = tracks.iter().any(|t| t.kind == Kind::Picture);
        let mut held: Vec<Next> = Vec::new();
        while let Some(next) = self.next()? {
            let track = &tracks[next.0.track];
            let time = next.0.pts as f64 / f64::from(track.scale);
            if time > from {
                held.push(next);
                break;
            }
            if next.0.key && (track.kind == Kind::Picture || !has_picture) {
                held.retain(|(p, _)| tracks[p.track].kind == Kind::Sound && packets_end(p, tracks) > time);
            }
            held.push(next);
        }
        Ok(held)
    }
}

/// Merges the inputs into one file and returns its duration in seconds.
pub fn join(order: &Order, stopped: &dyn Fn() -> bool) -> Result<f64> {
    let mut inputs = Vec::new();
    let mut tracks: Vec<Track> = Vec::new();
    let mut has_picture = order.only_sound;
    for (at, path) in order.files.iter().enumerate() {
        let source = open_pieces(path, order.pieces.get(at).cloned().unwrap_or_default())?;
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
            formats: vec![[].into(); all.len()],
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
    let bases: &[f64] = order.cut.as_ref().map_or(&[], |c| &c.bases);
    if bases.iter().any(|b| *b > 0.0) {
        place(&mut inputs, bases);
    } else {
        let first = inputs.iter().map(|i| i.start).fold(f64::INFINITY, f64::min);
        let last = inputs.iter().map(|i| i.start).fold(0.0, f64::max);
        if last - first < 10.0 {
            inputs.iter_mut().for_each(|i| i.start = first);
        }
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
    let mut packets = Merged {
        inputs,
        stopped,
        count: 0,
    };
    let mut about = order.about.clone();
    let mut held = Vec::new();
    let mut end = f64::INFINITY;
    if let Some(cut) = &order.cut {
        // Players skip the start of an MP4 file up to a time. Other files start with a picture that can be shown.
        let can_skip = matches!(order.container, Container::Mp4 | Container::M4a);
        held = packets.skip_to(cut.from, &tracks)?;
        let times = held
            .iter()
            .map(|(p, _)| p.pts as f64 / f64::from(tracks[p.track].scale));
        let first = times.filter(|_| !can_skip).fold(cut.from, f64::min);
        let zero = first.max(0.0);
        for input in &mut packets.inputs {
            input.start += zero;
        }
        for (p, _) in &mut held {
            let shift = (zero * f64::from(tracks[p.track].scale)).round() as i64;
            (p.dts, p.pts) = (p.dts - shift, p.pts - shift);
        }
        end = cut.to - zero;
        let shift = (zero * 1000.0) as u64;
        let last = (cut.to.max(0.0) * 1000.0) as u64;
        let moved = |start: u64, end: u64| {
            let is_in = end > shift && start < last;
            is_in.then(|| (start.saturating_sub(shift), end.min(last).saturating_sub(shift)))
        };
        about.chapters.retain_mut(|c| {
            let new = moved(c.start, c.end);
            (c.start, c.end) = new.unwrap_or_default();
            new.is_some()
        });
        for s in &mut subs {
            s.cues.retain_mut(|c| {
                let new = moved(c.start, c.end);
                (c.start, c.end) = new.unwrap_or_default();
                new.is_some()
            });
        }
    }
    let header = Header {
        tracks: &tracks,
        subtitles: &subs,
        title: &order.title,
        about: &about,
    };
    let file = File::create(&order.to)?;
    let mut sink: Box<dyn Sink> = match order.container {
        Container::Mp4 | Container::M4a => Box::new(mp4_out::Mp4::new(file, &header, order.container)?),
        Container::WebM | Container::Matroska => Box::new(mkv_out::Matroska::new(file, &header, order.container)?),
        Container::Opus => Box::new(ogg_out::Opus::new(file, &header)?),
        Container::Mp3 => Box::new(frames::Mp3Out::new(file, &header)?),
    };
    let mut written: Vec<usize> = tracks.iter().map(|t| t.formats.len()).collect();
    let mut held = held.into_iter();
    loop {
        let next = match held.next() {
            Some(packet) => Some(packet),
            None => packets.next()?,
        };
        let Some((packet, formats)) = next else { break };
        let scale = f64::from(tracks[packet.track].scale);
        // In some files, the sound comes after the pictures of the same time.
        if order.cut.is_some() && tracks[packet.track].kind == Kind::Sound && packets_end(&packet, &tracks) <= 0.0 {
            continue;
        }
        if packet.dts as f64 / scale >= end {
            // The other tracks may be a little behind.
            if packet.dts as f64 / scale >= end + 5.0 {
                break;
            }
            continue;
        }
        while written[packet.track] <= packet.format {
            sink.add_format(packet.track, &formats[written[packet.track]])?;
            written[packet.track] += 1;
        }
        sink.write(&packet)?;
    }
    sink.finish()
}

/// The start of a text with at most the given number of bytes
pub(crate) fn shortened(text: &str, most: usize) -> &str {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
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
