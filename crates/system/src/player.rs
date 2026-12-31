//! Opens the address of a video or audio file in the media player of the user.

use std::io;
use std::path::Path;

use qldm_ipc::play::{is_for_browsers, media_type};

/// Players that open addresses. Others would only report an error.
const KNOWN: &[&str] = &[
    "vlc",
    "mpc-hc",
    "mpc-be",
    "mpv",
    "potplayer",
    "smplayer",
    "kmplayer",
    "wmplayer",
    "celluloid",
    "totem",
    "haruna",
    "dragonplayer",
    "showtime",
];

fn is_known(player: &str) -> bool {
    let player = player.to_lowercase();
    KNOWN.iter().any(|k| player.contains(k))
}

/// Uses the default player for this type of file, the browser, or the default program for playlists.
pub fn play(address: &str, name: &str, folder: &Path) -> io::Result<()> {
    let kind = media_type(name).unwrap_or("video/mp4");
    if system::play(address, name, kind)? {
        return Ok(());
    }
    if is_for_browsers(kind) {
        return crate::shell::open(address.as_ref());
    }
    let title: String = name.chars().filter(|c| !c.is_control()).collect();
    let file = folder.join("play.m3u8");
    std::fs::write(&file, format!("#EXTM3U\n#EXTINF:-1,{title}\n{address}\n"))?;
    crate::shell::open(file.as_os_str())
}

#[cfg(windows)]
mod system {
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::ptr::null;

    use windows_sys::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW};

    fn default_program(name: &str) -> Option<PathBuf> {
        let end = name.rsplit_once('.')?.1;
        let end: Vec<u16> = format!(".{end}").encode_utf16().chain([0]).collect();
        let mut path = [0; 1024];
        let mut length = path.len() as u32;
        // SAFETY: `end` ends with zero, and `length` is the size of `path`.
        let result = unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                ASSOCSTR_EXECUTABLE,
                end.as_ptr(),
                null(),
                path.as_mut_ptr(),
                &mut length,
            )
        };
        let path = path.get(..(length as usize).checked_sub(1)?)?;
        (result == 0).then(|| OsString::from_wide(path).into())
    }

    pub fn play(address: &str, name: &str, _: &str) -> io::Result<bool> {
        let program = default_program(name).filter(|p| {
            let name = p.file_stem().unwrap_or_default();
            super::is_known(&name.to_string_lossy())
        });
        match program {
            Some(program) => Command::new(program).arg(address).spawn().map(|_| true),
            None => Ok(false),
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::io;
    use std::process::Command;

    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;
    use objc2_uniform_type_identifiers::UTType;

    /// QuickTime Player also opens addresses, but only of the types that macOS supports itself.
    fn is_enough(player: &str, kind: &str) -> bool {
        super::is_known(player)
            || player.contains("IINA")
            || player.contains("QuickTime")
                && ["video/mp4", "video/quicktime", "audio/mpeg", "audio/mp4"].contains(&kind)
    }

    pub fn play(address: &str, _: &str, kind: &str) -> io::Result<bool> {
        let player = || {
            let kind = UTType::typeWithMIMEType(&NSString::from_str(kind))?;
            let player = NSWorkspace::sharedWorkspace().URLForApplicationToOpenContentType(&kind)?;
            Some(player.path()?.to_string())
        };
        let Some(player) = player().filter(|p| is_enough(p, kind)) else {
            return Ok(false);
        };
        let started = Command::new("/usr/bin/open").args(["-a", &player, address]).status()?;
        Ok(started.success())
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::io;

    use crate::image::command;

    pub fn play(address: &str, _: &str, kind: &str) -> io::Result<bool> {
        let Ok(found) = command("xdg-mime").args(["query", "default", kind]).output() else {
            return Ok(false);
        };
        let entry = String::from_utf8_lossy(&found.stdout).trim().to_owned();
        if !super::is_known(&entry) {
            return Ok(false);
        }
        let started = command("gtk-launch").args([&entry, address]).status();
        Ok(started.is_ok_and(|s| s.success()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_that_open_addresses() {
        for yes in [
            "vlc",
            "mpc-hc64",
            "PotPlayerMini64",
            "io.github.celluloid_player.Celluloid.desktop",
        ] {
            assert!(is_known(yes), "{yes}");
        }
        assert!(!is_known("Video.UI") && !is_known(""));
    }
}
