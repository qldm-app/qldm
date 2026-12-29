//! Codec configuration records.

use crate::bytes::{Bits, Bytes};
use crate::{Error, Kind, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    Av1,
    Vp8,
    Vp9,
    Aac,
    Mp3,
    Ac3,
    Eac3,
    Opus,
    Vorbis,
    Flac,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub codec: Codec,
    pub config: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    pub channels: u16,
    pub mp4: Option<Vec<u8>>,
    pub matroska: Option<Vec<u8>>,
}

impl Format {
    pub fn new(codec: Codec, config: Vec<u8>) -> Format {
        Format {
            codec,
            config,
            width: 0,
            height: 0,
            rate: 0,
            channels: 0,
            mp4: None,
            matroska: None,
        }
    }
}

impl Codec {
    pub fn kind(self) -> Kind {
        match self {
            Codec::H264 | Codec::H265 | Codec::Av1 | Codec::Vp8 | Codec::Vp9 => Kind::Picture,
            _ => Kind::Sound,
        }
    }

    pub fn matroska_name(self) -> &'static str {
        match self {
            Codec::H264 => "V_MPEG4/ISO/AVC",
            Codec::H265 => "V_MPEGH/ISO/HEVC",
            Codec::Av1 => "V_AV1",
            Codec::Vp8 => "V_VP8",
            Codec::Vp9 => "V_VP9",
            Codec::Aac => "A_AAC",
            Codec::Mp3 => "A_MPEG/L3",
            Codec::Ac3 => "A_AC3",
            Codec::Eac3 => "A_EAC3",
            Codec::Opus => "A_OPUS",
            Codec::Vorbis => "A_VORBIS",
            Codec::Flac => "A_FLAC",
        }
    }

    pub fn by_matroska_name(name: &str) -> Option<Codec> {
        const ALL: [Codec; 12] = [
            Codec::H264,
            Codec::H265,
            Codec::Av1,
            Codec::Vp8,
            Codec::Vp9,
            Codec::Aac,
            Codec::Mp3,
            Codec::Ac3,
            Codec::Eac3,
            Codec::Opus,
            Codec::Vorbis,
            Codec::Flac,
        ];
        ALL.into_iter()
            .find(|c| c.matroska_name() == name)
            .or(name.starts_with("A_AAC/").then_some(Codec::Aac))
    }
}

pub struct H264 {
    pub width: u32,
    pub height: u32,
    chroma: u32,
    depth: (u32, u32),
    high: bool,
}

/// Reads the resolution from the sequence parameter set.
pub fn read_h264(sps: &[u8]) -> Result<H264> {
    let mut b = Bits::unescaped(sps.get(1..).unwrap_or_default());
    let profile = b.get(8)?;
    b.skip(16);
    b.number()?;
    let (mut chroma, mut depth, mut separate) = (1, (0, 0), false);
    let high = matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    );
    if high {
        chroma = b.number()?;
        if chroma == 3 {
            separate = b.flag()?;
        }
        depth = (b.number()?, b.number()?);
        b.skip(1);
        if b.flag()? {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.flag()? {
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + b.signed()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    b.number()?;
    match b.number()? {
        0 => {
            b.number()?;
        }
        1 => {
            b.skip(1);
            b.signed()?;
            b.signed()?;
            for _ in 0..b.number()?.min(255) {
                b.signed()?;
            }
        }
        _ => {}
    }
    b.number()?;
    b.skip(1);
    let columns = b.number()?;
    let rows = b.number()?;
    let frames_only = b.flag()?;
    if !frames_only {
        b.skip(1);
    }
    b.skip(1);
    let fields = if frames_only { 1 } else { 2 };
    let crop = if b.flag()? {
        let plain = chroma == 0 || separate;
        let x = if plain || chroma == 3 { 1 } else { 2 };
        let y = if !plain && chroma == 1 { 2 } else { 1 } * fields;
        let (left, right, top, bottom) = (b.number()?, b.number()?, b.number()?, b.number()?);
        (
            left.saturating_add(right).saturating_mul(x),
            top.saturating_add(bottom).saturating_mul(y),
        )
    } else {
        (0, 0)
    };
    let size = |blocks: u32, fields: u32| blocks.saturating_add(1).saturating_mul(16 * fields);
    Ok(H264 {
        width: size(columns, 1).saturating_sub(crop.0),
        height: size(rows, fields).saturating_sub(crop.1),
        chroma,
        depth,
        high,
    })
}

pub fn h264_config(sps: &[u8], pps: &[Vec<u8>]) -> Result<Format> {
    let read = read_h264(sps)?;
    let mut c = vec![1];
    c.extend(sps.get(1..4).ok_or(Error::Damaged("a header is too short"))?);
    c.extend([0xFF, 0xE1]);
    with_length(&mut c, sps);
    c.push(pps.len() as u8);
    pps.iter().for_each(|p| with_length(&mut c, p));
    if read.high {
        c.extend([
            0xFC | read.chroma as u8 & 3,
            0xF8 | read.depth.0 as u8 & 7,
            0xF8 | read.depth.1 as u8 & 7,
            0,
        ]);
    }
    Ok(Format {
        width: read.width,
        height: read.height,
        ..Format::new(Codec::H264, c)
    })
}

fn with_length(out: &mut Vec<u8>, data: &[u8]) {
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
}

pub fn h265_config(vps: &[Vec<u8>], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Result<Format> {
    let first = sps.first().ok_or(Error::Damaged("a header is missing"))?;
    let mut b = Bits::unescaped(first.get(2..).unwrap_or_default());
    b.skip(4);
    let layers = b.get(3)?;
    let nested = b.get(1)?;
    let general: Vec<u8> = (0..12).map(|_| b.get(8).map(|v| v as u8)).collect::<Result<_>>()?;
    let mut there = Vec::new();
    for _ in 0..layers {
        there.push((b.flag()?, b.flag()?));
    }
    if layers > 0 {
        b.skip(2 * (8 - layers as usize));
    }
    for (profile, level) in there {
        b.skip(if profile { 88 } else { 0 } + if level { 8 } else { 0 });
    }
    b.number()?;
    let chroma = b.number()?;
    if chroma == 3 {
        b.skip(1);
    }
    let (mut width, mut height) = (b.number()?, b.number()?);
    if b.flag()? {
        let (x, y) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let (left, right, top, bottom) = (b.number()?, b.number()?, b.number()?, b.number()?);
        width = width.saturating_sub(left.saturating_add(right).saturating_mul(x));
        height = height.saturating_sub(top.saturating_add(bottom).saturating_mul(y));
    }
    let depth = (b.number()?, b.number()?);
    let mut c = vec![1];
    c.extend(general);
    c.extend([0xF0, 0, 0xFC, 0xFC | chroma as u8 & 3]);
    c.extend([0xF8 | depth.0 as u8 & 7, 0xF8 | depth.1 as u8 & 7, 0, 0]);
    c.push(((layers as u8 + 1) << 3) | (nested as u8) << 2 | 3);
    c.push(3);
    for (kind, all) in [(32, vps), (33, sps), (34, pps)] {
        c.push(0x80 | kind);
        c.extend((all.len() as u16).to_be_bytes());
        all.iter().for_each(|p| with_length(&mut c, p));
    }
    Ok(Format {
        width,
        height,
        ..Format::new(Codec::H265, c)
    })
}

const RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

pub fn read_aac(config: &[u8]) -> Result<(u32, u16)> {
    let mut b = Bits::new(config);
    if b.get(5)? == 31 {
        b.skip(6);
    }
    let rate = match b.get(4)? {
        15 => b.get(24)?,
        i => *RATES
            .get(i as usize)
            .ok_or(Error::Damaged("an unknown sampling rate"))?,
    };
    let channels = match b.get(4)? {
        7 => 8,
        0 => 2,
        n => n as u16,
    };
    Ok((rate, channels))
}

pub fn aac(config: Vec<u8>) -> Result<Format> {
    let (rate, channels) = read_aac(&config)?;
    Ok(Format {
        rate,
        channels,
        ..Format::new(Codec::Aac, config)
    })
}

pub fn aac_from_header(profile: u8, rate: u8, channels: u8) -> Result<Format> {
    let config = u16::from(profile + 1) << 11 | u16::from(rate) << 7 | u16::from(channels) << 3;
    aac(config.to_be_bytes().to_vec())
}

/// Reads the MPEG-4 descriptors around an AAC configuration.
pub fn read_esds(esds: &[u8]) -> Result<(u8, Vec<u8>)> {
    fn descriptor<'a>(b: &mut Bytes<'a>) -> Result<(u8, Bytes<'a>)> {
        let tag = b.u8()?;
        let mut len = 0usize;
        for _ in 0..4 {
            let more = b.u8()?;
            len = len << 7 | usize::from(more & 0x7F);
            if more & 0x80 == 0 {
                break;
            }
        }
        let len = len.min(b.0.len());
        Ok((tag, Bytes(b.take(len)?)))
    }
    let mut b = Bytes(esds);
    b.u32()?;
    let (_, mut es) = descriptor(&mut b)?;
    es.u16()?;
    let flags = es.u8()?;
    if flags & 0x80 != 0 {
        es.u16()?;
    }
    if flags & 0x40 != 0 {
        let n = es.u8()?;
        es.take(n.into())?;
    }
    if flags & 0x20 != 0 {
        es.u16()?;
    }
    let (_, mut decoder) = descriptor(&mut es)?;
    let kind = decoder.u8()?;
    decoder.take(12)?;
    let config = match descriptor(&mut decoder) {
        Ok((5, c)) => c.0.to_vec(),
        _ => Vec::new(),
    };
    Ok((kind, config))
}

pub fn write_esds(kind: u8, config: &[u8]) -> Vec<u8> {
    let descriptor = |tag: u8, body: &[u8]| {
        let n = body.len() as u32;
        let mut d = vec![tag];
        d.extend([21, 14, 7].map(|s| (n >> s) as u8 & 0x7F | 0x80));
        d.push(n as u8 & 0x7F);
        d.extend(body);
        d
    };
    let mut decoder = vec![kind, 0x15];
    decoder.extend([0; 11]);
    if !config.is_empty() {
        decoder.extend(descriptor(5, config));
    }
    let mut es = vec![0, 0, 0];
    es.extend(descriptor(4, &decoder));
    es.extend(descriptor(6, &[2]));
    let mut out = vec![0; 4];
    out.extend(descriptor(3, &es));
    out
}

pub fn opus_head(dops: &[u8]) -> Result<Vec<u8>> {
    let mut b = Bytes(dops);
    b.u8()?;
    let (channels, skip, rate, gain, family) = (b.u8()?, b.u16()?, b.u32()?, b.u16()?, b.u8()?);
    let mut h = b"OpusHead\x01".to_vec();
    h.push(channels);
    h.extend(skip.to_le_bytes());
    h.extend(rate.to_le_bytes());
    h.extend(gain.to_le_bytes());
    h.push(family);
    h.extend(b.0);
    Ok(h)
}

pub fn dops(head: &[u8]) -> Result<Vec<u8>> {
    let h = head
        .strip_prefix(b"OpusHead")
        .filter(|h| h.len() >= 11)
        .ok_or(Error::Damaged("the header of the sound is missing"))?;
    let mut d = vec![0, h[1], h[3], h[2], h[7], h[6], h[5], h[4], h[9], h[8], h[10]];
    d.extend(&h[11..]);
    Ok(d)
}

pub fn opus_samples(packet: &[u8]) -> u32 {
    let Some(&toc) = packet.first() else { return 0 };
    let config = u32::from(toc >> 3);
    let frame = match config {
        0..12 => [480, 960, 1920, 2880][config as usize % 4],
        12..16 => [480, 960][config as usize % 2],
        _ => [120, 240, 480, 960][config as usize % 4],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(packet.get(1).copied().unwrap_or(0) & 63),
    };
    frame * frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_containers_say_about_sound() {
        let config = [0x12, 0x10];
        assert_eq!(read_aac(&config).unwrap(), (44100, 2));
        assert_eq!(aac_from_header(1, 4, 2).unwrap().config, config);
        assert_eq!(read_esds(&write_esds(0x40, &config)).unwrap(), (0x40, config.to_vec()));
        let head = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00";
        assert_eq!(opus_head(&dops(head).unwrap()).unwrap(), head);
        assert!(dops(b"OpusHead").is_err());
        assert_eq!(
            (opus_samples(&[0xFC]), opus_samples(&[0x7B, 0x03]), opus_samples(&[])),
            (960, 2880, 0)
        );
    }
}
