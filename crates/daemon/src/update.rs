//! Application updates: checks the signed release information, then runs the installer or replaces the application.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use qldm_engine::check::sha256_of;
use qldm_engine::{Download, Limit, Phase, Request, Source, fetch_small};
use qldm_ipc::{Newer, Release, ReleaseStep};
use serde::Deserialize;

/// Set at build time. Without it, the update check is disabled.
const ADDRESS: Option<&str> = option_env!("QLDM_UPDATES");
/// Public Ed25519 key that verifies releases.
const KEY: &str = match option_env!("QLDM_UPDATE_KEY") {
    Some(key) => key,
    None => include_str!("../../../installer/update.pub"),
};
const DAY: Duration = Duration::from_secs(24 * 3600);
const LONGEST: usize = 64 * 1024;

#[derive(Clone, Deserialize)]
struct Offer {
    version: String,
    #[serde(default)]
    notes: String,
    page: String,
    /// The installer on Windows, the AppImage on Linux and the disk image on macOS.
    #[cfg_attr(target_os = "macos", serde(rename = "dmg"))]
    #[cfg_attr(target_os = "linux", serde(rename = "appimage"))]
    setup: Setup,
}

#[derive(Clone, Deserialize)]
struct Setup {
    url: String,
    size: u64,
    sha256: String,
}

struct Origin {
    address: String,
    key: Vec<u8>,
}

#[derive(Default)]
struct State {
    offer: Option<Offer>,
    step: Option<ReleaseStep>,
    error: Option<String>,
}

pub struct Updates {
    dir: PathBuf,
    origin: Option<Origin>,
    limit: Limit,
    state: Mutex<State>,
}

fn number(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(version: &str) -> bool {
    number(version).is_some_and(|v| Some(v) > number(env!("CARGO_PKG_VERSION")))
}

fn read(json: &[u8], signature: &[u8], key: &[u8]) -> Result<Offer, String> {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(json, signature)
        .map_err(|_| "the signature is not valid")?;
    serde_json::from_slice(json).map_err(|e| format!("invalid update information: {e}"))
}

fn bytes(hex: &str) -> Vec<u8> {
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    let pairs = hex.trim().as_bytes().chunks(2);
    pairs
        .map(|c| c.iter().fold(0, |byte, c| byte << 4 | digit(*c)))
        .collect()
}

fn origin() -> Option<Origin> {
    #[cfg(debug_assertions)]
    if let (Ok(address), Ok(key)) = (std::env::var("QLDM_UPDATES"), std::env::var("QLDM_UPDATE_KEY")) {
        return Some(Origin {
            address,
            key: bytes(&key),
        });
    }
    ADDRESS.map(|address| Origin {
        address: address.into(),
        key: bytes(KEY),
    })
}

#[cfg(windows)]
const SETUP: &str = "setup.exe";
#[cfg(target_os = "macos")]
const SETUP: &str = "QLDM.dmg";
#[cfg(target_os = "linux")]
const SETUP: &str = "QLDM.AppImage";
#[cfg(target_os = "android")]
const SETUP: &str = "QLDM.apk";

/// The AppImage or the application bundle, if its folder is writable. Other packages are updated by the system or the user.
#[cfg(all(unix, not(target_os = "android")))]
fn installed_in() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_os = "macos")]
    let image = qldm_ipc::bundle()?;
    #[cfg(not(target_os = "macos"))]
    let image = qldm_ipc::app_image()?;
    let folder = std::ffi::CString::new(image.parent()?.as_os_str().as_bytes()).ok()?;
    // SAFETY: `folder` is a zero-terminated string.
    (unsafe { libc::access(folder.as_ptr(), libc::W_OK) } == 0).then_some(image)
}

/// Android installs updates itself after the user confirms.
#[cfg(target_os = "android")]
fn installed_in() -> Option<PathBuf> {
    None
}

/// Folder of the program if the installer placed it there.
#[cfg(windows)]
fn installed_in() -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.to_path_buf();
    folder.join("Uninstall.exe").is_file().then_some(folder)
}

impl Updates {
    pub fn new(data_dir: &Path, limit: Limit) -> Updates {
        let updates = Updates {
            dir: data_dir.join("update"),
            origin: origin(),
            limit,
            state: Mutex::default(),
        };
        let mut state = updates.state();
        state.offer = updates.known();
        if let Ok(version) = std::fs::read_to_string(updates.begun())
            && is_newer(&version)
        {
            state.error = Some(format!("version {version} could not be installed"));
        }
        let _ = std::fs::remove_file(updates.begun());
        drop(state);
        updates
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn json(&self) -> PathBuf {
        self.dir.join("update.json")
    }

    fn signature(&self) -> PathBuf {
        self.dir.join("update.json.sig")
    }

    fn setup(&self) -> PathBuf {
        self.dir.join(SETUP)
    }

    fn begun(&self) -> PathBuf {
        self.dir.join("installing")
    }

    fn known(&self) -> Option<Offer> {
        let key = &self.origin.as_ref()?.key;
        let read = |path| std::fs::read(path).ok();
        self::read(&read(self.json())?, &read(self.signature())?, key).ok()
    }

    pub fn show(&self) -> Release {
        let state = self.state();
        Release {
            can_look: self.origin.is_some(),
            can_install: installed_in().is_some(),
            looked_at: std::fs::metadata(self.json())
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|t| t.as_secs() as i64),
            newer: state.offer.as_ref().filter(|o| is_newer(&o.version)).map(|o| Newer {
                version: o.version.clone(),
                notes: o.notes.clone(),
                page: o.page.clone(),
                size: o.setup.size,
            }),
            step: state.step,
            error: state.error.clone(),
        }
    }

    pub fn is_due(&self) -> bool {
        let last = std::fs::metadata(self.json()).and_then(|m| m.modified()).ok();
        let age = last.map(|t| t.elapsed().unwrap_or(DAY));
        self.origin.is_some() && age.is_none_or(|a| a >= DAY)
    }

    pub fn begin(&self, step: ReleaseStep) -> bool {
        let mut state = self.state();
        if state.step.is_some() {
            return false;
        }
        (state.step, state.error) = (Some(step), None);
        true
    }

    fn end(&self, result: Result<(), String>) {
        let mut state = self.state();
        (state.step, state.error) = (None, result.err());
    }

    pub fn look(&self, asked: bool, told: &dyn Fn()) -> Result<(), String> {
        told();
        let result = self.find();
        self.end(result.clone().or_else(|e| if asked { Err(e) } else { Ok(()) }));
        told();
        result
    }

    fn find(&self) -> Result<(), String> {
        let origin = self.origin.as_ref().ok_or("this build does not support updates")?;
        let get = |name: &str| {
            let url = format!("{}/{name}", origin.address);
            let source = Source {
                url,
                ..Default::default()
            };
            fetch_small(source, LONGEST).map(|(_, bytes)| bytes).map_err(|e| e.why)
        };
        let (json, signature) = (get("update.json")?, get("update.json.sig")?);
        let offer = read(&json, &signature, &origin.key)?;
        let text = |e: io::Error| e.to_string();
        std::fs::create_dir_all(&self.dir).map_err(text)?;
        std::fs::write(self.signature(), &signature).map_err(text)?;
        std::fs::write(self.json(), &json).map_err(text)?;
        self.state().offer = Some(offer);
        Ok(())
    }

    pub fn install(&self, told: &dyn Fn()) -> Result<(), String> {
        told();
        let result = self.fetch(told).and_then(|(version, folder)| {
            self.state().step = Some(ReleaseStep::Installing);
            told();
            let text = |e: io::Error| format!("the update could not be started: {e}");
            std::fs::write(self.begun(), version).map_err(text)?;
            let mut setup = run(&self.setup(), &folder, &self.dir).map_err(text)?;
            match setup.wait() {
                Ok(status) => Err(format!("the installation failed ({status})")),
                Err(e) => Err(text(e)),
            }
        });
        let _ = std::fs::remove_file(self.begun());
        self.end(result.clone());
        told();
        result
    }

    /// Downloads the installer and verifies its SHA-256.
    fn fetch(&self, told: &dyn Fn()) -> Result<(String, PathBuf), String> {
        let folder = installed_in().ok_or("this package cannot be updated automatically")?;
        let offer = self.state().offer.clone().filter(|o| is_newer(&o.version));
        let Offer { version, setup, .. } = offer.ok_or("no update available")?;
        let target = self.setup();
        if sha256_of(&target).is_ok_and(|have| have == setup.sha256) {
            return Ok((version, folder));
        }
        let _ = std::fs::remove_file(&target);
        let request = Request {
            url: setup.url,
            dir: self.dir.clone(),
            name: Some(SETUP.into()),
            sha256: Some(setup.sha256),
            ..Default::default()
        };
        let d = Download::paused(request);
        d.share_limit(self.limit.clone());
        d.resume();
        let mut shown = 0;
        loop {
            let status = d.status();
            match status.phase {
                Phase::Done(file) if file == target => return Ok((version, folder)),
                Phase::Done(file) => {
                    let _ = std::fs::remove_file(file);
                    return Err("the update file already exists".into());
                }
                Phase::Failed(why) => return Err(why),
                Phase::Paused | Phase::Cancelled => return Err("the update was canceled".into()),
                Phase::Starting | Phase::Running => {}
            }
            if status.done > shown + setup.size / 50 {
                shown = status.done;
                self.state().step = Some(ReleaseStep::Fetching { done: shown });
                told();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn tidy_up(&self) {
        if self.state().step.is_none() && self.show().newer.is_none() {
            let _ = std::fs::remove_file(self.setup());
        }
    }
}

/// Replaces the application bundle with the one from the disk image and starts it, which ends this version.
#[cfg(target_os = "macos")]
fn run(new: &Path, bundle: &Path, home: &Path) -> io::Result<std::process::Child> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let tool = |program: &str, args: &[&Path]| {
        let done = Command::new(program).args(args).stdin(Stdio::null()).output()?;
        let why = || io::Error::other(String::from_utf8_lossy(&done.stderr).trim().to_owned());
        done.status.success().then_some(()).ok_or_else(why)
    };
    let absent = |path: &Path| match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    // Next to the bundle, because two folders can only be exchanged on the same volume.
    let part = bundle.with_extension("app.part");
    let volume = home.join("volume");
    absent(&part)?;
    std::fs::create_dir_all(&volume)?;
    let options = ["attach", "-nobrowse", "-readonly", "-mountpoint"].map(Path::new);
    tool("/usr/bin/hdiutil", &[&options[..], &[&volume, new]].concat())?;
    let copied = tool("/usr/bin/ditto", &[&volume.join("QLDM.app"), &part]);
    let _ = tool("/usr/bin/hdiutil", &[Path::new("detach"), Path::new("-force"), &volume]);
    let checked = copied.and_then(|()| {
        let options = ["--verify", "--deep", "--strict"].map(Path::new);
        tool("/usr/bin/codesign", &[&options[..], &[&part]].concat())
    });
    let exchanged = checked.and_then(|()| {
        let text = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        let (old, new) = (text(bundle)?, text(&part)?);
        // SAFETY: both are zero-terminated and outlive the call.
        match unsafe { libc::renamex_np(new.as_ptr(), old.as_ptr(), libc::RENAME_SWAP) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    });
    // The old version. Its programs keep running without their files.
    let _ = absent(&part);
    exchanged?;
    Command::new(bundle.join("Contents/MacOS/qldm-desktop"))
        .arg("--restart")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

#[cfg(target_os = "android")]
fn run(_: &Path, _: &Path, _: &Path) -> io::Result<std::process::Child> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Replaces the AppImage and starts the new one, which ends this version. The old file stays valid while it runs.
#[cfg(target_os = "linux")]
fn run(new: &Path, image: &Path, home: &Path) -> io::Result<std::process::Child> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    // The data folder may be on another file system, so the new file is copied before it takes the place of the old one.
    let mut part = image.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let replaced = std::fs::copy(new, &part)
        .and_then(|_| std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)))
        .and_then(|_| std::fs::File::open(&part)?.sync_all())
        .and_then(|_| std::fs::rename(&part, image));
    if let Err(e) = replaced {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Command::new(image)
        .arg("--restart")
        .current_dir(home)
        .env_remove("APPIMAGE")
        .env_remove("APPDIR")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

/// Runs the installer silently. `/UPDATE` restarts the application afterwards.
#[cfg(windows)]
fn run(setup: &Path, folder: &Path, home: &Path) -> io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP};
    let start = |flags| {
        Command::new(setup)
            // NSIS requires /D as the last argument, without quotation marks.
            .raw_arg(format!("/S /UPDATE /D={}", folder.display()))
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_PROCESS_GROUP | flags)
            .spawn()
    };
    start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(number("0.5.10") > number("0.5.9") && number("1.0.0") > number("0.99.99"));
        assert!(number("0.6.0") > number("0.5.10"));
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1.2.3-beta", "-1.0.0"] {
            assert_eq!(number(bad), None, "{bad}");
            assert!(!is_newer(bad));
        }
        assert!(!is_newer(env!("CARGO_PKG_VERSION")) && !is_newer("0.0.1") && is_newer("999.0.0"));
    }

    #[test]
    fn the_key_that_is_built_in() {
        assert_eq!(bytes(include_str!("../../../installer/update.pub")).len(), 32);
        assert_eq!(bytes("00ff1A\n"), [0, 255, 26]);
    }

    #[test]
    fn only_what_is_signed_is_believed() {
        let [ours, other] = [1, 2].map(|n| Ed25519KeyPair::from_seed_unchecked(&[n; 32]).unwrap());
        let key = ours.public_key().as_ref();
        let json =
            br#"{"version": "9.0.0", "page": "https://x/", "setup": {"url": "https://x/s", "size": 1, "sha256": "0"},
                "appimage": {"url": "https://x/a", "size": 2, "sha256": "1"},
                "dmg": {"url": "https://x/d", "size": 3, "sha256": "2"}}"#;
        let signature = ours.sign(json);
        assert_eq!(read(json, signature.as_ref(), key).ok().unwrap().version, "9.0.0");
        let mut changed = json.to_vec();
        changed[13] = b'8';
        assert!(read(&changed, signature.as_ref(), key).is_err(), "changed");
        assert!(read(json, other.sign(json).as_ref(), key).is_err(), "another key");
        assert!(read(json, b"", key).is_err() && read(json, signature.as_ref(), b"").is_err());
        assert!(read(b"{}", ours.sign(b"{}").as_ref(), key).is_err(), "signed nonsense");
    }
}
