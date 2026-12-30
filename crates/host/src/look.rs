//! Appearance of the application window, which the extension uses for its button and panels.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Debug, PartialEq)]
pub struct Look {
    dark: bool,
    glass: bool,
    /// In percent.
    transparency: u8,
    /// The code of the chosen language; nothing for the one of the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
}

/// The appearance settings in `desktop.json`.
#[derive(Deserialize)]
#[serde(default)]
struct Chosen {
    theme: String,
    glass: bool,
    transparency: u8,
    language: Option<String>,
}

impl Default for Chosen {
    fn default() -> Self {
        Chosen {
            theme: "system".into(),
            glass: true,
            transparency: 50,
            language: None,
        }
    }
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
    let dark = match chosen.theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => !light?,
    };
    Some(Look {
        dark,
        glass: chosen.glass && transparent != Some(false),
        transparency: chosen.transparency.min(100),
        language: chosen.language,
    })
}

#[cfg(windows)]
fn system(name: &str) -> Option<bool> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    Some(key.ok()?.get_value::<u32, _>(name).ok()? != 0)
}

/// Linux has no setting for transparency.
#[cfg(unix)]
fn system(name: &str) -> Option<bool> {
    (name == "AppsUseLightTheme").then_some(())?;
    let scheme = setting("org.freedesktop.appearance", "color-scheme")?;
    Some(u32::try_from(scheme).ok()? != 1)
}

/// A setting of the desktop, from the settings portal.
#[cfg(unix)]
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
}
