//! BitTorrent downloads, based on librqbit.

mod files;
mod job;
mod meta;
mod network;
mod session;
mod stream;
mod tracker;
pub mod veil;

pub use job::{Job, Order, Peer, Share, Status, Step, Swarm};
pub use meta::{Entry, Info, LARGEST, Magnet};
pub use network::{Adapter, Network, Proxy, adapters, vpn};
pub use session::{Options, Torrents};
pub use stream::Stream;
pub use tracker::{Count, Tracker};
