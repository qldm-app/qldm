//! The pages *Queues* and *Schedule*.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, Hsla, IntoElement, Render, Role, ScrollHandle,
    SharedString, Subscription, Window, canvas, div, fill, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::plan::{DAY, Does, Line, MAIN, Rule, Then};
use qldm_ipc::{Download, State as Doing};
use qldm_language::{is_rtl, n, t};
use serde_json::json;

use crate::combo::{combo, count, speed};
use crate::kit::{Button, Says, field, icon, one_line, para, pick, switch, with_bar};
use crate::look::{Look, SIDE, Type, look};
use crate::one::then_name;
use crate::side::Side as _;
use crate::small::limit_name;
use crate::store::{Page, Store};
use crate::table::name_of_queue;
use crate::text::{self, Kind};

pub const WIDE: f32 = 900.;

/// A page with a title and a scrolling content.
pub fn page(
    title: &'static str,
    about: &'static str,
    right: Option<AnyElement>,
    scroll: &ScrollHandle,
    parts: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement + use<> {
    let l = look(cx);
    let head = div()
        .row()
        .items_center()
        .gap(px(20.))
        .max_w(px(WIDE))
        .pb(px(18.))
        .child(
            div()
                .id(title)
                .role(Role::Heading)
                .aria_label(title)
                .aria_level(1)
                .flex_1()
                .min_w_0()
                .child(div().title(26.).line_height(px(34.)).child(title))
                .child(div().text_color(l.dim).child(para(about))),
        )
        .children(right);
    with_bar(
        scroll,
        div()
            .id("page")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .px(SIDE)
            .pt(px(26.))
            .pb(px(30.))
            .child(head)
            .children(parts),
    )
    .size_full()
}

/// A surface for things that belong together
pub fn plate(l: &Look) -> Div {
    div()
        .max_w(px(WIDE))
        .mb(px(14.))
        .px(px(18.))
        .py(px(15.))
        .rounded(l.round(12.))
        .rim(l)
        .bg(l.up)
}

pub fn queues(store: &Store) -> Vec<Line> {
    let settings = &store.state.settings;
    let mut all = settings.queues.clone();
    if !all.iter().any(|q| q.id == MAIN) {
        all.insert(0, settings.queue(MAIN));
    }
    all
}

pub struct Queues {
    store: Entity<Store>,
    scroll: ScrollHandle,
    editing: Option<(u32, Entity<InputState>, Subscription)>,
    _news: Subscription,
}

impl Queues {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, store, cx| {
            if store.read(cx).page == Page::Queues {
                cx.notify();
            }
        });
        Queues {
            store,
            scroll: ScrollHandle::new(),
            editing: None,
            _news: news,
        }
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Line>), cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            let mut all = queues(s);
            change(&mut all);
            s.set("queues", json!(all), cx);
        });
    }

    fn of(&self, id: u32, change: impl FnOnce(&mut Line), cx: &mut Context<Self>) {
        self.change(
            |all| {
                if let Some(q) = all.iter_mut().find(|q| q.id == id) {
                    change(q)
                }
            },
            cx,
        );
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = queues(self.store.read(cx));
        let id = all.iter().map(|q| q.id).max().unwrap_or(MAIN) + 1;
        let line = Line {
            id,
            name: t!("Queue {id}"),
            max_active: 1,
            stopped: false,
        };
        self.change(|all| all.push(line), cx);
        self.rename(id, window, cx);
    }

    fn rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.store.read(cx).state.settings.queue(id).name;
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        let typed = cx.subscribe(&input, |this: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.renamed(cx);
            }
        });
        self.editing = Some((id, input, typed));
        cx.notify();
    }

    fn renamed(&mut self, cx: &mut Context<Self>) {
        let Some((id, input, _)) = self.editing.take() else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            self.of(id, |q| q.name = name, cx);
        }
        cx.notify();
    }

    fn queue(&self, q: &Line, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let state = &store.state;
        let id = q.id;
        let mut waiting: Vec<&Download> = state
            .downloads
            .values()
            .filter(|d| d.state != Doing::Done && state.settings.queue(d.queue).id == id)
            .collect();
        waiting.sort_by_key(|d| (d.state != Doing::Running, -d.priority, d.position));
        let running = waiting.iter().filter(|d| d.state == Doing::Running).count();
        let timed = state.settings.schedule.iter().any(|r| r.on && r.does == Does::Run(id));
        let amount = match waiting.len() {
            0 => t!("no downloads").to_owned(),
            all => n!(all, "1 download, {running} active", "{n} downloads, {running} active"),
        };
        let doing = match () {
            _ if q.stopped => t!("Stopped"),
            _ if timed => t!("Runs at the scheduled times"),
            _ => t!("Started"),
        };
        let name = name_of_queue(id, &state.settings);
        let title = match self.editing.as_ref().filter(|(e, ..)| *e == id) {
            Some((_, input, _)) => div()
                .w(px(260.))
                .child(field(t!("Name of the queue"), input, window, cx))
                .into_any_element(),
            None => div()
                .read_as(format!("{name}. {doing}. {amount}"))
                .child(one_line(name.clone()).name())
                .child(div().text_color(l.dim).child(text::list([doing, &amount])))
                .into_any_element(),
        };
        let this = cx.entity();
        let most = combo(
            // A combo keeps its state by its name.
            Box::leak(format!("most {id}").into_boxed_str()),
            t!("Active at the same time"),
            (q.max_active, &[0, 1, 2, 3, 5, 10]),
            |n| match n {
                0 => t!("No limit").into(),
                n => n.to_string(),
            },
            count(0..=50, t!("No limit")),
            move |n, cx| this.update(cx, |this, cx| this.of(id, |q| q.max_active = n, cx)),
        );
        let stop = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.of(id, |q| q.stopped = !q.stopped, cx);
        });
        let start = match q.stopped {
            true => Button::new(("start", id as usize), t!("Start")).key().icon("play"),
            false => Button::new(("start", id as usize), t!("Stop")).icon("pause"),
        };
        let start = start.about(&name).height(32.).on_click(stop);
        let own = (id != MAIN).then(|| {
            let rename = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| this.rename(id, window, cx));
            let remove = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                this.change(|all| all.retain(|q| q.id != id), cx);
            });
            div()
                .row()
                .child(
                    Button::icon_only(("rename", id as usize), "edit", t!("Rename queue"))
                        .height(32.)
                        .on_click(rename),
                )
                .child(
                    Button::icon_only(("remove", id as usize), "remove", t!("Remove queue"))
                        .height(32.)
                        .on_click(remove),
                )
        });
        const SHOWN: usize = 6;
        let rows = waiting.iter().take(SHOWN).map(|d| {
            let colour = state.colour(d.id).map(|c| l.colours[c]);
            let name = text::name(d);
            let (words, ink) = crate::table::status(d, state, &l);
            div()
                .row()
                .items_center()
                .gap(px(10.))
                .h(px(28.))
                .child(icon(Kind::of_download(d).icon(), 16., colour.unwrap_or(l.dim)))
                .child(div().flex_1().min_w_0().child(one_line(text::shown(&name))))
                .child(div().flex_none().text_color(ink).child(words))
                .child(
                    div()
                        .flex_none()
                        .w(px(84.))
                        .text_end()
                        .text_color(l.dim)
                        .child(d.total.map(text::size).unwrap_or_default()),
                )
        });
        let rows: Vec<_> = rows.collect();
        let more = waiting.len().saturating_sub(SHOWN);
        plate(&l)
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().child(title))
                    .children(own)
                    .child(div().text_color(l.dim).child(t!("At the same time")))
                    .child(most)
                    .child(start),
            )
            .when(!rows.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(12.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(l.line)
                        .children(rows)
                        .when(more > 0, |d| {
                            d.child(
                                div()
                                    .pt(px(6.))
                                    .text_color(l.dim)
                                    .says(t!("{} more", text::number(more as u64))),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

impl Render for Queues {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let all = queues(self.store.read(cx));
        let mut parts: Vec<AnyElement> = all.iter().map(|q| self.queue(q, window, cx)).collect();
        let now = self.store.read(cx).state.settings.when_done;
        let thens = [Then::Nothing, Then::Sleep, Then::Hibernate, Then::ShutDown];
        let choices = thens.map(|t| (then_name(t).into(), t == now)).into();
        let store = self.store.clone();
        let then = pick(
            "when-done",
            t!("When all downloads are completed"),
            then_name(now),
            choices,
            cx,
            move |i, _, cx| store.update(cx, |s, cx| s.set("when_done", json!(thens[i]), cx)),
        );
        parts.push(
            plate(&l)
                .row()
                .items_center()
                .gap(px(20.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().name().says(t!("When all downloads are completed")))
                        .child(div().text_color(l.dim).says(t!(
                            "Applies once. You have one minute to cancel it, and it does not close programs by force."
                        ))),
                )
                .child(then)
                .into_any_element(),
        );
        let add = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| this.add(window, cx));
        let add = Button::new("add-queue", t!("New queue")).icon("add").on_click(add);
        page(
            t!("Queues"),
            t!("Downloads wait in a queue until it is their turn. Right-click a download to move it to another queue."),
            Some(add.into_any_element()),
            &self.scroll,
            parts,
            cx,
        )
    }
}

pub struct Schedule {
    store: Entity<Store>,
    scroll: ScrollHandle,
    _news: Subscription,
}

const HALF: u16 = 30;

fn time(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

impl Schedule {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, store, cx| {
            if store.read(cx).page == Page::Schedule {
                cx.notify();
            }
        });
        Schedule {
            store,
            scroll: ScrollHandle::new(),
            _news: news,
        }
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Rule>), cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            let mut all = s.state.settings.schedule.clone();
            change(&mut all);
            s.set("schedule", json!(all), cx);
        });
    }

    fn of(&self, i: usize, change: impl FnOnce(&mut Rule), cx: &mut Context<Self>) {
        self.change(
            |all| {
                if let Some(rule) = all.get_mut(i) {
                    change(rule)
                }
            },
            cx,
        );
    }

    fn add(&mut self, does: Does, cx: &mut Context<Self>) {
        let (from, to) = match does {
            Does::Run(_) => (23 * 60, 7 * 60),
            Does::Limit(_) => (9 * 60, 17 * 60),
        };
        let rule = Rule {
            on: true,
            days: [true; 7],
            from,
            to,
            does,
        };
        self.change(|all| all.push(rule), cx);
    }

    fn clock(
        &self,
        id: (&'static str, &'static str),
        i: usize,
        now: u16,
        set: fn(&mut Rule, u16),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut times: Vec<u16> = (0..DAY / HALF).map(|h| h * HALF).collect();
        if !times.contains(&now) {
            times.push(now);
            times.sort();
        }
        let this = cx.entity();
        let choices = times.iter().map(|t| (time(*t).into(), *t == now)).collect();
        div()
            .id((id.0, i))
            .child(pick(id.0, id.1, time(now), choices, cx, move |at, _, cx| {
                this.update(cx, |this, cx| this.of(i, |r| set(r, times[at]), cx))
            }))
            .into_any_element()
    }

    fn rule(&self, i: usize, rule: &Rule, colour: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let settings = self.store.read(cx).state.settings.clone();
        let this = cx.entity();
        let (title, about, what) = match rule.does {
            Does::Run(queue) => {
                let ids: Vec<u32> = queues(self.store.read(cx)).iter().map(|q| q.id).collect();
                let queue = settings.queue(queue).id;
                let name = |id: u32| name_of_queue(id, &settings);
                let choices = ids.iter().map(|id| (name(*id).into(), *id == queue)).collect();
                let pick = pick("what", t!("Queue"), name(queue), choices, cx, move |at, _, cx| {
                    this.update(cx, |this, cx| this.of(i, |r| r.does = Does::Run(ids[at]), cx))
                });
                (t!("Run queue"), t!("Outside these times the queue waits."), pick)
            }
            Does::Limit(limit) => {
                const M: u32 = 1 << 20;
                let set = move |to: u32, cx: &mut App| {
                    this.update(cx, |this, cx| this.of(i, |r| r.does = Does::Limit(to), cx))
                };
                let values = [0, M / 2, M, 2 * M, 5 * M, 10 * M];
                let id = Box::leak(format!("limit {i}").into_boxed_str());
                let combo = combo(id, t!("Speed limit"), (limit, &values), limit_name, speed, set);
                (
                    t!("Limit the speed"),
                    t!("Replaces the speed limit of the settings during these times."),
                    combo,
                )
            }
        };
        let this = cx.entity();
        let on = switch(("on", i), title, rule.on, cx, move |on, _, cx| {
            this.update(cx, |this, cx| this.of(i, |r| r.on = on, cx))
        });
        let days = (0..7).map(|day| {
            let on = rule.days[day];
            let ring = l.ink;
            div()
                .id(("day", i * 7 + day))
                .key_context("Choice")
                .role(Role::CheckBox)
                .aria_label(text::weekday(day as i8))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .focusable()
                .tab_index(0)
                .cursor_pointer()
                .row()
                .items_center()
                .justify_center()
                .h(px(30.))
                .min_w(px(46.))
                .px(px(8.))
                .rounded(l.capsule(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(ring))
                .map(|d| match on {
                    true => d.bg(l.tint(colour, 0.26)).text_color(l.ink).strong(),
                    false => d.bg(l.up2).text_color(l.dim),
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.of(i, |r| r.days[day] = !r.days[day], cx);
                }))
                .child(text::short_weekday(day as i8))
        });
        let days: Vec<_> = days.collect();
        let remove = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.change(
                |all| {
                    if i < all.len() {
                        all.remove(i);
                    }
                },
                cx,
            );
        });
        let from = self.clock(("from", t!("From")), i, rule.from, |r, t| r.from = t, cx);
        let to = self.clock(("to", t!("To")), i, rule.to, |r, t| r.to = t, cx);
        let whole = rule.from == rule.to;
        let night = rule.to < rule.from;
        plate(&l)
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(4.))
                            .h(px(34.))
                            .rounded(px(2.))
                            .bg(match rule.on {
                                true => colour,
                                false => l.faint.opacity(0.4),
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().name().child(title))
                            .child(div().text_color(l.dim).child(para(about))),
                    )
                    .child(what)
                    .child(
                        Button::icon_only(("remove-rule", i), "remove", t!("Remove rule"))
                            .height(32.)
                            .on_click(remove),
                    )
                    .child(on),
            )
            .child(
                div()
                    .row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(12.))
                    .children(days)
                    .child(div().flex_1())
                    .child(div().text_color(l.dim).child(t!("From")))
                    .child(from)
                    .child(div().text_color(l.dim).child(t!("to|time")))
                    .child(to),
            )
            .when(whole || night, |d| {
                let words = if whole {
                    t!("The whole day.")
                } else {
                    t!("Ends on the next day.")
                };
                d.child(div().mt(px(8.)).text_color(l.dim).says(words))
            })
            .into_any_element()
    }

    /// The week with all rules
    fn week(&self, rules: &[Rule], colours: Vec<Hsla>, l: &Look) -> AnyElement {
        const ROW: f32 = 22.;
        let lanes = rules.len().max(1);
        let rules = rules.to_vec();
        let (line, ink) = (l.clone(), l.ink);
        let now = text::minute_of_week();
        let picture = canvas(
            |_, _, _| (),
            move |area, (), window, _| {
                let place = |x: f32, wide: f32| {
                    let part = if is_rtl() { 1. - x - wide } else { x };
                    (area.left() + area.size.width * part, area.size.width * wide)
                };
                for day in 0..7 {
                    let top = area.top() + px(day as f32 * ROW);
                    let track = Bounds::new(point(area.left(), top + px(3.)), size(area.size.width, px(ROW - 6.)));
                    window.paint_quad(fill(track, line.track.opacity(0.35)).corner_radii(px(3.)));
                    let high = (ROW - 6.) / lanes as f32;
                    for (i, rule) in rules.iter().enumerate().filter(|(_, r)| r.on) {
                        let mut start = None;
                        for step in 0..=DAY / 10 {
                            let applies = step < DAY / 10 && rule.applies(day, step * 10);
                            match (start, applies) {
                                (None, true) => start = Some(step),
                                (Some(from), false) => {
                                    let whole = f32::from(DAY / 10);
                                    let (left, wide) = place(from as f32 / whole, (step - from) as f32 / whole);
                                    let top = top + px(3. + i as f32 * high);
                                    let block = Bounds::new(point(left, top), size(wide, px((high - 1.).max(2.))));
                                    window.paint_quad(fill(block, colours[i]).corner_radii(px(2.)));
                                    start = None;
                                }
                                _ => {}
                            }
                        }
                    }
                }
                for hour in [6, 12, 18] {
                    let (x, _) = place(hour as f32 / 24., 0.);
                    let thin = Bounds::new(point(x, area.top()), size(px(1.), px(7. * ROW)));
                    window.paint_quad(fill(thin, line.line));
                }
                let (day, minute) = now;
                let (x, _) = place(f32::from(minute) / f32::from(DAY), 0.);
                let mark = Bounds::new(
                    point(x - px(1.), area.top() + px(day as f32 * ROW)),
                    size(px(2.), px(ROW)),
                );
                window.paint_quad(fill(mark, ink));
            },
        );
        let names = (0..7).map(|day| {
            div()
                .h(px(ROW))
                .line_height(px(ROW))
                .text_color(l.dim)
                .child(text::short_weekday(day))
        });
        let hours = ["00", "06", "12", "18", "24"].map(|h| div().child(h));
        plate(l)
            .child(
                div().row().gap(px(14.)).child(div().flex_none().children(names)).child(
                    div()
                        .id("week")
                        .role(Role::Image)
                        .aria_label(t!("The rules in the week"))
                        .flex_1()
                        .child(picture.w_full().h(px(7. * ROW)))
                        .child(
                            div()
                                .row()
                                .justify_between()
                                .mt(px(4.))
                                .text_size(px(12.))
                                .text_color(l.dim)
                                .children(hours),
                        ),
                ),
            )
            .into_any_element()
    }
}

impl Render for Schedule {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let rules = self.store.read(cx).state.settings.schedule.clone();
        let colours: Vec<Hsla> = (0..rules.len()).map(|i| l.colours[i % 6]).collect();
        let mut parts = Vec::new();
        if rules.is_empty() {
            parts.push(
                plate(&l)
                    .text_color(l.dim)
                    .says(t!(
                        "No rules yet. For example, download large files only at night, or slow down during working hours."
                    ))
                    .into_any_element(),
            );
        } else {
            parts.push(self.week(&rules, colours.clone(), &l));
        }
        parts.extend(rules.iter().enumerate().map(|(i, r)| self.rule(i, r, colours[i], cx)));
        let add = |id: &'static str, label: &'static str, does: Does, cx: &mut Context<Self>| {
            let add = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.add(does, cx));
            Button::new(id, label).icon("add").on_click(add)
        };
        let buttons = div()
            .row()
            .gap(px(8.))
            .child(add("add-run", t!("Run a queue"), Does::Run(MAIN), cx))
            .child(add("add-limit", t!("Limit the speed"), Does::Limit(1 << 20), cx));
        page(
            t!("Schedule"),
            t!("Rules for the times of the week. The computer must be on."),
            Some(buttons.into_any_element()),
            &self.scroll,
            parts,
            cx,
        )
    }
}

/// The menu entries that move downloads to a queue
pub fn queue_choices(store: &Store, ids: &[i64]) -> Vec<(u32, SharedString, bool)> {
    let of = |id: &i64| {
        store
            .state
            .downloads
            .get(id)
            .map(|d| store.state.settings.queue(d.queue).id)
    };
    let all = queues(store);
    let all = all.iter().map(|q| {
        let here = ids.iter().all(|id| of(id) == Some(q.id));
        (q.id, name_of_queue(q.id, &store.state.settings).into(), here)
    });
    all.collect()
}

/// Asks before the computer is switched off.
pub struct Ending {
    store: Entity<Store>,
    button: gpui::FocusHandle,
    _news: Subscription,
}

impl gpui::EventEmitter<crate::dialogs::Closed> for Ending {}

impl Ending {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, store, cx| {
            if store.read(cx).state.ending.is_none() {
                cx.emit(crate::dialogs::Closed);
            }
        });
        let button = cx.focus_handle();
        window.focus(&button, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            loop {
                let second = std::time::Duration::from_secs(1);
                cx.background_executor().timer(second).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        Ending {
            store,
            button,
            _news: news,
        }
    }

    fn stay(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.tell(qldm_ipc::Request::Stay, cx));
        cx.emit(crate::dialogs::Closed);
    }
}

impl Render for Ending {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let ending = self.store.read(cx).state.ending;
        let left = ending.map_or(0, |e| (e.at - text::now()).max(0));
        let title = match ending.map(|e| e.what) {
            Some(Then::Sleep) => t!("The computer goes to sleep"),
            Some(Then::Hibernate) => t!("The computer hibernates"),
            _ => t!("The computer shuts down"),
        };
        let stay = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.stay(cx));
        let part = left as f32 / 60.;
        crate::kit::card(title, 520., window, cx)
            .on_action(cx.listener(|this, _: &crate::keys::Escape, _, cx| this.stay(cx)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child(para(title)))
            .child(
                div()
                    .mt(px(4.))
                    .text_color(l.dim)
                    .says(t!("The downloads are completed.")),
            )
            .child(
                div()
                    .mt(px(14.))
                    .title(44.)
                    .line_height(px(52.))
                    .child(text::clock(left as f64)),
            )
            .child(
                div()
                    .mt(px(8.))
                    .child(crate::strip::bar(part.min(1.), false, (l.key, l.track, l.ink), 6.)),
            )
            .child(
                div().row().mt(px(20.)).child(
                    Button::new("stay", t!("Cancel"))
                        .key()
                        .wide(28.)
                        .focus(&self.button)
                        .on_click(stay),
                ),
            )
    }
}

pub type Assign = Rc<dyn Fn(u32, &mut App)>;

/// Moves downloads to the chosen queue.
pub fn assign(store: &Entity<Store>, ids: Vec<i64>) -> Assign {
    let store = store.clone();
    Rc::new(move |queue, cx| {
        let request = qldm_ipc::Request::Assign {
            ids: ids.clone(),
            queue: Some(queue),
            then: None,
        };
        store.update(cx, |s, cx| s.tell(request, cx));
    })
}
