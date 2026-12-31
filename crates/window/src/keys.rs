//! Keyboard shortcuts.

use gpui::{App, KeyBinding, actions};

actions!(
    qldm,
    [
        Find, Add, Paste, Up, Down, Left, Right, MoreUp, MoreDown, All, Enter, Details, PauseOrGo, Remove, Reveal,
        GoNow, GoLibrary, GoSettings, Escape, Agree, Close, Quit,
    ]
);

macro_rules! main {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

pub fn bind(cx: &mut App) {
    let list = Some("Downloads");
    let page = Some("QLDM && !Input");
    cx.bind_keys([
        KeyBinding::new(main!("k"), Find, Some("QLDM")),
        KeyBinding::new(main!("f"), Find, Some("QLDM")),
        KeyBinding::new(main!("n"), Add, Some("QLDM")),
        KeyBinding::new(main!("v"), Paste, page),
        KeyBinding::new(main!("1"), GoNow, Some("QLDM")),
        KeyBinding::new(main!("2"), GoLibrary, Some("QLDM")),
        KeyBinding::new(main!(","), GoSettings, Some("QLDM")),
        KeyBinding::new(main!("w"), Close, Some("QLDM")),
        KeyBinding::new("escape", Escape, Some("QLDM")),
        KeyBinding::new("enter", Agree, Some("Choice")),
        KeyBinding::new("up", Up, list),
        KeyBinding::new("down", Down, list),
        KeyBinding::new("left", Left, list),
        KeyBinding::new("right", Right, list),
        KeyBinding::new("shift-up", MoreUp, list),
        KeyBinding::new("shift-down", MoreDown, list),
        KeyBinding::new(main!("a"), All, list),
        KeyBinding::new("enter", Enter, list),
        KeyBinding::new(main!("d"), Details, page),
        KeyBinding::new("space", PauseOrGo, list),
        KeyBinding::new("delete", Remove, page),
        KeyBinding::new(main!("backspace"), Remove, page),
        KeyBinding::new(main!("e"), Reveal, page),
    ]);
}
