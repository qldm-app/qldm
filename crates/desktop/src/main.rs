#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod notify;

#[cfg(windows)]
use qldm_system::{browsers, follow, places, prefs, shell, single};

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    app::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("only for Windows");
}
