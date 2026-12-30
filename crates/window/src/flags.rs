//! Flags of the countries.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{IntoElement, RenderImage, Window, div, img, prelude::*, px};
use image::{RgbaImage, imageops};
use qldm_countries::{Country, FLAG_HEIGHT, FLAG_WIDTH, FLAGS, PER_ROW};

#[derive(Default)]
struct Pictures {
    sheet: Option<RgbaImage>,
    /// By country and width in physical pixels
    of: HashMap<(Country, u32), Arc<RenderImage>>,
}

thread_local! {
    static PICTURES: RefCell<Pictures> = RefCell::default();
}

pub fn flag(country: Country, width: f32, window: &Window) -> impl IntoElement + use<> {
    let height = width * FLAG_HEIGHT as f32 / FLAG_WIDTH as f32;
    let picture = picture(country, (width * window.scale_factor()).round() as u32);
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .child(img(picture).size_full().rounded(px((width / 9.).min(4.))))
}

fn picture(country: Country, width: u32) -> Arc<RenderImage> {
    PICTURES.with_borrow_mut(|pictures| {
        let sheet = pictures.sheet.get_or_insert_with(|| {
            let read = image::load_from_memory_with_format(FLAGS, image::ImageFormat::Png);
            read.expect("the built-in picture").into_rgba8()
        });
        let made = pictures.of.entry((country, width)).or_insert_with(|| {
            let (w, h) = (FLAG_WIDTH as u32, FLAG_HEIGHT as u32);
            let (column, row) = (country.index() % PER_ROW, country.index() / PER_ROW);
            let cut = imageops::crop_imm(sheet, column as u32 * w, row as u32 * h, w, h).to_image();
            let mut flag = imageops::resize(&cut, width, (width * h).div_ceil(w), imageops::FilterType::CatmullRom);
            // GPUI expects blue first.
            flag.pixels_mut().for_each(|p| p.0.swap(0, 2));
            Arc::new(RenderImage::new(vec![image::Frame::new(flag)]))
        });
        made.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_country_has_a_picture() {
        for code in ["US", "DE", "PK", "SA", "XK"] {
            let country = Country::from_code(code).unwrap();
            let made = picture(country, 40);
            assert_eq!(f32::from(made.size(0).width.0 as i16), 40.);
            let bytes = made.as_bytes(0).unwrap();
            assert!(bytes.chunks(4).any(|p| p[3] == 255), "{code}");
        }
        let blue_first = picture(Country::from_code("DE").unwrap(), 60);
        let bytes = blue_first.as_bytes(0).unwrap();
        let middle = &bytes[(22 * 60 + 30) * 4..][..3];
        assert!(middle[2] > 180 && middle[0] < 60, "the red stripe: {middle:?}");
    }
}
