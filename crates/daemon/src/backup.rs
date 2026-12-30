//! Saves the settings and the list to a file, and reads them on the same or another computer.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use qldm_ipc::NewDownload;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::store::{Row, Want};

const VERSION: u32 = 1;
const LARGEST: u64 = 256 << 20;

/// Secrets, and settings that only apply to this computer
const LEFT_OUT: [&str; 6] = [
    "proxy_password",
    "torrent_proxy_password",
    "torrent_adapter",
    "remote",
    "remote_key",
    "work_dir",
];

#[derive(Serialize, Deserialize)]
pub struct Backup {
    qldm_backup: u32,
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// Belongs to the window
    #[serde(default)]
    pub prefs: Value,
    #[serde(default)]
    pub downloads: Vec<Item>,
}

#[derive(Serialize, Deserialize)]
pub struct Item {
    pub download: NewDownload,
    #[serde(default)]
    pub done: Option<Done>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Done {
    pub file: PathBuf,
    pub size: u64,
    pub added_at: i64,
    pub finished_at: i64,
}

pub fn write(path: &Path, settings: Value, prefs: Value, rows: Vec<Row>) -> io::Result<usize> {
    let mut settings = match settings {
        Value::Object(all) => all,
        _ => Map::new(),
    };
    LEFT_OUT.iter().for_each(|name| drop(settings.remove(*name)));
    let is_listed = |r: &Row| r.dropped_at.is_none() && r.want != Want::Removing;
    let downloads: Vec<Item> = rows.into_iter().filter(is_listed).filter_map(item).collect();
    let count = downloads.len();
    let backup = Backup {
        qldm_backup: VERSION,
        settings,
        prefs,
        downloads,
    };
    qldm_engine::write_whole(path, &serde_json::to_vec_pretty(&backup)?)?;
    Ok(count)
}

pub fn read(path: &Path) -> io::Result<Backup> {
    let wrong = |_| io::Error::other("this is not a backup of QLDM");
    if std::fs::metadata(path)?.len() > LARGEST {
        return Err(io::Error::other("the file is too large"));
    }
    let backup: Backup = serde_json::from_slice(&std::fs::read(path)?).map_err(wrong)?;
    if backup.qldm_backup > VERSION {
        return Err(io::Error::other("the file was saved by a newer version of QLDM"));
    }
    Ok(backup)
}

fn item(row: Row) -> Option<Item> {
    let done = match (&row.file, row.want) {
        // A completed torrent needs its files and information.
        (_, Want::Done) if row.torrent.is_some() => return None,
        (Some(file), Want::Done) => Some(Done {
            file: file.clone(),
            size: row.size.unwrap_or(0),
            added_at: row.added_at,
            finished_at: row.finished_at.unwrap_or(row.added_at),
        }),
        (None, Want::Done) => return None,
        _ => None,
    };
    let dir = row.goal().to_path_buf();
    let download = NewDownload {
        url: row.url,
        dir: Some(dir),
        name: row.name,
        category: row.category,
        referer: row.referer,
        user_agent: row.user_agent,
        fallback_url: row.fallback_url,
        mirrors: row.mirrors,
        sha256: row.sha256,
        connections: row.connections,
        rate_limit: row.rate_limit,
        priority: row.priority,
        video: row.video,
        // The folder is already part of `dir`.
        list: row.list.map(|l| qldm_ipc::video::InList { folder: false, ..l }),
        torrent: row.torrent,
        queue: Some(row.queue),
        then: row.then,
        ..Default::default()
    };
    Some(Item { download, done })
}

/// Whether a folder is there or can be created, for settings from another computer
pub fn is_usable(dir: &Path) -> bool {
    dir.is_absolute() && std::fs::create_dir_all(dir).is_ok()
}

/// Settings without folders that do not exist on this computer
pub fn fitting(mut settings: Map<String, Value>) -> Map<String, Value> {
    LEFT_OUT.iter().for_each(|name| drop(settings.remove(*name)));
    let is_there = |v: &Value| v.as_str().is_none_or(|dir| is_usable(Path::new(dir)));
    if settings.get("download_dir").is_some_and(|d| !is_there(d)) {
        settings.remove("download_dir");
    }
    let categories = settings.get("categories").and_then(Value::as_array);
    if categories.is_some_and(|all| !all.iter().all(|c| is_there(&c["dir"]))) {
        settings.remove("categories");
    }
    for name in ["sites", "ask_except", "feeds"] {
        for one in settings
            .get_mut(name)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if !is_there(&one["dir"]) {
                one["dir"] = Value::Null;
            }
        }
    }
    settings
}

/// Finds out which downloads of a backup are in the list already.
pub struct Known(HashSet<String>);

impl Known {
    pub fn new<'a>(rows: impl Iterator<Item = &'a Row>) -> Known {
        let of_row = |r: &Row| Known::key(&r.url, &r.video, r.want == Want::Done);
        Known(rows.filter(|r| r.dropped_at.is_none()).map(of_row).collect())
    }

    fn key(url: &str, video: &Option<qldm_ipc::video::Wish>, done: bool) -> String {
        let video = serde_json::to_string(video).unwrap_or_default();
        format!("{done} {url} {video}")
    }

    /// `false` if the list contains it.
    pub fn learn(&mut self, item: &Item) -> bool {
        let d = &item.download;
        self.0.insert(Known::key(&d.url, &d.video, item.done.is_some()))
    }
}
