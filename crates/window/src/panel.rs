//! Panel of the tray icon.

use gpui::{Context, Entity, Role, Subscription, Window, div, prelude::*, px};
use qldm_ipc::{Request, State as Doing, Which};
use qldm_language::{n, t};

use crate::acts::{Act, Wish};
use crate::combo::combo;
use crate::current::Current;
use crate::desk::SMALL;
use crate::keys;
use crate::kit::{self, Button, Says, icon, one_line};
use crate::look::{self, Look, Type, look};
use crate::places::{self, Pane, Where};
use crate::side::Side as _;
use crate::small::limit_name;
use crate::state::REST;
use crate::store::{Measured, Store};
use crate::strip::strip;
use crate::text;

const MOST: usize = 5;

pub struct Panel {
    store: Entity<Store>,
    current: Entity<Current>,
    at: (i32, i32),
    height: f32,
    pane: Pane,
    presented: bool,
    was_active: bool,
    focus: gpui::FocusHandle,
    _news: [Subscription; 3],
}

impl Panel {
    pub fn new(store: Entity<Store>, at: (i32, i32), window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = [
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&store, |_, _, _: &Measured, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, _| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active {
                    window.remove_window();
                }
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Panel {
            current: cx.new(|cx| Current::new(store.clone(), px(184.), cx)),
            store,
            at,
            height: 0.,
            pane: Pane::of(window),
            presented: false,
            was_active: false,
            focus,
            _news: news,
        }
    }

    fn measured(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.presented && (height - self.height).abs() < 0.75 {
            return;
        }
        let first = !std::mem::replace(&mut self.presented, true);
        self.height = height;
        let (pane, at) = (self.pane, self.at);
        places::soon(cx, move |cx| {
            if first {
                pane.present(Where::Near(at.0, at.1), (SMALL, height), true, cx);
            } else {
                pane.set_height(SMALL, height, true, cx);
            }
        });
    }

    fn row(&self, id: i64, l: &Look, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let store = self.store.read(cx);
        let d = store.state.downloads.get(&id)?.clone();
        let colour = l.colours[store.state.colour(id).unwrap_or(REST)];
        let running = d.state == Doing::Running;
        let right = match d.state {
            Doing::Running if d.speed > 0 => text::speed(d.speed),
            Doing::Running => t!("Connecting").into(),
            Doing::Done => text::size(d.total.unwrap_or(d.done)),
            _ => String::new(),
        };
        let name = text::shown(&text::name(&d));
        let pieces = store.state.pieces.get(&id);
        let bar = running.then(|| div().mt(px(5.)).child(strip(&d, pieces, colour, l.track, l.ink, 9.)));
        let to = self.store.clone();
        let line = l.clone();
        Some(
            div()
                .id(("row", id as usize))
                .role(Role::Button)
                .aria_label(format!("{name}, {right}"))
                .focusable()
                .tab_index(0)
                .mx(px(-8.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(9.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .hover(move |s| s.bg(line.up2))
                .focus_visible(|s| s.border_color(l.ink))
                .on_click(move |_, window, cx| {
                    if d.state == Doing::Done {
                        to.update(cx, |s, cx| s.act(Act::Open, vec![id], cx));
                    } else {
                        to.update(cx, |_, cx| cx.emit(Wish::Details(id)));
                    }
                    window.remove_window();
                })
                .child(
                    div()
                        .row()
                        .items_center()
                        .gap(px(12.))
                        .when(!running, |r| r.child(icon("ok", 16., l.dim)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(one_line(name).when(running, |n| n.strong())),
                        )
                        .child(div().flex_none().text_color(l.dim).child(right)),
                )
                .children(bar),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let now = store.state.now(text::now());
        let failed: usize = now.lists.iter().map(|g| g.failed).sum();
        let (running, asked) = (now.running.clone(), now.needs.len() + failed);
        let flows = !running.is_empty();
        let list: Vec<i64> = if flows { running.clone() } else { now.finished.clone() };
        let more = if flows { list.len().saturating_sub(MOST) } else { 0 };
        let limit = store.state.settings.rate_limit;
        let (number, unit) = text::speed_parts(store.state.speed());
        let left = store.state.left().unwrap_or_default();
        let any = store.state.downloads.values().any(crate::acts::can_pause);
        let stopped = store
            .state
            .downloads
            .values()
            .any(|d| d.state == Doing::Paused && !d.asks);
        let rows: Vec<_> = list
            .into_iter()
            .take(if flows { MOST } else { 3 })
            .filter_map(|id| self.row(id, &l, cx))
            .collect();
        let head = if flows {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .read_as(text::list([&format!("{number} {unit}"), &left]))
                .child(
                    div()
                        .row()
                        .items_end()
                        .gap(px(6.))
                        .child(div().title(34.).line_height(px(36.)).child(number))
                        .child(div().text_color(l.dim).pb(px(3.)).child(unit)),
                )
                .child(div().text_color(l.dim).child(left))
        } else {
            let line = if any { t!("Queued") } else { t!("No active downloads") };
            div().title(24.).line_height(px(36.)).says(line)
        };
        let to = self.store.clone();
        let everything = move |request: Request| {
            let to = to.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                to.update(cx, |s, cx| s.tell(request.clone(), cx))
            }
        };
        let name = |v: u32| if v == 0 { t!("No limit").into() } else { limit_name(v) };
        const M: u32 = 1 << 20;
        let (set, open, needs) = (self.store.clone(), self.store.clone(), self.store.clone());
        let limit = combo(
            "limit",
            t!("Speed limit"),
            (limit, &[0, M / 2, M, 2 * M, 5 * M, 10 * M]),
            name,
            crate::combo::speed,
            move |v, cx| set.update(cx, |s, cx| s.set("rate_limit", v.into(), cx)),
        );
        let ruler = kit::ruler(Self::measured, cx);
        div()
            .id("panel")
            .role(Role::Dialog)
            .aria_label("QLDM")
            .key_context("QLDM")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &keys::Escape, window, _| window.remove_window()))
            .size_full()
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.pane), window, cx))
            .text_color(l.ink)
            .body()
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .h(px(if flows { 104. } else { 66. }))
                            .when(flows, |d| d.child(self.current.clone()))
                            .child(div().absolute().top(px(18.)).start(px(20.)).child(head)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .px(px(20.))
                            .when(asked > 0, |d| {
                                let text = n!(asked, "1 download needs attention", "{n} downloads need attention");
                                let see =
                                    Button::new("needs", text)
                                        .icon("warn")
                                        .wide(12.)
                                        .on_click(move |_, window, cx| {
                                            needs.update(cx, |s, cx| {
                                                s.go(crate::store::Page::Now, cx);
                                                cx.emit(Wish::Main);
                                            });
                                            window.remove_window();
                                        });
                                d.child(div().row().pb(px(6.)).child(see))
                            })
                            .children(rows)
                            .when(more > 0, |d| {
                                d.child(div().text_color(l.dim).child(t!("and {more} more")))
                            }),
                    )
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(12.))
                            .pb(px(18.))
                            .map(|d| match (any, stopped) {
                                (false, true) => d.child(
                                    Button::new("all", t!("Resume all"))
                                        .icon("play")
                                        .on_click(everything(Request::Resume(Which::All))),
                                ),
                                (on, _) => d.child(
                                    Button::new("all", t!("Pause all"))
                                        .icon("pause")
                                        .disabled(!on)
                                        .on_click(everything(Request::Pause(Which::All))),
                                ),
                            })
                            .child(limit)
                            .child(div().flex_1())
                            .child(Button::new("open", t!("Open")).quiet().on_click(move |_, window, cx| {
                                open.update(cx, |_, cx| cx.emit(Wish::Main));
                                window.remove_window();
                            })),
                    )
                    .child(ruler.absolute().top_0().left_0().size_full()),
            )
    }
}
