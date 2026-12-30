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

use crate::kit::{self, Button, Says, chip, icon, one_line};
use crate::look::{SIDE, TITLE, Type, look};
use crate::side::Side as _;
use crate::stack::Stack;
use crate::state::Order;
use crate::store::{Page, Store};
use crate::text::{self, Kind};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    Day(String),
    Tiles(Vec<i64>),
    Line(i64),
    Space,
}

pub struct Library {
    store: Entity<Store>,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    rows: Stack<Row>,
    order: Vec<i64>,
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
        let days = self
            .store
            .read(cx)
            .state
            .library(self.kind, "", self.sorted, text::now());
        let mut rows = Vec::new();
        let compact = self.store.read(cx).prefs.compact;
        self.order = days.iter().flat_map(|(_, ids)| ids.iter().copied()).collect();
        for (day, ids) in days {
            if !day.is_empty() {
                rows.push((Row::Day(day), if compact { 40. } else { 48. }));
            }
            if self.dense {
                let line = if compact { 32. } else { 40. };
                rows.extend(ids.iter().map(|id| (Row::Line(*id), line)));
            } else {
                rows.extend(
                    ids.chunks(self.columns)
                        .map(|c| (Row::Tiles(c.to_vec()), PICTURE + 72.)),
                );
            }
        }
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
        let line = self.rows.place(&Row::Line(id));
        if let Some(place) = line.or_else(|| self.tiles_with(id)) {
            kit::reveal(&self.scroll, place);
        }
    }

    fn tiles_with(&self, id: i64) -> Option<(f32, f32)> {
        self.rows.find(|r| matches!(r, Row::Tiles(ids) if ids.contains(&id)))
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
                Row::Tiles(ids) => Some(ids.iter().copied()),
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
                Row::Tiles(ids) => {
                    let empty = self.columns - ids.len();
                    let tiles: Vec<AnyElement> = ids.into_iter().map(|id| self.tile(id, cx)).collect();
                    let tiles = div().size_full().row().gap(px(GAP)).children(tiles);
                    tiles
                        .children((0..empty).map(|_| div().flex_1().min_w_0()))
                        .into_any_element()
                }
                Row::Line(id) => self.line(id, cx),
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
        let nothing = self.order.is_empty();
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
                let all = t.order.iter().copied().collect();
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
