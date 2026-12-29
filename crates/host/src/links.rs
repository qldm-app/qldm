//! Registers the application for magnet links and `.torrent` files with a desktop entry.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::register::absent_is_fine;

pub const ENTRY: &str = "qldm.desktop";
const TYPES: [&str; 2] = ["x-scheme-handler/magnet", "application/x-bittorrent"];

/// The folder that `offer` and `withdraw` change.
pub fn usual() -> io::Result<String> {
    let folder = qldm_ipc::xdg("XDG_DATA_HOME", ".local/share")?.into_os_string();
    folder
        .into_string()
        .map_err(|_| io::Error::other("the path of the data folder is not valid text"))
}

fn entry(data: &str) -> PathBuf {
    Path::new(data).join("applications").join(ENTRY)
}

/// Quoted as the Desktop Entry Specification requires: once for the argument and once for the text of the entry.
pub fn command(exe: &Path, argument: &str) -> String {
    let mut quoted = String::from("\"");
    for c in exe.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' => quoted += &format!(r"\\{c}"),
            '\\' => quoted += r"\\\\",
            '%' => quoted += "%%",
            c => quoted.push(c),
        }
    }
    quoted + "\" " + argument
}

fn text(exe: &Path) -> String {
    let entry = include_str!("../../../installer/qldm.desktop");
    entry.replace("Exec=qldm-desktop %u", &format!("Exec={}", command(exe, "%u")))
}

pub fn offer(data: &str, exe: &Path) -> io::Result<()> {
    let (file, text) = (entry(data), text(exe));
    if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
        return Ok(());
    }
    let folder = file.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(folder)?;
    std::fs::write(&file, text)?;
    tell(folder);
    Ok(())
}

pub fn withdraw(data: &str, exe: &Path) -> io::Result<()> {
    let file = entry(data);
    let ours = format!("Exec={}", command(exe, "%u"));
    if std::fs::read_to_string(&file).is_ok_and(|t| t.lines().any(|l| l == ours)) {
        absent_is_fine(std::fs::remove_file(&file))?;
        tell(file.parent().unwrap_or(Path::new("")));
    }
    Ok(())
}

/// Updates the cache of the file types. Desktops without this program do not have the cache.
fn tell(applications: &Path) {
    let mut command = Command::new("update-desktop-database");
    let _ = command.arg("-q").arg(applications).stderr(Stdio::null()).status();
}

/// Makes this application open the links. The desktop asks no questions about this.
pub fn make_default() -> io::Result<()> {
    match Command::new("xdg-mime").args(["default", ENTRY]).args(TYPES).status()? {
        status if status.success() => Ok(()),
        status => Err(io::Error::other(format!("xdg-mime failed ({status})"))),
    }
}

/// Whether the desktop opens these links with this application.
pub fn are_ours() -> bool {
    TYPES.iter().all(|kind| {
        let asked = Command::new("xdg-mime").args(["query", "default", kind]).output();
        asked.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == ENTRY)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_and_taken_back() {
        let dir = testkit::folder("host", "links");
        let data = dir.to_str().unwrap();
        let (exe, other) = (Path::new("/opt/A b/100%/qldm-desktop"), Path::new("/c"));
        withdraw(data, exe).unwrap();
        offer(data, other).unwrap();
        offer(data, exe).unwrap();
        let text = std::fs::read_to_string(entry(data)).unwrap();
        assert!(text.contains("\nExec=\"/opt/A b/100%%/qldm-desktop\" %u\n"), "{text}");
        assert!(text.contains("\nMimeType=x-scheme-handler/magnet;application/x-bittorrent;\n"));
        withdraw(data, other).unwrap();
        assert!(entry(data).exists(), "it belongs to another copy");
        withdraw(data, exe).unwrap();
        assert!(!entry(data).exists());
        assert_eq!(command(Path::new(r#"/a"$\b"#), "%u"), r#""/a\\"\\$\\\\b" %u"#);
    }
}
