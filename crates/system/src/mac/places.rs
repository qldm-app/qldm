//! Position of windows, and what is in front. Lengths are in points, counted from the top left corner of the main
//! screen; macOS itself counts from the bottom.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSScreen, NSView, NSWindow, NSWindowButton, NSWorkspace};
use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CGRect};
use objc2_core_graphics::{
    CGDisplayBounds, CGMainDisplayID, CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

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

pub fn has_corner() -> bool {
    true
}

/// The window of a view.
fn window(view: isize) -> Option<Retained<NSWindow>> {
    // SAFETY: the pointer comes from a window of this process that is still open.
    unsafe { (view as *const NSView).as_ref() }?.window()
}

/// Height of the main screen, which is the origin of all positions.
fn origin() -> Option<f64> {
    let screens = NSScreen::screens(MainThreadMarker::new()?);
    Some(screens.firstObject()?.frame().size.height)
}

fn area(r: NSRect, origin: f64) -> Area {
    Area {
        left: r.origin.x.round() as i32,
        top: (origin - r.origin.y - r.size.height).round() as i32,
        width: r.size.width.round() as i32,
        height: r.size.height.round() as i32,
    }
}

/// The part of a screen that the menu bar and the Dock leave free: of the screen in use, or the one nearest to a point.
fn work_area(at: Where) -> Option<Area> {
    let main = MainThreadMarker::new()?;
    let origin = origin()?;
    let point = match at {
        Where::At(x, y) | Where::Near(x, y) => Some((x, y)),
        _ => None,
    };
    if let Some(point) = point {
        let screens = NSScreen::screens(main);
        let all: Vec<_> = screens
            .iter()
            .map(|s| (area(s.frame(), origin), area(s.visibleFrame(), origin)))
            .collect();
        return nearest(&all, point);
    }
    Some(area(NSScreen::mainScreen(main)?.visibleFrame(), origin))
}

/// The free part of the screen that contains a point, or of the nearest one.
fn nearest(screens: &[(Area, Area)], (x, y): (i32, i32)) -> Option<Area> {
    let beyond = |v: i32, from: i32, size: i32| i64::from((from - v).max(v - (from + size - 1)).max(0));
    let distance = |a: &Area| beyond(x, a.left, a.width).pow(2) + beyond(y, a.top, a.height).pow(2);
    let found = screens.iter().min_by_key(|(whole, _)| distance(whole));
    found.map(|(_, free)| *free)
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
        // The menu bar is at the top.
        Where::Near(x, y) if y < work.top + work.height / 2 => (x - width / 2, work.top + edge / 2),
        Where::Near(x, _) => (x - width / 2, bottom - height - edge),
    };
    (
        x.min(right - width - edge).max(work.left + edge),
        y.min(bottom - height).max(work.top),
    )
}

fn put(window: &NSWindow, (x, y): (i32, i32), (width, height): (f64, f64)) {
    let Some(origin) = origin() else { return };
    let at = NSPoint::new(x.into(), origin - f64::from(y) - height);
    window.setFrame_display(NSRect::new(at, NSSize::new(width, height)), true);
}

/// Gives a window its size and its place, and shows it.
pub fn present(view: isize, at: Where, (width, height): (f32, f32), take_keys: bool) {
    let Some(window) = window(view) else { return };
    for button in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = window.standardWindowButton(button) {
            button.setHidden(true);
        }
    }
    let size = (width.round() as i32, height.round() as i32);
    if let Some(work) = work_area(at) {
        put(
            &window,
            corner(at, work, size, EDGE as i32),
            (size.0.into(), size.1.into()),
        );
    }
    if take_keys {
        to_front();
        window.makeKeyAndOrderFront(None);
    } else {
        window.orderFrontRegardless();
    }
}

fn to_front() {
    if let Some(main) = MainThreadMarker::new() {
        let app = objc2_app_kit::NSApplication::sharedApplication(main);
        #[expect(
            deprecated,
            reason = "its successor does not bring a program to the front that was not asked to"
        )]
        app.activateIgnoringOtherApps(true);
    }
}

pub fn set_height(view: isize, height: f32, keep_bottom: bool) {
    let Some(window) = window(view) else { return };
    let (Some(origin), Some((x, y))) = (origin(), corner_of(view)) else {
        return;
    };
    let main = MainThreadMarker::new();
    let screen = window.screen().or_else(|| NSScreen::mainScreen(main?));
    let Some(work) = screen.map(|s| area(s.visibleFrame(), origin)) else {
        return;
    };
    let before = window.frame().size;
    let height = (height.round() as i32).min(work.height - 2 * EDGE as i32).max(1);
    let y = if keep_bottom {
        y + before.height.round() as i32 - height
    } else {
        y
    };
    let y = y.min(work.top + work.height - height).max(work.top);
    put(&window, (x, y), (before.width, height.into()));
}

pub fn corner_of(view: isize) -> Option<(i32, i32)> {
    let at = area(window(view)?.frame(), origin()?);
    Some((at.left, at.top))
}

/// Hides a window for a while, without closing it.
pub fn set_visible(view: isize, visible: bool) {
    match window(view) {
        Some(window) if visible => window.orderFrontRegardless(),
        Some(window) => window.orderOut(None),
        None => {}
    }
}

pub fn move_to(view: isize, at: (i32, i32)) {
    if let Some(window) = window(view) {
        let size = window.frame().size;
        put(&window, at, (size.width, size.height));
    }
}

/// Position of the mouse pointer
pub fn pointer() -> (i32, i32) {
    let at = objc2_app_kit::NSEvent::mouseLocation();
    (
        at.x.round() as i32,
        (origin().unwrap_or_default() - at.y).round() as i32,
    )
}

pub fn is_browser_in_front() -> bool {
    let program = NSWorkspace::sharedWorkspace().frontmostApplication();
    let path = program.and_then(|p| p.executableURL()?.path());
    path.is_some_and(|p| qldm_host::register::browser_of(p.to_string().as_ref()).is_some())
}

/// Whether the program in front covers the whole screen. The menu bar is then not shown either.
pub fn is_screen_taken() -> bool {
    /// The level of the menu bar
    const MENU: i64 = 24;
    let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return false;
    };
    let front = i64::from(front.processIdentifier());
    let which = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(windows) = CGWindowListCopyWindowInfo(which, 0) else {
        return false;
    };
    let screen = CGDisplayBounds(CGMainDisplayID());
    // SAFETY: the system documents a list of dictionaries with these types.
    let windows = unsafe { windows.cast_unchecked::<CFDictionary<CFString, objc2_core_foundation::CFType>>() };
    let mut covers = false;
    for window in windows.iter() {
        // SAFETY: constants of the system.
        let (level, owner, bounds) = unsafe { (kCGWindowLayer, kCGWindowOwnerPID, kCGWindowBounds) };
        let number = |key| window.get(key).and_then(|v| v.downcast_ref::<CFNumber>()?.as_i64());
        match number(level) {
            Some(MENU) => return false,
            Some(0) if number(owner) == Some(front) => {
                let mut at = CGRect::default();
                let bounds = window.get(bounds);
                let bounds = bounds.as_ref().and_then(|b| b.downcast_ref::<CFDictionary>());
                // SAFETY: the rectangle lives as long as the call.
                let known = unsafe { CGRectMakeWithDictionaryRepresentation(bounds, &mut at) };
                // The notch of some screens is left out.
                covers |= known && at.size.width >= screen.size.width && at.size.height >= screen.size.height * 0.9;
            }
            _ => {}
        }
    }
    covers
}

fn looking() -> std::io::Result<std::fs::File> {
    let file = qldm_ipc::data_dir()?.join("window.lock");
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file)
}

/// Whether the main window is the active one. The window holds a lock during this time, because the tray icon and the
/// window are the same application for macOS.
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

pub fn wants_motion() -> bool {
    !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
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
        let screen = work(0, 30, 1440, 800);
        assert_eq!(corner(Where::Corner, screen, (384, 80), 14), (1042, 736));
        assert_eq!(corner(Where::Front, screen, (520, 540), 14), (460, 134));
        assert_eq!(corner(Where::Near(1400, 12), screen, (384, 400), 14), (1042, 37));
        assert_eq!(corner(Where::At(3000, -50), screen, (212, 56), 14), (1228, 30));
        let left = work(-1920, 0, 1920, 1080);
        assert_eq!(nearest(&[(screen, screen), (left, left)], (-300, 20)), Some(left));
        assert_eq!(nearest(&[(screen, screen), (left, left)], (3000, 20)), Some(screen));
        let turned = area(NSRect::new(NSPoint::new(10., 20.), NSSize::new(100., 50.)), 900.);
        assert_eq!(turned, work(10, 830, 100, 50));
    }
}
