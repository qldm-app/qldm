//! The *Settings* page.

use qldm_language::{n, t};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, Render, Role, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::slider::{Slider, SliderEvent, SliderState};
use qldm_ipc::video::Component;
use qldm_ipc::{
    Adapter, Ask, Category, Device, Leftover, Partner, ReleaseStep, Reply, Request, WorkPlace, is_host_and_port,
    usual_categories,
};
use qldm_system::browsers::{Browser, Family, family};
use qldm_system::disks::{Room, root};
use qldm_system::prefs::{Accent, After, Prefs, Theme};
use qldm_system::shell;
use serde_json::{Value, json};

use crate::combo::{self, combo, count};
use crate::kit::{self, Button, Says, chip, field, icon, option, para, pick, pick_among, switch};
use crate::look::{self, Type, look};
use crate::side::Side as _;
use crate::small::limit_name;
use crate::store::{Page, Store};
use crate::system::Document;
use crate::text;

mod backup;
pub mod devices;
mod network;

use network::{ProxyForm, SiteForm};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Downloads,
    Asking,
    Storage,
    Network,
    Videos,
    Torrents,
    Browsers,
    Devices,
    Appearance,
    Notifications,
    About,
}

fn sections() -> [(Section, &'static str, &'static str); 11] {
    [
        (Section::Downloads, t!("General"), "settings"),
        (Section::Asking, t!("Confirmation"), "ask"),
        (Section::Storage, t!("Storage"), "disk"),
        (Section::Network, t!("Network"), "net"),
        (Section::Videos, t!("Videos"), "film"),
        (Section::Torrents, t!("Torrents"), "share"),
        (Section::Browsers, t!("Browsers"), "prog"),
        (Section::Devices, t!("Other devices"), "phone"),
        (Section::Appearance, t!("Appearance"), "eye"),
        (Section::Notifications, t!("Notifications"), "bell"),
        (Section::About, t!("About"), "info"),
    ]
}

type Change = Box<dyn FnOnce(&mut Vec<Category>)>;

const WIDE: f32 = 820.;
const MB: u64 = 1 << 20;

pub struct SettingsPage {
    store: Entity<Store>,
    pub section: Section,
    scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    leftovers: Vec<Leftover>,
    looking: bool,
    rooms: BTreeMap<PathBuf, Room>,
    autostart: bool,
    opens_torrents: bool,
    browsers: Result<Vec<Browser>, String>,
    extension: Option<PathBuf>,
    guide: Option<&'static str>,
    components: Vec<Component>,
    editing: Option<(usize, Entity<InputState>, Entity<InputState>)>,
    adapters: Vec<Adapter>,
    devices: Vec<Device>,
    partners: Vec<Partner>,
    /// The connected device whose name is being changed
    renaming: Option<(devices::Known, Entity<InputState>, Subscription)>,
    /// The address of this computer that was chosen for other devices
    address: Option<String>,
    proxy: Option<ProxyForm>,
    site: Option<SiteForm>,
    watching: bool,
    transparency: Entity<SliderState>,
    _news: [Subscription; 2],
}

fn line(
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let l = look(cx);
    let (title, text): (SharedString, SharedString) = (title.into(), text.into());
    let said = if text.is_empty() {
        title.clone()
    } else {
        format!("{title}. {text}").into()
    };
    div()
        .row()
        .items_center()
        .gap(px(20.))
        .max_w(px(WIDE))
        .px(px(16.))
        .py(px(12.))
        .border_t_1()
        .border_color(l.line)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .read_as(said)
                .child(div().text_size(px(14.)).strong().child(para(title)))
                .when(!text.is_empty(), |d| d.child(div().text_color(l.dim).child(para(text)))),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

fn group(name: &'static str, cx: &App) -> AnyElement {
    div()
        .id(name)
        .role(Role::Heading)
        .aria_label(name)
        .aria_level(2)
        .max_w(px(WIDE))
        .px(px(16.))
        .pt(px(26.))
        .pb(px(8.))
        .strong()
        .text_color(look(cx).dim)
        .child(name)
        .into_any_element()
}

fn words(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .max_w(px(WIDE))
        .px(px(16.))
        .pb(px(12.))
        .text_color(look(cx).dim)
        .says(text)
        .into_any_element()
}

fn endings(typed: &str) -> Vec<String> {
    let split = |c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.');
    let all = typed.split(split).filter(|e| !e.is_empty());
    all.map(str::to_lowercase).collect()
}

fn report(store: &Store) -> String {
    let s = &store.state.settings;
    let count = |state| store.state.downloads.values().filter(|d| d.state == state).count();
    let mut errors: Vec<&str> = store
        .state
        .downloads
        .values()
        .filter_map(|d| d.error.as_deref())
        .collect();
    errors.sort();
    errors.dedup();
    let mut lines = vec![
        t!(
            "QLDM {} on {} {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        t!(
            "Downloads: {} running, {} queued, {} paused, {} failed, {} completed",
            count(qldm_ipc::State::Running),
            count(qldm_ipc::State::Queued),
            count(qldm_ipc::State::Paused),
            count(qldm_ipc::State::Failed),
            count(qldm_ipc::State::Done)
        ),
        t!(
            "Active {}, connections {}, per server {}, limit {}, temp folder {:?}, confirmation {:?}",
            s.max_active,
            s.connections,
            s.connections_per_host,
            s.rate_limit,
            s.work,
            s.ask
        ),
    ];
    let harmless = |e: &&str| !e.contains(['/', '\\']);
    lines.extend(errors.into_iter().filter(harmless).take(10).map(|e| t!("Error: {e}")));
    lines.join("\n")
}

impl SettingsPage {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |this: &mut Self, store, cx| {
            if store.read(cx).page == Page::Settings {
                if let Some(section) = store.update(cx, |s, _| s.section.take()) {
                    this.show(section, cx);
                }
                this.watch(cx);
                cx.notify();
            }
        });
        let percent = f32::from(store.read(cx).prefs.transparency);
        let transparency = cx.new(|_| SliderState::new().max(100.).step(5.).default_value(percent));
        let slid = cx.subscribe_in(&transparency, window, |this, _, event, window, cx| {
            let (SliderEvent::Change(to) | SliderEvent::Release(to)) = event;
            let to = to.end() as u8;
            // Shown while the slider moves, saved when it is released
            if matches!(event, SliderEvent::Release(_)) {
                this.store.update(cx, |s, cx| s.prefer(|p| p.transparency = to, cx));
            }
            let mut prefs = this.store.read(cx).prefs.clone();
            prefs.transparency = to;
            look::choose(&prefs, window.appearance(), cx);
        });
        let mut this = SettingsPage {
            store: store.clone(),
            section: Section::Downloads,
            scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            leftovers: Vec::new(),
            looking: false,
            rooms: BTreeMap::new(),
            autostart: false,
            opens_torrents: false,
            browsers: Ok(Vec::new()),
            extension: None,
            guide: None,
            components: Vec::new(),
            editing: None,
            adapters: Vec::new(),
            devices: Vec::new(),
            partners: Vec::new(),
            renaming: None,
            address: None,
            proxy: None,
            site: None,
            watching: false,
            transparency,
            _news: [news, slid],
        };
        if let Some(section) = store.update(cx, |s, _| s.section.take()) {
            this.show(section, cx);
        }
        if store.read(cx).page == Page::Settings {
            this.watch(cx);
        }
        this
    }

    pub fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        (self.section, self.looking, self.editing) = (section, false, None);
        self.proxy = None;
        self.site = None;
        self.renaming = None;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.look_around(cx);
        cx.notify();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.watching, true) {
            return;
        }
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            loop {
                let go_on = this.update(cx, |this: &mut Self, cx| {
                    this.watching = this.store.read(cx).page == Page::Settings;
                    if this.watching {
                        this.look_around(cx);
                    }
                    this.watching
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
    }

    fn look_around(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Devices {
            self.ask_for_devices(cx);
        }
        let store = self.store.read(cx);
        let system = store.system.clone();
        let roots = self.roots(cx);
        let section = self.section;
        let seen = cx.background_spawn(async move {
            let browsers = (section == Section::Browsers).then(|| (system.browsers(), system.extension()));
            let autostart = (section == Section::Downloads).then(|| system.autostart());
            let torrents = (section == Section::Torrents).then(|| system.opens_torrents());
            let rooms = (section == Section::Storage).then(|| {
                let room = |r: PathBuf| system.room(&r).map(|room| (r, room));
                roots.into_iter().filter_map(room).collect()
            });
            (browsers, autostart, rooms, torrents)
        });
        let request = match section {
            Section::Storage => Some(Request::Leftovers),
            Section::Torrents | Section::Devices => Some(Request::Adapters),
            Section::About => Some(Request::Components),
            _ => None,
        };
        let answer = request.map(|r| store.call(r, cx));
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let (browsers, autostart, rooms, torrents) = seen.await;
            let answer = match answer {
                Some(a) => a.await.ok(),
                None => None,
            };
            let _ = this.update(cx, |this: &mut Self, cx| {
                let mut news = false;
                let mut put = |changed: bool| news |= changed;
                if let Some((browsers, extension)) = browsers {
                    put(this.browsers != browsers || this.extension != extension);
                    (this.browsers, this.extension) = (browsers, extension);
                }
                if let Some(on) = autostart {
                    put(this.autostart != on);
                    this.autostart = on;
                }
                if let Some(ours) = torrents {
                    put(this.opens_torrents != ours);
                    this.opens_torrents = ours;
                }
                if let Some(rooms) = rooms {
                    put(this.rooms != rooms);
                    this.rooms = rooms;
                }
                match answer {
                    Some(Reply::Leftovers(all)) => {
                        put(this.leftovers != all);
                        this.leftovers = all;
                    }
                    Some(Reply::Adapters(all)) => {
                        put(this.adapters != all);
                        this.adapters = all;
                    }
                    Some(Reply::Components(all)) => {
                        put(this.components != all);
                        this.components = all;
                    }
                    _ => {}
                }
                if news {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn roots(&self, cx: &App) -> Vec<PathBuf> {
        let store = self.store.read(cx);
        let settings = &store.state.settings;
        let mut dirs = vec![store.usual_folder()];
        dirs.extend(settings.categories.iter().map(|c| c.dir.clone()));
        dirs.extend(
            settings
                .work_dir
                .clone()
                .filter(|_| settings.work == WorkPlace::OneFolder),
        );
        dirs.extend(store.state.downloads.values().filter_map(|d| d.work.clone()));
        let mut roots: Vec<PathBuf> = dirs.iter().filter_map(|d| root(d)).collect();
        roots.sort();
        roots.dedup();
        roots
    }

    fn set(&self, name: &'static str) -> impl Fn(Value, &mut App) + Clone + 'static {
        let store = self.store.clone();
        move |value, cx| store.update(cx, |s, cx| s.set(name, value, cx))
    }

    fn prefer(&self) -> impl Fn(fn(&mut Prefs, bool), bool, &mut App) + Clone + 'static {
        let store = self.store.clone();
        move |change, on, cx| store.update(cx, |s, cx| s.prefer(|p| change(p, on), cx))
    }

    fn wish(
        &self,
        title: &'static str,
        text: &'static str,
        on: bool,
        change: fn(&mut Prefs, bool),
        cx: &App,
    ) -> AnyElement {
        let prefer = self.prefer();
        line(
            title,
            text,
            switch(title, title, on, cx, move |on, _, cx| prefer(change, on, cx)),
            cx,
        )
    }

    fn number(
        &self,
        name: &'static str,
        title: &'static str,
        text: &'static str,
        (now, values): (u32, &[u32]),
        (say, read): (
            impl Fn(u32) -> String + 'static,
            impl Fn(&str) -> Result<u32, String> + 'static,
        ),
        cx: &App,
    ) -> AnyElement {
        let set = self.set(name);
        let set = move |value: u32, cx: &mut App| set(value.into(), cx);
        line(title, text, combo(name, title, (now, values), say, read, set), cx)
    }

    fn folder(&self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static) {
        let answer = cx.prompt_for_paths(kit::one_folder());
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let Ok(Ok(Some(mut dirs))) = answer.await else { return };
            let _ = this.update(cx, |this: &mut Self, cx| {
                if let Some(dir) = dirs.pop() {
                    then(this, dir, cx);
                }
            });
        })
        .detach();
    }

    fn change(&self, name: &str, value: Value, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.set(name, value, cx));
    }

    fn downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = self.store.read(cx);
        let (s, prefs) = (store.state.settings.clone(), store.prefs.clone());
        let usual = store.usual_folder();
        let change = cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
            this.folder(cx, |this, dir, cx| this.change("download_dir", json!(dir), cx));
        });
        let me = cx.entity();
        let at_start = text::by_system(t!("Start with Windows"), t!("Start at login"));
        let start = switch("autostart", at_start, self.autostart, cx, move |on, _, cx| {
            me.update(cx, |this, cx| {
                this.autostart = on;
                this.store
                    .update(cx, |s, cx| s.let_system(cx, move |s| s.set_autostart(on)));
                cx.notify();
            });
        });
        let folder = Button::new("download-dir", t!("Change…")).height(30.).on_click(change);
        let language = self.language(cx);
        let mut all = vec![
            language,
            line(
                t!("Default folder"),
                text::shown(&usual.display().to_string()),
                folder,
                cx,
            ),
            self.number(
                "max_active",
                t!("Maximum active downloads"),
                t!("Further downloads are queued. Browser downloads start immediately."),
                (s.max_active, &[1, 2, 3, 4, 5, 8, 10, 20]),
                (|n| n.to_string(), count(1..=50, "1")),
                cx,
            ),
            line(
                at_start,
                t!("Starts minimized to the tray and resumes unfinished downloads."),
                start,
                cx,
            ),
            self.wish(
                t!("Keep running when the window is closed"),
                t!("Quit from the tray icon. When off, closing the window pauses all downloads."),
                prefs.close_to_tray,
                |p, on| p.close_to_tray = on,
                cx,
            ),
        ];
        let (set, categories) = (self.set("categories"), usual_categories(&usual));
        let sort = switch(
            "sort",
            t!("Categories"),
            !s.categories.is_empty(),
            cx,
            move |on, _, cx| set(if on { json!(categories) } else { json!([]) }, cx),
        );
        all.push(group(t!("Categories"), cx));
        all.push(line(
            t!("Save files to category folders"),
            t!("The folder can be changed for each download."),
            sort,
            cx,
        ));
        for (i, c) in s.categories.iter().enumerate() {
            all.push(self.category(i, c, window, cx));
        }
        if !s.categories.is_empty() {
            let dir = usual;
            let add = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                let mut all = this.store.read(cx).state.settings.categories.clone();
                all.push(Category {
                    name: t!("New").into(),
                    dir: dir.clone(),
                    extensions: Vec::new(),
                });
                this.change("categories", json!(all), cx);
                this.edit(all.len() - 1, window, cx);
            });
            let add = Button::new("add-type", t!("Add category"))
                .icon("add")
                .quiet()
                .on_click(add);
            all.push(div().pt(px(6.)).row().child(add).into_any_element());
        }
        all.extend(self.backup(cx));
        all
    }

    fn edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.store.read(cx).state.settings.categories.get(i).cloned() else {
            return;
        };
        let input = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let (name, ends) = (input(c.name, window, cx), input(c.extensions.join(" "), window, cx));
        name.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        self.editing = Some((i, name, ends));
        cx.notify();
    }

    fn category(&self, i: usize, c: &Category, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let at = move |this: &mut Self, cx: &mut Context<Self>, change: Change| {
            let mut all = this.store.read(cx).state.settings.categories.clone();
            if i < all.len() {
                change(&mut all);
                this.change("categories", json!(all), cx);
            }
        };
        let row = div()
            .row()
            .items_center()
            .gap(px(12.))
            .max_w(px(WIDE))
            .px(px(16.))
            .py(px(7.))
            .border_t_1()
            .border_color(l.line);
        if let Some((_, name, ends)) = self.editing.as_ref().filter(|(e, ..)| *e == i) {
            let (to_name, to_ends) = (name.clone(), ends.clone());
            let save = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                let name = to_name.read(cx).value().trim().to_owned();
                let ends = endings(&to_ends.read(cx).value());
                this.editing = None;
                let put = move |all: &mut Vec<Category>| (all[i].name, all[i].extensions) = (name, ends);
                at(this, cx, Box::new(put));
                cx.notify();
            });
            return row
                .child(field(t!("Category name"), name, window, cx).w(px(180.)).flex_none())
                .child(field(t!("File extensions"), ends, window, cx).flex_1().min_w_0())
                .child(Button::new("save-type", t!("Save")).key().on_click(save))
                .into_any_element();
        }
        let edit = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| this.edit(i, window, cx));
        let folder = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.folder(cx, move |this, dir, cx| {
                at(this, cx, Box::new(move |all: &mut Vec<Category>| all[i].dir = dir));
            });
        });
        let remove = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            at(this, cx, Box::new(move |all: &mut Vec<Category>| drop(all.remove(i))));
        });
        row.child(
            div()
                .w(px(110.))
                .flex_none()
                .truncate()
                .strong()
                .child(text::shown(&c.name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(l.dim)
                .child(c.extensions.join(", ")),
        )
        .child(
            div().max_w(px(260.)).child(
                Button::new(("type-dir", i), crate::folder::short_name(&c.dir))
                    .icon("folder")
                    .plain_text()
                    .height(30.)
                    .on_click(folder),
            ),
        )
        .child(
            Button::icon_only(("type-edit", i), "edit", t!("Edit category"))
                .height(30.)
                .on_click(edit),
        )
        .child(
            Button::icon_only(("type-remove", i), "close", t!("Remove category"))
                .height(30.)
                .on_click(remove),
        )
        .into_any_element()
    }

    fn asking(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = self.store.read(cx);
        let (s, prefs) = (store.state.settings.clone(), store.prefs.clone());
        let when = |ask: Ask, title: &'static str, text: &'static str| {
            let set = self.set("ask");
            option(title, title, text, s.ask == ask, cx, move |_, cx| set(json!(ask), cx))
                .max_w(px(WIDE))
                .into_any_element()
        };
        let mut all = vec![
            when(
                Ask::Always,
                t!("Always"),
                t!("Confirm the name and folder of every browser download."),
            ),
            when(
                Ask::New,
                t!("New sites and file types only"),
                t!("Known combinations are saved to the previously selected folder."),
            ),
            when(
                Ask::Large,
                t!("Large files only"),
                t!("Smaller files are saved to the default folder."),
            ),
            when(
                Ask::Never,
                t!("Never"),
                t!("All files are saved to the default or category folder."),
            ),
            div().h(px(14.)).into_any_element(),
        ];
        if s.ask == Ask::Large {
            let set = self.set("ask_above");
            let pick = combo(
                "ask_above",
                t!("Size threshold"),
                (s.ask_above, &[MB, 10 * MB, 50 * MB, 100 * MB, 500 * MB, 1024 * MB]),
                text::size,
                combo::size,
                move |v, cx| set(json!(v), cx),
            );
            all.push(line(
                t!("Size threshold"),
                t!("Files of unknown size also require confirmation."),
                pick,
                cx,
            ));
        }
        let set = self.set("fetch_while_asking");
        let fetch = switch(
            "fetch",
            t!("Download while waiting for confirmation"),
            s.fetch_while_asking > 0,
            cx,
            move |on, _, cx| set(json!(if on { 256 * MB } else { 0 }), cx),
        );
        all.push(line(
            t!("Download while waiting for confirmation"),
            t!("Keeps one-time links from expiring. Pauses at 256 MB until you confirm."),
            fetch,
            cx,
        ));
        let store = self.store.clone();
        let afters = [
            (After::Progress, t!("Small progress window")),
            (After::Window, t!("Download window")),
            (After::Nothing, t!("Nothing")),
            (After::Main, t!("Main window")),
        ];
        let name = |a: After| afters.iter().find(|(b, _)| *b == a).map_or("", |(_, n)| n);
        let choices = afters.iter().map(|(a, n)| ((*n).into(), *a == prefs.after)).collect();
        let after = pick(
            "after",
            t!("After confirming"),
            name(prefs.after),
            choices,
            cx,
            move |i, _, cx| store.update(cx, |s, cx| s.prefer(|p| p.after = afters[i].0, cx)),
        );
        all.push(line(t!("After confirming"), "", after, cx));
        let store = self.store.clone();
        let ends = [t!("Completion window"), t!("System notification"), t!("Nothing")];
        let now = match (prefs.notify_finished, prefs.finished_card) {
            (false, _) => 2,
            (_, true) => 0,
            _ => 1,
        };
        let choices = ends.iter().enumerate().map(|(i, n)| ((*n).into(), i == now)).collect();
        let done = pick(
            "finished",
            t!("When completed"),
            ends[now],
            choices,
            cx,
            move |i, _, cx| {
                store.update(cx, |s, cx| {
                    s.prefer(|p| (p.notify_finished, p.finished_card) = (i != 2, i == 0), cx)
                })
            },
        );
        all.push(line(t!("When completed"), "", done, cx));
        all.push(group(t!("Exceptions"), cx));
        if s.ask_except.is_empty() {
            all.push(words(
                t!("Select “Don't ask again for” when confirming a download to add an exception."),
                cx,
            ));
        }
        for (i, e) in s.ask_except.iter().enumerate() {
            let files = match &e.extension {
                Some(end) => t!("{end} files"),
                None => t!("All files").into(),
            };
            let from = e.site.as_ref().map_or(t!("any site").into(), |s| text::shown(s));
            let to = match &e.dir {
                Some(d) => t!("Save to {}", text::shown(&d.display().to_string())),
                None => t!("Save to the default folder").into(),
            };
            let remove = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                let mut all = this.store.read(cx).state.settings.ask_except.clone();
                if i < all.len() {
                    all.remove(i);
                    this.change("ask_except", json!(all), cx);
                }
            });
            let remove = Button::new(("except", i), t!("Remove")).height(30.).on_click(remove);
            all.push(line(t!("{files} from {from}"), to, remove, cx));
        }
        all
    }

    fn storage(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let s = store.state.settings.clone();
        let in_work = |drive: &PathBuf| -> u64 {
            let open = store
                .state
                .downloads
                .values()
                .filter(|d| d.state != qldm_ipc::State::Done);
            let here = open.filter(|d| d.work.as_ref().and_then(|w| root(w)).as_ref() == Some(drive));
            here.map(|d| d.done).sum()
        };
        let drives: Vec<_> = self
            .rooms
            .iter()
            .map(|(drive, room)| {
                let work = in_work(drive);
                let part = |bytes: u64| (bytes as f32 / room.total.max(1) as f32).clamp(0., 1.);
                let used = part(room.total.saturating_sub(room.free + work));
                let bar = |width: f32, colour| {
                    div()
                        .h_full()
                        .flex_none()
                        .w(gpui::relative(width))
                        .rounded(px(2.5))
                        .bg(colour)
                };
                let busy = if work > 0 { part(work).max(0.012) } else { 0. };
                let name = drive.display().to_string();
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .p(px(16.))
                    .rounded(l.round(12.))
                    .rim(&l)
                    .bg(l.up)
                    .child(div().strong().child(t!("Drive {}", name.trim_end_matches(['\\', '/']))))
                    .child(
                        div()
                            .row()
                            .gap(px(2.))
                            .h(px(9.))
                            .mt(px(10.))
                            .mb(px(8.))
                            .overflow_hidden()
                            .child(bar(used * 0.98, l.faint.opacity(0.45)))
                            .when(busy > 0., |d| d.child(bar(busy, l.colours[0])))
                            .child(div().h_full().flex_1().rounded(px(2.5)).bg(l.track)),
                    )
                    .child(div().text_color(l.dim).child(t!(
                        "{} in use, {} free",
                        text::size(work),
                        text::size(room.free)
                    )))
            })
            .collect();
        let me = cx.entity().downgrade();
        let place = |work: WorkPlace, title: &'static str, text: &'static str| {
            let (set, me) = (self.set("work"), me.clone());
            let known = s.work_dir.is_some();
            option(title, title, text, s.work == work, cx, move |_, cx| {
                if work == WorkPlace::OneFolder && !known {
                    let _ = me.update(cx, |this, cx| this.choose_work_dir(cx));
                } else {
                    set(json!(work), cx)
                }
            })
            .max_w(px(WIDE))
            .into_any_element()
        };
        let mut all = vec![
            div()
                .row()
                .flex_wrap()
                .gap(px(14.))
                .max_w(px(WIDE))
                .mb(px(14.))
                .children(drives)
                .into_any_element(),
            place(
                WorkPlace::SameDrive,
                t!("Same drive as the destination"),
                t!("Completed files are moved instantly, without copying."),
            ),
            place(
                WorkPlace::OneFolder,
                t!("Custom folder"),
                t!("Files for other drives are copied on completion and temporarily need twice the space."),
            ),
            place(
                WorkPlace::Destination,
                t!("Destination folder"),
                t!("Uses a hidden subfolder of the destination."),
            ),
            div().h(px(14.)).into_any_element(),
        ];
        if let Some(dir) = s.work_dir.as_ref().filter(|_| s.work == WorkPlace::OneFolder) {
            let change = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| this.choose_work_dir(cx));
            let change = Button::new("work-dir", t!("Change…")).height(30.).on_click(change);
            let text = t!("{}. Applies to new downloads.", dir.display());
            all.push(line(t!("Temporary folder"), text, change, cx));
        }
        all.push(self.number(
            "keep_leftovers",
            t!("Keep leftover files"),
            t!("Files of downloads that are still in the list are never deleted."),
            (s.keep_leftovers, &[0, 7, 30, 90]),
            (
                |n| match n {
                    0 => t!("Always").into(),
                    n => n!(n, "1 day", "{n} days"),
                },
                count(0..=3650, t!("Always")),
            ),
            cx,
        ));
        let size: u64 = self.leftovers.iter().map(|f| f.size).sum();
        let (said, some) = match self.leftovers.len() {
            0 => (t!("None.").into(), false),
            n => (n!(n, "1 item, {}.", "{n} items, {}.", text::size(size)), true),
        };
        let look_at = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.looking = !this.looking;
            cx.notify();
        });
        let label = if self.looking { t!("Hide") } else { t!("Review…") };
        let button = Button::new("leftovers", label).disabled(!some).on_click(look_at);
        all.push(line(t!("Leftover files"), said, button, cx));
        if self.looking && some {
            let rows = self.leftovers.clone();
            all.extend(rows.iter().enumerate().map(|(i, f)| self.leftover(i, f, cx)));
            let folders: Vec<PathBuf> = rows.into_iter().map(|f| f.folder).collect();
            let delete = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.clean(Request::RemoveLeftovers(folders.clone()), cx);
            });
            let button = Button::new("delete-leftovers", t!("Delete all")).on_click(delete);
            all.push(div().px(px(16.)).pt(px(10.)).row().child(button).into_any_element());
        }
        all
    }

    fn leftover(&self, i: usize, f: &Leftover, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let (back, gone) = (f.folder.clone(), f.folder.clone());
        let adopt = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.clean(Request::Adopt(back.clone()), cx);
        });
        let delete = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.clean(Request::RemoveLeftovers(vec![gone.clone()]), cx);
        });
        div()
            .row()
            .items_center()
            .gap(px(12.))
            .max_w(px(WIDE))
            .ps(px(32.))
            .pe(px(16.))
            .py(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(crate::kit::one_line(text::shown(&f.name))),
            )
            .child(div().flex_none().text_color(l.dim).child(format!(
                "{}, {}",
                text::size(f.size),
                text::when(f.since, text::now())
            )))
            .child(
                Button::new(("adopt", i), t!("Restore to list"))
                    .height(30.)
                    .on_click(adopt),
            )
            .child(
                Button::new(("delete", i), t!("Delete"))
                    .quiet()
                    .height(30.)
                    .on_click(delete),
            )
            .into_any_element()
    }

    fn clean(&mut self, request: Request, cx: &mut Context<Self>) {
        let done = self.store.read(cx).call(request, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let done = done.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                if let Err(e) = done {
                    this.store.update(cx, |s, cx| s.say(e, None, cx));
                }
                this.look_around(cx);
            });
        })
        .detach();
    }

    fn choose_work_dir(&mut self, cx: &mut Context<Self>) {
        self.folder(cx, |this, dir, cx| {
            this.change("work_dir", json!(dir), cx);
            this.change("work", json!(WorkPlace::OneFolder), cx);
        });
    }

    fn videos(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let last = self.store.read(cx).prefs.video.clone();
        let rules = crate::video::rules();
        let now = last.as_ref().map_or("1080p".into(), crate::video::taken_name);
        let choices = rules
            .iter()
            .map(|(n, r)| (n.clone().into(), last.as_ref() == Some(r)))
            .collect();
        let to = self.store.clone();
        let quality = pick(
            "video-quality",
            t!("Preferred quality"),
            now,
            choices,
            cx,
            move |i, _, cx| {
                let taken = rules[i].1.clone();
                to.update(cx, |s, cx| s.prefer(|p| p.video = Some(taken), cx));
            },
        );
        let (title, set) = (t!("Chapters and cover"), self.set("chapters_and_cover"));
        let on = self.store.read(cx).state.settings.chapters_and_cover;
        let extra = switch("chapters-and-cover", title, on, cx, move |on, _, cx| set(on.into(), cx));
        vec![
            line(
                t!("Preferred quality"),
                t!("The last selected quality is remembered."),
                quality,
                cx,
            ),
            line(
                title,
                t!("Added to videos and audio files if the site provides them."),
                extra,
                cx,
            ),
        ]
    }

    /// The switch for torrents over a VPN only, with the VPN in use.
    fn vpn(&self, s: &qldm_ipc::Settings, cx: &App) -> AnyElement {
        let title = t!("Only with VPN");
        let found = match &s.torrent_adapter {
            Some(name) => self.adapters.iter().find(|a| a.name == *name),
            None => self.adapters.iter().find(|a| a.vpn),
        };
        let says = match (s.torrent_vpn, found) {
            (false, _) => {
                t!("Torrents wait until a VPN is connected, and stop when it is disconnected. Other downloads are not affected.")
                    .to_owned()
            }
            (true, Some(a)) => t!("Connected: {}", text::shown(&a.name)),
            (true, None) => t!("No VPN is connected. Torrents wait.").into(),
        };
        let store = self.store.clone();
        let set = move |on: bool, _: &mut Window, cx: &mut App| {
            let changes = match on {
                true => json!({ "torrent_vpn": true }),
                // The adapter of the VPN would otherwise stay required.
                false => json!({ "torrent_vpn": false, "torrent_adapter": null }),
            };
            let changes = changes.as_object().cloned().unwrap_or_default();
            store.update(cx, |s, cx| s.set_all(changes, cx));
        };
        line(title, says, switch("torrent_vpn", title, s.torrent_vpn, cx, set), cx)
    }

    fn adapter(&self, now: Option<&str>, vpn: bool, cx: &App) -> AnyElement {
        let any = match vpn {
            true => t!("Detected automatically"),
            false => t!("Any"),
        };
        let mut choices: Vec<(Option<String>, SharedString)> = vec![(None, any.into())];
        for a in &self.adapters {
            let shown = format!("{} ({})", text::shown(&a.name), a.address);
            choices.push((Some(a.name.clone()), shown.into()));
        }
        if let Some(name) = now.filter(|n| !self.adapters.iter().any(|a| a.name == *n)) {
            let shown = t!("{} (not connected)", text::shown(name));
            choices.push((Some(name.to_owned()), shown.into()));
        }
        let chosen = choices.iter().find(|(name, _)| name.as_deref() == now);
        let shown = chosen.map(|(_, shown)| shown.clone()).unwrap_or_default();
        let all = choices.iter().map(|(name, s)| (s.clone(), name.as_deref() == now));
        let (all, set) = (all.collect(), self.set("torrent_adapter"));
        let title = match vpn {
            true => t!("VPN adapter"),
            false => t!("Network adapter"),
        };
        line(
            title,
            match vpn {
                true => t!("Select the adapter of your VPN if it is not detected."),
                false => t!("Torrents use only this adapter, and wait while it is not connected."),
            },
            pick("torrent_adapter", title, shown, all, cx, move |i, _, cx| {
                set(json!(choices[i].0), cx)
            }),
            cx,
        )
    }

    fn torrents(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.store.read(cx).state.settings.clone();
        const M: u32 = MB as u32;
        let (share, let_in, encrypt) = (self.set("share"), self.set("let_in"), self.set("encrypt"));
        let mut lines = vec![
            words(
                t!(
                    "Torrents upload data to other peers while downloading. As with every torrent client, other peers can see your IP address. To hide it, use a VPN or a proxy."
                ),
                cx,
            ),
            line(
                t!("Seed completed torrents"),
                t!("Seeding can also be started or stopped for each torrent."),
                switch("share", t!("Seed completed torrents"), s.share, cx, move |on, _, cx| {
                    share(on.into(), cx)
                }),
                cx,
            ),
        ];
        lines.insert(1, self.vpn(&s, cx));
        lines.insert(2, self.adapter(s.torrent_adapter.as_deref(), s.torrent_vpn, cx));
        if s.share {
            let say = |ratio: f64| match ratio {
                0. => t!("No limit").to_owned(),
                1. => "1.0".into(),
                r if r * 10. == (r * 10.).round() => format!("{r:.1}"),
                r => r.to_string(),
            };
            let set = self.set("share_ratio");
            let title = t!("Seed ratio limit");
            let set = move |ratio: f64, cx: &mut App| set(ratio.into(), cx);
            lines.push(line(
                title,
                t!("Seeding stops when uploaded data reaches this multiple of the torrent size."),
                combo(
                    "share_ratio",
                    title,
                    (s.share_ratio, &[0.0, 0.5, 1.0, 1.5, 2.0, 3.0]),
                    say,
                    combo::ratio,
                    set,
                ),
                cx,
            ));
        }
        lines.push(self.number(
            "upload_limit",
            t!("Upload limit"),
            t!("Applies to all torrents combined."),
            (s.upload_limit, &[0, M / 10, M / 4, M / 2, M, 2 * M, 5 * M]),
            (limit_name, combo::speed),
            cx,
        ));
        lines.push(line(
            t!("Encrypt connections"),
            t!("Avoids throttling by some networks. Falls back to unencrypted if a peer does not support it."),
            switch("encrypt", t!("Encrypt connections"), s.encrypt, cx, move |on, _, cx| {
                encrypt(on.into(), cx)
            }),
            cx,
        ));
        lines.extend(self.torrent_proxy(s.torrent_proxy.as_deref(), window, cx));
        lines.push(line(
            t!("Allow incoming connections"),
            match s.torrent_proxy {
                Some(_) => t!("Not possible while a proxy is used."),
                None => text::by_system(
                    t!("Improves the connection to peers. Windows may ask for firewall access."),
                    t!("Improves the connection to peers. If a firewall is active, it must allow the port."),
                ),
            },
            switch(
                "let_in",
                t!("Allow incoming connections"),
                s.let_in,
                cx,
                move |on, _, cx| let_in(on.into(), cx),
            ),
            cx,
        ));
        if s.let_in {
            lines.push(self.number(
                "torrent_port",
                t!("Port"),
                t!("Needed only for manual port forwarding."),
                (s.torrent_port.into(), &[0, 6881, 51413]),
                (
                    |port| {
                        if port == 0 {
                            t!("Automatic").into()
                        } else {
                            port.to_string()
                        }
                    },
                    count(0..=65535, t!("Automatic")),
                ),
                cx,
            ));
        }
        let store = self.store.clone();
        let choose = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            store.update(cx, |s, cx| s.let_system(cx, |system| system.choose_for_torrents()));
        };
        let (says, button) = match self.opens_torrents {
            true => (
                t!("QLDM is the default app."),
                text::by_system(t!("Windows settings…"), t!("Set again")),
            ),
            false => (t!("QLDM is not the default app."), t!("Set as default…")),
        };
        lines.push(line(
            t!("Magnet links and .torrent files"),
            says,
            Button::new("choose-torrents", button).on_click(choose),
            cx,
        ));
        lines
    }

    fn browsers(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = look(cx).clone();
        let browsers = match &self.browsers {
            Ok(b) => b.iter().filter(|b| b.installed).cloned().collect::<Vec<_>>(),
            Err(e) => return vec![words(e.clone(), cx)],
        };
        let mut all = Vec::new();
        if browsers.iter().any(|b| !b.registered) {
            let repair = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.store.update(cx, |s, cx| s.let_system(cx, |s| s.set_up_browsers()));
            });
            let repair = Button::new("repair", t!("Repair")).key().on_click(repair);
            let why = t!("The browsers use another copy of QLDM, or none.");
            all.push(line(t!("Browser integration is not registered"), why, repair, cx));
        }
        if browsers.is_empty() {
            all.push(words(
                t!("No supported browser was found. QLDM works with Firefox and all browsers based on Chromium or Firefox."),
                cx,
            ));
        }
        for b in &browsers {
            let open = self.guide == Some(b.name);
            let (name, state) = (
                b.name,
                match b.seen {
                    Some(at) => t!("Connected, last used {}", text::when(at as i64, text::now())),
                    None => t!("Not connected").into(),
                },
            );
            let toggle = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.guide = if open { None } else { Some(name) };
                cx.notify();
            });
            let label = match (open, b.store.is_some()) {
                (true, _) => t!("Hide"),
                (false, true) => t!("Set up manually"),
                (false, false) => t!("Set up"),
            };
            let button = Button::new(name, label).about(name).height(30.);
            let button = if (b.seen.is_none() && b.store.is_none()) || open {
                button
            } else {
                button.quiet()
            };
            let control = div()
                .row()
                .items_center()
                .gap(px(12.))
                .when(b.seen.is_some(), |d| d.child(icon("ok", 20., l.colours[1])))
                .when(b.seen.is_none() && b.store.is_some(), |d| {
                    let store = self.store.clone();
                    let add = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        store.update(cx, |s, cx| s.let_system(cx, move |s| s.open_browser(name)));
                    };
                    d.child(
                        Button::new(("add", name.len()), t!("Add extension"))
                            .about(name)
                            .key()
                            .height(30.)
                            .on_click(add),
                    )
                })
                .child(button.on_click(toggle));
            all.push(line(name, state, control, cx));
            if open {
                all.push(self.steps(b, cx));
            }
        }
        all.push(words("", cx));
        all.push(words(
            t!("To exclude a site, open it and click the extension icon."),
            cx,
        ));
        all
    }

    fn steps(&self, b: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let firefox = family(b.name) == Family::Firefox;
        let copy = |id: &'static str, label: &'static str, text: String| {
            let store = self.store.clone();
            Button::new(id, label).height(28.).on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                store.update(cx, |s, cx| s.say(t!("Copied."), None, cx));
            })
        };
        let path = self
            .extension
            .as_ref()
            .map(|e| if firefox { e.join("manifest.json") } else { e.clone() });
        let path = path.map(|p| p.display().to_string());
        let (name, store) = (b.name, self.store.clone());
        let open = Button::new("open-browser", t!("Open {name}"))
            .height(28.)
            .on_click(move |_, _, cx| store.update(cx, |s, cx| s.let_system(cx, move |s| s.open_browser(name))));
        let mut steps: Vec<(String, Option<AnyElement>)> = vec![(
            t!("Open {name} and go to {}.", b.page),
            Some(
                div()
                    .row()
                    .gap(px(8.))
                    .child(copy("copy-page", t!("Copy address"), b.page.into()))
                    .child(open)
                    .into_any_element(),
            ),
        )];
        if !firefox {
            steps.push((t!("Turn on “Developer mode”.").into(), None));
        }
        let how = if firefox {
            t!("Click “Load Temporary Add-on…” and select")
        } else {
            t!("Click “Load unpacked” and select")
        };
        steps.push(match &path {
            Some(p) => (
                format!("{how} {p}"),
                Some(copy("copy-path", t!("Copy path"), p.clone()).into_any_element()),
            ),
            None => (t!("The extension folder is missing. Reinstall QLDM.").into(), None),
        });
        steps.push((t!("The status above changes to “Connected”.").into(), None));
        let why = match firefox {
            true => t!("Firefox removes temporary add-ons when it closes."),
            false if b.store.is_some() => t!("Only needed if the browser cannot use its store."),
            false => t!("The extension is not available in the browser's store yet."),
        };
        div()
            .max_w(px(WIDE))
            .px(px(16.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_color(l.dim).says(why))
            .children(steps.into_iter().enumerate().map(|(i, (text, buttons))| {
                div()
                    .row()
                    .gap(px(12.))
                    .child(
                        div()
                            .row()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded_full()
                            .bg(l.up2)
                            .text_size(px(12.))
                            .child((i + 1).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().says(text))
                            .children(buttons.map(|b| div().row().pt(px(6.)).child(b))),
                    )
            }))
            .into_any_element()
    }

    fn language(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.clone();
        let now = store.read(cx).prefs.language.clone();
        let mut all: Vec<_> = qldm_language::ALL.iter().collect();
        all.sort_by_key(|l| (!l.is_translated(), l.name.to_lowercase()));
        let ready = 1 + all.iter().filter(|l| l.is_translated()).count();
        let codes: Vec<Option<String>> = [None]
            .into_iter()
            .chain(all.iter().map(|l| Some(l.code.into())))
            .collect();
        let system = format!("{} ({})", t!("System default"), qldm_language::of_system().name);
        let names = [system].into_iter().chain(all.iter().map(|l| match l.is_translated() {
            true => l.name.to_owned(),
            false => t!("{language} (coming soon)", language = l.name),
        }));
        let choices: Vec<_> = names
            .zip(&codes)
            .map(|(name, code)| (name.into(), *code == now))
            .collect();
        let chosen = choices
            .iter()
            .find(|(_, on)| *on)
            .or(choices.first())
            .map(|(name, _): &(gpui::SharedString, bool)| name.clone());
        let pick = pick_among(
            "language",
            t!("Language"),
            chosen.unwrap_or_default(),
            (choices, ready),
            cx,
            move |i, window, cx| {
                let code = codes[i].clone();
                store.update(cx, |s, cx| s.prefer(|p| p.language = code, cx));
                look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
            },
        );
        line(
            t!("Language"),
            t!("Translated by machine. Corrections are welcome on GitHub."),
            pick,
            cx,
        )
    }

    fn appearance(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = self.store.read(cx).prefs.clone();
        let themes = [
            (Theme::System, t!("System default")),
            (Theme::Light, t!("Light")),
            (Theme::Paper, t!("Paper|a warm light theme")),
            (Theme::Dark, t!("Dark")),
            (Theme::Midnight, t!("Midnight|a dark blue theme")),
            (Theme::Black, t!("Black")),
        ];
        let glass = match look::glass_allowed(cx) {
            true if look::can_blur() => {
                t!("Makes the windows translucent and blurs what is behind them. Works with all themes.")
            }
            true => t!("Makes the content of the windows look like glass. Works with all themes."),
            false => text::by_system(
                t!("Not available now: transparency effects are turned off in Windows, or battery saver is on."),
                t!("Not available now: the power saver is on."),
            ),
        };
        let store = self.store.clone();
        let chips = themes.map(|(theme, name)| {
            let store = self.store.clone();
            chip(name, name, prefs.theme == theme, cx, move |_, window, cx| {
                store.update(cx, |s, cx| s.prefer(|p| p.theme = theme, cx));
                look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
            })
        });
        let l = look(cx).clone();
        let accents = Accent::ALL.map(|accent| {
            let store = self.store.clone();
            let color = look::Look::new(l.theme, accent).key;
            let name = match accent {
                Accent::Orange => t!("Orange"),
                Accent::Yellow => t!("Yellow"),
                Accent::Red => t!("Red"),
                Accent::Pink => t!("Pink"),
                Accent::Violet => t!("Violet"),
                Accent::Blue => t!("Blue"),
                Accent::Teal => t!("Teal"),
                Accent::Green => t!("Green"),
            };
            kit::swatch(name, color, prefs.accent == accent, cx, move |window, cx| {
                store.update(cx, |s, cx| s.prefer(|p| p.accent = accent, cx));
                look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
            })
        });
        let transparency = l.glass.then(|| {
            let slider = Slider::new(&self.transparency)
                .accessibility_label(t!("Transparency"))
                .bg(l.key)
                .text_color(gpui::white());
            let percent = format!("{} %", self.transparency.read(cx).value().end());
            line(
                t!("Transparency"),
                t!("Lower values make the glass more solid. Above 50 %, text can be hard to read on some backgrounds."),
                div()
                    .row()
                    .items_center()
                    .gap(px(14.))
                    .child(div().w(px(200.)).child(slider))
                    .child(div().w(px(44.)).text_end().child(percent)),
                cx,
            )
        });
        let mut all = vec![
            line(
                t!("Theme"),
                "",
                div().row().flex_wrap().justify_end().gap(px(7.)).children(chips),
                cx,
            ),
            line(
                t!("Accent color"),
                t!("The color of buttons and switches."),
                div().row().gap(px(4.)).children(accents),
                cx,
            ),
            line(
                t!("Glass effect"),
                glass,
                switch(
                    t!("Glass effect"),
                    t!("Glass effect"),
                    prefs.glass,
                    cx,
                    move |on, window, cx| {
                        store.update(cx, |s, cx| s.prefer(|p| p.glass = on, cx));
                        look::choose(&store.read(cx).prefs.clone(), window.appearance(), cx);
                    },
                ),
                cx,
            ),
        ];
        all.extend(transparency);
        all.extend([
            self.wish(
                t!("Reduce motion"),
                text::by_system(
                    t!("Turns off animations. Also applied when Windows requests it or battery saver is on."),
                    t!("Turns off animations. Also applied when the desktop requests it or the power saver is on."),
                ),
                prefs.less_motion,
                |p, on| p.less_motion = on,
                cx,
            ),
            self.wish(
                t!("Compact rows"),
                t!("Shows more downloads at once."),
                prefs.compact,
                |p, on| p.compact = on,
                cx,
            ),
        ]);
        if qldm_system::places::has_corner() {
            all.push(self.wish(
                t!("Mini window"),
                match cfg!(windows) {
                    true => t!("A small window in front of others that shows the speed. Links can be dropped on it."),
                    false => t!("A small window in front of others that shows the speed."),
                },
                prefs.mini,
                |p, on| p.mini = on,
                cx,
            ));
        }
        all
    }

    fn notifications(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.store.read(cx).prefs.clone();
        vec![
            self.wish(
                t!("Download completed"),
                t!("The style is set under Confirmation."),
                p.notify_finished,
                |p, on| p.notify_finished = on,
                cx,
            ),
            self.wish(
                t!("Download failed"),
                "",
                p.notify_failed,
                |p, on| p.notify_failed = on,
                cx,
            ),
            self.wish(
                t!("Browser download added"),
                t!("Only for downloads that need no confirmation."),
                p.notify_started,
                |p, on| p.notify_started = on,
                cx,
            ),
            self.wish(t!("Play a sound"), "", p.sound, |p, on| p.sound = on, cx),
            self.sound(&p, cx),
            self.wish(
                t!("Mute in full-screen mode"),
                t!("Confirmations are also held back until you leave full-screen mode."),
                p.quiet_in_full_screen,
                |p, on| p.quiet_in_full_screen = on,
                cx,
            ),
        ]
    }

    fn sound(&self, p: &Prefs, cx: &mut Context<Self>) -> AnyElement {
        let choose = cx.listener(|_: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let answer = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(t!("Choose").into()),
            });
            cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
                let Ok(Ok(Some(mut files))) = answer.await else { return };
                let _ = this.update(cx, |this: &mut Self, cx| {
                    let Some(file) = files.pop() else { return };
                    let is_sound = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"));
                    this.store.update(cx, |s, cx| match is_sound {
                        true => {
                            shell::play(Some(&file));
                            s.prefer(|p| p.sound_file = Some(file), cx)
                        }
                        false => s.say(t!("Choose a WAV file."), None, cx),
                    });
                });
            })
            .detach();
        });
        let usual = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.store.update(cx, |s, cx| s.prefer(|p| p.sound_file = None, cx));
        });
        let file = p.sound_file.as_ref().and_then(|f| f.file_name());
        let buttons = div()
            .row()
            .gap(px(8.))
            .when(file.is_some(), |d| {
                d.child(
                    Button::new("usual-sound", t!("Use system sound"))
                        .height(30.)
                        .on_click(usual),
                )
            })
            .child(
                Button::new("sound-file", t!("Choose file…"))
                    .height(30.)
                    .on_click(choose),
            );
        let says = match file {
            Some(name) => text::shown(&name.to_string_lossy()),
            None => t!("System sound").into(),
        };
        line(t!("Sound for completed downloads"), says, buttons, cx)
    }

    fn versions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let (release, on) = (store.state.release.clone(), store.state.settings.look_for_releases);
        let ask = |request: Request| {
            let store = self.store.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                let request = request.clone();
                store.update(cx, |s, cx| s.tell(request, cx));
            }
        };
        let title = t!("QaisLaib Download Manager (QLDM) {}", env!("CARGO_PKG_VERSION"));
        if !release.can_look {
            return vec![line(title, "", div(), cx)];
        }
        let busy = release.step.is_some();
        let mut all = Vec::new();
        if let Some(newer) = &release.newer {
            let size = newer.size;
            let text = match release.step {
                Some(ReleaseStep::Fetching { done }) => t!("Downloading, {}.", text::part_of(done, size)),
                Some(ReleaseStep::Installing) => t!("Installing. QLDM will restart.").into(),
                _ if release.can_install => {
                    t!("{}. Downloads resume after the update.", text::size(size))
                }
                _ => text::by_system(
                    t!("Portable version: download the update from the website."),
                    t!("Download the new package from the website."),
                )
                .into(),
            };
            let page = newer.page.clone();
            let page = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| cx.open_url(&page);
            let buttons = if release.can_install {
                let update = Button::new("update", t!("Update")).key().disabled(busy);
                update.on_click(ask(Request::InstallRelease))
            } else {
                Button::new("update", t!("Open website")).key().on_click(page)
            };
            all.push(line(
                t!("Version {} is available", text::shown(&newer.version)),
                text,
                buttons,
                cx,
            ));
            let notes = newer.notes.lines().filter(|l| !l.trim().is_empty()).take(30);
            all.extend(notes.map(|n| words(text::shown(n), cx)));
        }
        let text = match (release.step, release.looked_at) {
            (Some(ReleaseStep::Looking), _) => t!("Checking for updates…").into(),
            (_, Some(at)) if release.newer.is_none() => {
                t!("Up to date. Last checked: {}.", text::day(at, text::now()))
            }
            _ => String::new(),
        };
        let look = Button::new("look-for-release", t!("Check for updates")).height(30.);
        all.push(line(
            title,
            text,
            look.disabled(busy).on_click(ask(Request::LookForRelease)),
            cx,
        ));
        if let Some(e) = &release.error {
            let what = if release.newer.is_some() {
                t!("Update failed")
            } else {
                t!("Update check failed")
            };
            all.push(
                div()
                    .max_w(px(WIDE))
                    .px(px(16.))
                    .pb(px(12.))
                    .text_color(l.bad)
                    .says(format!("{what}: {}.", text::shown(e)))
                    .into_any_element(),
            );
        }
        let set = self.set("look_for_releases");
        let daily = switch(
            "look-for-releases",
            t!("Check for updates automatically"),
            on,
            cx,
            move |on, _, cx| set(on.into(), cx),
        );
        all.push(line(
            t!("Check for updates automatically"),
            t!("Once a day. Updates are installed only after you confirm."),
            daily,
            cx,
        ));
        all
    }

    fn about(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let document = |id: &'static str, label: &'static str, which: Document| {
            let store = self.store.clone();
            Button::new(id, label)
                .height(30.)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.let_system(cx, move |s| s.document(which))))
        };
        let copy = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let text = report(this.store.read(cx));
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            this.store.update(cx, |s, cx| s.say(t!("Report copied."), None, cx));
        });
        let quit = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.store.update(cx, |s, cx| s.let_system(cx, |s| s.quit()));
        });
        let mut all = self.versions(cx);
        all.extend([
            line(
                t!("License"),
                t!("Free software under the MIT License."),
                document("licenses", t!("Licenses"), Document::Licenses),
                cx,
            ),
            line(
                t!("Log file"),
                t!("For troubleshooting."),
                document("log", t!("Open"), Document::Log).about(t!("log file")),
                cx,
            ),
            line(
                t!("Data folder"),
                t!("Contains the download list, settings and log."),
                document("data", t!("Open"), Document::Data).about(t!("data folder")),
                cx,
            ),
            line(
                t!("Diagnostic report"),
                t!("Version, settings and errors. Contains no file names, folders or addresses."),
                Button::new("report", t!("Copy")).height(30.).on_click(copy),
                cx,
            ),
            line(
                t!("Quit QLDM"),
                t!("Downloads resume at the next start."),
                Button::new("quit", t!("Quit")).height(30.).on_click(quit),
                cx,
            ),
        ]);
        if !self.components.is_empty() {
            all.push(group(t!("Included software"), cx));
        }
        for (i, c) in self.components.iter().enumerate() {
            let site = c.site.clone();
            let link = Button::new(("component", i), t!("Website"))
                .about(&c.name)
                .quiet()
                .height(30.)
                .on_click(move |_, _, cx| cx.open_url(&site));
            let name = format!("{} {}", c.name, c.version);
            let mut about = format!("{}. {}.", c.purpose, c.license);
            if let Some(first) = about.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            all.push(line(text::shown(&name), about, div().child(link), cx));
        }
        all
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let rows = sections().map(|(section, name, picture)| {
            let on = section == self.section;
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(on)
                .focusable()
                .tab_index(0)
                .row()
                .items_center()
                .gap(px(11.))
                .h(px(36.))
                .px(px(13.))
                .rounded(px(9.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .text_color(if on { l.ink } else { l.dim })
                .map(|d| {
                    if on {
                        d.bg(l.up2).strong()
                    } else {
                        d.hover(|s| s.bg(l.up2.opacity(0.5)))
                    }
                })
                .focus_visible(|s| s.border_color(l.ink))
                .on_click(cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| this.show(section, cx)))
                .child(icon(picture, 20., if on { l.ink } else { l.dim }))
                .child(name)
        });
        let list = div()
            .id("sections")
            .role(Role::TabList)
            .aria_label(t!("Settings"))
            .flex()
            .flex_col()
            .gap(px(2.))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .px(px(12.))
            .py(px(26.))
            .children(rows);
        kit::with_bar(&self.list_scroll, list)
            .flex_none()
            .w(px(212.))
            .h_full()
            .border_end()
            .border_color(l.line)
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let (name, about) = match self.section {
            Section::Downloads => (t!("General"), t!("Download folder, queue and startup.")),
            Section::Asking => (t!("Confirmation"), t!("When to confirm downloads from the browser.")),
            Section::Storage => (
                t!("Storage"),
                t!("Unfinished downloads are kept in a temporary folder and moved when complete."),
            ),
            Section::Devices => (
                t!("Other devices"),
                t!("Use a phone or tablet to control the downloads."),
            ),
            Section::Network => (t!("Network"), t!("Speed, connections, proxy and rules for sites.")),
            Section::Videos => (t!("Videos"), t!("Default quality, chapters and covers.")),
            Section::Torrents => (t!("Torrents"), t!("Seeding and connections.")),
            Section::Browsers => (
                t!("Browsers"),
                t!("The browser extension sends downloads to QLDM, including those that require a sign-in."),
            ),
            Section::Appearance => (t!("Appearance"), t!("Theme and layout.")),
            Section::Notifications => (t!("Notifications"), t!("Shown while the window is in the background.")),
            Section::About => (t!("About"), t!("Version, updates, licenses and support.")),
        };
        let content = match self.section {
            Section::Downloads => self.downloads(window, cx),
            Section::Asking => self.asking(cx),
            Section::Storage => self.storage(cx),
            Section::Network => self.network(window, cx),
            Section::Videos => self.videos(cx),
            Section::Torrents => self.torrents(window, cx),
            Section::Browsers => self.browsers(cx),
            Section::Devices => self.devices(window, cx),
            Section::Appearance => self.appearance(cx),
            Section::Notifications => self.notifications(cx),
            Section::About => self.about(cx),
        };
        let page = div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(28.))
            .pt(px(24.))
            .pb(px(40.));
        let content = div()
            .flex_1()
            .min_w_0()
            .max_w(px(WIDE))
            .child(div().px(px(16.)).title(28.).line_height(px(38.)).child(name))
            .child(
                div().row().child(
                    div()
                        .max_w(px(680.))
                        .px(px(16.))
                        .pt(px(4.))
                        .pb(px(18.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(l.dim)
                        .child(para(about)),
                ),
            )
            .children(content);
        let page = page.child(div().row().child(content));
        div()
            .row()
            .size_full()
            .child(self.list(cx))
            .child(kit::with_bar(&self.scroll, page).flex_1().min_w_0().h_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_extensions() {
        assert_eq!(endings(".ZIP, 7z;rar  tar.gz"), ["zip", "7z", "rar", "tar", "gz"]);
        let categories = usual_categories(&PathBuf::from("D:\\"));
        assert!(categories.iter().all(|c| !c.extensions.is_empty()));
        assert_eq!(crate::folder::base_name(&categories[0].dir), text::shown("Videos"));
    }

    #[gpui::test]
    fn a_report_does_not_tell_what_was_downloaded(cx: &mut gpui::TestAppContext) {
        let store = crate::tests::store(cx);
        store.update(cx, |s, _| {
            let d = s.state.downloads.values_mut().next().unwrap();
            d.error = Some(r"C:\Users\someone\secret.zip: access is denied".into());
            let text = report(s);
            assert!(text.contains("3 running") && text.contains("Error: HTTP 410"), "{text}");
            for name in ["secret", "ubuntu", "example.org", "D:"] {
                assert!(!text.contains(name), "{name} in {text}");
            }
        });
    }
}
