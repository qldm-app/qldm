//! Appearance of the application window, which the extension uses for its button and panels.

use std::collections::BTreeMap;

use qldm_ipc::colors::{Accent, Theme};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Debug, PartialEq)]
pub struct Look {
    dark: bool,
    glass: bool,
    /// In percent.
    transparency: u8,
    /// Colors by their name in the style sheets of the extension
    colors: BTreeMap<&'static str, String>,
    /// The code of the chosen language; nothing for the one of the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
}

/// The appearance settings in `desktop.json`.
#[derive(Deserialize)]
#[serde(default)]
struct Chosen {
    #[serde(deserialize_with = "known")]
    theme: Theme,
    #[serde(deserialize_with = "known")]
    accent: Accent,
    glass: bool,
    transparency: u8,
    language: Option<String>,
}

impl Default for Chosen {
    fn default() -> Self {
        Chosen {
            theme: Theme::System,
            accent: Accent::Orange,
            glass: true,
            transparency: 50,
            language: None,
        }
    }
}

/// The usual value instead of one that this version does not know.
fn known<'de, D: serde::Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(from: D) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn colors(theme: Theme, accent: Accent, dark: bool) -> BTreeMap<&'static str, String> {
    let (own, (key, on_key)) = (theme.colors(dark), accent.key(dark));
    let [up, up2, up3] = own.up;
    let all = [
        ("key", key),
        ("on-key", on_key),
        ("bg", own.bg),
        ("pane", own.pane),
        ("sheet", own.sheet),
        ("up", up),
        ("up2", up2),
        ("up3", up3),
        ("ink", own.ink),
        ("dim", own.dim),
    ];
    let mut all: BTreeMap<_, _> = all.map(|(name, c)| (name, format!("#{c:06x}"))).into();
    all.insert("line", format!("#{:08x}", own.line));
    all
}

/// The current appearance, or nothing if the theme of the system is unknown.
pub fn look() -> Option<Look> {
    let file = qldm_ipc::data_dir().ok()?.join("desktop.json");
    let chosen = std::fs::read(file).ok().and_then(|t| serde_json::from_slice(&t).ok());
    worn(
        chosen.unwrap_or_default(),
        system("AppsUseLightTheme"),
        system("EnableTransparency"),
    )
}

fn worn(chosen: Chosen, light: Option<bool>, transparent: Option<bool>) -> Option<Look> {
    let dark = match chosen.theme {
        Theme::System => !light?,
        theme => theme.is_dark(false),
    };
    Some(Look {
        dark,
        glass: chosen.glass && transparent != Some(false),
        transparency: chosen.transparency.min(100),
        colors: colors(chosen.theme, chosen.accent, dark),
        language: chosen.language,
    })
}

#[cfg(windows)]
fn system(name: &str) -> Option<bool> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    Some(key.ok()?.get_value::<u32, _>(name).ok()? != 0)
}

#[cfg(target_os = "macos")]
fn system(name: &str) -> Option<bool> {
    use objc2_core_foundation::{CFBoolean, CFPreferencesCopyAppValue, CFString, kCFPreferencesCurrentApplication};
    // SAFETY: a constant of the system.
    let mine = unsafe { kCFPreferencesCurrentApplication };
    let value = |key: &str, of: &CFString| CFPreferencesCopyAppValue(&CFString::from_str(key), of);
    if name == "AppsUseLightTheme" {
        // The value is absent in light mode.
        let style = value("AppleInterfaceStyle", mine);
        let dark = style.is_some_and(|s| s.downcast_ref::<CFString>().is_some_and(|s| s.to_string() == "Dark"));
        return Some(!dark);
    }
    let reduced = value("reduceTransparency", &CFString::from_str("com.apple.universalaccess"))?;
    Some(!reduced.downcast_ref::<CFBoolean>()?.as_bool())
}

/// Linux has no setting for transparency.
#[cfg(target_os = "linux")]
fn system(name: &str) -> Option<bool> {
    (name == "AppsUseLightTheme").then_some(())?;
    let scheme = setting("org.freedesktop.appearance", "color-scheme")?;
    Some(u32::try_from(scheme).ok()? != 1)
}

/// A setting of the desktop, from the settings portal.
#[cfg(target_os = "linux")]
pub fn setting(group: &'static str, name: &'static str) -> Option<zbus::OwnedVariant> {
    use zbus::{OwnedVariant, Variant};
    let ask = async move {
        let bus = zbus::Connection::session().await.ok()?;
        let portal = "org.freedesktop.portal.Desktop";
        let path = "/org/freedesktop/portal/desktop";
        let interface = "org.freedesktop.portal.Settings";
        // "ReadOne" is missing in older versions. "Read" puts the variant into another one.
        let which = (group, name);
        let answer = bus.call_method(Some(portal), path, Some(interface), "Read", &which);
        let mut value: Variant = answer.await.ok()?.body().deserialize::<OwnedVariant>().ok()?.into();
        while let Variant::Variant(inner) = value {
            value = *inner;
        }
        OwnedVariant::try_from(value).ok()
    };
    // The first request may start the portal.
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send(pollster::block_on(ask)));
    told.recv_timeout(std::time::Duration::from_secs(2)).ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_of_the_system_applies_unless_another_is_set() {
        let set = |json: &str| serde_json::from_str::<Chosen>(json).unwrap();
        let look = |dark, glass, transparency| {
            Some(Look {
                dark,
                glass,
                transparency,
                colors: colors(Theme::System, Accent::Orange, dark),
                language: None,
            })
        };
        assert_eq!(worn(set("{}"), Some(false), Some(true)), look(true, true, 50));
        assert_eq!(worn(set("{}"), Some(true), Some(false)), look(false, false, 50));
        assert_eq!(worn(set("{}"), None, None), None);
        let urdu = worn(set(r#"{"language": "ur"}"#), Some(true), None).unwrap();
        assert_eq!(urdu.language.as_deref(), Some("ur"));
        let own = r#"{"theme": "dark", "glass": false, "transparency": 200, "compact": true}"#;
        assert_eq!(worn(set(own), Some(true), Some(true)), look(true, false, 100));
        assert_eq!(
            worn(set(r#"{"theme": "light"}"#), Some(false), None),
            look(false, true, 50)
        );
    }

    #[test]
    fn colors_of_the_theme_and_the_accent() {
        let look = |json: &str, light| worn(serde_json::from_str(json).unwrap(), Some(light), None).unwrap();
        let blue = look(r#"{"theme": "midnight", "accent": "blue"}"#, true);
        assert!(blue.dark, "whatever the system uses");
        assert_eq!((&*blue.colors["key"], &*blue.colors["bg"]), ("#5ea8ff", "#0f1626"));
        assert!(look(r#"{"theme": "black"}"#, true).dark && !look(r#"{"theme": "paper"}"#, false).dark);
        let green = look(r#"{"accent": "green"}"#, true);
        assert_eq!(
            (&*green.colors["key"], &*green.colors["on-key"]),
            ("#297a35", "#ffffff")
        );
        let line = &look(r#"{"theme": "light"}"#, false).colors["line"];
        assert_eq!(line, "#14191b17");
        let newer = look(r#"{"theme": "sunset", "accent": "gold", "glass": false}"#, false);
        assert!(newer.dark && !newer.glass);
        assert_eq!(newer.colors["key"], "#ff7f2a");
    }
}
