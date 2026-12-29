//! Paths of the bundled programs.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};

use qldm_ipc::video::Component;

#[derive(Clone, Debug)]
pub struct Programs {
    pub yt_dlp: PathBuf,
    pub quickjs: PathBuf,
    pub cache: PathBuf,
    pub home: PathBuf,
}

pub const NOT_THERE: &str = "the video component (yt-dlp) is missing; reinstall QLDM";

impl Programs {
    pub fn new(folder: &Path, data: &Path) -> Programs {
        Programs {
            yt_dlp: folder.join("yt-dlp").join(format!("yt-dlp{EXE_SUFFIX}")),
            quickjs: folder.join(format!("qjs{EXE_SUFFIX}")),
            cache: data.join("video"),
            home: data.to_path_buf(),
        }
    }

    pub fn are_there(&self) -> bool {
        self.yt_dlp.is_file()
    }
}

pub fn folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("QLDM_COMPONENTS").filter(|f| !f.is_empty()) {
        return folder.into();
    }
    let program = std::env::current_exe().unwrap_or_default();
    program.with_file_name("video")
}

pub fn list(folder: &Path) -> Vec<Component> {
    let read = std::fs::read(folder.join("components.json")).ok();
    read.and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_the_installer_is_understood() {
        let all = list(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../installer")));
        let names: Vec<_> = all.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["yt-dlp", "QuickJS"]);
        for c in &all {
            assert!(
                !c.version.is_empty() && !c.license.is_empty() && c.site.starts_with("https://"),
                "{c:?}"
            );
        }
        assert!(list(Path::new("nowhere")).is_empty());
    }
}
