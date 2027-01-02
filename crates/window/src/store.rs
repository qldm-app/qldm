//! Application state shared by all views.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
use std::time::{Duration, Instant};

use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use gpui::{App, AppContext, AsyncApp, ClickEvent, Context, Entity, EventEmitter, Pixels, Point, WeakEntity};
use qldm_ipc::{Changes, Event as Happening, Folder, Partner, Reply, Request, Settings, Which, Why};
use qldm_language::t;
use qldm_system::prefs::Prefs;

use crate::acts::{Act, Wish};
use crate::flow::{Flow, STEP};
use crate::settings::Section;
use crate::state::{Live, REST, State};
use crate::system::System;

pub trait Daemon: Send + Sync + 'static {
    fn call(&self, request: Request) -> Result<Reply, String>;
}

pub enum News {
    Changes(Changes),
    Stopped,
    Trouble(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Now,
    Library,
    Queues,
    Schedule,
    Feeds,
    Statistics,
    Settings,
}

#[derive(Clone)]
pub struct Toast {
    pub text: String,
    pub button: Option<(&'static str, Request)>,
    pub number: usize,
}

pub struct Store {
    pub state: State,
    pub flow: Flow,
    pub uploads: Flow,
    pub page: Page,
    pub section: Option<Section>,
    pub chosen: BTreeSet<i64>,
    /// Addresses of the playlists whose downloads are shown
    pub open: HashSet<String>,
    pub focus: Option<i64>,
    anchor: Option<i64>,
    pub details: bool,
    pub pointed: Option<i64>,
    pub history: Option<(i64, Vec<Happening>)>,
    /// The known devices that can be invited to a cooperative download
    pub partners: Vec<Partner>,
    pub toast: Option<Toast>,
    pub prefs: Prefs,
    pub system: Arc<dyn System>,
    pub seen: Arc<Seen>,
    pub small: bool,
    daemon: Arc<dyn Daemon>,
    started: Instant,
    measuring: bool,
    toasts: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eyes {
    None,
    Away,
    Open,
}

pub struct Seen(AtomicU8);

impl Default for Seen {
    fn default() -> Seen {
        Seen(AtomicU8::new(Eyes::Open as u8))
    }
}

impl Seen {
    pub fn get(&self) -> Eyes {
        match self.0.load(SeqCst) {
            0 => Eyes::None,
            1 => Eyes::Away,
            _ => Eyes::Open,
        }
    }

    pub fn set(&self, eyes: Eyes) {
        self.0.store(eyes as u8, SeqCst);
    }
}

pub struct Began(pub i64);

impl EventEmitter<Began> for Store {}

pub struct Measured;

impl EventEmitter<Measured> for Store {}

impl Store {
    pub fn open(
        daemon: Arc<dyn Daemon>,
        system: Arc<dyn System>,
        seen: Arc<Seen>,
        mut news: UnboundedReceiver<News>,
        cx: &mut App,
    ) -> Entity<Store> {
        let store = cx.new(|_| Store {
            state: State::default(),
            flow: Flow::default(),
            page: Page::Now,
            section: None,
            chosen: BTreeSet::new(),
            open: HashSet::new(),
            focus: None,
            anchor: None,
            details: false,
            pointed: None,
            history: None,
            partners: Vec::new(),
            toast: None,
            prefs: system.prefs(),
            system,
            seen,
            small: false,
            daemon,
            started: Instant::now(),
            measuring: false,
            uploads: Flow::default(),
            toasts: 0,
        });
        let weak = store.downgrade();
        cx.spawn(async move |cx: &mut AsyncApp| {
            while let Some(news) = news.next().await {
                if weak.update(cx, |store, cx| store.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        store.update(cx, |store, cx| store.fetch_settings(cx));
        store
    }

    pub fn clock(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn pretend(&mut self) {
        self.started = Instant::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap_or(self.started);
        let speeds = self.state.speeds();
        for i in 0..=120 {
            let (at, mut then) = (i as f64 * STEP, speeds.clone());
            for (n, (id, _, speed)) in then.iter_mut().enumerate() {
                let began = at > n as f64 * 17.0 - 5.0;
                let wave = 1.0 + 0.2 * (at * 0.13 + *id as f64).sin() + 0.1 * (at * 0.31 + n as f64).cos();
                *speed = if began { (*speed as f64 * wave) as u64 } else { 0 };
            }
            self.flow.measure(at, &then);
            let wave = 1.0 + 0.3 * (at * 0.21).sin();
            self.uploads
                .measure(at, &[(0, REST, (self.state.giving() as f64 * wave) as u64)]);
        }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Changes(changes) => {
                let again = self.state.live != Live::Yes;
                self.state.take(changes);
                if again {
                    self.fetch_settings(cx);
                }
                let there = |id: &i64| self.state.downloads.contains_key(id);
                self.chosen.retain(there);
                self.focus = self.focus.filter(there);
                self.keep_measuring(cx);
            }
            News::Stopped => self.stand_still(Live::Stopped),
            News::Trouble(why) => self.stand_still(Live::Trouble(why)),
        }
        cx.notify();
    }

    pub fn learn(&mut self, d: qldm_ipc::Download, cx: &mut Context<Self>) {
        let changes = Changes {
            revision: 0,
            all: false,
            more: false,
            items: vec![d],
            removed: Vec::new(),
            status: None,
            stopping: false,
        };
        self.hear(News::Changes(changes), cx);
    }

    fn stand_still(&mut self, live: Live) {
        self.state.live = live;
        for d in self
            .state
            .downloads
            .values_mut()
            .filter(|d| d.state == qldm_ipc::State::Running)
        {
            (d.state, d.speed) = (qldm_ipc::State::Queued, 0);
        }
        let torrents = self.state.downloads.values_mut().filter_map(|d| d.torrent.as_mut());
        torrents.for_each(|t| t.giving = 0);
    }

    fn keep_measuring(&mut self, cx: &mut Context<Self>) {
        let runs = |s: &Store| {
            let running = |d: &qldm_ipc::Download| d.state == qldm_ipc::State::Running;
            s.state.giving() > 0 || s.state.downloads.values().any(running)
        };
        if self.measuring || !runs(self) {
            return;
        }
        self.measuring = true;
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            for round in 0u64.. {
                let go_on = store.update(cx, |s, cx| {
                    s.flow.measure(s.clock(), &s.state.speeds());
                    let giving = s.state.giving();
                    let giving: &[_] = if giving > 0 { &[(0, REST, giving)] } else { &[] };
                    s.uploads.measure(s.clock(), giving);
                    cx.emit(Measured);
                    s.measuring = runs(s) || !s.flow.is_still() || !s.uploads.is_still();
                    if round % 2 == 0 {
                        s.fetch_pieces(cx);
                    }
                    s.measuring
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs_f64(STEP)).await;
            }
        })
        .detach();
    }

    pub fn call(&self, request: Request, cx: &App) -> gpui::Task<Result<Reply, String>> {
        let daemon = self.daemon.clone();
        cx.background_spawn(async move { daemon.call(request) })
    }

    pub fn ask(
        &self,
        request: Request,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Store, Result<Reply, String>, &mut Context<Self>) + 'static,
    ) {
        let answer = self.call(request, cx);
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            let answer = answer.await;
            let _ = store.update(cx, |store, cx| then(store, answer, cx));
        })
        .detach();
    }

    pub fn tell(&self, request: Request, cx: &mut Context<Self>) {
        self.ask(request, cx, |store, answer, cx| {
            if let Err(e) = answer {
                store.say(e, None, cx);
            }
        });
    }

    pub fn fetch_partners(&self, cx: &mut Context<Self>) {
        self.ask(Request::Partners, cx, |store, answer, cx| {
            let Ok(Reply::Partners(mut all)) = answer else { return };
            // Only the order changes with the time.
            all.sort_by_key(|p| (!p.online, -p.seen_at));
            all.iter_mut().for_each(|p| p.seen_at = 0);
            if store.partners != all {
                store.partners = all;
                cx.notify();
            }
        });
    }

    /// Starts a cooperative download, and the download itself if it is paused, and invites known devices.
    pub fn invite(&self, id: i64, partners: Vec<i64>, cx: &mut Context<Self>) {
        let is_running = self.state.is_running(id);
        let daemon = self.daemon.clone();
        let work = cx.background_executor().clone();
        let invited = cx.background_spawn(async move {
            if !is_running {
                daemon.call(Request::Resume(Which::Ids(vec![id])))?;
            }
            let until = Instant::now() + Duration::from_secs(if is_running { 0 } else { 10 });
            while let Err(why) = daemon.call(Request::Cooperate { id, on: Some(true) }) {
                if Instant::now() >= until {
                    return Err(why);
                }
                work.timer(Duration::from_millis(250)).await;
            }
            daemon.call(Request::Invite { id, partners })
        });
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            let text = match invited.await {
                Ok(_) => t!("Invitation sent. Open QLDM on the other device and accept it.").to_owned(),
                Err(why) => why,
            };
            let _ = store.update(cx, |store, cx| store.say(text, None, cx));
        })
        .detach();
    }

    pub fn press(&mut self, request: Request, cx: &mut Context<Self>) {
        self.toast = None;
        let Request::Undo { id } = request else {
            return self.tell(request, cx);
        };
        self.ask(Request::Undo { id }, cx, move |store, answer, cx| match answer {
            Ok(_) => cx.emit(Wish::Ask(Act::Decide, vec![id])),
            Err(e) => store.say(e, None, cx),
        });
        cx.notify();
    }

    pub fn added(&mut self, reply: Reply, cx: &mut Context<Self>) {
        if let Reply::Download(d) = reply {
            let id = d.id;
            self.learn(*d, cx);
            cx.emit(Began(id));
        }
    }

    pub fn say(&mut self, text: impl Into<String>, button: Option<(&'static str, Request)>, cx: &mut Context<Self>) {
        self.toasts += 1;
        let number = self.toasts;
        let long = if button.is_some() { 9 } else { 5 };
        self.toast = Some(Toast {
            text: text.into(),
            button,
            number,
        });
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            cx.background_executor().timer(Duration::from_secs(long)).await;
            let _ = store.update(cx, |store, cx| {
                if store.toast.as_ref().is_some_and(|t| t.number == number) {
                    store.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ask_system<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        what: impl FnOnce(&dyn System) -> T + Send + 'static,
        then: impl FnOnce(&mut Store, T, &mut Context<Self>) + 'static,
    ) {
        let system = self.system.clone();
        let result = cx.background_spawn(async move { what(&*system) });
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            let result = result.await;
            let _ = store.update(cx, |store, cx| then(store, result, cx));
        })
        .detach();
    }

    pub fn let_system(
        &self,
        cx: &mut Context<Self>,
        what: impl FnOnce(&dyn System) -> Result<(), String> + Send + 'static,
    ) {
        self.ask_system(cx, what, |store, result, cx| {
            if let Err(e) = result {
                store.say(e, None, cx);
            }
        });
    }

    pub fn prefer(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let mut prefs = self.system.prefs();
        change(&mut prefs);
        if let Err(e) = self.system.save(&prefs) {
            self.say(e, None, cx);
        }
        self.prefs = prefs;
        self.settle_motion(cx);
        cx.notify();
    }

    pub fn settle_motion(&self, cx: &mut App) {
        cx.set_reduce_motion(self.prefs.less_motion || !self.system.wants_motion());
    }

    pub fn look_for_files(&mut self, cx: &mut Context<Self>) {
        const MOST: usize = 2000;
        let done = self.state.downloads.values();
        let mut done: Vec<_> = done.filter(|d| d.state == qldm_ipc::State::Done).collect();
        done.sort_by_key(|d| std::cmp::Reverse(d.finished_at));
        let files: Vec<_> = done
            .iter()
            .take(MOST)
            .filter_map(|d| Some((d.id, d.file.clone()?)))
            .collect();
        let system = self.system.clone();
        let looked = cx.background_spawn(async move {
            let there = |(id, file): (i64, PathBuf)| (id, system.is_there(&file));
            files.into_iter().map(there).collect::<Vec<_>>()
        });
        cx.spawn(async move |store: WeakEntity<Store>, cx: &mut AsyncApp| {
            let looked = looked.await;
            let _ = store.update(cx, |store, cx| {
                let before = store.state.missing.clone();
                for (id, there) in looked {
                    if there {
                        store.state.missing.remove(&id);
                    } else {
                        store.state.missing.insert(id);
                    }
                }
                if store.state.missing != before {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn usual_folder(&self) -> PathBuf {
        self.state
            .settings
            .download_dir
            .clone()
            .unwrap_or_else(|| self.system.downloads())
    }

    pub fn folders(&self) -> Vec<Folder> {
        let folder = |dir: PathBuf, why, name| Folder { dir, why, name };
        let mut all = vec![folder(self.usual_folder(), Why::Usual, None)];
        // The folder of a playlist is made for it alone.
        let own = |d: &&qldm_ipc::Download| !d.list.as_ref().is_some_and(|l| l.folder);
        let mut last: Vec<&qldm_ipc::Download> = self.state.downloads.values().filter(own).collect();
        last.sort_by_key(|d| std::cmp::Reverse(d.added_at));
        all.extend(last.iter().take(50).map(|d| folder(d.dir.clone(), Why::Recent, None)));
        let categories = &self.state.settings.categories;
        all.extend(
            categories
                .iter()
                .map(|c| folder(c.dir.clone(), Why::Category, Some(c.name.clone()))),
        );
        let mut seen = BTreeSet::new();
        all.retain(|f| seen.insert(f.dir.to_string_lossy().to_lowercase()));
        all
    }

    /// The folders for a video, with that of its category first.
    pub fn video_folders(&self) -> Vec<Folder> {
        let mut all = self.folders();
        if let Some(c) = self.state.settings.video_category() {
            all.retain(|f| f.dir != c.dir);
            let (dir, why, name) = (c.dir.clone(), Why::Category, Some(c.name.clone()));
            all.insert(0, Folder { dir, why, name });
        }
        all
    }

    pub fn fetch_settings(&mut self, cx: &mut Context<Self>) {
        self.ask(Request::Settings, cx, |store, answer, cx| {
            store.take_settings(answer, cx)
        });
    }

    pub fn take_settings(&mut self, answer: Result<Reply, String>, cx: &mut Context<Self>) {
        match answer {
            Ok(Reply::Settings(settings)) => {
                self.state.settings = *settings;
                cx.notify();
            }
            Ok(_) => {}
            Err(e) => self.say(e, None, cx),
        }
    }

    pub fn set(&mut self, name: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        self.set_all([(name.to_owned(), value)].into_iter().collect(), cx);
    }

    pub fn set_all(&mut self, changes: serde_json::Map<String, serde_json::Value>, cx: &mut Context<Self>) {
        let mut all = serde_json::to_value(&self.state.settings).unwrap_or_default();
        if let Some(all) = all.as_object_mut() {
            all.extend(changes.clone());
        }
        if let Ok(settings) = serde_json::from_value::<Settings>(all) {
            self.state.settings = settings;
            cx.notify();
        }
        self.ask(Request::ChangeSettings(changes), cx, |store, answer, cx| {
            if answer.is_err() {
                store.fetch_settings(cx);
            }
            match answer {
                Ok(Reply::Done) => {}
                answer => store.take_settings(answer, cx),
            }
        });
    }

    fn fetch_pieces(&mut self, cx: &mut Context<Self>) {
        if self.seen.get() != Eyes::Open || (self.page != Page::Now && !self.details && !self.small) {
            return;
        }
        let running = self
            .state
            .downloads
            .values()
            .filter(|d| d.state == qldm_ipc::State::Running);
        let mut ids: Vec<i64> = running.map(|d| d.id).take(16).collect();
        ids.extend(self.focus.filter(|id| self.details && !ids.contains(id)));
        for id in ids {
            self.fetch_pieces_of(id, cx);
        }
    }

    pub fn fetch_pieces_of(&self, id: i64, cx: &mut Context<Self>) {
        self.ask(Request::Pieces { id }, cx, move |store, answer, cx| {
            if let Ok(Reply::Pieces(pieces)) = answer
                && store.state.pieces.get(&id) != Some(&pieces)
            {
                store.state.pieces.insert(id, pieces);
                cx.notify();
            }
        });
    }

    pub fn fetch_history(&self, id: i64, cx: &mut Context<Self>) {
        self.ask(Request::History { id }, cx, move |store, answer, cx| {
            if let Ok(Reply::History(events)) = answer {
                store.history = Some((id, events));
                cx.notify();
            }
        });
    }

    pub fn settled(&mut self, id: i64) {
        if let Some(d) = self.state.downloads.get_mut(&id) {
            d.asks = false;
        }
    }

    pub fn go_to(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = Some(section);
        self.go(Page::Settings, cx);
        cx.notify();
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        if matches!(page, Page::Settings | Page::Queues | Page::Schedule | Page::Feeds) {
            self.fetch_settings(cx);
        }
        if page == Page::Library {
            self.look_for_files(cx);
        }
        if self.page != page {
            self.page = page;
            self.chosen.clear();
            self.focus = None;
            self.details = false;
            cx.notify();
        }
    }

    pub fn click(&mut self, id: i64, e: &ClickEvent, seen: &[i64], cx: &mut Context<Self>) {
        let keys = e.modifiers();
        match () {
            _ if e.click_count() == 2 => self.main_act(id, cx),
            _ if keys.secondary(cx) => self.toggle(id, cx),
            _ if keys.shift => self.choose_to(id, seen, cx),
            _ => self.choose(id, cx),
        }
    }

    pub fn step(&mut self, by: isize, extend: bool, seen: &[i64], cx: &mut Context<Self>) -> Option<i64> {
        let at = self.focus.and_then(|f| seen.iter().position(|id| *id == f));
        let next = at.map_or(0, |at| at.saturating_add_signed(by).min(seen.len().saturating_sub(1)));
        let id = *seen.get(next)?;
        if extend {
            self.choose_to(id, seen, cx);
        } else {
            self.choose(id, cx);
        }
        Some(id)
    }

    pub fn choose(&mut self, id: i64, cx: &mut Context<Self>) {
        self.chosen = [id].into();
        self.anchor = Some(id);
        self.set_focus(id, cx);
    }

    pub fn choose_all(&mut self, ids: &[i64], cx: &mut Context<Self>) {
        self.chosen = ids.iter().copied().collect();
        (self.anchor, self.focus) = (None, None);
        cx.notify();
    }

    /// Selects all, or none if all are selected.
    pub fn toggle_all(&mut self, ids: &[i64], cx: &mut Context<Self>) {
        if ids.iter().all(|id| self.chosen.contains(id)) {
            self.chosen.retain(|id| !ids.contains(id));
        } else {
            self.chosen.extend(ids);
        }
        cx.notify();
    }

    /// A click on the row of a playlist
    pub fn click_list(&mut self, url: &str, ids: &[i64], e: &ClickEvent, cx: &mut Context<Self>) {
        if e.click_count() == 2 {
            self.unfold(url, cx);
        } else if e.modifiers().secondary(cx) {
            self.toggle_all(ids, cx);
        } else {
            self.choose_all(ids, cx);
        }
    }

    /// The menu of a playlist
    pub fn menu_of(&mut self, ids: &[i64], at: Point<Pixels>, cx: &mut Context<Self>) {
        if !ids.iter().all(|id| self.chosen.contains(id)) {
            self.choose_all(ids, cx);
        }
        cx.emit(Wish::Menu(at, self.chosen.iter().copied().collect()));
    }

    /// Shows or hides the downloads of a playlist.
    pub fn unfold(&mut self, url: &str, cx: &mut Context<Self>) {
        if !self.open.remove(url) {
            self.open.insert(url.into());
        }
        cx.notify();
    }

    pub fn toggle(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.chosen.remove(&id) {
            self.chosen.insert(id);
        }
        self.anchor = Some(id);
        self.set_focus(id, cx);
    }

    pub fn choose_to(&mut self, id: i64, seen: &[i64], cx: &mut Context<Self>) {
        let at = |id: i64| seen.iter().position(|s| *s == id);
        let (Some(to), Some(from)) = (at(id), self.anchor.and_then(at)) else {
            return self.choose(id, cx);
        };
        self.chosen = seen[from.min(to)..=from.max(to)].iter().copied().collect();
        self.set_focus(id, cx);
    }

    fn set_focus(&mut self, id: i64, cx: &mut Context<Self>) {
        self.focus = Some(id);
        if self.details {
            self.look_closer(id, cx);
        }
        cx.notify();
    }

    fn look_closer(&mut self, id: i64, cx: &mut Context<Self>) {
        self.fetch_pieces_of(id, cx);
        self.fetch_history(id, cx);
    }

    pub fn open_details(&mut self, id: i64, cx: &mut Context<Self>) {
        self.details = true;
        self.choose(id, cx);
    }

    pub fn close_details(&mut self, cx: &mut Context<Self>) {
        self.details = false;
        cx.notify();
    }

    pub fn point_at(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        if self.pointed != id {
            self.pointed = id;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn nothing_moves_if_the_system_does_not_want_it(cx: &mut gpui::TestAppContext) {
        let store = crate::tests::store(cx);
        let system = Arc::new(crate::system::MadeUp::default());
        store.update(cx, |s, _| s.system = system.clone());
        let mut still = |system_still: bool, less: bool| {
            system.still.store(system_still, std::sync::atomic::Ordering::Relaxed);
            store.update(cx, |s, cx| s.prefer(|p| p.less_motion = less, cx));
            cx.update(|cx| cx.reduce_motion())
        };
        assert!(!still(false, false));
        assert!(still(true, false) && still(false, true) && still(true, true));
        assert!(!still(false, false));
    }

    #[gpui::test]
    fn a_waiting_download_gets_the_place_it_is_put_at(cx: &mut gpui::TestAppContext) {
        let store = crate::tests::store(cx);
        let next = |cx: &mut gpui::TestAppContext| store.read_with(cx, |s, _| s.state.now(crate::text::now()).next);
        let before = next(cx);
        assert!(before.len() >= 2, "{before:?}");
        let mut wanted = before.clone();
        let id = wanted.remove(0);
        wanted.push(id);
        let order = |cx: &mut gpui::TestAppContext| {
            let mut all = Vec::new();
            for id in &before {
                let one = store.read_with(cx, |s, cx| s.call(Request::Get { id: *id }, cx));
                let Ok(Reply::Download(d)) = cx.foreground_executor().block_test(one) else {
                    panic!("it is gone");
                };
                all.push(d);
            }
            all.sort_by_key(|d| d.position);
            all.iter().map(|d| d.id).collect::<Vec<_>>()
        };
        store.update(cx, |s, cx| s.put(id, 99, cx));
        cx.run_until_parked();
        assert_eq!(order(cx), wanted);
        let last = before[before.len() - 1];
        store.update(cx, |s, cx| s.put(last, 0, cx));
        cx.run_until_parked();
        assert_eq!(order(cx)[wanted.len() - 2..], [last, id]);
    }

    #[gpui::test]
    fn a_range_grows_and_shrinks_from_where_it_began(cx: &mut gpui::TestAppContext) {
        let store = crate::tests::store(cx);
        store.update(cx, |s, cx| {
            let seen: Vec<i64> = s.state.downloads.keys().copied().take(6).collect();
            let of = |ids: &[usize]| ids.iter().map(|i| seen[*i]).collect::<BTreeSet<_>>();
            s.choose(seen[2], cx);
            s.choose_to(seen[3], &seen, cx);
            s.choose_to(seen[4], &seen, cx);
            assert_eq!((s.chosen.clone(), s.focus), (of(&[2, 3, 4]), Some(seen[4])));
            s.choose_to(seen[1], &seen, cx);
            assert_eq!(s.chosen, of(&[1, 2]));
        });
    }
}
