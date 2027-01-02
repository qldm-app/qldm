//! The window of a single download.

use std::time::Duration;

use gpui::{
    AnyElement, App, AsyncApp, Bounds, Context, Div, Entity, FocusHandle, Hsla, IntoElement, MouseMoveEvent,
    PathBuilder, Pixels, Render, Role, ScrollHandle, SharedString, Subscription, WeakEntity, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use qldm_countries::Country;
use qldm_ipc::plan::{Speeds, Then};
use qldm_ipc::torrent::Swarm;
use qldm_ipc::{Download, Event as Happening, Helper, Mirror, Piece, Reply, Request, Standing, State as Doing};
use qldm_language::{n, t};

use crate::acts::{Act, Wish, can_pause, can_resume, doing};
use crate::desk::Desk;
use crate::details::{history, pairs, swarm};
use crate::files::Files;
use crate::flags::flag;
use crate::frame::controls;
use crate::kit::{self, Button, Says, chip, field, one_line, para, pick, tile, with_bar};
use crate::look::{self, BAR, CONTROL, Look, Type, look};
use crate::side::Side as _;
use crate::small::{LIMITS, limit_name};
use crate::state::REST;
use crate::store::Store;
use crate::strip::{COLUMNS, map, strip};
use crate::table::{queue_name, status};
use crate::text::{self, Kind};
use crate::{keys, omni};

pub const WIDE: f32 = 700.;
pub const HIGH: f32 = 600.;
const LOW: f32 = 262.;
const OFTEN: Duration = Duration::from_millis(500);
/// Rows of the list of connections
const MOST: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Connections,
    Files,
    Peers,
    Speed,
    Server,
    Limits,
    History,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Tab::Overview => t!("Overview"),
            Tab::Connections => t!("Connections"),
            Tab::Files => t!("Files"),
            Tab::Peers => t!("Peers"),
            Tab::Speed => t!("Speed"),
            Tab::Server => t!("Server"),
            Tab::Limits => t!("Limits"),
            Tab::History => t!("History"),
        }
    }

    fn of(torrent: bool) -> &'static [Tab] {
        match torrent {
            true => &[
                Tab::Overview,
                Tab::Files,
                Tab::Peers,
                Tab::Speed,
                Tab::Limits,
                Tab::History,
            ],
            false => &[
                Tab::Overview,
                Tab::Connections,
                Tab::Speed,
                Tab::Server,
                Tab::Limits,
                Tab::History,
            ],
        }
    }
}

pub struct One {
    store: Entity<Store>,
    desk: WeakEntity<Desk>,
    id: i64,
    tab: Tab,
    small: bool,
    /// The height before the details were hidden
    height: Pixels,
    title: String,
    speeds: Option<Speeds>,
    events: Vec<Happening>,
    files: Option<Entity<Files>>,
    swarm: Option<Swarm>,
    limit: Entity<InputState>,
    limit_is_wrong: bool,
    mirrors: Vec<Mirror>,
    mirror: Entity<InputState>,
    mirror_is_wrong: bool,
    /// The devices that load parts
    helpers: Vec<Helper>,
    pointer: Option<Pixels>,
    graph: Bounds<Pixels>,
    looking: bool,
    /// State at the last look
    seen: Option<Doing>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _news: [Subscription; 3],
}

impl One {
    pub fn new(
        store: Entity<Store>,
        desk: WeakEntity<Desk>,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let news = cx.observe_in(&store, window, |one: &mut One, _, window, cx| one.follow(window, cx));
        let limit = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Other, such as 800 KB/s")));
        let typed = cx.subscribe(&limit, |one: &mut One, input, e: &InputEvent, cx| match e {
            InputEvent::PressEnter { .. } => {
                let rate = text::rate(input.read(cx).value().trim());
                one.limit_is_wrong = rate.is_none();
                rate.into_iter().for_each(|rate| one.set_limit(rate, cx));
                cx.notify();
            }
            InputEvent::Change => {
                one.limit_is_wrong = false;
                cx.notify();
            }
            _ => {}
        });
        let mirror =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("Link to the same file on another server")));
        let added = cx.subscribe_in(
            &mirror,
            window,
            |one: &mut One, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => one.add_mirror(window, cx),
                InputEvent::Change => {
                    one.mirror_is_wrong = false;
                    cx.notify();
                }
                _ => {}
            },
        );
        let mut one = One {
            store,
            desk,
            id,
            tab: Tab::default(),
            small: false,
            height: px(HIGH),
            title: String::new(),
            speeds: None,
            events: Vec::new(),
            files: None,
            swarm: None,
            limit,
            limit_is_wrong: false,
            mirrors: Vec::new(),
            helpers: Vec::new(),
            mirror,
            mirror_is_wrong: false,
            pointer: None,
            graph: Bounds::default(),
            looking: false,
            seen: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _news: [news, typed, added],
        };
        window.focus(&one.focus, cx);
        let tab = one.desk.read_with(cx, |d, _| d.first_tab).unwrap_or(0);
        let torrent = one.d(cx).is_some_and(|d| d.torrent.is_some());
        one.tab = Tab::of(torrent).get(tab).copied().unwrap_or_default();
        one.follow(window, cx);
        one
    }

    fn d<'a>(&self, cx: &'a App) -> Option<&'a Download> {
        self.store.read(cx).state.downloads.get(&self.id)
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.d(cx) else {
            return window.remove_window();
        };
        let name = text::name(d);
        let title = match text::percent(d).filter(|_| d.state != Doing::Done) {
            Some(percent) => format!("{percent} {name}"),
            None => name,
        };
        let state = Some(d.state);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        if self.seen != state {
            self.seen = state;
            self.look_closer(cx);
        }
        self.go_on(cx);
        cx.notify();
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        let runs = |one: &One, cx: &App| {
            let shares = |d: &Download| d.torrent.as_ref().is_some_and(|t| t.giving > 0);
            one.d(cx).is_some_and(|d| d.state == Doing::Running || shares(d))
        };
        if self.looking || !runs(self, cx) {
            return;
        }
        self.looking = true;
        cx.spawn(async move |this: WeakEntity<One>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(OFTEN).await;
                let go_on = this.update(cx, |one, cx| {
                    one.look_inside(cx);
                    one.looking = runs(one, cx);
                    one.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn look_closer(&mut self, cx: &mut Context<Self>) {
        self.look_inside(cx);
        self.ask(Request::History { id: self.id }, cx);
    }

    fn look_inside(&mut self, cx: &mut Context<Self>) {
        let id = self.id;
        self.store.update(cx, |s, cx| s.fetch_pieces_of(id, cx));
        match self.tab {
            Tab::Speed => self.ask(Request::Speeds { id }, cx),
            Tab::Files => self.ask(Request::Contents { id }, cx),
            Tab::Peers => self.ask(Request::Swarm { id }, cx),
            Tab::Server => self.ask(Request::Mirrors { id, urls: None }, cx),
            Tab::Overview if self.is_shared(cx) => self.ask(Request::Cooperate { id, on: None }, cx),
            _ => {}
        }
    }

    /// Whether other devices loaded parts.
    fn is_shared(&self, cx: &App) -> bool {
        let pieces = self.store.read(cx).state.pieces.get(&self.id);
        pieces.is_some_and(|p| p.iter().any(|p| p.helper.is_some()))
    }

    fn ask(&self, request: Request, cx: &mut Context<Self>) {
        let answer = self.store.read(cx).call(request, cx);
        cx.spawn(async move |this: WeakEntity<One>, cx: &mut AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |one, cx| {
                match answer {
                    Ok(Reply::Speeds(speeds)) => one.speeds = Some(*speeds),
                    Ok(Reply::History(events)) => one.events = events,
                    Ok(Reply::Mirrors(mirrors)) => one.mirrors = mirrors,
                    // They are unknown while the download is paused.
                    Ok(Reply::Cooperation(c)) if !c.helpers.is_empty() => one.helpers = c.helpers,
                    Ok(Reply::Swarm(swarm)) => one.swarm = Some(*swarm),
                    Ok(Reply::Contents(c)) => match &one.files {
                        Some(files) => files.update(cx, |v, cx| v.update(c.files, cx)),
                        None => {
                            let of = (one.store.clone(), one.id);
                            one.files = Some(cx.new(|_| Files::new(c.files, false).playable(of)));
                        }
                    },
                    _ => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn show(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.look_closer(cx);
        cx.notify();
    }

    fn set_limit(&mut self, rate: u32, cx: &mut Context<Self>) {
        let request = Request::Change {
            id: self.id,
            priority: None,
            rate_limit: Some(rate),
            address: None,
            place: None,
        };
        self.store.update(cx, |s, cx| s.tell(request, cx));
    }

    fn assign(&mut self, queue: Option<u32>, then: Option<Then>, cx: &mut Context<Self>) {
        let ids = vec![self.id];
        self.store
            .update(cx, |s, cx| s.tell(Request::Assign { ids, queue, then }, cx));
    }

    /// Hides everything below the numbers, or shows it again.
    fn fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = window.inner_window_bounds().get_bounds().size;
        self.small = !self.small;
        let height = match self.small {
            true => {
                self.height = now.height;
                px(LOW)
            }
            false => self.height.max(px(HIGH)),
        };
        window.resize(size(now.width, height));
        cx.notify();
    }

    fn tabs(&self, d: &Download, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let tabs = Tab::of(d.torrent.is_some()).iter().map(|tab| {
            let tab = *tab;
            kit::tab(tab.name(), tab == self.tab, &l)
                .py(px(4.))
                .on_click(cx.listener(move |one, _, _, cx| one.show(tab, cx)))
        });
        kit::tabs(&l).children(tabs)
    }

    fn head(&self, d: &Download, colour: Hsla, l: &Look, cx: &App) -> Div {
        let store = self.store.read(cx);
        let name = text::name(d);
        let kind = Kind::of_download(d);
        let (words, ink) = status(d, &store.state, l);
        let about = text::list([&kind.one(&name), &text::shown(&text::host(&d.url))]);
        let percent = text::percent(d).unwrap_or_else(|| text::size(d.done));
        let pieces = store.state.pieces.get(&d.id);
        let quiet = matches!(d.state, Doing::Paused | Doing::Failed | Doing::Queued);
        let bar = strip(d, pieces, if quiet { l.dim } else { colour }, l, 14.);
        let running = d.state == Doing::Running;
        let done = match d.total {
            Some(total) if d.state != Doing::Done => text::part_of(d.done, total),
            _ => text::size(d.done),
        };
        let nothing = || "–".to_owned();
        let speed = if running { text::speed(d.speed) } else { nothing() };
        let left = text::left(d).filter(|_| running);
        let sources = match d.torrent.is_some() {
            true => t!("Peers"),
            false => t!("Connections"),
        };
        let facts = [
            (t!("Downloaded"), done),
            (t!("Speed"), speed),
            (t!("Time left"), left.map_or_else(nothing, text::duration)),
            (sources, text::number(d.connections.into())),
        ];
        let facts = facts.into_iter().enumerate().map(|(i, (name, value))| {
            div()
                .flex_1()
                .min_w_0()
                .when(i > 0, |d| d.border_start().border_color(l.line).ps(px(12.)))
                .read_as(format!("{name}: {value}"))
                .child(div().text_color(l.dim).text_size(px(12.)).child(name))
                .child(one_line(value).text_size(px(15.)).line_height(px(22.)).strong())
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(13.))
                    .child(tile(kind.icon(), colour, 44., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .read_as(format!("{name}, {about}"))
                            .child(one_line(text::shown(&name)).name().text_size(px(16.)))
                            .child(one_line(about).text_color(l.dim)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_col()
                            .column_end()
                            .max_w(px(240.))
                            .read_as(format!("{percent}, {words}"))
                            .child(div().title(28.).line_height(px(32.)).child(percent))
                            .child(one_line(words).max_w_full().text_color(ink)),
                    ),
            )
            .child(bar)
            .child(div().row().gap(px(14.)).children(facts))
    }

    fn overview(&self, d: &Download, colour: Hsla, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let yes = |yes: Option<bool>| match yes {
            Some(true) => t!("Yes"),
            Some(false) => t!("No"),
            None => t!("Unknown"),
        };
        let to = d.to.as_ref().and_then(|t| t.dir.as_ref()).unwrap_or(&d.dir);
        let mut rows = vec![
            (t!("Link"), text::shown(&d.url)),
            (t!("Save to"), text::shown(&to.display().to_string())),
        ];
        if let Some(size) = d.total {
            rows.push((t!("Size"), text::size(size)));
        }
        if d.torrent.is_none() {
            rows.push((t!("Resumable"), yes(d.resumable).into()));
        }
        if let Some(category) = &d.category {
            rows.push((t!("Category"), text::shown(category)));
        }
        rows.push((t!("Queue"), text::shown(&queue_name(d, &store.state))));
        rows.push((t!("Added"), text::when(d.added_at, text::now())));
        if let Some(at) = d.finished_at {
            rows.push((t!("Completed"), text::when(at, text::now())));
        }
        if let Some(torrent) = &d.torrent {
            rows.push((t!("Uploaded"), text::size(torrent.given)));
            rows.push((t!("Info hash"), torrent.hash.clone()));
        }
        if let Some(work) = d.work.as_ref().filter(|_| d.state != Doing::Done) {
            rows.push((t!("Temp folder"), text::shown(&work.display().to_string())));
        }
        if let Some(note) = &d.note {
            rows.push((t!("Note"), text::shown(note)));
        }
        let failed = d.error.as_ref().filter(|_| d.state != Doing::Done).map(|_| {
            let (words, remedy) = text::trouble(d);
            let act = match remedy {
                text::Remedy::SignIn => Some(Act::SignIn),
                _ if d.state != Doing::Running && d.video.is_none() && d.torrent.is_none() => Some(Act::Readdress),
                _ => None,
            };
            let button = act.map(|act| {
                Button::new("remedy", act.label())
                    .height(30.)
                    .on_click(cx.listener(move |one, _, _, cx| {
                        let wish = Wish::Ask(act, vec![one.id]);
                        let _ = one.desk.update(cx, |desk, cx| desk.in_front(wish, cx));
                    }))
            });
            div()
                .row()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(10.))
                .rounded(l.round(9.))
                .bg(l.tint(l.bad, 0.12))
                .child(div().flex_1().min_w_0().text_color(l.bad).says(words))
                .children(button)
        });
        let pieces = store.state.pieces.get(&d.id).cloned().unwrap_or_default();
        let total = d
            .total
            .filter(|t| *t > 0 && !pieces.is_empty() && d.state != Doing::Done);
        let devices = self
            .is_shared(cx)
            .then(|| crate::crew::view(d, &pieces, &self.helpers, colour, l));
        let squares = total.map(|total| {
            let each = total.div_ceil((COLUMNS * 9) as u64);
            div()
                .flex_none()
                .w(px(258.))
                .child(map(pieces, total, 9, colour, l))
                .child(
                    div()
                        .mt(px(10.))
                        .text_color(l.dim)
                        .text_size(px(12.))
                        .child(para(t!("Each square is {}.", text::size(each)))),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(failed)
            .child(
                div()
                    .row()
                    .gap(px(24.))
                    .child(div().flex_1().min_w_0().child(pairs(rows, l)))
                    .children(squares),
            )
            .children(devices.map(|devices| {
                let title = div().strong().says(t!("Cooperative download"));
                div().flex().flex_col().gap(px(12.)).child(title).child(devices)
            }))
            .into_any_element()
    }

    fn connections(&self, d: &Download, colour: Hsla, l: &Look, window: &Window, cx: &App) -> AnyElement {
        let none = Vec::new();
        let pieces = self.store.read(cx).state.pieces.get(&d.id).unwrap_or(&none);
        let is_done = |p: &Piece| p.done >= p.end.saturating_sub(p.start);
        let mut open: Vec<&Piece> = pieces.iter().filter(|p| !is_done(p)).collect();
        open.sort_by_key(|p| p.start);
        let whole = pieces.len() - open.len();
        let said = match (d.state, pieces.len()) {
            (Doing::Done, _) => t!("The download is complete.").to_owned(),
            (_, 0) if d.state == Doing::Running => t!("Connecting…").into(),
            (_, 0) => t!("No active connections.").into(),
            (_, all) => t!(
                "{} of {} parts completed",
                text::number(whole as u64),
                text::number(all as u64)
            ),
        };
        let widths = [28., 38., 0., 118., 88., 84., 104.];
        let place = |i: usize| match widths[i] {
            0. => div().flex_1().min_w_0(),
            w => div().flex_none().w(px(w)),
        };
        let names = [
            "#",
            "",
            t!("Part of the file"),
            t!("Progress"),
            t!("Speed"),
            t!("Received"),
            t!("Status"),
        ];
        let head = names.into_iter().enumerate().map(|(i, name)| {
            place(i)
                .when((4..6).contains(&i), |d| d.text_end().pe(px(14.)))
                .child(one_line(name))
        });
        let runs = d.state == Doing::Running;
        let rows = open.iter().take(MOST).enumerate().map(|(i, p)| {
            let length = (p.end - p.start).max(1);
            let part = p.done as f32 / length as f32;
            let words = match () {
                _ if !runs => t!("Paused"),
                _ if p.active && p.waiting => t!("Connecting"),
                _ if p.active => t!("Receiving"),
                _ => t!("Waiting"),
            };
            let colour = p.helper.map_or(colour, |h| l.helper(colour, h));
            let range = t!("{} to {}", text::size(p.start), text::size(p.end));
            let speed = if p.active && p.speed > 0 {
                text::speed(p.speed)
            } else {
                String::new()
            };
            let country = p.server.and_then(Country::of);
            let from = country.map(|c| c.name().to_owned()).unwrap_or_default();
            let dim = if p.active { l.ink } else { l.dim };
            div()
                .read_as(text::list([&t!("Connection {}", i + 1), &from, &range, words, &speed]))
                .row()
                .items_center()
                .h(px(30.))
                .border_t_1()
                .border_color(l.line.opacity(0.5))
                .text_color(dim)
                .child(place(0).text_color(l.dim).child(text::number(i as u64 + 1)))
                .child(place(1).children(country.map(|c| flag(c, 20., window))))
                .child(place(2).child(one_line(range).pe(px(10.))))
                .child(
                    place(3)
                        .row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .child(crate::strip::bar(part, p.active, (colour, l.track, l.ink), 6.)),
                        )
                        .child(div().flex_none().w(px(38.)).child(format!("{:.0} %", part * 100.))),
                )
                .child(place(4).text_end().pe(px(14.)).child(one_line(speed)))
                .child(place(5).text_end().pe(px(14.)).child(one_line(text::size(p.done))))
                .child(
                    place(6)
                        .row()
                        .items_center()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(7.))
                                .rounded_full()
                                .bg(match p.active && !p.waiting {
                                    true => colour,
                                    false => l.faint.opacity(0.6),
                                }),
                        )
                        .child(one_line(words)),
                )
        });
        div()
            .flex()
            .flex_col()
            .child(div().pb(px(12.)).text_color(l.dim).says(said))
            .when(!open.is_empty(), |b| {
                b.child(
                    div()
                        .row()
                        .items_center()
                        .h(px(26.))
                        .text_size(px(12.))
                        .text_color(l.dim)
                        .children(head),
                )
                .children(rows)
            })
            .into_any_element()
    }

    fn speed(&self, d: &Download, colour: Hsla, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(speeds) = self.speeds.as_ref().filter(|s| s.values.len() > 1) else {
            let why = match d.state {
                Doing::Running => t!("The graph appears after a few seconds."),
                _ => t!("There is no speed graph, because this download has not run since the last start."),
            };
            return div().text_color(l.dim).says(why).into_any_element();
        };
        let top = scale(speeds.values.iter().copied().max().unwrap_or(0).into());
        let long = (speeds.values.len() - 1) as f64 * f64::from(speeds.every);
        let now = if d.state == Doing::Running { d.speed } else { 0 };
        let mut facts = vec![
            (t!("Average"), text::speed(speeds.average)),
            (t!("Highest"), text::speed(speeds.peak.max(now))),
        ];
        if d.state == Doing::Running {
            facts.insert(0, (t!("Now"), text::speed(d.speed)));
        }
        if d.rate_limit > 0 {
            facts.push((t!("Speed limit"), text::speed(d.rate_limit.into())));
        }
        let facts = facts.into_iter().map(|(name, value)| {
            div()
                .read_as(format!("{name}: {value}"))
                .child(div().text_color(l.dim).text_size(px(12.)).child(name))
                .child(div().text_size(px(16.)).line_height(px(24.)).strong().child(value))
        });
        let (values, look) = (speeds.values.clone(), l.clone());
        let average = speeds.average as f32 / top as f32;
        let pointed = self.pointer.and_then(|x| {
            let part = (x - self.graph.left()) / self.graph.size.width.max(px(1.));
            let at = (part * (values.len() - 1) as f32).round();
            (0. ..values.len() as f32).contains(&at).then_some(at as usize)
        });
        let label = pointed.map(|at| {
            let ago = (values.len() - 1 - at) as f64 * f64::from(speeds.every);
            let when = match ago {
                0. => t!("Now").into(),
                ago => t!("{} ago", text::duration(ago)),
            };
            let part = at as f32 / (values.len() - 1) as f32;
            let words = div()
                .absolute()
                .top(px(6.))
                .px(px(11.))
                .py(px(6.))
                .rounded(px(9.))
                .bg(l.sheet)
                .shadow(kit::shadow(l))
                .whitespace_nowrap()
                .child(div().strong().child(text::speed(values[at].into())))
                .child(div().text_size(px(12.)).text_color(l.dim).child(when));
            let x = self.graph.size.width * part;
            match part > 0.6 {
                true => words.right(self.graph.size.width - x + px(12.)),
                false => words.left(x + px(12.)),
            }
        });
        let this = cx.entity();
        let graph = canvas(
            move |bounds, _, cx| this.update(cx, |one, _| one.graph = bounds),
            move |bounds, (), window, _| paint(&values, top, average, pointed, bounds, colour, &look, window),
        );
        let mark = |part: f32| {
            div()
                .absolute()
                .top(gpui::relative(part))
                .mt(px(-9.))
                .right_0()
                .text_size(px(12.))
                .text_color(l.dim)
                .child(text::speed((top as f32 * (1. - part)) as u64))
        };
        let said = t!(
            "Speed graph. Average {}, highest {}",
            text::speed(speeds.average),
            text::speed(speeds.peak)
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().row().gap(px(40.)).children(facts))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .pt(px(8.))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(74.))
                            .h(px(168.))
                            .child(mark(0.))
                            .child(mark(0.5)),
                    )
                    .child(
                        div()
                            .id("speed-graph")
                            .role(Role::Image)
                            .aria_label(said)
                            .relative()
                            .flex_1()
                            .h(px(168.))
                            .on_mouse_move(cx.listener(|one, e: &MouseMoveEvent, _, cx| {
                                one.pointer = Some(e.position.x);
                                cx.notify();
                            }))
                            .on_hover(cx.listener(|one, over: &bool, _, cx| {
                                if !over {
                                    one.pointer = None;
                                    cx.notify();
                                }
                            }))
                            .child(graph.size_full())
                            .children(label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pl(px(84.))
                    .mt(px(-10.))
                    .text_size(px(12.))
                    .text_color(l.dim)
                    .child(t!("{} ago", text::duration(long)))
                    .child(t!("Now")),
            )
            .into_any_element()
    }

    fn change_mirrors(&mut self, change: impl FnOnce(&mut Vec<String>), cx: &mut Context<Self>) {
        let mut urls = self.mirrors.iter().map(|m| m.url.clone()).collect();
        change(&mut urls);
        let (id, urls) = (self.id, Some(urls));
        self.ask(Request::Mirrors { id, urls }, cx);
    }

    fn add_mirror(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.mirror.read(cx).value();
        let mut links = text::addresses(&typed);
        links.retain(|l| !text::is_magnet(l) && self.mirrors.iter().all(|m| m.url != *l));
        self.mirror_is_wrong = links.is_empty() || self.mirrors.len() + links.len() > qldm_ipc::MOST_MIRRORS;
        if !self.mirror_is_wrong {
            self.mirror.update(cx, |i, cx| i.set_value("", window, cx));
            self.change_mirrors(|urls| urls.extend(links), cx);
        }
        cx.notify();
    }

    fn mirrors(&self, l: &Look, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.mirrors.iter().enumerate().map(|(i, m)| {
            let (state, ink) = match &m.standing {
                Standing::New => (t!("Checking…").to_owned(), l.dim),
                Standing::Good if m.connections > 0 => {
                    (n!(m.connections, "1 connection", "{n} connections"), l.colours[1])
                }
                Standing::Good => (t!("Ready").into(), l.colours[1]),
                Standing::Bad(why) => (t!("Not used: {}", text::shown(why)), l.warn),
            };
            let host = text::host(&m.url);
            let url = m.url.clone();
            let remove = cx.listener(move |one: &mut One, _: &gpui::ClickEvent, _, cx| {
                one.change_mirrors(|urls| urls.retain(|u| *u != url), cx)
            });
            div()
                .row()
                .items_center()
                .gap(px(9.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .row()
                        .gap(px(9.))
                        .read_as(format!("{host}, {state}"))
                        .child(div().flex_none().w(px(219.)).child(one_line(host)))
                        .child(div().flex_1().min_w_0().text_color(ink).child(one_line(state))),
                )
                .child(
                    Button::icon_only(("mirror", i), "close", t!("Remove mirror"))
                        .height(26.)
                        .on_click(remove),
                )
        });
        let add = cx.listener(|one: &mut One, _: &gpui::ClickEvent, window, cx| one.add_mirror(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .child(div().strong().says(t!("Mirrors")))
                    .child(div().text_color(l.dim).says(t!(
                        "The same file on other servers. It is downloaded from all of them at the same time after a comparison."
                    ))),
            )
            .children(rows)
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(8.))
                    .child(field(t!("Mirror"), &self.mirror, window, cx).flex_1().min_w_0())
                    .child(Button::new("add-mirror", t!("Add")).on_click(add)),
            )
            .when(self.mirror_is_wrong, |c| {
                c.child(div().text_color(l.bad).says(t!("Enter a new link to a file.")))
            })
            .into_any_element()
    }

    fn server(&self, d: &Download, l: &Look, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let may_have = d.video.is_none() && d.state != Doing::Done;
        let mirrors = may_have.then(|| self.mirrors(l, window, cx));
        let Some(server) = &d.server else {
            let words = t!("The server is shown after the download has started.");
            return div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(div().text_color(l.dim).says(words))
                .children(mirrors)
                .into_any_element();
        };
        let country = server.address.and_then(Country::of);
        let place = country.map_or(t!("Unknown country").into(), |c| c.name());
        let yes = |yes: Option<bool>| match yes {
            Some(true) => t!("Yes"),
            Some(false) => t!("No"),
            None => t!("Unknown"),
        };
        let mut rows = vec![
            (
                t!("IP address"),
                server
                    .address
                    .map_or(t!("Hidden by the proxy").into(), |a| a.to_string()),
            ),
            (
                t!("Encryption"),
                match server.encrypted {
                    true => t!("Yes, HTTPS").into(),
                    false if d.url.starts_with("ftp:") => t!("None, FTP").into(),
                    false => t!("None, HTTP").into(),
                },
            ),
        ];
        if let Some(software) = &server.software {
            rows.push((t!("Software"), text::shown(software)));
        }
        rows.push((t!("Resumable"), yes(d.resumable).into()));
        let none = Vec::new();
        let pieces = self.store.read(cx).state.pieces.get(&d.id).unwrap_or(&none);
        let mut others: Vec<(std::net::IpAddr, usize)> = Vec::new();
        for address in pieces.iter().filter(|p| p.active).filter_map(|p| p.server) {
            match others.iter_mut().find(|(a, _)| *a == address) {
                Some((_, count)) => *count += 1,
                None => others.push((address, 1)),
            }
        }
        others.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let others = (others.len() > 1).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(div().strong().says(t!("Servers in use")))
                .children(others.into_iter().map(|(address, count)| {
                    let country = Country::of(address);
                    let count = n!(count, "1 connection", "{n} connections");
                    let place = country.map(|c| c.name()).unwrap_or_default();
                    div()
                        .read_as(text::list([&address.to_string(), &place, &count]))
                        .row()
                        .items_center()
                        .gap(px(9.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(20.))
                                .children(country.map(|c| flag(c, 20., window))),
                        )
                        .child(div().flex_none().w(px(190.)).child(one_line(address.to_string())))
                        .child(div().flex_1().min_w_0().child(one_line(place)))
                        .child(div().flex_none().text_color(l.dim).child(count))
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(18.))
                    .children(country.map(|c| flag(c, 60., window)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .read_as(format!("{place}, {}", server.host))
                            .child(div().title(20.).line_height(px(28.)).child(place.clone()))
                            .child(one_line(text::shown(&server.host)).text_color(l.dim)),
                    ),
            )
            .child(pairs(rows, l))
            .children(others)
            .children(mirrors)
            // The license of the data demands this link.
            .child(
                div().row().child(
                    div()
                        .id("db-ip")
                        .role(Role::Link)
                        .aria_label(t!("IP geolocation by DB-IP"))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(l.dim)
                        .hover(|s| s.text_color(l.ink))
                        .on_click(|_, _, cx| cx.open_url("https://db-ip.com"))
                        .child(t!("IP geolocation by DB-IP")),
                ),
            )
            .into_any_element()
    }

    fn limits(&self, d: &Download, l: &Look, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let part = |name: &'static str, words: &'static str| {
            div().flex().flex_col().gap(px(9.)).child(
                div()
                    .child(div().strong().says(name))
                    .child(div().text_color(l.dim).says(words)),
            )
        };
        let limit = d.rate_limit;
        let chips = LIMITS.into_iter().map(|rate| {
            let set = cx.listener(move |one: &mut One, _: &gpui::ClickEvent, _, cx| one.set_limit(rate, cx));
            chip(("limit", rate as usize), limit_name(rate), rate == limit, cx, set)
        });
        let other = (!LIMITS.contains(&limit)).then(|| chip("limit-own", limit_name(limit), true, cx, |_, _, _| {}));
        let settings = &self.store.read(cx).state.settings;
        let queues: Vec<(u32, String)> = settings
            .queues
            .iter()
            .map(|q| q.id)
            .chain([qldm_ipc::plan::MAIN])
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|id| (id, crate::table::name_of_queue(id, settings)))
            .collect();
        let choices = queues
            .iter()
            .map(|(id, name)| (name.clone().into(), *id == d.queue))
            .collect();
        let this = cx.entity();
        let ids: Vec<u32> = queues.iter().map(|(id, _)| *id).collect();
        let now = crate::table::name_of_queue(d.queue, settings);
        let queue = pick("queue", t!("Queue"), now, choices, cx, move |i, _, cx| {
            this.update(cx, |one, cx| one.assign(Some(ids[i]), None, cx));
        });
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                part(t!("Speed limit"), t!("For this download only."))
                    .child(div().row().flex_wrap().gap(px(6.)).children(chips).children(other))
                    .child(
                        div().row().child(
                            div()
                                .w(px(260.))
                                .child(field(t!("Speed limit"), &self.limit, window, cx)),
                        ),
                    )
                    .children(self.limit_is_wrong.then(|| {
                        div()
                            .text_color(l.bad)
                            .says(t!("Invalid speed. Examples: 2 MB/s, 800 KB/s."))
                    })),
            )
            .child(part(t!("Queue"), t!("The queue decides when the download starts.")).child(div().row().child(queue)))
            .into_any_element()
    }

    fn foot(&self, d: &Download, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let button = |act: Act| Button::new(act.label(), act.label()).on_click(doing(&self.store, act, d.id));
        let ends = d.state == Doing::Done;
        let buttons = match () {
            _ if ends => vec![button(Act::Open).key(), button(Act::Reveal)],
            _ if can_resume(d) => vec![button(Act::Resume).key().icon("play")],
            _ => vec![button(Act::Pause).key().icon("pause").disabled(!can_pause(d))],
        };
        let play = crate::acts::can_play(d).then(|| button(Act::Play).icon("watch"));
        let buttons = buttons.into_iter().chain(play);
        let all = [Then::Nothing, Then::Open, Then::Sleep, Then::Hibernate, Then::ShutDown];
        let choices = all.map(|then| (then_name(then).into(), then == d.then)).into();
        let this = cx.entity();
        let then = pick(
            "then",
            t!("When completed"),
            then_name(d.then),
            choices,
            cx,
            move |i, _, cx| this.update(cx, |one, cx| one.assign(None, Some(all[i]), cx)),
        );
        let then = (!ends).then(|| {
            div()
                .row()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(l.dim).whitespace_nowrap().child(t!("When completed")))
                .child(then)
        });
        let fold = if self.small {
            t!("Show details")
        } else {
            t!("Hide details")
        };
        div()
            .row()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .children(buttons)
            .child(div().flex_1())
            .children(then)
            .child(
                Button::new("fold", fold)
                    .quiet()
                    .on_click(cx.listener(|one, _, window, cx| one.fold(window, cx))),
            )
    }
}

pub fn then_name(then: Then) -> &'static str {
    match then {
        Then::Nothing => t!("Do nothing"),
        Then::Open => t!("Open the file"),
        Then::Sleep => t!("Sleep"),
        Then::Hibernate => t!("Hibernate"),
        Then::ShutDown => t!("Shut down"),
    }
}

/// The upper end of a scale for values up to `most`
fn scale(most: u64) -> u64 {
    let mut unit = 1024;
    while most / unit >= 1000 {
        unit *= 1024;
    }
    let steps = [
        1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 20, 25, 30, 40, 50, 60, 80, 100, 120, 150, 200,
    ];
    let more = [250, 300, 400, 500, 600, 800, 1000];
    let found = steps.into_iter().chain(more).find(|s| s * unit >= most);
    found.unwrap_or(1000) * unit
}

#[allow(clippy::too_many_arguments)]
fn paint(
    values: &[u32],
    top: u64,
    average: f32,
    pointed: Option<usize>,
    area: Bounds<Pixels>,
    colour: Hsla,
    l: &Look,
    window: &mut Window,
) {
    let level = |part: f32| area.bottom() - area.size.height * part.clamp(0., 1.);
    for part in [0., 0.5, 1.] {
        let line = Bounds::new(point(area.left(), level(part)), size(area.size.width, px(1.)));
        window.paint_quad(fill(line, l.line));
    }
    let last = (values.len() - 1).max(1) as f32;
    let place = |i: usize| {
        let x = area.left() + area.size.width * (i as f32 / last);
        point(x, level(values[i] as f32 / top as f32))
    };
    let mut below = PathBuilder::fill();
    below.move_to(point(area.left(), area.bottom()));
    let mut line = PathBuilder::stroke(px(2.));
    line.move_to(place(0));
    for i in 0..values.len() {
        below.line_to(place(i));
        if i > 0 {
            line.line_to(place(i));
        }
    }
    below.line_to(point(area.right(), area.bottom()));
    below.close();
    if let Ok(path) = below.build() {
        let stop = |a: f32, at: f32| linear_color_stop(colour.opacity(a), at);
        window.paint_path(path, linear_gradient(180., stop(0.3, 0.), stop(0.04, 1.)));
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, colour);
    }
    let count = (f32::from(area.size.width) / 9.) as usize;
    for i in 0..count {
        let dash = Bounds::new(
            point(area.left() + px(i as f32 * 9.), level(average)),
            size(px(5.), px(1.)),
        );
        window.paint_quad(fill(dash, l.dim));
    }
    if let Some(at) = pointed {
        let at = place(at);
        let line = Bounds::new(point(at.x, area.top()), size(px(1.), area.size.height));
        window.paint_quad(fill(line, l.faint));
        let dot = |r: f32| Bounds::new(point(at.x - px(r), at.y - px(r)), size(px(2. * r), px(2. * r)));
        window.paint_quad(fill(dot(6.), l.sheet).corner_radii(px(6.)));
        window.paint_quad(fill(dot(4.), colour).corner_radii(px(4.)));
    }
}

impl Render for One {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let id = self.id;
        let whole = look::fitted(div(), window, cx)
            .id("one")
            .key_context("QLDM")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .text_color(l.ink)
            .body()
            .on_action(|_: &keys::Close, window, _| window.remove_window())
            .on_action(|_: &keys::Escape, window, _| window.remove_window())
            .on_action(cx.listener(|one, _: &keys::Paste, _, cx| {
                if let Some(text) = omni::pasted(cx) {
                    let links = text::addresses(&text);
                    one.store.update(cx, |s, cx| omni::add(s, links, cx));
                }
            }))
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.pane), window, cx));
        let Some(d) = self.d(cx).cloned() else {
            return whole.into_any_element();
        };
        let colour = l.colours[self.store.read(cx).state.colour(id).unwrap_or(match d.state {
            Doing::Done => 1,
            _ => REST,
        })];
        let body = (!self.small).then(|| match self.tab {
            Tab::Overview => self.overview(&d, colour, &l, cx),
            Tab::Connections => self.connections(&d, colour, &l, window, cx),
            Tab::Speed => self.speed(&d, colour, &l, cx),
            Tab::Server => self.server(&d, &l, window, cx),
            Tab::Limits => self.limits(&d, &l, window, cx),
            Tab::History => history(&self.events, &l),
            Tab::Files => match &self.files {
                Some(files) => div().size_full().child(files.clone()).into_any_element(),
                None => div()
                    .text_color(l.dim)
                    .says(t!("Fetching the file list from peers."))
                    .into_any_element(),
            },
            Tab::Peers => match &self.swarm {
                Some(found) => swarm(&d, found, &l),
                None => div()
                    .text_color(l.dim)
                    .says(t!("Searching for peers…"))
                    .into_any_element(),
            },
        });
        let bar = div()
            .id("bar")
            .row()
            .flex_none()
            .items_center()
            .h(BAR)
            .w_full()
            .ps(px(24.))
            .map(kit::drags)
            .child(
                div()
                    .strong()
                    .text_color(l.dim)
                    .child(SharedString::from(t!("Download"))),
            )
            .child(div().flex_1())
            .child(div().flex_none().w(CONTROL * 3.));
        whole
            .child(
                div().relative().flex().flex_col().size_full().child(bar).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap(px(16.))
                        .px(px(24.))
                        .pb(px(18.))
                        .child(self.head(&d, colour, &l, cx))
                        .children(body.is_some().then(|| self.tabs(&d, cx)))
                        .map(|c| match body {
                            Some(body) => c.child(
                                with_bar(
                                    &self.scroll,
                                    div()
                                        .id("one-body")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.scroll)
                                        .child(body),
                                )
                                .flex_1()
                                .min_h_0()
                                .me(px(-14.))
                                .pe(px(14.)),
                            ),
                            None => c.child(div().flex_1()),
                        })
                        .child(self.foot(&d, cx)),
                ),
            )
            .children(controls(window, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_round_and_large_enough() {
        const MB: u64 = 1 << 20;
        assert_eq!(scale(0), 1024);
        assert_eq!(scale(5 * MB + 1), 6 * MB);
        assert_eq!(scale(999 * MB), 1000 * MB);
        for speed in [1, 700, 900_000, 3_456_789, 87 * MB, 2000 * MB] {
            let top = scale(speed);
            assert!(top >= speed && top <= (speed * 5 / 2).max(1024), "{speed}: {top}");
        }
    }
}
