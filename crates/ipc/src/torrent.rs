//! Protocol types for torrents.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    pub files: Option<Vec<usize>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Torrent {
    pub hash: String,
    #[serde(default)]
    pub known: bool,
    #[serde(default)]
    pub folder: bool,
    /// Whether a selected file is a video or audio file
    #[serde(default)]
    pub plays: bool,
    #[serde(default)]
    pub checking: bool,
    #[serde(default)]
    pub sharing: Option<Sharing>,
    #[serde(default)]
    pub giving: u64,
    #[serde(default)]
    pub given: u64,
    #[serde(default)]
    pub partly: bool,
    /// Seeders among the connected peers
    #[serde(default)]
    pub seeders: u32,
    /// Starts when this is connected
    #[serde(default)]
    pub waits_for: Option<Link>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Vpn,
    Adapter,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Swarm {
    /// Number of peer addresses found
    pub found: u32,
    pub connected: u32,
    pub seeders: u32,
    /// The fastest connected peers
    pub peers: Vec<Peer>,
    pub trackers: Vec<Tracker>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub address: String,
    pub client: Option<String>,
    pub received: u64,
    pub sent: u64,
    pub down: u64,
    pub up: u64,
}

/// Neither counts nor an error means that the answer is still pending.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tracker {
    pub name: String,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sharing {
    UntilEnough,
    UntilStopped,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contents {
    pub link: String,
    pub hash: String,
    pub name: String,
    pub size: u64,
    pub single: bool,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub number: usize,
    pub path: PathBuf,
    pub size: u64,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub wanted: bool,
}
