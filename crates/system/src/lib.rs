//! What the desktop programs ask of the operating system.

pub mod browsers;
pub mod disks;
#[cfg(windows)]
pub mod drops;
pub mod follow;
#[cfg(target_os = "linux")]
#[path = "linux/image.rs"]
pub mod image;
pub mod log;
#[cfg(unix)]
mod pictures;
#[cfg_attr(target_os = "linux", path = "linux/places.rs")]
#[cfg_attr(target_os = "macos", path = "mac/places.rs")]
pub mod places;
#[cfg(unix)]
mod placing;
pub mod player;
pub mod prefs;
#[cfg_attr(target_os = "linux", path = "linux/previews.rs")]
#[cfg_attr(target_os = "macos", path = "mac/previews.rs")]
pub mod previews;
#[cfg_attr(target_os = "linux", path = "linux/shell.rs")]
#[cfg_attr(target_os = "macos", path = "mac/shell.rs")]
pub mod shell;
pub mod single;
#[cfg_attr(target_os = "linux", path = "linux/taskbar.rs")]
#[cfg_attr(target_os = "macos", path = "mac/taskbar.rs")]
pub mod taskbar;
#[cfg(target_os = "linux")]
#[path = "linux/wayland.rs"]
pub mod wayland;

pub use qldm_host::links;
