//! Window positions, and their animation.

use gpui::{App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use qldm_system::drops::{self, Drop};
pub use qldm_system::places::{Where, corner_of, move_to, present, set_height};
pub use qldm_system::taskbar::progress;

pub fn handle(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

pub fn soon(cx: &App, what: impl FnOnce() + 'static) {
    cx.foreground_executor().spawn(async move { what() }).detach();
}

pub fn glide(handle: isize, from: (i32, i32), to: (i32, i32), cx: &App) {
    const LONG: f32 = 0.26;
    let timer = cx.background_executor().clone();
    let began = std::time::Instant::now();
    cx.foreground_executor()
        .spawn(async move {
            loop {
                let part = (began.elapsed().as_secs_f32() / LONG).min(1.0);
                let eased = 1.0 - (1.0 - part).powi(3);
                let at = |a: i32, b: i32| a + ((b - a) as f32 * eased).round() as i32;
                move_to(handle, (at(from.0, to.0), at(from.1, to.1)));
                if part >= 1.0 {
                    return;
                }
                timer.timer(std::time::Duration::from_millis(8)).await;
            }
        })
        .detach();
}
