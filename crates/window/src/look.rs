//! Colors, fonts and sizes.

use std::borrow::Cow;

use crate::side::Side as _;
use gpui::{
    App, BoxShadow, FontWeight, Global, Hsla, Pixels, PowerMode, SharedString, Styled, Window, WindowAppearance,
    WindowBackgroundAppearance, div, hsla, linear_color_stop, linear_gradient, point, prelude::*, px, rgb, rgba,
};
use gpui_component::theme::{Theme, ThemeMode, ThemeRegistry};
use qldm_system::prefs::{Accent, Prefs, Theme as SetTheme};

pub const TITLE: &str = "Archivo QLDM";

#[derive(Clone)]
pub struct Look {
    pub theme: SetTheme,
    pub accent: Accent,
    pub dark: bool,
    pub glass: bool,
    /// Of the glass, in percent.
    pub transparency: u8,
    pub bg: Hsla,
    pub rail: Hsla,
    /// Background of the small windows.
    pub pane: Hsla,
    /// Background of dialogs and menus. Always opaque, because they cover other content.
    pub sheet: Hsla,
    pub up: Hsla,
    pub up2: Hsla,
    pub up3: Hsla,
    pub ink: Hsla,
    pub dim: Hsla,
    pub faint: Hsla,
    pub line: Hsla,
    pub key: Hsla,
    pub on_key: Hsla,
    pub track: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub mark: Hsla,
    /// Colors of the downloads. The second one also marks success.
    pub colours: [Hsla; 7],
}

impl Global for Look {}

/// The color of buttons, and that of the text on them
fn key(accent: Accent, dark: bool) -> (Hsla, Hsla) {
    let (key, on_key) = match (accent, dark) {
        (Accent::Orange, true) => (0xff7f2a, 0x1c0d02),
        (Accent::Orange, false) => (0xec5f00, 0x1c0d02),
        (Accent::Yellow, true) => (0xf7c02c, 0x1d1400),
        (Accent::Yellow, false) => (0xb57a00, 0x140d00),
        (Accent::Red, true) => (0xff6f61, 0x240604),
        (Accent::Red, false) => (0xc9352b, 0xffffff),
        (Accent::Pink, true) => (0xff82b0, 0x2a0616),
        (Accent::Pink, false) => (0xbf3274, 0xffffff),
        (Accent::Violet, true) => (0xa995ff, 0x130a33),
        (Accent::Violet, false) => (0x664ed8, 0xffffff),
        (Accent::Blue, true) => (0x5ea8ff, 0x03162c),
        (Accent::Blue, false) => (0x1c69c6, 0xffffff),
        (Accent::Teal, true) => (0x2fc8b4, 0x02211d),
        (Accent::Teal, false) => (0x0b786a, 0xffffff),
        (Accent::Green, true) => (0x68d070, 0x05210a),
        (Accent::Green, false) => (0x297a35, 0xffffff),
    };
    (rgb(key).into(), rgb(on_key).into())
}

impl Look {
    /// `theme` must not be that of the system.
    pub fn new(theme: SetTheme, accent: Accent) -> Look {
        let c = |v: u32| rgb(v).into();
        let look = match theme {
            SetTheme::System | SetTheme::Dark => Look::dark(),
            SetTheme::Light => Look::light(),
            SetTheme::Paper => Look {
                bg: c(0xf8f3e9),
                rail: c(0xe9e0cf),
                pane: c(0xfffbf3),
                sheet: c(0xfffbf3),
                up: c(0xfffbf3),
                up2: c(0xeee6d8),
                up3: c(0xe3d9c7),
                ink: c(0x231c12),
                dim: c(0x5f5546),
                faint: c(0x625848),
                line: rgba(0x231c121c).into(),
                warn: c(0x825400),
                track: rgba(0x231c1217).into(),
                ..Look::light()
            },
            SetTheme::Midnight => Look {
                bg: c(0x0f1626),
                rail: c(0x0a0f1c),
                pane: c(0x172036),
                sheet: c(0x172036),
                up: c(0x172036),
                up2: c(0x1f2a45),
                up3: c(0x2a3757),
                ink: c(0xe9eefa),
                dim: c(0x9dabc8),
                faint: c(0x8f9dbb),
                ..Look::dark()
            },
            SetTheme::Black => Look {
                bg: c(0x000000),
                rail: c(0x000000),
                pane: c(0x0c0e0f),
                sheet: c(0x121516),
                up: c(0x111415),
                up2: c(0x1a1e20),
                up3: c(0x262b2e),
                line: rgba(0xffffff1c).into(),
                ..Look::dark()
            },
        };
        let (key, on_key) = key(accent, look.dark);
        Look {
            theme,
            accent,
            key,
            on_key,
            ..look
        }
    }

    fn dark() -> Look {
        let c = |v: u32| rgb(v).into();
        Look {
            theme: SetTheme::Dark,
            accent: Accent::Orange,
            dark: true,
            glass: false,
            transparency: 0,
            bg: c(0x101315),
            rail: c(0x0b0e0f),
            pane: c(0x181c1f),
            sheet: c(0x181c1f),
            up: c(0x181c1f),
            up2: c(0x20262a),
            up3: c(0x2a3136),
            ink: c(0xeceff0),
            dim: c(0x9aa4a8),
            faint: c(0x8a9599),
            line: rgba(0xffffff14).into(),
            key: c(0xff7f2a),
            on_key: c(0x1c0d02),
            track: rgba(0xffffff17).into(),
            warn: c(0xe6b450),
            bad: c(0xf08a80),
            mark: rgba(0x3987e573).into(),
            colours: [0xf0711c, 0x1baf9a, 0x9085e9, 0xb59a00, 0x3987e5, 0xd55181, 0x77838a].map(c),
        }
    }

    fn light() -> Look {
        let c = |v: u32| rgb(v).into();
        Look {
            theme: SetTheme::Light,
            accent: Accent::Orange,
            dark: false,
            glass: false,
            transparency: 0,
            bg: c(0xf7f8f8),
            rail: c(0xe3e7e7),
            pane: c(0xffffff),
            sheet: c(0xffffff),
            up: c(0xffffff),
            up2: c(0xe9ecec),
            up3: c(0xdde2e2),
            ink: c(0x14191b),
            dim: c(0x566165),
            faint: c(0x5d666a),
            line: rgba(0x14191b17).into(),
            key: c(0xec5f00),
            on_key: c(0x1c0d02),
            track: rgba(0x14191b14).into(),
            warn: c(0x8a5a00),
            bad: c(0xb3362b),
            mark: rgba(0x1f74c952).into(),
            colours: [0xdd5b00, 0x0e8f7e, 0x6a58d6, 0x927400, 0x1f74c9, 0xb23a6e, 0x7c888d].map(c),
        }
    }

    /// The translucent variant. `bg` is painted on top of `rail`, the `up` colors on top of both.
    /// Up to a transparency of 50 percent, all text can be read on any background.
    pub fn glassy(self, transparency: u8) -> Look {
        let mut look = self.half_glassy();
        look.transparency = transparency.min(100);
        let part = f32::from(look.transparency) / 50.;
        for c in [&mut look.rail, &mut look.bg, &mut look.pane] {
            c.a = if part <= 1. {
                1. - (1. - c.a) * part
            } else {
                c.a * (1.5 - part / 2.)
            };
        }
        look
    }

    /// Glass with a transparency of 50 percent.
    fn half_glassy(self) -> Look {
        let c = |v: u32| rgb(v).into();
        let a = |v: u32| rgba(v).into();
        if self.dark {
            Look {
                glass: true,
                rail: self.rail.opacity(0.64),
                bg: self.bg.opacity(0.314),
                pane: self.bg.opacity(0.753),
                up: a(0xffffff0f),
                up2: a(0xffffff14),
                up3: a(0xffffff22),
                ink: c(0xf6f8f8),
                dim: c(0xd6dddf),
                faint: c(0xd2d9dc),
                line: a(0xffffff24),
                track: a(0xffffff2b),
                warn: c(0xf9dc9c),
                bad: c(0xffc4bd),
                colours: [0xff8a3d, 0x1baf9a, 0xa096ee, 0xc9a92e, 0x5f9eee, 0xe57ba2, 0x98a3a9].map(c),
                ..self
            }
        } else {
            Look {
                glass: true,
                rail: self.rail.blend(self.bg.opacity(0.3)).opacity(0.6),
                bg: self.up.opacity(0.43),
                pane: self.bg.opacity(0.78),
                up: a(0xffffff66),
                up2: a(0x14191b0d),
                up3: a(0x14191b1a),
                ink: c(0x0c1011),
                dim: c(0x2f393c),
                faint: c(0x343e41),
                line: a(0x14191b26),
                sheet: self.bg,
                track: a(0x14191b24),
                warn: c(0x543600),
                bad: c(0x7d1c14),
                colours: [0xc04d00, 0x006d5c, 0x5b48c8, 0x6b5600, 0x1860a8, 0x952d5a, 0x56616a].map(c),
                ..self
            }
        }
    }

    /// Corner radius. Glass has rounder shapes.
    pub fn round(&self, usual: f32) -> Pixels {
        px(if self.glass { usual * 1.6 } else { usual })
    }

    /// Corner radius of buttons and fields, which are capsules on glass.
    pub fn capsule(&self, usual: f32) -> Pixels {
        px(if self.glass { 999. } else { usual })
    }

    /// Light on the edges of glass: bright at the top left, weaker at the bottom right.
    pub fn rim(&self) -> Vec<BoxShadow> {
        if !self.glass {
            return Vec::new();
        }
        let (near, far) = if self.dark { (0.42, 0.16) } else { (0.95, 0.5) };
        let edge = |x: f32, y: f32, light: f32| BoxShadow {
            color: gpui::white().opacity(light),
            offset: point(px(x), px(y)),
            blur_radius: px(1.),
            spread_radius: px(0.),
            inset: true,
        };
        vec![edge(0.8, 1.2, near), edge(-0.8, -1., far)]
    }

    pub fn tint(&self, colour: Hsla, part: f32) -> Hsla {
        if self.glass {
            return colour.opacity(part);
        }
        self.bg.blend(colour.opacity(part))
    }
}

pub fn look(cx: &App) -> &Look {
    cx.global::<Look>()
}

pub fn load(cx: &mut App) {
    // Without an explicit monospace font, GPUI searches all installed fonts, which delays the start.
    let mut theme = Theme::default();
    theme.mono_font_family = ".SystemUIFont".into();
    cx.set_global(theme);
    gpui_component::init(cx);
    let known = ThemeRegistry::global(cx);
    let (light, dark) = (known.default_light_theme().clone(), known.default_dark_theme().clone());
    Theme::update(cx, |t| (t.light_theme, t.dark_theme) = (light, dark));
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/Archivo-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/Archivo-SemiBold.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        qldm_system::log::note(&format!("the title font could not be loaded: {e}"));
    }
}

fn text_font(cx: &App) -> SharedString {
    static FOUND: std::sync::OnceLock<SharedString> = std::sync::OnceLock::new();
    let there = |family: &str| {
        let text = cx.text_system();
        let found = text.get_font_for_id(text.resolve_font(&gpui::font(family.to_owned())));
        found.is_some_and(|f| f.family == family)
    };
    let find = || {
        let wanted: &[&str] = if cfg!(windows) {
            &["Segoe UI Variable Text", "Segoe UI Variable"]
        } else {
            &[
                "Adwaita Sans",
                "Ubuntu Sans",
                "Ubuntu",
                "Cantarell",
                "Inter",
                "Noto Sans",
                "DejaVu Sans",
            ]
        };
        let found = wanted.iter().find(|w| there(w));
        found.map_or(".SystemUIFont".into(), |f| SharedString::from(*f))
    };
    FOUND.get_or_init(find).clone()
}

/// Whether the glass effect is possible: Windows turns it off with its own setting and in battery saver.
pub fn glass_allowed(cx: &App) -> bool {
    #[cfg(windows)]
    if !qldm_system::shell::transparency() {
        return false;
    }
    cx.power_mode() != PowerMode::LowPower
}

/// Whether the desktop can blur what is behind a window. On Linux only KDE Plasma does.
pub fn can_blur() -> bool {
    #[cfg(windows)]
    return true;
    #[cfg(unix)]
    return qldm_system::wayland::offers().blur;
}

/// Rounds the corners of a surface that fills its window, if the program draws the window frame.
pub fn fitted<E: Styled>(surface: E, window: &Window, cx: &App) -> E {
    let radii = match crate::places::is_held(window, cx) {
        true => gpui::Corners::all(px(12.)),
        false => gpui_component::window_corner_radii(window, cx),
    };
    surface
        .rounded_tl(radii.top_left)
        .rounded_tr(radii.top_right)
        .rounded_bl(radii.bottom_left)
        .rounded_br(radii.bottom_right)
}

/// What is seen through the glass if the desktop cannot blur: soft light instead of the windows behind.
pub fn ground(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    let l = look(cx);
    if !l.glass || can_blur() {
        return None;
    }
    let (base, warm, cold) = match l.dark {
        true => (l.up3, l.key.opacity(0.4), rgba(0x3f8fd06b).into()),
        false => (rgb(0xdfe6ea).into(), l.key.opacity(0.38), Hsla::from(rgba(0x6fb0e673))),
    };
    let light = |angle: f32, color: Hsla| {
        let clear = Hsla { a: 0., ..color };
        let (from, to) = (linear_color_stop(color, 0.), linear_color_stop(clear, 0.62));
        let light = div().absolute().inset_0().bg(linear_gradient(angle, from, to));
        fitted(light, window, cx)
    };
    let ground = fitted(div().absolute().inset_0().bg(base), window, cx);
    Some(ground.child(light(135., warm)).child(light(315., cold)))
}

pub fn choose(prefs: &Prefs, system: WindowAppearance, cx: &mut App) {
    qldm_language::choose(prefs.language.as_deref());
    let glass = prefs.glass && glass_allowed(cx);
    let theme = match (prefs.theme, system) {
        (SetTheme::System, WindowAppearance::Dark | WindowAppearance::VibrantDark) => SetTheme::Dark,
        (SetTheme::System, _) => SetTheme::Light,
        (theme, _) => theme,
    };
    let transparency = if glass { prefs.transparency.min(100) } else { 0 };
    let now = |l: &Look| (l.theme, l.accent, l.glass, l.transparency);
    if !cx.has_global::<Look>() || now(look(cx)) != (theme, prefs.accent, glass, transparency) {
        let look = Look::new(theme, prefs.accent);
        wear(if glass { look.glassy(transparency) } else { look }, cx);
        cx.defer(|cx| {
            for window in cx.windows() {
                let _ = window.update(cx, |_, window, cx| back(window, cx));
            }
        });
    }
}

/// Applies the blur behind a window.
pub fn back(window: &Window, cx: &App) {
    window.set_background_appearance(if look(cx).glass && can_blur() {
        WindowBackgroundAppearance::Blurred
    } else if crate::places::is_held(window, cx) {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    });
}

pub fn wear(look: Look, cx: &mut App) {
    let font = text_font(cx);
    Theme::change(if look.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        t.font_family = font;
        t.font_size = px(16.);
        (t.radius, t.radius_lg) = (look.round(8.), look.round(12.));
        t.focus_ring = false;
        t.background = if look.glass { gpui::transparent_black() } else { look.bg };
        t.foreground = look.ink;
        t.muted = look.up2;
        t.muted_foreground = look.dim;
        t.border = look.line;
        t.popover = look.sheet;
        t.popover_foreground = look.ink;
        (t.accent, t.accent_foreground) = (look.up2, look.ink);
        (t.primary, t.primary_foreground) = (look.key, look.on_key);
        (t.selection, t.caret) = (look.mark, look.ink);
        t.danger = look.bad;
        t.ring = look.key;
        t.scrollbar_mode = gpui_component::scroll::ScrollbarMode::Always;
        t.scrollbar = hsla(0., 0., 0., 0.);
        t.scrollbar_thumb = look.faint.opacity(0.55);
        t.scrollbar_thumb_hover = look.faint.opacity(0.9);
        t.window_border = look.line;
        if cfg!(unix) {
            t.window_radius = px(12.);
        }
    });
    cx.set_global(look);
    cx.refresh_windows();
}

pub trait Type: Styled + Sized {
    fn rim(self, l: &Look) -> Self {
        if l.glass { self.shadow(l.rim()) } else { self }
    }
    fn title(self, size: f32) -> Self {
        self.font_family(TITLE)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(size))
    }
    fn strong(self) -> Self {
        self.font_weight(FontWeight::SEMIBOLD)
    }
    fn body(self) -> Self {
        self.text_size(px(13.)).line_height(px(19.)).text_start()
    }
    fn name(self) -> Self {
        self.text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
    }
}

impl<T: Styled> Type for T {}

pub const RAIL: Pixels = px(84.);
pub const BAR: Pixels = px(52.);
pub const CONTROL: Pixels = px(46.);
pub const SIDE: Pixels = px(32.);

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let light = |c: Hsla| {
            let c = gpui::Rgba::from(c);
            let part = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
        };
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    fn all() -> impl Iterator<Item = Look> {
        use SetTheme::*;
        let looks = [Light, Paper, Dark, Midnight, Black].map(|t| Accent::ALL.map(|a| Look::new(t, a)));
        looks.into_iter().flatten()
    }

    /// Paints translucent colors on top of each other.
    fn layers(ground: Hsla, all: &[Hsla]) -> Hsla {
        all.iter().fold(ground, |under, over| under.blend(*over))
    }

    #[test]
    fn everything_can_be_read_on_glass() {
        let mut bad = Vec::new();
        let levels = [0, 10, 25, 40, 50, 100];
        for l in levels.into_iter().flat_map(|t| all().map(move |l| l.glassy(t))) {
            // The least favorable desktop behind the window. Very clear glass is only for calmer ones.
            let behind = match (l.transparency > 50, l.dark) {
                (true, _) => hsla(0., 0., 0.5, 1.),
                (_, true) => gpui::white(),
                (_, false) => gpui::black(),
            };
            let mut check = |what: &str, a: Hsla, b: Hsla, least: f32| {
                let found = contrast(a, b);
                let least = if l.transparency > 50 { least * 0.85 } else { least };
                if found < least {
                    let (theme, accent) = (l.theme, l.accent);
                    bad.push(format!("{theme:?} {accent:?} {} % {what}: {found:.2}", l.transparency));
                }
            };
            let page = [l.rail, l.bg];
            let grounds = [
                ("rail", layers(behind, &[l.rail])),
                ("up on the rail", layers(behind, &[l.rail, l.up])),
                ("bg", layers(behind, &page)),
                ("pane", layers(behind, &[l.pane])),
                ("up", layers(behind, &[l.rail, l.bg, l.up])),
                ("up2", layers(behind, &[l.rail, l.bg, l.up2])),
                ("sheet", l.sheet),
                ("up2 on a sheet", layers(l.sheet, &[l.up2])),
            ];
            for (ground, on) in grounds {
                let all = [("ink", l.ink), ("dim", l.dim), ("faint", l.faint)];
                // The navigation has only the strongest text color.
                for (name, ink) in &all[..if ground.contains("rail") { 1 } else { 3 }] {
                    check(&format!("{name} on {ground}"), *ink, on, 4.5);
                }
            }
            for ground in [layers(behind, &page), layers(behind, &[l.pane]), l.sheet] {
                check("warn", l.warn, ground, 4.5);
                check("bad", l.bad, ground, 4.5);
                for c in l.colours {
                    // Every bar has its name and numbers next to it, so less is enough here.
                    check(&format!("colour {c}"), c, ground, 2.5);
                }
            }
            let notice = layers(behind, &[l.rail, l.bg, l.tint(l.warn, 0.13)]);
            check("dim on a warning", l.dim, notice, 4.5);
            check("warn on a warning", l.warn, notice, 4.5);
            check("the main button", l.on_key, l.key, 4.5);
            assert_eq!(l.sheet.a, 1.0);
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn everything_can_be_read() {
        assert!((contrast(gpui::black(), gpui::white()) - 21.0).abs() < 0.01);
        let mut bad = Vec::new();
        let mut check = |what: String, a: Hsla, b: Hsla, least: f32| {
            let found = contrast(a, b);
            if found < least {
                bad.push(format!("{what}: {found:.2}"));
            }
        };
        for l in all() {
            let name = |s: &str| format!("{:?} {:?} {s}", l.theme, l.accent);
            let grounds = [
                ("bg", l.bg),
                ("rail", l.rail),
                ("up", l.up),
                ("up2", l.up2),
                ("up3", l.up3),
            ];
            for (ground, on) in grounds {
                check(name(&format!("ink on {ground}")), l.ink, on, 7.0);
                check(name(&format!("dim on {ground}")), l.dim, on, 4.5);
            }
            for (ground, on) in &grounds[..4] {
                check(name(&format!("faint on {ground}")), l.faint, *on, 4.5);
            }
            check(name("the main button"), l.on_key, l.key, 4.5);
            check(name("a switch"), l.key, l.bg, 3.0);
            for (ground, on) in [("bg", l.bg), ("up", l.up), ("a warning", l.tint(l.warn, 0.13))] {
                check(name(&format!("warn on {ground}")), l.warn, on, 4.5);
                check(name(&format!("bad on {ground}")), l.bad, on, 4.5);
                check(name(&format!("dim on {ground}")), l.dim, on, 4.5);
            }
            for (i, c) in l.colours.into_iter().enumerate() {
                check(name(&format!("colour {i} on bg")), c, l.bg, 3.0);
                check(name(&format!("colour {i} on up")), c, l.up, 3.0);
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
