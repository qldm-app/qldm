//! The application window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acts;
mod assets;
mod capsule;
mod combo;
mod connect;
mod crew;
mod current;
mod demo;
mod desk;
mod details;
mod dialogs;
mod entries;
mod feeds;
mod files;
mod flags;
mod flow;
mod folder;
mod frame;
mod invited;
mod keys;
mod kit;
mod library;
mod look;
#[cfg(target_os = "macos")]
mod menu;
mod mini;
mod now;
mod omni;
mod one;
mod options;
mod panel;
mod places;
mod plans;
mod question;
mod real;
mod settings;
mod several;
mod side;
mod small;
mod stack;
mod state;
mod stats;
mod store;
mod strip;
mod system;
mod table;
mod text;
mod video;
mod visitor;
mod welcome;

use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_channel::mpsc::{UnboundedReceiver, unbounded};
use futures_util::StreamExt;
use gpui::{App, AsyncApp, QuitMode};
use qldm_ipc::{Reply, Request};
use qldm_system::prefs::{Prefs, Spot, Theme};
use qldm_system::shell;
use qldm_system::single::{self, Order, Seat};

use crate::demo::Demo;
use crate::desk::Desk;
use crate::store::{Daemon, News, Page, Store};

struct Made(Mutex<Demo>);

impl Daemon for Made {
    fn call(&self, request: Request) -> Result<Reply, String> {
        let mut demo = self.0.lock().unwrap_or_else(|e| e.into_inner());
        demo.call(request).map_err(|e| e.message)
    }
}

fn made_up(crowd: usize, playlist: bool, vpn: bool) -> (Arc<Made>, UnboundedReceiver<News>) {
    let (send, news) = unbounded();
    let mut demo = Demo::new();
    demo.crowd(crowd);
    demo.only_with_vpn(vpn);
    if playlist {
        demo.playlist();
    }
    demo.pass(0.25);
    let _ = send.unbounded_send(News::Changes(demo.changes(true)));
    let made = Arc::new(Made(Mutex::new(demo)));
    let passing = made.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let mut demo = passing.0.lock().unwrap_or_else(|e| e.into_inner());
            demo.pass(0.25);
            let changes = demo.changes(false);
            drop(demo);
            let news = !changes.items.is_empty() || !changes.removed.is_empty();
            if news && send.unbounded_send(News::Changes(changes)).is_err() {
                return;
            }
        }
    });
    (made, news)
}

/// A value of an option by its name in the preferences
fn named<T: serde::de::DeserializeOwned + Default>(name: Option<String>) -> T {
    serde_json::from_value(name.into()).unwrap_or_default()
}

struct Show {
    theme: Theme,
    accent: qldm_system::prefs::Accent,
    page: Page,
    section: Option<settings::Section>,
    crowd: usize,
    playlist: bool,
    details: bool,
    still: bool,
    glass: bool,
    transparency: u8,
    roomy: bool,
    language: Option<String>,
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => real(Order::Show),
        Some("--demo") => {
            show(args);
            ExitCode::SUCCESS
        }
        Some("--order") => match args.next().and_then(|o| serde_json::from_str(&o).ok()) {
            Some(order) => real(order),
            None => ExitCode::from(2),
        },
        Some(_) => {
            eprintln!("qldm-window [--order JSON | --demo ...]\n\nIt is started by qldm-desktop.");
            ExitCode::from(2)
        }
    }
}

fn prepare(prefs: &Prefs, cx: &mut App) {
    look::load(cx);
    keys::bind(cx);
    look::choose(prefs, cx.window_appearance(), cx);
    cx.set_quit_mode(QuitMode::Explicit);
}

fn real(order: Order) -> ExitCode {
    let fail = |e: String| {
        shell::error_box(&format!("The window could not be opened.\n\n{e}"));
        ExitCode::FAILURE
    };
    let text = |e: std::io::Error| e.to_string();
    if let Err(e) = qldm_ipc::data_dir().and_then(|dir| qldm_ipc::make_data_dir(&dir)) {
        return fail(text(e));
    }
    match single::tell(Seat::Window, &order) {
        Ok(Some(_)) => return ExitCode::SUCCESS,
        Ok(None) => {}
        Err(e) => return fail(text(e)),
    }
    let (send, mut orders) = unbounded();
    let listening = single::listen(Seat::Window, move |order| drop(send.unbounded_send(order)));
    if let Err(e) = listening {
        return match single::tell(Seat::Window, &order) {
            Ok(Some(_)) => ExitCode::SUCCESS,
            _ => fail(text(e)),
        };
    }
    qldm_system::log::begin(concat!("qldm-window ", env!("CARGO_PKG_VERSION")));
    shell::take_identity();
    std::thread::spawn(|| {
        if matches!(single::tell(Seat::Clock, &Order::Tray), Ok(None))
            && let Ok(folder) = qldm_ipc::data_dir()
        {
            let _ = qldm_ipc::start_beside("qldm-desktop", &["--tray"], &folder);
        }
    });
    let seen = Arc::new(store::Seen::default());
    let (daemon, news) = real::daemon(seen.clone());
    let application = gpui_platform::application().with_assets(assets::Assets);
    #[cfg(target_os = "macos")]
    menu::forward(&application);
    application.run(move |cx: &mut App| {
        let system = Arc::new(system::Real);
        prepare(&system::System::prefs(&*system), cx);
        #[cfg(target_os = "macos")]
        menu::create(cx);
        let store = Store::open(daemon, system, seen, news, cx);
        let desk = Desk::new(store, cx);
        desk.update(cx, |d, cx| d.obey(order, cx));
        cx.spawn(async move |cx: &mut AsyncApp| {
            while let Some(order) = orders.next().await {
                desk.update(cx, |d, cx| d.obey(order, cx));
            }
        })
        .detach();
    });
    ExitCode::SUCCESS
}

fn show(mut args: impl Iterator<Item = String>) {
    let mut start = Show {
        theme: Theme::System,
        accent: Default::default(),
        page: Page::Now,
        section: None,
        crowd: 0,
        playlist: false,
        details: false,
        still: false,
        glass: true,
        transparency: 50,
        roomy: false,
        language: Some("en".into()),
    };
    let (mut size, mut orders, mut ask) = ((1268., 808.), Vec::new(), 0);
    let mut welcomed = true;
    let (mut unconnected, mut mini) = (false, false);
    let (mut one, mut tab, mut vpn, mut crew) = (false, 0, false, None);
    while let Some(arg) = args.next() {
        let mut number = || args.next().and_then(|a| a.parse::<f32>().ok()).unwrap_or(0.0);
        match arg.as_str() {
            "--light" => start.theme = Theme::Light,
            "--dark" => start.theme = Theme::Dark,
            "--theme" => start.theme = named(args.next()),
            "--accent" => start.accent = named(args.next()),
            "--language" => start.language = args.next(),
            "--library" => start.page = Page::Library,
            "--queues" => start.page = Page::Queues,
            "--schedule" => start.page = Page::Schedule,
            "--feeds" => start.page = Page::Feeds,
            "--statistics" => start.page = Page::Statistics,
            "--links" => orders.push(Order::Links("https://example.org/coast".into())),
            "--images" => orders.push(Order::Images("https://example.org/coast".into())),
            "--ending" => orders.push(Order::Ending),
            "--invited" => orders.push(Order::Invited),
            "--visitor" => orders.push(Order::Visitor),
            "--settings" => start.page = Page::Settings,
            "--appearance" => start.section = Some(settings::Section::Appearance),
            "--network" => start.section = Some(settings::Section::Network),
            "--devices" => start.section = Some(settings::Section::Devices),
            "--notifications" => start.section = Some(settings::Section::Notifications),
            "--details" => start.details = true,
            "--still" => start.still = true,
            "--solid" => start.glass = false,
            "--transparency" => start.transparency = number() as u8,
            "--roomy" => start.roomy = true,
            "--playlist" => start.playlist = true,
            "--crowd" => start.crowd = number() as usize,
            "--size" => size = (number(), number()),
            "--ask" => ask = number() as usize,
            "--video" => orders.push(Order::Video("https://videos.example.org/watch?v=harbour".into())),
            "--series" => orders.push(Order::Video("https://www.example.org/series".into())),
            "--torrent" => {
                let link = "magnet:?xt=urn:btih:00000000000000000000000000000000000000ff&dn=Charts+of+the+coast";
                orders.push(Order::Add(vec![link.into()]));
            }
            "--vpn" => vpn = true,
            "--one" => one = true,
            "--crew" => crew = Some(true),
            "--helping" => crew = Some(false),
            "--tab" => tab = number() as usize,
            "--capsule" => orders.push(Order::Finished(vec![1, 2, 12])),
            "--mini" => mini = true,
            "--welcome" => welcomed = false,
            "--connect" => unconnected = true,
            "--panel" => orders.push(Order::Panel(99_999, 99_999)),
            _ => {}
        }
    }
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            let prefs = Prefs {
                language: start.language.clone(),
                theme: start.theme,
                accent: start.accent,
                less_motion: start.still,
                glass: start.glass,
                transparency: start.transparency,
                compact: !start.roomy,
                welcomed,
                mini,
                main: Some(Spot {
                    x: 60.,
                    y: 40.,
                    width: size.0,
                    height: size.1,
                    maximized: false,
                    screen: cx.primary_display().and_then(|d| d.uuid().ok()).map(|u| u.to_string()),
                }),
                ..Prefs::default()
            };
            prepare(&prefs, cx);
            let made_up_system = system::MadeUp::new(prefs);
            made_up_system
                .unconnected
                .store(unconnected, std::sync::atomic::Ordering::Relaxed);
            let (daemon, news) = made_up(start.crowd, start.playlist, vpn);
            let store = Store::open(daemon, Arc::new(made_up_system), Arc::default(), news, cx);
            store.update(cx, |s, cx| {
                s.page = start.page;
                if let Some(section) = start.section {
                    s.go_to(section, cx);
                }
            });
            let desk = Desk::new(store.clone(), cx);
            desk.update(cx, |d, _| d.first_tab = tab);
            cx.spawn(async move |cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(20)).await;
                store.update(cx, |s, _| s.pretend());
                for i in 0..ask {
                    let new = qldm_ipc::NewDownload {
                        url: format!(
                            "https://github.com/godotengine/builds/godot-4.{}-export-templates.zip",
                            7 + i
                        ),
                        ask: true,
                        ..Default::default()
                    };
                    let added = store.read_with(cx, |s, cx| s.call(Request::Add(Box::new(new)), cx));
                    if let Ok(Reply::Download(d)) = added.await {
                        orders.push(Order::Place(d.id));
                    }
                }
                if one {
                    let running = store.read_with(cx, |s, _| s.state.now(0).running.first().copied());
                    orders.extend(running.map(Order::Details));
                }
                if orders.is_empty() {
                    orders.push(Order::Show);
                }
                for order in orders {
                    desk.update(cx, |d, cx| d.obey(order, cx));
                }
                if let Some(is_own) = crew {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    store.update(cx, |s, cx| {
                        s.state.settings.remote = true;
                        let first = s.state.now(0).running.first().copied();
                        match is_own {
                            true => first.into_iter().for_each(|id| {
                                s.tell(Request::Cooperate { id, on: Some(true) }, cx);
                                cx.emit(acts::Wish::Crew(id));
                            }),
                            false => cx.emit(acts::Wish::Helping),
                        }
                    });
                }
                if start.details {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    store.update(cx, |s, cx| {
                        let first = s.state.now(0).running.first().copied();
                        first.into_iter().for_each(|id| s.open_details(id, cx));
                    });
                }
            })
            .detach();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn store(cx: &mut gpui::TestAppContext) -> gpui::Entity<Store> {
        let store = cx.update(|cx| {
            gpui_component::init(cx);
            look::wear(look::Look::new(Theme::Dark, Default::default()), cx);
            let (send, news) = unbounded();
            let mut demo = Demo::new();
            demo.pass(0.5);
            send.unbounded_send(News::Changes(demo.changes(true))).unwrap();
            std::mem::forget(send);
            Store::open(
                Arc::new(Made(Mutex::new(demo))),
                Arc::new(system::MadeUp::default()),
                Arc::default(),
                news,
                cx,
            )
        });
        cx.run_until_parked();
        store
    }
}
