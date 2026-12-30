//! Position of windows, and what is in front. Only X11 allows both; Wayland leaves them to the desktop.

use std::sync::OnceLock;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt, Window as Id, get_property, intern_atom};
use x11rb::rust_connection::RustConnection;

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
struct Area {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

pub fn is_wayland() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")
}

/// Whether a small window can be put in the corner of the screen. GNOME does not allow this on Wayland.
pub fn has_corner() -> bool {
    !is_wayland() || crate::wayland::offers().edges
}

fn screen() -> Option<&'static (RustConnection, Id)> {
    static SCREEN: OnceLock<Option<(RustConnection, Id)>> = OnceLock::new();
    let connect = || {
        let (connection, number) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(number)?.root;
        Some((connection, root))
    };
    SCREEN.get_or_init(connect).as_ref()
}

fn values(window: Id, name: &str) -> Option<Vec<u32>> {
    let (x, _) = screen()?;
    let atom = intern_atom(x, true, name.as_bytes()).ok()?.reply().ok()?.atom;
    let property = get_property(x, false, window, atom, AtomEnum::ANY, 0, 64);
    Some(property.ok()?.reply().ok()?.value32()?.collect())
}

/// The part of the main monitor that panels leave free. For a saved position: the whole monitor nearest to it.
fn work_area(at: Where) -> Option<Area> {
    let (x, root) = screen()?;
    if let Where::At(left, top) = at
        && let Some(monitor) = monitors(x, *root).and_then(|m| nearest(&m, (left, top)))
    {
        return Some(monitor);
    }
    let geometry = x.get_geometry(*root).ok()?.reply().ok()?;
    let mut area = Area {
        left: 0,
        top: 0,
        width: geometry.width.into(),
        height: geometry.height.into(),
    };
    let common = |a: Area, b: Area| {
        let (left, top) = (a.left.max(b.left), a.top.max(b.top));
        Area {
            left,
            top,
            width: (a.left + a.width).min(b.left + b.width) - left,
            height: (a.top + a.height).min(b.top + b.height) - top,
        }
    };
    if let Some([left, top, width, height, ..]) = values(*root, "_NET_WORKAREA").as_deref() {
        let [left, top, width, height] = [*left, *top, *width, *height].map(|v| v as i32);
        area = common(
            area,
            Area {
                left,
                top,
                width,
                height,
            },
        );
    }
    if let Some(main) = monitors(x, *root).and_then(|m| m.first().copied()) {
        area = common(area, main);
    }
    (area.width > 0 && area.height > 0).then_some(area)
}

/// The monitors, with the main one first.
fn monitors(x: &RustConnection, root: Id) -> Option<Vec<Area>> {
    use x11rb::protocol::randr::{ConnectionExt, MonitorInfo};
    let monitors = x.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    let area = |m: &MonitorInfo| Area {
        left: m.x.into(),
        top: m.y.into(),
        width: m.width.into(),
        height: m.height.into(),
    };
    // The main monitor is the first one here, the others keep their order.
    let mut areas: Vec<_> = monitors.iter().map(|m| (!m.primary, area(m))).collect();
    areas.sort_by_key(|(other, _)| *other);
    Some(areas.into_iter().map(|(_, a)| a).collect())
}

/// The monitor that contains a point, or the nearest one.
fn nearest(monitors: &[Area], (x, y): (i32, i32)) -> Option<Area> {
    let beyond = |v: i32, from: i32, size: i32| i64::from((from - v).max(v - (from + size - 1)).max(0));
    let distance = |a: &Area| beyond(x, a.left, a.width).pow(2) + beyond(y, a.top, a.height).pow(2);
    monitors.iter().copied().min_by_key(distance)
}

fn corner(at: Where, work: Area, (width, height): (i32, i32), edge: i32) -> (i32, i32) {
    let (right, bottom) = (work.left + work.width, work.top + work.height);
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
        Where::Near(x, y) if y < work.top => (x - width / 2, work.top + edge),
        Where::Near(x, _) => (x - width / 2, bottom - height - edge),
    };
    (
        x.min(right - width - edge).max(work.left + edge),
        y.min(bottom - height).max(work.top),
    )
}

fn configure(window: Id, change: ConfigureWindowAux) {
    if let Some((x, _)) = screen() {
        let _ = x.configure_window(window, &change).map(drop);
        let _ = x.flush();
    }
}

/// Gives an X11 window its size, in physical pixels, and its place.
pub fn present(window: Id, at: Where, (width, height): (i32, i32), edge: i32) {
    let size = ConfigureWindowAux::new().width(width as u32).height(height as u32);
    let change = match work_area(at) {
        Some(work) => {
            let (x, y) = corner(at, work, (width, height), edge);
            size.x(x).y(y)
        }
        None => size,
    };
    configure(window, change);
}

pub fn set_height(window: Id, height: i32, edge: i32, keep_bottom: bool) {
    let (Some((x, y)), Some(work)) = (corner_of(window), work_area(Where::Corner)) else {
        return;
    };
    let Some(before) = size_of(window) else { return };
    let height = height.min(work.height - 2 * edge).max(1);
    let y = if keep_bottom { y + before.1 - height } else { y };
    let y = y.min(work.top + work.height - height).max(work.top);
    configure(window, ConfigureWindowAux::new().x(x).y(y).height(height as u32));
}

fn size_of(window: Id) -> Option<(i32, i32)> {
    let (x, _) = screen()?;
    let g = x.get_geometry(window).ok()?.reply().ok()?;
    Some((g.width.into(), g.height.into()))
}

pub fn corner_of(window: Id) -> Option<(i32, i32)> {
    let (x, root) = screen()?;
    let at = x.translate_coordinates(window, *root, 0, 0).ok()?.reply().ok()?;
    Some((at.dst_x.into(), at.dst_y.into()))
}

/// Desktops on Linux put programs in full screen in front of all other windows.
pub fn set_visible(_: Id, _: bool) {}

pub fn move_to(window: Id, (x, y): (i32, i32)) {
    configure(window, ConfigureWindowAux::new().x(x).y(y));
}

fn front() -> Option<Id> {
    let (_, root) = screen()?;
    values(*root, "_NET_ACTIVE_WINDOW")?
        .first()
        .copied()
        .filter(|id| *id != 0)
}

pub fn is_browser_in_front() -> bool {
    let program = || {
        let pid = *values(front()?, "_NET_WM_PID")?.first()?;
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    };
    program().is_some_and(|p| qldm_host::register::browser_of(&p).is_some())
}

/// Whether a window covers the whole screen.
pub fn is_screen_taken() -> bool {
    let taken = || {
        let (x, _) = screen()?;
        let name = b"_NET_WM_STATE_FULLSCREEN";
        let full = intern_atom(x, true, name).ok()?.reply().ok()?.atom;
        Some(full != 0 && values(front()?, "_NET_WM_STATE")?.contains(&full))
    };
    taken().unwrap_or(false)
}

fn looking() -> std::io::Result<std::fs::File> {
    let file = qldm_ipc::data_dir()?.join("window.lock");
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file)
}

/// Whether the main window is the active one. The window holds a lock during this time, because Wayland does not tell.
pub fn is_window_in_front() -> bool {
    let locked = |f: std::fs::File| matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock));
    looking().is_ok_and(locked)
}

pub fn window_is_in_front(yes: bool) {
    static HELD: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if !yes {
        *held = None;
    } else if held.is_none() {
        *held = looking().ok().filter(|f| f.try_lock().is_ok());
    }
}

/// The animation setting of the desktop as it was known at the last call. Asking takes too long for the main thread.
pub fn wants_motion() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    static STILL: AtomicBool = AtomicBool::new(false);
    std::thread::spawn(|| {
        let animations = qldm_host::look::setting("org.gnome.desktop.interface", "enable-animations");
        STILL.store(animations.is_some_and(|a| bool::try_from(a) == Ok(false)), SeqCst);
    });
    !STILL.load(SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_windows_stay_on_their_screen() {
        let work = |left, top, width, height| Area {
            left,
            top,
            width,
            height,
        };
        let screen = work(0, 0, 1920, 1040);
        assert_eq!(corner(Where::Corner, screen, (384, 80), 14), (1522, 946));
        assert_eq!(corner(Where::Front, screen, (520, 540), 14), (700, 200));
        assert_eq!(corner(Where::Near(1800, 1060), screen, (384, 400), 14), (1522, 626));
        let under = work(0, 40, 1920, 1040);
        assert_eq!(corner(Where::Near(1000, 20), under, (384, 400), 14), (808, 54));
        let left = work(-1920, 0, 1920, 1040);
        assert_eq!(corner(Where::Corner, left, (384, 80), 14), (-398, 946));
        assert_eq!(corner(Where::Front, screen, (520, 1200), 14).1, 0);
        assert_eq!(corner(Where::At(5, 6), screen, (212, 56), 14), (5, 6));
        assert_eq!(corner(Where::At(3000, -50), screen, (212, 56), 14), (1708, 0));
        assert_eq!(nearest(&[screen, left], (-300, 20)), Some(left));
        assert_eq!(nearest(&[screen, left], (3000, 20)), Some(screen));
        assert_eq!(nearest(&[], (0, 0)), None);
    }
}
