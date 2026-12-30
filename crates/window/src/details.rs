//! Details of a download.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, Render, Role, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use qldm_ipc::torrent::{Peer, Sharing, Swarm, Tracker};
use qldm_ipc::{Download, Happened, Piece, Reply, Request, State as Doing};

use crate::acts::{Act, can_pause, can_resume, doing};
use crate::files::Files;
use crate::kit::{Button, Says, one_line, tile};
use crate::look::{Look, Type, look};
use crate::state::REST;
use crate::store::{Measured, Store};
use crate::strip::{COLUMNS, map};
use crate::text::{self, Kind};

/// Corner radius of the page on glass.
pub const CONTENT_ROUND: gpui::Pixels = px(20.);
pub const WIDE: f32 = 356.;
const ROWS: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Progress,
    Connections,
    Files,
    Peers,
    History,
}

pub struct Details {
    store: Entity<Store>,
    tab: Tab,
    scroll: ScrollHandle,
    files: Option<(i64, Entity<Files>)>,
    swarm: Option<(i64, Swarm)>,
    looking: bool,
    _news: [Subscription; 2],
}

impl Details {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |details: &mut Details, _, cx| {
            details.look_inside(false, cx);
            cx.notify();
        });
        let measured = cx.subscribe(&store, |details: &mut Details, _, _: &Measured, cx| {
            details.look_inside(true, cx)
        });
        Details {
            store,
            tab: Tab::default(),
            scroll: ScrollHandle::new(),
            files: None,
            swarm: None,
            looking: false,
            _news: [news, measured],
        }
    }

    fn look_inside(&mut self, again: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(id) = store.focus.filter(|_| store.details) else {
            return;
        };
        let d = store.state.downloads.get(&id);
        let known = d.and_then(|d| d.torrent.as_ref()).is_some_and(|t| t.known);
        let (there, request, pause) = match self.tab {
            Tab::Files => {
                let there = self.files.as_ref().is_some_and(|(f, _)| *f == id);
                (there, Request::Contents { id }, 400)
            }
            // Refreshed continuously, because peers come and go without any other news.
            Tab::Peers => (false, Request::Swarm { id }, 1000),
            _ => return,
        };
        if !known || self.looking || (there && !again) {
            return;
        }
        self.looking = true;
        let found = store.call(request, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let found = found.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                match found {
                    Ok(Reply::Contents(c)) => match &this.files {
                        Some((f, view)) if *f == id => view.update(cx, |v, cx| v.update(c.files, cx)),
                        _ => this.files = Some((id, cx.new(|_| Files::new(c.files, false)))),
                    },
                    Ok(Reply::Swarm(s)) => this.swarm = Some((id, *s)),
                    _ => {}
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_millis(pause)).await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.looking = false;
                // The tab or the download may have changed in the meantime.
                this.look_inside(false, cx);
            });
        })
        .detach();
    }

    fn tabs(&self, torrent: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let tab = |name: &'static str, tab: Tab| {
            let gone = match torrent {
                true => self.tab == Tab::Connections,
                false => matches!(self.tab, Tab::Files | Tab::Peers),
            };
            let on = self.tab == tab || (tab == Tab::Progress && gone);
            let ring = l.ink;
            div()
                .id(name)
                .role(Role::Tab)
                .aria_label(name)
                .aria_selected(on)
                .focusable()
                .tab_index(0)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(3.))
                .rounded(l.capsule(7.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .text_color(if on { l.ink } else { l.dim })
                .when(on, |d| d.bg(if l.glass { l.up3 } else { l.bg }).strong())
                .focus_visible(move |s| s.border_color(ring))
                .on_click(cx.listener(move |t, _, _, cx| {
                    t.tab = tab;
                    let store = t.store.clone();
                    if let Some(id) = store.read(cx).focus {
                        store.update(cx, |s, cx| s.fetch_history(id, cx));
                    }
                    t.look_inside(false, cx);
                    cx.notify();
                }))
                .child(name)
        };
        div()
            .id("tabs")
            .role(Role::TabList)
            .flex()
            .flex_none()
            .gap(px(4.))
            .p(px(3.))
            .rounded(l.capsule(9.))
            .rim(&l)
            .bg(l.up2)
            .child(tab("Progress", Tab::Progress))
            .child(match torrent {
                true => tab("Files", Tab::Files),
                false => tab("Connections", Tab::Connections),
            })
            .when(torrent, |d| d.child(tab("Peers", Tab::Peers)))
            .child(tab("History", Tab::History))
    }
}

fn pairs(rows: Vec<(&'static str, String)>, l: &Look) -> impl IntoElement + use<> {
    let dim = l.dim;
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .children(rows.into_iter().map(move |(name, value)| {
            let value = text::shown(&value);
            div()
                .id(name)
                .role(Role::Label)
                .aria_label(format!("{name}: {value}"))
                .aria_value(format!("{name}: {value}"))
                .flex()
                .gap(px(10.))
                .child(div().flex_none().w(px(92.)).text_color(dim).child(name))
                .child(one_line(value.clone()).flex_1())
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(value.clone()).build(w, cx))
        }))
}

fn progress(d: &Download, ratio: f64, pieces: Vec<Piece>, colour: gpui::Hsla, l: &Look) -> AnyElement {
    let percent = text::percent(d).unwrap_or_else(|| text::size(d.done));
    let others = text::count(d.connections.into(), "peer", "peers");
    let seeders = d.torrent.as_ref().map_or(0, |t| t.seeders);
    let line = match d.state {
        Doing::Running if text::torrent_step(d).is_some() => text::torrent_step(d).unwrap_or_default().into(),
        Doing::Running if seeders > 0 => {
            let seeders = text::count(seeders.into(), "seeder", "seeders");
            format!("{others} ({seeders}), {}", text::speed(d.speed))
        }
        Doing::Running if d.torrent.is_some() => format!("{others}, {}", text::speed(d.speed)),
        Doing::Running if d.connections == 1 => format!("1 connection, {}", text::speed(d.speed)),
        Doing::Running => format!("{} connections, {}", d.connections, text::speed(d.speed)),
        Doing::Queued => "queued".into(),
        Doing::Paused => "paused".into(),
        Doing::Failed => "failed".into(),
        Doing::Done => text::when(d.finished_at.unwrap_or(d.added_at), text::now()),
    };
    let goes_to =
        d.to.as_ref()
            .and_then(|t| t.dir.clone())
            .unwrap_or_else(|| d.dir.clone());
    let mut rows = vec![
        ("Source", text::host(&d.url)),
        ("Save to", goes_to.display().to_string()),
    ];
    if let Some(torrent) = &d.torrent {
        rows[0].1 = "Torrent".into();
        let (given, giving) = (text::size(torrent.given), text::speed(torrent.giving));
        rows.push((
            "Uploaded",
            match torrent.sharing {
                Some(Sharing::Paused) => format!("{given}, paused"),
                Some(_) if torrent.giving > 0 => format!("{given}, {giving} to {others}"),
                Some(Sharing::UntilStopped) => format!("{given}, no limit"),
                Some(Sharing::UntilEnough) if ratio > 0. => {
                    format!("{given} of {}", text::size((d.done as f64 * ratio) as u64))
                }
                _ if torrent.giving > 0 => format!("{given}, {giving}"),
                _ => given,
            },
        ));
        rows.push(("Info hash", torrent.hash.clone()));
    }
    if d.state != Doing::Done {
        if let Some(work) = &d.work {
            rows.push(("Temp folder", work.display().to_string()));
        }
        rows.push((
            "Speed limit",
            if d.rate_limit == 0 {
                "None".into()
            } else {
                text::speed(d.rate_limit.into())
            },
        ));
        rows.push((
            "Resumable",
            match d.resumable {
                Some(true) => "Yes".into(),
                Some(false) => "No".into(),
                None => "Unknown".into(),
            },
        ));
    } else {
        rows.push(("Size", text::size(d.done)));
    }
    if let Some(category) = &d.category {
        rows.push(("Category", category.clone()));
    }
    if let Some(note) = &d.note {
        rows.push(("Note", note.clone()));
    }
    let total = d
        .total
        .filter(|t| *t > 0 && d.state != Doing::Done && !pieces.is_empty());
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(10.))
                .read_as(format!("{percent}, {line}"))
                .child(div().title(34.).line_height(px(40.)).child(percent))
                .child(div().text_color(l.dim).child(line)),
        )
        .when_some(total, |b, total| {
            let each = total.div_ceil((COLUMNS * ROWS) as u64);
            let shade = if l.dark { "White" } else { "Black" };
            b.child(map(pieces, total, ROWS, colour, l.track, l.ink)).child(
                div()
                    .text_color(l.dim)
                    .text_size(px(12.))
                    .child(format!("Each square is {}. {shade}: downloading.", text::size(each))),
            )
        })
        .child(pairs(rows, l))
        .into_any_element()
}

fn connections(d: &Download, pieces: &[Piece], colour: gpui::Hsla, l: &Look) -> AnyElement {
    let active: Vec<&Piece> = pieces.iter().filter(|p| p.active).collect();
    if active.is_empty() {
        let why = if d.state == Doing::Running {
            "Connecting…"
        } else {
            "No active connections."
        };
        return div().text_color(l.dim).says(why).into_any_element();
    }
    let host = text::host(&d.url);
    let row = |(n, p): (usize, &&Piece)| {
        let part = p.done as f32 / (p.end - p.start).max(1) as f32;
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .read_as(format!(
                "Connection {}, from {}, {}",
                n + 1,
                text::size(p.start),
                text::speed(p.speed)
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .text_color(l.dim)
                            .child(format!("{}, from {}", n + 1, text::size(p.start))),
                    )
                    .child(div().strong().child(text::speed(p.speed))),
            )
            .child(
                div().h(px(5.)).w_full().rounded(px(2.5)).bg(l.track).child(
                    div()
                        .h_full()
                        .w(gpui::relative(part.clamp(0., 1.)))
                        .rounded(px(2.5))
                        .bg(colour),
                ),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_color(l.dim).says(if active.len() == 1 {
            format!("1 connection to {host}")
        } else {
            format!("{} connections to {host}", active.len())
        }))
        .children(active.iter().enumerate().map(row))
        .into_any_element()
}

fn part(name: impl Into<SharedString>, rows: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    let name = name.into();
    div()
        .flex()
        .flex_col()
        .gap(px(9.))
        .child(
            div()
                .id(name.clone())
                .role(Role::Heading)
                .aria_label(name.clone())
                .aria_level(3)
                .strong()
                .child(name),
        )
        .children(rows)
}

fn swarm(d: &Download, swarm: &Swarm, l: &Look) -> AnyElement {
    let dim = l.dim;
    let known = |count: fn(&Tracker) -> Option<u32>| swarm.trackers.iter().filter_map(count).max();
    // Trackers usually list the same peers, so the largest count is the best estimate.
    let summary = |connected: u32, all: Option<u32>| match all.filter(|a| *a >= connected) {
        Some(all) => format!("{connected} connected, {} in total", text::number(all.into())),
        None => format!("{connected} connected"),
    };
    let leechers = swarm.connected.saturating_sub(swarm.seeders);
    let totals = vec![
        ("Seeders", summary(swarm.seeders, known(|t| t.seeders))),
        ("Leechers", summary(leechers, known(|t| t.leechers))),
        ("Found", text::count(swarm.found.into(), "address", "addresses")),
    ];
    let note = |s: &'static str| div().text_color(dim).says(s).into_any_element();

    let tracker = |t: &Tracker| {
        let name = text::shown(&t.name);
        let answer = match (&t.error, t.seeders, t.leechers) {
            (Some(why), ..) => {
                let mut letters = why.chars();
                let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                text::shown(&(first + letters.as_str()))
            }
            (_, Some(seeders), Some(leechers)) => format!(
                "{}, {}",
                text::count(seeders.into(), "seeder", "seeders"),
                text::count(leechers.into(), "leecher", "leechers")
            ),
            _ => "Not contacted yet".into(),
        };
        div()
            .read_as(format!("{name}: {answer}"))
            .child(one_line(name))
            .child(one_line(answer).text_color(if t.error.is_some() { l.warn } else { dim }))
            .into_any_element()
    };
    let mut trackers: Vec<_> = swarm.trackers.iter().map(tracker).collect();
    if trackers.is_empty() {
        trackers.push(note("No trackers. Peers are found through DHT."));
    }

    let peer = |p: &Peer| {
        let client = p.client.as_deref().map_or("Unknown client".into(), text::shown);
        let address = text::shown(&p.address);
        let moved = [("Received", p.received), ("sent", p.sent)];
        let moved = moved.map(|(what, n)| format!("{what} {}", text::size(n))).join(", ");
        let speeds = [("down", p.down), ("up", p.up)].map(|(name, n)| (name, text::speed(n)));
        let said = speeds.clone().map(|(name, n)| format!("{name} {n}")).join(", ");
        div()
            .read_as(format!("{address}, {client}. {moved}, {said}"))
            .flex()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(one_line(address))
                    .child(one_line(client).text_color(dim)),
            )
            .child(
                div().flex_none().flex().flex_col().items_end().children(
                    speeds
                        .into_iter()
                        .zip([p.down, p.up])
                        .filter(|(_, n)| *n > 0)
                        .map(|((name, speed), _)| {
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(speed)
                                .child(div().w(px(36.)).text_color(dim).child(name))
                        }),
                ),
            )
            .into_any_element()
    };
    let mut peers: Vec<_> = swarm.peers.iter().map(peer).collect();
    let more = (swarm.connected as usize).saturating_sub(peers.len());
    if more > 0 {
        let more = format!("{} more", text::number(more as u64));
        peers.push(div().text_color(dim).says(more).into_any_element());
    }
    if peers.is_empty() {
        let active = d.state == Doing::Running || d.torrent.as_ref().is_some_and(is_seeding);
        peers.push(note(match active {
            true => "No peers connected.",
            false => "Peers are shown while the torrent is downloading or seeding.",
        }));
    }
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(pairs(totals, l))
        .child(part("Trackers", trackers))
        .child(part("Connected peers", peers))
        .into_any_element()
}

fn is_seeding(t: &qldm_ipc::torrent::Torrent) -> bool {
    matches!(t.sharing, Some(Sharing::UntilEnough | Sharing::UntilStopped))
}

fn history(events: &[qldm_ipc::Event], l: &Look) -> AnyElement {
    let words = |what: Happened| match what {
        Happened::Added => "Added",
        Happened::Started => "Started",
        Happened::Paused => "Paused",
        Happened::Interrupted => "Interrupted",
        Happened::Failed => "Failed",
        Happened::NewAddress => "Link updated",
        Happened::Fetched => "Transfer complete",
        Happened::Finished => "Completed",
        Happened::Other => "Changed",
    };
    let now = text::now();
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .children(events.iter().enumerate().rev().map(|(i, e)| {
            let bad = matches!(e.what, Happened::Failed | Happened::Interrupted);
            let detail = e.detail.as_ref().map(|t| format!(", {t}")).unwrap_or_default();
            div()
                .flex()
                .gap(px(12.))
                .read_as(format!("{}{detail}, {}", words(e.what), text::when(e.at, now)))
                .id(("event", i))
                .child(
                    div()
                        .flex_none()
                        .mt(px(6.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(if bad { l.warn } else { l.faint }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().child(words(e.what)))
                        .when_some(e.detail.clone(), |d, t| {
                            d.child(div().text_color(l.dim).child(text::shown(&t)))
                        }),
                )
                .child(div().flex_none().text_color(l.dim).child(text::when(e.at, now)))
        }))
        .into_any_element()
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let panel = div()
            .id("details")
            .role(Role::Complementary)
            .aria_label("Details")
            .size_full()
            .bg(l.up)
            .when(l.glass, |d| d.rounded_r(CONTENT_ROUND))
            .border_l_1()
            .border_color(l.line);
        let Some(d) = store.focus.and_then(|id| store.state.downloads.get(&id)).cloned() else {
            return panel
                .p(px(22.))
                .text_color(l.dim)
                .child("Select a download to view its details.")
                .into_any_element();
        };
        let id = d.id;
        let colour = match store.state.colour(id) {
            Some(c) => l.colours[c],
            None => l.colours[REST],
        };
        let pieces = store.state.pieces.get(&id).cloned().unwrap_or_default();
        let events = store
            .history
            .as_ref()
            .filter(|(h, _)| *h == id)
            .map(|(_, e)| e.clone())
            .unwrap_or_default();
        let name = text::name(&d);
        let kind = Kind::of_download(&d);
        let about: SharedString = match d.total.or((d.state == Doing::Done).then_some(d.done)) {
            Some(size) => format!("{}, {}", kind.one(&name), text::size(size)).into(),
            None => kind.one(&name).into(),
        };
        let ratio = store.state.settings.share_ratio;
        let body = match self.tab {
            Tab::Files | Tab::Peers if d.torrent.is_none() => progress(&d, 0., pieces, colour, &l),
            Tab::Connections if d.torrent.is_some() => progress(&d, ratio, pieces, colour, &l),
            Tab::Files => match self.files.as_ref().filter(|(f, _)| *f == id) {
                Some((_, files)) => div().size_full().child(files.clone()).into_any_element(),
                None => div()
                    .text_color(l.dim)
                    .says("Fetching the file list from peers.")
                    .into_any_element(),
            },
            Tab::Peers => match self.swarm.as_ref().filter(|(s, _)| *s == id) {
                Some((_, found)) => swarm(&d, found, &l),
                None => div().text_color(l.dim).says("Searching for peers…").into_any_element(),
            },
            Tab::Progress => progress(&d, ratio, pieces, colour, &l),
            Tab::Connections => connections(&d, &pieces, colour, &l),
            Tab::History => history(&events, &l),
        };
        let store = self.store.clone();
        let button = |act: Act, label: &'static str| Button::new(label, label).on_click(doing(&store, act, id));
        let buttons = match d.state {
            _ if d.asks => vec![button(Act::Decide, "Confirm…").key()],
            Doing::Done => vec![button(Act::Open, "Open").key(), button(Act::Reveal, "Show in folder")],
            _ if can_resume(&d) => vec![
                button(Act::Resume, "Resume").key().icon("play"),
                button(Act::Settle, "Rename or move"),
            ],
            _ => vec![
                button(Act::Pause, "Pause").key().icon("pause").disabled(!can_pause(&d)),
                button(Act::Settle, "Rename or move"),
            ],
        };
        let close = self.store.clone();
        let more = self.store.clone();
        panel
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(22.))
            .py(px(18.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .child(tile(kind.icon(), colour, 40., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .read_as(format!("{name}, {about}"))
                            .child(one_line(text::shown(&name)).name())
                            .child(div().truncate().text_color(l.dim).child(about)),
                    )
                    .child(
                        div().mr(px(-8.)).child(
                            Button::icon_only("close-details", "close", "Close details")
                                .height(30.)
                                .on_click(move |_, _, cx: &mut App| close.update(cx, |s, cx| s.close_details(cx))),
                        ),
                    ),
            )
            .child(self.tabs(d.torrent.is_some(), cx))
            .child(
                crate::kit::with_bar(
                    &self.scroll,
                    div()
                        .id("details-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(body),
                )
                .flex_1()
                .min_h_0()
                .mr(px(-14.))
                .pr(px(14.)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .children(buttons)
                    .child(div().flex_1())
                    .child(
                        Button::icon_only("details-more", "more", "More").on_click(move |e, _, cx| {
                            more.update(cx, |s, cx| s.menu(id, e.position(), cx));
                        }),
                    ),
            )
            .into_any_element()
    }
}
