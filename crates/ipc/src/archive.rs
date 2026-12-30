//! Files in ZIP archives on a server.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    /// Path in the archive, with `/` between the folders
    pub name: String,
    pub size: u64,
    /// Compressed size
    pub packed: u64,
    /// Position of the file in the archive
    pub at: u64,
    pub deflated: bool,
    pub crc: u32,
}

impl Member {
    pub fn file_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or_default()
    }
}

/// Whether the contents of a file with this name can be listed
pub fn is_archive(name: &str) -> bool {
    const KNOWN: [&str; 8] = ["zip", "cbz", "jar", "apk", "xpi", "whl", "nupkg", "vsix"];
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    KNOWN.iter().any(|k| ext.eq_ignore_ascii_case(k))
}
