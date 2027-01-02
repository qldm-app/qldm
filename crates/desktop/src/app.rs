//! What the program does while it is running in the background.

use qldm_language::t;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

use qldm_ipc::{Changes, Reply, Request, State, Which};

use crate::follow::{Daemon, Interest, News};
use crate::notes::{About, Note, Watcher};
use crate::notify::Notifier;
use crate::prefs::Prefs;
use crate::single::{self, Order, Seat};
use crate::tray::{self, Tray};
use crate::{browsers, places, shell};

const PROGRAM: &str = concat!("qldm-desktop ", env!("CARGO_PKG_VERSION"));

pub enum Event {
    Changes(Changes),
    Order(Order),
    NoWindow(String),
    Clicked(String, Option<i64>),
    Menu(Choice),
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open,
    Add,
    PauseAll,
    ResumeAll,
    Quit,
}

pub fn menu() -> [Vec<(Choice, &'static str)>; 3] {
    [
        vec![(Choice::Open, t!("Open QLDM")), (Choice::Add, t!("Add download…"))],
        vec![
            (Choice::PauseAll, t!("Pause all")),
            (Choice::ResumeAll, t!("Resume all")),
        ],
        vec![(Choice::Quit, t!("Quit"))],
    ]
}

/// Sends an event to the main thread.
pub type Tell = Arc<dyn Fn(Event) + Send + Sync>;

pub struct App {
    tell: Tell,
    daemon: Arc<Daemon>,
    questions: Vec<i64>,
    /// When to ask the waiting questions.
    pub again: Option<Instant>,
    pub ended: bool,
    /// The computer is about to be switched off.
    ending: bool,
    /// The last device that wanted to connect
    visitor: i64,
    /// Whether its PIN has to be shown
    has_visitor: bool,
    /// The invitation that was shown last, and whether the current one still has to be shown
    invited: (i64, bool),
    first: Option<Order>,
    tray: Option<Tray>,
    watcher: Watcher,
    notifier: Notifier,
}

const USAGE: &str = "qldm-desktop [--tray | --quit | --video ADDRESS | --links ADDRESS | --place ID | ADDRESS... | FILE.torrent...]\n\n  --tray  only the tray icon\n  --video look for a video on this page\n  --links list the links on this page\n  --place ask for the name and folder of this download\n  --quit  pause all downloads and end the program and the daemon";

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).map(plain).collect();
    // The first start of a new AppImage, see update.rs of the daemon.
    let restart = cfg!(unix) && args == ["--restart"];
    let order = match args.first().map(String::as_str) {
        _ if restart => Order::Show,
        None => Order::Show,
        Some("--tray") => Order::Tray,
        Some("--quit") => Order::Quit,
        Some("--video") if args.get(1).is_some_and(|a| is_address(a)) => Order::Video(args[1].clone()),
        Some("--links") if args.get(1).is_some_and(|a| is_address(a)) => Order::Links(args[1].clone()),
        Some("--images") if args.get(1).is_some_and(|a| is_address(a)) => Order::Images(args[1].clone()),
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
    let result = if restart {
        run(Order::Quit).and_then(|()| run(order))
    } else {
        run(order)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if silent => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
        Err(e) => {
            shell::error_box(&t!("QLDM could not start.\n\n{e}"));
            ExitCode::FAILURE
        }
    }
}

/// Linux desktops and macOS pass files as addresses.
pub fn plain(text: String) -> String {
    #[cfg(unix)]
    if let Some(path) = shell::path_of(&text) {
        return path;
    }
    text
}

fn is_address(text: &str) -> bool {
    let begins = |with: &str| text.get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with));
    begins("http://") || begins("https://") || begins("ftp://") || begins("magnet:?") || is_torrent_file(text)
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
    qldm_ipc::make_data_dir(&data_dir).map_err(text)?;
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
    #[cfg(target_os = "macos")]
    if shell::is_out_of_place() {
        qldm_language::choose(Prefs::load().language.as_deref());
        return Err(t!("Move QLDM to the Applications folder and open it there.").into());
    }

    tray::run(move |tell| App::new(order, tell))
}

impl App {
    fn new(order: Order, tell: Tell) -> Result<Option<App>, String> {
        let orders = tell.clone();
        if let Err(e) = single::listen(Seat::Clock, move |order| orders(Event::Order(order))) {
            return match single::tell(Seat::Clock, &order) {
                Ok(Some(_)) => Ok(None),
                _ => Err(e.to_string()),
            };
        }
        let _ = shell::introduce(include_bytes!("../assets/icon.png"));
        let _ = browsers::set_up(false);

        let daemon = Arc::new(Daemon::new(PROGRAM));
        let (followed, news) = (daemon.clone(), tell.clone());
        std::thread::spawn(move || {
            followed.follow(
                || Interest {
                    progress: false,
                    wait_ms: 60_000,
                    pause_ms: 50,
                },
                |n| {
                    if let News::Changes(c) = n {
                        news(Event::Changes(c));
                    }
                    true
                },
            );
        });
        Ok(Some(App {
            tell,
            daemon,
            questions: Vec::new(),
            again: None,
            ended: false,
            ending: false,
            visitor: 0,
            has_visitor: false,
            invited: (0, false),
            first: Some(order),
            tray: None,
            watcher: Watcher::default(),
            notifier: Notifier::default(),
        }))
    }

    pub fn begin(&mut self) {
        self.prefs();
        self.tray = Tray::new(&self.tell);
        if let Some(order) = self.first.take() {
            self.obey(order);
        }
    }

    fn show(&self, order: Order) {
        let tell = self.tell.clone();
        std::thread::spawn(move || {
            if let Err(e) = single::show(&order) {
                tell(Event::NoWindow(e.to_string()));
            }
        });
    }

    fn prefs(&self) -> Prefs {
        let (prefs, before) = (Prefs::load(), qldm_language::language().code);
        qldm_language::choose(prefs.language.as_deref());
        if let Some(tray) = &self.tray
            && qldm_language::language().code != before
        {
            tray.translate();
        }
        prefs
    }

    pub fn ask(&mut self, id: Option<i64>) {
        self.questions.extend(id);
        let is_empty = self.questions.is_empty() && !self.has_visitor && !self.invited.1;
        let wait = is_empty
            || (self.prefs().quiet_in_full_screen && places::is_screen_taken() && !places::is_browser_in_front());
        if !wait {
            if std::mem::take(&mut self.has_visitor) {
                self.show(Order::Visitor);
            }
            if std::mem::take(&mut self.invited.1) {
                self.show(Order::Invited);
            }
            for id in std::mem::take(&mut self.questions) {
                self.show(Order::Place(id));
            }
        }
        self.again = (wait && !is_empty).then(|| Instant::now() + Duration::from_secs(3));
    }

    fn closed(&mut self) {
        let prefs = self.prefs();
        let tray = self.tray.as_ref().is_some_and(Tray::is_there);
        // Some Linux desktops have no tray.
        if !prefs.close_to_tray || (cfg!(windows) && !tray) {
            return self.quit();
        }
        if !prefs.told_about_tray {
            let _ = Prefs::alter(|p| p.told_about_tray = true);
            let note = Note {
                title: t!("QLDM is running in the background").into(),
                text: if cfg!(target_os = "macos") {
                    t!("Downloads continue. Use the icon in the menu bar to quit.").into()
                } else if tray {
                    t!("Downloads continue. Use the tray icon to quit.").into()
                } else {
                    t!("Downloads continue. To quit, open QLDM and select Quit in the settings.").into()
                },
                ids: Vec::new(),
                about: About::Other,
            };
            self.notify(&note, &prefs);
        }
    }

    fn notify(&mut self, note: &Note, prefs: &Prefs) {
        let quiet = prefs.quiet_in_full_screen && places::is_screen_taken();
        if note.about == About::Finished && prefs.finished_card && places::has_corner() && !quiet {
            if prefs.sound {
                shell::play(prefs.sound_file.as_deref());
            }
            return self.show(Order::Finished(note.ids.clone()));
        }
        let tell = self.tell.clone();
        let own = prefs.sound_file.as_deref();
        let own = own.filter(|_| prefs.sound && note.about == About::Finished);
        if own.is_some() && !quiet {
            shell::play(own);
        }
        let shown = self.notifier.show(note, prefs.sound && own.is_none(), move |what, id| {
            tell(Event::Clicked(what.into(), id));
        });
        if let Err(e) = shown {
            qldm_system::log::note(&format!("notification failed: {e}"));
        }
    }

    fn quit(&mut self) {
        if self.daemon.quitting.swap(true, SeqCst) {
            return;
        }
        let (daemon, tell) = (self.daemon.clone(), self.tell.clone());
        std::thread::spawn(move || {
            if let Ok(Some(pid)) = single::tell(Seat::Window, &Order::Quit) {
                shell::wait_for_end(pid, Duration::from_secs(5));
            }
            let _ = daemon.shut_down();
            tell(Event::Ended);
        });
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::Tray => {
                if self.prefs().mini && places::has_corner() {
                    self.show(Order::Mini);
                }
            }
            Order::Closed => self.closed(),
            Order::Quit => self.quit(),
            Order::Place(id) => self.ask(Some(id)),
            order => self.show(order),
        }
    }

    fn tell_daemon(&self, request: Request) {
        let daemon = self.daemon.clone();
        std::thread::spawn(move || drop(daemon.call(request)));
    }

    pub fn on(&mut self, event: Event) {
        if self.daemon.quitting.load(SeqCst) && !matches!(event, Event::Ended) {
            return;
        }
        match event {
            Event::Changes(changes) => {
                let prefs = self.prefs();
                let looking = places::is_window_in_front();
                for id in self.watcher.to_open(&changes) {
                    self.open(id, false);
                }
                let ending = changes.status.as_ref().map(|s| s.ending.is_some());
                if let Some(ending) = ending
                    && std::mem::replace(&mut self.ending, ending) != ending
                    && ending
                {
                    self.show(Order::Ending);
                }
                let visitor = changes.status.as_ref().map(|s| s.visitor.as_ref().map(|v| v.id));
                match visitor {
                    Some(Some(id)) if id != self.visitor => {
                        (self.visitor, self.has_visitor) = (id, true);
                        self.ask(None);
                    }
                    Some(None) => self.has_visitor = false,
                    _ => {}
                }
                let invited = changes.status.as_ref().map(|s| s.invited.as_ref().map(|i| i.id));
                match invited {
                    Some(Some(id)) if id != self.invited.0 => {
                        self.invited = (id, true);
                        self.ask(None);
                    }
                    Some(None) => self.invited.1 = false,
                    _ => {}
                }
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
                        (running, 0) => t!("QLDM: {running} downloading"),
                        (running, queued) => t!("QLDM: {running} downloading, {queued} waiting"),
                    };
                    tray.say(text);
                }
            }
            Event::Order(order) => self.obey(order),
            Event::NoWindow(why) => {
                std::thread::spawn(move || {
                    shell::error_box(&t!(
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
            Event::Menu(choice) => match choice {
                Choice::Open => self.show(Order::Show),
                Choice::Add => self.show(Order::Add(Vec::new())),
                Choice::PauseAll => self.tell_daemon(Request::Pause(Which::All)),
                Choice::ResumeAll => self.tell_daemon(Request::Resume(Which::All)),
                Choice::Quit => self.quit(),
            },
            Event::Ended => {
                self.tray = None;
                self.ended = true;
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
                Err(std::io::Error::other(t!("The file was moved or deleted.")))
            };
            if let Err(e) = result {
                shell::error_box(&e.to_string());
            }
        });
    }
}
