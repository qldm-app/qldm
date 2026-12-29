//! Registers the native messaging host for each browser.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::{CHROMIUM_IDS, FIREFOX_ID, HOST_NAME};

pub const BROWSERS: [(&str, &str); 5] = [
    ("Chrome", r"Google\Chrome\NativeMessagingHosts"),
    ("Edge", r"Microsoft\Edge\NativeMessagingHosts"),
    ("Brave", r"BraveSoftware\Brave-Browser\NativeMessagingHosts"),
    ("Chromium", r"Chromium\NativeMessagingHosts"),
    ("Firefox", r"Mozilla\NativeMessagingHosts"),
];

pub struct Places {
    pub software: String,
    pub manifests: PathBuf,
}

impl Places {
    pub fn usual() -> io::Result<Places> {
        Ok(Places {
            software: "Software".into(),
            manifests: qldm_ipc::data_dir()?.join("browsers"),
        })
    }

    fn key(&self, browser: &str) -> String {
        format!(r"{}\{browser}\{HOST_NAME}", self.software)
    }

    fn sign(&self, browser: &str) -> PathBuf {
        self.manifests.join(format!("{browser}.seen"))
    }

    fn manifest(&self, browser: &str) -> PathBuf {
        let firefox = browser == "Firefox";
        self.manifests
            .join(if firefox { "firefox.json" } else { "chromium.json" })
    }
}

fn manifest(host: &Path, firefox: bool) -> Value {
    let mut m = json!({
        "name": HOST_NAME,
        "description": "Sends browser downloads to QLDM",
        "path": host,
        "type": "stdio",
    });
    if firefox {
        m["allowed_extensions"] = json!([FIREFOX_ID]);
    } else {
        let origins = CHROMIUM_IDS.iter().map(|id| format!("chrome-extension://{id}/"));
        m["allowed_origins"] = origins.collect();
    }
    m
}

pub fn install(places: &Places, host: &Path) -> io::Result<()> {
    if !host.is_file() {
        return Err(io::Error::other(format!("{} is missing", host.display())));
    }
    std::fs::create_dir_all(&places.manifests)?;
    for (browser, key) in BROWSERS {
        let file = places.manifest(browser);
        std::fs::write(&file, serde_json::to_vec_pretty(&manifest(host, browser == "Firefox"))?)?;
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(places.key(key))?;
        key.set_value("", &file.as_os_str())?;
    }
    Ok(())
}

pub(crate) fn absent_is_fine(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

pub fn uninstall(places: &Places) -> io::Result<()> {
    for (browser, key) in BROWSERS {
        absent_is_fine(RegKey::predef(HKEY_CURRENT_USER).delete_subkey(places.key(key)))?;
        absent_is_fine(std::fs::remove_file(places.manifest(browser)))?;
    }
    for (browser, _) in BROWSERS {
        absent_is_fine(std::fs::remove_file(places.sign(browser)))?;
    }
    absent_is_fine(std::fs::remove_dir(&places.manifests))
}

pub fn note_seen(places: &Places) {
    if let Some(browser) = calling_browser() {
        let _ = std::fs::write(places.sign(browser), "");
    }
}

pub fn seen(places: &Places, browser: &str) -> Option<u64> {
    let changed = std::fs::metadata(places.sign(browser)).ok()?.modified().ok()?;
    Some(changed.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

fn calling_browser() -> Option<&'static str> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut processes = std::collections::HashMap::new();
    // SAFETY: the size is set as documented, names are zero-terminated within their array, and the handle is closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let name = entry.szExeFile.split(|&c| c == 0).next().unwrap_or_default();
            let name = String::from_utf16_lossy(name).to_ascii_lowercase();
            processes.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    let mut pid = std::process::id();
    for _ in 0..4 {
        let (parent, name) = processes.get(&pid)?;
        let browser = match name.as_str() {
            "chrome.exe" => Some("Chrome"),
            "msedge.exe" => Some("Edge"),
            "brave.exe" => Some("Brave"),
            "chromium.exe" => Some("Chromium"),
            "firefox.exe" => Some("Firefox"),
            _ => None,
        };
        if browser.is_some() {
            return browser;
        }
        pid = *parent;
    }
    None
}

pub fn registered(places: &Places) -> Vec<(&'static str, Option<PathBuf>)> {
    let host = |key: &str| {
        let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(places.key(key)).ok()?;
        let file: String = key.get_value("").ok()?;
        let manifest: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        let host = PathBuf::from(manifest["path"].as_str()?);
        host.is_file().then_some(host)
    };
    BROWSERS.iter().map(|(browser, key)| (*browser, host(key))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registering_and_taking_it_back() {
        let root = format!(r"Software\qldm-test-{}", std::process::id());
        let dir = testkit::folder("host", "register");
        let places = Places {
            software: root.clone(),
            manifests: dir.join("browsers"),
        };
        let host = dir.join("qldm-host.exe");
        assert!(install(&places, &host).is_err(), "there is no such program yet");
        std::fs::write(&host, "").unwrap();
        uninstall(&places).unwrap();
        install(&places, &host).unwrap();
        install(&places, &host).unwrap();
        assert!(registered(&places).iter().all(|(_, h)| h.as_deref() == Some(&*host)));
        let read = |name: &str| std::fs::read_to_string(places.manifests.join(name)).unwrap();
        assert!(read("firefox.json").contains(FIREFOX_ID) && !read("firefox.json").contains("allowed_origins"));
        assert!(read("chromium.json").contains(&format!("chrome-extension://{}/", CHROMIUM_IDS[0])));
        uninstall(&places).unwrap();
        assert!(registered(&places).iter().all(|(_, h)| h.is_none()));
        assert!(!places.manifests.exists());
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&root).unwrap();
    }
}
