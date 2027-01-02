//! Protocol between the daemon and its clients, see docs/PROTOCOL.md.

pub mod archive;
mod client;
pub mod colors;
pub mod feed;
mod frame;
#[cfg_attr(unix, path = "socket.rs")]
pub mod pipe;
mod place;
pub mod plan;
pub mod play;
mod start;
pub mod torrent;
pub mod video;

use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use client::{Client, Error};
pub use frame::{MAX_ANSWER, MAX_CALL, read, write};
#[cfg(target_os = "linux")]
pub use place::xdg;
pub use place::{data_dir, downloads_folder, make_data_dir, pipe_name};
#[cfg(target_os = "linux")]
pub use start::app_image;
#[cfg(target_os = "macos")]
pub use start::bundle;
pub use start::{beside, note_end, resource, running, start_beside, started, was_ended};

/// Versions with the same `major` are compatible. `minor` increases with additions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

pub const VERSION: Version = Version { major: 1, minor: 0 };

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: Version,
    pub client: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: Version,
    pub daemon: String,
    pub pid: u32,
}

/// A request with the ID that its answer refers to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    pub id: u64,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    Status,
    /// Pauses all downloads and stops the daemon.
    Shutdown,
    Add(Box<NewDownload>),
    List {
        #[serde(default)]
        offset: usize,
        #[serde(default = "a_page")]
        limit: usize,
    },
    Get {
        id: i64,
    },
    /// Waits up to `wait_ms` for changes after revision `since`. Without `progress`, progress alone does not
    /// count.
    Changes {
        since: u64,
        #[serde(default)]
        wait_ms: u32,
        #[serde(default)]
        progress: bool,
    },
    /// Segments of a download.
    Pieces {
        id: i64,
    },
    Pause(Which),
    Resume(Which),
    /// Unfinished files are always deleted, finished files only with `delete_file`.
    Remove {
        ids: Vec<i64>,
        #[serde(default)]
        delete_file: bool,
    },
    ClearFinished,
    Move {
        id: i64,
        to: Place,
    },
    Change {
        id: i64,
        #[serde(default)]
        priority: Option<i32>,
        #[serde(default)]
        rate_limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<Box<Address>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Box<Destination>>,
    },
    /// Changes the queue of downloads and what happens after each of them.
    Assign {
        ids: Vec<i64>,
        #[serde(default)]
        queue: Option<u32>,
        #[serde(default)]
        then: Option<plan::Then>,
    },
    /// Speed of a download over time.
    Speeds {
        id: i64,
    },
    /// Downloaded amounts since a day.
    Traffic {
        since: i32,
    },
    /// The mirrors of a download, after replacing them with `urls`.
    Mirrors {
        id: i64,
        #[serde(default)]
        urls: Option<Vec<String>>,
    },
    /// The devices that help with a download. `on` starts or ends the cooperative download.
    Cooperate {
        id: i64,
        #[serde(default)]
        on: Option<bool>,
    },
    /// Helps another device with its download, given by the link of its invitation.
    Help {
        link: String,
        /// Loads the parts over mobile data, also while there is Wi-Fi
        #[serde(default)]
        mobile: bool,
    },
    /// The downloads of other devices with which this one helps
    Helps,
    /// The devices that this one knows from cooperative downloads
    Partners,
    /// Forgets a device. If it can control this one, its access ends, too.
    ForgetPartner {
        id: i64,
    },
    RenamePartner {
        id: i64,
        name: String,
    },
    /// Introduces this device to one that it controls, which can then invite it to cooperative downloads. `key` is what
    /// the other device gave it for the PIN.
    Meet {
        address: String,
        key: String,
    },
    /// Invites known devices to a cooperative download that was started with `Cooperate`.
    Invite {
        id: i64,
        partners: Vec<i64>,
    },
    /// Declines the invitation of another device. `Help` with its link accepts it.
    Decline {
        id: i64,
    },
    /// Ends the help with a download of another device.
    StopHelping {
        id: i64,
    },
    /// The address where a player reads a download, also while it is not completed.
    Play {
        id: i64,
        /// Position in the torrent. Default: its largest video or audio file.
        #[serde(default)]
        file: Option<usize>,
    },
    /// The devices that control this computer.
    Devices,
    /// Refuses the device that wants to connect, see `Status::visitor`.
    Reject {
        id: i64,
    },
    /// Changes the name that is shown for a connected device.
    RenameDevice {
        id: i64,
        name: String,
    },
    /// Ends the access of a device and forgets it. Without `id`, all devices are forgotten.
    Disconnect {
        #[serde(default)]
        id: Option<i64>,
    },
    /// Keeps the computer on, see `Status::ending`.
    Stay,
    /// The links on a web page.
    Links(video::Page),
    /// The contents of a feed. `again` reads it from the server first.
    Feed {
        id: u32,
        #[serde(default)]
        again: bool,
    },
    /// Downloads items of a feed, given by their addresses.
    TakeItems {
        id: u32,
        urls: Vec<String>,
    },
    /// Saves the settings, the preferences of the window and the list to a file, without passwords and cookies.
    Export {
        path: PathBuf,
        #[serde(default)]
        prefs: serde_json::Value,
    },
    /// Adds what `Export` has saved. Unfinished downloads are paused.
    Import(PathBuf),
    /// The files in the ZIP archive of a download, which does not have to be completed.
    Archive {
        id: i64,
    },
    /// Answers the download confirmation.
    Decide {
        id: i64,
        answer: Decision,
        #[serde(default)]
        place: Destination,
        #[serde(default)]
        always: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<Vec<usize>>,
    },
    /// Restores a download canceled in the confirmation.
    Undo {
        id: i64,
    },
    /// Suggested folders, and an existing download of the same file.
    Suggest {
        id: i64,
    },
    History {
        id: i64,
    },
    /// Unfinished files that do not belong to any download in the list.
    Leftovers,
    RemoveLeftovers(Vec<PathBuf>),
    Adopt(PathBuf),
    /// The connected network adapters.
    Adapters,
    Settings,
    /// Changes only the given fields of `Settings`.
    ChangeSettings(serde_json::Map<String, serde_json::Value>),
    Components,
    /// Returns immediately. The result appears in `Status::release`.
    LookForRelease,
    InstallRelease,
    /// Reads the video information of a page. Can take up to two minutes.
    LookUp(video::Page),
    /// Stores the request headers of a page for a later `LookUp`.
    Remember(video::Page),
    /// Reads a local `.torrent` file.
    ReadTorrent(PathBuf),
    Contents {
        id: i64,
    },
    /// Peers and trackers of a torrent.
    Swarm {
        id: i64,
    },
    /// Starts or stops seeding a finished torrent.
    Share {
        id: i64,
        on: bool,
    },
}

fn a_page() -> usize {
    500
}

pub const MOST_LISTED: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Which {
    All,
    Ids(Vec<i64>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Download,
    Later,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    First,
    Last,
    Up,
    Down,
    Before(i64),
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewDownload {
    pub url: String,
    /// Absolute path. Default: folder of the category or the download folder.
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    pub category: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    /// Stored encrypted, and deleted when the download is finished.
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    /// Used if `url` fails.
    pub fallback_url: Option<String>,
    /// Other addresses of the same file
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<String>,
    pub sha256: Option<String>,
    /// 0 selects the number automatically.
    pub connections: u32,
    /// Bytes per second; 0 is unlimited.
    pub rate_limit: u32,
    pub priority: i32,
    pub paused: bool,
    /// Starts immediately, ignoring `Settings::max_active`.
    pub at_once: bool,
    pub video: Option<video::Wish>,
    /// Uses the sign-in data of another download with the same link, for files of the same archive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub like: Option<i64>,
    /// The playlist or series that a video belongs to.
    pub list: Option<video::InList>,
    /// Shows the confirmation if `Settings::ask` requires it.
    pub ask: bool,
    pub size: Option<u64>,
    pub torrent: Option<torrent::Wish>,
    /// Default: the queue of the rule for the site, or the main queue.
    pub queue: Option<u32>,
    pub then: plan::Then,
}

impl fmt::Debug for NewDownload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewDownload")
            .field("dir", &self.dir)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Address {
    pub url: String,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
    pub authorization: Option<String>,
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Address").finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Destination {
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
}

impl fmt::Debug for Destination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Destination").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Download {
    pub id: i64,
    pub url: String,
    pub dir: PathBuf,
    #[serde(default)]
    pub file: Option<PathBuf>,
    pub state: State,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub content_type: Option<String>,
    pub done: u64,
    pub speed: u64,
    pub connections: u32,
    pub priority: i32,
    pub rate_limit: u32,
    #[serde(default)]
    pub category: Option<String>,
    pub added_at: i64,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub retry_at: Option<i64>,
    #[serde(default)]
    pub resumable: Option<bool>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub video: Option<video::Wish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<video::InList>,
    #[serde(default)]
    pub step: Option<video::Step>,
    #[serde(default)]
    pub about: bool,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Destination>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub asks: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub moving: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent: Option<torrent::Torrent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<Server>,
    #[serde(default)]
    pub queue: u32,
    #[serde(default)]
    pub then: plan::Then,
}

/// The server that sends a file, after all redirects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub host: String,
    pub encrypted: bool,
    /// Unknown behind a proxy.
    pub address: Option<IpAddr>,
    /// The name the server gives itself.
    pub software: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub what: Happened,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Happened {
    Added,
    Started,
    Paused,
    Interrupted,
    Failed,
    NewAddress,
    Fetched,
    Finished,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub dir: PathBuf,
    pub why: Why,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    Set,
    Site,
    Category,
    Usual,
    #[serde(other)]
    Recent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestions {
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub same: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leftover {
    pub folder: PathBuf,
    pub name: String,
    pub size: u64,
    pub since: i64,
}

/// Devices that download a file together.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cooperation {
    /// The end of the link for other devices, after `qldm://HOST:PORT`. Without it, no device can join.
    pub invitation: Option<String>,
    /// In the order of `Piece::helper`
    pub helpers: Vec<Helper>,
}

/// Another device that loads parts of a download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Helper {
    pub name: String,
    /// Its number in `Request::Partners`, as long as it is a known device
    #[serde(default)]
    pub partner: Option<i64>,
    /// Whether it was removed by ending the cooperative download
    #[serde(default)]
    pub is_gone: bool,
    /// Whether the download is as fast without it, as in a network where all devices share one connection
    #[serde(default)]
    pub no_gain: bool,
    pub standing: Standing,
    pub connections: u32,
    pub done: u64,
    pub speed: u64,
}

impl Helper {
    /// Whether it is of interest: a device that did not load anything is not, unless it is about to.
    pub fn is_shown(&self) -> bool {
        self.done > 0 || !self.is_gone && !matches!(self.standing, Standing::Bad(_))
    }
}

/// A device known from a cooperative download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partner {
    pub id: i64,
    pub name: String,
    /// Where this device waits for invitations. `None` for a device that this one can invite.
    pub address: Option<String>,
    pub online: bool,
    pub seen_at: i64,
    /// The number of the same device in `Request::Devices`, if it can control this one
    #[serde(default)]
    pub device: Option<i64>,
    /// The downloads of this device with which it helps at the moment
    #[serde(default)]
    pub helps: Vec<i64>,
}

/// The invitation of a known device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invited {
    pub id: i64,
    /// The name of the other device
    pub host: String,
    /// The name of the file
    pub name: String,
    pub link: String,
}

/// The help of this device with the download of another one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Help {
    pub id: i64,
    /// The name of the file
    pub name: String,
    /// The address of the other device
    pub address: String,
    pub state: HelpState,
    /// The bytes passed on
    pub done: u64,
    /// Loads over mobile data
    #[serde(default)]
    pub mobile: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelpState {
    Connecting,
    Active,
    Over,
    Failed(String),
}

/// Another address of the file of a download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mirror {
    pub url: String,
    pub standing: Standing,
    /// Active connections
    pub connections: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Not compared with the file yet
    New,
    Good,
    /// Not used, because of an error or another file
    Bad(String),
}

pub const MOST_MIRRORS: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    #[serde(default)]
    pub text: String,
    /// The page shows it as an image.
    #[serde(default)]
    pub picture: bool,
}

/// The bytes `start..end` of the file, of which the first `done` are downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub start: u64,
    pub end: u64,
    pub done: u64,
    pub active: bool,
    #[serde(default)]
    pub speed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<IpAddr>,
    /// The request is sent, but there is no data yet.
    #[serde(default, skip_serializing_if = "is_false")]
    pub waiting: bool,
    /// The position in `Cooperation::helpers` of the device that loads or loaded this part
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<usize>,
}

/// Answer to `Request::Changes`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Changes {
    pub revision: u64,
    /// The client has to discard its list and start with `items`.
    pub all: bool,
    /// More changes are available immediately.
    pub more: bool,
    pub items: Vec<Download>,
    pub removed: Vec<i64>,
    pub status: Option<Status>,
    pub stopping: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub max_active: u32,
    /// Connections per download; 0 is automatic.
    pub connections: u32,
    /// Connections to one host for all downloads; 0 is unlimited.
    pub connections_per_host: u32,
    /// Bytes per second for all downloads; 0 is unlimited.
    pub rate_limit: u32,
    pub retries: u32,
    /// Seconds before the first retry. Doubles with each further retry.
    pub retry_wait: u32,
    pub download_dir: Option<PathBuf>,
    pub categories: Vec<Category>,
    pub look_for_releases: bool,
    pub ask: Ask,
    pub ask_above: u64,
    pub ask_except: Vec<Exception>,
    /// Bytes downloaded while the confirmation is open.
    pub fetch_while_asking: u64,
    pub work: WorkPlace,
    /// Folder for unfinished downloads with `WorkPlace::OneFolder`.
    pub work_dir: Option<PathBuf>,
    /// Days until unfinished files without a download are deleted; 0 keeps them.
    pub keep_leftovers: u32,
    pub share: bool,
    /// Seeding stops at this upload ratio; 0 is unlimited.
    pub share_ratio: f64,
    pub upload_limit: u32,
    /// Accepts incoming torrent connections, using UPnP port forwarding.
    pub let_in: bool,
    pub torrent_port: u16,
    /// Prefers encrypted torrent connections.
    pub encrypt: bool,
    /// Name of the only network adapter that torrents may use.
    pub torrent_adapter: Option<String>,
    /// Torrents wait until a VPN is connected, and use only the VPN.
    pub torrent_vpn: bool,
    /// SOCKS5 proxy for torrents as `host:port`.
    pub torrent_proxy: Option<String>,
    pub torrent_proxy_user: String,
    /// Answers contain `HIDDEN` instead of the password.
    pub torrent_proxy_password: String,
    pub queues: Vec<plan::Line>,
    pub schedule: Vec<plan::Rule>,
    /// When all downloads are completed. Applies once.
    pub when_done: plan::Then,
    pub sites: Vec<plan::Site>,
    pub feeds: Vec<feed::Feed>,
    /// Proxy for everything except torrents.
    pub proxy: plan::ProxyUse,
    /// `host:port`
    pub proxy_address: String,
    pub proxy_user: String,
    /// Answers contain `HIDDEN` instead of the password.
    pub proxy_password: String,
    /// Control from other devices in the network, with a web page
    pub remote: bool,
    pub remote_port: u16,
    /// Adds the chapters and the cover picture to videos and audio files.
    pub chapters_and_cover: bool,
}

pub const REMOTE_PORT: u16 = 8130;

pub const HIDDEN: &str = "********";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    #[default]
    Always,
    New,
    Large,
    Never,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exception {
    pub site: Option<String>,
    pub extension: Option<String>,
    pub dir: Option<PathBuf>,
}

/// A device that wants to control this computer. It needs the PIN, which only this computer shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visitor {
    pub id: i64,
    /// System and browser, empty if they are unknown
    pub name: String,
    pub address: String,
    pub pin: String,
    pub until: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: i64,
    /// System and browser, empty if they are unknown
    pub name: String,
    pub added_at: i64,
    pub seen_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    /// The name in the Windows settings
    pub name: String,
    pub address: String,
    /// The VPN that this computer uses for the internet
    #[serde(default)]
    pub vpn: bool,
}

/// The addresses of this computer that other devices can reach, the most likely one first.
pub fn reachable(adapters: &[Adapter]) -> Vec<(String, String)> {
    let rank = |a: &Adapter| {
        let ip: std::net::Ipv4Addr = a.address.parse().ok()?;
        let name = a.name.to_lowercase();
        let is_virtual = [
            "vethernet",
            "wsl",
            "virtual",
            "vmware",
            "docker",
            "vpn",
            "tun",
            "tap",
            "veth",
            "br-",
        ];
        let is_virtual = is_virtual.iter().any(|v| name.contains(v));
        let is_usable = !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified();
        is_usable.then_some((is_virtual, !ip.is_private(), ip.octets()[0] != 192, ip))
    };
    let mut all: Vec<_> = adapters.iter().filter_map(|a| Some((rank(a)?, a))).collect();
    // Some networks give public addresses to all devices. Only there, they are shown.
    let is_local = all.iter().any(|((is_virtual, public, ..), _)| !is_virtual && !public);
    all.retain(|((_, public, ..), _)| !is_local || !public);
    all.sort_by_key(|(rank, _)| *rank);
    all.into_iter()
        .map(|(_, a)| (a.name.clone(), a.address.clone()))
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkPlace {
    #[default]
    SameDrive,
    OneFolder,
    Destination,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    pub dir: PathBuf,
    #[serde(default)]
    pub extensions: Vec<String>,
}

/// The default categories, as subfolders of `folder`.
pub fn usual_categories(folder: &std::path::Path) -> Vec<Category> {
    let kinds = [
        ("Videos", "mp4 mkv webm avi mov wmv m4v mpg mpeg flv"),
        ("Music", "mp3 flac wav ogg opus m4a aac wma"),
        ("Images", "jpg jpeg png gif webp svg bmp tif tiff heic avif psd"),
        (
            "Documents",
            "pdf doc docx xls xlsx ppt pptx odt ods odp txt rtf epub csv md",
        ),
        ("Programs", "exe msi msix appx apk"),
        ("Archives", "zip 7z rar gz tgz xz bz2 zst tar cab iso img"),
        ("Torrents", "torrent"),
    ];
    let category = |(name, extensions): (&str, &str)| Category {
        name: name.into(),
        dir: folder.join(name),
        extensions: extensions.split(' ').map(String::from).collect(),
    };
    kinds.into_iter().map(category).collect()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_active: 5,
            connections: 0,
            connections_per_host: 16,
            rate_limit: 0,
            retries: 10,
            retry_wait: 10,
            download_dir: None,
            categories: Vec::new(),
            look_for_releases: true,
            ask: Ask::Always,
            ask_above: 50 << 20,
            ask_except: Vec::new(),
            // A phone may pay for its data.
            fetch_while_asking: if cfg!(target_os = "android") { 0 } else { 256 << 20 },
            work: WorkPlace::SameDrive,
            work_dir: None,
            keep_leftovers: 30,
            // Seeding needs battery power and mobile data.
            share: cfg!(not(target_os = "android")),
            share_ratio: 1.,
            upload_limit: 1 << 20,
            let_in: false,
            torrent_port: 0,
            encrypt: true,
            torrent_adapter: None,
            torrent_vpn: false,
            torrent_proxy: None,
            torrent_proxy_user: String::new(),
            torrent_proxy_password: String::new(),
            queues: Vec::new(),
            schedule: Vec::new(),
            when_done: plan::Then::Nothing,
            sites: Vec::new(),
            feeds: Vec::new(),
            proxy: plan::ProxyUse::System,
            proxy_address: String::new(),
            proxy_user: String::new(),
            proxy_password: String::new(),
            remote: false,
            remote_port: REMOTE_PORT,
            chapters_and_cover: true,
        }
    }
}

impl Settings {
    /// The queue with this id. A queue that no longer exists is the main queue.
    pub fn queue(&self, id: u32) -> plan::Line {
        let known = |id: u32| self.queues.iter().find(|q| q.id == id).cloned();
        known(id).or_else(|| known(plan::MAIN)).unwrap_or_default()
    }

    /// The category that videos belong to.
    pub fn video_category(&self) -> Option<&Category> {
        let is_mp4 = |e: &String| e.trim_start_matches('.').eq_ignore_ascii_case("mp4");
        self.categories.iter().find(|c| c.extensions.iter().any(is_mp4))
    }

    pub fn check(&self) -> Result<(), String> {
        if !(1..=50).contains(&self.max_active) {
            return Err("max_active must be 1 to 50".into());
        }
        if self.connections > 32 {
            return Err("connections must be 0 to 32".into());
        }
        if self.connections_per_host > 256 {
            return Err("connections_per_host must be 0 to 256".into());
        }
        if self.retry_wait > 3600 {
            return Err("retry_wait must be 0 to 3600".into());
        }
        if self.work == WorkPlace::OneFolder && self.work_dir.is_none() {
            return Err("work_dir must name the folder".into());
        }
        if !(0. ..=1000.).contains(&self.share_ratio) {
            return Err("share_ratio must be 0 to 1000".into());
        }
        if self.torrent_adapter.as_ref().is_some_and(|a| a.trim().is_empty()) {
            return Err("torrent_adapter must name an adapter".into());
        }
        if self.torrent_proxy.as_ref().is_some_and(|p| !is_host_and_port(p)) {
            return Err("torrent_proxy must be a host and port, such as 127.0.0.1:1080".into());
        }
        if self.torrent_proxy_user.len() > 255 || self.torrent_proxy_password.len() > 255 {
            return Err("the user name and password of the proxy can have up to 255 bytes".into());
        }
        if self.proxy_user.len() > 255 || self.proxy_password.len() > 255 {
            return Err("the user name and password of the proxy can have up to 255 bytes".into());
        }
        let own_proxy = matches!(self.proxy, plan::ProxyUse::Http | plan::ProxyUse::Socks);
        if own_proxy && !is_host_and_port(&self.proxy_address) {
            return Err("proxy_address must be a host and port, such as 127.0.0.1:8080".into());
        }
        if self.remote_port < 1024 {
            return Err("remote_port must be 1024 to 65535".into());
        }
        let mut ids = std::collections::HashSet::new();
        if !self.queues.iter().all(|q| ids.insert(q.id)) {
            return Err("two queues have the same id".into());
        }
        if self
            .queues
            .iter()
            .any(|q| q.id != plan::MAIN && q.name.trim().is_empty())
        {
            return Err("a queue needs a name".into());
        }
        if self.queues.iter().any(|q| q.max_active > 50) {
            return Err("max_active of a queue must be 0 to 50".into());
        }
        let mut ids = std::collections::HashSet::new();
        if !self.feeds.iter().all(|f| ids.insert(f.id)) {
            return Err("two feeds have the same id".into());
        }
        let is_web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
        if !self.feeds.iter().all(|f| is_web(&f.url)) {
            return Err("the address of a feed must start with https:// or http://".into());
        }
        if self.schedule.iter().any(|r| r.from >= plan::DAY || r.to >= plan::DAY) {
            return Err("times of the schedule must be 0 to 1439".into());
        }
        if self.when_done == plan::Then::Open {
            return Err("when_done can only be about the computer".into());
        }
        if self
            .sites
            .iter()
            .any(|s| s.site.trim().is_empty() || s.connections > 32)
        {
            return Err("a rule needs a site and 0 to 32 connections".into());
        }
        let dirs = [&self.download_dir, &self.work_dir].into_iter().flatten();
        let dirs = dirs.chain(self.categories.iter().map(|c| &c.dir));
        let dirs = dirs.chain(self.sites.iter().filter_map(|s| s.dir.as_ref()));
        let dirs = dirs.chain(self.ask_except.iter().filter_map(|e| e.dir.as_ref()));
        if let Some(d) = { dirs }.find(|d| !d.is_absolute()) {
            return Err(format!("{} is not an absolute path", d.display()));
        }
        if self.categories.iter().any(|c| c.name.trim().is_empty()) {
            return Err("a category needs a name".into());
        }
        Ok(())
    }
}

/// `Authorization` header for a user name and a password.
pub fn basic(user: &str, password: &str) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut header = "Basic ".to_owned();
    for part in format!("{user}:{password}").as_bytes().chunks(3) {
        let bits = (0..3).fold(0u32, |b, i| b << 8 | u32::from(part.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * i)) as usize & 63];
            header.push(if i > part.len() { '=' } else { digit.into() });
        }
    }
    header
}

pub fn is_host_and_port(address: &str) -> bool {
    let Some((host, port)) = address.rsplit_once(':') else {
        return false;
    };
    let is_v6 = |h: &str| h.parse::<std::net::Ipv6Addr>().is_ok();
    let is_host = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(inside) => is_v6(inside),
        None => !host.is_empty() && !host.contains(|c: char| c.is_whitespace() || "/:@[]".contains(c)),
    };
    is_host && port.parse::<u16>().is_ok_and(|p| p > 0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub daemon: String,
    pub pid: u32,
    pub running: usize,
    pub queued: usize,
    pub speed: u64,
    pub data_dir: PathBuf,
    #[serde(default)]
    pub release: Box<Release>,
    #[serde(default)]
    pub ending: Option<plan::Ending>,
    /// Why other devices cannot connect
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visitor: Option<Box<Visitor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invited: Option<Box<Invited>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    pub can_look: bool,
    pub can_install: bool,
    pub looked_at: Option<i64>,
    pub newer: Option<Newer>,
    pub step: Option<ReleaseStep>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Newer {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseStep {
    Looking,
    Fetching { done: u64 },
    Installing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Status(Status),
    Download(Box<Download>),
    Downloads {
        total: usize,
        items: Vec<Download>,
    },
    Changes(Changes),
    Pieces(Vec<Piece>),
    Suggestions(Suggestions),
    History(Vec<Event>),
    Leftovers(Vec<Leftover>),
    Adapters(Vec<Adapter>),
    Devices(Vec<Device>),
    Settings(Box<Settings>),
    Components(Vec<video::Component>),
    Found(Box<video::Found>),
    Contents(Box<torrent::Contents>),
    Swarm(Box<torrent::Swarm>),
    Speeds(Box<plan::Speeds>),
    Traffic(Vec<plan::Traffic>),
    Links(Vec<Link>),
    Archive(Vec<archive::Member>),
    Feed(Box<feed::Contents>),
    Count(usize),
    Imported(Box<Imported>),
    Mirrors(Vec<Mirror>),
    Cooperation(Cooperation),
    Helps(Vec<Help>),
    Partners(Vec<Partner>),
    /// An address on this computer
    Play(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Imported {
    /// Downloads added to the list
    pub added: usize,
    pub prefs: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answer {
    pub id: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(Reply),
    Error(Problem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Version,
    UnknownMethod,
    Invalid,
    NotFound,
    Failed,
    Internal,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Problem {
    pub code: Code,
    pub message: String,
}

impl Problem {
    pub fn new(code: Code, message: impl Into<String>) -> Problem {
        Problem {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Greeting {
    Welcome(Welcome),
    Error(Problem),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_messages_as_they_are_on_the_wire() {
        let call = |v: serde_json::Value| serde_json::from_value::<Call>(v).unwrap().request;
        assert!(matches!(call(json!({"id": 1, "method": "status"})), Request::Status));
        assert!(matches!(
            call(json!({"id": 1, "method": "list", "params": {}})),
            Request::List { offset: 0, limit: 500 }
        ));
        assert!(matches!(
            call(json!({"id": 1, "method": "pause", "params": "all"})),
            Request::Pause(Which::All)
        ));
        assert!(matches!(
            call(json!({"id": 1, "method": "move", "params": {"id": 4, "to": "up"}})),
            Request::Move { id: 4, to: Place::Up }
        ));
        let Request::Add(new) = call(json!({"id": 1, "method": "add", "params": {"url": "https://a/", "later": true}}))
        else {
            panic!()
        };
        assert_eq!((new.url.as_str(), new.priority), ("https://a/", 0));
        let to_value = |a: Outcome| serde_json::to_value(Answer { id: 7, outcome: a }).unwrap();
        assert_eq!(
            to_value(Outcome::Ok(Reply::Done)),
            json!({"id": 7, "ok": {"kind": "done"}})
        );
        assert_eq!(
            to_value(Outcome::Error(Problem::new(Code::NotFound, "no"))),
            json!({"id": 7, "error": {"code": "not_found", "message": "no"}})
        );
    }

    #[test]
    fn a_new_download_does_not_show_its_secrets() {
        let new = NewDownload {
            url: "https://a/?token=t0ken".into(),
            cookie: Some("s3cret".into()),
            ..Default::default()
        };
        let text = format!("{:?}", Request::Add(Box::new(new)));
        assert!(!text.contains("s3cret") && !text.contains("t0ken"), "{text}");
    }

    #[test]
    fn settings_are_checked() {
        assert!(Settings::default().check().is_ok());
        assert!(
            Settings {
                max_active: 0,
                ..Default::default()
            }
            .check()
            .is_err()
        );
        assert!(
            Settings {
                download_dir: Some("relative".into()),
                ..Default::default()
            }
            .check()
            .is_err()
        );
    }
}
