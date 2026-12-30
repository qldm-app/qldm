//! Ogg Opus writer (RFC 7845).

use std::fs::File;
use std::io::{BufWriter, Write};

use crate::codec::{self, Codec};
use crate::{About, Error, Header, Packet, Result, Sink, is_png, shortened};

pub struct Opus {
    file: BufWriter<File>,
    number: u32,
    packets: Vec<Vec<u8>>,
    lengths: usize,
    samples: u64,
    skip: u64,
}

const LONGEST_PAGE: usize = 255;
const USUAL_PAGE: usize = 50;

impl Opus {
    pub fn new(file: File, header: &Header) -> Result<Opus> {
        let format = &header.tracks[0].formats[0];
        if format.codec != Codec::Opus {
            return Err(Error::Unknown(format!("{:?} in Ogg", format.codec)));
        }
        codec::dops(&format.config)?;
        let mut o = Opus {
            file: BufWriter::with_capacity(1 << 20, file),
            number: 0,
            packets: Vec::new(),
            lengths: 0,
            samples: 0,
            skip: u64::from(format.config[10]) | u64::from(format.config[11]) << 8,
        };
        o.packets.push(format.config.clone());
        o.page(2)?;
        o.long(&tags(header.title, header.about))?;
        Ok(o)
    }

    /// Writes a packet that may be longer than a page.
    fn long(&mut self, packet: &[u8]) -> Result<()> {
        let parts: Vec<&[u8]> = packet.chunks(LONGEST_PAGE * 255).collect();
        for (i, part) in parts.iter().enumerate() {
            let mut lengths = vec![255; part.len() / 255];
            let is_last = i + 1 == parts.len();
            if is_last && lengths.len() < LONGEST_PAGE {
                lengths.push((part.len() % 255) as u8);
            }
            let samples = if is_last { 0 } else { u64::MAX };
            self.write_page(u8::from(i > 0), samples, &lengths, part)?;
        }
        if !packet.is_empty() && packet.len().is_multiple_of(LONGEST_PAGE * 255) {
            self.write_page(1, 0, &[0], &[])?;
        }
        Ok(())
    }

    fn page(&mut self, flags: u8) -> Result<()> {
        let mut segments = Vec::new();
        for p in &self.packets {
            segments.extend(vec![255; p.len() / 255]);
            segments.push((p.len() % 255) as u8);
        }
        let data = std::mem::take(&mut self.packets).concat();
        self.lengths = 0;
        self.write_page(flags, self.samples, &segments, &data)
    }

    fn write_page(&mut self, flags: u8, samples: u64, segments: &[u8], data: &[u8]) -> Result<()> {
        let mut page = b"OggS\0".to_vec();
        page.push(flags);
        page.extend(samples.to_le_bytes());
        page.extend(1u32.to_le_bytes());
        page.extend(self.number.to_le_bytes());
        page.extend([0; 4]);
        page.push(segments.len() as u8);
        page.extend(segments);
        page.extend(data);
        let sum = checksum(&page);
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        self.file.write_all(&page)?;
        self.number += 1;
        Ok(())
    }
}

fn tags(title: &str, about: &About) -> Vec<u8> {
    let mut all = vec![format!("TITLE={}", shortened(title, 4000))];
    all.extend(about.artist.iter().map(|a| format!("ARTIST={a}")));
    for (i, c) in about.chapters.iter().enumerate().take(999) {
        let (s, ms) = (c.start / 1000, c.start % 1000);
        let time = format!("{:02}:{:02}:{:02}.{ms:03}", s / 3600, s / 60 % 60, s % 60);
        all.push(format!("CHAPTER{:03}={time}", i + 1));
        all.push(format!("CHAPTER{:03}NAME={}", i + 1, c.title));
    }
    if let Some(cover) = &about.cover {
        let kind = if is_png(cover) { "image/png" } else { "image/jpeg" };
        let mut picture = 3u32.to_be_bytes().to_vec();
        picture.extend((kind.len() as u32).to_be_bytes());
        picture.extend(kind.as_bytes());
        // An empty description, and unknown width, height, depth and number of colors
        picture.extend([0; 20]);
        picture.extend((cover.len() as u32).to_be_bytes());
        picture.extend(cover);
        all.push(format!("METADATA_BLOCK_PICTURE={}", base64(&picture)));
    }
    let mut tags = b"OpusTags".to_vec();
    let app = concat!("qldm-mux ", env!("CARGO_PKG_VERSION"));
    tags.extend((app.len() as u32).to_le_bytes());
    tags.extend(app.as_bytes());
    tags.extend((all.len() as u32).to_le_bytes());
    for t in all {
        tags.extend((t.len() as u32).to_le_bytes());
        tags.extend(t.as_bytes());
    }
    tags
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let n = (0..3).fold(0, |n, i| n << 8 | u32::from(three.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * i) & 63) as usize];
            out.push(if i > three.len() { '=' } else { letter.into() });
        }
    }
    out
}

/// Ogg CRC-32: polynomial 0x04C11DB7, not reflected, initial value 0.
fn checksum(data: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u32) << 24;
            let mut n = 0;
            while n < 8 {
                c = if c & 0x8000_0000 != 0 {
                    c << 1 ^ 0x04C1_1DB7
                } else {
                    c << 1
                };
                n += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    data.iter()
        .fold(0, |c, b| c << 8 ^ TABLE[((c >> 24) as u8 ^ b) as usize])
}

impl Sink for Opus {
    fn write(&mut self, p: &Packet) -> Result<()> {
        let pieces = p.data.len() / 255 + 1;
        if pieces > LONGEST_PAGE {
            return Err(Error::Damaged("a packet is too long"));
        }
        if self.lengths + pieces > LONGEST_PAGE || self.packets.len() >= USUAL_PAGE {
            self.page(0)?;
        }
        self.samples += u64::from(codec::opus_samples(&p.data));
        self.lengths += pieces;
        self.packets.push(p.data.clone());
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<f64> {
        self.page(4)?;
        self.file.flush()?;
        Ok(self.samples.saturating_sub(self.skip) as f64 / 48_000.0)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_checksum() {
        assert_eq!(super::checksum(b"123456789"), 0x89A1_897F);
    }

    #[test]
    fn base64_of_any_length() {
        let all = ["", "f", "fo", "foo", "foob"].map(|t| super::base64(t.as_bytes()));
        assert_eq!(all, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }
}
