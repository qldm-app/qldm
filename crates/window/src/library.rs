//! The *Library* page.

use qldm_language::t;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, MouseButton, MouseDownEvent, ObjectFit,
    Render, RenderImage, Role, ScrollHandle, Subscription, Window, div, img, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement;
use qldm_ipc::Download;

use crate::acts::unfold;
use crate::kit::{self, Button, Says, chip, icon, one_line};
use crate::look::{SIDE, TITLE, Type, look};
use crate::side::Side as _;
use crate::stack::Stack;
use crate::state::{Line, Order, Pack};
use crate::store::{Page, Store};
use crate::text::{self, Kind};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    Day(String),
    Tiles(Vec<Tile>),
    Line(i64),
    Inside(i64),
    Pack(Pack),
    Season(String, u32),
    Space,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Tile {
    File(i64),
    Pack(Pack),
}

impl Tile {
    /// The download with the picture
    fn id(&self) -> i64 {
        match self {
            Tile::File(id) => *id,
            Tile::Pack(pack) => pack.first,
        }
    }
}

pub struct Library {
    store: Entity<Store>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    rows: Stack<Row>,
    /// The downloads that are visible when scrolling
    order: Vec<i64>,
    /// Also those of closed playlists
    all: Vec<i64>,
    kind: Option<Kind>,
    sorted: Order,
    dense: bool,
    columns: usize,
    pictures: Pictures,
    _news: Subscription,
}

#[derive(Default)]
struct Pictures {
    of: HashMap<i64, Option<Arc<RenderImage>>>,
    wanted: Vec<(i64, PathBuf)>,
    busy: usize,
}

const SPARE: usize = 24;

const TILE: f32 = 206.;
const GAP: f32 = 18.;
const PICTURE: f32 = 122.;

impl Library {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |this: &mut Library, _, cx| {
            this.arrange(cx);
            if this.store.read(cx).page != Page::Library {
                this.forget_pictures(&HashSet::new(), 0, cx);
            }
            cx.notify();
        });
        let mut this = Library {
            store,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rows: Stack::default(),
            order: Vec::new(),
            all: Vec::new(),
            kind: None,
            sorted: Order::Newest,
            dense: false,
            columns: 5,
            pictures: Pictures::default(),
            _news: news,
        };
        this.arrange(cx);
        this
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let days = store.state.library(self.kind, "", self.sorted, text::now());
        let compact = store.prefs.compact;
        let (high, line) = if compact { (40., 32.) } else { (48., 40.) };
        let ids: Vec<i64> = days.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
        let lines = store.state.gathered(&ids, false, |url| store.open.contains(url));
        self.order = lines.iter().filter_map(Line::id).collect();
        self.all = Line::all(&lines);
        // A playlist is shown on the day of its last download.
        let day_of: HashMap<i64, &String> = days
            .iter()
            .flat_map(|(day, ids)| ids.iter().map(move |id| (*id, day)))
            .collect();
        let mut rows = Vec::new();
        let mut tiles: Vec<Tile> = Vec::new();
        let columns = self.columns;
        let flush = |rows: &mut Vec<(Row, f32)>, tiles: &mut Vec<Tile>| {
            rows.extend(tiles.chunks(columns).map(|c| (Row::Tiles(c.to_vec()), PICTURE + 72.)));
            tiles.clear();
        };
        let (mut last, mut is_inside) = ("", false);
        for one in lines {
            let first = match &one {
                Line::One(id) => Some(*id),
                Line::Group(pack) => Some(pack.first),
                _ => None,
            };
            if let Some(day) = first.and_then(|id| day_of.get(&id)) {
                if is_inside || *day != last {
                    flush(&mut rows, &mut tiles);
                }
                is_inside = false;
                if *day != last {
                    rows.push((Row::Day((*day).clone()), high));
                    last = day;
                }
            }
            match one {
                Line::One(id) if self.dense => rows.push((Row::Line(id), line)),
                Line::Member(id) if self.dense => rows.push((Row::Inside(id), line)),
                Line::One(id) | Line::Member(id) => tiles.push(Tile::File(id)),
                Line::Group(pack) if !self.dense && !pack.is_open => tiles.push(Tile::Pack(pack)),
                Line::Group(pack) => {
                    flush(&mut rows, &mut tiles);
                    is_inside = pack.is_open;
                    rows.push((Row::Pack(pack), if self.dense { line } else { high }));
                }
                Line::Season(url, season) => {
                    flush(&mut rows, &mut tiles);
                    rows.push((Row::Season(url, season), line));
                }
            }
        }
        flush(&mut rows, &mut tiles);
        rows.push((Row::Space, 24.));
        self.rows.set(rows, false);
    }

    fn want_pictures(&mut self, seen: &[i64], scale: f32, cx: &mut Context<Self>) {
        let state = &self.store.read(cx).state;
        let there = seen.iter().filter(|id| !state.missing.contains(id));
        let new = there.filter(|id| !self.pictures.of.contains_key(id));
        let new: Vec<(i64, PathBuf)> = new
            .filter_map(|id| Some((*id, state.downloads.get(id)?.file.clone()?)))
            .collect();
        self.pictures.wanted.retain(|(id, _)| seen.contains(id));
        for one in new {
            if !self.pictures.wanted.contains(&one) {
                self.pictures.wanted.push(one);
            }
        }
        self.make_pictures(scale, cx);
    }

    fn make_pictures(&mut self, scale: f32, cx: &mut Context<Self>) {
        while self.pictures.busy < 2
            && let Some((id, file)) = self.pictures.wanted.pop()
        {
            self.pictures.busy += 1;
            self.pictures.of.insert(id, None);
            let system = self.store.read(cx).system.clone();
            let size = move |points: f32| (points * scale).ceil() as u32;
            let made = cx.background_spawn(async move {
                let p = system.preview(&file, size(TILE), size(PICTURE))?;
                let points = image::RgbaImage::from_raw(p.width, p.height, p.points)?;
                Some(Arc::new(RenderImage::new(vec![image::Frame::new(points)])))
            });
            cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
                let made = made.await;
                let _ = this.update(cx, |this: &mut Library, cx| {
                    this.pictures.busy -= 1;
                    if made.is_some() && this.store.read(cx).page == Page::Library {
                        this.pictures.of.insert(id, made);
                        cx.notify();
                    }
                    this.make_pictures(scale, cx);
                });
            })
            .detach();
        }
    }

    /// Limits the memory used by thumbnails.
    fn forget_pictures(&mut self, seen: &HashSet<i64>, spare: usize, cx: &mut Context<Self>) {
        let away = |(id, p): (&i64, &Option<Arc<RenderImage>>)| (p.is_some() && !seen.contains(id)).then_some(*id);
        let away: Vec<i64> = self.pictures.of.iter().filter_map(away).collect();
        if spare == 0 {
            self.pictures.wanted.clear();
            self.pictures.of.retain(|_, p| p.is_some());
        } else if away.len() <= 2 * spare {
            return;
        }
        for id in away.into_iter().skip(spare) {
            if let Some(Some(picture)) = self.pictures.of.remove(&id) {
                cx.defer(move |cx| cx.drop_image(picture, None));
            }
        }
    }

    fn click(&mut self, id: i64, e: &ClickEvent, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.click(id, e, &self.order, cx));
    }

    fn step(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        let Some(id) = self.store.update(cx, |s, cx| s.step(by, extend, &self.order, cx)) else {
            return;
        };
        let line = self
            .rows
            .place(&Row::Line(id))
            .or_else(|| self.rows.place(&Row::Inside(id)));
        if let Some(place) = line.or_else(|| self.tiles_with(id)) {
            kit::reveal(&self.scroll, place);
        }
    }

    fn tiles_with(&self, id: i64) -> Option<(f32, f32)> {
        self.rows
            .find(|r| matches!(r, Row::Tiles(tiles) if tiles.contains(&Tile::File(id))))
    }

    fn file(&self, d: &Download, said: String, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let id = d.id;
        let chosen = self.store.read(cx).chosen.contains(&id);
        let menu = self.store.clone();
        div()
            .id(("file", id as usize))
            .group("file")
            .role(Role::ListItem)
            .aria_label(said)
            .aria_selected(chosen)
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                w.focus(&this.focus, cx);
                this.click(id, e, cx);
            }))
            .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                menu.update(cx, |s, cx| s.menu(id, e.position, cx));
            })
    }

    fn tile(&self, id: i64, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let Some(d) = store.state.downloads.get(&id).cloned() else {
            return div().into_any_element();
        };
        let l = look(cx).clone();
        let (chosen, gone) = (store.chosen.contains(&id), store.state.missing.contains(&id));
        let name = text::name(&d);
        let kind = Kind::of_download(&d);
        let place = if gone {
            t!("Moved or deleted").into()
        } else {
            d.dir.display().to_string()
        };
        let below = text::list([&text::size(d.done), &place]);
        let end = text::extension(&name).to_uppercase();
        let edge = if chosen { l.ink } else { l.line };
        let picture = self.pictures.of.get(&id).cloned().flatten().filter(|_| !gone);
        self.file(&d, format!("{name}, {below}"), cx)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .h(px(PICTURE))
                    .w_full()
                    .rounded(l.round(12.))
                    .rim(&l)
                    .border(px(if chosen { 2. } else { 1. }))
                    .border_color(edge)
                    .bg(l.up)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .group_hover("file", |s| s.bg(l.up2))
                    .map(|d| match picture {
                        Some(p) => d.child(
                            img(p)
                                .size_full()
                                .rounded(l.round(if chosen { 10. } else { 11. }))
                                .object_fit(ObjectFit::Cover),
                        ),
                        None => d
                            .child(icon(if gone { "warn" } else { kind.icon() }, 20., l.dim))
                            .child(div().title(25.).line_height(px(30.)).child(if end.is_empty() {
                                "FILE".into()
                            } else {
                                end
                            })),
                    }),
            )
            .child(one_line(text::shown(&name)).strong().mt(px(9.)))
            .child(div().truncate().text_color(l.dim).child(text::shown(&below)))
            .into_any_element()
    }

    /// A playlist, as a tile or as a line
    fn pack(&self, pack: &Pack, said: String, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let chosen = pack.ids.iter().all(|id| self.store.read(cx).chosen.contains(id));
        let (menu, ids) = (self.store.clone(), pack.ids.clone());
        let pack = pack.clone();
        div()
            .id(("playlist", pack.first as usize))
            .group("file")
            .role(Role::ListItem)
            .aria_label(said)
            .aria_selected(chosen)
            .aria_expanded(pack.is_open)
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                w.focus(&this.focus, cx);
                this.store.update(cx, |s, cx| s.click_list(&pack.url, &pack.ids, e, cx));
            }))
            .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                menu.update(cx, |s, cx| s.menu_of(&ids, e.position, cx));
            })
    }

    /// The title, and the number and size of the downloads
    fn about(&self, pack: &Pack, cx: &App) -> (String, String) {
        let state = &self.store.read(cx).state;
        let Some(g) = state.group_of(pack.first) else {
            return Default::default();
        };
        let ids = pack.ids.iter();
        let size = ids.filter_map(|id| state.downloads.get(id)).map(|d| d.done).sum();
        (text::shown(&g.title), text::list([&g.amount(), &text::size(size)]))
    }

    fn unfold(&self, pack: &Pack) -> Button {
        unfold(&self.store, &pack.url, pack.first, pack.is_open)
    }

    fn pack_tile(&self, pack: &Pack, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let chosen = pack.ids.iter().all(|id| self.store.read(cx).chosen.contains(id));
        let (title, about) = self.about(pack, cx);
        let picture = self.pictures.of.get(&pack.first).cloned().flatten();
        let edge = if chosen { l.ink } else { l.line };
        // The edges of two more files behind the picture
        let behind = |top: f32, side: f32| {
            let part = div()
                .absolute()
                .top(px(top))
                .start(px(side))
                .end(px(side))
                .h(px(5.))
                .overflow_hidden();
            part.child(
                div()
                    .h(px(24.))
                    .rounded(l.round(12.))
                    .border_1()
                    .border_color(l.line)
                    .bg(l.up2),
            )
        };
        self.pack(pack, format!("{title}, {about}"), cx)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .relative()
                    .h(px(PICTURE))
                    .w_full()
                    .child(behind(0., 16.))
                    .child(behind(5., 8.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .top(px(10.))
                            .rounded(l.round(12.))
                            .rim(&l)
                            .border(px(if chosen { 2. } else { 1. }))
                            .border_color(edge)
                            .bg(l.up)
                            .row()
                            .items_center()
                            .justify_center()
                            .group_hover("file", |s| s.bg(l.up2))
                            .map(|d| match picture {
                                Some(p) => d.child(
                                    img(p)
                                        .size_full()
                                        .rounded(l.round(if chosen { 10. } else { 11. }))
                                        .object_fit(ObjectFit::Cover),
                                ),
                                None => d.child(icon("list", 26., l.dim)),
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(18.))
                            .end(px(8.))
                            .rounded(l.round(8.))
                            .bg(l.sheet)
                            .child(self.unfold(pack)),
                    ),
            )
            .child(one_line(title).strong().mt(px(9.)))
            .child(div().truncate().text_color(l.dim).child(about))
            .into_any_element()
    }

    fn pack_line(&self, pack: &Pack, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let chosen = pack.ids.iter().all(|id| store.chosen.contains(id));
        let first = store.state.downloads.get(&pack.first);
        let time = first.map(|d| text::time(d.finished_at.unwrap_or(d.added_at)));
        let (title, about) = self.about(pack, cx);
        self.pack(pack, format!("{title}, {about}"), cx)
            .size_full()
            .mx(px(-14.))
            .px(px(14.))
            .row()
            .items_center()
            .gap(px(14.))
            .rounded(px(10.))
            .when(chosen, |r| r.bg(l.up))
            .hover(|s| s.bg(l.up.opacity(0.7)))
            .child(icon("list", 20., l.dim))
            .child(
                div()
                    .row()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .child(one_line(title).font_weight(gpui::FontWeight::MEDIUM))
                    .child(self.unfold(pack)),
            )
            .child(div().flex_none().text_color(l.dim).child(about))
            .child(div().w(px(52.)).flex_none().text_end().text_color(l.dim).children(time))
            .into_any_element()
    }

    fn line(&self, id: i64, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let Some(d) = store.state.downloads.get(&id).cloned() else {
            return div().into_any_element();
        };
        let l = look(cx).clone();
        let (chosen, gone) = (store.chosen.contains(&id), store.state.missing.contains(&id));
        let name = text::name(&d);
        let place = if gone {
            t!("Moved or deleted").into()
        } else {
            d.dir.display().to_string()
        };
        let size = text::size(d.done);
        let time = text::time(d.finished_at.unwrap_or(d.added_at));
        self.file(&d, format!("{name}, {size}, {place}"), cx)
            .size_full()
            .mx(px(-14.))
            .px(px(14.))
            .row()
            .items_center()
            .gap(px(14.))
            .rounded(px(10.))
            .when(chosen, |r| r.bg(l.up))
            .hover(|s| s.bg(l.up.opacity(0.7)))
            .child(icon(
                if gone { "warn" } else { Kind::of_download(&d).icon() },
                20.,
                l.dim,
            ))
            .child(
                one_line(text::shown(&name))
                    .flex_1()
                    .font_weight(gpui::FontWeight::MEDIUM),
            )
            .child(one_line(text::shown(&place)).w(px(220.)).flex_none().text_color(l.dim))
            .child(div().w(px(76.)).flex_none().text_end().text_color(l.dim).child(size))
            .child(div().w(px(52.)).flex_none().text_end().text_color(l.dim).child(time))
            .into_any_element()
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let change = move |f: fn(&mut Library)| {
            let this = this.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                this.update(cx, |t, cx| {
                    f(t);
                    t.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    t.arrange(cx);
                    cx.notify();
                })
            }
        };
        let filter = |kind: Option<Kind>, name: &'static str| {
            chip(
                name,
                name,
                self.kind == kind,
                cx,
                cx.listener(move |t, _, _, cx| {
                    t.kind = kind;
                    t.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    t.arrange(cx);
                    cx.notify();
                }),
            )
        };
        let narrow = self.scroll.bounds().size.width < px(880.);
        let filters = || {
            div()
                .row()
                .flex_wrap()
                .min_w_0()
                .gap(px(8.))
                .child(filter(None, t!("All")))
                .children(Kind::FILTERS.map(|k| filter(Some(k), k.many())))
        };
        let sorted = match self.sorted {
            Order::Newest => t!("Newest first"),
            Order::Name => t!("Name"),
            Order::Largest => t!("Size"),
        };
        let next: fn(&mut Library) = |t| {
            t.sorted = match t.sorted {
                Order::Newest => Order::Name,
                Order::Name => Order::Largest,
                Order::Largest => Order::Newest,
            }
        };
        let (view, tip) = if self.dense {
            ("tiles", t!("Grid view"))
        } else {
            ("list", t!("List view"))
        };
        div()
            .row()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(SIDE)
            .pt(px(24.))
            .pb(px(6.))
            .child(
                div()
                    .id("library-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(t!("Completed"))
                    .title(28.)
                    .line_height(px(36.))
                    .me(px(18.))
                    .child(t!("Completed")),
            )
            .child(if narrow { div().flex_1() } else { filters().flex_1() })
            .child(Button::new("sort", sorted).height(32.).quiet().on_click(change(next)))
            .child(
                Button::icon_only("view", view, tip)
                    .height(32.)
                    .on_click(change(|t| t.dense = !t.dense)),
            )
            .when(narrow, |d| d.flex_wrap().child(filters().w_full()))
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let size = self.scroll.bounds().size;
        let wide = f32::from(size.width) - 2. * f32::from(SIDE);
        if wide > 100. {
            let columns = (((wide + GAP) / TILE) as usize).clamp(2, 8);
            if columns != self.columns {
                self.columns = columns;
                self.arrange(cx);
            }
        } else {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let from = -f32::from(self.scroll.offset().y);
        let view = if size.height > px(0.) {
            size.height
        } else {
            window.viewport_size().height
        };
        let mut rows = Vec::new();
        let all = self.rows.seen(from - 200., from + f32::from(view) + 200.);
        if self.store.read(cx).page == Page::Library {
            let tiles = all.iter().filter_map(|s| match &s.key {
                Row::Tiles(tiles) => Some(tiles.iter().map(Tile::id)),
                _ => None,
            });
            let ids: Vec<i64> = tiles.flatten().collect();
            self.want_pictures(&ids, window.scale_factor(), cx);
            self.forget_pictures(&ids.into_iter().collect(), SPARE, cx);
        }
        for seen in all {
            let row = match seen.key {
                Row::Day(day) => div()
                    .size_full()
                    .row()
                    .items_end()
                    .pb(px(11.))
                    .name()
                    .child(day)
                    .into_any_element(),
                Row::Tiles(tiles) => {
                    let empty = self.columns - tiles.len();
                    let tile = |tile: &Tile| match tile {
                        Tile::File(id) => self.tile(*id, cx),
                        Tile::Pack(pack) => self.pack_tile(pack, cx),
                    };
                    let tiles: Vec<AnyElement> = tiles.iter().map(tile).collect();
                    let tiles = div().size_full().row().gap(px(GAP)).children(tiles);
                    tiles
                        .children((0..empty).map(|_| div().flex_1().min_w_0()))
                        .into_any_element()
                }
                Row::Line(id) => self.line(id, cx),
                Row::Inside(id) => div()
                    .size_full()
                    .ps(px(24.))
                    .child(self.line(id, cx))
                    .into_any_element(),
                Row::Pack(pack) => self.pack_line(&pack, cx),
                Row::Season(_, season) => div()
                    .size_full()
                    .row()
                    .items_end()
                    .ps(px(if self.dense { 24. } else { 0. }))
                    .pb(px(8.))
                    .text_color(l.dim)
                    .says(t!("Season {season}"))
                    .into_any_element(),
                Row::Space => continue,
            };
            rows.push(
                div()
                    .absolute()
                    .start(SIDE)
                    .end(SIDE)
                    .top(px(seen.top))
                    .h(px(seen.height))
                    .child(row),
            );
        }
        let nothing = self.all.is_empty();
        let list = div()
            .id("library-list")
            .role(Role::List)
            .aria_label(t!("Completed files"))
            .key_context("Downloads")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().relative().w_full().h(px(self.rows.height())).children(rows));
        div()
            .flex()
            .flex_col()
            .size_full()
            .on_action(cx.listener(|t, _: &crate::keys::Up, _, cx| {
                t.step(if t.dense { -1 } else { -(t.columns as isize) }, false, cx)
            }))
            .on_action(cx.listener(|t, _: &crate::keys::Down, _, cx| {
                t.step(if t.dense { 1 } else { t.columns as isize }, false, cx)
            }))
            .on_action(cx.listener(|t, _: &crate::keys::Left, _, cx| t.step(-1, false, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::Right, _, cx| t.step(1, false, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::MoreUp, _, cx| t.step(-1, true, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::MoreDown, _, cx| t.step(1, true, cx)))
            .on_action(cx.listener(|t, _: &crate::keys::All, _, cx| {
                let all = t.all.iter().copied().collect();
                t.store.update(cx, |s, cx| {
                    s.chosen = all;
                    cx.notify();
                });
            }))
            .child(self.head(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.scroll)
                    .when(nothing, |d| {
                        let words = if self.kind.is_some() {
                            t!("No files of this type.")
                        } else {
                            t!("Completed downloads appear here.")
                        };
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .row()
                                .items_center()
                                .justify_center()
                                .text_color(l.dim)
                                .child(div().font_family(TITLE).text_size(px(17.)).says(words)),
                        )
                    }),
            )
    }
}
