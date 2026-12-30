//! Position and activation of windows.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, SendInput};
use windows_sys::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST,
    SPI_GETCLIENTAREAANIMATION, SW_HIDE, SW_SHOW, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    Front,
    Corner,
    Near(i32, i32),
    /// The top left corner
    At(i32, i32),
}

/// Whether a small window can be put in the corner of the screen.
pub fn has_corner() -> bool {
    true
}

const EDGE: f32 = 14.0;

fn work_area(at: Where) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain questions; a window that is gone gives the main screen.
    unsafe {
        let monitor = match at {
            Where::Near(x, y) | Where::At(x, y) => MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST),
            _ => MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY),
        };
        GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

/// Position of a window of this size within the work area.
fn corner(at: Where, work: RECT, (width, height): (i32, i32), edge: i32) -> (i32, i32) {
    let (x, y) = match at {
        Where::At(x, y) => {
            return (
                x.min(work.right - width).max(work.left),
                y.min(work.bottom - height).max(work.top),
            );
        }
        Where::Front => (
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) * 2 / 5,
        ),
        Where::Corner => (work.right - width - edge, work.bottom - height - edge),
        Where::Near(x, y) if y < work.top => (x - width / 2, work.top + edge),
        Where::Near(x, _) => (x - width / 2, work.bottom - height - edge),
    };
    (
        x.min(work.right - width - edge).max(work.left + edge),
        y.min(work.bottom - height).max(work.top),
    )
}

pub fn present(handle: isize, at: Where, (width, height): (f32, f32), take_keys: bool) {
    let window = handle as HWND;
    let work = work_area(at);
    // SAFETY: calls with a window of this process; the structures live as long as the calls.
    unsafe {
        let round = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const round).cast(),
            size_of_val(&round) as u32,
        );
        let only_move = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
        SetWindowPos(window, null_mut(), work.left, work.top, 0, 0, only_move);
        let (size, edge) = scaled(window, (width, height));
        let ((x, y), out) = (corner(at, work, size, edge), frame(window));
        let whole = (size.0 + out.left + out.right, size.1 + out.top + out.bottom);
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        SetWindowPos(window, null_mut(), x - out.left, y - out.top, whole.0, whole.1, flags);
        ShowWindow(window, if take_keys { SW_SHOW } else { SW_SHOWNA });
        if take_keys {
            let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, stay);
            if matches!(at, Where::Front) {
                SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, stay);
            }
        }
    }
    if take_keys {
        to_front(handle);
    }
}

fn frame(window: HWND) -> RECT {
    let (mut outer, mut inner, mut at) = (RECT::default(), RECT::default(), POINT::default());
    // SAFETY: the structures live as long as the calls.
    unsafe {
        if GetWindowRect(window, &mut outer) == 0 || GetClientRect(window, &mut inner) == 0 {
            return RECT::default();
        }
        ClientToScreen(window, &mut at);
    }
    RECT {
        left: at.x - outer.left,
        top: at.y - outer.top,
        right: outer.right - at.x - inner.right,
        bottom: outer.bottom - at.y - inner.bottom,
    }
}

fn scaled(window: HWND, (width, height): (f32, f32)) -> ((i32, i32), i32) {
    // SAFETY: a plain question.
    let scale = unsafe { GetDpiForWindow(window) }.max(96) as f32 / 96.0;
    let physical = |v: f32| (v * scale).round() as i32;
    ((physical(width), physical(height)), physical(EDGE))
}

/// Windows only lets a program with recent input activate its window, so an empty mouse input is sent first.
pub fn to_front(handle: isize) {
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT::default(),
        },
    };
    // SAFETY: the input lives as long as the call.
    unsafe {
        if GetForegroundWindow() != handle as HWND {
            SendInput(1, &nothing, size_of::<INPUT>() as i32);
            SetForegroundWindow(handle as HWND);
        }
    }
}

pub fn set_height(handle: isize, height: f32, keep_bottom: bool) {
    let window = handle as HWND;
    let Some(r) = rect(handle) else { return };
    let work = {
        // SAFETY: a plain question.
        let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure lives as long as the call.
        unsafe { GetMonitorInfoW(monitor, &mut info) };
        info.rcWork
    };
    let (((_, high), edge), out) = (scaled(window, (0.0, height)), frame(window));
    let high = high.min(work.bottom - work.top - 2 * edge) + out.top + out.bottom;
    let top = if keep_bottom { r.bottom - high } else { r.top };
    let top = top.min(work.bottom + out.bottom - high).max(work.top - out.top);
    let flags = SWP_NOACTIVATE | SWP_NOZORDER;
    // SAFETY: a window of this process.
    unsafe { SetWindowPos(window, null_mut(), r.left, top, r.right - r.left, high, flags) };
}

fn rect(handle: isize) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: the structure lives as long as the call.
    (unsafe { GetWindowRect(handle as HWND, &mut r) } != 0).then_some(r)
}

pub fn corner_of(handle: isize) -> Option<(i32, i32)> {
    rect(handle).map(|r| (r.left, r.top))
}

/// Hides a window for a while, without closing it.
pub fn set_visible(handle: isize, visible: bool) {
    // SAFETY: a window of this process.
    unsafe { ShowWindow(handle as HWND, if visible { SW_SHOWNA } else { SW_HIDE }) };
}

pub fn move_to(handle: isize, (x, y): (i32, i32)) {
    let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
    // SAFETY: a window of this process.
    unsafe { SetWindowPos(handle as HWND, null_mut(), x, y, 0, 0, flags) };
}

fn program_in_front() -> Option<String> {
    let (mut process, mut name, mut length) = (0, [0u16; 1024], 1024);
    // SAFETY: the numbers and the text live as long as the calls; the handle is checked and closed.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return None;
        }
        let known = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        if known == 0 {
            return None;
        }
    }
    let path = String::from_utf16_lossy(&name[..length as usize]).to_lowercase();
    path.rsplit('\\').next().map(str::to_owned)
}

pub fn is_window_in_front() -> bool {
    program_in_front().is_some_and(|p| p == "qldm-window.exe")
}

pub fn is_browser_in_front() -> bool {
    let browsers = ["chrome.exe", "msedge.exe", "brave.exe", "firefox.exe", "chromium.exe"];
    program_in_front().is_some_and(|p| browsers.contains(&p.as_str()))
}

pub fn is_screen_taken() -> bool {
    let mut state = 0;
    // SAFETY: the number lives as long as the call.
    let asked = unsafe { SHQueryUserNotificationState(&mut state) };
    asked == 0 && [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&state)
}

pub fn wants_motion() -> bool {
    let mut on: i32 = 1;
    // SAFETY: the question writes one BOOL, which lives as long as the call.
    let asked = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    asked == 0 || on != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_windows_stay_on_their_screen() {
        let work = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let screen = work(0, 0, 1920, 1040);
        assert_eq!(corner(Where::Corner, screen, (384, 80), 14), (1522, 946));
        assert_eq!(corner(Where::Front, screen, (520, 540), 14), (700, 200));
        assert_eq!(corner(Where::Near(1800, 1060), screen, (384, 400), 14), (1522, 626));
        let under = work(0, 40, 1920, 1080);
        assert_eq!(corner(Where::Near(1000, 20), under, (384, 400), 14), (808, 54));
        let left = work(-1920, 0, 0, 1040);
        assert_eq!(corner(Where::Corner, left, (384, 80), 14), (-398, 946));
        assert_eq!(corner(Where::Near(-1915, 1060), left, (384, 400), 14).0, -1906);
        assert_eq!(corner(Where::Front, screen, (520, 1200), 14).1, 0);
    }
}
