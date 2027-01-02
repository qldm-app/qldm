//! Opens, positions and closes the windows.

use qldm_language::t;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use gpui::{
    AnyView, AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, Global, Render, ScrollHandle, Subscription,
    TitlebarOptions, WeakEntity, Window, WindowBounds, WindowDecorations, WindowHandle, WindowId, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};
use gpui_component::{FocusTrapElement, Root};
use qldm_ipc::{Reply, Request};
use qldm_system::prefs::{After, Spot};
use qldm_system::single::Order;

use crate::acts::{Act, Wish};
use crate::capsule::Capsule;
use crate::dialogs;
use crate::frame::Frame;
use crate::kit;
use crate::look::{self, Type, look};
use crate::mini::{self, Mini};
use crate::one::{HIGH, One, WIDE};
use crate::panel::Panel;
use crate::places::{self, Pane, Where};
use crate::question::{Answered, Question};
use crate::settings::Section;
use crate::side::Side as _;
use crate::store::{Began, Eyes, Store};
use crate::{omni, text};

type LocalBoxFuture<T> = std::pin::Pin<Box<dyn Future<Output = T>>>;

struct Main(WindowId);

impl Global for Main {}

struct Kept(#[allow(dead_code)] Entity<Desk>);

impl Global for Kept {}

pub fn is_main(window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    cx.try_global::<Main>().is_some_and(|m| m.0 == id)
}

const LINGER: Duration = Duration::from_secs(20);
pub const SMALL: f32 = 384.;

type Then = Box<dyn FnOnce(&mut Frame, &mut Window, &mut Context<Frame>)>;

#[derive(Default)]
enum Place<T> {
    #[default]
    Closed,
    Opening(Vec<Then>),
    Open(T),
}

pub struct Desk {
    store: Entity<Store>,
    main: Place<(WindowHandle<Root>, Entity<Frame>)>,
    away: bool,
    asked: Option<AnyWindowHandle>,
    asking: bool,
    /// The window with the question of another device
    visitor: Option<AnyWindowHandle>,
    queue: VecDeque<(i64, bool)>,
    from: Option<(i32, i32)>,
    capsule: Option<(AnyWindowHandle, Entity<Capsule>)>,
    panel: Option<AnyWindowHandle>,
    panel_closed: Option<Instant>,
    mini: Option<AnyWindowHandle>,
    mini_opening: bool,
    /// The windows of downloads; `None` while one is opening
    ones: HashMap<i64, Option<AnyWindowHandle>>,
    /// The tab that download windows open with
    pub first_tab: usize,
    opening: usize,
    empty: usize,
    _news: Vec<Subscription>,
}

/// The buttons of macOS, in the middle of the title bar
fn lights() -> Option<gpui::Point<gpui::Pixels>> {
    cfg!(target_os = "macos").then(|| gpui::point(px(20.), px(19.)))
}

fn bare(kind: WindowKind, width: f32, height: f32, title: &str, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_owned().into()),
            appears_transparent: true,
            traffic_light_position: lights(),
        }),
        focus: false,
        show: false,
        kind,
        is_resizable: false,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("qldm".into()),
        ..Default::default()
    }
}

impl Desk {
    pub fn new(store: Entity<Store>, cx: &mut App) -> Entity<Desk> {
        let desk = cx.new(|cx: &mut Context<Desk>| {
            let news = vec![
                cx.subscribe(&store, |desk, _, wish: &Wish, cx| desk.on_wish(wish, cx)),
                cx.subscribe(&store, |desk, _, began: &Began, cx| desk.on_began(began.0, cx)),
                cx.observe(&store, |desk, store, cx| {
                    let main = matches!(desk.main, Place::Open(_));
                    if !main && store.read(cx).toast.is_some() && desk.capsule.is_none() {
                        desk.capsule(Vec::new(), cx);
                    }
                    desk.mini(cx);
                }),
            ];
            Desk {
                store,
                main: Place::Closed,
                away: false,
                asked: None,
                asking: false,
                visitor: None,
                queue: VecDeque::new(),
                from: None,
                capsule: None,
                panel: None,
                panel_closed: None,
                mini: None,
                mini_opening: false,
                ones: HashMap::new(),
                first_tab: 0,
                opening: 0,
                empty: 0,
                _news: news,
            }
        });
        let weak = desk.downgrade();
        cx.on_window_closed(move |cx, id| {
            let _ = weak.update(cx, |desk, cx| desk.closed(id, cx));
        })
        .detach();
        cx.set_global(Kept(desk.clone()));
        desk
    }

    pub fn obey(&mut self, order: Order, cx: &mut Context<Self>) {
        match order {
            Order::Show => self.with_main(cx, |_, _, _| {}),
            Order::Tray | Order::Closed | Order::Mini => {}
            Order::Quit => cx.quit(),
            Order::Add(links)
                if !links.is_empty()
                    && links
                        .iter()
                        .all(|l| text::is_magnet(l) || text::torrent_file(l).is_some()) =>
            {
                if !matches!(self.main, Place::Closed) {
                    self.with_main(cx, |_, _, _| {});
                }
                for link in links {
                    self.store.update(cx, |s, cx| match text::torrent_file(&link) {
                        Some(file) => omni::read_torrent(s, file, cx),
                        None => omni::add(s, vec![link], cx),
                    });
                }
            }
            Order::Add(links) => self.with_main(cx, move |frame, window, cx| {
                frame.receive(&links.join("\n"), window, cx);
            }),
            Order::Video(page) => self.alone(Wish::Video(page), cx),
            Order::Links(page) => self.alone(Wish::Links(page), cx),
            Order::Images(page) => self.alone(Wish::Images(page), cx),
            Order::Place(id) => self.place(id, cx),
            Order::Details(id) => self.details(id, cx),
            Order::About => {
                self.store.update(cx, |s, cx| s.go_to(Section::About, cx));
                self.with_main(cx, |_, _, _| {});
            }
            Order::Finished(ids) => {
                let looking = match &self.main {
                    Place::Open((main, _)) => main.is_active(cx).unwrap_or(false),
                    _ => false,
                };
                if !looking {
                    self.capsule(ids, cx);
                }
            }
            Order::Ending => self.announce(Wish::Ending, cx),
            Order::Visitor => match self.visitor {
                Some(open) => cx.defer(move |cx| {
                    let _ = open.update(cx, |_, window, _| window.activate_window());
                }),
                None => self.announce(Wish::Visitor, cx),
            },
            Order::Invited => self.announce(Wish::Invited, cx),
            Order::Panel(x, y) => self.panel(x, y, cx),
        }
        self.mini(cx);
        self.look_whether_empty(cx);
    }

    /// Adds links or torrent files that were dropped on the mini window.
    pub fn take(&mut self, links: Vec<String>, cx: &mut Context<Self>) {
        if !matches!(self.main, Place::Closed) {
            self.with_main(cx, |_, _, _| {});
        }
        let (torrents, links): (Vec<_>, Vec<_>) = links.into_iter().partition(|l| text::torrent_file(l).is_some());
        self.store.update(cx, |s, cx| {
            for file in torrents.iter().filter_map(|t| text::torrent_file(t)) {
                omni::read_torrent(s, file, cx);
            }
            if !links.is_empty() {
                omni::add(s, links, cx);
            }
        });
    }

    /// Opens or closes the mini window, as set.
    fn mini(&mut self, cx: &mut Context<Self>) {
        let wanted = self.store.read(cx).prefs.mini && qldm_system::places::has_corner();
        if !wanted && let Some(open) = self.mini.take() {
            cx.defer(move |cx| {
                let _ = open.update(cx, |_, window, _| window.remove_window());
            });
        }
        if !wanted || self.mini.is_some() || self.mini_opening {
            return;
        }
        let (store, desk) = (self.store.clone(), cx.entity().downgrade());
        let options = bare(WindowKind::PopUp, mini::SIZE.0, mini::SIZE.1, t!("Mini window"), cx);
        (self.opening, self.mini_opening) = (self.opening + 1, true);
        let opened = cx.open_window(options, move |window, cx| {
            dress(&store, window, cx);
            let mini = cx.new(|cx| Mini::new(store, desk, window, cx));
            cx.new(|cx| Root::new(mini, window, cx))
        });
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let opened = opened.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                (desk.opening, desk.mini_opening) = (desk.opening - 1, false);
                match opened {
                    Ok(window) => desk.mini = Some(window.into()),
                    Err(e) => qldm_system::log::note(&format!("mini window error: {e}")),
                }
                desk.see(cx);
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    fn on_wish(&mut self, wish: &Wish, cx: &mut Context<Self>) {
        match wish {
            Wish::Main => self.with_main(cx, |_, _, _| {}),
            Wish::Details(id) => self.details(*id, cx),
            Wish::Archive(_) => self.alone(wish.clone(), cx),
            _ if !matches!(self.main, Place::Closed) => {}
            Wish::Menu(..) => {}
            Wish::Ask(Act::Decide | Act::Settle, ids) => ids.iter().for_each(|id| self.place(*id, cx)),
            wish => self.alone(wish.clone(), cx),
        }
    }

    fn on_began(&mut self, id: i64, cx: &mut Context<Self>) {
        let main = match &self.main {
            Place::Open((main, _)) => main.is_active(cx).unwrap_or(false),
            _ => false,
        };
        if main {
            return;
        }
        match self.store.read(cx).prefs.after {
            After::Progress => self.capsule(vec![id], cx),
            After::Window => self.details(id, cx),
            After::Main => self.with_main(cx, |_, _, _| {}),
            After::Nothing => {}
        }
    }

    fn with_main(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Frame, &mut Window, &mut Context<Frame>) + 'static,
    ) {
        match &mut self.main {
            Place::Open((window, frame)) => {
                let (window, frame) = (*window, frame.clone());
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        window.activate_window();
                        frame.update(cx, |f, cx| then(f, window, cx));
                    });
                });
            }
            Place::Opening(waiting) => waiting.push(Box::new(then)),
            Place::Closed => {
                self.main = Place::Opening(vec![Box::new(then)]);
                self.open_main(cx);
            }
        }
    }

    fn open_main(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        places::show_in_dock(true, cx);
        let store = self.store.clone();
        let (bounds, display) = place_of(store.read(cx).prefs.main.as_ref(), cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id: display,
            window_min_size: Some(size(px(720.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("QLDM".into()),
                appears_transparent: true,
                traffic_light_position: lights(),
            }),
            app_owns_titlebar_drag: true,
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("qldm".into()),
            ..Default::default()
        };
        let (made, desk) = (store.clone(), cx.entity().downgrade());
        self.opening += 1;
        let opened = cx.open_window(options, move |window, cx| {
            cx.set_global(Main(window.window_handle().window_id()));
            dress(&made, window, cx);
            let frame = cx.new(|cx| Frame::new(made.clone(), window, cx));
            let kept = frame.clone();
            window.on_window_should_close(cx, move |window, cx| {
                leave(&made, window, cx);
                true
            });
            let watching = desk.clone();
            window
                .observe_window_visibility(move |visibility, _, cx| {
                    let _ = watching.update(cx, |desk, cx| {
                        desk.away = !visibility.is_visible();
                        desk.see(cx);
                    });
                })
                .detach();
            let handle = window.window_handle();
            cx.defer(move |cx| {
                let _ = desk.update(cx, |desk, cx| desk.main_is_open(handle, kept, cx));
            });
            cx.new(|cx| Root::new(frame, window, cx))
        });
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let failed = opened.await.err();
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                if let Some(e) = failed {
                    desk.main = Place::Closed;
                    qldm_system::log::note(&format!("window error: {e}"));
                    desk.look_whether_empty(cx);
                }
            });
        })
        .detach();
    }

    fn main_is_open(&mut self, handle: AnyWindowHandle, frame: Entity<Frame>, cx: &mut Context<Self>) {
        let Some(window) = handle.downcast::<Root>() else {
            return;
        };
        let before = std::mem::replace(&mut self.main, Place::Open((window, frame.clone())));
        self.away = false;
        cx.activate(true);
        if let Place::Opening(waiting) = before {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    for then in waiting {
                        frame.update(cx, |f, cx| then(f, window, cx));
                    }
                });
            });
        }
        self.see(cx);
    }

    fn details(&mut self, id: i64, cx: &mut Context<Self>) {
        let got = self.store.read(cx).call(Request::Get { id }, cx);
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let got = got.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                let store = desk.store.clone();
                let Ok(Reply::Download(d)) = got else {
                    return desk.with_main(cx, |_, _, _| {});
                };
                store.update(cx, |s, cx| s.learn(*d, cx));
                desk.one(id, cx);
            });
        })
        .detach();
    }

    /// Shows something from the status. The order can arrive before the news from the daemon.
    fn announce(&mut self, wish: Wish, cx: &mut Context<Self>) {
        self.opening += 1;
        let got = self.store.read(cx).call(Request::Status, cx);
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let got = got.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                if let Ok(Reply::Status(status)) = got {
                    let is_there = match wish {
                        Wish::Visitor => status.visitor.is_some() && desk.visitor.is_none(),
                        Wish::Invited => status.invited.is_some() && desk.visitor.is_none(),
                        _ => status.ending.is_some(),
                    };
                    desk.store.update(cx, |s, _| {
                        (s.state.ending, s.state.visitor) = (status.ending, status.visitor);
                        s.state.invited = status.invited;
                    });
                    if is_there {
                        desk.alone(wish, cx);
                    }
                }
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    /// Opens the window of a download.
    fn one(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(open) = self.ones.get(&id) {
            if let Some(window) = *open {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                });
            }
            return;
        }
        let mut bounds = Bounds::centered(None, size(px(WIDE), px(HIGH)), cx);
        let aside = px((self.ones.len() % 8) as f32 * 30.);
        bounds.origin += gpui::point(aside, aside);
        self.ones.insert(id, None);
        self.opening += 1;
        #[cfg(target_os = "macos")]
        places::show_in_dock(true, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(560.), px(250.))),
            is_resizable: true,
            app_owns_titlebar_drag: true,
            focus: true,
            show: true,
            ..bare(WindowKind::Normal, WIDE, HIGH, t!("Download"), cx)
        };
        let (store, desk) = (self.store.clone(), cx.entity().downgrade());
        let opened = cx.open_window(options, move |window, cx| {
            dress(&store, window, cx);
            let one = cx.new(|cx| One::new(store, desk, id, window, cx));
            cx.new(|cx| Root::new(one, window, cx))
        });
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let opened = opened.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                match opened {
                    Ok(window) => {
                        desk.ones.insert(id, Some(window.into()));
                        cx.activate(true);
                    }
                    Err(e) => {
                        desk.ones.remove(&id);
                        qldm_system::log::note(&format!("download window error: {e}"));
                    }
                }
                desk.see(cx);
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    /// Shows a dialog that was asked for in another window.
    pub fn in_front(&mut self, wish: Wish, cx: &mut Context<Self>) {
        if matches!(self.main, Place::Closed) {
            return self.alone(wish, cx);
        }
        let store = self.store.clone();
        self.with_main(cx, move |_, _, cx| store.update(cx, |_, cx| cx.emit(wish)));
    }

    fn place(&mut self, id: i64, cx: &mut Context<Self>) {
        let got = self.store.read(cx).call(Request::Get { id }, cx);
        self.opening += 1;
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let got = got.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                match got {
                    Ok(Reply::Download(d)) => {
                        let asks = d.asks;
                        desk.store.update(cx, |s, cx| s.learn(*d, cx));
                        if !desk.queue.iter().any(|(other, _)| *other == id) {
                            desk.queue.push_back((id, asks));
                        }
                        desk.next(cx);
                    }
                    Ok(_) => {}
                    Err(e) => desk.store.update(cx, |s, cx| s.say(e, None, cx)),
                }
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.asked.is_some() || self.asking {
            return;
        }
        while let Some((id, asked)) = self.queue.pop_front() {
            let d = self.store.read(cx).state.downloads.get(&id);
            if d.is_some_and(|d| d.asks || !asked) {
                return self.alone(Wish::Ask(Act::Decide, vec![id]), cx);
            }
        }
    }

    fn is_torrent(&self, ids: &[i64], cx: &App) -> bool {
        let all = &self.store.read(cx).state.downloads;
        ids.iter().any(|id| all.get(id).is_some_and(|d| d.torrent.is_some()))
    }

    fn alone(&mut self, wish: Wish, cx: &mut Context<Self>) {
        let is_visitor = matches!(wish, Wish::Visitor | Wish::Invited);
        self.asking |= !is_visitor;
        let store = self.store.clone();
        let (title, height) = match &wish {
            Wish::Video(_) => (t!("Video"), 250.),
            Wish::Links(_) => (t!("Links"), 560.),
            Wish::Images(_) => (t!("Images"), 560.),
            Wish::Archive(_) => (t!("Contents"), 560.),
            Wish::Crew(_) => (t!("Cooperative download"), 500.),
            Wish::Ending => (t!("Shut down"), 250.),
            Wish::Visitor => (t!("Connect a device"), 300.),
            Wish::Invited => (t!("Help with a download?"), 250.),
            Wish::Ask(_, ids) if self.is_torrent(ids, cx) => (t!("Download torrent"), 500.),
            _ => (t!("Download file"), 500.),
        };
        let options = bare(WindowKind::Normal, 520., height, title, cx);
        let desk = cx.entity().downgrade();
        self.opening += 1;
        let opened = cx.open_window(options, move |window, cx| {
            dress(&store, window, cx);
            let alone = cx.new(|cx| Alone::new(store, wish, height, desk, window, cx));
            cx.new(|cx| Root::new(alone, window, cx))
        });
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let opened = opened.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                desk.asking &= is_visitor;
                match opened {
                    Ok(window) if is_visitor => desk.visitor = Some(window.into()),
                    Ok(window) => desk.asked = Some(window.into()),
                    Err(e) => qldm_system::log::note(&format!("confirmation window error: {e}")),
                }
                desk.see(cx);
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    pub fn capsule(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        if let Some((_, capsule)) = &self.capsule {
            return capsule.update(cx, |c, cx| c.add(ids, cx));
        }
        let (store, from) = (self.store.clone(), self.from.take());
        self.opening += 1;
        let made = std::rc::Rc::new(std::cell::RefCell::new(None));
        let kept = made.clone();
        let open = move |kind: WindowKind, cx: &mut App| {
            let (store, ids, kept) = (store.clone(), ids.clone(), kept.clone());
            let held = !matches!(kind, WindowKind::PopUp | WindowKind::Normal);
            let options = bare(kind, SMALL, 86., t!("Downloads"), cx);
            let make = move |window: &mut Window, cx: &mut App| {
                dress(&store, window, cx);
                let capsule = cx.new(|cx| Capsule::new(store, ids, from, window, cx));
                *kept.borrow_mut() = Some(capsule.clone());
                capsule
            };
            let opened: LocalBoxFuture<_> = if held {
                let opened = cx.open_window(options, move |window, cx| {
                    places::hold(window, cx);
                    let capsule = make(window, cx);
                    cx.new(|_| Whole(capsule.into()))
                });
                Box::pin(async move { opened.await.map(AnyWindowHandle::from) })
            } else {
                let opened = cx.open_window(options, move |window, cx| {
                    let capsule = make(window, cx);
                    cx.new(|cx| Root::new(capsule, window, cx))
                });
                Box::pin(async move { opened.await.map(AnyWindowHandle::from) })
            };
            opened
        };
        let opened = open(places::in_corner(), cx);
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let mut opened = opened.await;
            // Some Wayland desktops, such as GNOME, cannot put a window in the corner.
            if cfg!(unix) && opened.is_err() {
                opened = cx.update(|cx| open(WindowKind::Normal, cx)).await;
            }
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                if let (Ok(window), Some(capsule)) = (opened, made.borrow_mut().take()) {
                    desk.capsule = Some((window, capsule));
                }
                desk.see(cx);
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    fn panel(&mut self, x: i32, y: i32, cx: &mut Context<Self>) {
        let just_closed = self
            .panel_closed
            .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        if let Some(open) = self.panel.take() {
            // Closing a window calls `closed` immediately, which needs access to this object.
            cx.defer(move |cx| {
                let _ = open.update(cx, |_, window, _| window.remove_window());
            });
            return;
        }
        if just_closed {
            return;
        }
        let store = self.store.clone();
        let options = bare(WindowKind::PopUp, SMALL, 300., t!("Active downloads"), cx);
        self.opening += 1;
        let opened = cx.open_window(options, move |window, cx| {
            dress(&store, window, cx);
            let panel = cx.new(|cx| Panel::new(store, (x, y), window, cx));
            cx.new(|cx| Root::new(panel, window, cx))
        });
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            let opened = opened.await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                desk.opening -= 1;
                desk.panel = opened.ok().map(|w| w.into());
                desk.see(cx);
                desk.look_whether_empty(cx);
            });
        })
        .detach();
    }

    fn closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        if let Place::Open((main, _)) = &self.main
            && main.window_id() == id
        {
            self.main = Place::Closed;
            self.store.update(cx, |s, _| {
                (s.details, s.focus) = (false, None);
                s.chosen.clear();
            });
        }
        if self.asked.is_some_and(|w| w.window_id() == id) {
            self.asked = None;
            self.next(cx);
        }
        if self.visitor.is_some_and(|w| w.window_id() == id) {
            self.visitor = None;
        }
        if self.capsule.as_ref().is_some_and(|(w, _)| w.window_id() == id) {
            self.capsule = None;
        }
        if self.panel.is_some_and(|w| w.window_id() == id) {
            (self.panel, self.panel_closed) = (None, Some(Instant::now()));
        }
        if self.mini.is_some_and(|w| w.window_id() == id) {
            self.mini = None;
        }
        self.ones.retain(|_, w| w.is_none_or(|w| w.window_id() != id));
        self.see(cx);
        self.look_whether_empty(cx);
    }

    fn see(&self, cx: &mut Context<Self>) {
        let small = self.capsule.is_some() || self.panel.is_some() || !self.ones.is_empty();
        let main = matches!(self.main, Place::Open(_));
        let eyes = match small || self.asked.is_some() || self.visitor.is_some() || (main && !self.away) {
            true => Eyes::Open,
            false if main || self.mini.is_some() => Eyes::Away,
            false => Eyes::None,
        };
        self.store.update(cx, |s, _| {
            s.small = small;
            s.seen.set(eyes);
        });
    }

    fn look_whether_empty(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if self.opening == 0 && self.ones.is_empty() && matches!(self.main, Place::Closed) {
            places::show_in_dock(false, cx);
        }
        let nothing = |d: &Desk| {
            d.opening == 0 && d.queue.is_empty() && d.asked.is_none() && d.capsule.is_none() && d.visitor.is_none()
        };
        let empty = move |d: &Desk| {
            nothing(d) && d.panel.is_none() && d.mini.is_none() && d.ones.is_empty() && matches!(d.main, Place::Closed)
        };
        self.empty += 1;
        let round = self.empty;
        if !empty(self) {
            return;
        }
        cx.spawn(async move |desk, cx: &mut AsyncApp| {
            cx.background_executor().timer(LINGER).await;
            let _ = desk.update(cx, |desk: &mut Desk, cx| {
                if desk.empty == round && empty(desk) {
                    cx.quit();
                }
            });
        })
        .detach();
    }
}

fn dress(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
    look::back(window, cx);
    store.update(cx, |s, cx| s.settle_motion(cx));
    let store = store.clone();
    let watched = window.observe_window_appearance(move |window, cx| {
        look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
    });
    watched.detach();
}

fn place_of(spot: Option<&Spot>, cx: &App) -> (WindowBounds, Option<gpui::DisplayId>) {
    let usual = size(px(1180.), px(760.));
    let displays = cx.displays();
    let name = |d: &std::rc::Rc<dyn gpui::PlatformDisplay>| d.uuid().ok().map(|u| u.to_string());
    let there = spot.and_then(|s| {
        let display = displays.iter().find(|d| name(d) == s.screen)?;
        let bounds = Bounds::new(gpui::point(px(s.x), px(s.y)), size(px(s.width), px(s.height)));
        let seen = bounds.intersect(&display.bounds());
        let enough =
            seen.size.width > px(120.) && seen.size.height > px(80.) && bounds.top() >= display.bounds().top() - px(8.);
        enough.then(|| (bounds, s.maximized, display.id()))
    });
    match there {
        Some((bounds, true, id)) => (WindowBounds::Maximized(bounds), Some(id)),
        Some((bounds, false, id)) => (WindowBounds::Windowed(bounds), Some(id)),
        None => {
            let most = displays.first().map_or(usual, |d| d.visible_bounds().size);
            let fit = size(usual.width.min(most.width * 0.94), usual.height.min(most.height * 0.94));
            (WindowBounds::centered(None, fit, cx), None)
        }
    }
}

pub fn leave(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    let (maximized, mut bounds) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (false, b),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (true, b),
    };
    // On Linux the shadow is a part of the window, but not of the size it is opened with.
    bounds.size = window.inner_window_bounds().get_bounds().size;
    let spot = Spot {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        maximized,
        screen: window.display(cx).and_then(|d| d.uuid().ok()).map(|u| u.to_string()),
    };
    store.update(cx, |s, cx| {
        s.prefer(|p| p.main = Some(spot), cx);
        s.let_system(cx, |s| s.closed());
    });
}

struct Alone {
    view: Option<AnyView>,
    height: f32,
    pane: Pane,
    presented: bool,
    trap: gpui::FocusHandle,
    scroll: ScrollHandle,
    _gone: Option<Subscription>,
}

impl Alone {
    fn new(
        store: Entity<Store>,
        wish: Wish,
        height: f32,
        desk: WeakEntity<Desk>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pane = Pane::of(window);
        let mut this = Alone {
            view: None,
            height,
            pane,
            presented: false,
            trap: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _gone: None,
        };
        if let Wish::Ask(Act::Decide | Act::Settle, ids) = &wish {
            let question = ids.first().and_then(|id| {
                let id = *id;
                store.read(cx).state.downloads.get(&id)?;
                Some(cx.new(|cx| Question::new(store, id, window, cx).expect("it is on the list")))
            });
            let Some(question) = question else {
                window.defer(cx, |window, _| window.remove_window());
                return this;
            };
            let asked = question.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = asked.update(cx, |q, cx| q.answer(qldm_ipc::Decision::Cancel, cx));
                false
            });
            let gone = cx.subscribe_in(&question, window, move |_, _, _: &Answered, window, cx| {
                let from = pane.corner();
                let _ = desk.update(cx, |desk, _| desk.from = from);
                window.remove_window();
            });
            (this.view, this._gone) = (Some(question.into()), Some(gone));
        } else if let Some((view, watch)) = dialogs::open(&wish, store, window, cx) {
            let close = std::rc::Rc::new(|window: &mut Window, _: &mut App| window.remove_window());
            (this.view, this._gone) = (Some(view), Some(watch(window, cx, close)));
        }
        this
    }

    fn measured(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.presented && (height - self.height).abs() < 0.75 {
            return;
        }
        let first = !std::mem::replace(&mut self.presented, true);
        self.height = height;
        let pane = self.pane;
        places::soon(cx, move |cx| {
            if first {
                pane.present(Where::Front, (520., height), true, cx);
            } else {
                pane.set_height(520., height, false, cx);
            }
        });
    }
}

/// Shows a view without the frame that `Root` draws.
struct Whole(AnyView);

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_component::ActiveTheme;
        div()
            .size_full()
            .font_family(cx.theme().font_family.clone())
            .text_start()
            .child(self.0.clone())
    }
}

impl Render for Alone {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let ruler = kit::ruler(Self::measured, cx);
        div()
            .size_full()
            .relative()
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.pane), window, cx))
            .text_color(l.ink)
            .body()
            .child(
                kit::with_bar(
                    &self.scroll,
                    div()
                        .id("alone")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .w_full()
                                .children(self.view.clone())
                                .child(ruler.absolute().size_full()),
                        ),
                )
                .size_full(),
            )
            .child(kit::grip(26.))
            .focus_trap("asked", &self.trap)
    }
}
