//! Common interface for file, video and torrent downloads.

use std::path::{Path, PathBuf};

use qldm_engine::{Download, Phase, Segment, Server};
use qldm_ipc::video::Step;
use qldm_video::Job;

#[derive(Clone)]
pub enum Work {
    File(Download),
    Video(Job),
    Torrent(qldm_torrent::Job),
}

pub struct Status {
    pub phase: Phase,
    pub total: Option<u64>,
    pub about: bool,
    pub done: u64,
    pub speed: u64,
    pub connections: usize,
    pub resumable: bool,
    pub may_pass: bool,
    pub content_type: Option<String>,
    pub segments: Vec<Segment>,
    pub step: Option<Step>,
    pub note: Option<String>,
    pub server: Option<Server>,
}

impl Work {
    pub fn status(&self) -> Status {
        match self {
            Work::File(d) => {
                let s = d.status();
                Status {
                    phase: s.phase,
                    total: s.total,
                    about: false,
                    done: s.done,
                    speed: s.speed,
                    connections: s.connections,
                    resumable: s.resumable,
                    may_pass: s.may_pass,
                    content_type: s.content_type,
                    segments: s.segments,
                    step: None,
                    note: None,
                    server: Some(s.server).filter(|s| !s.host.is_empty()),
                }
            }
            Work::Video(j) => {
                let s = j.status();
                let content_type = match &s.phase {
                    Phase::Done(file) => type_of(file),
                    _ => None,
                };
                Status {
                    phase: s.phase,
                    total: s.total,
                    about: s.about,
                    done: s.done,
                    speed: s.speed,
                    connections: s.connections,
                    resumable: true,
                    may_pass: s.may_pass,
                    content_type: content_type.map(Into::into),
                    segments: s.segments,
                    step: s.step,
                    note: s.note,
                    server: s.server,
                }
            }
            Work::Torrent(t) => {
                let s = t.status();
                Status {
                    phase: s.phase,
                    total: s.total,
                    about: false,
                    done: s.done,
                    speed: s.speed,
                    connections: s.peers,
                    resumable: true,
                    may_pass: s.may_pass,
                    content_type: None,
                    segments: s.segments,
                    step: (s.step == Some(qldm_torrent::Step::Looking)).then_some(Step::Looking),
                    note: None,
                    server: None,
                }
            }
        }
    }

    pub fn is_known(&self) -> bool {
        match self {
            Work::File(d) => d.status().total.is_some(),
            Work::Video(j) => j.target().is_some(),
            Work::Torrent(t) => t.target().is_some(),
        }
    }

    pub fn target(&self) -> Option<PathBuf> {
        match self {
            Work::File(d) => d.target(),
            Work::Video(j) => j.target(),
            Work::Torrent(t) => t.target(),
        }
    }

    pub fn resume(&self) {
        match self {
            Work::File(d) => d.resume(),
            Work::Video(j) => j.resume(),
            Work::Torrent(t) => t.resume(),
        }
    }

    pub fn pause(&self) {
        match self {
            Work::File(d) => d.pause(),
            Work::Video(j) => j.pause(),
            Work::Torrent(t) => t.pause(),
        }
    }

    pub fn cancel(&self) {
        match self {
            Work::File(d) => d.cancel(),
            Work::Video(j) => j.cancel(),
            Work::Torrent(t) => t.cancel(),
        }
    }

    pub fn wait(&self) -> Phase {
        match self {
            Work::File(d) => d.wait().phase,
            Work::Video(j) => j.wait().phase,
            Work::Torrent(t) => t.wait().phase,
        }
    }

    pub fn set_limit(&self, rate: u32) {
        match self {
            Work::File(d) => d.set_limit(rate),
            Work::Video(j) => j.set_limit(rate),
            Work::Torrent(t) => t.set_limit(rate),
        }
    }
}

impl Work {
    pub fn torrent(&self) -> Option<&qldm_torrent::Job> {
        match self {
            Work::Torrent(t) => Some(t),
            _ => None,
        }
    }
}

fn type_of(file: &Path) -> Option<&'static str> {
    let ext = file.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "opus" | "ogg" => "audio/ogg",
        _ => return None,
    })
}
