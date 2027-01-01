//! The downloads as a table with columns that the user chooses.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, Hsla, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Render, Role, ScrollHandle, ScrollStrategy, SharedString, Subscription, Toggled,
    UniformListScrollHandle, Window, div, point, prelude::*, px, uniform_list,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::DropdownMenu;
use gpui_component::scroll::ScrollableElement;
use qldm_countries::Country;
use qldm_ipc::{Download, State as Doing};
use qldm_language::{is_rtl, t};
use qldm_system::prefs::{ColumnWidth, Sort, View};

use crate::acts::{Act, offered};
use crate::flags::flag;
use crate::kit::{self, Button, Says, chip, icon, one_line};
use crate::look::{SIDE, Type, look};
use crate::side::Side as _;
use crate::state::{Line, Pack, REST, State, fits, whole};
use crate::store::Store;
use crate::strip::{bar, strip};
use crate::text::{self, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Name,
    Size,
    Progress,
    Speed,
    Upload,
    Left,
    Status,
    Connections,
    Server,
    Source,
    Kind,
    Added,
    Finished,
    Folder,
    Queue,
    List,
}

impl Column {
    pub const ALL: [Column; 16] = [
        Column::Name,
        Column::Size,
        Column::Progress,
        Column::Speed,
        Column::Upload,
        Column::Left,
        Column::Status,
        Column::Connections,
        Column::Server,
        Column::Source,
        Column::Kind,
        Column::Added,
        Column::Finished,
        Column::Folder,
        Column::Queue,
        Column::List,
    ];

    const USUAL: [Column; 9] = [
        Column::Name,
        Column::Size,
        Column::Progress,
        Column::Speed,
        Column::Upload,
        Column::Left,
        Column::Status,
        Column::Server,
        Column::Added,
    ];

    /// The name in the preferences
    fn key(self) -> &'static str {
        match self {
            Column::Name => "name",
            Column::Size => "size",
            Column::Progress => "progress",
            Column::Speed => "download",
            Column::Upload => "upload",
            Column::Left => "left",
            Column::Status => "status",
            Column::Connections => "connections",
            Column::Server => "server",
            Column::Source => "source",
            Column::Kind => "kind",
            Column::Added => "added",
            Column::Finished => "finished",
            Column::Folder => "folder",
            Column::Queue => "queue",
            Column::List => "list",
        }
    }

    fn of(key: &str) -> Option<Column> {
        Column::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            Column::Name => t!("Name"),
            Column::Size => t!("Size"),
            Column::Progress => t!("Progress"),
            Column::Speed => t!("Speed (down)"),
            Column::Upload => t!("Speed (up)"),
            Column::Left => t!("Time left"),
            Column::Status => t!("Status"),
            Column::Connections => t!("Connections"),
            Column::Server => t!("Server"),
            Column::Source => t!("Source"),
            Column::Kind => t!("Type"),
            Column::Added => t!("Added"),
            Column::Finished => t!("Completed"),
            Column::Folder => t!("Folder"),
            Column::Queue => t!("Queue"),
            Column::List => t!("Playlist"),
        }
    }

    fn usual_width(self) -> f32 {
        match self {
            Column::Name => NAME_WIDTH,
            Column::Size | Column::Left => 84.,
            Column::Speed => 102.,
            Column::Upload => 88.,
            Column::Progress => 132.,
            Column::Connections => 104.,
            Column::Kind => 110.,
            Column::Status => 130.,
            Column::Added | Column::Finished | Column::Queue => 120.,
            Column::Server | Column::Source | Column::List => 156.,
            Column::Folder => 200.,
        }
    }

    fn is_number(self) -> bool {
        matches!(
            self,
            Column::Size | Column::Speed | Column::Upload | Column::Left | Column::Connections
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    All,
    Active,
    Waiting,
    Paused,
    Failed,
    Done,
}

impl Part {
    const ALL: [Part; 6] = [
        Part::All,
        Part::Active,
        Part::Waiting,
        Part::Paused,
        Part::Failed,
        Part::Done,
    ];

    fn name(self) -> &'static str {
        match self {
            Part::All => t!("All"),
            Part::Active => t!("Active"),
            Part::Waiting => t!("Queued"),
            Part::Paused => t!("Paused"),
            Part::Failed => t!("Failed"),
            Part::Done => t!("Completed"),
        }
    }

    fn has(self, d: &Download) -> bool {
        match self {
            Part::All => true,
            Part::Active => d.state == Doing::Running || d.torrent.as_ref().is_some_and(|t| t.giving > 0),
            Part::Waiting => d.state == Doing::Queued,
            Part::Paused => d.state == Doing::Paused,
            Part::Failed => d.state == Doing::Failed,
            Part::Done => d.state == Doing::Done,
        }
    }
}

const MIN_WIDTH: f32 = 56.;
const MAX_WIDTH: f32 = 4000.;
/// With this width, the column of the names takes the free space as well.
const NAME_WIDTH: f32 = 220.;
const EDGE: f32 = 14.;
/// The check boxes at the start of the rows.
const TICK: f32 = 28.;
/// The downloads of a playlist begin further inside.
const INSET: f32 = 22.;
/// The names take the space that is left, but at least this.
const NAME_LEAST: f32 = NAME_WIDTH - TICK;
const HEAD: f32 = 32.;
/// Space for the horizontal scroll bar.
const BAR: f32 = 16.;

/// The upload speed of a torrent
fn giving(d: &Download) -> u64 {
    d.torrent.as_ref().map_or(0, |t| t.giving)
}

/// What a column shows for a download, in a form that can be compared.
fn compare(column: Column, a: &Download, b: &Download, state: &State) -> Ordering {
    let speed = |d: &Download| if d.state == Doing::Running { d.speed } else { 0 };
    let by_text = |text: &dyn Fn(&Download) -> String| text(a).to_lowercase().cmp(&text(b).to_lowercase());
    match column {
        Column::Name => by_text(&text::name),
        Column::Size => size_of(a).cmp(&size_of(b)),
        Column::Progress => {
            let part = |d: &Download| text::progress(d).unwrap_or(-1.);
            part(a).total_cmp(&part(b))
        }
        Column::Speed => speed(a).cmp(&speed(b)),
        Column::Upload => giving(a).cmp(&giving(b)),
        Column::Left => {
            let left = |d: &Download| text::left(d).unwrap_or(f64::INFINITY);
            left(a).total_cmp(&left(b))
        }
        Column::Status => rank(a).cmp(&rank(b)),
        Column::Connections => a.connections.cmp(&b.connections),
        Column::Server => by_text(&server_host),
        Column::Source => by_text(&text::source),
        Column::Kind => by_text(&|d| kind_of(d)),
        Column::Added => a.added_at.cmp(&b.added_at),
        Column::Finished => a.finished_at.cmp(&b.finished_at),
        Column::Folder => by_text(&|d| d.dir.display().to_string()),
        Column::Queue => by_text(&|d| queue_name(d, state)),
        Column::List => by_text(&|d| d.list.as_ref().map(|l| l.title.clone()).unwrap_or_default()),
    }
}

fn rank(d: &Download) -> u8 {
    match d.state {
        _ if d.asks => 1,
        Doing::Running => 0,
        Doing::Queued => 2,
        Doing::Paused => 3,
        Doing::Failed => 4,
        Doing::Done => 5,
    }
}

fn size_of(d: &Download) -> Option<u64> {
    d.total.or((d.state == Doing::Done).then_some(d.done))
}

fn kind_of(d: &Download) -> String {
    Kind::of_download(d).one(&text::name(d))
}

pub fn server_host(d: &Download) -> String {
    match &d.server {
        Some(s) => s.host.trim_start_matches("www.").to_owned(),
        None if d.torrent.is_some() => String::new(),
        None => text::host(&d.url),
    }
}

pub fn queue_name(d: &Download, state: &State) -> String {
    name_of_queue(d.queue, &state.settings)
}

pub fn name_of_queue(id: u32, settings: &qldm_ipc::Settings) -> String {
    let queue = settings.queue(id);
    match queue.id {
        qldm_ipc::plan::MAIN => t!("Main queue").into(),
        _ => queue.name,
    }
}

/// The downloads in the order of the table.
fn arranged(state: &State, part: Part, kind: Option<Kind>, words: &str, sort: Option<(Column, bool)>) -> Vec<i64> {
    let mut all: Vec<&Download> = state
        .downloads
        .values()
        .filter(|d| part.has(d) && kind.is_none_or(|k| k.covers(Kind::of_download(d))) && fits(d, words))
        .collect();
    // The downloads of a playlist take the place of the whole playlist.
    let playlists = state.playlists();
    let wholes: HashMap<&str, Download> = playlists.iter().map(|(url, all)| (*url, whole(all))).collect();
    let of = |d: &Download| d.list.as_ref().and_then(|l| wholes.get(l.url.as_str()));
    // Active ones first, then the queue, and the newest of the completed ones.
    let usual = |d: &Download| match d.state {
        Doing::Done => (rank(d), -d.finished_at.unwrap_or(d.added_at), 0),
        _ => (rank(d), -i64::from(d.priority), d.position),
    };
    all.sort_by_key(|d| (usual(of(d).unwrap_or(d)), usual(d)));
    if let Some((column, down)) = sort {
        let turned = |order: Ordering| if down { order.reverse() } else { order };
        let list = |d: &Download| of(d).and(d.list.as_ref()).map(|l| l.url.clone());
        all.sort_by(|a, b| {
            let (one, other) = (of(a).unwrap_or(a), of(b).unwrap_or(b));
            turned(compare(column, one, other, state))
                .then_with(|| usual(one).cmp(&usual(other)))
                .then_with(|| list(a).cmp(&list(b)))
                .then_with(|| turned(compare(column, a, b, state)))
        });
    }
    all.into_iter().map(|d| d.id).collect()
}

/// The state in a word or two, and its color.
pub fn status(d: &Download, state: &State, l: &crate::look::Look) -> (String, Hsla) {
    let sharing = d.torrent.as_ref().and_then(|t| t.sharing);
    match d.state {
        _ if d.asks => (t!("Not confirmed").into(), l.warn),
        _ if d.moving => (t!("Moving file").into(), l.ink),
        Doing::Running => {
            let step = match d.step {
                Some(qldm_ipc::video::Step::Looking) => Some(t!("Reading page")),
                Some(qldm_ipc::video::Step::Joining) => Some(t!("Merging")),
                Some(qldm_ipc::video::Step::Unpacking) => Some(t!("Unpacking")),
                _ if d.torrent.is_some() && text::torrent_step(d).is_some() => Some(t!("Searching for peers…")),
                _ if d.done == 0 && d.speed == 0 => Some(t!("Connecting…")),
                _ => None,
            };
            (step.unwrap_or(t!("Downloading")).into(), l.ink)
        }
        Doing::Queued => match d.retry_at.filter(|_| d.error.is_some()) {
            Some(at) => (t!("Retry {}", text::when(at, text::now())), l.warn),
            None => match text::torrent_wait(d) {
                Some(wait) => (wait.into(), l.warn),
                None => (t!("Queued").into(), l.dim),
            },
        },
        Doing::Paused => (t!("Paused").into(), l.dim),
        Doing::Failed => (t!("Failed").into(), l.bad),
        Doing::Done if state.missing.contains(&d.id) => (t!("Moved or deleted").into(), l.dim),
        Doing::Done if text::is_page(d) => (t!("Web page instead of file").into(), l.warn),
        Doing::Done if sharing.is_some_and(|s| s != qldm_ipc::torrent::Sharing::Paused) => {
            (t!("Seeding").into(), l.colours[1])
        }
        Doing::Done => (t!("Completed").into(), l.colours[1]),
    }
}

struct Moved(Column);

struct Resized;

/// A column edge that was taken with the pointer
struct Held {
    column: Column,
    from: Pixels,
    width: f32,
    is_moved: bool,
}

struct Shadow(Option<&'static str>);

impl Render for Shadow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx);
        div().when_some(self.0, |d, title| {
            d.px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(l.sheet)
                .shadow(kit::shadow(l))
                .text_color(l.ink)
                .text_size(px(12.))
                .child(title)
        })
    }
}

pub struct Table {
    store: Entity<Store>,
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Scrolls sideways if the columns do not fit.
    across: ScrollHandle,
    /// How far `across` can scroll, known after the layout.
    reach: Pixels,
    /// All downloads that match the filter, also those in closed playlists.
    order: Rc<Vec<i64>>,
    lines: Rc<Vec<Line>>,
    /// Playlists that were closed during a search, which opens all.
    closed: HashSet<String>,
    columns: Vec<(Column, f32)>,
    part: Part,
    kind: Option<Kind>,
    search: Entity<InputState>,
    held: Option<Held>,
    _news: [Subscription; 2],
}

impl Table {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search")));
        let typed = cx.subscribe(&search, |table: &mut Table, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                table.closed.clear();
                table.refilter(cx);
            }
        });
        let news = cx.observe(&store, |table: &mut Table, _, cx| {
            table.arrange(cx);
            cx.notify();
        });
        let known = |c: &ColumnWidth| Some((Column::of(&c.column)?, c.width.clamp(MIN_WIDTH, MAX_WIDTH)));
        let mut columns: Vec<_> = store.read(cx).prefs.columns.iter().filter_map(known).collect();
        if !columns.iter().any(|(c, _)| *c == Column::Name) {
            columns = Column::USUAL.map(|c| (c, c.usual_width())).into();
        }
        let mut table = Table {
            store,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            across: ScrollHandle::new(),
            reach: px(0.),
            order: Rc::default(),
            lines: Rc::default(),
            closed: HashSet::new(),
            columns,
            part: Part::All,
            kind: None,
            search,
            held: None,
            _news: [news, typed],
        };
        table.arrange(cx);
        table
    }

    fn sort(&self, cx: &App) -> Option<(Column, bool)> {
        let sort = self.store.read(cx).prefs.sort.as_ref()?;
        Some((Column::of(&sort.column)?, sort.down))
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value();
        let store = self.store.read(cx);
        let (state, sort) = (&store.state, self.sort(cx));
        let ids = arranged(state, self.part, self.kind, &words, sort);
        let is_open = |url: &str| match words.trim().is_empty() {
            true => store.open.contains(url),
            false => !self.closed.contains(url),
        };
        let lines = state.gathered(&ids, sort.is_some(), is_open);
        self.order = Rc::new(Line::all(&lines));
        self.lines = Rc::new(lines);
    }

    /// Shows or hides the downloads of a playlist.
    fn unfold(&mut self, url: &str, cx: &mut Context<Self>) {
        if self.search.read(cx).value().trim().is_empty() {
            return self.store.update(cx, |s, cx| s.unfold(url, cx));
        }
        if !self.closed.remove(url) {
            self.closed.insert(url.into());
        }
        self.arrange(cx);
        cx.notify();
    }

    /// After a change of the filter. Downloads that are not shown any more are not selected any more.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.arrange(cx);
        let order = self.order.clone();
        self.store.update(cx, |s, cx| {
            s.chosen.retain(|id| order.contains(id));
            cx.notify();
        });
        cx.notify();
    }

    /// One click sorts upwards, the second downwards, the third as usual.
    fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        let next = match self.sort(cx) {
            Some((c, false)) if c == column => Some(true),
            Some((c, true)) if c == column => None,
            _ => Some(false),
        };
        let sort = next.map(|down| Sort {
            column: column.key().into(),
            down,
        });
        self.store.update(cx, |s, cx| s.prefer(|p| p.sort = sort, cx));
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        let columns = self.columns.iter().map(|(c, width)| ColumnWidth {
            column: c.key().into(),
            width: *width,
        });
        let columns = columns.collect();
        self.store.update(cx, |s, cx| s.prefer(|p| p.columns = columns, cx));
    }

    fn toggle(&mut self, column: Column, cx: &mut Context<Self>) {
        match self.columns.iter().position(|(c, _)| *c == column) {
            Some(at) => drop(self.columns.remove(at)),
            None => self.columns.push((column, column.usual_width())),
        }
        self.keep(cx);
    }

    fn measure(&mut self, cx: &mut Context<Self>) {
        let reach = self.across.max_offset().x;
        if reach != self.reach {
            self.reach = reach;
            if is_rtl() {
                // The first column is at the right end.
                self.across.set_offset(point(-reach, px(0.)));
            }
            cx.notify();
        }
    }

    fn others(&self) -> f32 {
        let others = self.columns.iter().filter(|(c, _)| *c != Column::Name);
        others.map(|(_, w)| w).sum()
    }

    /// The shown width of the names, in a table with this space for columns.
    fn name_width(&self, room: f32) -> f32 {
        match self.columns.iter().find(|(c, _)| *c == Column::Name) {
            Some((_, width)) if *width != NAME_WIDTH => *width,
            _ => (room - self.others()).max(NAME_LEAST),
        }
    }

    fn set_width(&mut self, column: Column, width: f32) {
        if let Some(c) = self.columns.iter_mut().find(|(c, _)| *c == column) {
            c.1 = width.clamp(MIN_WIDTH, MAX_WIDTH);
        }
    }

    /// Takes the edge of a column. Two clicks give it the usual width.
    fn take(&mut self, column: Column, width: f32, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.held = None;
        if e.click_count == 2 {
            self.set_width(column, column.usual_width());
            self.keep(cx);
            return cx.notify();
        }
        let room = f32::from(self.across.bounds().size.width) - 2. * EDGE - TICK;
        self.held = Some(Held {
            column,
            from: e.position.x,
            width: if column == Column::Name {
                self.name_width(room)
            } else {
                width
            },
            is_moved: false,
        });
    }

    /// Puts a column where the pointer is.
    fn carry(&mut self, column: Column, at: Pixels, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let mut x = match is_rtl() {
            true => f32::from(bounds.right() - at),
            false => f32::from(at - bounds.left()),
        } - EDGE
            - TICK;
        let name = self.name_width(f32::from(bounds.size.width) - 2. * EDGE - TICK);
        let width = |(c, w): &(Column, f32)| if *c == Column::Name { name } else { *w };
        let mut to = self.columns.len() - 1;
        for (i, c) in self.columns.iter().enumerate() {
            if x < width(c) {
                to = i;
                break;
            }
            x -= width(c);
        }
        let Some(from) = self.columns.iter().position(|(c, _)| *c == column) else {
            return;
        };
        // Beyond the middle of a wider column, otherwise the two would change places again and again.
        let enough = match from.cmp(&to) {
            Ordering::Less => x > width(&self.columns[to]) - width(&self.columns[from]),
            Ordering::Greater => x < width(&self.columns[from]),
            Ordering::Equal => false,
        };
        if enough {
            let one = self.columns.remove(from);
            self.columns.insert(to, one);
            cx.notify();
        }
    }

    fn resize(&mut self, at: Pixels, cx: &mut Context<Self>) {
        let room = f32::from(self.across.bounds().size.width) - 2. * EDGE - TICK;
        let name = self.name_width(room).floor();
        let Some(held) = &mut self.held else { return };
        let by = f32::from(at - held.from) * if is_rtl() { -1. } else { 1. };
        let (column, width) = (held.column, held.width + by);
        if !std::mem::replace(&mut held.is_moved, true) {
            // The other columns keep their width, so that the edge follows the pointer.
            self.set_width(Column::Name, name);
        }
        self.set_width(column, width);
        cx.notify();
    }

    fn step(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        let order: Vec<i64> = self.lines.iter().filter_map(Line::id).collect();
        if let Some(id) = self.store.update(cx, |s, cx| s.step(by, extend, &order, cx)) {
            if let Some(at) = self.lines.iter().position(|line| line.id() == Some(id)) {
                self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            }
            cx.notify();
        }
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let sort = self.sort(cx);
        let cells = self.columns.iter().map(|(column, width)| {
            let (column, width) = (*column, *width);
            let title = column.title();
            let sorted = sort.filter(|(c, _)| *c == column).map(|(_, down)| down);
            let grip = div()
                .id(("edge", column as usize))
                .absolute()
                .end(px(0.))
                .top_0()
                .h_full()
                .w(px(12.))
                .row()
                .justify_end()
                .items_center()
                .cursor_col_resize()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |t, e: &MouseDownEvent, _, cx| {
                        t.take(column, width, e, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_drag(Resized, |_, _, _, cx| cx.new(|_| Shadow(None)))
                .child(div().w(px(1.)).h(px(14.)).bg(l.line));
            let said = match sorted {
                Some(false) => t!("{title}, ascending"),
                Some(true) => t!("{title}, descending"),
                None => title.into(),
            };
            div()
                .id(column.key())
                .role(Role::ColumnHeader)
                .aria_label(said)
                .relative()
                .h_full()
                .map(|d| cell(d, column, width))
                .items_center()
                .gap(px(3.))
                .cursor_pointer()
                .text_color(if sorted.is_some() { l.ink } else { l.dim })
                .hover(|s| s.text_color(l.ink))
                .on_click(cx.listener(move |t, _, _, cx| t.sort_by(column, cx)))
                .on_drag(Moved(column), move |_, _, _, cx| cx.new(|_| Shadow(Some(title))))
                .child(one_line(title))
                .when_some(sorted, |d, down| {
                    d.child(icon(if down { "down" } else { "up" }, 14., l.ink))
                })
                .child(grip)
        });
        let chosen = &self.store.read(cx).chosen;
        let some = self.order.iter().any(|id| chosen.contains(id));
        let all = some && self.order.iter().all(|id| chosen.contains(id));
        let state = match (some, all) {
            (_, true) => Toggled::True,
            (true, _) => Toggled::Mixed,
            _ => Toggled::False,
        };
        let (store, order) = (self.store.clone(), self.order.clone());
        let every = kit::tick("tick-all", t!("Select all"), state, cx, move |_, _, cx| {
            let ids: &[i64] = if all { &[] } else { &order };
            store.update(cx, |s, cx| s.choose_all(ids, cx));
        });
        div()
            .id("table-head")
            .role(Role::Row)
            .row()
            .flex_none()
            .h(px(HEAD))
            .px(px(EDGE))
            .border_b_1()
            .border_color(l.line)
            .text_size(px(12.))
            .on_drag_move(cx.listener(|t, e: &DragMoveEvent<Moved>, _, cx| {
                let column = e.drag(cx).0;
                t.carry(column, e.event.position.x, e.bounds, cx);
            }))
            .on_drag_move(cx.listener(|t, e: &DragMoveEvent<Resized>, _, cx| {
                t.resize(e.event.position.x, cx);
            }))
            .child(every.w(px(TICK)))
            .children(cells)
    }

    fn line(&self, line: &Line, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match line {
            Line::One(id) => self.row(*id, false, window, cx),
            Line::Member(id) => self.row(*id, true, window, cx),
            Line::Group(pack) => self.group(pack, cx),
            Line::Season(_, season) => {
                let l = look(cx);
                let line = div()
                    .row()
                    .items_end()
                    .w_full()
                    .h(px(height(self.store.read(cx).prefs.compact)));
                let line = line.ps(px(EDGE + TICK + INSET + 8.)).pb(px(7.)).text_color(l.dim);
                Some(line.says(t!("Season {season}")).into_any_element())
            }
        }
    }

    /// The row of a playlist, for all its downloads.
    fn group(&self, pack: &Pack, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let l = look(cx);
        let state = &store.state;
        let g = state.group_of(pack.first)?;
        let members = state.playlists().remove(pack.url.as_str())?;
        let d = whole(&members);
        let (words, ink) = status(&d, state, l);
        let running = d.state == Doing::Running;
        let colour = if running { l.key } else { l.dim };
        let amount = g.amount();
        let same = |of: &dyn Fn(&Download) -> String| {
            let first = of(members[0]);
            if members.iter().all(|d| of(d) == first) {
                first
            } else {
                String::new()
            }
        };
        let percent = format!("{:.0} %", (g.progress * 100.).floor());
        let shown = |c: Column| -> String {
            match c {
                Column::Name | Column::List => text::shown(&g.title),
                Column::Size => size_of(&d).map(text::size).unwrap_or_default(),
                Column::Progress if d.state == Doing::Done => String::new(),
                Column::Progress => percent.clone(),
                Column::Speed if d.speed > 0 => text::speed(d.speed),
                Column::Left if running => text::left(&d).map(text::duration).unwrap_or_default(),
                Column::Speed | Column::Upload | Column::Left => String::new(),
                Column::Status => words.clone(),
                Column::Connections if d.connections > 0 => d.connections.to_string(),
                Column::Connections => String::new(),
                Column::Server => text::shown(&same(&server_host)),
                Column::Source => same(&text::source),
                Column::Kind => t!("Playlist").into(),
                Column::Added => text::when(d.added_at, text::now()),
                Column::Finished => d.finished_at.map(|at| text::when(at, text::now())).unwrap_or_default(),
                Column::Folder => text::shown(&same(&|d| d.dir.display().to_string())),
                Column::Queue => same(&|d| queue_name(d, state)),
            }
        };
        let (table, url) = (cx.entity(), pack.url.clone());
        let (arrow, label) = crate::acts::unfolding(pack.is_open);
        let arrow = Button::icon_only(("unfold", pack.first as usize), arrow, label)
            .height(24.)
            .on_click(move |_, _, cx| table.update(cx, |t, cx| t.unfold(&url, cx)));
        let mut arrow = Some(arrow);
        let cells: Vec<AnyElement> =
            self.columns
                .iter()
                .map(|(column, width)| {
                    let value = shown(*column);
                    let cell = cell(div(), *column, *width).items_center().h_full();
                    match column {
                        Column::Name => cell
                            .gap(px(9.))
                            .child(icon("list", 17., colour))
                            .child(one_line(value).font_weight(gpui::FontWeight::MEDIUM))
                            .children(arrow.take())
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(if g.failed > 0 { l.warn } else { l.dim })
                                    .child(format!("{}/{}", g.done, g.all())),
                            ),
                        Column::Progress if d.state == Doing::Done => cell.child(icon("ok", 15., l.dim)),
                        Column::Progress => cell
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(bar(
                                g.progress,
                                g.speed > 0,
                                (colour, l.track, l.ink),
                                6.,
                            )))
                            .child(div().flex_none().w(px(36.)).text_end().text_color(l.dim).child(value)),
                        Column::Status => {
                            cell.gap(px(7.))
                                .child(div().flex_none().size(px(7.)).rounded_full().bg(if running {
                                    colour
                                } else {
                                    ink
                                }))
                                .child(one_line(value).pr(px(6.)).mr(px(-6.)).text_color(ink))
                        }
                        Column::Speed => cell.child(one_line(value)),
                        _ => cell.child(one_line(value).text_color(l.dim)),
                    }
                    .into_any_element()
                })
                .collect();
        let count = pack.ids.iter().filter(|id| store.chosen.contains(id)).count();
        let chosen = count == pack.ids.len();
        let state = match count {
            0 => Toggled::False,
            _ if chosen => Toggled::True,
            _ => Toggled::Mixed,
        };
        let said = [
            Column::Size,
            Column::Progress,
            Column::Speed,
            Column::Left,
            Column::Status,
        ];
        let said = said.into_iter().map(shown).filter(|s| !s.is_empty());
        let said: Vec<String> = [text::shown(&g.title), amount.clone()]
            .into_iter()
            .chain(said)
            .collect();
        let ground = if chosen { l.up } else { gpui::transparent_black() };
        let over = if chosen { l.up } else { l.up.opacity(0.55) };
        let (table, ids) = (cx.entity(), pack.ids.clone());
        let tick = kit::tick(
            ("tick-list", pack.first as usize),
            text::shown(&g.title),
            state,
            cx,
            move |_, w, cx| {
                table.update(cx, |t, cx| {
                    w.focus(&t.focus, cx);
                    t.store.update(cx, |s, cx| s.toggle_all(&ids, cx));
                })
            },
        );
        let (menu, menu_ids) = (self.store.clone(), pack.ids.clone());
        let pack = pack.clone();
        Some(
            div()
                .id(("table-list", pack.first as usize))
                .role(Role::ListItem)
                .aria_label(SharedString::from(said.join(", ")))
                .aria_selected(chosen)
                .aria_expanded(pack.is_open)
                .row()
                .w_full()
                .h(px(height(store.prefs.compact)))
                .px(px(EDGE))
                .bg(ground)
                .hover(move |s| s.bg(over))
                .border_b_1()
                .border_color(l.line.opacity(0.45))
                .on_click(cx.listener(move |t, e: &ClickEvent, w, cx| {
                    w.focus(&t.focus, cx);
                    if e.click_count() == 2 {
                        return t.unfold(&pack.url, cx);
                    }
                    t.store.update(cx, |s, cx| s.click_list(&pack.url, &pack.ids, e, cx));
                }))
                .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                    menu.update(cx, |s, cx| s.menu_of(&menu_ids, e.position, cx));
                })
                .child(tick.w(px(TICK)))
                .children(cells)
                .into_any_element(),
        )
    }

    fn row(&self, id: i64, is_inside: bool, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let l = look(cx);
        let d = store.state.downloads.get(&id)?;
        let chosen = store.chosen.contains(&id);
        let colour = l.colours[store.state.colour(id).unwrap_or(REST)];
        let (words, ink) = status(d, &store.state, l);
        let name = text::name(d);
        let running = d.state == Doing::Running;
        let quiet = d.state == Doing::Done || d.state == Doing::Paused;
        let shown = |c: Column| -> String {
            match c {
                Column::Name => name.clone(),
                Column::Size => size_of(d).map(text::size).unwrap_or_default(),
                Column::Progress if d.state == Doing::Done => String::new(),
                Column::Progress => text::percent(d).unwrap_or_default(),
                Column::Speed if running && d.speed > 0 => text::speed(d.speed),
                Column::Left if running => text::left(d).map(text::duration).unwrap_or_default(),
                Column::Upload if giving(d) > 0 => text::speed(giving(d)),
                Column::Speed | Column::Upload | Column::Left => String::new(),
                Column::Status => words.clone(),
                Column::Connections if d.connections > 0 => d.connections.to_string(),
                Column::Connections => String::new(),
                Column::Server => text::shown(&server_host(d)),
                Column::Source => text::source(d),
                Column::Kind => kind_of(d),
                Column::Added => text::when(d.added_at, text::now()),
                Column::Finished => d.finished_at.map(|at| text::when(at, text::now())).unwrap_or_default(),
                Column::Folder => text::shown(&d.dir.display().to_string()),
                Column::Queue => queue_name(d, &store.state),
                Column::List => d.list.as_ref().map(|l| text::shown(&l.title)).unwrap_or_default(),
            }
        };
        let cells: Vec<AnyElement> = self
            .columns
            .iter()
            .map(|(column, width)| {
                let value = shown(*column);
                let cell = cell(div(), *column, *width).items_center().h_full();
                match column {
                    Column::Name => cell
                        .gap(px(9.))
                        .when(is_inside, |c| c.ps(px(8. + INSET)))
                        .child(icon(
                            Kind::of_download(d).icon(),
                            17.,
                            if running { colour } else { l.dim },
                        ))
                        .child(one_line(text::shown(&value)).font_weight(gpui::FontWeight::MEDIUM)),
                    Column::Progress if d.state == Doing::Done => cell.child(icon("ok", 15., l.dim)),
                    Column::Progress => {
                        let pieces = store.state.pieces.get(&id);
                        let bar = strip(d, pieces, if quiet { l.dim } else { colour }, l.track, l.ink, 6.);
                        cell.gap(px(8.))
                            .child(div().flex_1().min_w_0().child(bar))
                            .child(div().flex_none().w(px(36.)).text_end().text_color(l.dim).child(value))
                    }
                    Column::Status => cell
                        .gap(px(7.))
                        .child(div().flex_none().size(px(7.)).rounded_full().bg(match running {
                            true => colour,
                            false => ink,
                        }))
                        // Marks at the end of a word, as in Bengali, begin at or beyond its end and would be left out.
                        .child(one_line(value.clone()).pr(px(6.)).mr(px(-6.)).text_color(ink)),
                    Column::Server => {
                        let address = d.server.as_ref().and_then(|s| s.address);
                        let country = address.and_then(Country::of);
                        cell.gap(px(7.))
                            .children(country.map(|c| flag(c, 18., window)))
                            .child(one_line(value).text_color(l.dim))
                    }
                    Column::Speed | Column::Upload => cell.child(one_line(value)),
                    _ => cell.child(one_line(value).text_color(l.dim)),
                }
                .into_any_element()
            })
            .collect();
        let said = [
            Column::Name,
            Column::Size,
            Column::Progress,
            Column::Speed,
            Column::Left,
            Column::Status,
        ];
        let said: Vec<String> = said.into_iter().map(shown).filter(|s| !s.is_empty()).collect();
        let ground = if chosen { l.up } else { gpui::transparent_black() };
        let over = if chosen { l.up } else { l.up.opacity(0.55) };
        let menu = self.store.clone();
        let table = cx.entity();
        let state = if chosen { Toggled::True } else { Toggled::False };
        let tick = kit::tick(("tick", id as usize), text::shown(&name), state, cx, move |e, w, cx| {
            let extend = e.modifiers().shift;
            table.update(cx, |t, cx| {
                w.focus(&t.focus, cx);
                let order = t.order.clone();
                t.store.update(cx, |s, cx| match extend {
                    true => s.choose_to(id, &order, cx),
                    false => s.toggle(id, cx),
                });
            })
        });
        Some(
            div()
                .id(("table-row", id as usize))
                .role(Role::ListItem)
                .aria_label(SharedString::from(said.join(", ")))
                .aria_selected(chosen)
                .row()
                .w_full()
                .h(px(height(store.prefs.compact)))
                .px(px(EDGE))
                .bg(ground)
                .hover(move |s| s.bg(over))
                .border_b_1()
                .border_color(l.line.opacity(0.45))
                .on_click(cx.listener(move |t, e: &ClickEvent, w, cx| {
                    w.focus(&t.focus, cx);
                    let order = t.order.clone();
                    t.store.update(cx, |s, cx| s.click(id, e, &order, cx));
                }))
                .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                    menu.update(cx, |s, cx| s.menu(id, e.position, cx));
                })
                .child(tick.w(px(TICK)))
                .children(cells)
                .into_any_element(),
        )
    }

    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let chosen: Vec<i64> = store.chosen.iter().copied().collect();
        let may = offered(&store.state, &chosen).concat();
        let counts = Part::ALL.map(|part| store.state.downloads.values().filter(|d| part.has(d)).count());
        let details = store.details;
        let act = |act: Act| {
            let (store, ids) = (self.store.clone(), chosen.clone());
            Button::icon_only(act.label(), act.icon(), act.label())
                .height(30.)
                .disabled(!may.contains(&act))
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.act(act, ids.clone(), cx)))
        };
        let parts = Part::ALL.into_iter().zip(counts).filter_map(|(part, count)| {
            let on = self.part == part;
            // Most of the time nothing has failed, and nothing is paused.
            if count == 0 && !on && part != Part::All {
                return None;
            }
            let name = match part {
                Part::All => part.name().to_owned(),
                _ => format!("{} {}", part.name(), text::number(count as u64)),
            };
            let choose = cx.listener(move |t: &mut Table, _: &ClickEvent, _, cx| {
                t.part = part;
                t.refilter(cx);
            });
            Some(chip(("part", part as usize), name, on, cx, choose))
        });
        let kinds: Vec<(SharedString, bool)> = std::iter::once((t!("All types").into(), self.kind.is_none()))
            .chain(Kind::FILTERS.map(|k| (k.many().into(), self.kind == Some(k))))
            .collect();
        let table = cx.entity();
        let by_kind = kit::pick(
            "kind",
            t!("Type"),
            self.kind.map_or(t!("All types"), Kind::many),
            kinds,
            cx,
            move |i, _, cx| {
                table.update(cx, |t, cx| {
                    t.kind = i.checked_sub(1).map(|i| Kind::FILTERS[i]);
                    t.refilter(cx);
                })
            },
        );
        let columns = Column::ALL[1..].iter();
        let columns = columns.map(|c| (c.title().into(), self.columns.iter().any(|(there, _)| there == c)));
        let table = cx.entity();
        let toggle: kit::Choose = Rc::new(move |i, _, cx| table.update(cx, |t, cx| t.toggle(Column::ALL[i + 1], cx)));
        let columns = kit::menu_button("columns", "columns", t!("Columns"), cx).dropdown_menu(kit::choices_menu(
            columns.collect(),
            usize::MAX,
            toggle,
        ));
        let search = div()
            .row()
            .items_center()
            .flex_none()
            .w(px(if details { 82. } else { 170. }))
            .h(px(30.))
            .ps(px(9.))
            .rounded(l.capsule(8.))
            .rim(&l)
            .bg(l.up2)
            .child(icon("find", 15., l.dim))
            .child(
                Input::new(&self.search)
                    .appearance(false)
                    .aria_label(t!("Search the downloads"))
                    .text_size(px(13.)),
            );
        let panel = self.store.clone();
        let list = self.store.clone();
        div()
            .row()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(SIDE - px(EDGE))
            .pb(px(8.))
            .child(act(Act::Resume))
            .child(act(Act::Pause))
            .child(act(Act::Reveal))
            .child(act(Act::Remove))
            .child(div().flex_none().w(px(1.)).h(px(18.)).mx(px(4.)).bg(l.line))
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(6.))
                    .children(parts),
            )
            // The details panel leaves less room.
            .children((!details || self.kind.is_some()).then_some(by_kind))
            .child(search)
            .child(columns)
            .child(
                Button::icon_only("side-panel", "panel", t!("Details panel"))
                    .height(30.)
                    .on_click(move |_, _, cx| {
                        panel.update(cx, |s, cx| match s.focus {
                            _ if details => s.close_details(cx),
                            Some(id) => s.open_details(id, cx),
                            None => {
                                s.details = true;
                                cx.notify();
                            }
                        })
                    }),
            )
            .child(
                Button::icon_only("as-list", "list", t!("Show as list"))
                    .height(30.)
                    .on_click(move |_, _, cx| list.update(cx, |s, cx| s.prefer(|p| p.view = View::List, cx))),
            )
    }
}

fn height(compact: bool) -> f32 {
    if compact { 36. } else { 46. }
}

fn cell<E: Styled + ParentElement>(cell: E, column: Column, width: f32) -> E {
    let cell = cell.row().px(px(8.)).overflow_hidden();
    let cell = match column {
        Column::Name if width == NAME_WIDTH => cell.flex_1().min_w(px(NAME_LEAST)),
        _ => cell.flex_none().w(px(width)),
    };
    if column.is_number() { cell.justify_end() } else { cell }
}

impl Render for Table {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let table = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| drop(table.update(cx, Self::measure)));
        if self.held.as_ref().is_some_and(|h| h.is_moved) && !cx.has_active_drag() {
            // The edge was let go, maybe outside the table.
            self.held = None;
            cx.defer_in(window, |table, _, cx| table.keep(cx));
        }
        let count = self.lines.len();
        let table = cx.entity();
        let mut rows = uniform_list("table-rows", count, move |range, window, cx| {
            table.update(cx, |t, cx| {
                let lines = t.lines.clone();
                let rows = lines.get(range).unwrap_or_default().iter();
                rows.map(|line| t.line(line, window, cx).unwrap_or_else(|| div().into_any_element()))
                    .collect::<Vec<_>>()
            })
        })
        .track_scroll(&self.scroll)
        .size_full();
        // The wheel moves either the rows or the columns.
        rows.interactivity().base_style.restrict_scroll_to_axis = Some(true);
        let is_empty = self.store.read(cx).state.downloads.is_empty();
        let nothing = (count == 0).then(|| {
            let words = match is_empty {
                true => t!("Downloads appear here. Paste a link above, or start a download in your browser."),
                false => t!("No downloads match the filter."),
            };
            div()
                .absolute()
                .inset_0()
                .top(px(HEAD))
                .row()
                .items_center()
                .justify_center()
                .text_color(l.dim)
                .child(words)
        });
        let wide = self.others() + self.name_width(0.) + 2. * EDGE + TICK;
        let content = div()
            .id("table-place")
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.across)
            .when(self.reach > px(0.), |d| d.pb(px(BAR)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .w_full()
                    .min_w(px(wide))
                    .child(self.head(cx))
                    .child(
                        div()
                            .id("table")
                            .role(Role::List)
                            .aria_label(t!("Downloads"))
                            .key_context("Downloads")
                            .track_focus(&self.focus)
                            .flex_1()
                            .min_h_0()
                            .child(rows),
                    ),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .on_action(cx.listener(|t, _: &crate::keys::Up, _, cx| t.step(-1, false, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::Down, _, cx| t.step(1, false, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::MoreUp, _, cx| t.step(-1, true, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::MoreDown, _, cx| t.step(1, true, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::All, _, cx| {
                let all = t.order.iter().copied().collect();
                t.store.update(cx, |s, cx| {
                    s.chosen = all;
                    cx.notify();
                });
            }))
            .on_drop(cx.listener(|t, _: &Moved, _, cx| t.keep(cx)))
            .child(self.tools(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(SIDE - px(2. * EDGE))
                    .child(content)
                    .children(nothing)
                    .vertical_scrollbar(&self.scroll)
                    .when(self.reach > px(0.), |d| d.horizontal_scrollbar(&self.across)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Demo;

    #[test]
    fn sorted_and_filtered() {
        let mut state = State::default();
        state.take(Demo::new().changes(true));
        let of = |ids: &[i64]| ids.iter().map(|id| state.downloads[id].clone()).collect::<Vec<_>>();
        let all = arranged(&state, Part::All, None, "", None);
        assert_eq!(all.len(), state.downloads.len());
        assert!(of(&all).is_sorted_by_key(rank));
        let sizes = arranged(&state, Part::All, None, "", Some((Column::Size, true)));
        assert!(of(&sizes).is_sorted_by_key(|d| std::cmp::Reverse(size_of(d))));
        let names = arranged(&state, Part::All, None, "", Some((Column::Name, false)));
        assert!(of(&names).is_sorted_by_key(|d| text::name(d).to_lowercase()));
        let done = arranged(&state, Part::Done, None, "", None);
        assert!(!done.is_empty() && of(&done).iter().all(|d| d.state == Doing::Done));
        let found = arranged(&state, Part::All, Some(Kind::Video), "harbour", None);
        assert!(!found.is_empty() && of(&found).iter().all(|d| text::name(d).contains("Harbour")));
    }

    #[test]
    fn a_playlist_is_sorted_like_one_download() {
        let list = |d: &Download| d.list.as_ref().map(|l| l.url.clone());
        let mut state = State::default();
        let mut demo = Demo::new();
        demo.playlist();
        state.take(demo.changes(true));
        for column in Column::ALL {
            for down in [false, true] {
                let order = arranged(&state, Part::All, None, "", Some((column, down)));
                let of = order.iter().map(|id| list(&state.downloads[id]).is_some());
                let places: Vec<usize> = of.enumerate().filter_map(|(i, is)| is.then_some(i)).collect();
                assert_eq!(places.len(), 12);
                assert_eq!(places[11] - places[0], 11, "{column:?} {down}");
            }
        }
    }

    #[test]
    fn torrents_show_what_they_upload() {
        let mut state = State::default();
        state.take(Demo::new().changes(true));
        let order = arranged(&state, Part::All, None, "", Some((Column::Upload, true)));
        assert!(giving(&state.downloads[&order[0]]) > 0 && giving(&state.downloads[&order[1]]) == 0);
    }

    #[test]
    fn every_column_has_its_own_name() {
        for (i, c) in Column::ALL.into_iter().enumerate() {
            assert_eq!(Column::of(c.key()), Some(c));
            assert!(Column::ALL[..i].iter().all(|other| other.title() != c.title()));
        }
    }
}
