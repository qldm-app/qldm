//! Conversion to MP3 with the ffmpeg of the system.

use std::path::Path;
use std::process::{Command, ExitCode};

pub const MISSING: &str = "ffmpeg is required for MP3; install it, or select M4A or Opus";

/// On Windows, the daemon converts in a second process of its own.
pub fn main() -> Option<ExitCode> {
    None
}

/// Applications on macOS do not get the search path of the shell, so the folders of Homebrew and MacPorts are added.
fn program() -> std::path::PathBuf {
    let folders = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];
    let mut found = folders.iter().map(|f| Path::new(f).join("ffmpeg"));
    let found = cfg!(target_os = "macos").then(|| found.find(|p| p.is_file())).flatten();
    found.unwrap_or_else(|| "ffmpeg".into())
}

pub fn command(_: &Path, from: &Path, to: &Path) -> Command {
    let mut command = Command::new(program());
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"]);
    command.arg(from);
    command.args([
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
        "-c:a",
        "libmp3lame",
        "-b:a",
        "192k",
        "-ac",
        "2",
        "-f",
        "mp3",
    ]);
    command.arg(to);
    command
}
