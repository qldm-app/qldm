//! Thumbnails: those that the file manager has made, and smaller copies of pictures.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use md5::{Digest, Md5};

/// The points are in the order blue, green, red and alpha.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub points: Vec<u8>,
}

/// Larger pictures are not read.
const MOST: u64 = 40 << 20;

fn name(file: &Path) -> String {
    let address = super::shell::address(file);
    let digest = Md5::digest(address.as_bytes());
    let digits: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    digits + ".png"
}

pub fn preview(file: &Path, width: u32, height: u32) -> Option<Preview> {
    let folder = qldm_ipc::xdg("XDG_CACHE_HOME", ".cache").ok()?.join("thumbnails");
    let thumbnail = find(&folder, file, width.max(height));
    small(thumbnail.as_deref().unwrap_or(file), width, height)
}

fn small(picture: &Path, width: u32, height: u32) -> Option<Preview> {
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

fn find(folder: &Path, file: &Path, wanted: u32) -> Option<PathBuf> {
    let changed = std::fs::metadata(file).ok()?.modified().ok()?;
    let changed = changed.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let sizes = [("normal", 128), ("large", 256), ("x-large", 512), ("xx-large", 1024)];
    let enough = sizes.iter().filter(|(_, size)| *size >= wanted);
    let smaller = sizes.iter().rev().filter(|(_, size)| *size < wanted);
    let name = name(file);
    enough
        .chain(smaller)
        .map(|(size, _)| folder.join(size).join(&name))
        .find(|p| std::fs::read(p).is_ok_and(|png| belongs(&png, changed)))
}

/// Whether the thumbnail was made from the file as it is now. Its text tells the time of the last change.
fn belongs(png: &[u8], changed: u64) -> bool {
    let Some(mut rest) = png.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return false;
    };
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let length = u32::from_be_bytes(*length) as usize;
        let (Some(kind), Some(data)) = (after.get(..4), after.get(4..4 + length)) else {
            return false;
        };
        if kind == b"tEXt"
            && let Some(time) = data.strip_prefix(b"Thumb::MTime\0")
        {
            let time = String::from_utf8_lossy(time);
            return time.split('.').next() == Some(&changed.to_string());
        }
        rest = after.get(8 + length..).unwrap_or_default();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_a_preview_and_a_text_has_none() {
        let dir = std::env::temp_dir().join(format!("qldm-small-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let blue = image::RgbImage::from_pixel(640, 320, image::Rgb([0, 128, 255]));
        blue.save(&file).unwrap();
        let p = small(&file, 64, 64).expect("a picture");
        assert_eq!((p.width, p.height), (64, 32));
        assert_eq!(p.points[..4], [255, 128, 0, 255]);
        std::fs::write(&file, "text").unwrap();
        assert!(small(&file, 64, 64).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_current_thumbnail_is_used() {
        assert_eq!(
            name(Path::new("/home/jens/photos/me.png")),
            "c6ee772d9e49320e97ec29a7eb5b1697.png"
        );
        let dir = std::env::temp_dir().join(format!("qldm-preview-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("large")).unwrap();
        let file = dir.join("film.mp4");
        std::fs::write(&file, "x").unwrap();
        let time = std::fs::metadata(&file).unwrap().modified().unwrap();
        let time = time.duration_since(UNIX_EPOCH).unwrap().as_secs();
        let picture = |time: u64| {
            let text = format!("Thumb::MTime\0{time}");
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend((text.len() as u32).to_be_bytes());
            png.extend(b"tEXt");
            png.extend(text.as_bytes());
            png.extend([0; 4]);
            png
        };
        let thumbnail = dir.join("large").join(name(&file));
        assert!(find(&dir, &file, 100).is_none());
        std::fs::write(&thumbnail, picture(time - 5)).unwrap();
        assert!(find(&dir, &file, 100).is_none());
        std::fs::write(&thumbnail, picture(time)).unwrap();
        assert_eq!(find(&dir, &file, 100).unwrap(), thumbnail);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
