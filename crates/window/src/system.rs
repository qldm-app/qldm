//! System functions, replaceable by a mock in tests and the demo.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use qldm_system::browsers::{self, Browser};
use qldm_system::disks::{self, Room};
use qldm_system::links;
use qldm_system::places;
use qldm_system::player;
use qldm_system::prefs::Prefs;
use qldm_system::previews::{self, Preview};
use qldm_system::shell;
use qldm_system::single::{self, Order, Seat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    Licenses,
    Log,
    Data,
}

pub trait System: Send + Sync + 'static {
    fn prefs(&self) -> Prefs;
    fn wants_motion(&self) -> bool;
    fn downloads(&self) -> PathBuf;
    fn save(&self, prefs: &Prefs) -> Result<(), String>;
    fn is_there(&self, file: &Path) -> bool;
    fn preview(&self, file: &Path, width: u32, height: u32) -> Option<Preview>;
    fn room(&self, path: &Path) -> Option<Room>;
    fn recycle(&self, file: &Path) -> Result<(), String>;
    fn autostart(&self) -> bool;
    fn set_autostart(&self, on: bool) -> Result<(), String>;
    fn browsers(&self) -> Result<Vec<Browser>, String>;
    fn set_up_browsers(&self) -> Result<(), String>;
    fn open_browser(&self, name: &str) -> Result<(), String>;
    fn opens_torrents(&self) -> bool;
    fn choose_for_torrents(&self) -> Result<(), String>;
    fn extension(&self) -> Option<PathBuf>;
    fn document(&self, which: Document) -> Result<(), String>;
    /// Opens an address of the daemon in the media player.
    fn play(&self, address: &str, name: &str) -> Result<(), String>;
    fn closed(&self) -> Result<(), String>;
    fn quit(&self) -> Result<(), String>;
}

pub struct Real;

fn text(e: impl ToString) -> String {
    e.to_string()
}

impl System for Real {
    fn prefs(&self) -> Prefs {
        Prefs::load()
    }
    fn wants_motion(&self) -> bool {
        places::wants_motion()
    }
    fn downloads(&self) -> PathBuf {
        qldm_ipc::downloads_folder().unwrap_or_default()
    }
    fn save(&self, prefs: &Prefs) -> Result<(), String> {
        prefs.save().map_err(text)
    }
    fn is_there(&self, file: &Path) -> bool {
        file.exists()
    }
    fn preview(&self, file: &Path, width: u32, height: u32) -> Option<Preview> {
        previews::preview(file, width, height)
    }
    fn room(&self, path: &Path) -> Option<Room> {
        disks::room(path)
    }
    fn recycle(&self, file: &Path) -> Result<(), String> {
        shell::recycle(file).map_err(text)
    }
    fn autostart(&self) -> bool {
        shell::starts_at_login()
    }
    fn set_autostart(&self, on: bool) -> Result<(), String> {
        shell::start_at_login(on).map_err(text)
    }
    fn browsers(&self) -> Result<Vec<Browser>, String> {
        browsers::all().map_err(text)
    }
    fn set_up_browsers(&self) -> Result<(), String> {
        browsers::set_up(true).map_err(text)
    }
    fn open_browser(&self, name: &str) -> Result<(), String> {
        browsers::open(name).map_err(text)
    }
    fn opens_torrents(&self) -> bool {
        links::are_ours()
    }
    fn choose_for_torrents(&self) -> Result<(), String> {
        #[cfg(windows)]
        {
            let program = qldm_ipc::beside("qldm-desktop").map_err(text)?;
            links::usual()
                .and_then(|at| links::offer(&at, &program))
                .map_err(text)?;
            let page = "ms-settings:defaultapps?registeredAppUser=QLDM";
            shell::open(page.as_ref()).map_err(text)
        }
        #[cfg(unix)]
        links::make_default().map_err(text)
    }
    fn extension(&self) -> Option<PathBuf> {
        browsers::extension()
    }
    fn document(&self, which: Document) -> Result<(), String> {
        let file = match which {
            Document::Log => qldm_ipc::data_dir().map_err(text)?.join("qldmd.log"),
            Document::Data => {
                let folder = qldm_ipc::data_dir().map_err(text)?;
                return shell::open(folder.as_os_str()).map_err(text);
            }
            Document::Licenses => std::env::current_exe().map_err(text)?.with_file_name("licenses.txt"),
        };
        if !file.is_file() {
            return Err(format!("{} does not exist.", file.display()));
        }
        shell::open(file.as_os_str()).map_err(text)
    }
    fn play(&self, address: &str, name: &str) -> Result<(), String> {
        let folder = qldm_ipc::data_dir().map_err(text)?;
        player::play(address, name, &folder).map_err(text)
    }
    fn closed(&self) -> Result<(), String> {
        single::tell(Seat::Clock, &Order::Closed).map(drop).map_err(text)
    }
    fn quit(&self) -> Result<(), String> {
        let told = single::tell(Seat::Clock, &Order::Quit).map_err(text)?;
        told.map(drop).ok_or_else(|| "The tray program is not running.".into())
    }
}

#[derive(Default)]
pub struct MadeUp {
    prefs: Mutex<Prefs>,
    autostart: Mutex<bool>,
    pub still: AtomicBool,
    /// No browser has the extension.
    pub unconnected: AtomicBool,
}

impl MadeUp {
    pub fn new(prefs: Prefs) -> Self {
        MadeUp {
            prefs: Mutex::new(prefs),
            ..Default::default()
        }
    }
}

impl System for MadeUp {
    fn prefs(&self) -> Prefs {
        self.prefs.lock().unwrap().clone()
    }
    fn wants_motion(&self) -> bool {
        !self.still.load(Relaxed)
    }
    fn downloads(&self) -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            r"D:\Downloads"
        } else {
            "/home/user/Downloads"
        })
    }
    fn save(&self, prefs: &Prefs) -> Result<(), String> {
        *self.prefs.lock().unwrap() = prefs.clone();
        Ok(())
    }
    fn is_there(&self, _: &Path) -> bool {
        true
    }
    fn preview(&self, _: &Path, _: u32, _: u32) -> Option<Preview> {
        None
    }
    fn room(&self, path: &Path) -> Option<Room> {
        const GB: u64 = 1 << 30;
        let (free, total) = if path.starts_with("C:") || path.starts_with("/media") {
            (45, 476)
        } else {
            (513, 931)
        };
        path.is_absolute().then_some(Room {
            free: free * GB,
            total: total * GB,
        })
    }
    fn recycle(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn autostart(&self) -> bool {
        *self.autostart.lock().unwrap()
    }
    fn set_autostart(&self, on: bool) -> Result<(), String> {
        *self.autostart.lock().unwrap() = on;
        Ok(())
    }
    fn browsers(&self) -> Result<Vec<Browser>, String> {
        let browser = |name, page, installed, seen: Option<u64>| Browser {
            name,
            page,
            installed,
            registered: true,
            seen: seen.filter(|_| !self.unconnected.load(Relaxed)),
            store: Some("https://example.org/store".into()),
        };
        let now = crate::text::now() as u64;
        Ok(vec![
            browser("Chrome", "chrome://extensions", true, Some(now - 240)),
            browser("Edge", "edge://extensions", true, None),
            browser("Brave", "brave://extensions", true, None),
            browser("Firefox", "about:debugging#/runtime/this-firefox", true, None),
        ])
    }
    fn set_up_browsers(&self) -> Result<(), String> {
        Ok(())
    }
    fn open_browser(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn opens_torrents(&self) -> bool {
        false
    }
    fn choose_for_torrents(&self) -> Result<(), String> {
        Ok(())
    }
    fn extension(&self) -> Option<PathBuf> {
        Some(PathBuf::from(if cfg!(windows) {
            r"C:\Programs\QLDM\extension"
        } else {
            "/opt/qldm/extension"
        }))
    }
    fn document(&self, _: Document) -> Result<(), String> {
        Ok(())
    }
    fn play(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn closed(&self) -> Result<(), String> {
        Ok(())
    }
    fn quit(&self) -> Result<(), String> {
        Ok(())
    }
}
