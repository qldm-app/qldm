//! Detects browsers and registers the native messaging host.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;

use qldm_host::register::{self, Places};
pub use qldm_host::register::{Family, family};
use qldm_host::stores::STORES;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Browser {
    pub name: &'static str,
    pub page: &'static str,
    pub installed: bool,
    pub registered: bool,
    pub seen: Option<u64>,
    /// The page of the extension in the store of the browser
    pub store: Option<String>,
}

/// Name and the page with the extensions.
const PAGES: [(&str, &str); 10] = [
    ("Chrome", "chrome://extensions"),
    ("Edge", "edge://extensions"),
    ("Brave", "brave://extensions"),
    ("Opera", "opera://extensions"),
    ("Vivaldi", "vivaldi://extensions"),
    ("Chromium", "chrome://extensions"),
    ("Firefox", TEMPORARY),
    ("LibreWolf", TEMPORARY),
    ("Waterfox", TEMPORARY),
    ("Zen", TEMPORARY),
];
const TEMPORARY: &str = "about:debugging#/runtime/this-firefox";

#[cfg(windows)]
fn programs(browser: &str) -> &'static [&'static str] {
    match browser {
        "Chrome" => &["chrome.exe"],
        "Edge" => &["msedge.exe"],
        "Brave" => &["brave.exe"],
        "Opera" => &["opera.exe"],
        "Vivaldi" => &["vivaldi.exe"],
        "Chromium" => &["chromium.exe"],
        "LibreWolf" => &["librewolf.exe"],
        "Waterfox" => &["waterfox.exe"],
        "Zen" => &["zen.exe"],
        _ => &["firefox.exe"],
    }
}
#[cfg(unix)]
use register::{find_program as program, programs};

/// Finds a program in the list of started programs or in the list of browsers.
#[cfg(windows)]
fn program(exe: &str) -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let roots = || [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().map(RegKey::predef);
    let command = |root: &RegKey, key: &str| {
        let command: String = root.open_subkey(key).ok()?.get_value("").ok()?;
        // A path in quotation marks can be followed by arguments.
        let path = match command.strip_prefix('"') {
            Some(rest) => rest.split('"').next()?,
            None => &command,
        };
        Some(PathBuf::from(path))
    };
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    let started = roots().filter_map(|root| command(&root, &path));
    let listed = roots().flat_map(|root| {
        let clients = r"Software\Clients\StartMenuInternet";
        let names: Vec<String> = root
            .open_subkey(clients)
            .map(|key| key.enum_keys().flatten().collect())
            .unwrap_or_default();
        let commands: Vec<PathBuf> = names
            .iter()
            .filter_map(|name| command(&root, &format!(r"{clients}\{name}\shell\open\command")))
            .collect();
        commands
    });
    started
        .chain(listed)
        .filter(|path| path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(exe)))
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
    let is_registered = |name| {
        let name = register::registers_as(name);
        registered
            .iter()
            .any(|(b, h)| *b == name && h.as_deref() == Some(&*host))
    };
    Ok(PAGES
        .iter()
        .map(|(name, page)| Browser {
            name,
            page,
            installed: find(name).is_some(),
            registered: is_registered(name),
            seen: register::seen(&places, name),
            store: STORES.page(name),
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

/// Opens a browser, with the page of the extension in its store if it is published there.
pub fn open(name: &str) -> io::Result<()> {
    let program = find(name).ok_or_else(|| io::Error::other(format!("{name} was not found")))?;
    let page = STORES.page(name);
    #[cfg(windows)]
    return std::process::Command::new(&program).args(page).spawn().map(drop);
    #[cfg(unix)]
    return crate::shell::run(&program, page.as_deref());
}

pub fn extension() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if crate::image::file().is_some() {
        return crate::image::extension()
            .ok()
            .filter(|p| p.join("manifest.json").is_file());
    }
    let exe = std::env::current_exe().ok()?;
    let repository = exe.ancestors().nth(3).map(|p| p.join("extension"));
    let candidates = [Some(qldm_ipc::resource("extension")), repository];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.join(OsStr::new("manifest.json")).is_file())
}
