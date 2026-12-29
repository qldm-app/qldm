//! The AppImage package: its files are only there while the program runs, so other programs must be given the package itself.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use qldm_ipc::app_image as file;

/// The program that desktop entries start.
pub fn desktop() -> io::Result<PathBuf> {
    file().map_or_else(|| qldm_ipc::beside("qldm-desktop"), Ok)
}

/// Copies the browser extension out of the AppImage, because browsers read it from its folder at every start.
pub fn unpack_extension() -> io::Result<()> {
    if file().is_none() {
        return Ok(());
    }
    let from = std::env::current_exe()?.with_file_name("extension");
    let to = extension()?;
    let version = |dir: &Path| std::fs::read(dir.join("manifest.json")).ok();
    if version(&from) == version(&to) {
        return Ok(());
    }
    copy(&from, &to)
}

pub fn extension() -> io::Result<PathBuf> {
    Ok(qldm_ipc::data_dir()?.join("extension"))
}

/// The manifest is copied last, because it tells whether the copy is complete.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    let mut entries = std::fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name() == "manifest.json");
    for entry in entries {
        let target = to.join(entry.file_name());
        match entry.file_type()?.is_dir() {
            true => copy(&entry.path(), &target)?,
            false => std::fs::copy(entry.path(), target).map(drop)?,
        }
    }
    Ok(())
}

/// Starts another program without the variables of the AppImage.
pub fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    if file().is_some() {
        for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            command.env_remove(name);
        }
    }
    command
}
