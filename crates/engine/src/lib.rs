//! HTTP and FTP download engine.
//!
//! Derived from `hd-engine` of HyperDownload (MIT, see THIRD-PARTY-NOTICES.md).

mod addresses;
pub mod check;
pub mod faults;
mod ftp;
mod helpers;
pub mod hls;
mod hosts;
mod job;
mod limit;
pub mod names;
mod net;
mod pace;
mod parts;
pub mod pieces;
mod proxy;
mod route;
mod server;

pub use helpers::{Help, Helper, Relay, Unhelped};
pub use hosts::Hosts;
pub use job::{
    Download, Mirror, Phase, Segment, Standing, Status, carry, free_space, part_of, readdress, rename_patiently,
    state_of, tidy_up,
};
pub use limit::Limit;
pub use net::{Glance, Identity, fetch_range, fetch_small, glance, refuses, sizes};
pub use parts::{Parts, PartsEnd, Progress, Section, fetch_parts, select, write_whole};
pub use pieces::Saved;
pub use proxy::{Access, Proxy, proxy_address, set_proxy};
pub use route::Route;
pub use server::Server;

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Receives the events that have to be persisted before the download continues.
pub trait Ledger: Send + Sync {
    fn placed(&self, target: &Path) -> std::io::Result<()>;
    fn finished(&self, file: &Path, size: u64) -> std::io::Result<()>;
    /// The finished file belongs in this folder below its destination.
    fn sorted(&self, _folder: &str) -> std::io::Result<()> {
        Ok(())
    }
}

/// Provides the URL of a download whose links expire.
pub trait Locate: Send + Sync {
    fn locate(&self, fresh: bool) -> Result<Source, Unfound>;
}

#[derive(Clone, Default)]
pub struct Source {
    pub url: String,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    pub most_at_once: u64,
    pub parts: Option<Vec<hls::Part>>,
}

#[derive(Clone, Debug)]
pub struct Unfound {
    pub why: String,
    pub may_pass: bool,
}

#[derive(Clone, Default)]
pub struct Request {
    pub url: String,
    pub dir: PathBuf,
    pub name: Option<String>,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    pub user_agent: Option<String>,
    pub connections: usize,
    pub fallback_url: Option<String>,
    pub sha256: Option<String>,
    pub ledger: Option<Arc<dyn Ledger>>,
    pub locate: Option<Arc<dyn Locate>>,
    /// Other addresses of the same file
    pub mirrors: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub most_at_once: u64,
}

impl Request {
    pub(crate) fn at(&self, source: Source) -> Request {
        Request {
            url: source.url,
            referer: source.referer,
            cookie: source.cookie,
            user_agent: source.user_agent,
            authorization: None,
            headers: source.headers,
            most_at_once: source.most_at_once,
            ..self.clone()
        }
    }
}

pub const PART_EXT: &str = "qlpart";
