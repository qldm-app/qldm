//! Registers the native messaging host for each browser.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
#[cfg(windows)]
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::stores::STORES;
use crate::{FIREFOX_IDS, HOST_NAME, chromium_ids};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Chromium,
    Firefox,
}

pub fn family(browser: &str) -> Family {
    match browser {
        "Firefox" | "LibreWolf" | "Waterfox" | "Zen" => Family::Firefox,
        _ => Family::Chromium,
    }
}

/// Registry keys on Windows. Browsers without an own key read the one of Chrome or Firefox.
#[cfg(windows)]
pub const BROWSERS: [(&str, &str); 5] = [
    ("Chrome", r"Google\Chrome\NativeMessagingHosts"),
    ("Edge", r"Microsoft\Edge\NativeMessagingHosts"),
    ("Brave", r"BraveSoftware\Brave-Browser\NativeMessagingHosts"),
    ("Chromium", r"Chromium\NativeMessagingHosts"),
    ("Firefox", r"Mozilla\NativeMessagingHosts"),
];

/// Folders in the home folder on macOS.
#[cfg(target_os = "macos")]
pub const BROWSERS: [(&str, &str); 9] = [
    (
        "Chrome",
        "Library/Application Support/Google/Chrome/NativeMessagingHosts",
    ),
    (
        "Edge",
        "Library/Application Support/Microsoft Edge/NativeMessagingHosts",
    ),
    (
        "Brave",
        "Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts",
    ),
    ("Chromium", "Library/Application Support/Chromium/NativeMessagingHosts"),
    (
        "Opera",
        "Library/Application Support/com.operasoftware.Opera/NativeMessagingHosts",
    ),
    ("Vivaldi", "Library/Application Support/Vivaldi/NativeMessagingHosts"),
    ("Firefox", "Library/Application Support/Mozilla/NativeMessagingHosts"),
    (
        "LibreWolf",
        "Library/Application Support/LibreWolf/NativeMessagingHosts",
    ),
    ("Waterfox", "Library/Application Support/Waterfox/NativeMessagingHosts"),
];

/// Folders in the home folder on Linux.
#[cfg(target_os = "linux")]
pub const BROWSERS: [(&str, &str); 9] = [
    ("Chrome", ".config/google-chrome/NativeMessagingHosts"),
    ("Edge", ".config/microsoft-edge/NativeMessagingHosts"),
    ("Brave", ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts"),
    ("Chromium", ".config/chromium/NativeMessagingHosts"),
    ("Opera", ".config/opera/NativeMessagingHosts"),
    ("Vivaldi", ".config/vivaldi/NativeMessagingHosts"),
    ("Firefox", ".mozilla/native-messaging-hosts"),
    ("LibreWolf", ".librewolf/native-messaging-hosts"),
    ("Waterfox", ".waterfox/native-messaging-hosts"),
];

/// The browser whose registration another one uses.
pub fn registers_as(browser: &str) -> &str {
    if BROWSERS.iter().any(|(b, _)| *b == browser) {
        return browser;
    }
    match family(browser) {
        Family::Chromium => "Chrome",
        Family::Firefox => "Firefox",
    }
}

/// The application of a browser on macOS.
#[cfg(target_os = "macos")]
pub fn programs(browser: &str) -> &'static [&'static str] {
    match browser {
        "Chrome" => &["Google Chrome.app"],
        "Edge" => &["Microsoft Edge.app"],
        "Brave" => &["Brave Browser.app"],
        "Chromium" => &["Chromium.app"],
        "Opera" => &["Opera.app"],
        "Vivaldi" => &["Vivaldi.app"],
        "LibreWolf" => &["LibreWolf.app"],
        "Waterfox" => &["Waterfox.app"],
        "Zen" => &["Zen.app", "Zen Browser.app"],
        _ => &["Firefox.app"],
    }
}

/// The programs of a browser on Linux.
#[cfg(target_os = "linux")]
pub fn programs(browser: &str) -> &'static [&'static str] {
    match browser {
        "Chrome" => &["google-chrome-stable", "google-chrome"],
        "Edge" => &["microsoft-edge-stable", "microsoft-edge"],
        "Brave" => &["brave-browser-stable", "brave-browser", "brave"],
        "Chromium" => &["chromium", "chromium-browser"],
        "Opera" => &["opera", "opera-stable"],
        "Vivaldi" => &["vivaldi-stable", "vivaldi"],
        "LibreWolf" => &["librewolf"],
        "Waterfox" => &["waterfox"],
        "Zen" => &["zen", "zen-browser"],
        _ => &["firefox", "firefox-esr"],
    }
}

#[cfg(target_os = "macos")]
pub fn find_program(name: &str) -> Option<PathBuf> {
    let own = std::env::home_dir().map(|home| home.join("Applications"));
    let folders = [Some(PathBuf::from("/Applications")), own];
    folders
        .into_iter()
        .flatten()
        .map(|dir| dir.join(name))
        .find(|p| p.is_dir())
}

#[cfg(target_os = "linux")]
pub fn find_program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

/// The program that browsers start. For an AppImage it is a script in the data folder.
pub fn program() -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(image) = qldm_ipc::app_image() {
        use std::os::unix::fs::PermissionsExt;
        let script = Places::usual()?.manifests.join("qldm-host");
        let image = image.to_string_lossy().replace('\'', r"'\''");
        let text = format!("#!/bin/sh\nexec '{image}' --host \"$@\"\n");
        if !std::fs::read_to_string(&script).is_ok_and(|now| now == text) {
            std::fs::create_dir_all(script.parent().unwrap_or(Path::new("")))?;
            std::fs::write(&script, text)?;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        }
        return Ok(script);
    }
    qldm_ipc::beside("qldm-host")
}

pub struct Places {
    /// The registry key or folder that contains `BROWSERS`.
    pub root: String,
    pub manifests: PathBuf,
}

impl Places {
    pub fn usual() -> io::Result<Places> {
        #[cfg(windows)]
        let root = "Software".to_string();
        #[cfg(unix)]
        let root = match std::env::home_dir().map(|h| h.into_os_string().into_string()) {
            Some(Ok(home)) => home,
            _ => return Err(io::Error::other("the home folder is unknown")),
        };
        let manifests = qldm_ipc::data_dir()?.join("browsers");
        Ok(Places { root, manifests })
    }

    fn sign(&self, browser: &str) -> PathBuf {
        self.manifests.join(format!("{browser}.seen"))
    }

    #[cfg(windows)]
    fn key(&self, browser: &str) -> String {
        format!(r"{}\{browser}\{HOST_NAME}", self.root)
    }

    /// Windows keeps the registry keys for later, Linux and macOS must not create folders of browsers that are not installed.
    #[cfg(windows)]
    fn has(&self, _: &str, _: &str) -> bool {
        true
    }

    #[cfg(unix)]
    fn has(&self, browser: &str, folder: &str) -> bool {
        let profiles = Path::new(&self.root).join(folder);
        profiles.parent().is_some_and(Path::is_dir) || programs(browser).iter().any(|p| find_program(p).is_some())
    }

    #[cfg(windows)]
    fn manifest(&self, browser: &str, _: &str) -> PathBuf {
        let firefox = family(browser) == Family::Firefox;
        self.manifests
            .join(if firefox { "firefox.json" } else { "chromium.json" })
    }

    #[cfg(unix)]
    fn manifest(&self, _: &str, folder: &str) -> PathBuf {
        Path::new(&self.root).join(folder).join(format!("{HOST_NAME}.json"))
    }

    /// Windows finds the manifest with the registry, Linux and macOS by its folder.
    #[cfg(windows)]
    fn announce(&self, key: &str, manifest: &Path) -> io::Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(self.key(key))?;
        key.set_value("", &manifest.as_os_str())
    }

    #[cfg(unix)]
    fn announce(&self, _: &str, _: &Path) -> io::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    fn withdraw(&self, key: &str) -> io::Result<()> {
        absent_is_fine(RegKey::predef(HKEY_CURRENT_USER).delete_subkey(self.key(key)))
    }

    #[cfg(unix)]
    fn withdraw(&self, _: &str) -> io::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    fn announced(&self, _: &str, key: &str) -> Option<PathBuf> {
        let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(self.key(key)).ok()?;
        Some(key.get_value::<String, _>("").ok()?.into())
    }

    #[cfg(unix)]
    fn announced(&self, browser: &str, folder: &str) -> Option<PathBuf> {
        Some(self.manifest(browser, folder))
    }
}

fn manifest(host: &Path, family: Family) -> Value {
    let mut m = json!({
        "name": HOST_NAME,
        "description": "Sends browser downloads to QLDM",
        "path": host,
        "type": "stdio",
    });
    if family == Family::Firefox {
        m["allowed_extensions"] = json!(FIREFOX_IDS);
    } else {
        let origins = chromium_ids().map(|id| format!("chrome-extension://{id}/"));
        m["allowed_origins"] = origins.collect();
    }
    m
}

pub fn install(places: &Places, host: &Path) -> io::Result<()> {
    if !host.is_file() {
        return Err(io::Error::other(format!("{} is missing", host.display())));
    }
    std::fs::create_dir_all(&places.manifests)?;
    for (browser, key) in BROWSERS.into_iter().filter(|(b, k)| places.has(b, k)) {
        let file = places.manifest(browser, key);
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
        std::fs::write(&file, serde_json::to_vec_pretty(&manifest(host, family(browser)))?)?;
        places.announce(key, &file)?;
    }
    STORES.offer(&places.root)
}

pub(crate) fn absent_is_fine(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

pub fn uninstall(places: &Places) -> io::Result<()> {
    STORES.withdraw(&places.root)?;
    for (browser, key) in BROWSERS {
        places.withdraw(key)?;
        absent_is_fine(std::fs::remove_file(places.manifest(browser, key)))?;
    }
    for file in std::fs::read_dir(&places.manifests).into_iter().flatten().flatten() {
        if file.path().extension().is_some_and(|e| e == "seen") {
            absent_is_fine(std::fs::remove_file(file.path()))?;
        }
    }
    #[cfg(unix)]
    absent_is_fine(std::fs::remove_file(places.manifests.join("qldm-host")))?;
    absent_is_fine(std::fs::remove_dir(&places.manifests))
}

/// Whether a browser on this system is not registered, its host is missing, or the extensions allowed to use the
/// host have changed since.
pub fn is_incomplete(places: &Places) -> bool {
    BROWSERS
        .into_iter()
        .filter(|(browser, key)| places.has(browser, key))
        .any(|(browser, key)| match announcement(places, browser, key) {
            Some((host, told)) => told != manifest(&host, family(browser)),
            None => true,
        })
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

#[cfg(unix)]
fn calling_browser() -> Option<&'static str> {
    // Firefox in a sandbox lets the desktop start the host, but names its extension.
    let firefox = || std::env::args().any(|a| FIREFOX_IDS.contains(&a.as_str()));
    parent_browser().or_else(|| firefox().then_some("Firefox"))
}

/// Looks for the browser among the parent processes.
#[cfg(target_os = "macos")]
fn parent_browser() -> Option<&'static str> {
    use std::os::unix::ffi::OsStrExt;
    let mut pid = std::process::id() as libc::c_int;
    for _ in 0..6 {
        let mut about = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
        let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: both buffers have the sizes that are passed on; the structure is read only after success.
        let length = unsafe {
            let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
            if libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, about.as_mut_ptr().cast(), size) != size {
                return None;
            }
            pid = about.assume_init().pbi_ppid as libc::c_int;
            libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32)
        };
        let program = std::ffi::OsStr::from_bytes(&path[..length.max(0) as usize]);
        if let Some(browser) = browser_of(Path::new(program)) {
            return Some(browser);
        }
    }
    None
}

/// Looks for the browser among the parent processes.
#[cfg(target_os = "linux")]
fn parent_browser() -> Option<&'static str> {
    let mut pid = std::process::id();
    for _ in 0..6 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The name of the program is in parentheses and may contain spaces.
        pid = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?;
        let Ok(program) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
            continue;
        };
        if let Some(browser) = browser_of(&program) {
            return Some(browser);
        }
    }
    None
}

#[cfg(unix)]
pub fn browser_of(program: &Path) -> Option<&'static str> {
    match program.file_name()?.to_str()? {
        // The programs in the bundles on macOS
        "Google Chrome" => Some("Chrome"),
        "Microsoft Edge" => Some("Edge"),
        "Brave Browser" => Some("Brave"),
        "Chromium" => Some("Chromium"),
        "Opera" => Some("Opera"),
        "Vivaldi" => Some("Vivaldi"),
        // Some distributions name the program of Chromium like that of Chrome.
        "chrome" if program.iter().any(|p| p == "chromium") => Some("Chromium"),
        "chrome" => Some("Chrome"),
        "msedge" => Some("Edge"),
        "brave" => Some("Brave"),
        "chromium" | "chromium-browser" => Some("Chromium"),
        "opera" => Some("Opera"),
        "vivaldi" | "vivaldi-bin" => Some("Vivaldi"),
        "firefox" | "firefox-bin" | "firefox-esr" => Some("Firefox"),
        "librewolf" | "librewolf-bin" => Some("LibreWolf"),
        "waterfox" | "waterfox-bin" => Some("Waterfox"),
        "zen" | "zen-bin" => Some("Zen"),
        _ => None,
    }
}

#[cfg(windows)]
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
            "opera.exe" => Some("Opera"),
            "vivaldi.exe" => Some("Vivaldi"),
            "librewolf.exe" => Some("LibreWolf"),
            "waterfox.exe" => Some("Waterfox"),
            "zen.exe" => Some("Zen"),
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

/// The host and manifest that a browser finds, if the host exists.
fn announcement(places: &Places, browser: &str, key: &str) -> Option<(PathBuf, Value)> {
    let file = places.announced(browser, key)?;
    let manifest: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let host = PathBuf::from(manifest["path"].as_str()?);
    host.is_file().then_some((host, manifest))
}

pub fn registered(places: &Places) -> Vec<(&'static str, Option<PathBuf>)> {
    BROWSERS
        .iter()
        .map(|(browser, key)| (*browser, announcement(places, browser, key).map(|(host, _)| host)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registering_and_taking_it_back() {
        let dir = testkit::folder("host", "register");
        #[cfg(windows)]
        let root = format!(r"Software\qldm-test-{}", std::process::id());
        #[cfg(unix)]
        let root = dir.to_str().unwrap().to_string();
        let places = Places {
            root: root.clone(),
            manifests: dir.join("browsers"),
        };
        let host = dir.join("qldm-host.exe");
        assert!(install(&places, &host).is_err(), "there is no such program yet");
        std::fs::write(&host, "").unwrap();
        #[cfg(unix)]
        for (_, folder) in BROWSERS {
            std::fs::create_dir_all(dir.join(folder).parent().unwrap()).unwrap();
        }
        uninstall(&places).unwrap();
        assert!(is_incomplete(&places));
        install(&places, &host).unwrap();
        install(&places, &host).unwrap();
        assert!(!is_incomplete(&places));
        let file = places.manifest(BROWSERS[0].0, BROWSERS[0].1);
        let old = std::fs::read_to_string(&file).unwrap().replace(crate::OWN_ID, "other");
        std::fs::write(&file, old).unwrap();
        assert!(is_incomplete(&places), "another extension is allowed");
        install(&places, &host).unwrap();
        assert!(registered(&places).iter().all(|(_, h)| h.as_deref() == Some(&*host)));
        let read = |i: usize| {
            let (browser, key) = BROWSERS[i];
            std::fs::read_to_string(places.manifest(browser, key)).unwrap()
        };
        let firefox = BROWSERS.iter().position(|(b, _)| *b == "Firefox").unwrap();
        assert!(read(firefox).contains(FIREFOX_IDS[0]) && !read(firefox).contains("allowed_origins"));
        assert!(read(0).contains(&format!("chrome-extension://{}/", crate::OWN_ID)));
        uninstall(&places).unwrap();
        assert!(registered(&places).iter().all(|(_, h)| h.is_none()));
        assert!(!places.manifests.exists());
        #[cfg(windows)]
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn no_folders_for_browsers_that_are_not_installed() {
        let dir = testkit::folder("host", "absent");
        let places = Places {
            root: dir.to_str().unwrap().to_string(),
            manifests: dir.join("browsers"),
        };
        let host = dir.join("qldm-host");
        std::fs::write(&host, "").unwrap();
        let chromium = BROWSERS.iter().find(|(b, _)| *b == "Chromium").unwrap().1;
        std::fs::create_dir_all(dir.join(chromium).parent().unwrap()).unwrap();
        install(&places, &host).unwrap();
        for (browser, folder) in BROWSERS {
            let expected = browser == "Chromium" || programs(browser).iter().any(|p| find_program(p).is_some());
            assert_eq!(dir.join(folder).exists(), expected, "{browser}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_browser_is_recognized_by_its_program() {
        let all = [
            ("/opt/google/chrome/chrome", Some("Chrome")),
            ("/usr/lib/chromium/chrome", Some("Chromium")),
            ("/opt/brave.com/brave/brave", Some("Brave")),
            ("/opt/microsoft/msedge/msedge", Some("Edge")),
            ("/snap/firefox/1/usr/lib/firefox/firefox", Some("Firefox")),
            ("/opt/vivaldi/vivaldi-bin", Some("Vivaldi")),
            ("/usr/lib/librewolf/librewolf", Some("LibreWolf")),
            (
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                Some("Chrome"),
            ),
            ("/Applications/Firefox.app/Contents/MacOS/firefox", Some("Firefox")),
            ("/usr/bin/bash", None),
        ];
        for (program, browser) in all {
            assert_eq!(browser_of(Path::new(program)), browser, "{program}");
        }
    }
}
