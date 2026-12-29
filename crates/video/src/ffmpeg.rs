//! Conversion to MP3 with the ffmpeg of the system.

use std::path::Path;
use std::process::{Command, ExitCode};

pub const MISSING: &str = "ffmpeg is required for MP3; install it, or select M4A or Opus";

/// On Windows, the daemon converts in a second process of its own.
pub fn main() -> Option<ExitCode> {
    None
}

pub fn command(_: &Path, from: &Path, to: &Path) -> Command {
    let mut command = Command::new("ffmpeg");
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
