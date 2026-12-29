//! Tray icon and event loop.

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

use qldm_ipc::{Changes, Reply, Request, State, Which};
use tao::event::{Event as Tao, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::follow::{Daemon, Interest, News};
use crate::notify::{About, Note, Notifier, Watcher};
use crate::prefs::Prefs;
use crate::single::{self, Order, Seat};
use crate::{browsers, places, shell};

const PROGRAM: &str = concat!("qldm-desktop ", env!("CARGO_PKG_VERSION"));

pub enum Event {
    Changes(Changes),
    Order(Order),
    NoWindow(String),
    Clicked(String, Option<i64>),
    Icon(TrayIconEvent),
    Menu(MenuEvent),
    Ended,
}

struct App {
    proxy: EventLoopProxy<Event>,
    daemon: Arc<Daemon>,
    questions: Vec<i64>,
    again: Option<Instant>,
    tray: Option<TrayIcon>,
    pause_all: MenuItem,
    resume_all: MenuItem,
    watcher: Watcher,
    notifier: Notifier,
}

const USAGE: &str = "qldm-desktop [--tray | --quit | --video ADDRESS | --place ID | ADDRESS... | FILE.torrent...]\n\n  --tray  only the icon in the notification area\n  --video look for a video on this page\n  --place ask for the name and folder of this download\n  --quit  pause all downloads and end the program and the daemon";

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let order = match args.first().map(String::as_str) {
        None => Order::Show,
        Some("--tray") => Order::Tray,
        Some("--quit") => Order::Quit,
        Some("--video") if args.get(1).is_some_and(|a| is_address(a)) => Order::Video(args[1].clone()),
        Some("--place") if args.get(1).is_some_and(|a| a.parse::<i64>().is_ok()) => {
            Order::Place(args[1].parse().unwrap_or_default())
        }
        Some(a) if is_address(a) => Order::Add(args),
        Some(_) => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let silent = order == Order::Quit;
    match run(order) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if silent => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
        Err(e) => {
            shell::error_box(&format!("QLDM could not start.\n\n{e}"));
            ExitCode::FAILURE
        }
    }
}

fn is_address(text: &str) -> bool {
    let begins = |with: &str| text.get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with));
    begins("http://") || begins("https://") || begins("magnet:?") || is_torrent_file(text)
}

fn is_torrent_file(text: &str) -> bool {
    let path = std::path::Path::new(text);
    path.is_absolute() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
}

fn run(order: Order) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let data_dir = qldm_ipc::data_dir().map_err(text)?;
    if order == Order::Quit && !data_dir.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&data_dir).map_err(text)?;
    qldm_system::log::begin(PROGRAM);
    let there = single::tell(Seat::Clock, &order).map_err(text)?;
    if order == Order::Quit {
        match there {
            Some(pid) => shell::wait_for_end(pid, Duration::from_secs(30)),
            None => Daemon::new(PROGRAM).shut_down().map_err(|e| e.to_string())?,
        }
        return Ok(());
    }
    if there.is_some() {
        return Ok(());
    }

    let event_loop = EventLoopBuilder::<Event>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let orders = proxy.clone();
    let listening = single::listen(Seat::Clock, move |order| drop(orders.send_event(Event::Order(order))));
    if let Err(e) = listening {
        return match single::tell(Seat::Clock, &order) {
            Ok(Some(_)) => Ok(()),
            _ => Err(e.to_string()),
        };
    }
    let _ = shell::introduce(include_bytes!("../assets/icon.png"));
    let _ = browsers::set_up(false);

    let daemon = Arc::new(Daemon::new(PROGRAM));
    let (followed, news) = (daemon.clone(), proxy.clone());
    std::thread::spawn(move || {
        followed.follow(
            || Interest {
                progress: false,
                wait_ms: 60_000,
                pause_ms: 50,
            },
            |n| match n {
                News::Changes(c) => news.send_event(Event::Changes(c)).is_ok(),
                News::Stopped | News::Trouble(_) => true,
            },
        );
    });

    let mut app = App {
        pause_all: MenuItem::new("Pause all", true, None),
        resume_all: MenuItem::new("Resume all", true, None),
        daemon,
        questions: Vec::new(),
        again: None,
        tray: None,
        watcher: Watcher::default(),
        notifier: Notifier::default(),
        proxy,
    };
    let mut first = Some(order);
    event_loop.run(move |event, _, flow| {
        *flow = app.again.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        match event {
            Tao::NewEvents(StartCause::Init) => {
                app.make_tray();
                if let Some(order) = first.take() {
                    app.obey(order, flow);
                }
            }
            Tao::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                app.ask(None);
                *flow = app.again.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
            }
            Tao::UserEvent(event) => {
                app.on(event, flow);
                if let (Some(at), ControlFlow::Wait) = (app.again, *flow) {
                    *flow = ControlFlow::WaitUntil(at);
                }
            }
            _ => {}
        }
    })
}

impl App {
    fn make_tray(&mut self) {
        let menu = Menu::new();
        let open = MenuItem::with_id("open", "Open QLDM", true, None);
        let add = MenuItem::with_id("add", "Add download…", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        self.pause_all = MenuItem::with_id("pause", "Pause all", true, None);
        self.resume_all = MenuItem::with_id("resume", "Resume all", true, None);
        let line = PredefinedMenuItem::separator;
        let _ = menu.append_items(&[&open, &add, &line(), &self.pause_all, &self.resume_all, &line(), &quit]);
        let proxy = self.proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e| drop(proxy.send_event(Event::Menu(e))))));
        let proxy = self.proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if matches!(e, TrayIconEvent::Click { .. } | TrayIconEvent::DoubleClick { .. }) {
                let _ = proxy.send_event(Event::Icon(e));
            }
        }));
        // The icon of the program itself, set in build.rs.
        let icon = tray_icon::Icon::from_resource(1, None).ok();
        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("QLDM");
        if let Some(icon) = icon {
            builder = builder.with_icon(icon);
        }
        self.tray = builder.build().ok();
    }

    fn show(&self, order: Order) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || match single::show(&order) {
            Ok(()) => {}
            Err(e) => drop(proxy.send_event(Event::NoWindow(e.to_string()))),
        });
    }

    fn ask(&mut self, id: Option<i64>) {
        self.questions.extend(id);
        let wait = self.questions.is_empty()
            || (Prefs::load().quiet_in_full_screen && places::is_screen_taken() && !places::is_browser_in_front());
        if !wait {
            for id in std::mem::take(&mut self.questions) {
                self.show(Order::Place(id));
            }
        }
        self.again = (!self.questions.is_empty()).then(|| Instant::now() + Duration::from_secs(3));
    }

    fn closed(&mut self, flow: &mut ControlFlow) {
        let prefs = Prefs::load();
        if !prefs.close_to_tray || self.tray.is_none() {
            return self.quit(flow);
        }
        if !prefs.told_about_tray {
            let _ = Prefs::alter(|p| p.told_about_tray = true);
            let note = Note {
                title: "QLDM is running in the background".into(),
                text: "Downloads continue. Use the tray icon to quit.".into(),
                ids: Vec::new(),
                about: About::Other,
            };
            self.notify(&note, &prefs);
        }
    }

    fn notify(&mut self, note: &Note, prefs: &Prefs) {
        let quiet = prefs.quiet_in_full_screen && places::is_screen_taken();
        if note.about == About::Finished && prefs.finished_card && !quiet {
            if prefs.sound {
                shell::sound();
            }
            return self.show(Order::Finished(note.ids.clone()));
        }
        let proxy = self.proxy.clone();
        let shown = self.notifier.show(note, prefs.sound, move |what, id| {
            let _ = proxy.send_event(Event::Clicked(what.into(), id));
        });
        if let Err(e) = shown {
            qldm_system::log::note(&format!("notification failed: {e}"));
        }
    }

    fn quit(&mut self, flow: &mut ControlFlow) {
        if self.daemon.quitting.swap(true, SeqCst) {
            return;
        }
        let (daemon, proxy) = (self.daemon.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            if let Ok(Some(pid)) = single::tell(Seat::Window, &Order::Quit) {
                shell::wait_for_end(pid, Duration::from_secs(5));
            }
            let _ = daemon.shut_down();
            let _ = proxy.send_event(Event::Ended);
        });
        *flow = ControlFlow::Wait;
    }

    fn obey(&mut self, order: Order, flow: &mut ControlFlow) {
        match order {
            Order::Tray => {}
            Order::Closed => self.closed(flow),
            Order::Quit => self.quit(flow),
            Order::Place(id) => self.ask(Some(id)),
            order => self.show(order),
        }
    }

    fn tell_daemon(&self, request: Request) {
        let daemon = self.daemon.clone();
        std::thread::spawn(move || drop(daemon.call(request)));
    }

    fn on(&mut self, event: Event, flow: &mut ControlFlow) {
        if self.daemon.quitting.load(SeqCst) && !matches!(event, Event::Ended) {
            return;
        }
        match event {
            Event::Changes(changes) => {
                let prefs = Prefs::load();
                let looking = places::is_window_in_front();
                for note in self.watcher.notes(&changes, &prefs, looking) {
                    self.notify(&note, &prefs);
                }
                let release = changes.status.as_ref().map(|s| &s.release);
                if let Some(note) = release.and_then(|r| Watcher::release(r, &prefs)) {
                    let version = release.and_then(|r| r.newer.as_ref()).map(|n| n.version.clone());
                    let _ = Prefs::alter(|p| p.told_version = version);
                    self.notify(&note, &prefs);
                }
                if let Some(tray) = &self.tray {
                    let text = match self.watcher.busy() {
                        (0, 0) => "QLDM".into(),
                        (running, 0) => format!("QLDM: {running} downloading"),
                        (running, queued) => format!("QLDM: {running} downloading, {queued} waiting"),
                    };
                    let _ = tray.set_tooltip(Some(text));
                }
            }
            Event::Order(order) => self.obey(order, flow),
            Event::NoWindow(why) => {
                std::thread::spawn(move || {
                    shell::error_box(&format!(
                        "The window could not be opened. Downloads continue in the background.\n\n{why}"
                    ));
                });
            }
            Event::Clicked(what, id) => match (what.as_str(), id) {
                ("open", Some(id)) => self.open(id, false),
                ("reveal", Some(id)) => self.open(id, true),
                (_, Some(id)) => self.show(Order::Details(id)),
                ("update", None) => {
                    self.tell_daemon(Request::InstallRelease);
                    self.show(Order::About);
                }
                ("about", None) => self.show(Order::About),
                (_, None) => self.show(Order::Show),
            },
            Event::Icon(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            }) => self.show(Order::Panel(position.x as i32, position.y as i32)),
            Event::Icon(TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            }) => self.show(Order::Show),
            Event::Icon(_) => {}
            Event::Menu(e) => match e.id().as_ref() {
                "open" => self.show(Order::Show),
                "add" => self.show(Order::Add(Vec::new())),
                "pause" => self.tell_daemon(Request::Pause(Which::All)),
                "resume" => self.tell_daemon(Request::Resume(Which::All)),
                "quit" => self.quit(flow),
                _ => {}
            },
            Event::Ended => {
                self.tray = None;
                *flow = ControlFlow::Exit;
            }
        }
    }

    fn open(&self, id: i64, reveal: bool) {
        let daemon = self.daemon.clone();
        std::thread::spawn(move || {
            let Ok(Reply::Download(d)) = daemon.call(Request::Get { id }) else {
                return;
            };
            let file = d.file.unwrap_or_else(|| d.dir.join("."));
            let result = if reveal {
                shell::reveal(&file)
            } else if d.state == State::Done && file.is_file() {
                shell::open(file.as_os_str())
            } else {
                Err(std::io::Error::other("The file was moved or deleted."))
            };
            if let Err(e) = result {
                shell::error_box(&e.to_string());
            }
        });
    }
}
