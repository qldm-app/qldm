//! Window positions, and their animation.

use gpui::{AnyWindowHandle, App, AppContext, AsyncApp, Window, px, size};
use qldm_system::places;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(windows)]
pub use qldm_system::drops::{self, Drop};
pub use qldm_system::places::Where;

/// A window whose size follows its content.
#[derive(Clone, Copy)]
pub struct Pane {
    window: AnyWindowHandle,
    /// The number of the window in the system. On Wayland there is none, and the desktop places the window.
    handle: Option<isize>,
    #[cfg(target_os = "linux")]
    scale: f32,
}

impl Pane {
    pub fn of(window: &Window) -> Pane {
        Pane {
            window: Window::window_handle(window),
            handle: handle(window),
            #[cfg(target_os = "linux")]
            scale: window.scale_factor(),
        }
    }

    #[cfg(target_os = "linux")]
    fn physical(&self, length: f32) -> i32 {
        (length * self.scale).round() as i32
    }

    /// Width of the shadow and of the border, which are parts of the window on Linux.
    #[cfg(target_os = "linux")]
    fn frame(&self, cx: &mut AsyncApp) -> (f32, f32) {
        let frame = |_, window: &mut Window, cx: &mut App| match window.window_decorations() {
            _ if is_held(window, cx) => (0., 0.),
            gpui::Decorations::Client { .. } => (gpui_component::window_paddings(window).left.into(), 1.),
            gpui::Decorations::Server => (0., 0.),
        };
        cx.update_window(self.window, frame).unwrap_or_default()
    }

    #[cfg(not(target_os = "linux"))]
    fn frame(&self, _: &mut AsyncApp) -> (f32, f32) {
        (0., 0.)
    }

    /// On Wayland. A desktop that has not shown the window yet can still set another size, so this is tried repeatedly.
    fn resize(&self, (width, height): (f32, f32), cx: &mut AsyncApp) {
        thread_local! {
            static WANTED: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, (f32, f32)>> = Default::default();
        }
        let (pane, id) = (*self, self.window.window_id());
        WANTED.with_borrow_mut(|w| w.insert(id, (width, height)));
        cx.spawn(async move |cx| {
            for _ in 0..8 {
                if WANTED.with_borrow(|w| w.get(&id) != Some(&(width, height))) {
                    return;
                }
                let (shadow, border) = pane.frame(cx);
                let more = 2. * (shadow + border);
                let all = size(px(width + more), px(height + more));
                let resized = cx.update_window(pane.window, |_, window, _| {
                    let fits = (window.viewport_size().height - all.height).abs() < px(1.);
                    if !fits {
                        window.resize(all);
                    }
                    fits
                });
                if resized.unwrap_or(true) {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
            }
        })
        .detach();
    }

    /// Shows the window with this size at its place.
    pub fn present(self, at: Where, size: (f32, f32), take_keys: bool, cx: &mut AsyncApp) {
        let Some(handle) = self.handle else {
            return self.resize(size, cx);
        };
        #[cfg(not(target_os = "linux"))]
        places::present(handle, at, size, take_keys);
        #[cfg(target_os = "linux")]
        {
            let (shadow, border) = self.frame(cx);
            let whole = |length: f32| self.physical(length + 2. * (shadow + border));
            let edge = self.physical(places::EDGE - shadow);
            places::present(handle as u32, at, (whole(size.0), whole(size.1)), edge);
            if take_keys {
                let _ = cx.update_window(self.window, |_, window, _| window.activate_window());
            }
        }
    }

    pub fn set_height(self, width: f32, height: f32, keep_bottom: bool, cx: &mut AsyncApp) {
        let Some(handle) = self.handle else {
            return self.resize((width, height), cx);
        };
        #[cfg(not(target_os = "linux"))]
        places::set_height(handle, height, keep_bottom);
        #[cfg(target_os = "linux")]
        {
            let (shadow, border) = self.frame(cx);
            let whole = self.physical(height + 2. * (shadow + border));
            let edge = self.physical(places::EDGE - shadow);
            places::set_height(handle as u32, whole, edge, keep_bottom);
        }
    }

    pub fn corner(&self) -> Option<(i32, i32)> {
        places::corner_of(self.handle? as _)
    }

    pub fn set_visible(&self, visible: bool) {
        if let Some(handle) = self.handle {
            places::set_visible(handle as _, visible);
        }
    }

    fn move_to(&self, at: (i32, i32)) {
        if let Some(handle) = self.handle {
            places::move_to(handle as _, at);
        }
    }
}

/// The Wayland window that the desktop holds in the corner. It has neither a shadow nor a border.
struct Held(AnyWindowHandle);

impl gpui::Global for Held {}

pub fn hold(window: &Window, cx: &mut App) {
    let held = Held(Window::window_handle(window));
    cx.set_global(held);
}

pub fn is_held(window: &Window, cx: &App) -> bool {
    let handle = Window::window_handle(window);
    cx.try_global::<Held>().is_some_and(|h| h.0 == handle)
}

/// The kind of a small window in the corner of the screen.
pub fn in_corner() -> gpui::WindowKind {
    #[cfg(target_os = "linux")]
    if places::is_wayland() {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let edge = px(places::EDGE);
        return gpui::WindowKind::LayerShell(LayerShellOptions {
            namespace: "qldm".into(),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::RIGHT,
            margin: Some((px(0.), edge, edge, px(0.))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        });
    }
    gpui::WindowKind::PopUp
}

pub fn handle(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr() as isize),
        RawWindowHandle::Xcb(h) => Some(h.window.get() as isize),
        RawWindowHandle::Xlib(h) => Some(h.window as isize),
        _ => None,
    }
}

/// Shows the progress on the icon of the window in the taskbar or dock.
pub fn progress(window: &Window, percent: Option<u64>, cx: &App) {
    #[cfg(windows)]
    if let Some(handle) = handle(window) {
        soon(cx, move |_| qldm_system::taskbar::progress(handle, percent));
    }
    #[cfg(unix)]
    {
        let _ = (window, cx);
        qldm_system::taskbar::progress(percent);
    }
}

/// Whether the application has an icon in the Dock and a menu bar. Small windows alone do without.
#[cfg(target_os = "macos")]
pub fn show_in_dock(yes: bool, cx: &mut App) {
    cx.set_activation_policy(match yes {
        true => gpui::ActivationPolicy::Regular,
        false => gpui::ActivationPolicy::Accessory,
    });
}

pub fn soon(cx: &App, what: impl FnOnce(&mut AsyncApp) + 'static) {
    let mut app = cx.to_async();
    cx.foreground_executor().spawn(async move { what(&mut app) }).detach();
}

pub fn glide(pane: Pane, from: (i32, i32), to: (i32, i32), cx: &App) {
    const LONG: f32 = 0.26;
    let timer = cx.background_executor().clone();
    let began = std::time::Instant::now();
    cx.foreground_executor()
        .spawn(async move {
            loop {
                let part = (began.elapsed().as_secs_f32() / LONG).min(1.0);
                let eased = 1.0 - (1.0 - part).powi(3);
                let at = |a: i32, b: i32| a + ((b - a) as f32 * eased).round() as i32;
                pane.move_to((at(from.0, to.0), at(from.1, to.1)));
                if part >= 1.0 {
                    return;
                }
                timer.timer(std::time::Duration::from_millis(8)).await;
            }
        })
        .detach();
}
