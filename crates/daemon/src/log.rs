//! Log file of the daemon.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MOST: u64 = 1 << 20;

pub struct Log {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

fn open(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

impl Log {
    pub fn new(data_dir: &Path) -> Log {
        let path = data_dir.join("qldmd.log");
        Log {
            file: Mutex::new(open(&path)),
            path,
        }
    }

    pub fn write(&self, text: impl AsRef<str>) {
        let mut file = self.file.lock().unwrap();
        if file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() > MOST)
        {
            *file = None;
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.log"));
            *file = open(&self.path);
        }
        if let Some(f) = file.as_mut() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let text = text.as_ref().replace(['\r', '\n'], " ");
            let line = format!("{}.{:03} {text}\n", now.as_secs(), now.subsec_millis());
            let _ = f.write_all(line.as_bytes());
        }
    }
}
