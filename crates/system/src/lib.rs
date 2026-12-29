//! Windows integration used by the desktop application.

#[cfg(windows)]
pub mod browsers;
#[cfg(windows)]
pub mod disks;
#[cfg(windows)]
pub mod drops;
#[cfg(windows)]
pub mod follow;
pub mod log;
#[cfg(windows)]
pub mod places;
pub mod prefs;
#[cfg(windows)]
pub mod previews;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub mod single;
#[cfg(windows)]
pub mod taskbar;

#[cfg(windows)]
pub use qldm_host::links;
