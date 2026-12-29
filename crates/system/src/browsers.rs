//! Detects browsers and registers the native messaging host.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;

use qldm_host::register::{self, Places};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Browser {
    pub name: &'static str,
    pub page: &'static str,
    pub installed: bool,
    pub registered: bool,
    pub seen: Option<u64>,
}

/// Name and the page with the extensions.
#[cfg(windows)]
const PAGES: [(&str, &str); 4] = [
    ("Chrome", "chrome://extensions"),
    ("Edge", "edge://extensions"),
    ("Brave", "brave://extensions"),
    ("Firefox", "about:debugging#/runtime/this-firefox"),
];
#[cfg(unix)]
const PAGES: [(&str, &str); 5] = [
    ("Chrome", "chrome://extensions"),
    ("Chromium", "chrome://extensions"),
    ("Edge", "edge://extensions"),
    ("Brave", "brave://extensions"),
    ("Firefox", "about:debugging#/runtime/this-firefox"),
];

#[cfg(windows)]
fn programs(browser: &str) -> &'static [&'static str] {
    match browser {
        "Chrome" => &["chrome.exe"],
        "Edge" => &["msedge.exe"],
        "Brave" => &["brave.exe"],
        _ => &["firefox.exe"],
    }
}
#[cfg(unix)]
use register::{find_program as program, programs};

#[cfg(windows)]
fn program(exe: &str) -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| {
            RegKey::predef(root)
                .open_subkey(&key)
                .ok()?
                .get_value::<String, _>("")
                .ok()
        })
        .map(|path| PathBuf::from(path.trim_matches('"')))
        .find(|path| path.is_file())
}

/// The installed program of a browser.
fn find(name: &str) -> Option<PathBuf> {
    programs(name).iter().find_map(|p| program(p))
}

pub fn all() -> io::Result<Vec<Browser>> {
    let places = Places::usual()?;
    let host = register::program()?;
    let registered = register::registered(&places);
    Ok(PAGES
        .iter()
        .map(|(name, page)| Browser {
            name,
            page,
            installed: find(name).is_some(),
            registered: registered
                .iter()
                .any(|(b, h)| b == name && h.as_deref() == Some(&*host)),
            seen: register::seen(&places, name),
        })
        .collect())
}

pub fn set_up(force: bool) -> io::Result<()> {
    let places = Places::usual()?;
    let host = register::program()?;
    if force || register::is_incomplete(&places) {
        register::install(&places, &host)
    } else {
        Ok(())
    }
}

pub fn open(name: &str) -> io::Result<()> {
    let program = find(name).ok_or_else(|| io::Error::other(format!("{name} was not found")))?;
    #[cfg(windows)]
    return crate::shell::open(program.as_os_str());
    #[cfg(unix)]
    return crate::shell::run(&program);
}

pub fn extension() -> Option<PathBuf> {
    #[cfg(unix)]
    if crate::image::file().is_some() {
        return crate::image::extension()
            .ok()
            .filter(|p| p.join("manifest.json").is_file());
    }
    let exe = std::env::current_exe().ok()?;
    let repository = exe.ancestors().nth(3).map(|p| p.join("extension"));
    let candidates = [Some(exe.with_file_name("extension")), repository];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.join(OsStr::new("manifest.json")).is_file())
}
