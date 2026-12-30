//! Small progress window in the corner of the screen.

use qldm_language::{n, t};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AsyncApp, Context, Entity, Role, SharedString, Subscription, WeakEntity, Window, div, prelude::*,
    px,
};
use qldm_ipc::State as Doing;
use qldm_ipc::torrent::Sharing;

use crate::acts::{Act, Wish, can_pause};
use crate::desk::SMALL;
use crate::kit::{self, Button, Says, one_line, tile};
use crate::look::{self, Look, Type, look};
use crate::places::{self, Pane, Where};
use crate::side::Side as _;
use crate::state::{Group, REST};
use crate::store::{Measured, Store};
use crate::strip::{bar, strip};
use crate::text::{self, Kind};

const STAY: (Duration, Duration) = (Duration::from_secs(8), Duration::from_secs(20));
const MOST: usize = 4;

struct Lane {
    id: i64,
    until: Option<Instant>,
}

pub struct Capsule {
    store: Entity<Store>,
    lanes: Vec<Lane>,
    over: bool,
    height: f32,
    pane: Pane,
    from: Option<(i32, i32)>,
    presented: bool,
    _news: [Subscription; 2],
}

impl Capsule {
    pub fn new(
        store: Entity<Store>,
        ids: Vec<i64>,
        from: Option<(i32, i32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let news = [
            cx.observe_in(&store, window, |this: &mut Self, _, window, cx| this.follow(window, cx)),
            cx.subscribe(&store, |_, _, _: &Measured, cx| cx.notify()),
        ];
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if this.update_in(cx, |this, window, cx| this.follow(window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let mut this = Capsule {
            store,
            lanes: Vec::new(),
            over: false,
            height: 0.,
            pane: Pane::of(window),
            from,
            presented: false,
            _news: news,
        };
        this.add(ids, cx);
        this
    }

    pub fn add(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        for id in ids {
            if !self.lanes.iter().any(|l| l.id == id) {
                self.lanes.push(Lane { id, until: None });
                let got = self.store.read(cx).call(qldm_ipc::Request::Get { id }, cx);
                let store = self.store.downgrade();
                cx.spawn(async move |_, cx: &mut AsyncApp| {
                    if let Ok(qldm_ipc::Reply::Download(d)) = got.await {
                        let _ = WeakEntity::update(&store, cx, |s, cx| s.learn(*d, cx));
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (now, before) = (Instant::now(), self.lanes.len());
        let state = &self.store.read(cx).state;
        for lane in &mut self.lanes {
            let doing = match state.group_of(lane.id) {
                Some(group) => Some(group.state()),
                None => state.downloads.get(&lane.id).map(|d| d.state),
            };
            lane.until = match (doing, lane.until) {
                (Some(Doing::Done | Doing::Failed), Some(at)) if self.over => {
                    Some(at.max(now + Duration::from_secs(2)))
                }
                (Some(Doing::Done | Doing::Failed), Some(at)) => Some(at),
                (Some(Doing::Done), None) => Some(now + STAY.0),
                (Some(Doing::Failed), None) => Some(now + STAY.1),
                _ => None,
            };
        }
        let known = |id: &i64| state.downloads.contains_key(id) || state.downloads.is_empty();
        self.lanes.retain(|l| known(&l.id) && l.until.is_none_or(|at| at > now));
        if self.lanes.is_empty() && self.store.read(cx).toast.is_none() {
            return window.remove_window();
        }
        if self.lanes.len() != before {
            cx.notify();
        }
        if self.store.read(cx).toast.is_some() {
            cx.notify();
        }
    }

    fn measured(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.presented && (height - self.height).abs() < 0.75 {
            return;
        }
        let first = !std::mem::replace(&mut self.presented, true);
        self.height = height;
        let (pane, from) = (self.pane, self.from.take().filter(|_| !cx.reduce_motion()));
        places::soon(cx, move |cx| {
            if !first {
                return pane.set_height(SMALL, height, true, cx);
            }
            pane.present(Where::Corner, (SMALL, height), false, cx);
            if let (Some(from), Some(to)) = (from, pane.corner()) {
                cx.update(|cx| places::glide(pane, from, to, cx));
            }
        });
    }

    /// One download of each playlist, and all others.
    fn shown(&self, cx: &App) -> Vec<i64> {
        let downloads = &self.store.read(cx).state.downloads;
        let mut lists = std::collections::HashSet::new();
        let ids = self.lanes.iter().map(|l| l.id);
        ids.filter(|id| {
            let list = downloads.get(id).and_then(|d| d.list.as_ref());
            list.is_none_or(|l| lists.insert(l.url.as_str()))
        })
        .collect()
    }

    /// A playlist as a whole.
    fn group(&self, g: &Group, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let state = g.state();
        let ended = matches!(state, Doing::Done | Doing::Failed);
        let (picture, colour) = match state {
            Doing::Done => ("ok", l.colours[1]),
            Doing::Failed => ("warn", l.warn),
            Doing::Running => ("list", l.key),
            _ => ("list", l.dim),
        };
        let words = match state {
            Doing::Done => n!(g.done, "1 video completed", "{n} videos completed"),
            Doing::Paused => t!("Paused, {}", g.amount()),
            _ if g.speed > 0 => text::list([&g.amount(), &text::speed(g.speed)]),
            _ => g.amount(),
        };
        let key = |name: &'static str| SharedString::from(format!("{name} {}", g.url));
        let doing = |act: Act, ids: Vec<i64>| {
            let store = self.store.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                store.update(cx, |s, cx| s.act(act, ids.clone(), cx))
            }
        };
        let store = self.store.clone();
        let show = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            store.update(cx, |_, cx| cx.emit(Wish::Main));
        };
        let button = match (state, g.last_done) {
            (Doing::Done, Some(id)) => {
                Some(Button::new(key("reveal"), t!("Show in folder")).on_click(doing(Act::Reveal, vec![id])))
            }
            (Doing::Failed, _) => Some(Button::new(key("look"), t!("Show details")).on_click(show)),
            _ => None,
        };
        let pause = (!ended).then(|| {
            let act = if state == Doing::Paused {
                Act::Resume
            } else {
                Act::Pause
            };
            Button::icon_only(key("pause"), act.icon(), act.label()).on_click(doing(act, g.ids.clone()))
        });
        div()
            .row()
            .items_start()
            .gap(px(13.))
            .child(tile(picture, colour, 40., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .read_as(format!("{}, {words}", g.title))
                    .child(one_line(text::shown(&g.title)).strong())
                    .when(!ended, |d| {
                        let bar = bar(g.progress, g.speed > 0, (colour, l.track, l.ink), 9.);
                        d.child(div().mt(px(4.)).child(bar))
                    })
                    .child(div().mt(px(if ended { 1. } else { 5. })).text_color(l.dim).child(words))
                    .children(button.map(|b| div().row().mt(px(9.)).child(b))),
            )
            .children(pause.map(|p| div().flex_none().self_center().child(p)))
            .into_any_element()
    }

    fn lane(&self, id: i64, l: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        if let Some(group) = store.state.group_of(id) {
            return Some(self.group(&group, l, cx));
        }
        let d = store.state.downloads.get(&id)?.clone();
        let colour = l.colours[store
            .state
            .colour(id)
            .unwrap_or(if d.state == Doing::Done { 1 } else { REST })];
        let name = text::name(&d);
        let act = |act: Act| crate::acts::doing(&self.store, act, id);
        let (picture, tint) = match d.state {
            Doing::Done => ("ok", colour),
            Doing::Failed => ("warn", l.warn),
            _ => (Kind::of_download(&d).icon(), colour),
        };
        let words = match d.state {
            Doing::Done => {
                let size = text::size(d.total.unwrap_or(d.done));
                let took = d.finished_at.map(|end| (end - d.added_at) as f64).filter(|t| *t >= 1.0);
                let folder = crate::folder::base_name(&d.dir);
                let words = match took {
                    Some(t) => t!("{size} in {}, to {folder}", text::duration(t)),
                    None => t!("{size}, to {folder}"),
                };
                match crate::acts::sharing(&d) {
                    Some(Sharing::UntilEnough | Sharing::UntilStopped) => t!("{words}. Seeding."),
                    _ => words,
                }
            }
            Doing::Failed => text::trouble(&d).0,
            Doing::Paused => t!("Paused").into(),
            Doing::Queued => text::torrent_wait(&d).unwrap_or(t!("Queued")).into(),
            Doing::Running => {
                let mut parts: Vec<String> = text::percent(&d).into_iter().collect();
                if d.speed > 0 {
                    parts.push(text::speed(d.speed));
                }
                parts.extend(text::left(&d).map(|t| t!("{} left", text::duration(t))));
                if let Some(step) = text::torrent_step(&d) {
                    parts.push(step.into());
                }
                if parts.is_empty() {
                    parts.push(if d.done > 0 {
                        text::size(d.done)
                    } else {
                        t!("Connecting").into()
                    });
                }
                parts.join(", ")
            }
        };
        let store = self.store.clone();
        let shown = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            store.update(cx, |_, cx| cx.emit(Wish::Details(id)));
        };
        let ended = matches!(d.state, Doing::Done | Doing::Failed);
        let buttons = div().row().gap(px(8.)).mt(px(9.));
        let buttons = match d.state {
            Doing::Done => Some(
                buttons
                    .child(
                        Button::new(("open", id as usize), t!("Open"))
                            .key()
                            .on_click(act(Act::Open)),
                    )
                    .child(Button::new(("reveal", id as usize), t!("Show in folder")).on_click(act(Act::Reveal))),
            ),
            Doing::Failed => {
                Some(buttons.child(Button::new(("look", id as usize), t!("Show details")).on_click(shown)))
            }
            _ => None,
        };
        let pause = (!ended).then(|| {
            let (picture, say, does) = if can_pause(&d) {
                ("pause", t!("Pause"), Act::Pause)
            } else {
                ("play", t!("Resume"), Act::Resume)
            };
            Button::icon_only(("pause", id as usize), picture, say).on_click(act(does))
        });
        let pieces = self.store.read(cx).state.pieces.get(&id);
        Some(
            div()
                .row()
                .items_start()
                .gap(px(13.))
                .child(tile(picture, tint, 40., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .read_as(format!("{name}, {words}"))
                        .child(one_line(text::shown(&name)).strong())
                        .when(!ended, |d_| {
                            d_.child(div().mt(px(4.)).child(strip(&d, pieces, colour, l.track, l.ink, 9.)))
                        })
                        .child(div().mt(px(if ended { 1. } else { 5. })).text_color(l.dim).child(words))
                        .children(buttons),
                )
                .children(pause.map(|p| div().flex_none().self_center().child(p)))
                .into_any_element(),
        )
    }
}

impl Render for Capsule {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let ids = self.shown(cx);
        let lanes: Vec<_> = ids.iter().take(MOST).filter_map(|id| self.lane(*id, &l, cx)).collect();
        let more = ids.len().saturating_sub(MOST);
        let toast = self.store.read(cx).toast.clone().map(|t| {
            let button = t.button.clone().map(|(label, request)| {
                let store = self.store.clone();
                Button::new("toast-button", label)
                    .height(30.)
                    .on_click(move |_, _, cx| store.update(cx, |s, cx| s.press(request.clone(), cx)))
            });
            div()
                .id(("toast", t.number))
                .role(Role::Alert)
                .aria_label(t.text.clone())
                .row()
                .items_center()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(t.text))
                .children(button)
        });
        let ruler = kit::ruler(Self::measured, cx);
        let close = Button::icon_only("close", "close", t!("Hide window"))
            .height(24.)
            .on_click(|_, window, _| window.remove_window());
        div()
            .id("capsule")
            .role(Role::Dialog)
            .aria_label(t!("Downloads"))
            .size_full()
            .relative()
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.pane), window, cx))
            .text_color(l.ink)
            .body()
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.over = *over;
                cx.notify();
            }))
            .child(kit::grip(16.))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(15.))
                    .ps(px(16.))
                    // Room for the close button.
                    .pe(px(34.))
                    .py(px(15.))
                    .children(toast)
                    .children(lanes)
                    .when(more > 0, |d| {
                        d.child(div().text_color(l.dim).child(t!("and {more} more")))
                    })
                    .child(ruler.absolute().top_0().left_0().size_full()),
            )
            .child(div().absolute().top(px(5.)).end(px(5.)).occlude().child(close))
    }
}
