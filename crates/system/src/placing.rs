//! Places for windows on the screen, and which window is in front, for Linux and macOS.

use std::fs::{File, OpenOptions, TryLockError};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    Front,
    Corner,
    Near(i32, i32),
    /// The top left corner
    At(i32, i32),
}

/// Distance from the edges of the screen.
pub const EDGE: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    /// The square of the distance to a point, 0 if the area contains it.
    pub fn distance(&self, (x, y): (i32, i32)) -> i64 {
        let beyond = |v: i32, from: i32, size: i32| i64::from((from - v).max(v - (from + size - 1)).max(0));
        beyond(x, self.left, self.width).pow(2) + beyond(y, self.top, self.height).pow(2)
    }
}

pub fn corner(at: Where, work: Area, (width, height): (i32, i32), edge: i32) -> (i32, i32) {
    let (right, bottom) = (work.left + work.width, work.top + work.height);
    // The menu bar of macOS is always at the top.
    let (upper, gap) = match cfg!(target_os = "macos") {
        true => (work.top + work.height / 2, edge / 2),
        false => (work.top, edge),
    };
    let (x, y) = match at {
        Where::At(x, y) => {
            return (
                x.min(right - width).max(work.left),
                y.min(bottom - height).max(work.top),
            );
        }
        Where::Front => (
            work.left + (work.width - width) / 2,
            work.top + (work.height - height) * 2 / 5,
        ),
        Where::Corner => (right - width - edge, bottom - height - edge),
        Where::Near(x, y) if y < upper => (x - width / 2, work.top + gap),
        Where::Near(x, _) => (x - width / 2, bottom - height - edge),
    };
    (
        x.min(right - width - edge).max(work.left + edge),
        y.min(bottom - height).max(work.top),
    )
}

fn looking() -> std::io::Result<File> {
    let file = qldm_ipc::data_dir()?.join("window.lock");
    OpenOptions::new().create(true).truncate(false).write(true).open(file)
}

/// Whether the main window is the active one. The window holds a lock during this time, because Wayland does not tell,
/// and because the tray icon and the window are the same application for macOS.
pub fn is_window_in_front() -> bool {
    let locked = |f: File| matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock));
    looking().is_ok_and(locked)
}

pub fn window_is_in_front(yes: bool) {
    static HELD: Mutex<Option<File>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if !yes {
        *held = None;
    } else if held.is_none() {
        *held = looking().ok().filter(|f| f.try_lock().is_ok());
    }
}
