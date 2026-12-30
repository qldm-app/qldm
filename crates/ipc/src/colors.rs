//! The colors of the themes. The browser extension uses them for its button, panel and popup, too.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    /// Light with a warm background
    Paper,
    Dark,
    /// Dark with a blue background
    Midnight,
    Black,
}

/// The color of the main buttons and switches
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Orange,
    Yellow,
    Red,
    Pink,
    Violet,
    Blue,
    Teal,
    Green,
}

impl Accent {
    pub const ALL: [Accent; 8] = [
        Accent::Orange,
        Accent::Yellow,
        Accent::Red,
        Accent::Pink,
        Accent::Violet,
        Accent::Blue,
        Accent::Teal,
        Accent::Green,
    ];
}

impl Accent {
    /// The color of buttons, and that of the text on them, as 0xRRGGBB
    pub fn key(self, dark: bool) -> (u32, u32) {
        match (self, dark) {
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
        }
    }
}

/// The colors of a theme without glass, as 0xRRGGBB
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub bg: u32,
    pub rail: u32,
    pub pane: u32,
    /// Dialogs and menus
    pub sheet: u32,
    /// Raised areas, from the lowest to the highest
    pub up: [u32; 3],
    pub ink: u32,
    pub dim: u32,
    pub faint: u32,
    /// As 0xRRGGBBAA
    pub line: u32,
}

const DARK: Colors = Colors {
    bg: 0x101315,
    rail: 0x0b0e0f,
    pane: 0x181c1f,
    sheet: 0x181c1f,
    up: [0x181c1f, 0x20262a, 0x2a3136],
    ink: 0xeceff0,
    dim: 0x9aa4a8,
    faint: 0x8a9599,
    line: 0xffffff14,
};

const LIGHT: Colors = Colors {
    bg: 0xf7f8f8,
    rail: 0xe3e7e7,
    pane: 0xffffff,
    sheet: 0xffffff,
    up: [0xffffff, 0xe9ecec, 0xdde2e2],
    ink: 0x14191b,
    dim: 0x566165,
    faint: 0x5d666a,
    line: 0x14191b17,
};

impl Theme {
    /// Whether it is dark. `system` is the answer for the theme of the system.
    pub fn is_dark(self, system: bool) -> bool {
        match self {
            Theme::System => system,
            Theme::Light | Theme::Paper => false,
            Theme::Dark | Theme::Midnight | Theme::Black => true,
        }
    }

    pub fn colors(self, system_is_dark: bool) -> Colors {
        match self {
            Theme::System if !system_is_dark => LIGHT,
            Theme::System | Theme::Dark => DARK,
            Theme::Light => LIGHT,
            Theme::Paper => Colors {
                bg: 0xf8f3e9,
                rail: 0xe9e0cf,
                pane: 0xfffbf3,
                sheet: 0xfffbf3,
                up: [0xfffbf3, 0xeee6d8, 0xe3d9c7],
                ink: 0x231c12,
                dim: 0x5f5546,
                faint: 0x625848,
                line: 0x231c121c,
            },
            Theme::Midnight => Colors {
                bg: 0x0f1626,
                rail: 0x0a0f1c,
                pane: 0x172036,
                sheet: 0x172036,
                up: [0x172036, 0x1f2a45, 0x2a3757],
                ink: 0xe9eefa,
                dim: 0x9dabc8,
                faint: 0x8f9dbb,
                line: DARK.line,
            },
            Theme::Black => Colors {
                bg: 0x000000,
                rail: 0x000000,
                pane: 0x0c0e0f,
                sheet: 0x121516,
                up: [0x111415, 0x1a1e20, 0x262b2e],
                line: 0xffffff1c,
                ..DARK
            },
        }
    }
}
