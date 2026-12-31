mod common;

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use common::{Daemon, start_as};
use qldm_engine::check::sha256_of;
use qldm_ipc::{Release, ReleaseStep, Reply, Request};
use serde_json::json;
use testkit::{Folder, Serve, Server, folder, send_file, send_plain, send_status};

/// The package that the daemon runs from on Linux.
const IMAGE: &str = "QLDM.AppImage";

const MAC: bool = cfg!(target_os = "macos");
/// The bundle that the daemon runs from on macOS.
const BUNDLE: &str = "QLDM.app";

/// A bundle with the daemon and a stand-in for the application
fn make_bundle(at: &Path) {
    let programs = at.join("Contents/MacOS");
    std::fs::create_dir_all(&programs).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_qldmd"), programs.join("qldmd")).unwrap();
    std::fs::copy(common::stand_in(), programs.join("qldm-desktop")).unwrap();
    let about = include_str!("../../../installer/Info.plist");
    std::fs::write(at.join("Contents/Info.plist"), about).unwrap();
    for file in [programs.join("qldmd"), at.to_path_buf()] {
        tool(
            "codesign",
            &["--force".as_ref(), "--sign".as_ref(), "-".as_ref(), &file],
        );
    }
}

fn tool(name: &str, args: &[&Path]) {
    let done = Command::new(name).args(args).output().unwrap();
    assert!(
        done.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

/// The file that is offered as the new version
fn make_package(dir: &Path) -> PathBuf {
    if !MAC {
        return common::stand_in();
    }
    let (from, image) = (dir.join("image"), dir.join("new.dmg"));
    make_bundle(&from.join(BUNDLE));
    // With a fixed size, because the size that hdiutil estimates can be too small. The file is compressed.
    let options = ["create", "-size", "1g", "-fs", "HFS+", "-volname", "QLDM", "-srcfolder"].map(Path::new);
    tool("hdiutil", &[&options[..], &[&from, &image]].concat());
    image
}

type Offer = Arc<Mutex<Option<(String, Vec<u8>)>>>;

struct Place {
    dir: Folder,
    key: Ed25519KeyPair,
    site: Server,
    offer: Offer,
    installed: bool,
    package: PathBuf,
}

impl Place {
    fn new(test: &str, installed: bool) -> Place {
        let dir = folder("daemon-update", test);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("a program")).unwrap();
        let program = dir.join("a program").join(format!("qldmd{EXE_SUFFIX}"));
        std::fs::copy(env!("CARGO_BIN_EXE_qldmd"), program).unwrap();
        if installed && MAC {
            make_bundle(&dir.join(BUNDLE));
        } else if installed {
            let sign = if cfg!(windows) {
                "a program/Uninstall.exe"
            } else {
                IMAGE
            };
            std::fs::write(dir.join(sign), "").unwrap();
        }
        let offer = Offer::default();
        let package = make_package(&dir);
        let (told, setup) = (offer.clone(), std::fs::read(&package).unwrap());
        let site = Server::start(move |asked, out| {
            let offer = told.lock().unwrap().clone();
            match (asked.path.as_str(), &offer) {
                ("/latest/update.json", Some((json, _))) => send_plain(out, json.as_bytes(), 0),
                ("/latest/update.json.sig", Some((_, signature))) => send_plain(out, signature, 0),
                ("/setup.exe", _) => {
                    let how = Serve {
                        etag: Some("\"1\""),
                        ..Default::default()
                    };
                    send_file(asked, out, &setup, how);
                }
                _ => send_status(out, 404),
            }
        });
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        Place {
            dir,
            key,
            site,
            offer,
            installed,
            package,
        }
    }

    fn data(&self) -> PathBuf {
        self.dir.join("data")
    }

    fn offer(&self, version: &str, sha256: Option<&str>) {
        let real = sha256_of(&self.package).unwrap();
        let file = json!({"url": self.site.url("/setup.exe"), "size": 1000, "sha256": sha256.unwrap_or(&real)});
        let json = json!({
            "version": version, "notes": "New things.", "page": "https://page.example/",
            if cfg!(windows) { "setup" } else if MAC { "dmg" } else { "appimage" }: file,
        });
        let json = json.to_string();
        let signature = self.key.sign(json.as_bytes()).as_ref().to_vec();
        *self.offer.lock().unwrap() = Some((json, signature));
    }

    fn start(&self) -> Daemon {
        let key: String = self
            .key
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let folder = match self.installed && MAC {
            true => self.dir.join(BUNDLE).join("Contents/MacOS"),
            false => self.dir.join("a program"),
        };
        let mut c = Command::new(folder.join(format!("qldmd{EXE_SUFFIX}")));
        if self.installed && cfg!(unix) {
            c.env("APPIMAGE", self.dir.join(IMAGE))
                .env("APPDIR", self.dir.join("a program"));
        }
        c.env("QLDM_DATA", self.data())
            .env("QLDM_UPDATES", self.site.url("/latest"))
            .env("QLDM_UPDATE_KEY", key)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        start_as(&self.data(), c.spawn().unwrap())
    }
}

fn release(d: &mut Daemon) -> Release {
    let Reply::Status(s) = d.call(Request::Status) else {
        panic!()
    };
    *s.release
}

fn after(d: &mut Daemon, request: Request) -> Release {
    d.call(request);
    let began = Instant::now();
    loop {
        let now = release(d);
        if now.step.is_none() {
            return now;
        }
        assert!(began.elapsed() < Duration::from_secs(30), "{now:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn only_a_newer_one_that_is_signed_is_offered() {
    let p = Place::new("offered", true);
    let mut d = p.start();
    let now = release(&mut d);
    assert!(now.can_look && now.can_install && now.newer.is_none() && now.looked_at.is_none());
    let now = after(&mut d, Request::LookForRelease);
    assert!(now.error.unwrap().contains("404"));

    p.offer("0.0.1", None);
    let now = after(&mut d, Request::LookForRelease);
    assert!(now.error.is_none() && now.newer.is_none() && now.looked_at.is_some());
    let now = after(&mut d, Request::InstallRelease);
    assert!(now.error.unwrap().contains("no update available"));

    p.offer("99.0.0", None);
    let changed = |(json, signature): (String, Vec<u8>)| (json.replace("99.0.0", "99.0.1"), signature);
    let real = p.offer.lock().unwrap().take().unwrap();
    *p.offer.lock().unwrap() = Some(changed(real.clone()));
    let now = after(&mut d, Request::LookForRelease);
    assert!(now.error.unwrap().contains("signature is not valid") && now.newer.is_none());

    let Reply::Changes(first) = d.call(Request::Changes {
        since: 0,
        wait_ms: 0,
        progress: false,
    }) else {
        panic!()
    };
    *p.offer.lock().unwrap() = Some(real);
    d.call(Request::LookForRelease);
    let (mut since, mut found) = (first.revision, None);
    for _ in 0..5 {
        let Reply::Changes(c) = d.call(Request::Changes {
            since,
            wait_ms: 10_000,
            progress: false,
        }) else {
            panic!()
        };
        since = c.revision;
        found = c.status.unwrap().release.newer;
        if found.is_some() {
            break;
        }
    }
    let found = found.unwrap();
    assert_eq!(
        (found.version.as_str(), found.notes.as_str()),
        ("99.0.0", "New things.")
    );

    d.kill();
    let mut d = p.start();
    assert_eq!(release(&mut d).newer.unwrap().version, "99.0.0");
    d.kill();
    let noted = p.data().join("update").join("update.json");
    let json = std::fs::read_to_string(&noted).unwrap().replace("99.0.0", "99.0.2");
    std::fs::write(&noted, json).unwrap();
    assert!(release(&mut p.start()).newer.is_none());
}

fn wait_for(file: &Path) -> String {
    let began = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && !text.is_empty()
        {
            return text;
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "{} is missing",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_installer_is_checked_and_started() {
    let p = Place::new("installed", true);
    let mut d = p.start();
    p.offer("99.0.0", Some(&"0".repeat(64)));
    after(&mut d, Request::LookForRelease);
    let now = after(&mut d, Request::InstallRelease);
    assert!(now.error.unwrap().contains("SHA-256"));
    let note = p.data().join("setup.txt");
    assert!(!note.exists(), "it was started");

    p.offer("99.0.0", None);
    after(&mut d, Request::LookForRelease);
    let broken = p.data().join("broken");
    std::fs::write(&broken, "").unwrap();
    let now = after(&mut d, Request::InstallRelease);
    assert!(now.error.unwrap().contains("installation failed") && now.newer.is_some());
    std::fs::remove_file(&broken).unwrap();
    std::fs::remove_file(&note).unwrap();
    // The bundle was replaced as a whole.
    let old = p.dir.join(BUNDLE).join("Contents/old");
    if MAC {
        std::fs::write(&old, "").unwrap();
    }

    d.call(Request::InstallRelease);
    let line = wait_for(&note);
    if cfg!(windows) {
        let folder = p.dir.join("a program").display().to_string();
        assert_eq!(line, format!("/S /UPDATE /D={}", folder.trim_start_matches(r"\\?\")));
    } else if MAC {
        assert_eq!(line, "--restart");
        assert!(!old.exists() && p.dir.join(BUNDLE).join("Contents/Info.plist").is_file());
        assert!(!p.dir.join("QLDM.app.part").exists());
    } else {
        assert_eq!(line, "--restart");
        let new = sha256_of(&p.dir.join(IMAGE)).unwrap();
        assert_eq!(new, sha256_of(&common::stand_in()).unwrap());
    }
    assert!(
        d.process.wait().unwrap().success(),
        "it ends so that its file can be replaced"
    );
    let mut d = p.start();
    let now = release(&mut d);
    assert!(now.error.unwrap().contains("99.0.0 could not be installed"));
    assert!(now.step.is_none() && now.newer.is_some());
}

#[test]
fn a_copy_that_was_only_unpacked_does_not_install() {
    let p = Place::new("unpacked", false);
    p.offer("99.0.0", None);
    let mut d = p.start();
    let now = after(&mut d, Request::LookForRelease);
    assert!(!now.can_install && now.newer.unwrap().page == "https://page.example/");
    let now = after(&mut d, Request::InstallRelease);
    assert!(now.error.unwrap().contains("cannot be updated automatically"));
    assert_ne!(now.step, Some(ReleaseStep::Installing));
}
