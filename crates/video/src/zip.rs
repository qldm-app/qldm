//! Reads the list of files in a ZIP archive from a server, and unpacks single files.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use flate2::Crc;
use flate2::bufread::DeflateDecoder;
use qldm_engine::{Source, Unfound, fetch_range};
use qldm_ipc::archive::Member;

use crate::look::no;

const MOST: usize = 200_000;
const LARGEST_LIST: u64 = 64 << 20;
/// The longest end of an archive: a record of 22 bytes and a comment
const END: u64 = 22 + 0xFFFF;

const DAMAGED: &str = "the archive is damaged";

pub fn list(source: Source) -> Result<Vec<Member>, Unfound> {
    let read = |at, len| fetch_range(source.clone(), at, len);
    let (_, total) = read(0, 4).ok_or_else(|| no("the server does not send parts of the file", false))?;
    find(total, &|at, len| read(at, len).map(|(bytes, _)| bytes)).map_err(|why| no(why, false))
}

fn number(data: &[u8], at: usize, len: usize) -> Option<u64> {
    let bytes = data.get(at..at + len)?;
    Some(bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
}

fn find(total: u64, read: &dyn Fn(u64, u64) -> Option<Vec<u8>>) -> Result<Vec<Member>, &'static str> {
    let tail_at = total.saturating_sub(END + 20);
    let tail = read(tail_at, total - tail_at).ok_or("the end of the archive cannot be read")?;
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or("the file is not a ZIP archive")?;
    let place = || {
        let (mut len, mut at) = (number(&tail, end + 12, 4)?, number(&tail, end + 16, 4)?);
        let wide = end.checked_sub(20).filter(|w| tail[*w..].starts_with(b"PK\x06\x07"));
        if let Some(wide) = wide {
            let record = read(number(&tail, wide + 8, 8)?, 56).filter(|r| r.starts_with(b"PK\x06\x06"))?;
            (len, at) = (number(&record, 40, 8)?, number(&record, 48, 8)?);
        }
        Some((at, len))
    };
    let (at, len) = place().ok_or(DAMAGED)?;
    if at.checked_add(len).is_none_or(|end| end > total) {
        return Err(DAMAGED);
    }
    if len > LARGEST_LIST {
        return Err("the archive has too many files");
    }
    let list = match at.checked_sub(tail_at) {
        Some(from) => tail.get(from as usize..(from + len) as usize).map(<[u8]>::to_vec),
        None => read(at, len),
    };
    members(&list.ok_or(DAMAGED)?).ok_or(DAMAGED)
}

fn members(mut list: &[u8]) -> Option<Vec<Member>> {
    let mut all = Vec::new();
    while list.starts_with(b"PK\x01\x02") && all.len() < MOST {
        let field = |at, len| number(list, at, len);
        let (flags, method) = (field(8, 2)?, field(10, 2)?);
        let (name, extra, comment) = (field(28, 2)? as usize, field(30, 2)? as usize, field(32, 2)? as usize);
        let (mut packed, mut size, mut at) = (field(20, 4)?, field(24, 4)?, field(42, 4)?);
        let crc = field(16, 4)? as u32;
        let bytes = list.get(46..46 + name)?;
        let mut more = list.get(46 + name..46 + name + extra)?;
        while let (Some(id), Some(len)) = (number(more, 0, 2), number(more, 2, 2)) {
            let body = more.get(4..4 + len as usize)?;
            if id == 1 {
                // The 64-bit values of the fields that are full
                let mut from = 0;
                for value in [&mut size, &mut packed, &mut at] {
                    if *value == 0xFFFF_FFFF {
                        *value = number(body, from, 8)?;
                        from += 8;
                    }
                }
            }
            more = &more[4 + len as usize..];
        }
        list = list.get(46 + name + extra + comment..)?;
        let is_encrypted = flags & 1 == 1;
        let name = String::from_utf8_lossy(bytes).replace('\\', "/");
        if name.ends_with('/') || is_encrypted || !matches!(method, 0 | 8) || size == 0 || packed == 0 {
            continue;
        }
        all.push(Member {
            name,
            size,
            packed,
            at,
            deflated: method == 8,
            crc,
        });
    }
    Some(all)
}

/// The position of the data of a file in the archive
pub fn data_of(source: Source, member: &Member) -> Result<u64, Unfound> {
    let (head, _) = fetch_range(source, member.at, 30).ok_or_else(|| no("the archive cannot be read", true))?;
    let lengths = || Some(30 + number(&head, 26, 2)? + number(&head, 28, 2)?);
    match lengths().filter(|_| head.starts_with(b"PK\x03\x04")) {
        Some(len) => Ok(member.at + len),
        None => Err(no("the archive has changed on the server", false)),
    }
}

pub enum Failed {
    Stopped,
    Io(std::io::Error),
    Damaged,
}

impl From<std::io::Error> for Failed {
    fn from(e: std::io::Error) -> Failed {
        Failed::Io(e)
    }
}

pub fn unpack(from: &Path, member: &Member, to: &Path, stopped: &dyn Fn() -> bool) -> Result<(), Failed> {
    let packed = BufReader::with_capacity(256 << 10, File::open(from)?);
    let mut data: Box<dyn Read> = if member.deflated {
        Box::new(DeflateDecoder::new(packed))
    } else {
        Box::new(packed)
    };
    let mut out = BufWriter::with_capacity(256 << 10, File::create(to)?);
    let (mut crc, mut size) = (Crc::new(), 0);
    let mut buffer = vec![0; 128 << 10];
    loop {
        if stopped() {
            return Err(Failed::Stopped);
        }
        let n = match data.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) if member.deflated => return Err(Failed::Damaged),
            Err(e) => return Err(e.into()),
        };
        size += n as u64;
        if size > member.size {
            return Err(Failed::Damaged);
        }
        crc.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
    }
    out.flush()?;
    if size != member.size || crc.sum() != member.crc {
        return Err(Failed::Damaged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    fn archive(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let (mut all, mut list) = (Vec::new(), Vec::new());
        for (name, data, deflated) in files {
            let mut crc = Crc::new();
            crc.update(data);
            let packed = if *deflated {
                let mut out = DeflateEncoder::new(Vec::new(), Compression::default());
                out.write_all(data).unwrap();
                out.finish().unwrap()
            } else {
                data.to_vec()
            };
            let at = all.len() as u32;
            let method = if *deflated { 8u16 } else { 0 };
            let common = |extra: u16| {
                let mut b = [20u16, 0x800, method, 0, 0].map(u16::to_le_bytes).concat();
                b.extend(
                    [crc.sum(), packed.len() as u32, data.len() as u32]
                        .map(u32::to_le_bytes)
                        .concat(),
                );
                b.extend([name.len() as u16, extra].map(u16::to_le_bytes).concat());
                b
            };
            all.extend(b"PK\x03\x04");
            all.extend(common(4));
            all.extend(name.as_bytes());
            all.extend([9, 9, 0, 0]);
            all.extend(&packed);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(common(0));
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let count = files.len() as u16;
        let at = all.len() as u32;
        all.extend(&list);
        all.extend(b"PK\x05\x06");
        all.extend([0, 0, count, count].map(u16::to_le_bytes).concat());
        all.extend([list.len() as u32, at].map(u32::to_le_bytes).concat());
        all.extend([5, 0]);
        all.extend(b"words");
        all
    }

    #[test]
    fn files_of_an_archive() {
        let text = b"many words ".repeat(20_000);
        let bytes = archive(&[
            ("docs/", b"", false),
            ("docs/a.txt", &text, true),
            ("b.bin", &[7; 100_000], false),
        ]);
        let read = |at: u64, len: u64| bytes.get(at as usize..(at + len) as usize).map(<[u8]>::to_vec);
        let all = find(bytes.len() as u64, &read).unwrap();
        let shown: Vec<_> = all.iter().map(|m| (m.name.as_str(), m.size, m.deflated)).collect();
        assert_eq!(shown, [("docs/a.txt", 220_000, true), ("b.bin", 100_000, false)]);

        let dir = testkit::folder("video-zip", "files");
        for (member, content) in all.iter().zip([&text[..], &[7; 100_000]]) {
            let from = member.at as usize + 30 + member.name.len() + 4;
            std::fs::write(dir.join("packed"), &bytes[from..from + member.packed as usize]).unwrap();
            let end = unpack(&dir.join("packed"), member, &dir.join("file"), &|| false);
            assert!(end.is_ok() && std::fs::read(dir.join("file")).unwrap() == content);
            let wrong = Member {
                crc: 1,
                ..member.clone()
            };
            let end = unpack(&dir.join("packed"), &wrong, &dir.join("file"), &|| false);
            assert!(matches!(end, Err(Failed::Damaged)));
        }
        assert!(find(100_000, &read).is_err(), "cut off");
    }

    #[test]
    fn damaged_archives_do_no_harm() {
        let whole = archive(&[("a.txt", b"words words words", true), ("b", b"x", false)]);
        for i in 0..whole.len() {
            for value in [0, 0x7F, 0xFF] {
                let mut bytes = whole.clone();
                bytes[i] = value;
                let read = |at: u64, len: u64| {
                    let end = at.checked_add(len)?;
                    bytes.get(at as usize..end as usize).map(<[u8]>::to_vec)
                };
                let _ = find(bytes.len() as u64, &read);
            }
        }
    }
}
