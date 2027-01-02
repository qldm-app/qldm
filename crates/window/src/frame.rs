//! Frame of the main window: title bar, navigation, menus and dialogs.

use qldm_language::t;
use std::sync::{Arc, LazyLock};

#[cfg(windows)]
use futures_util::StreamExt;
use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, DismissEvent, Entity, FocusHandle, Hsla, Image, ImageFormat,
    IntoElement, MouseButton, Pixels, Point, Render, Role, Subscription, Window, WindowButton, WindowControlArea,
    anchored, deferred, div, img, prelude::*, px,
};
use gpui_component::FocusTrapElement;
use gpui_component::menu::PopupMenu;
use qldm_ipc::torrent::Sharing;
use qldm_ipc::{Download, Partner, ReleaseStep, Request, State as Doing, Which};

use crate::acts::{Act, Wish, can_pause, offered, sharing, unshared};
use crate::details::{CONTENT_ROUND, Details, WIDE};
use crate::dialogs;
use crate::feeds::Feeds;
use crate::keys;
use crate::kit::{self, Button, entry, icon, picture, still};
use crate::library::Library;
use crate::look::{self, BAR, CONTROL, Look, RAIL, Type, look};
use crate::now::NowPage;
use crate::omni::{Left, Omni, pasted};
use crate::places;
use crate::plans::{self, Queues, Schedule};
use crate::settings::{Section, SettingsPage};
use crate::side::Side as _;
use crate::stats::Statistics;
use crate::store::{Measured, Page, Store};
use crate::text;

pub struct Frame {
    store: Entity<Store>,
    omni: Entity<Omni>,
    now: Entity<NowPage>,
    library: Entity<Library>,
    settings: Entity<SettingsPage>,
    queues: Entity<Queues>,
    schedule: Entity<Schedule>,
    feeds: Entity<Feeds>,
    statistics: Entity<Statistics>,
    details: Entity<Details>,
    menu: Option<Menu>,
    dialog: Option<(AnyView, Subscription)>,
    dialog_scroll: gpui::ScrollHandle,
    asked: FocusHandle,
    focus: FocusHandle,
    page: Page,
    #[cfg(windows)]
    over: bool,
    progress: Option<u64>,
    _news: [Subscription; 5],
}

const NOTICED: std::time::Duration = std::time::Duration::from_millis(500);

/// The devices that can be invited to a cooperative download
fn devices(
    mut menu: PopupMenu,
    store: &Entity<Store>,
    id: i64,
    all: &[Partner],
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let invite = |partners: Vec<i64>| {
        let store = store.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            store.update(cx, |s, cx| s.invite(id, partners.clone(), cx));
        }
    };
    let free: Vec<i64> = all.iter().filter(|p| !p.helps.contains(&id)).map(|p| p.id).collect();
    for p in all {
        let (name, helps) = (text::shown(&p.name), p.helps.contains(&id));
        let name = match p.online || helps {
            true => name,
            false => text::list([name.as_str(), t!("Not connected")]),
        };
        let item = entry(name, None, cx).checked(helps).disabled(!free.contains(&p.id));
        menu = menu.item(item.on_click(invite(vec![p.id])));
    }
    if free.len() > 1 {
        menu = menu.item(entry(t!("All devices"), None, cx).on_click(invite(free)));
    }
    let store = store.clone();
    let add = entry(t!("Add new device…"), Some("add"), cx);
    menu.separator().item(add.on_click(move |_, _, cx| {
        store.update(cx, |s, cx| s.act(Act::Cooperate, vec![id], cx));
    }))
}

struct Menu {
    at: Point<Pixels>,
    ids: Vec<i64>,
    offers: Vec<Vec<Act>>,
    partners: Vec<Partner>,
    view: Entity<PopupMenu>,
    _gone: Subscription,
}

impl Frame {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changed = cx.observe_in(&store, window, |frame: &mut Frame, store, window, cx| {
            let page = store.read(cx).page;
            if page != frame.page {
                frame.page = page;
                window.focus(&frame.home(cx), cx);
            }
            if let Some(menu) = &frame.menu
                && (offered(&store.read(cx).state, &menu.ids) != menu.offers
                    || store.read(cx).partners != menu.partners)
            {
                let (at, ids) = (menu.at, menu.ids.clone());
                frame.menu = None;
                window.focus(&frame.home(cx), cx);
                frame.open_menu(at, ids, true, window, cx);
            }
            cx.notify();
        });
        let wished = cx.subscribe_in(
            &store,
            window,
            |frame: &mut Frame, _, wish: &Wish, window, cx| match wish {
                Wish::Menu(at, ids) => frame.open_menu(*at, ids.clone(), false, window, cx),
                Wish::Main | Wish::Details(_) | Wish::Archive(_) => {}
                Wish::Ask(Act::Decide, _) if frame.dialog.is_some() => {}
                wish => frame.open_dialog(wish, window, cx),
            },
        );
        let omni = cx.new(|cx| Omni::new(store.clone(), window, cx));
        let left = cx.subscribe_in(&omni, window, |frame: &mut Frame, _, _: &Left, window, cx| {
            window.focus(&frame.home(cx), cx);
        });
        let measured = cx.subscribe_in(&store, window, |frame: &mut Frame, store, _: &Measured, window, cx| {
            let progress = store.read(cx).state.progress();
            if frame.progress != progress {
                frame.progress = progress;
                places::progress(window, progress, cx);
            }
        });
        let looked = cx.observe_window_activation(window, |frame, window, cx| {
            #[cfg(unix)]
            qldm_system::places::window_is_in_front(window.is_window_active());
            if window.is_window_active() {
                frame.store.update(cx, |s, cx| {
                    s.look_for_files(cx);
                    s.settle_motion(cx);
                });
                look::choose(&frame.store.read(cx).prefs.clone(), window.appearance(), cx);
            }
        });
        let frame = Frame {
            omni,
            now: cx.new(|cx| NowPage::new(store.clone(), window, cx)),
            library: cx.new(|cx| Library::new(store.clone(), cx)),
            settings: cx.new(|cx| SettingsPage::new(store.clone(), window, cx)),
            queues: cx.new(|cx| Queues::new(store.clone(), cx)),
            schedule: cx.new(|cx| Schedule::new(store.clone(), cx)),
            feeds: cx.new(|cx| Feeds::new(store.clone(), cx)),
            statistics: cx.new(|cx| Statistics::new(store.clone(), cx)),
            details: cx.new(|cx| Details::new(store.clone(), cx)),
            menu: None,
            dialog: None,
            dialog_scroll: gpui::ScrollHandle::new(),
            asked: cx.focus_handle(),
            focus: cx.focus_handle(),
            page: store.read(cx).page,
            #[cfg(windows)]
            over: false,
            progress: None,
            store,
            _news: [changed, wished, left, measured, looked],
        };
        #[cfg(windows)]
        take_drops(window, cx, Frame::dropped);
        window.focus(&frame.home(cx), cx);
        if !frame.store.read(cx).prefs.welcomed {
            cx.defer_in(window, |frame, window, cx| {
                frame.open_dialog(&Wish::Welcome, window, cx)
            });
        } else if frame.store.read(cx).prefs.offer_browsers {
            let system = frame.store.read(cx).system.clone();
            let found = cx.background_spawn(async move { system.browsers() });
            cx.spawn_in(window, async move |frame, cx| {
                let found = found.await.unwrap_or_default();
                if crate::connect::is_needed(&found) {
                    let _ = frame.update_in(cx, |frame, window, cx| {
                        if frame.dialog.is_none() {
                            frame.open_dialog(&Wish::Connect, window, cx);
                        }
                    });
                }
            })
            .detach();
        }
        frame
    }

    fn home(&self, cx: &App) -> FocusHandle {
        match self.page {
            Page::Now => self.now.read(cx).focus(cx),
            Page::Library => self.library.read(cx).focus.clone(),
            _ => self.focus.clone(),
        }
    }

    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        ids: Vec<i64>,
        changed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let groups = offered(&self.store.read(cx).state, &ids);
        if groups.is_empty() {
            return;
        }
        let store = self.store.clone();
        let (chosen, offers) = (ids.clone(), groups.clone());
        let ready = std::time::Instant::now() + if changed { NOTICED } else { Default::default() };
        let to_queue = {
            let store = self.store.read(cx);
            let open = |id: &i64| {
                store
                    .state
                    .downloads
                    .get(id)
                    .is_some_and(|d| d.state != qldm_ipc::State::Done)
            };
            let choices = plans::queue_choices(store, &ids);
            (choices.len() > 1 && ids.iter().all(open)).then_some(choices)
        };
        let assign = plans::assign(&self.store, ids.clone());
        let partners = self.store.read(cx).partners.clone();
        let invited = {
            let s = self.store.read(cx);
            let can_share = |id: &i64| s.state.downloads.get(id).is_some_and(|d| unshared(d).is_none());
            (s.state.settings.remote && ids.iter().all(can_share)).then(|| partners.clone())
        };
        let invited = invited.unwrap_or_default();
        self.store.update(cx, |s, cx| s.fetch_partners(cx));
        let view = PopupMenu::build(window, cx, move |mut menu, window, cx| {
            menu = menu.min_w(px(226.));
            for (i, group) in groups.into_iter().enumerate() {
                if i > 0 {
                    menu = menu.separator();
                }
                for act in group {
                    let (store, ids) = (store.clone(), ids.clone());
                    if act == Act::Cooperate && !invited.is_empty() {
                        let all = invited.clone();
                        menu = menu.submenu_with_icon(
                            Some(picture(act.icon(), cx)),
                            t!("Cooperative download"),
                            window,
                            cx,
                            move |menu, _, cx| devices(menu, &store, ids[0], &all, cx),
                        );
                        continue;
                    }
                    let item = entry(act.label(), Some(act.icon()), cx);
                    let item = if act == Act::Delete { item.danger() } else { item };
                    menu = menu.item(item.on_click(move |_, window, cx| {
                        if std::time::Instant::now() >= ready {
                            return store.update(cx, |s, cx| s.act(act, ids.clone(), cx));
                        }
                        let (store, ids) = (store.clone(), ids.clone());
                        window.defer(cx, move |_, cx| store.update(cx, |_, cx| cx.emit(Wish::Menu(at, ids))));
                    }));
                }
            }
            if let Some(choices) = to_queue {
                let assign = assign.clone();
                menu = menu
                    .separator()
                    .submenu(t!("Move to queue"), window, cx, move |mut menu, _, cx| {
                        for (queue, name, here) in choices.clone() {
                            let assign = assign.clone();
                            let item = entry(name, None, cx).checked(here);
                            menu = menu.item(item.on_click(move |_, _, cx| assign(queue, cx)));
                        }
                        menu
                    });
            }
            menu
        });
        let gone = cx.subscribe_in(&view, window, |frame, _, _: &DismissEvent, window, cx| {
            frame.menu = None;
            if frame.dialog.is_none() {
                window.focus(&frame.home(cx), cx);
            }
            cx.notify();
        });
        window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
        self.menu = Some(Menu {
            at,
            ids: chosen,
            offers,
            partners,
            view,
            _gone: gone,
        });
        cx.notify();
    }

    fn open_dialog(&mut self, wish: &Wish, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.dialog = dialogs::open(wish, store, window, cx).map(|(view, gone)| {
            let close = cx.entity().downgrade();
            let gone = gone(
                window,
                cx,
                std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                    let _ = close.update(cx, |frame, cx| frame.close_dialog(window, cx));
                }),
            );
            (view, gone)
        });
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        window.focus(&self.home(cx), cx);
        cx.notify();
    }

    pub fn receive(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.omni.update(cx, |o, cx| {
            if text.is_empty() {
                o.focus(window, cx)
            } else {
                o.fill(text, window, cx)
            }
        });
    }

    fn receive_torrents(&mut self, files: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            files.into_iter().for_each(|f| crate::omni::read_torrent(s, f, cx));
        });
    }

    #[cfg(windows)]
    fn dropped(&mut self, dropped: places::Drop, window: &mut Window, cx: &mut Context<Self>) {
        use places::Drop;
        match dropped {
            Drop::Over(over) => self.over = over && self.dialog.is_none(),
            Drop::Text(text) if self.dialog.is_none() && !text.trim().is_empty() => {
                window.activate_window();
                self.receive(&text, window, cx);
            }
            Drop::Torrents(files) if self.dialog.is_none() => {
                window.activate_window();
                self.receive_torrents(files, cx);
            }
            Drop::Text(_) | Drop::Torrents(_) => {}
        }
    }

    /// Files that were dropped on Linux, where links from browsers cannot be dropped.
    #[cfg(unix)]
    fn receive_files(&mut self, files: &gpui::ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let is_torrent = |f: &&std::path::PathBuf| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
        let torrents = files.paths().iter().filter(is_torrent).cloned().collect();
        window.activate_window();
        self.receive_torrents(torrents, cx);
        cx.notify();
    }

    fn chosen(&self, cx: &App) -> Vec<i64> {
        self.store.read(cx).chosen.iter().copied().collect()
    }

    fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        let ids = self.chosen(cx);
        let offered = offered(&self.store.read(cx).state, &ids).concat().contains(&act);
        if offered {
            self.store.update(cx, |s, cx| s.act(act, ids, cx));
        }
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let on_ground = if l.dark && !l.glass { l.up2 } else { l.up };
        let button = |page: Page, name: &'static str, picture: &'static str| {
            let on = self.page == page;
            let store = self.store.clone();
            let ink = if on || l.glass { l.ink } else { l.dim };
            // Long words, as in German, would break anywhere.
            let longest = name
                .split(' ')
                .map(|word| word.chars().filter(|c| *c < '\u{530}').count())
                .max();
            let size = (129. / longest.unwrap_or_default().max(1) as f32).clamp(8.5, 12.);
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(on)
                .focusable()
                .tab_index(0)
                .w(px(74.))
                .h(px(52.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(l.round(10.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .text_size(px(size))
                .text_center()
                .line_height(px(16.))
                .text_color(ink)
                .map(|d| {
                    if on {
                        d.bg(on_ground).rim(&l).strong()
                    } else {
                        d.hover(|s| s.bg(on_ground.opacity(0.5)))
                    }
                })
                .focus_visible(|s| s.border_color(l.ink))
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.go(page, cx)))
                .child(icon(picture, 20., ink))
                .child(name)
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .w(RAIL)
            .pt(px(8.))
            .pb(px(14.))
            .child(button(Page::Now, t!("Downloads"), "download"))
            .child(button(Page::Library, t!("Completed"), "ok"))
            .child(button(Page::Queues, t!("Queues"), "queue"))
            .child(button(Page::Schedule, t!("Schedule"), "clock"))
            .child(button(Page::Feeds, t!("Feeds"), "feed"))
            .child(button(Page::Statistics, t!("Statistics"), "chart"))
            .child(div().flex_1())
            .child(button(Page::Settings, t!("Settings"), "settings"))
    }

    /// The buttons for all downloads.
    fn all(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let state = &self.store.read(cx).state;
        let resumes = |d: &Download| sharing(d) == Some(Sharing::Paused) || (d.state == Doing::Paused && !d.asks);
        let some = |f: &dyn Fn(&Download) -> bool| state.downloads.values().any(f);
        let (resume, pause) = (some(&resumes), some(&can_pause));
        let room = window.viewport_size().width >= px(1120.) && state.release.newer.is_none();
        let button = |id: &'static str, icon: &'static str, label: &'static str, on: bool, request: Request| {
            let store = self.store.clone();
            let button = match room {
                true => Button::new(id, label).icon(icon).wide(12.),
                false => Button::icon_only(id, icon, label),
            };
            button
                .disabled(!on)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.tell(request.clone(), cx)))
        };
        div()
            .row()
            .flex_none()
            .occlude()
            .gap(px(6.))
            .child(button(
                "resume-all",
                "play",
                t!("Resume all"),
                resume,
                Request::Resume(Which::All),
            ))
            .child(button(
                "pause-all",
                "pause",
                t!("Pause all"),
                pause,
                Request::Pause(Which::All),
            ))
    }

    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let omni = self.omni.clone();
        let all = self.all(window, cx);
        static MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
            let png = include_bytes!("../../desktop/assets/icon.png");
            Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()))
        });
        let mark = img(MARK.clone()).flex_none().size(px(28.));
        // The buttons of macOS are always on the left. That is the end of the bar in languages written from the right.
        let lights = cfg!(target_os = "macos").then(qldm_language::is_rtl);
        div()
            .id("bar")
            .row()
            .flex_none()
            .items_center()
            .h(BAR)
            .w_full()
            .ps(px(if lights == Some(false) { 88. } else { 28. }))
            .map(kit::drags)
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .row()
                    .justify_center()
                    .items_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .child(div().flex_1().max_w(px(560.)).min_w_0().occlude().child(omni))
                    .child(
                        div()
                            .occlude()
                            .child(
                                Button::icon_only("add", "add", t!("Add download")).on_click(cx.listener(
                                    |f, _, w, cx| {
                                        f.omni.update(cx, |o, cx| o.focus(w, cx));
                                    },
                                )),
                            ),
                    )
                    .child(all),
            )
            .children(self.release(cx))
            .child(div().flex_none().w(match lights {
                None => CONTROL * 3.,
                Some(false) => px(28.),
                Some(true) => px(88.),
            }))
    }

    fn release(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let release = &self.store.read(cx).state.release;
        let newer = release.newer.as_ref()?;
        let label = match release.step {
            Some(ReleaseStep::Fetching { .. } | ReleaseStep::Installing) => t!("Updating…").to_owned(),
            _ => t!("Update to {}", text::shown(&newer.version)),
        };
        let store = self.store.clone();
        let button = Button::new("release", label)
            .height(30.)
            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.go_to(Section::About, cx)));
        Some(div().flex_none().pe(px(12.)).occlude().child(button))
    }

    fn toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.store.read(cx).toast.clone()?;
        let l = look(cx).clone();
        let store = self.store.clone();
        let button = toast.button.clone().map(|(label, request)| {
            Button::new("toast-button", label)
                .height(30.)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.press(request.clone(), cx)))
        });
        let words = crate::now::floating(cx)
            .id(("toast", toast.number))
            .role(Role::Alert)
            .aria_label(toast.text.clone())
            .row()
            .items_center()
            .gap(px(14.))
            .max_w(px(560.))
            .ps(px(16.))
            .pe(px(if button.is_some() { 7. } else { 16. }))
            .py(px(if button.is_some() { 7. } else { 11. }))
            .text_color(l.ink)
            .child(toast.text)
            .children(button);
        Some(
            div()
                .absolute()
                .bottom(px(20.))
                .left_0()
                .right_0()
                .row()
                .justify_center()
                .child(words)
                .into_any_element(),
        )
    }
}

pub fn controls(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    let theirs = !cfg!(windows) && matches!(window.window_decorations(), gpui::Decorations::Server);
    if cfg!(target_os = "macos") || theirs {
        return None;
    }
    let l = look(cx).clone();
    let corner = gpui_component::window_corner_radii(window, cx).top_right;
    let button = |name: &'static str, picture: &'static str, kind: WindowButton| {
        let area = match kind {
            WindowButton::Minimize => WindowControlArea::Min,
            WindowButton::Maximize => WindowControlArea::Max,
            WindowButton::Close => WindowControlArea::Close,
        };
        let closes = matches!(kind, WindowButton::Close);
        let over = if closes { gpui::rgb(0xc42b1c).into() } else { l.up2 };
        div()
            .id(name)
            .role(Role::Button)
            .aria_label(name)
            .group("control")
            .occlude()
            .w(CONTROL)
            .h_full()
            .row()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(over))
            .when(closes, |d| d.rounded_top_end(corner))
            .map(|d| {
                if cfg!(windows) {
                    return d.window_control_area(area);
                }
                d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match kind {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => window.remove_window(),
                    }
                })
            })
            .child(
                icon(picture, 16., l.ink).when(closes, |i| i.group_hover("control", |s| s.text_color(gpui::white()))),
            )
    };
    let (word, picture) = if window.is_maximized() {
        (t!("Restore"), "restore")
    } else {
        (t!("Maximize"), "maximise")
    };
    Some(
        div()
            .absolute()
            .top_0()
            .end(px(0.))
            .h(BAR)
            .row()
            .child(button(t!("Minimize"), "minimise", WindowButton::Minimize))
            .child(button(word, picture, WindowButton::Maximize))
            .child(button(t!("Close"), "close", WindowButton::Close)),
    )
}

fn landing(l: &Look, veil: Hsla, #[cfg(unix)] frame: &Context<Frame>) -> impl IntoElement {
    let card = div()
        .row()
        .items_center()
        .gap(px(12.))
        .px(px(24.))
        .h(px(64.))
        .rounded(px(16.))
        .bg(l.sheet)
        .shadow(crate::kit::shadow(l))
        .child(icon("link", 20., l.ink))
        .child(div().title(18.).child(match cfg!(windows) {
            true => t!("Drop link to download"),
            false => t!("Drop torrent file to download"),
        }));
    let ground = div().absolute().inset_0().occlude().bg(veil).p(px(10.));
    #[cfg(unix)]
    let ground = ground.on_drop(frame.listener(Frame::receive_files));
    deferred(
        ground.child(
            div()
                .size_full()
                .rounded(px(14.))
                .border_2()
                .border_dashed()
                .border_color(l.ink.opacity(0.7))
                .row()
                .items_center()
                .justify_center()
                .child(card),
        ),
    )
    .with_priority(4)
}

#[cfg(windows)]
pub fn take_drops<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    then: fn(&mut V, places::Drop, &mut Window, &mut Context<V>),
) {
    let Some(handle) = places::handle(window) else {
        return;
    };
    let (send, mut drops) = futures_channel::mpsc::unbounded();
    places::soon(cx, move |_| {
        let took = places::drops::take(handle, move |d| drop(send.unbounded_send(d)));
        if let Err(e) = took {
            qldm_system::log::note(&format!("drag and drop is not available: {e}"));
        }
    });
    cx.spawn_in(window, async move |view, cx| {
        while let Some(dropped) = drops.next().await {
            let done = view.update_in(cx, |view, window, cx| {
                then(view, dropped, window, cx);
                cx.notify();
            });
            if done.is_err() {
                return;
            }
        }
    })
    .detach();
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let page: AnyElement = match self.page {
            Page::Now => self.now.clone().into_any_element(),
            Page::Library => still(&self.library, window),
            Page::Queues => still(&self.queues, window),
            Page::Schedule => still(&self.schedule, window),
            Page::Feeds => still(&self.feeds, window),
            Page::Statistics => still(&self.statistics, window),
            Page::Settings => still(&self.settings, window),
        };
        let details = self.store.read(cx).details && matches!(self.page, Page::Now | Page::Library);
        let beside = window.viewport_size().width > px(960.);
        let panel = details.then(|| {
            div()
                .flex_none()
                .h_full()
                .w(px(WIDE))
                .child(still(&self.details, window))
        });
        let (side, above) = if beside { (panel, None) } else { (None, panel) };
        let veil = if l.dark {
            gpui::hsla(0., 0., 0., 0.5)
        } else {
            gpui::hsla(0.5, 0.1, 0.2, 0.28)
        };
        look::fitted(div(), window, cx)
            .id("qldm")
            .role(Role::Application)
            .aria_label("QLDM")
            .key_context("QLDM")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .text_color(l.ink)
            .body()
            .on_action(cx.listener(|f, _: &keys::Find, w, cx| f.omni.update(cx, |o, cx| o.focus(w, cx))))
            .on_action(cx.listener(|f, _: &keys::Add, w, cx| f.omni.update(cx, |o, cx| o.focus(w, cx))))
            .on_action(cx.listener(|f, _: &keys::Paste, w, cx| {
                if let Some(text) = pasted(cx) {
                    f.receive(&text, w, cx);
                }
            }))
            .on_action(cx.listener(|f, _: &keys::GoNow, _, cx| f.store.update(cx, |s, cx| s.go(Page::Now, cx))))
            .on_action(cx.listener(|f, _: &keys::GoLibrary, _, cx| f.store.update(cx, |s, cx| s.go(Page::Library, cx))))
            .on_action(
                cx.listener(|f, _: &keys::GoSettings, _, cx| f.store.update(cx, |s, cx| s.go(Page::Settings, cx))),
            )
            .on_action(cx.listener(|f, _: &keys::Close, w, cx| {
                crate::desk::leave(&f.store, w, cx);
                w.remove_window();
            }))
            .on_action(cx.listener(|f, _: &keys::Escape, w, cx| match () {
                _ if f.dialog.is_some() => {}
                _ if f.omni.read(cx).is_open() => f.omni.update(cx, |o, cx| o.clear(w, cx)),
                _ => f.store.update(cx, |s, cx| {
                    if s.details {
                        s.close_details(cx)
                    } else {
                        s.chosen.clear();
                        cx.notify()
                    }
                }),
            }))
            .on_action(cx.listener(|f, _: &keys::Enter, _, cx| {
                let focus = f.store.read(cx).focus;
                if let Some(id) = focus {
                    f.store.update(cx, |s, cx| s.main_act(id, cx));
                }
            }))
            .on_action(cx.listener(|f, _: &keys::Details, _, cx| {
                f.store.update(cx, |s, cx| match s.focus {
                    Some(id) if !s.details => s.open_details(id, cx),
                    _ => s.close_details(cx),
                })
            }))
            .on_action(cx.listener(|f, _: &keys::PauseOrGo, _, cx| {
                let ids = f.chosen(cx);
                let pause = offered(&f.store.read(cx).state, &ids).concat().contains(&Act::Pause);
                f.act(if pause { Act::Pause } else { Act::Resume }, cx);
            }))
            .on_action(cx.listener(|f, _: &keys::Remove, _, cx| f.act(Act::Remove, cx)))
            .on_action(cx.listener(|f, _: &keys::Reveal, _, cx| f.act(Act::Reveal, cx)))
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.rail), window, cx))
            .when(l.glass, |d| {
                let shine = |a: f32, at: f32| gpui::linear_color_stop(gpui::white().opacity(a), at);
                let shine = gpui::linear_gradient(165., shine(0.04, 0.), shine(0., 0.5));
                d.child(look::fitted(div().absolute().inset_0().bg(shine), window, cx))
            })
            .child(self.bar(window, cx))
            .child(
                div().row().flex_1().min_h_0().child(self.rail(cx)).child(
                    div()
                        .relative()
                        .row()
                        .flex_1()
                        .min_w_0()
                        .bg(l.bg)
                        .map(|d| match l.glass {
                            true => d.me(px(10.)).mb(px(10.)).rounded(CONTENT_ROUND).rim(&l),
                            false => d
                                .rounded_top_start(px(12.))
                                .border_t_1()
                                .border_start()
                                .border_color(l.line),
                        })
                        .overflow_hidden()
                        .child(div().flex_1().min_w_0().h_full().child(page))
                        .children(side)
                        .when_some(above, |d, panel| {
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .right_0()
                                    .occlude()
                                    .bg(l.sheet)
                                    .shadow(crate::kit::shadow(&l))
                                    .child(panel),
                            )
                        })
                        .children(self.toast(cx)),
                ),
            )
            .when_some(self.dialog.as_ref().map(|(v, _)| v.clone()), |d, view| {
                d.child(
                    look::fitted(div(), window, cx)
                        .id("veil")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(veil)
                        .row()
                        .items_center()
                        .justify_center()
                        .child(kit::grip(BAR.into()))
                        .child(
                            crate::kit::with_bar(
                                &self.dialog_scroll,
                                div()
                                    .id("dialog-place")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.dialog_scroll)
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_none()
                                            .my_auto()
                                            .py(px(30.))
                                            .child(div().occlude().child(view)),
                                    ),
                            )
                            .size_full(),
                        )
                        .focus_trap("veil", &self.asked),
                )
            })
            .children(controls(window, cx))
            .when_some(self.menu.as_ref().map(|m| (m.at, m.view.clone())), |d, (at, menu)| {
                let menu = anchored()
                    .position(at)
                    .snap_to_window()
                    .child(div().occlude().child(menu));
                d.child(deferred(menu).with_priority(3))
            })
            .map(|d| {
                #[cfg(windows)]
                return d.when(self.over, |d| d.child(landing(&l, veil)));
                #[cfg(unix)]
                return d.when(cx.has_active_drag() && self.dialog.is_none(), |d| {
                    d.child(landing(&l, veil, cx))
                });
            })
    }
}
