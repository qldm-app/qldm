//! Video downloads, using yt-dlp for page information.

pub mod choose;
pub mod job;
pub mod known;
pub mod look;
#[cfg_attr(unix, path = "ffmpeg.rs")]
pub mod mp3;
mod native;
pub mod programs;
mod run;
pub mod zip;

pub use job::{Job, Order, Status, tidy_up};
pub use look::Looker;
pub use programs::Programs;
