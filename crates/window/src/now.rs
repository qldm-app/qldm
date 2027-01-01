//! The *Active* page.

use qldm_language::{n, t};
use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, IntoElement, MouseButton, MouseDownEvent,
    Render, Role, ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement;
use qldm_ipc::{Decision, Destination, Download, Request, video::Step};
use qldm_system::prefs::View;

use crate::acts::{Act, can_pause, doing, page_of, unfold};
use crate::current::Current;
use crate::kit::{self, Button, Says, heading, icon, one_line, still, tile};
use crate::look::{SIDE, Type, look};
use crate::settings::Section;
use crate::side::Side as _;
use crate::stack::{Seen, Stack};
use crate::state::{Group, Line, Live, Pack, REST};
use crate::store::Store;
use crate::strip::{bar, strip};
use crate::table::Table;
use crate::text::{self, Kind, Remedy};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    Need(i64),
    Running,
    Lane(i64),
    Lists,
    Group(SharedString),
    Member(i64),
    Next,
    Waiting(i64),
    PausedOnes,
    Paused(i64),
    Sharing,
    Shared(i64),
    Finished(bool),
    Done(i64),
    /// A completed playlist, with one of its downloads
    Whole(i64),
    Season(SharedString, u32),
    /// A completed download of a playlist
    Kept(i64),
    Space(u8),
}

impl Row {
    fn id(&self) -> Option<i64> {
        match self {
            Row::Need(id)
            | Row::Lane(id)
            | Row::Member(id)
            | Row::Waiting(id)
            | Row::Paused(id)
            | Row::Shared(id)
            | Row::Kept(id)
            | Row::Done(id) => Some(*id),
            _ => None,
        }
    }
}

pub struct NowPage {
    store: Entity<Store>,
    current: Entity<Current>,
    head: Entity<Head>,
    list: Entity<List>,
    table: Entity<Table>,
}

impl NowPage {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        NowPage {
            current: cx.new(|cx| Current::new(store.clone(), px(250.), cx)),
            head: cx.new(|cx| Head::new(store.clone(), cx)),
            list: cx.new(|cx| List::new(store.clone(), cx)),
            table: cx.new(|cx| Table::new(store.clone(), window, cx)),
            store,
        }
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        match self.store.read(cx).prefs.view {
            View::List => self.list.read(cx).focus.clone(),
            View::Table => self.table.read(cx).focus.clone(),
        }
    }
}

impl Render for NowPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let high = f32::from(window.viewport_size().height);
        let prefs = &self.store.read(cx).prefs;
        let high = match (prefs.view, prefs.compact) {
            (View::Table, _) => 104.,
            (View::List, true) => (high * 0.2).clamp(108., 156.),
            (View::List, false) => (high * 0.27).clamp(132., 214.),
        };
        let list = match prefs.view {
            View::Table => still(&self.table, window),
            View::List => still(&self.list, window),
        };
        let as_table = (prefs.view == View::List).then(|| {
            let store = self.store.clone();
            let button = Button::icon_only("as-table", "table", t!("Show as table"));
            let button = button
                .height(30.)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.prefer(|p| p.view = View::Table, cx)));
            div().absolute().end(px(14.)).top(px(12.)).child(button)
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(high))
                    .w_full()
                    .child(still(&self.current, window))
                    .child(self.head.clone())
                    .children(as_table),
            )
            .child(div().flex_1().min_h_0().w_full().child(list))
    }
}

struct Head {
    store: Entity<Store>,
    _news: Subscription,
}

impl Head {
    fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, _, cx| cx.notify());
        Head { store, _news: news }
    }
}

impl Render for Head {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (store, l) = (self.store.read(cx), look(cx));
        let state = &store.state;
        let running = state
            .downloads
            .values()
            .filter(|d| d.state == qldm_ipc::State::Running)
            .count();
        let (top, big, small) = match store.prefs.compact || store.prefs.view == View::Table {
            true => (18., 48., 20.),
            false => (24., 68., 25.),
        };
        let box_ = div().absolute().start(SIDE).top(px(top)).flex().flex_col();
        let giving = state.giving();
        if running == 0 {
            let waiting = state
                .downloads
                .values()
                .filter(|d| d.state == qldm_ipc::State::Queued)
                .count();
            let (title, line) = match &state.live {
                Live::Connecting => ("", String::new()),
                Live::Stopped => (t!("Stopped"), t!("The download service is not running.").into()),
                Live::Trouble(why) => (t!("Not connected"), why.clone()),
                Live::Yes if giving > 0 => (t!("Seeding"), t!("Uploading at {}.", text::speed(giving))),
                Live::Yes if waiting > 0 => (t!("Queued"), t!("The next download starts automatically.").into()),
                Live::Yes => (
                    t!("No active downloads"),
                    t!("Paste a link, or start a download in your browser.").into(),
                ),
            };
            let said = format!("{title}. {line}");
            let line = div().mt(px(8.)).text_size(px(14.)).text_color(l.dim).child(line);
            let start = matches!(state.live, Live::Stopped | Live::Trouble(_)).then(|| {
                let store = self.store.clone();
                let start = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    store.update(cx, |s, cx| s.tell(Request::Status, cx));
                };
                div()
                    .mt(px(12.))
                    .row()
                    .child(Button::new("start", t!("Start")).key().on_click(start))
            });
            return box_
                .child(
                    div()
                        .title(big / 2.)
                        .line_height(px(big / 2. + 8.))
                        .read_as(said)
                        .child(title),
                )
                .child(line)
                .children(start);
        }
        let (number, unit) = text::speed_parts(state.speed());
        let mut line = n!(running, "1 download", "{n} downloads");
        if let Some(left) = state.left() {
            line = text::list([&line, &left]);
        }
        if giving > 0 {
            line = text::list([&line, &t!("uploading {}", text::speed(giving))]);
        }
        let said: SharedString = format!("{number} {unit}, {line}").into();
        box_.child(
            div()
                .id("speed")
                .role(Role::Status)
                .aria_label(said)
                .row()
                .items_end()
                .gap(px(8.))
                .child(div().title(big).line_height(px(big)).child(number))
                .child(
                    div()
                        .title(small)
                        .line_height(px(big * 0.56))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(l.dim)
                        .child(unit),
                ),
        )
        .child(div().mt(px(9.)).text_size(px(14.)).text_color(l.dim).child(line))
    }
}

struct Carried {
    id: i64,
    to: usize,
    dropped: Option<Instant>,
}

struct Held(i64);

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Heights of the rows.
struct Heights {
    need: f32,
    lane: f32,
    quiet: f32,
    heading: f32,
}

fn heights(compact: bool) -> Heights {
    let (need, lane, quiet, heading) = if compact {
        (54., 46., 30., 34.)
    } else {
        (66., 68., 38., 42.)
    };
    Heights {
        need,
        lane,
        quiet,
        heading,
    }
}

struct List {
    store: Entity<Store>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    rows: Stack<Row>,
    order: Vec<i64>,
    groups: Vec<Group>,
    /// The downloads of all playlists, also of closed ones
    inside: Vec<i64>,
    carried: Option<Carried>,
    _news: Subscription,
}

impl List {
    fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |list: &mut List, _, cx| {
            list.arrange(cx);
            cx.notify();
        });
        let (focus, scroll) = (cx.focus_handle(), ScrollHandle::new());
        let mut list = List {
            store,
            focus,
            scroll,
            rows: Stack::default(),
            order: Vec::new(),
            groups: Vec::new(),
            inside: Vec::new(),
            carried: None,
            _news: news,
        };
        list.arrange(cx);
        list
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let high = heights(self.store.read(cx).prefs.compact);
        let mut now = self.store.read(cx).state.now(text::now());
        if let Some(c) = &self.carried {
            let at = now.next.iter().position(|id| *id == c.id);
            let arrived = at.is_none() || c.dropped.is_some() && at == Some(c.to);
            if arrived || c.dropped.is_some_and(|d| d.elapsed() > Duration::from_secs(2)) {
                self.carried = None;
            } else {
                now.next.retain(|id| *id != c.id);
                now.next.insert(c.to.min(now.next.len()), c.id);
            }
        }
        let mut rows: Vec<(Row, f32)> = Vec::new();
        for id in &now.needs {
            rows.push((Row::Need(*id), high.need));
        }
        let mut lists: Vec<(Row, f32)> = Vec::new();
        let store = self.store.read(cx);
        let state = &store.state;
        let mut inside = Vec::new();
        for g in &now.lists {
            lists.push((Row::Group(g.url.clone().into()), high.lane));
            let is_open = store.open.contains(&g.url);
            inside.extend(g.completed.iter().chain(&g.ids));
            if is_open {
                lists.extend(g.completed.iter().map(|id| (Row::Kept(*id), high.quiet)));
            }
            lists.extend(g.ids.iter().filter_map(|id| {
                let d = state.downloads.get(id)?;
                match d.state {
                    // Active ones have their row above, and those that wait for an answer at the top.
                    _ if now.needs.contains(id) || now.running.contains(id) => None,
                    qldm_ipc::State::Failed if is_open => Some((Row::Need(*id), high.need)),
                    // One that was paused halfway stays in view.
                    qldm_ipc::State::Paused if d.done > 0 => Some((Row::Member(*id), high.quiet)),
                    qldm_ipc::State::Failed => None,
                    _ => is_open.then_some((Row::Member(*id), high.quiet)),
                }
            }));
        }
        let part = |rows: &mut Vec<(Row, f32)>, head: Row, ids: &[i64], row: fn(i64) -> Row, height: f32| {
            if !ids.is_empty() {
                rows.push((head, high.heading));
                rows.extend(ids.iter().map(|id| (row(*id), height)));
            }
        };
        part(&mut rows, Row::Running, &now.running, Row::Lane, high.lane);
        if !lists.is_empty() {
            rows.push((Row::Lists, high.heading));
            rows.append(&mut lists);
        }
        part(&mut rows, Row::Next, &now.next, Row::Waiting, high.quiet);
        part(&mut rows, Row::PausedOnes, &now.paused, Row::Paused, high.quiet);
        part(&mut rows, Row::Sharing, &now.sharing, Row::Shared, high.quiet);
        let today: HashSet<i64> = now.finished.iter().take(now.today).copied().collect();
        let mut last = None;
        for line in state.gathered(&now.finished, false, |url| store.open.contains(url)) {
            if let Line::One(id) | Line::Group(Pack { first: id, .. }) = &line {
                let is_today = today.contains(id);
                if last != Some(is_today) {
                    rows.push((Row::Finished(is_today), high.heading));
                    last = Some(is_today);
                }
            }
            let row = match line {
                Line::One(id) => Row::Done(id),
                Line::Member(id) => Row::Kept(id),
                Line::Season(url, season) => Row::Season(url.into(), season),
                Line::Group(pack) => {
                    inside.extend(pack.ids);
                    Row::Whole(pack.first)
                }
            };
            rows.push((row, high.quiet));
        }
        self.inside = inside;
        rows.push((Row::Space(0), 28.));
        self.groups = std::mem::take(&mut now.lists);
        self.order.clear();
        for id in rows.iter().filter_map(|(r, _)| r.id()) {
            if !self.order.contains(&id) || self.order.len() > 200 {
                self.order.push(id);
            }
        }
        let glide = !cx.reduce_motion();
        self.rows.set(rows, glide);
    }

    fn step(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.store.update(cx, |s, cx| s.step(by, extend, &self.order, cx)) {
            self.reveal(id);
            cx.notify();
        }
    }

    fn carry(&mut self, id: i64, y: f32, cx: &mut Context<Self>) {
        let Some((head, height)) = self.rows.place(&Row::Next) else {
            return;
        };
        let state = &self.store.read(cx).state;
        let next = state.now(text::now()).next;
        let priority = |id: &i64| state.downloads.get(id).map(|d| d.priority);
        let same = |other: &i64| priority(other) == priority(&id);
        let (Some(first), Some(last)) = (next.iter().position(same), next.iter().rposition(same)) else {
            return;
        };
        let in_list = y - f32::from(self.scroll.bounds().top()) - f32::from(self.scroll.offset().y);
        let to = ((in_list - head - height) / heights(self.store.read(cx).prefs.compact).quiet).max(0.) as usize;
        let to = to.clamp(first, last);
        if self
            .carried
            .as_ref()
            .is_some_and(|c| c.id == id && c.to == to && c.dropped.is_none())
        {
            return;
        }
        self.carried = Some(Carried { id, to, dropped: None });
        self.arrange(cx);
        cx.notify();
    }

    fn put_down(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(c) = self.carried.as_mut().filter(|c| c.id == id && c.dropped.is_none()) else {
            return;
        };
        c.dropped = Some(Instant::now());
        let to = c.to;
        self.store.update(cx, |s, cx| s.put(id, to, cx));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2100)).await;
            this.update(cx, |l, cx| {
                l.arrange(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reveal(&self, id: i64) {
        let kinds = [
            Row::Lane,
            Row::Member,
            Row::Waiting,
            Row::Paused,
            Row::Shared,
            Row::Done,
            Row::Kept,
            Row::Need,
        ];
        if let Some(place) = kinds.iter().find_map(|k| self.rows.place(&k(id))) {
            kit::reveal(&self.scroll, place);
        }
    }

    fn click(&mut self, id: i64, e: &ClickEvent, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.click(id, e, &self.order, cx));
    }

    fn row(&self, seen: &Seen<Row>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let state = &store.state;
        let id = seen.key.id();
        let d = id.map(|id| state.downloads.get(&id).cloned());
        let d = match d {
            Some(None) => return None,
            d => d.flatten(),
        };
        let handle = self.store.clone();
        Some(match (&seen.key, d) {
            (Row::Need(_), Some(d)) => div()
                .size_full()
                .pb(px(5.))
                .child(need(&d, &handle, cx))
                .into_any_element(),
            (Row::Lane(_), Some(d)) => self.lane(&d, cx),
            (Row::Waiting(_), Some(d)) => {
                let trying = d.error.is_some();
                let when = match d.retry_at.filter(|_| trying) {
                    Some(at) => t!("Retry {}", text::when(at, text::now())),
                    None if trying => t!("Retrying").into(),
                    None => text::source(&d),
                };
                let id = d.id;
                let held = self.carried.as_ref().is_some_and(|c| c.id == id && c.dropped.is_none());
                div()
                    .id(("waiting", id as usize))
                    .size_full()
                    .rounded(px(12.))
                    .when(held, |r| r.bg(look(cx).up2))
                    .on_drag(Held(id), |_, _, _, cx| cx.new(|_| Nothing))
                    .child(self.plain(&d, Some("grip"), when, cx))
                    .into_any_element()
            }
            (Row::Paused(_), Some(d)) => {
                let part = text::percent(&d).filter(|_| d.done > 0);
                self.plain(&d, None, part.unwrap_or_else(|| t!("Not started").into()), cx)
            }
            (Row::Shared(_), Some(d)) => self.shared(&d, cx),
            (Row::Member(_), Some(d)) => {
                let state = if can_pause(&d) { t!("Queued") } else { t!("Paused") };
                let part = text::percent(&d)
                    .filter(|_| d.done > 0)
                    .map(|p| text::list([state, &p]));
                let line = div().size_full().ps(px(24.));
                line.child(self.plain(&d, None, part.unwrap_or_else(|| state.into()), cx))
                    .into_any_element()
            }
            (Row::Lists, _) => heading(t!("Playlists"), None, cx).into_any_element(),
            (Row::Group(url), _) => {
                let group = self.groups.iter().find(|g| g.url == **url)?.clone();
                self.group(&group, cx)
            }
            (Row::Sharing, _) => {
                let limit = match state.settings.upload_limit {
                    0 => t!("none").into(),
                    limit => crate::small::limit_name(limit),
                };
                let to_settings = |s: &mut Store, cx: &mut Context<Store>| s.go_to(Section::Torrents, cx);
                let label = t!("Upload limit: {limit}");
                heading(
                    t!("Seeding"),
                    Some(link("upload-limit", label, handle, to_settings, cx)),
                    cx,
                )
                .into_any_element()
            }
            (Row::Done(_), Some(d)) => self.done(&d, cx),
            (Row::Kept(_), Some(d)) => {
                let line = div().size_full().ps(px(24.));
                line.child(self.done(&d, cx)).into_any_element()
            }
            (Row::Whole(first), _) => {
                let group = state.group_of(*first)?;
                self.whole(&group, cx)
            }
            (Row::Season(_, season), _) => div()
                .size_full()
                .row()
                .items_end()
                .ps(px(38.))
                .pb(px(6.))
                .text_color(look(cx).dim)
                .says(t!("Season {season}"))
                .into_any_element(),
            (Row::Running, _) => {
                let limit = state.settings.rate_limit;
                let limit = if limit == 0 {
                    t!("none").into()
                } else {
                    text::speed(limit.into())
                };
                let label = t!("Speed limit: {limit}");
                heading(
                    t!("Downloading"),
                    Some(link(
                        "limit",
                        label,
                        handle,
                        |s, cx| {
                            cx.emit(crate::acts::Wish::Ask(Act::Limit, Vec::new()));
                            let _ = s;
                        },
                        cx,
                    )),
                    cx,
                )
                .into_any_element()
            }
            (Row::Next, _) => {
                let label = t!("Max. {} active", state.settings.max_active);
                heading(t!("Queue"), Some(div().child(label).into_any_element()), cx).into_any_element()
            }
            (Row::PausedOnes, _) => {
                let ids: Vec<i64> = state.now(0).paused;
                heading(
                    t!("Paused"),
                    Some(link(
                        "resume",
                        t!("Resume all").into(),
                        handle,
                        move |s, cx| {
                            s.tell(Request::Resume(qldm_ipc::Which::Ids(ids.clone())), cx);
                        },
                        cx,
                    )),
                    cx,
                )
                .into_any_element()
            }
            (Row::Finished(today), _) => {
                let label = if *today {
                    t!("Completed today")
                } else {
                    t!("Completed earlier")
                };
                let to_library = |s: &mut Store, cx: &mut Context<Store>| s.go(crate::store::Page::Library, cx);
                let first = *today || self.rows.place(&Row::Finished(true)).is_none();
                let by_type = first.then(|| link("library", t!("View by type").into(), handle, to_library, cx));
                heading(label, by_type, cx).into_any_element()
            }
            _ => div().into_any_element(),
        })
    }

    fn frame(&self, d: &Download, said: String, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (store, l) = (self.store.read(cx), look(cx));
        let id = d.id;
        let chosen = store.chosen.contains(&id);
        let ground = if chosen { l.up } else { gpui::transparent_black() };
        let over = if chosen { l.up } else { l.up.opacity(0.6) };
        let handle = self.store.clone();
        div()
            .id(("row", id as usize))
            .group("row")
            .role(Role::ListItem)
            .aria_label(said)
            .aria_selected(chosen)
            .size_full()
            .px(px(14.))
            .rounded(px(12.))
            .bg(ground)
            .hover(move |s| s.bg(over))
            .on_click(cx.listener(move |list, e: &ClickEvent, w, cx| {
                w.focus(&list.focus, cx);
                list.click(id, e, cx);
            }))
            .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                handle.update(cx, |s, cx| s.menu(id, e.position, cx));
            })
    }

    fn lane(&self, d: &Download, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let l = look(cx).clone();
        let id = d.id;
        // Tile, distance to the progress bar, bar, speed and its line
        let (side, gap, bar, big, row) = match store.prefs.compact {
            true => (30., 4., 6., 15., 18.),
            false => (40., 6., 9., 17., 22.),
        };
        let colour = l.colours[store.state.colour(id).unwrap_or(REST)];
        let pieces = store.state.pieces.get(&id).cloned();
        let name = text::name(d);
        let amount = match (d.total, d.done) {
            _ if d.moving => t!("moving file").into(),
            _ if text::torrent_step(d).is_some() => text::torrent_step(d).unwrap_or_default().into(),
            _ if d.step == Some(Step::Looking) => t!("reading page").into(),
            _ if d.step == Some(Step::Joining) => t!("merging").into(),
            _ if d.step == Some(Step::Unpacking) => t!("unpacking").into(),
            (Some(total), done) if d.about => t!("about {}", text::part_of(done, total)),
            (Some(total), done) => text::part_of(done, total),
            (None, 0) => t!("connecting").into(),
            (None, done) => text::size(done),
        };
        let (number, unit) = text::speed_parts(d.speed);
        let left = match text::left(d) {
            Some(left) => t!("{} left", text::duration(left)),
            None => String::new(),
        };
        let said = format!("{name}, {amount}, {number} {unit} {left}");
        let source = text::source(d);
        let handle = self.store.clone();
        let more = {
            let store = handle.clone();
            Button::icon_only(("more", id as usize), "more", t!("More"))
                .height(28.)
                .on_click(move |e, _, cx| {
                    store.update(cx, |s, cx| s.menu(id, e.position(), cx));
                })
        };
        let pause = Button::icon_only(("pause", id as usize), "pause", t!("Pause"))
            .height(28.)
            .disabled(!can_pause(d));
        let buttons = div()
            .absolute()
            .right_0()
            .top(px(-5.))
            .h(px(30.))
            .ps(px(14.))
            .row()
            .items_center()
            .gap(px(4.))
            .opacity(0.)
            .group_hover("row", |s| s.opacity(1.))
            .child(div().text_color(l.dim).whitespace_nowrap().child(amount.clone()))
            .child(pause.on_click(doing(&handle, Act::Pause, id)))
            .child(more);
        let strip = strip(d, pieces.as_ref(), colour, l.track, l.ink, bar);
        self.frame(d, said, cx)
            .row()
            .items_center()
            .gap(px(14.))
            .child(tile(Kind::of_download(d).icon(), colour, side, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .child(
                        div()
                            .relative()
                            .row()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .child(one_line(text::shown(&name)).name().flex_1())
                            .child(
                                div()
                                    .flex_none()
                                    .group_hover("row", |s| s.opacity(0.))
                                    .text_color(l.dim)
                                    .whitespace_nowrap()
                                    .child(text::list([&source, &amount])),
                            )
                            .child(buttons),
                    )
                    .child(strip),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(104.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(1.))
                    .child(
                        div()
                            .row()
                            .items_baseline()
                            .gap(px(4.))
                            .child(div().title(big).line_height(px(row)).child(number))
                            .child(div().text_size(px(12.)).text_color(l.dim).child(unit)),
                    )
                    .child(
                        div()
                            .line_height(px(row - 2.))
                            .text_size(px(big - 3.))
                            .text_color(l.dim)
                            .whitespace_nowrap()
                            .child(left),
                    ),
            )
            .into_any_element()
    }

    /// The row of a playlist, for all its downloads.
    fn group(&self, g: &Group, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let (side, gap, height, big, row) = match store.prefs.compact {
            true => (30., 4., 6., 15., 18.),
            false => (40., 6., 9., 17., 22.),
        };
        let amount = g.amount();
        let active = g.running + g.queued > 0;
        let is_open = store.open.contains(&g.url);
        let all: Vec<i64> = g.completed.iter().chain(&g.ids).copied().collect();
        let chosen = all.iter().all(|id| store.chosen.contains(id));
        let first = g.ids[0] as usize;
        let act = if active { Act::Pause } else { Act::Resume };
        let doing = |act: Act, ids: Vec<i64>| {
            let store = self.store.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| store.update(cx, |s, cx| s.act(act, ids.clone(), cx))
        };
        let button = |key: &'static str, icon, label| Button::icon_only((key, first), icon, label).height(28.);
        let folder = g.last_done.map(|id| {
            button("group-folder", Act::Reveal.icon(), Act::Reveal.label()).on_click(doing(Act::Reveal, vec![id]))
        });
        let buttons = div()
            .row()
            .flex_none()
            .gap(px(2.))
            .children(folder)
            .child(button("group-go", act.icon(), act.label()).on_click(doing(act, g.ids.clone())))
            .child(unfold(&self.store, &g.url, g.ids[0], is_open));
        let (number, unit) = match (g.running, active) {
            (1.., _) => text::speed_parts(g.speed),
            (0, true) => (t!("Queued").into(), "".into()),
            (0, false) => (t!("Paused").into(), "".into()),
        };
        let colour = if g.running > 0 { l.key } else { l.dim };
        let percent = format!("{:.0} %", (g.progress * 100.).floor());
        let said = format!("{}, {amount}, {number} {unit}", g.title);
        self.pack(g, all, said.trim_end().to_owned(), (chosen, is_open), cx)
            .row()
            .items_center()
            .gap(px(14.))
            .child(tile("list", colour, side, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(gap))
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap(px(16.))
                            .child(one_line(text::shown(&g.title)).name().flex_1())
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(if g.failed > 0 { l.warn } else { l.dim })
                                    .child(amount),
                            ),
                    )
                    .child(bar(g.progress, g.speed > 0, (colour, l.track, l.ink), height)),
            )
            .child(buttons)
            .child(
                div()
                    .flex_none()
                    .w(px(104.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(1.))
                    .child(match g.running {
                        0 => div().line_height(px(row)).child(number),
                        _ => div()
                            .row()
                            .items_baseline()
                            .gap(px(4.))
                            .child(div().title(big).line_height(px(row)).child(number))
                            .child(div().text_size(px(12.)).text_color(l.dim).child(unit)),
                    })
                    .child(
                        div()
                            .line_height(px(row - 2.))
                            .text_size(px(big - 3.))
                            .text_color(l.dim)
                            .child(percent),
                    ),
            )
            .into_any_element()
    }

    /// The frame of the row of a playlist
    fn pack(
        &self,
        g: &Group,
        ids: Vec<i64>,
        said: String,
        (chosen, is_open): (bool, bool),
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = look(cx);
        let ground = if chosen { l.up } else { gpui::transparent_black() };
        let over = if chosen { l.up } else { l.up.opacity(0.6) };
        let (menu, menu_ids, url) = (self.store.clone(), ids.clone(), g.url.clone());
        div()
            .id(("group", ids[0] as usize))
            .group("row")
            .role(Role::ListItem)
            .aria_label(said)
            .aria_selected(chosen)
            .aria_expanded(is_open)
            .size_full()
            .px(px(14.))
            .rounded(px(12.))
            .bg(ground)
            .hover(move |s| s.bg(over))
            .on_click(cx.listener(move |list, e: &ClickEvent, w, cx| {
                w.focus(&list.focus, cx);
                list.store.update(cx, |s, cx| s.click_list(&url, &ids, e, cx));
            }))
            .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                menu.update(cx, |s, cx| s.menu_of(&menu_ids, e.position, cx));
            })
    }

    /// The row of a completed playlist
    fn whole(&self, g: &Group, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let is_open = store.open.contains(&g.url);
        let chosen = g.completed.iter().all(|id| store.chosen.contains(id));
        let of = |id: &i64| store.state.downloads.get(id);
        let size = text::size(g.completed.iter().filter_map(of).map(|d| d.done).sum());
        let middle = text::list([&g.amount(), &size]);
        let last = g.last_done.as_ref().and_then(of);
        let time = last.map(|d| text::when(d.finished_at.unwrap_or(d.added_at), text::now()));
        let time = time.unwrap_or_default();
        let first = g.completed[0];
        let folder = g.last_done.map(|id| {
            Button::icon_only(
                ("group-folder", first as usize),
                Act::Reveal.icon(),
                Act::Reveal.label(),
            )
            .height(28.)
            .on_click(doing(&self.store, Act::Reveal, id))
        });
        let buttons = div().row().flex_none().gap(px(2.)).children(folder);
        let buttons = buttons.child(unfold(&self.store, &g.url, first, is_open));
        let said = format!("{}, {middle}, {time}", g.title);
        self.pack(g, g.completed.clone(), said, (chosen, is_open), cx)
            .row()
            .items_center()
            .gap(px(14.))
            .text_color(l.dim)
            .child(icon("list", 20., l.dim))
            .child(one_line(text::shown(&g.title)).flex_1())
            .child(buttons)
            .child(div().flex_none().whitespace_nowrap().child(middle))
            .child(div().flex_none().w(px(104.)).text_end().whitespace_nowrap().child(time))
            .into_any_element()
    }

    fn plain(&self, d: &Download, front: Option<&'static str>, middle: String, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let name = text::name(d);
        let size = d.total.map(text::size).unwrap_or_default();
        let act = if can_pause(d) { Act::Pause } else { Act::Resume };
        let go = Button::icon_only(("go", d.id as usize), act.icon(), act.label()).height(28.);
        let go = go.on_click(doing(&self.store, act, d.id));
        let chosen = self.store.read(cx).chosen.contains(&d.id);
        let said = [&*name, &*middle, &*size].map(str::to_owned);
        let said: Vec<String> = said.into_iter().filter(|s| !s.is_empty()).collect();
        self.frame(d, said.join(", "), cx)
            .row()
            .items_center()
            .gap(px(14.))
            .when_some(front, |f, i| f.child(icon(i, 16., l.faint)))
            .child(icon(Kind::of_download(d).icon(), 20., l.dim))
            .child(
                one_line(text::shown(&name))
                    .flex_1()
                    .font_weight(gpui::FontWeight::MEDIUM),
            )
            .child(
                div()
                    .opacity(if chosen { 1. } else { 0. })
                    .group_hover("row", |s| s.opacity(1.))
                    .child(go),
            )
            .child(div().flex_none().text_color(l.dim).whitespace_nowrap().child(middle))
            .child(div().flex_none().w(px(104.)).text_end().text_color(l.dim).child(size))
            .into_any_element()
    }

    fn shared(&self, d: &Download, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let name = text::name(d);
        let store = self.store.read(cx);
        let amount = text::shared(d, store.state.settings.share_ratio);
        let giving = d.torrent.as_ref().map_or(0, |t| t.giving);
        let speed = if giving > 0 { text::speed(giving) } else { String::new() };
        let chosen = store.chosen.contains(&d.id);
        let act = if can_pause(d) { Act::Pause } else { Act::Resume };
        let button = |act: Act, key: &'static str| {
            Button::icon_only((key, d.id as usize), act.icon(), act.label())
                .height(28.)
                .on_click(doing(&self.store, act, d.id))
        };
        let buttons = div()
            .row()
            .gap(px(2.))
            .opacity(if chosen { 1. } else { 0. })
            .group_hover("row", |s| s.opacity(1.))
            .child(button(act, "go"))
            .child(button(Act::Keep, "keep"))
            .child(button(Act::Open, "open"));
        let said = [&*name, &*amount, &*speed].map(str::to_owned);
        let said: Vec<String> = said.into_iter().filter(|s| !s.is_empty()).collect();
        self.frame(d, said.join(", "), cx)
            .row()
            .items_center()
            .gap(px(14.))
            .text_color(l.dim)
            .child(icon(Kind::of_download(d).icon(), 20., l.dim))
            .child(one_line(text::shown(&name)).flex_1())
            .child(buttons)
            .child(div().flex_none().whitespace_nowrap().child(amount))
            .child(
                div()
                    .flex_none()
                    .w(px(104.))
                    .text_end()
                    .whitespace_nowrap()
                    .text_color(l.ink)
                    .child(speed),
            )
            .into_any_element()
    }

    fn done(&self, d: &Download, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let name = text::name(d);
        let gone = self.store.read(cx).state.missing.contains(&d.id);
        let time = text::when(d.finished_at.unwrap_or(d.added_at), text::now());
        let page = text::is_page(d);
        let middle = if gone {
            t!("Moved or deleted").into()
        } else if page {
            t!("Web page instead of file").into()
        } else {
            text::size(d.done)
        };
        let chosen = self.store.read(cx).chosen.contains(&d.id);
        let open = |act: Act, key: &'static str| {
            Button::icon_only((key, d.id as usize), act.icon(), act.label())
                .height(28.)
                .on_click(doing(&self.store, act, d.id))
        };
        let buttons = div()
            .row()
            .gap(px(2.))
            .opacity(if chosen { 1. } else { 0. })
            .group_hover("row", |s| s.opacity(1.));
        let buttons = buttons.when(!gone, |b| {
            b.child(open(Act::Open, "open")).child(open(Act::Reveal, "reveal"))
        });
        self.frame(d, format!("{name}, {middle}, {time}"), cx)
            .row()
            .items_center()
            .gap(px(14.))
            .text_color(l.dim)
            .child(icon(
                if gone || page { "warn" } else { "ok" },
                20.,
                if page { l.warn } else { l.dim },
            ))
            .child(one_line(text::shown(&name)).flex_1())
            .child(buttons)
            .child(div().flex_none().whitespace_nowrap().child(middle))
            .child(div().flex_none().w(px(104.)).text_end().whitespace_nowrap().child(time))
            .into_any_element()
    }
}

fn link(
    id: &'static str,
    label: String,
    store: Entity<Store>,
    act: impl Fn(&mut Store, &mut Context<Store>) + 'static,
    cx: &App,
) -> AnyElement {
    let ink = look(cx).ink;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .px(px(6.))
        .me(px(-6.))
        .rounded(px(6.))
        .hover(move |s| s.text_color(ink))
        .focus_visible(move |s| s.text_color(ink).underline())
        .on_click(move |_, _, cx| store.update(cx, |s, cx| act(s, cx)))
        .child(label)
        .into_any_element()
}

fn need(d: &Download, store: &Entity<Store>, cx: &App) -> AnyElement {
    let l = look(cx);
    let id = d.id;
    let name = text::name(d);
    let key = |k: &'static str| (k, id as usize);
    let (words, buttons) = if d.asks {
        let size = d.total.map(text::size).unwrap_or_default();
        let from = match &d.torrent {
            Some(_) => t!("Torrent").into(),
            None => t!("from {}", text::host(&d.url)),
        };
        let words = t!(
            "Waiting for confirmation. {}, to {}.",
            text::list([&size, &from]),
            text::shown(&d.dir.display().to_string())
        );
        let answer = |answer: Decision| {
            let store = store.clone();
            let place = Destination::default();
            let request = Request::Decide {
                id,
                answer,
                place,
                always: false,
                files: None,
            };
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| store.update(cx, |s, cx| s.tell(request.clone(), cx))
        };
        let buttons = vec![
            Button::new(key("yes"), t!("Download")).on_click(answer(Decision::Download)),
            Button::new(key("choose"), t!("Options…"))
                .quiet()
                .on_click(doing(store, Act::Decide, id)),
        ];
        (words, buttons)
    } else {
        let (words, remedy) = text::trouble(d);
        let button = match remedy {
            Remedy::Page if page_of(d).is_some() => {
                Button::new(key("page"), t!("Open page")).on_click(doing(store, Act::Page, id))
            }
            Remedy::Page => Button::new(key("link"), t!("Update link…")).on_click(doing(store, Act::Readdress, id)),
            Remedy::Folder => Button::new(key("folder"), t!("Change folder…")).on_click(doing(store, Act::Settle, id)),
            Remedy::SignIn => Button::new(key("sign-in"), t!("Sign in…")).on_click(doing(store, Act::SignIn, id)),
            Remedy::Retry => Button::new(key("again"), t!("Retry")).on_click(doing(store, Act::Resume, id)),
        };
        (words, vec![button])
    };
    let menu = store.clone();
    let choose = store.clone();
    div()
        .id(("need", id as usize))
        .role(Role::ListItem)
        .aria_label(format!("{name}. {words}"))
        .size_full()
        .px(px(14.))
        .row()
        .items_center()
        .gap(px(14.))
        .rounded(l.round(12.))
        .rim(l)
        .bg(l.tint(l.warn, 0.13))
        .on_click(move |_, _, cx| choose.update(cx, |s, cx| s.choose(id, cx)))
        .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
            menu.update(cx, |s, cx| s.menu(id, e.position, cx));
        })
        .child(icon(if d.asks { "ask" } else { "warn" }, 20., l.warn))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(one_line(text::shown(&name)).strong())
                .child(div().truncate().text_color(l.dim).child(words)),
        )
        .children(buttons)
        .into_any_element()
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rows.is_moving() {
            window.request_animation_frame();
        }
        if self.carried.as_ref().is_some_and(|c| c.dropped.is_none()) && !cx.has_active_drag() {
            self.carried = None;
            self.arrange(cx);
        }
        let from = -f32::from(self.scroll.offset().y);
        let view = f32::from(self.scroll.bounds().size.height);
        let view = if view > 0. {
            view
        } else {
            f32::from(window.viewport_size().height)
        };
        let seen = self.rows.seen(from - 120., from + view + 120.);
        let mut rows = Vec::with_capacity(seen.len());
        for seen in seen {
            let wide = matches!(
                seen.key,
                Row::Lane(_)
                    | Row::Group(_)
                    | Row::Member(_)
                    | Row::Waiting(_)
                    | Row::Paused(_)
                    | Row::Shared(_)
                    | Row::Done(_)
                    | Row::Kept(_)
                    | Row::Whole(_)
                    | Row::Season(..)
            );
            if let Some(row) = self.row(&seen, cx) {
                let side = if wide { SIDE - px(14.) } else { SIDE };
                rows.push(
                    div()
                        .absolute()
                        .start(side)
                        .end(side)
                        .top(px(seen.top))
                        .h(px(seen.height))
                        .opacity(seen.there)
                        .child(row),
                );
            }
        }
        let rows = div().relative().w_full().h(px(self.rows.height())).children(rows);
        let list = div()
            .id("now-list")
            .role(Role::List)
            .aria_label(t!("Downloads"))
            .key_context("Downloads")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(rows);
        div()
            .relative()
            .size_full()
            .on_drag_move(cx.listener(|l, e: &DragMoveEvent<Held>, _, cx| {
                let id = e.drag(cx).0;
                l.carry(id, f32::from(e.event.position.y), cx);
            }))
            .on_drop(cx.listener(|l, held: &Held, _, cx| l.put_down(held.0, cx)))
            .on_action(cx.listener(|l, _: &crate::keys::Up, _, cx| l.step(-1, false, cx)))
            .on_action(cx.listener(|l, _: &crate::keys::Down, _, cx| l.step(1, false, cx)))
            .on_action(cx.listener(|l, _: &crate::keys::MoreUp, _, cx| l.step(-1, true, cx)))
            .on_action(cx.listener(|l, _: &crate::keys::MoreDown, _, cx| l.step(1, true, cx)))
            .on_action(cx.listener(|l, _: &crate::keys::All, _, cx| {
                let all = l.order.iter().chain(&l.inside).copied().collect();
                l.store.update(cx, |s, cx| {
                    s.chosen = all;
                    cx.notify();
                });
            }))
            .child(list)
            .vertical_scrollbar(&self.scroll)
    }
}

pub fn floating(cx: &App) -> gpui::Div {
    let l = look(cx);
    div().bg(l.sheet).rounded(l.round(12.)).shadow(kit::shadow(l)).occlude()
}
