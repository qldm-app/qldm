//! Thumbnails from the Windows shell.

use std::path::Path;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows::core::HSTRING;

pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub points: Vec<u8>,
}

pub fn preview(file: &Path, width: u32, height: u32) -> Option<Preview> {
    // SAFETY: COM is started for this thread and ended again, if nobody else has started it.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = make(file, width, height);
        if started {
            CoUninitialize();
        }
        made
    }
}

unsafe fn make(file: &Path, width: u32, height: u32) -> Option<Preview> {
    // SAFETY: the picture belongs to this function, which deletes it.
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None).ok()?;
        let size = SIZE {
            cx: width as i32,
            cy: height as i32,
        };
        let picture = item.GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let read = read(picture);
        let _ = DeleteObject(picture.into());
        read
    }
}

unsafe fn read(picture: HBITMAP) -> Option<Preview> {
    let mut about = BITMAP::default();
    // SAFETY: the sizes given are those of the structures and of the memory.
    unsafe {
        let got = GetObjectW(
            picture.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut about).cast()),
        );
        let (width, height) = (about.bmWidth, about.bmHeight.abs());
        if got == 0 || !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return None;
        }
        let mut wanted = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut points = vec![0u8; width as usize * height as usize * 4];
        let screen = GetDC(None);
        let to = Some(points.as_mut_ptr().cast());
        let lines = GetDIBits(screen, picture, 0, height as u32, to, &mut wanted, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        if lines != height {
            return None;
        }
        straighten(&mut points);
        Some(Preview {
            width: width as u32,
            height: height as u32,
            points,
        })
    }
}

/// Converts premultiplied alpha, and makes images without an alpha channel opaque.
fn straighten(points: &mut [u8]) {
    if points.iter().skip(3).step_by(4).all(|a| *a == 0) {
        points.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        return;
    }
    for p in points.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            p[..3]
                .iter_mut()
                .for_each(|c| *c = (u32::from(*c) * 255 / a).min(255) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_a_preview_and_a_text_has_none() {
        let dir = std::env::temp_dir().join(format!("qldm-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (64u32, 32u32);
        let mut bmp = Vec::new();
        bmp.extend(b"BM");
        bmp.extend((54 + w * h * 3).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(w.to_le_bytes());
        bmp.extend(h.to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(24u16.to_le_bytes());
        bmp.extend([0; 24]);
        (0..w * h).for_each(|_| bmp.extend([0, 128, 255]));
        let file = dir.join("a.bmp");
        std::fs::write(&file, bmp).unwrap();
        let p = preview(&file, 64, 64).expect("a picture");
        assert_eq!((p.width, p.height), (64, 32));
        assert_eq!(p.points[..4], [0, 128, 255, 255]);
        let nothing = dir.join("a.qldm-test");
        std::fs::write(&nothing, "text").unwrap();
        assert!(preview(&nothing, 64, 64).is_none());
        assert!(preview(&dir.join("not there.png"), 64, 64).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn half_clear_points_keep_their_colour() {
        let mut points = [64, 0, 32, 128, 1, 2, 3, 255];
        straighten(&mut points);
        assert_eq!(points, [127, 0, 63, 128, 1, 2, 3, 255]);
        let mut none = [9, 8, 7, 0];
        straighten(&mut none);
        assert_eq!(none, [9, 8, 7, 255]);
    }
}
