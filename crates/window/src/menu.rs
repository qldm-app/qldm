//! The menu bar of macOS, and what macOS asks of the application.

use gpui::{App, Application, Menu, MenuItem, OsAction};
use qldm_language::t;
use qldm_system::shell;
use qldm_system::single::{self, Order, Seat};

use crate::keys::{Add, Close, Find, GoLibrary, GoNow, GoSettings, Quit};

/// macOS sees one application in the program of the menu bar icon and in this one, and may ask either of them. The
/// other one decides.
pub fn forward(application: &Application) {
    let tell = |order: Order| drop(std::thread::spawn(move || single::tell(Seat::Clock, &order)));
    application.on_reopen(move |_| tell(Order::Show));
    application.on_open_urls(move |links| {
        let links = links.into_iter().map(|l| shell::path_of(&l).unwrap_or(l));
        tell(Order::Add(links.collect()));
    });
}

pub fn create(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
    cx.on_action(|_: &Quit, _| {
        std::thread::spawn(|| single::tell(Seat::Clock, &Order::Quit));
    });
    set(cx);
}

/// Sets the menus in the current language.
pub fn set(cx: &mut App) {
    use gpui_component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.set_menus([
        Menu::new("QLDM").items([
            MenuItem::action(t!("Settings"), GoSettings),
            MenuItem::separator(),
            MenuItem::action(t!("Quit"), Quit),
        ]),
        Menu::new(t!("Downloads")).items([
            MenuItem::action(t!("Add download"), Add),
            MenuItem::action(t!("Search"), Find),
            MenuItem::separator(),
            MenuItem::action(t!("Close"), Close),
        ]),
        Menu::new(t!("Edit")).items([
            MenuItem::os_action(t!("Undo"), Undo, OsAction::Undo),
            MenuItem::os_action(t!("Redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t!("Cut"), Cut, OsAction::Cut),
            MenuItem::os_action(t!("Copy"), Copy, OsAction::Copy),
            MenuItem::os_action(t!("Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(t!("Select all"), SelectAll, OsAction::SelectAll),
        ]),
        Menu::new(t!("View")).items([
            MenuItem::action(t!("Downloads"), GoNow),
            MenuItem::action(t!("Completed"), GoLibrary),
        ]),
    ]);
}
