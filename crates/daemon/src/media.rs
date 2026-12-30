//! Reads the file of a download, also while it is downloaded.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use qldm_engine::{Download, Phase};
use qldm_torrent::Stream;

pub struct Media {
    pub name: String,
    pub size: Option<u64>,
    data: Data,
}

enum Data {
    Whole(File),
    Part(Download, File),
    Torrent(Stream),
}

pub enum Got {
    Data(usize),
    /// Not downloaded yet
    Nothing,
    End,
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn read_at(file: &mut File, at: u64, buffer: &mut [u8]) -> io::Result<usize> {
    file.seek(SeekFrom::Start(at))?;
    file.read(buffer)
}

impl Media {
    pub fn whole(path: &Path) -> io::Result<Media> {
        let file = File::open(path)?;
        let about = file.metadata()?;
        if !about.is_file() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        Ok(Media {
            name: name_of(path),
            size: Some(about.len()),
            data: Data::Whole(file),
        })
    }

    /// Returns `None` as long as nothing is known about the file.
    pub fn part(d: &Download) -> io::Result<Option<Media>> {
        let (Some(target), Some(path)) = (d.target(), d.file()) else {
            return Ok(None);
        };
        let Ok(file) = File::open(path) else { return Ok(None) };
        Ok(Some(Media {
            name: name_of(&target),
            size: d.status().total,
            data: Data::Part(d.clone(), file),
        }))
    }

    pub fn torrent(stream: Stream, name: &Path, size: u64) -> Media {
        Media {
            name: name_of(name),
            size: Some(size),
            data: Data::Torrent(stream),
        }
    }

    pub fn read_at(&mut self, at: u64, buffer: &mut [u8]) -> io::Result<Got> {
        let read = match &mut self.data {
            Data::Whole(file) => match read_at(file, at, buffer)? {
                0 => return Ok(Got::End),
                n => n,
            },
            Data::Torrent(stream) => stream.read_at(at, buffer)?,
            Data::Part(d, file) => {
                d.want(at);
                let there = d.available(at).min(buffer.len() as u64) as usize;
                if there == 0 {
                    return match d.phase() {
                        Phase::Done(_) => Ok(Got::End),
                        Phase::Running => Ok(Got::Nothing),
                        _ => Err(io::Error::other("the download is not running")),
                    };
                }
                read_at(file, at, &mut buffer[..there])?
            }
        };
        Ok(if read == 0 { Got::Nothing } else { Got::Data(read) })
    }
}
