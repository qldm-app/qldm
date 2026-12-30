//! What the desktop programs ask of the operating system.

pub mod browsers;
pub mod disks;
#[cfg(windows)]
pub mod drops;
pub mod follow;
#[cfg(unix)]
#[path = "linux/image.rs"]
pub mod image;
pub mod log;
#[cfg_attr(unix, path = "linux/places.rs")]
pub mod places;
pub mod player;
pub mod prefs;
#[cfg_attr(unix, path = "linux/previews.rs")]
pub mod previews;
#[cfg_attr(unix, path = "linux/shell.rs")]
pub mod shell;
pub mod single;
#[cfg_attr(unix, path = "linux/taskbar.rs")]
pub mod taskbar;
#[cfg(unix)]
#[path = "linux/wayland.rs"]
pub mod wayland;

pub use qldm_host::links;
