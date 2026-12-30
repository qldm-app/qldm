//! Speed graph of the *Active* page.

use qldm_language::{is_rtl, t};
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Entity, Hsla, IntoElement, MouseMoveEvent, PathBuilder, Pixels, Point, PowerMode, Render, Role,
    Subscription, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, size,
};

use crate::flow::Shape;
use crate::look::{Look, Type, look};
use crate::side::Side as _;
use crate::state::COLOURS;
use crate::store::{Measured, Store};
use crate::text;

const FRAME: Duration = Duration::from_millis(30);
const FILL: f32 = 0.72;
const GAP: f32 = 3.0;

pub struct Current {
    store: Entity<Store>,
    start: Pixels,
    waiting: bool,
    label: Option<Point<Pixels>>,
    bounds: Bounds<Pixels>,
    _news: Subscription,
}

pub fn may_flow(window: &Window, cx: &gpui::App) -> bool {
    !cx.reduce_motion() && cx.power_mode() != PowerMode::LowPower && window.is_visible()
}

impl Current {
    pub fn new(store: Entity<Store>, start: Pixels, cx: &mut Context<Self>) -> Self {
        let news = cx.subscribe(&store, |_, _, _: &Measured, cx| cx.notify());
        Current {
            store,
            start,
            waiting: false,
            label: None,
            bounds: Bounds::default(),
            _news: news,
        }
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.waiting, true) {
            wait(cx.entity(), Instant::now(), window);
        }
    }

    fn find(&self, at: Point<Pixels>, cx: &gpui::App) -> Option<i64> {
        let store = self.store.read(cx);
        let area = stage(self.bounds, self.start);
        let x = along(f32::from(at.x - area.left()) / f32::from(area.size.width));
        let y = (f32::from(at.y - area.top()) / f32::from(area.size.height) - 0.5) / FILL;
        let shapes = store.flow.shapes(store.clock(), store.state.settings.rate_limit);
        shapes
            .iter()
            .find(|s| {
                let i = s.x.partition_point(|p| *p < x).min(s.x.len() - 1);
                s.top[i] <= y && y <= s.bottom[i] && s.bottom[i] - s.top[i] > 0.01
            })
            .map(|s| s.id)
            .filter(|id| *id != 0)
    }
}

fn wait(this: Entity<Current>, since: Instant, window: &Window) {
    window.on_next_frame(move |window, cx| {
        if since.elapsed() < FRAME {
            return wait(this, since, window);
        }
        this.update(cx, |t, cx| {
            t.waiting = false;
            cx.notify();
        });
    });
}

fn stage(bounds: Bounds<Pixels>, start: Pixels) -> Bounds<Pixels> {
    let width = (bounds.size.width - start).max(px(1.));
    // The words are at the start.
    let left = if is_rtl() { px(0.) } else { start };
    Bounds::new(
        point(bounds.left() + left, bounds.top()),
        size(width, bounds.size.height),
    )
}

/// The newest values are at the end of the line.
fn along(x: f32) -> f32 {
    if is_rtl() { 1. - x } else { x }
}

/// To the end of the line
fn angle() -> f32 {
    if is_rtl() { 270. } else { 90. }
}

fn strength(x: f32) -> f32 {
    if x < 0.5 { 1.2 * x } else { 0.6 + 0.8 * (x - 0.5) }
}

fn follow(path: &mut PathBuilder, points: &[Point<Pixels>]) {
    for pair in points[1..].windows(2) {
        path.curve_to((pair[0] + pair[1]) * 0.5, pair[0]);
    }
    if let Some(last) = points.last() {
        path.line_to(*last);
    }
}

fn paint_part(shape: &Shape, from: f32, to: f32, area: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let first = shape.x.partition_point(|x| *x <= from);
    let last = shape.x.partition_point(|x| *x < to);
    let height = f32::from(area.size.height) * FILL;
    let between = |i: usize, x: f32, values: &[f32]| {
        let (a, b) = (i.saturating_sub(1), i.min(values.len() - 1));
        let part = if shape.x[b] > shape.x[a] {
            (x - shape.x[a]) / (shape.x[b] - shape.x[a])
        } else {
            1.0
        };
        values[a] + (values[b] - values[a]) * part.clamp(0.0, 1.0)
    };
    let start = from.max(shape.x[0]);
    let mut edge: Vec<(f32, f32, f32)> = vec![(
        start,
        between(first, start, &shape.top),
        between(first, start, &shape.bottom),
    )];
    edge.extend((first..last).map(|i| (shape.x[i], shape.top[i], shape.bottom[i])));
    let end = to.min(*shape.x.last().unwrap_or(&0.0));
    edge.push((end, between(last, end, &shape.top), between(last, end, &shape.bottom)));
    let thick = |e: &(f32, f32, f32)| (e.2 - e.1) * height > 0.05;
    let Some(begin) = edge.iter().position(thick) else {
        return;
    };
    let finish = edge.iter().rposition(thick).unwrap_or(begin);
    let edge = &edge[begin.saturating_sub(1)..=(finish + 1).min(edge.len() - 1)];
    if edge.len() < 2 || edge[edge.len() - 1].0 <= edge[0].0 {
        return;
    }
    let place = |x: f32, y: f32| {
        point(
            area.left() + area.size.width * along(x),
            // The scale follows a sudden rise with a delay.
            area.top() + area.size.height * 0.5 + px(y.clamp(-0.5, 0.5) * height),
        )
    };
    let gap = |e: &(f32, f32, f32)| (((e.2 - e.1) * height * 0.5).min(GAP) / 2.0) / height;
    let mut path = PathBuilder::fill();
    let top: Vec<_> = edge.iter().map(|e| place(e.0, e.1 + gap(e))).collect();
    let bottom: Vec<_> = edge.iter().rev().map(|e| place(e.0, e.2 - gap(e))).collect();
    path.move_to(top[0]);
    follow(&mut path, &top);
    path.line_to(bottom[0]);
    follow(&mut path, &bottom);
    path.close();
    if let Ok(path) = path.build() {
        let stop = |x: f32, at: f32| linear_color_stop(colour.opacity(strength(x)), at);
        window.paint_path(
            path,
            linear_gradient(angle(), stop(edge[0].0, 0.), stop(edge[edge.len() - 1].0, 1.)),
        );
    }
}

fn paint_uploads(shapes: &[Shape], area: Bounds<Pixels>, l: &Look, window: &mut Window) {
    let high = (area.size.height * (1. - FILL) * 0.5).min(px(18.));
    let below = Bounds::new(point(area.left(), area.bottom() - high), size(area.size.width, high));
    paint(shapes, None, below, l, window);
}

pub fn paint(shapes: &[Shape], pointed: Option<i64>, area: Bounds<Pixels>, l: &Look, window: &mut Window) {
    for shape in shapes {
        let quiet = pointed.is_some_and(|p| p != shape.id);
        let colour = l.colours[shape.colour.min(COLOURS)].opacity(if quiet { 0.32 } else { 1.0 });
        paint_part(shape, 0.0, 0.5, area, colour, window);
        paint_part(shape, 0.5, 1.0, area, colour, window);
    }
}

impl Render for Current {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let l = look(cx).clone();
        let limit = store.state.settings.rate_limit;
        let shapes = store.flow.shapes(store.clock(), limit);
        let pointed = store.pointed.filter(|p| shapes.iter().any(|s| s.id == *p));
        let full = store.flow.full(limit);
        let limit =
            (limit > 0 && (limit as f32) < full * 1.1).then(|| (limit as f32 / full, text::speed(limit.into())));
        let uploads = store.uploads.shapes(store.clock(), 0);
        let still = store.flow.is_still() && store.uploads.is_still();
        if !still && may_flow(window, cx) {
            self.go_on(window, cx);
        }
        let store = self.store.read(cx);
        let name = pointed.and_then(|id| store.state.downloads.get(&id)).map(|d| {
            let speed = text::speed(d.speed);
            (text::shown(&text::name(d)), speed)
        });
        let label = name.zip(self.label).filter(|_| pointed.is_some());
        let (origin, right) = (self.bounds.origin, self.bounds.right());
        let (this, start, line) = (cx.entity(), self.start, l.clone());
        let limit_line = limit.clone().map(|(part, _)| part);
        div()
            .id("current")
            .role(Role::Image)
            .aria_label(t!("Speed graph"))
            .size_full()
            .relative()
            .child(
                canvas(
                    move |bounds, _, cx| this.update(cx, |t, _| t.bounds = bounds),
                    move |bounds, (), window, _| {
                        let area = stage(bounds, start);
                        let middle = area.top() + area.size.height * 0.5;
                        if shapes.is_empty() {
                            let thin = Bounds::new(point(area.left(), middle), size(area.size.width, px(1.5)));
                            let stop = |a: f32, at: f32| linear_color_stop(line.faint.opacity(a), at);
                            window.paint_quad(fill(thin, linear_gradient(angle(), stop(0., 0.), stop(0.45, 1.))));
                        }
                        paint(&shapes, pointed, area, &line, window);
                        paint_uploads(&uploads, area, &line, window);
                        if let Some(part) = limit_line {
                            let y = middle - area.size.height * (part * FILL * 0.5) - px(1.);
                            let dash = |x: Pixels| Bounds::new(point(x, y), size(px(6.), px(1.)));
                            let wide = area.size.width * 0.65;
                            let count = (f32::from(wide) / 11.) as usize;
                            for i in 0..count {
                                let part = (i as f32 / count as f32 * 3.).min(1.);
                                let x = px(i as f32 * 11.);
                                let x = match is_rtl() {
                                    true => area.left() + wide - x,
                                    false => area.right() - wide + x,
                                };
                                window.paint_quad(fill(dash(x), line.dim.opacity(0.75 * part)));
                            }
                        }
                    },
                )
                .size_full(),
            )
            .when_some(limit, |d, (part, speed)| {
                let top = self.bounds.size.height * (0.5 - part * FILL * 0.5) - px(23.);
                d.child(
                    div()
                        .absolute()
                        .end(px(32.))
                        .top(top)
                        .text_color(l.dim)
                        .text_size(px(12.))
                        .child(t!("Limit {speed}")),
                )
            })
            .when_some(label, |d, ((name, speed), at)| {
                let to_left = at.x > right - px(300.);
                let place = point(at.x - origin.x, at.y - origin.y);
                d.child(
                    div()
                        .absolute()
                        .top((place.y - px(46.)).max(px(4.)))
                        .map(|d| {
                            if to_left {
                                d.right(right - at.x + px(10.))
                            } else {
                                d.left(place.x + px(12.))
                            }
                        })
                        .row()
                        .gap(px(10.))
                        .max_w(px(420.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(9.))
                        .bg(l.sheet)
                        .shadow(crate::kit::shadow(&l))
                        .child(crate::kit::one_line(name).strong())
                        .child(div().text_color(l.dim).whitespace_nowrap().child(speed)),
                )
            })
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let found = this.find(e.position, cx);
                this.label = found.map(|_| e.position);
                this.store.update(cx, |s, cx| s.point_at(found, cx));
                if found.is_some() {
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.label = None;
                    this.store.update(cx, |s, cx| s.point_at(None, cx));
                }
            }))
            .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                if let Some(id) = this.find(e.position(), cx) {
                    this.store.update(cx, |s, cx| {
                        if e.click_count() > 1 {
                            s.open_details(id, cx)
                        } else {
                            s.choose(id, cx)
                        }
                    });
                }
            }))
    }
}
