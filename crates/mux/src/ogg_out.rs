//! Ogg Opus writer (RFC 7845).

use std::fs::File;
use std::io::{BufWriter, Write};

use crate::codec::{self, Codec};
use crate::{Error, Header, Packet, Result, Sink};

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
        let app = concat!("qldm-mux ", env!("CARGO_PKG_VERSION"));
        let title = format!("TITLE={}", header.title.chars().take(1000).collect::<String>());
        let mut tags = b"OpusTags".to_vec();
        for (i, t) in [app, &title].into_iter().enumerate() {
            tags.extend((t.len() as u32).to_le_bytes());
            tags.extend(t.as_bytes());
            if i == 0 {
                tags.extend(1u32.to_le_bytes());
            }
        }
        o.packets.push(tags);
        o.page(0)?;
        Ok(o)
    }

    fn page(&mut self, flags: u8) -> Result<()> {
        let mut segments = Vec::new();
        for p in &self.packets {
            segments.extend(vec![255; p.len() / 255]);
            segments.push((p.len() % 255) as u8);
        }
        let mut page = b"OggS\0".to_vec();
        page.push(flags);
        page.extend(self.samples.to_le_bytes());
        page.extend(1u32.to_le_bytes());
        page.extend(self.number.to_le_bytes());
        page.extend([0; 4]);
        page.push(segments.len() as u8);
        page.extend(segments);
        self.packets.drain(..).for_each(|p| page.extend(p));
        let sum = checksum(&page);
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        self.file.write_all(&page)?;
        self.number += 1;
        self.lengths = 0;
        Ok(())
    }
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
}
