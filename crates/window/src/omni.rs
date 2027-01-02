//! Search and address field.

use qldm_language::{n, t};
use std::path::PathBuf;

use gpui::{
    App, Context, Entity, EventEmitter, IntoElement, KeyDownEvent, Render, Role, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use qldm_ipc::{NewDownload, Reply, Request, Which};

use crate::acts::{Act, Wish};
use crate::kit::{icon, one_line};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::state::fits;
use crate::store::{Began, Page, Store};
use crate::text::{self, Kind};

#[derive(Clone, Debug)]
enum Does {
    Download(Vec<String>),
    Read(PathBuf),
    LookFor(String),
    Links(String),
    Options(String),
    Show(i64),
    /// Helps with the download of another device, given by the link of its invitation.
    Help(String),
    Helping,
    Ask(Request),
    Limit(u32),
    Custom,
    Go(Page),
}

#[derive(Clone, Debug)]
struct Item {
    icon: &'static str,
    words: String,
    more: String,
    does: Does,
}

pub struct Omni {
    store: Entity<Store>,
    input: Entity<InputState>,
    picked: usize,
    open: bool,
    _news: Subscription,
}

pub struct Left;

impl EventEmitter<Left> for Omni {}

const MOST: usize = 10;

fn items(typed: &str, store: &Store) -> Vec<Item> {
    let item = |icon, words: String, more: String, does| Item {
        icon,
        words,
        more,
        does,
    };
    if let Some(link) = text::invitation(typed) {
        return vec![item(
            "crew",
            t!("Help with a download of another device").into(),
            text::host(link),
            Does::Help(link.to_owned()),
        )];
    }
    let links = text::addresses(typed);
    if let Some(file) = text::torrent_file(typed) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return vec![item(
            "open",
            t!("Open torrent").into(),
            text::shown(&name),
            Does::Read(file),
        )];
    }
    if let [link] = &links[..]
        && text::is_magnet(link)
    {
        let name = text::shown(&text::name_in(link));
        return vec![match known(store, link) {
            Some(id) => item("list", t!("Already in the list").into(), name, Does::Show(id)),
            None => item("download", t!("Download torrent").into(), name, Does::Download(links)),
        }];
    }
    if let [link] = &links[..]
        && let Some(many) = text::numbered(link)
    {
        let name = |link: Option<&String>| text::shown(&text::name_in(link.map_or("", |l| l)));
        let (first, last) = (name(many.first()), name(many.last()));
        return vec![item(
            "list",
            n!(many.len(), "Download 1 file", "Download {n} files"),
            t!("{first} to {last}"),
            Does::Download(many),
        )];
    }
    if let [link] = &links[..] {
        let get = item(
            "download",
            t!("Download").into(),
            link.clone(),
            Does::Download(links.clone()),
        );
        let look = item(
            "film",
            t!("Find videos on this page").into(),
            text::host(link),
            Does::LookFor(link.clone()),
        );
        let grab = item(
            "link",
            t!("List the links on this page").into(),
            text::host(link),
            Does::Links(link.clone()),
        );
        let options = item(
            "settings",
            t!("Download with options…").into(),
            t!("Name, sign-in, checksum").into(),
            Does::Options(link.clone()),
        );
        let mut all = if text::is_video_page(link) {
            vec![look, get, grab, options]
        } else if link.starts_with("ftp:") {
            vec![get, options]
        } else {
            vec![get, look, grab, options]
        };
        let known = store.state.downloads.values().find(|d| d.url == *link);
        if let Some(d) = known.filter(|d| d.state != qldm_ipc::State::Done) {
            let name = text::shown(&text::name(d));
            all.insert(
                0,
                item("list", t!("Already in the list").into(), name, Does::Show(d.id)),
            );
        }
        return all;
    }
    if !links.is_empty() {
        let hosts: std::collections::BTreeSet<String> = links.iter().map(|l| text::host(l)).collect();
        let hosts = hosts.into_iter().collect::<Vec<_>>().join(", ");
        return vec![item(
            "download",
            n!(links.len(), "Download 1 file", "Download {n} files"),
            hosts,
            Does::Download(links),
        )];
    }
    let words = typed.trim().to_lowercase();
    let mut all = Vec::new();
    if let Some(limit) = words.strip_prefix("limit").and_then(text::rate) {
        let what = if limit == 0 {
            t!("No speed limit").into()
        } else {
            t!("Limit speed to {}", text::speed(limit.into()))
        };
        all.push(item("limit", what, String::new(), Does::Limit(limit)));
    }
    let commands = [
        ("pause", t!("Pause all"), "stop", Does::Ask(Request::Pause(Which::All))),
        (
            "play",
            t!("Resume all"),
            "start continue",
            Does::Ask(Request::Resume(Which::All)),
        ),
        (
            "limit",
            t!("No speed limit"),
            "remove speed limit none unlimited",
            Does::Limit(0),
        ),
        (
            "limit",
            t!("Limit speed to 1 MB/s"),
            "speed limit",
            Does::Limit(1 << 20),
        ),
        (
            "limit",
            t!("Limit speed to 2 MB/s"),
            "speed limit",
            Does::Limit(2 << 20),
        ),
        (
            "limit",
            t!("Limit speed to 5 MB/s"),
            "speed limit",
            Does::Limit(5 << 20),
        ),
        ("limit", t!("Custom speed limit…"), "speed limit", Does::Custom),
        (
            "add",
            t!("New download with options…"),
            "add name password checksum connections",
            Does::Options(String::new()),
        ),
        (
            "settings",
            t!("Open settings"),
            "options storage folder",
            Does::Go(Page::Settings),
        ),
        (
            "close",
            t!("Clear completed downloads"),
            "clear clean",
            Does::Ask(Request::ClearFinished),
        ),
        ("crew", t!("Help other devices"), "cooperative download", Does::Helping),
        ("download", t!("Go to Downloads"), "", Does::Go(Page::Now)),
        ("ok", t!("Go to Completed"), "files finished", Does::Go(Page::Library)),
    ];
    let suits = |(_, name, also, _): &(&str, &str, &str, Does)| {
        let known = format!("{name} {also}").to_lowercase();
        words
            .split_whitespace()
            .all(|w| known.split_whitespace().any(|k| k.starts_with(w)))
    };
    if !words.is_empty() {
        let mut found: Vec<_> = store.state.downloads.values().filter(|d| fits(d, &words)).collect();
        found.sort_by_key(|d| {
            (
                d.state == qldm_ipc::State::Done,
                std::cmp::Reverse(d.finished_at.unwrap_or(d.added_at)),
            )
        });
        for d in found.into_iter().take(MOST - 2) {
            let name = text::name(d);
            let state = match d.state {
                qldm_ipc::State::Done => text::when(d.finished_at.unwrap_or(d.added_at), text::now()),
                _ => text::percent(d).unwrap_or_default(),
            };
            all.push(item(
                Kind::of_download(d).icon(),
                text::shown(&name),
                state,
                Does::Show(d.id),
            ));
        }
    }
    let commands = commands
        .into_iter()
        .filter(suits)
        .take(if words.is_empty() { MOST } else { 5 });
    all.extend(commands.map(|(icon, name, _, does)| item(icon, name.into(), String::new(), does)));
    all.truncate(MOST);
    all
}

impl Omni {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hint = t!("Paste a link, search, or enter a command");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let news = cx.subscribe_in(
            &input,
            window,
            |this: &mut Omni, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.picked = 0;
                    this.open = true;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.run(window, cx),
                InputEvent::Focus => {
                    this.open = true;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.open = false;
                    cx.notify();
                }
            },
        );
        Omni {
            store,
            input,
            picked: 0,
            open: false,
            _news: news,
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        self.open = true;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn fill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.input.update(cx, |i, cx| i.set_value(line, window, cx));
        self.focus(window, cx);
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.open = false;
        cx.emit(Left);
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value();
        let Some(item) = items(&typed, self.store.read(cx)).into_iter().nth(self.picked) else {
            return;
        };
        self.clear(window, cx);
        self.store.update(cx, |s, cx| match item.does {
            Does::Download(links) => add(s, links, cx),
            Does::Read(file) => read_torrent(s, file, cx),
            Does::Links(link) => cx.emit(Wish::Links(link)),
            Does::LookFor(link) => cx.emit(Wish::Video(link)),
            Does::Options(link) => cx.emit(Wish::Options(link)),
            Does::Show(id) => {
                let done = s
                    .state
                    .downloads
                    .get(&id)
                    .is_some_and(|d| d.state == qldm_ipc::State::Done);
                s.go(if done { Page::Library } else { Page::Now }, cx);
                s.open_details(id, cx);
            }
            Does::Help(link) => s.ask(
                Request::Help { link, mobile: false },
                cx,
                |s, answer, cx| match answer {
                    Ok(_) => cx.emit(Wish::Helping),
                    Err(e) => s.say(e, None, cx),
                },
            ),
            Does::Helping => cx.emit(Wish::Helping),
            Does::Ask(request) => s.tell(request, cx),
            Does::Limit(limit) => s.set("rate_limit", limit.into(), cx),
            Does::Custom => cx.emit(Wish::Ask(Act::Limit, Vec::new())),
            Does::Go(page) => s.go(page, cx),
        });
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let count = items(&self.input.read(cx).value(), self.store.read(cx)).len();
        match e.keystroke.key.as_str() {
            "down" => self.picked = (self.picked + 1) % count.max(1),
            "up" => self.picked = (self.picked + count.max(1) - 1) % count.max(1),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

pub fn known(store: &Store, magnet: &str) -> Option<i64> {
    let hash = text::magnet_hash(magnet)?;
    let same = |d: &&qldm_ipc::Download| d.torrent.as_ref().is_some_and(|t| t.hash == hash);
    store.state.downloads.values().find(same).map(|d| d.id)
}

pub fn read_torrent(store: &mut Store, file: PathBuf, cx: &mut Context<Store>) {
    store.ask(Request::ReadTorrent(file), cx, |store, answer, cx| match answer {
        Ok(Reply::Contents(torrent)) => add(store, vec![torrent.link], cx),
        Ok(_) => {}
        Err(e) => store.say(t!("Invalid torrent file: {e}."), None, cx),
    });
}

pub fn add(store: &mut Store, links: Vec<String>, cx: &mut Context<Store>) {
    if links.len() > 1 {
        cx.emit(Wish::Several(links));
        return;
    }
    if let Some(id) = links.first().and_then(|l| known(store, l)) {
        let asks = store.state.downloads[&id].asks;
        cx.emit(if asks {
            Wish::Ask(Act::Decide, vec![id])
        } else {
            Wish::Details(id)
        });
        return;
    }
    for url in links {
        let new = NewDownload {
            url,
            ask: true,
            ..Default::default()
        };
        store.ask(Request::Add(Box::new(new)), cx, |store, answer, cx| match answer {
            Ok(Reply::Download(d)) => {
                let (id, asks) = (d.id, d.asks);
                store.learn(*d, cx);
                if asks {
                    cx.emit(Wish::Ask(Act::Decide, vec![id]));
                } else {
                    store.choose(id, cx);
                    cx.emit(Began(id));
                }
            }
            Ok(_) => {}
            Err(e) => store.say(e, None, cx),
        });
    }
}

impl Render for Omni {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let typed = self.input.read(cx).value();
        let items = if self.open {
            items(&typed, self.store.read(cx))
        } else {
            Vec::new()
        };
        let picked = self.picked;
        let ground = match l.glass {
            true => l.bg,
            false if l.dark => l.up2,
            false => l.up,
        };
        let keys: SharedString = if cfg!(target_os = "macos") { "⌘ K" } else { "Ctrl K" }.into();
        let row = |(i, item): (usize, Item)| {
            let on = i == picked;
            div()
                .id(("item", i))
                .role(Role::ListBoxOption)
                .aria_label(format!("{} {}", item.words, item.more))
                .aria_selected(on)
                .row()
                .items_center()
                .gap(px(12.))
                .h(px(40.))
                .px(px(12.))
                .rounded(px(8.))
                .when(on, |d| d.bg(l.up2))
                .cursor_pointer()
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.picked != i {
                        this.picked = i;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.picked = i;
                        this.run(window, cx);
                    }),
                )
                .child(icon(item.icon, 20., if on { l.ink } else { l.dim }))
                .child(
                    one_line(item.words)
                        .flex_none()
                        .max_w(px(330.))
                        .font_weight(gpui::FontWeight::MEDIUM),
                )
                .child(one_line(item.more).flex_1().text_color(l.dim))
        };
        div()
            .relative()
            .w_full()
            .max_w(px(560.))
            .on_key_down(cx.listener(|this, e, _, cx| this.key(e, cx)))
            .child(
                div()
                    .id("field")
                    .row()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(12.))
                    .rounded(l.capsule(9.))
                    .rim(&l)
                    .bg(ground)
                    .border_1()
                    .border_color(if self.open { l.faint } else { gpui::transparent_black() })
                    .child(icon("find", 16., l.dim))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.input).appearance(false).text_size(px(13.)).px(px(0.))),
                    )
                    .when(typed.is_empty(), |d| {
                        d.child(div().flex_none().text_size(px(12.)).text_color(l.dim).child(keys))
                    }),
            )
            .when(!items.is_empty(), |d| {
                d.child(
                    gpui::deferred(
                        crate::now::floating(cx)
                            .id("items")
                            .role(Role::ListBox)
                            .aria_label(t!("Suggestions"))
                            .absolute()
                            .top(px(42.))
                            .left_0()
                            .right_0()
                            .p(px(6.))
                            .body()
                            .children(items.into_iter().enumerate().map(row)),
                    )
                    .with_priority(2),
                )
            })
    }
}

pub fn pasted(cx: &App) -> Option<String> {
    cx.read_from_clipboard()
        .and_then(|c| c.text())
        .filter(|t| !t.trim().is_empty() && t.len() < 200_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn what_is_typed_is_understood(cx: &mut gpui::TestAppContext) {
        let store = crate::tests::store(cx);
        store.read_with(cx, |s, _| {
            let first = |typed: &str| items(typed, s).into_iter().next().map(|i| i.does);
            assert!(matches!(first("https://a.org/x.zip"), Some(Does::Download(l)) if l.len() == 1));
            assert!(matches!(first("https://youtu.be/abc"), Some(Does::LookFor(_))));
            assert!(
                matches!(first("https://a.org/x.zip https://a.org/y.zip"), Some(Does::Download(l)) if l.len() == 2)
            );
            let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Tide+tables";
            let all = items(magnet, s);
            assert_eq!((all.len(), text::shown("Tide tables")), (1, all[0].more.clone()));
            assert!(matches!(&all[0].does, Does::Download(l) if l[0] == magnet));
            if cfg!(windows) {
                assert!(matches!(first("\"D:\\a b.torrent\""), Some(Does::Read(_))));
            }
            assert!(matches!(first("limit 2"), Some(Does::Limit(l)) if l == 2 << 20));
            assert!(matches!(first("pause"), Some(Does::Ask(Request::Pause(Which::All)))));
            assert!(matches!(first("ubuntu"), Some(Does::Show(_))));
            assert!(items("nothing has this name", s).is_empty());
            let offered: Vec<String> = items("", s).into_iter().map(|i| i.words).collect();
            for name in ["No speed limit", "Limit speed to 2 MB/s", "Custom speed limit…"] {
                assert!(offered.iter().any(|o| o == name), "{offered:?}");
            }
            assert!(matches!(first("limit none"), Some(Does::Limit(0))));
        });
    }
}
