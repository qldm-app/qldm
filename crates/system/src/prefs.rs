//! Settings of the desktop application, stored separately from those of the daemon.

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The code of the language; by default, that of the system
    pub language: Option<String>,
    pub theme: Theme,
    pub accent: Accent,
    pub glass: bool,
    /// How see-through the glass is, in percent.
    pub transparency: u8,
    pub notify_finished: bool,
    pub notify_failed: bool,
    pub notify_started: bool,
    pub sound: bool,
    /// Played when downloads are completed, instead of the sound of the system
    pub sound_file: Option<PathBuf>,
    pub quiet_in_full_screen: bool,
    pub after: After,
    pub finished_card: bool,
    /// The small window that stays in front of others
    pub mini: bool,
    /// Its top left corner, in physical pixels
    pub mini_at: Option<(i32, i32)>,
    pub less_motion: bool,
    pub compact: bool,
    pub close_to_tray: bool,
    pub video: Option<Taken>,
    pub welcomed: bool,
    /// Offers the extension until a browser has it.
    pub offer_browsers: bool,
    pub told_about_tray: bool,
    pub told_about_asking: bool,
    pub told_version: Option<String>,
    pub main: Option<Spot>,
    /// How the downloads are shown.
    pub view: View,
    /// The columns of the table from the start to the end. Empty: the usual ones.
    pub columns: Vec<ColumnWidth>,
    pub sort: Option<Sort>,
}

impl Prefs {
    /// Takes over preferences from another computer, except for what belongs to this one.
    pub fn import(&mut self, from: Prefs) {
        let now = std::mem::take(self);
        *self = Prefs {
            main: now.main,
            mini_at: now.mini_at,
            sound_file: from.sound_file.clone().filter(|f| f.is_file()),
            welcomed: now.welcomed,
            offer_browsers: now.offer_browsers,
            told_about_tray: now.told_about_tray,
            told_about_asking: now.told_about_asking,
            told_version: now.told_version,
            ..from
        };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    #[default]
    Table,
    List,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnWidth {
    pub column: String,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub column: String,
    pub down: bool,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum After {
    #[default]
    Progress,
    /// The window of the download
    Window,
    Nothing,
    Main,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Taken {
    pub sound: bool,
    pub height: Option<u32>,
    pub ext: String,
    pub codec: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub screen: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            language: None,
            theme: Theme::System,
            accent: Accent::Orange,
            glass: true,
            transparency: 50,
            notify_finished: true,
            notify_failed: true,
            notify_started: true,
            sound: true,
            sound_file: None,
            quiet_in_full_screen: true,
            after: After::Progress,
            finished_card: true,
            mini: false,
            mini_at: None,
            less_motion: false,
            compact: true,
            close_to_tray: true,
            video: None,
            welcomed: false,
            offer_browsers: true,
            told_about_tray: false,
            told_about_asking: false,
            told_version: None,
            main: None,
            view: View::Table,
            columns: Vec::new(),
            sort: None,
        }
    }
}

fn path() -> io::Result<PathBuf> {
    Ok(qldm_ipc::data_dir()?.join("desktop.json"))
}

impl Prefs {
    pub fn load() -> Prefs {
        let read = path().and_then(std::fs::read);
        read.ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let path = path()?;
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, path)
    }

    pub fn alter(change: impl FnOnce(&mut Prefs)) -> io::Result<Prefs> {
        let mut now = Prefs::load();
        change(&mut now);
        now.save().map(|()| now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn those_of_an_older_version_are_kept() {
        let old = json!({"theme": "dark", "notify_failed": false, "welcomed": true, "window": {"x": 7, "width": 1366}});
        let expected = Prefs {
            theme: Theme::Dark,
            notify_failed: false,
            welcomed: true,
            ..Default::default()
        };
        assert_eq!(serde_json::from_value::<Prefs>(old).unwrap(), expected);
    }
}
