//! Actions for downloads, used by menus, buttons and shortcuts.

use gpui::{App, ClipboardItem, Context, Entity, EventEmitter, Pixels, Point, Window};
use qldm_ipc::torrent::Sharing;
use qldm_ipc::{Download, Place, Reply, Request, State as Doing, Which};
use qldm_language::t;

use crate::kit::Button;
use crate::state::State;
use crate::store::Store;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    Reveal,
    Play,
    Inside,
    Pause,
    Resume,
    Decide,
    First,
    Up,
    Down,
    Last,
    Settle,
    Limit,
    Readdress,
    SignIn,
    Cooperate,
    Page,
    Copy,
    Share,
    Keep,
    Again,
    Details,
    Remove,
    Delete,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Open => t!("Open"),
            Act::Reveal => t!("Show in folder"),
            Act::Play => t!("Play"),
            Act::Inside => t!("Show contents…"),
            Act::Pause => t!("Pause"),
            Act::Resume => t!("Resume"),
            Act::Decide => t!("Confirm…"),
            Act::First => t!("Move to top"),
            Act::Up => t!("Move up"),
            Act::Down => t!("Move down"),
            Act::Last => t!("Move to bottom"),
            Act::Settle => t!("Rename or move…"),
            Act::Limit => t!("Speed limit…"),
            Act::Readdress => t!("Update link…"),
            Act::SignIn => t!("Sign in…"),
            Act::Cooperate => t!("Cooperative download…"),
            Act::Page => t!("Open source page"),
            Act::Copy => t!("Copy link"),
            Act::Share => t!("Start seeding"),
            Act::Keep => t!("Stop seeding"),
            Act::Again => t!("Download again"),
            Act::Details => t!("Details"),
            Act::Remove => t!("Remove from list"),
            Act::Delete => t!("Delete file"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Act::Open => "open",
            Act::Reveal | Act::Settle => "folder",
            Act::Play => "watch",
            Act::Inside => "zip",
            Act::Pause => "pause",
            Act::Resume => "play",
            Act::Decide => "ask",
            Act::First => "first",
            Act::Up => "up",
            Act::Down => "down",
            Act::Last => "last",
            Act::Limit => "limit",
            Act::Readdress => "link",
            Act::SignIn => "key",
            Act::Cooperate => "crew",
            Act::Page => "net",
            Act::Copy => "copy",
            Act::Share => "share",
            Act::Keep => "stop",
            Act::Again => "again",
            Act::Details => "info",
            Act::Remove => "close",
            Act::Delete => "remove",
        }
    }
}

pub fn offered(state: &State, ids: &[i64]) -> Vec<Vec<Act>> {
    let all: Vec<&Download> = ids.iter().filter_map(|id| state.downloads.get(id)).collect();
    if all.is_empty() {
        return Vec::new();
    }
    let every = |f: &dyn Fn(&Download) -> bool| all.iter().all(|d| f(d));
    let some = |f: &dyn Fn(&Download) -> bool| all.iter().any(|d| f(d));
    let one = all.len() == 1;
    let done = |d: &Download| d.state == Doing::Done;
    let there = |d: &Download| done(d) && !state.missing.contains(&d.id);
    let mut groups = vec![Vec::new(); 4];
    let mut add = |group: usize, when: bool, act: Act| {
        if when {
            groups[group].push(act);
        }
    };
    add(0, one && some(&|d| d.asks), Act::Decide);
    add(0, one && every(&there), Act::Open);
    add(0, one && every(&there), Act::Reveal);
    add(0, one && every(&can_play), Act::Play);
    add(0, some(&can_pause), Act::Pause);
    add(0, some(&can_resume), Act::Resume);
    add(0, one && every(&has_contents), Act::Inside);
    let shared = |d: &Download| sharing(d).is_some();
    let torrent = |d: &Download| d.torrent.is_some();
    add(0, one && every(&|d| there(d) && torrent(d) && !shared(d)), Act::Share);
    add(0, one && every(&shared), Act::Keep);
    add(0, one && every(&|d| done(d) && !torrent(d)), Act::Again);
    let waits = one && every(&|d| d.state == Doing::Queued);
    for act in [Act::First, Act::Up, Act::Down, Act::Last] {
        add(1, waits, act);
    }
    add(2, one && !every(&|d| d.asks || d.moving), Act::Settle);
    add(2, one && !every(&done), Act::Limit);
    let stands = |d: &Download| {
        matches!(d.state, Doing::Paused | Doing::Failed | Doing::Queued) && d.video.is_none() && d.torrent.is_none()
    };
    add(2, one && every(&stands), Act::Readdress);
    let asks_who = |d: &Download| matches!(text::trouble(d).1, text::Remedy::SignIn);
    add(
        2,
        one && every(&|d| stands(d) && d.error.is_some() && asks_who(d)),
        Act::SignIn,
    );
    add(2, one && !every(&done), Act::Cooperate);
    add(2, one && every(&|d| page_of(d).is_some()), Act::Page);
    add(2, true, Act::Copy);
    add(2, one, Act::Details);
    add(3, true, Act::Remove);
    add(3, every(&there), Act::Delete);
    groups.retain(|g| !g.is_empty());
    groups
}

pub fn sharing(d: &Download) -> Option<Sharing> {
    d.torrent.as_ref().and_then(|t| t.sharing)
}

/// The icon and name of the button that shows or hides the downloads of a playlist
pub fn unfolding(is_open: bool) -> (&'static str, &'static str) {
    match is_open {
        true => ("up", t!("Hide videos")),
        false => ("down", t!("Show videos")),
    }
}

/// Shows or hides the downloads of the playlist with this address.
pub fn unfold(store: &Entity<Store>, url: &str, first: i64, is_open: bool) -> Button {
    let (arrow, label) = unfolding(is_open);
    let (store, url) = (store.clone(), url.to_owned());
    Button::icon_only(("unfold", first as usize), arrow, label)
        .height(28.)
        .on_click(move |_, _, cx| store.update(cx, |s, cx| s.unfold(&url, cx)))
}

pub fn can_pause(d: &Download) -> bool {
    let shared = sharing(d).is_some_and(|s| s != Sharing::Paused);
    shared || matches!(d.state, Doing::Running | Doing::Queued) && !d.moving
}

pub fn can_resume(d: &Download) -> bool {
    if sharing(d) == Some(Sharing::Paused) {
        return true;
    }
    matches!(d.state, Doing::Paused | Doing::Failed) || (d.state == Doing::Queued && d.error.is_some())
}

/// Whether the file can be played while it is downloaded. Completed files are opened instead, except for the
/// videos of a torrent with several files.
pub fn can_play(d: &Download) -> bool {
    match (&d.torrent, d.state) {
        (Some(t), Doing::Done) => t.folder && t.plays,
        (Some(t), Doing::Running) => t.plays && !d.asks,
        (None, Doing::Running) => d.video.is_none() && qldm_ipc::play::media_type(&text::name(d)).is_some(),
        _ => false,
    }
}

/// Whether single files can be downloaded from the archive.
pub fn has_contents(d: &Download) -> bool {
    let is_web = d.url.starts_with("https://") || d.url.starts_with("http://");
    let is_file = d.video.is_none() && d.torrent.is_none() && d.state != Doing::Done;
    is_web && is_file && qldm_ipc::archive::is_archive(&text::name(d))
}

/// Whether other devices can load parts of the file.
/// Why other devices cannot load parts of a download
pub fn unshared(d: &Download) -> Option<&'static str> {
    if d.video.is_some() || d.torrent.is_some() {
        return Some(t!(
            "Videos and torrents cannot be downloaded together with other devices yet."
        ));
    }
    (d.resumable == Some(false)).then(|| t!("The server does not support partial downloads."))
}

pub fn page_of(d: &Download) -> Option<&str> {
    let page = if d.video.as_ref().is_some_and(|v| v.member.is_none()) {
        Some(d.url.as_str())
    } else {
        d.page.as_deref()
    };
    page.filter(|p| p.starts_with("https://") || p.starts_with("http://"))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Menu(Point<Pixels>, Vec<i64>),
    Main,
    Details(i64),
    Ask(Act, Vec<i64>),
    Several(Vec<String>),
    /// The links on a page
    Links(String),
    Images(String),
    /// The files in the archive of a download
    Archive(i64),
    /// Invites other devices to a download.
    Crew(i64),
    /// The downloads of other devices
    Helping,
    Options(String),
    Video(String),
    Welcome,
    Ending,
    Visitor,
    Invited,
    Connect,
}

impl EventEmitter<Wish> for Store {}

impl Store {
    pub fn put(&mut self, id: i64, to: usize, cx: &mut Context<Self>) {
        let mut next = self.state.beside(id);
        let before = next.clone();
        next.retain(|n| *n != id);
        next.insert(to.min(next.len()), id);
        if next == before || !before.contains(&id) {
            return;
        }
        let priority = |id: &i64| self.state.downloads.get(id).map(|d| d.priority);
        let after = next.iter().skip_while(|n| **n != id).nth(1);
        let to = match after.filter(|n| priority(n) == priority(&id)) {
            Some(after) => Place::Before(*after),
            None => Place::Last,
        };
        self.tell(Request::Move { id, to }, cx);
    }

    pub fn act(&mut self, act: Act, ids: Vec<i64>, cx: &mut Context<Self>) {
        let first = ids.first().and_then(|id| self.state.downloads.get(id)).cloned();
        let Some(d) = first else { return };
        let which = Which::Ids(ids.clone());
        let place = |to| Request::Move { id: d.id, to };
        match act {
            Act::Open | Act::Reveal => {
                let Some(file) = d.file.clone() else { return };
                if !file.exists() {
                    self.state.missing.insert(d.id);
                    self.say(
                        t!("{} was moved or deleted.", text::name(&self.state.downloads[&d.id])),
                        None,
                        cx,
                    );
                } else if act == Act::Open && text::is_torrent_file(&d) {
                    crate::omni::read_torrent(self, file, cx);
                } else if act == Act::Open {
                    cx.open_with_system(&file);
                } else {
                    cx.reveal_path(&file);
                }
            }
            Act::Share | Act::Keep => {
                let on = act == Act::Share;
                self.tell(Request::Share { id: d.id, on }, cx);
            }
            Act::Play => self.play(d.id, None, cx),
            Act::Inside => cx.emit(Wish::Archive(d.id)),
            Act::Pause => self.tell(Request::Pause(which), cx),
            Act::Resume => self.tell(Request::Resume(which), cx),
            Act::First => self.tell(place(Place::First), cx),
            Act::Up | Act::Down => {
                let next = self.state.beside(d.id);
                if let Some(at) = next.iter().position(|id| *id == d.id) {
                    let to = if act == Act::Up { at.saturating_sub(1) } else { at + 1 };
                    self.put(d.id, to, cx);
                }
            }
            Act::Last => self.tell(place(Place::Last), cx),
            Act::Page => {
                if let Some(page) = page_of(&d) {
                    cx.open_url(page);
                }
            }
            Act::Copy => {
                let urls = ids
                    .iter()
                    .filter_map(|id| self.state.downloads.get(id))
                    .map(|d| d.url.as_str());
                let urls: Vec<&str> = urls.collect();
                cx.write_to_clipboard(ClipboardItem::new_string(urls.join("\n")));
                self.say(
                    if urls.len() == 1 {
                        t!("Link copied.")
                    } else {
                        t!("Links copied.")
                    },
                    None,
                    cx,
                );
            }
            Act::Again => {
                let new = qldm_ipc::NewDownload {
                    url: d.url,
                    dir: Some(d.dir),
                    referer: d.page,
                    category: d.category,
                    video: d.video,
                    // The folder of the download is already the one of the playlist.
                    list: d.list.map(|l| qldm_ipc::video::InList { folder: false, ..l }),
                    ..Default::default()
                };
                self.tell(Request::Add(Box::new(new)), cx);
            }
            Act::Cooperate => cx.emit(Wish::Crew(d.id)),
            Act::Details => cx.emit(Wish::Details(d.id)),
            Act::Decide | Act::Settle | Act::Limit | Act::Readdress | Act::SignIn | Act::Remove | Act::Delete => {
                cx.emit(Wish::Ask(act, ids));
            }
        }
    }

    /// Plays a download, or the file at a position of a torrent.
    pub fn play(&mut self, id: i64, file: Option<usize>, cx: &mut Context<Self>) {
        self.ask(Request::Play { id, file }, cx, |store, answer, cx| match answer {
            Ok(Reply::Play(address)) => {
                let name = text::name_in(&address);
                store.let_system(cx, move |s| s.play(&address, &name));
            }
            Ok(_) => {}
            Err(e) => store.say(e, None, cx),
        });
    }

    pub fn main_act(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(d) = self.state.downloads.get(&id) else { return };
        let act = match d.state {
            _ if d.asks => Act::Decide,
            Doing::Done => Act::Open,
            _ => Act::Details,
        };
        self.act(act, vec![id], cx);
    }

    pub fn menu(&mut self, id: i64, at: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.chosen.contains(&id) {
            self.choose(id, cx);
        }
        cx.emit(Wish::Menu(at, self.chosen.iter().copied().collect()));
    }
}

pub fn doing(
    store: &gpui::Entity<Store>,
    act: Act,
    id: i64,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let store = store.clone();
    move |_, _, cx| store.update(cx, |s, cx| s.act(act, vec![id], cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Demo;

    #[test]
    fn only_what_makes_sense_is_offered() {
        let mut state = State::default();
        state.take(Demo::new().changes(true));
        let find = |state: &State, doing| state.downloads.values().find(|d| d.state == doing).unwrap().id;
        let flat = |state: &State, ids: &[i64]| offered(state, ids).concat();
        let done = find(&state, Doing::Done);
        let acts = flat(&state, &[done]);
        assert!(
            [Act::Open, Act::Reveal, Act::Again, Act::Delete]
                .iter()
                .all(|a| acts.contains(a))
        );
        assert!(
            ![Act::Pause, Act::Resume, Act::Limit, Act::First, Act::Cooperate]
                .iter()
                .any(|a| acts.contains(a))
        );
        state.missing.insert(done);
        let acts = flat(&state, &[done]);
        assert!(!acts.contains(&Act::Open) && !acts.contains(&Act::Delete) && acts.contains(&Act::Again));
        let (running, failed) = (find(&state, Doing::Running), find(&state, Doing::Failed));
        assert!(flat(&state, &[running]).contains(&Act::Cooperate));
        let all = || state.downloads.values();
        assert!(all().any(|d| unshared(d).is_none()));
        assert!(all().all(|d| d.video.is_none() || unshared(d).is_some()));
        let acts = flat(&state, &[running]);
        assert!(acts.contains(&Act::Pause) && acts.contains(&Act::Cooperate));
        let acts = flat(&state, &[failed]);
        assert!(
            [Act::Resume, Act::Readdress, Act::Page]
                .iter()
                .all(|a| acts.contains(a))
        );
        assert_eq!(
            flat(&state, &[running, failed]),
            [Act::Pause, Act::Resume, Act::Copy, Act::Remove]
        );
        assert!(offered(&state, &[999]).is_empty());
    }

    #[test]
    fn only_web_pages_are_opened() {
        let mut state = State::default();
        state.take(Demo::new().changes(true));
        let d = state.downloads.values_mut().find(|d| d.page.is_some()).unwrap();
        assert!(page_of(d).is_some());
        d.page = Some("file:///C:/Windows/System32/calc.exe".into());
        assert_eq!(page_of(d), None);
    }
}
