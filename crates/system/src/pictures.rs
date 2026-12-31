//! Decodes pictures and makes smaller copies.

use std::path::Path;

/// The points are in the order blue, green, red and alpha.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub points: Vec<u8>,
}

/// Larger pictures are not read.
const MOST: u64 = 40 << 20;

pub fn small(picture: &Path, width: u32, height: u32) -> Option<Preview> {
    if std::fs::metadata(picture).ok()?.len() > MOST {
        return None;
    }
    let mut reader = image::ImageReader::open(picture).ok()?.with_guessed_format().ok()?;
    reader.format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Some(preview_of(reader.decode().ok()?.thumbnail(width, height)))
}

fn preview_of(picture: image::DynamicImage) -> Preview {
    let picture = picture.into_rgba8();
    let (width, height) = picture.dimensions();
    let mut points = picture.into_raw();
    points.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    Preview { width, height, points }
}

/// Decodes a picture that belongs to the program.
pub fn decoded(picture: &[u8]) -> Option<Preview> {
    image::load_from_memory(picture).ok().map(preview_of)
}
