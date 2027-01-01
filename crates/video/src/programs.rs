//! Paths of the bundled programs.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};

use qldm_ipc::video::Component;

const MOST_SCRIPTS: usize = 4;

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

    /// Writes the plugin for yt-dlp that keeps prepared player scripts, and returns the folder of plugins. Preparing a
    /// script takes about 10 seconds on a computer and longer on a phone, and is needed once per version of the player.
    pub fn plugins(&self) -> Option<PathBuf> {
        const PLUGIN: &str = "from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP\n\n\
                              EJSBaseJCP._ENABLE_PREPROCESSED_PLAYER_CACHE = True\n";
        let plugins = self.cache.join("plugins");
        let folder = plugins.join("qldm").join("yt_dlp_plugins").join("extractor");
        let file = folder.join("qldm.py");
        if std::fs::read(&file).ok().as_deref() != Some(PLUGIN.as_bytes()) {
            std::fs::create_dir_all(&folder).ok()?;
            std::fs::write(&file, PLUGIN).ok()?;
        }
        Some(plugins)
    }

    /// Keeps the newest scripts. The site uses several versions of its player at the same time, with about 5 MB each.
    pub fn remove_old_scripts(&self) {
        let Ok(entries) = std::fs::read_dir(self.cache.join("challenge-solver")) else {
            return;
        };
        let mut all: Vec<_> = entries
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        all.sort_by(|a, b| b.cmp(a));
        for (_, file) in all.iter().skip(MOST_SCRIPTS) {
            let _ = std::fs::remove_file(file);
        }
    }
}

pub fn folder() -> PathBuf {
    if let Some(folder) = std::env::var_os("QLDM_COMPONENTS").filter(|f| !f.is_empty()) {
        return folder.into();
    }
    qldm_ipc::resource("video")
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
    fn scripts_of_old_players_are_removed() {
        let data = testkit::folder("programs", "scripts");
        let programs = Programs::new(Path::new("none"), &data);
        programs.remove_old_scripts();
        let plugin = programs
            .plugins()
            .unwrap()
            .join("qldm/yt_dlp_plugins/extractor/qldm.py");
        assert!(plugin.is_file() && programs.plugins().is_some());
        let folder = programs.cache.join("challenge-solver");
        std::fs::create_dir_all(&folder).unwrap();
        for (i, name) in ["b", "d", "a", "c", "e", "f"].iter().enumerate() {
            let file = std::fs::File::create(folder.join(name)).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64);
            file.set_modified(at).unwrap();
        }
        programs.remove_old_scripts();
        let there = |name: &str| folder.join(name).exists();
        assert_eq!(
            ["a", "b", "c", "d", "e", "f"].map(there),
            [true, false, true, false, true, true]
        );
    }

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
