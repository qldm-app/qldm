//! Detects browsers and registers the native messaging host.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;

use qldm_host::register::{self, Places};
use serde::Serialize;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Browser {
    pub name: &'static str,
    pub page: &'static str,
    pub installed: bool,
    pub registered: bool,
    pub seen: Option<u64>,
}

const PAGES: [(&str, &str, &str); 4] = [
    ("Chrome", "chrome.exe", "chrome://extensions"),
    ("Edge", "msedge.exe", "edge://extensions"),
    ("Brave", "brave.exe", "brave://extensions"),
    ("Firefox", "firefox.exe", "about:debugging#/runtime/this-firefox"),
];

pub fn beside(name: &str) -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

fn program(exe: &str) -> Option<PathBuf> {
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

pub fn all() -> io::Result<Vec<Browser>> {
    let places = Places::usual()?;
    let host = beside("qldm-host.exe")?;
    let registered = register::registered(&places);
    Ok(PAGES
        .iter()
        .map(|(name, exe, page)| Browser {
            name,
            page,
            installed: program(exe).is_some(),
            registered: registered
                .iter()
                .any(|(b, h)| b == name && h.as_deref() == Some(&*host)),
            seen: register::seen(&places, name),
        })
        .collect())
}

pub fn set_up(force: bool) -> io::Result<()> {
    let places = Places::usual()?;
    let missing = register::registered(&places).iter().any(|(_, host)| host.is_none());
    if force || missing {
        register::install(&places, &beside("qldm-host.exe")?)
    } else {
        Ok(())
    }
}

pub fn open(name: &str) -> io::Result<()> {
    let found = PAGES
        .iter()
        .find(|(n, ..)| *n == name)
        .and_then(|(_, exe, _)| program(exe));
    let program = found.ok_or_else(|| io::Error::other(format!("{name} was not found")))?;
    crate::shell::open(program.as_os_str())
}

pub fn extension() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let repository = exe.ancestors().nth(3).map(|p| p.join("extension"));
    let candidates = [Some(exe.with_file_name("extension")), repository];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.join(OsStr::new("manifest.json")).is_file())
}
