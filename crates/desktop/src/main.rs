#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod notes;
#[cfg_attr(target_os = "linux", path = "linux/notify.rs")]
#[cfg_attr(target_os = "macos", path = "mac/notify.rs")]
mod notify;
#[cfg_attr(target_os = "linux", path = "linux/tray.rs")]
mod tray;

use qldm_system::{browsers, follow, places, prefs, shell, single};

fn main() -> std::process::ExitCode {
    app::main()
}
