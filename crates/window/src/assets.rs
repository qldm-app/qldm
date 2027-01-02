//! Embedded icons.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const ICONS: &[(&str, &str)] = &[
    (
        "settings",
        "M4 7h9M17 7h3M4 17h3M11 17h9M15 9.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM9 19.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z",
    ),
    (
        "disc",
        "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 14.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z",
    ),
    ("film", "M4 5h16v14H4zM10 9l5 3-5 3z"),
    ("prog", "M4 5h16v14H4zM4 9h16"),
    ("zip", "M5 3h14v18H5zM12 3v3M12 8v2M12 12v5"),
    ("doc", "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6"),
    ("file", "M6 3h8l4 4v14H6zM14 3v4h4"),
    ("picture", "M4 5h16v14H4zM4 16l5-5 4 4 2.5-2.5L20 17M15.5 9v.1"),
    (
        "note",
        "M9 18V5l10-2v13M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM19 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z",
    ),
    ("find", "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM16 16l4 4"),
    ("warn", "M12 4l9 16H3zM12 10v4M12 17v.2"),
    ("minimise", "M7 12h10"),
    ("maximise", "M7 7h10v10H7z"),
    ("restore", "M7 9.5h7.5V17H7zM9.5 9.5V7H17v7.5h-2.5"),
    ("close", "M7 7l10 10M17 7L7 17"),
    ("grip", "M9 7v.1M9 12v.1M9 17v.1M15 7v.1M15 12v.1M15 17v.1"),
    ("ok", "M5 12.5l4.5 4.5L19 7.5"),
    ("folder", "M3 6h7l2 2h9v11H3z"),
    ("pause", "M9 6v12M15 6v12"),
    ("play", "M8 5.5v13l10-6.5z"),
    ("watch", "M4 5h16v12H4zM10.5 8.5v5l4-2.5zM8 21h8"),
    (
        "phone",
        "M8 3h8a1.5 1.5 0 0 1 1.5 1.5v15A1.5 1.5 0 0 1 16 21H8a1.5 1.5 0 0 1-1.5-1.5v-15A1.5 1.5 0 0 1 8 3zM11 18h2",
    ),
    ("down", "M7 10l5 5 5-5"),
    ("right", "M10 7l5 5-5 5"),
    ("up", "M7 14l5-5 5 5"),
    ("bell", "M6 17V11a6 6 0 0 1 12 0v6l1.5 1.5h-15zM10 21h4"),
    (
        "net",
        "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3 12h18M12 3c6 6 6 12 0 18M12 3c-6 6-6 12 0 18",
    ),
    ("disk", "M4 13h16v6H4zM4 13l3-8h10l3 8M16 16v.1"),
    ("ask", "M4 5h16v11H11l-4 4v-4H4zM9.5 9a2.5 2.5 0 1 1 2.5 2.7M12 13.5v.1"),
    (
        "eye",
        "M2 12c5-8 15-8 20 0-5 8-15 8-20 0zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
    ),
    ("download", "M12 4v11M7 11l5 5 5-5M5 20h14"),
    ("info", "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5M12 8v.1"),
    ("more", "M6 12v.1M12 12v.1M18 12v.1"),
    ("add", "M12 5v14M5 12h14"),
    ("copy", "M9 8h11v12H9zM15 8V4H4v12h5"),
    ("remove", "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13M10.5 11v5M13.5 11v5"),
    ("again", "M19.5 12a7.5 7.5 0 1 1-2.4-5.5M19.5 4v4.5H15"),
    (
        "link",
        "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1",
    ),
    ("open", "M13 5h6v6M19 5l-9 9M10 6H5v13h13v-5"),
    ("limit", "M4 17a8.5 8.5 0 1 1 16 0M12 15l3.5-5"),
    ("first", "M6 5h12M12 20V9M7.5 13L12 8.5l4.5 4.5"),
    ("last", "M6 19h12M12 4v11M7.5 11l4.5 4.5 4.5-4.5"),
    ("list", "M4 7h16M4 12h16M4 17h16"),
    ("table", "M4 5h16v14H4zM4 10h16M4 14.5h16M10 10v9"),
    ("columns", "M4 5h16v14H4zM9.5 5v14M14.5 5v14"),
    ("panel", "M4 5h16v14H4zM14.5 5v14"),
    ("queue", "M4 7h10M4 12h10M4 17h6M17 11v8M14 16l3 3 3-3"),
    ("feed", "M5 19v.1M5 12a7 7 0 0 1 7 7M5 5a14 14 0 0 1 14 14"),
    ("clock", "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7.5V12l3 2.5"),
    ("chart", "M4 20h16M7 16v-5M12 16V6M17 16v-8"),
    ("tiles", "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z"),
    ("key", "M8 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM12 12h9M18 12v3.5"),
    ("crew", "M3 5h12v9H3zM9 14v5M5 19h8M18 9h3v10h-3z"),
    ("share", "M12 15V4M8 8l4-4 4 4M5 12v8h14v-8"),
    ("stop", "M7 7h10v10H7z"),
    ("edit", "M5 19l1-4L16.5 4.5l3 3L9 18z"),
];

pub struct Assets;

pub fn path(icon: &str) -> SharedString {
    debug_assert!(ICONS.iter().any(|(n, _)| *n == icon), "there is no icon {icon}");
    format!("own/{icon}.svg").into()
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("own/").and_then(|p| p.strip_suffix(".svg"));
        let name = name.or(match path {
            "icons/check.svg" => Some("ok"),
            "icons/chevron-right.svg" => Some("right"),
            "icons/chevron-down.svg" => Some("down"),
            "icons/chevron-up.svg" => Some("up"),
            "icons/close.svg" | "icons/circle-x.svg" => Some("close"),
            "icons/search.svg" => Some("find"),
            _ => None,
        });
        let icon = ICONS.iter().find(|(n, _)| Some(*n) == name);
        Ok(icon.map(|(name, path)| {
            let width = if matches!(*name, "more" | "grip") { 2.4 } else { 1.5 };
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"##
            );
            Cow::Owned(svg.into_bytes())
        }))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(n, _)| path(n)).collect())
    }
}
