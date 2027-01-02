//! Cooperative downloads: other devices load parts of a file.

use std::collections::HashSet;
use std::f32::consts::TAU;
use std::time::Duration;

use gpui::{
    AnyElement, AsyncApp, Bounds, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Hsla, PathBuilder,
    Pixels, Render, Role, Stateful, Window, canvas, div, point, prelude::*, px,
};
use qldm_ipc::{
    Adapter, Cooperation, Download, Help, HelpState, Helper, Partner, Piece, Reply, Request, Standing, State as Doing,
    Which, reachable,
};
use qldm_language::t;

use crate::acts::unshared;
use crate::dialogs::Closed;
use crate::keys;
use crate::kit::{Button, Says, card, one_line, para, pick};
use crate::look::{Look, Type, look};
use crate::settings::devices::code;
use crate::side::Side as _;
use crate::state::REST;
use crate::store::Store;
use crate::text;

const OFTEN: Duration = Duration::from_secs(1);

/// What one device loaded of a file
#[derive(Clone, Debug, Default, PartialEq)]
struct Share {
    done: u64,
    /// The rest of the parts that it is loading
    loading: u64,
    speed: u64,
}

/// The shares of this computer and of the other devices, in this order.
fn shares(pieces: &[Piece], helpers: usize) -> Vec<Share> {
    let most = pieces.iter().filter_map(|p| p.helper).max().map_or(0, |h| h + 1);
    let mut all = vec![Share::default(); 1 + helpers.max(most)];
    for p in pieces {
        let share = &mut all[p.helper.map_or(0, |h| h + 1)];
        share.done += p.done;
        if p.active {
            share.loading += (p.end - p.start).saturating_sub(p.done);
            share.speed += p.speed;
        }
    }
    all
}

/// Draws a part of a ring. `from` and `to` are parts of the whole, clockwise from the top.
fn arc(area: Bounds<Pixels>, wide: f32, (from, to): (f32, f32), colour: Hsla, window: &mut Window) {
    let radius = (f32::from(area.size.width) - wide) / 2.;
    let at = |part: f32| {
        let (sin, cos) = (part * TAU).sin_cos();
        area.center() + point(px(radius * sin), px(-radius * cos))
    };
    let steps = ((to - from) * 120.).ceil() as usize;
    if steps == 0 {
        return;
    }
    let mut path = PathBuilder::stroke(px(wide));
    path.move_to(at(from));
    for i in 1..=steps {
        path.line_to(at(from + (to - from) * i as f32 / steps as f32));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

/// A ring with a color for each device: bright for what it loaded, light for what it is loading.
fn ring(shares: &[Share], total: u64, colours: Vec<Hsla>, track: Hsla, side: f32) -> impl IntoElement + use<> {
    let part = |bytes: u64| bytes as f32 / total.max(1) as f32;
    let parts: Vec<_> = shares.iter().map(|s| (part(s.done), part(s.loading))).collect();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let wide = side * 0.16;
            arc(bounds, wide, (0., 1.), track, window);
            let mut from = 0.;
            for ((done, loading), colour) in parts.into_iter().zip(colours) {
                for (size, colour) in [(done, colour), (loading, colour.opacity(0.35))] {
                    let to = f32::min(from + size, 1.);
                    arc(bounds, wide, (from, to), colour, window);
                    from = to;
                }
            }
        },
    )
    .size(px(side))
}

/// The shares of all devices with their colors
fn painted(pieces: &[Piece], helpers: &[Helper], colour: Hsla, l: &Look) -> (Vec<Share>, Vec<Hsla>) {
    let shares = shares(pieces, helpers.len());
    let colours = (0..shares.len()).map(|i| i.checked_sub(1).map_or(colour, |i| l.helper(colour, i)));
    let colours = colours.collect();
    (shares, colours)
}

/// The ring with the progress in the middle
fn progress(d: &Download, shares: &[Share], colours: Vec<Hsla>, l: &Look) -> Option<AnyElement> {
    let percent = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .title(19.)
        .child(text::percent(d).unwrap_or_default());
    let ring = ring(shares, d.total?, colours, l.track, 116.);
    Some(
        div()
            .relative()
            .flex_none()
            .child(ring)
            .child(percent)
            .into_any_element(),
    )
}

/// One device in a list
struct Row {
    colour: Option<Hsla>,
    name: String,
    state: String,
    is_dim: bool,
    done: u64,
}

impl Row {
    /// With `loaded` as the bytes of all devices together
    fn view(self, number: usize, loaded: u64, l: &Look) -> Stateful<Div> {
        let percent = format!("{:.0} %", self.done as f64 * 100. / loaded.max(1) as f64);
        let size = match self.done {
            0 => String::new(),
            done => text::list([&percent, &text::size(done)]),
        };
        let about = [self.name.as_str(), &size, &self.state];
        div()
            .id(("device", number))
            .role(Role::ListItem)
            .aria_label(text::list(about))
            .row()
            .items_center()
            .gap(px(10.))
            .min_h(px(44.))
            .child(
                div()
                    .flex_none()
                    .size(px(10.))
                    .rounded_full()
                    .map(|dot| match self.colour {
                        Some(colour) => dot.bg(colour),
                        None => dot.border_1().border_color(l.dim),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .strong()
                            .when(self.is_dim, |n| n.text_color(l.dim))
                            .child(one_line(self.name)),
                    )
                    .when(!self.state.is_empty(), |c| {
                        c.child(div().text_color(l.dim).child(one_line(self.state)))
                    }),
            )
            .child(div().flex_none().text_color(l.dim).child(size))
    }
}

/// What a device that takes part is doing
fn doing(helper: &Helper, speed: u64) -> String {
    match &helper.standing {
        _ if helper.is_gone => t!("Not connected").into(),
        Standing::Bad(why) => t!("Cannot help: {}", text::shown(why)),
        Standing::New => t!("Connecting…").into(),
        Standing::Good if helper.no_gain => {
            text::list([&text::speed(speed), t!("adds no extra speed in this network")])
        }
        Standing::Good if speed > 0 || helper.connections > 0 => text::speed(speed),
        Standing::Good => t!("Not connected").into(),
    }
}

fn named(name: &str) -> String {
    match name.is_empty() {
        true => t!("Unknown device").to_owned(),
        false => text::shown(name),
    }
}

/// The ring and the list of the devices that have loaded something.
pub fn view(d: &Download, pieces: &[Piece], helpers: &[Helper], colour: Hsla, l: &Look) -> AnyElement {
    let (shares, colours) = painted(pieces, helpers, colour, l);
    let loaded = shares.iter().map(|s| s.done).sum();
    let own = own_row(&shares[0], colours[0]).view(0, loaded, l);
    let others = helpers.iter().enumerate().filter(|(_, h)| h.is_shown()).map(|(i, h)| {
        let row = Row {
            colour: Some(colours[i + 1]),
            name: named(&h.name),
            state: doing(h, shares[i + 1].speed),
            is_dim: false,
            done: shares[i + 1].done,
        };
        row.view(i + 1, loaded, l)
    });
    let rows: Vec<AnyElement> = std::iter::once(own)
        .chain(others)
        .map(IntoElement::into_any_element)
        .collect();
    div()
        .row()
        .items_center()
        .gap(px(22.))
        .children(progress(d, &shares, colours, l))
        .child(list_of(rows))
        .into_any_element()
}

fn own_row(share: &Share, colour: Hsla) -> Row {
    Row {
        colour: Some(colour),
        name: t!("This computer").to_owned(),
        state: text::speed(share.speed),
        is_dim: false,
        done: share.done,
    }
}

fn list_of(rows: Vec<AnyElement>) -> Stateful<Div> {
    div()
        .id("devices")
        .role(Role::List)
        .aria_label(t!("Devices"))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .children(rows)
}

/// Invites other devices to a download.
pub struct Crew {
    store: Entity<Store>,
    id: i64,
    is_over: bool,
    found: Cooperation,
    error: Option<String>,
    adapters: Vec<Adapter>,
    address: Option<String>,
    /// The known devices, and those that were invited here
    partners: Vec<Partner>,
    invited: HashSet<i64>,
    /// Whether the code for a new device is shown
    adds: bool,
    button: FocusHandle,
}

impl EventEmitter<Closed> for Crew {}

impl Crew {
    pub fn new(store: Entity<Store>, id: i64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let button = cx.focus_handle();
        window.focus(&button, cx);
        let adapters = store.read(cx).call(Request::Adapters, cx);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            if let Ok(Reply::Adapters(all)) = adapters.await {
                let _ = this.update(cx, |this: &mut Self, _| this.adapters = all);
            }
            loop {
                let asked = this.update(cx, |this: &mut Self, cx| {
                    let store = this.store.read(cx);
                    let can_share = store.state.downloads.get(&id).is_some_and(|d| unshared(d).is_none());
                    let is_open =
                        can_share && store.state.is_running(id) && store.state.settings.remote && !this.is_over;
                    is_open.then(|| store.call(Request::Cooperate { id, on: Some(true) }, cx))
                });
                let answer = match asked {
                    Ok(Some(asked)) => Some(asked.await),
                    Ok(None) => None,
                    Err(_) => return,
                };
                let _ = this.update(cx, |this: &mut Self, cx| {
                    match answer {
                        Some(Ok(Reply::Cooperation(found))) => (this.found, this.error) = (found, None),
                        Some(Err(why)) => this.error = Some(why),
                        _ => {}
                    }
                    this.store.update(cx, |s, cx| s.fetch_pieces_of(id, cx));
                    cx.notify();
                });
                let Ok(known) = this.update(cx, |this: &mut Self, cx| {
                    this.store.read(cx).call(Request::Partners, cx)
                }) else {
                    return;
                };
                if let Ok(Reply::Partners(mut all)) = known.await {
                    all.sort_by_key(|p| p.id);
                    let _ = this.update(cx, |this: &mut Self, cx| {
                        this.partners = all;
                        cx.notify();
                    });
                }
                cx.background_executor().timer(OFTEN).await;
            }
        })
        .detach();
        Crew {
            store,
            id,
            is_over: false,
            found: Cooperation::default(),
            error: None,
            adapters: Vec::new(),
            address: None,
            partners: Vec::new(),
            invited: HashSet::new(),
            adds: false,
            button,
        }
    }

    fn end(&mut self, cx: &mut Context<Self>) {
        self.is_over = true;
        let request = Request::Cooperate {
            id: self.id,
            on: Some(false),
        };
        self.store.update(cx, |s, cx| s.tell(request, cx));
        cx.emit(Closed);
    }

    fn invite(&mut self, partner: i64, cx: &mut Context<Self>) {
        self.invited.insert(partner);
        let partners = vec![partner];
        let request = Request::Invite { id: self.id, partners };
        self.store.update(cx, |s, cx| s.tell(request, cx));
        cx.notify();
    }

    fn forget(&mut self, partner: i64, cx: &mut Context<Self>) {
        let request = Request::ForgetPartner { id: partner };
        self.store.update(cx, |s, cx| s.tell(request, cx));
        self.partners.retain(|p| p.id != partner);
        cx.notify();
    }

    /// Each device once: this computer, the known ones, and those that have loaded something before they were removed
    fn devices(&self, d: &Download, pieces: &[Piece], colour: Hsla, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let helpers = &self.found.helpers;
        let (shares, colours) = painted(pieces, helpers, colour, l);
        let loaded = shares.iter().map(|s| s.done).sum();
        let mut rows = vec![own_row(&shares[0], colours[0]).view(0, loaded, l).into_any_element()];
        for p in &self.partners {
            let id = p.id;
            let at = helpers.iter().position(|h| h.partner == Some(id));
            let share = at.map(|i| &shares[i + 1]);
            let is_helping = p.helps.contains(&self.id);
            let is_invited = self.invited.contains(&id);
            let state = match at.map(|i| &helpers[i]).filter(|_| is_helping) {
                Some(helper) => doing(helper, share.map_or(0, |s| s.speed)),
                None if is_helping => t!("Connecting…").to_owned(),
                None => match (p.online, is_invited) {
                    (true, true) => t!("Invited").to_owned(),
                    (false, true) => t!("Invited. Open QLDM there.").to_owned(),
                    (true, false) => t!("Connected").to_owned(),
                    (false, false) => t!("Not connected").to_owned(),
                },
            };
            let name = named(&p.name);
            let invite = (!is_helping && !is_invited).then(|| {
                Button::new(("invite", id as usize), t!("Invite"))
                    .about(&name)
                    .height(28.)
                    .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.invite(id, cx)))
            });
            let forget = Button::icon_only(("forget-partner", id as usize), "close", t!("Remove"))
                .about(&name)
                .height(26.)
                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.forget(id, cx)));
            let row = Row {
                colour: at
                    .filter(|_| is_helping || share.is_some_and(|s| s.done > 0))
                    .map(|i| colours[i + 1]),
                name,
                state,
                is_dim: !is_helping && !p.online,
                done: share.map_or(0, |s| s.done),
            };
            // The numbers of the helpers are below.
            let row = row.view(1000 + id as usize, loaded, l);
            rows.push(row.children(invite).child(forget).into_any_element());
        }
        let is_known = |h: &Helper| h.partner.is_some_and(|id| self.partners.iter().any(|p| p.id == id));
        for (i, h) in helpers.iter().enumerate().filter(|(_, h)| h.done > 0 && !is_known(h)) {
            let row = Row {
                colour: Some(colours[i + 1]),
                name: named(&h.name),
                state: doing(h, shares[i + 1].speed),
                is_dim: true,
                done: shares[i + 1].done,
            };
            rows.push(row.view(i + 1, loaded, l).into_any_element());
        }
        div()
            .row()
            .items_center()
            .gap(px(22.))
            .children(progress(d, &shares, colours, l))
            .child(list_of(rows).max_h(px(280.)).overflow_y_scroll())
            .into_any_element()
    }

    /// The QR code and the link.
    fn invitation(&self, invitation: &str, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let addresses: Vec<String> = reachable(&self.adapters).into_iter().map(|(_, a)| a).collect();
        let chosen = self.address.clone().or(addresses.first().cloned());
        let Some(address) = chosen else {
            return div()
                .says(t!("This computer is not connected to a local network."))
                .into_any_element();
        };
        let port = self.store.read(cx).state.settings.remote_port;
        let link = format!("qldm://{address}:{port}{invitation}");
        let (copied, to) = (link.clone(), self.store.clone());
        let copy = Button::new("copy-invitation", t!("Copy link")).on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
            to.update(cx, |s, cx| s.say(t!("Link copied."), None, cx));
        });
        let other = (addresses.len() > 1).then(|| {
            let choices = addresses.iter().map(|a| (a.clone().into(), *a == address)).collect();
            let this = cx.entity();
            let chosen = address.clone();
            pick("crew-address", t!("Address"), chosen, choices, cx, move |i, _, cx| {
                this.update(cx, |this, cx| {
                    this.address = addresses.get(i).cloned();
                    cx.notify();
                })
            })
        });
        let how = |title: &'static str, text: &'static str| {
            div()
                .child(div().strong().says(title))
                .child(div().text_color(l.dim).says(text))
        };
        div()
            .row()
            .items_center()
            .gap(px(24.))
            .children(code(&link, 4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(how(t!("Phone or tablet"), t!("Scan the code with the QLDM app.")))
                    .child(how(
                        t!("Computer"),
                        t!("Copy the link, and paste it into QLDM on the other computer."),
                    ))
                    .child(div().row().items_center().gap(px(10.)).child(copy).children(other)),
            )
            .into_any_element()
    }
}

impl Render for Crew {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let d = store.state.downloads.get(&self.id).cloned();
        let pieces = store.state.pieces.get(&self.id).cloned().unwrap_or_default();
        let colour = l.colours[store.state.colour(self.id).unwrap_or(REST)];
        let (is_running, is_on) = (store.state.is_running(self.id), store.state.settings.remote);
        let title = t!("Cooperative download");
        let refused = d.as_ref().and_then(unshared);
        let is_done = d.as_ref().is_some_and(|d| d.state == Doing::Done);
        let body = match (&self.error, &self.found.invitation) {
            _ if is_done => div().says(t!("Download completed")).into_any_element(),
            _ if let Some(why) = refused => div().says(why).into_any_element(),
            _ if !is_running => {
                let resume = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                    let which = Which::Ids(vec![this.id]);
                    this.store.update(cx, |s, cx| s.tell(Request::Resume(which), cx));
                });
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(div().says(t!("The download is not active.")))
                    .child(Button::new("resume", t!("Resume")).key().on_click(resume))
                    .into_any_element()
            }
            _ if !is_on => {
                let on = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                    this.store.update(cx, |s, cx| s.set("remote", true.into(), cx));
                });
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(div().says(t!(
                        "Other devices can only connect if Control from other devices is turned on."
                    )))
                    .child(Button::new("turn-on", t!("Turn on")).key().on_click(on))
                    .into_any_element()
            }
            (Some(why), _) => div().text_color(l.bad).says(text::shown(why)).into_any_element(),
            (None, Some(_)) if !self.adds && !self.partners.is_empty() => {
                let add = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
                    this.adds = true;
                    cx.notify();
                });
                let add = Button::new("add-device", t!("Add new device")).on_click(add);
                div().row().child(add).into_any_element()
            }
            (None, Some(invitation)) => self.invitation(&invitation.clone(), &l, cx),
            (None, None) => div().text_color(l.dim).says(t!("Connecting…")).into_any_element(),
        };
        let name = d.as_ref().map(text::name).unwrap_or_default();
        let is_open = self.found.invitation.is_some() && is_running && is_on && !is_done;
        let devices = d
            .as_ref()
            .filter(|_| is_open)
            .map(|d| self.devices(d, &pieces, colour, &l, cx));
        let waits = is_open && self.partners.is_empty();
        card(title, 600., window, cx)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .on_action(cx.listener(|_, _: &keys::Agree, _, cx| cx.emit(Closed)))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .child(div().title(20.).line_height(px(28.)).child(para(title)))
                    .child(div().mt(px(4.)).strong().child(one_line(text::shown(&name))))
                    .child(
                        div()
                            .text_color(l.dim)
                            .says(t!("Other devices load parts of the file. Only this device saves it.")),
                    ),
            )
            .children(devices)
            .child(body)
            .when(waits, |c| {
                c.child(div().text_color(l.dim).says(t!("No other device has joined yet.")))
            })
            .child(
                div()
                    .row()
                    .items_center()
                    .justify_between()
                    .child(match self.found.invitation.is_some() && is_running {
                        true => Button::new("end-crew", t!("End cooperative download"))
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.end(cx)))
                            .into_any_element(),
                        false => div().into_any_element(),
                    })
                    .child(
                        Button::new("close", t!("Done"))
                            .key()
                            .wide(26.)
                            .focus(&self.button)
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Closed))),
                    ),
            )
    }
}

/// The downloads of other devices with which this computer helps.
pub struct Helping {
    store: Entity<Store>,
    all: Option<Vec<Help>>,
    button: FocusHandle,
}

impl EventEmitter<Closed> for Helping {}

impl Helping {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let button = cx.focus_handle();
        window.focus(&button, cx);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            while let Ok(asked) = this.update(cx, |this: &mut Self, cx| this.store.read(cx).call(Request::Helps, cx)) {
                if let Ok(Reply::Helps(all)) = asked.await {
                    let _ = this.update(cx, |this: &mut Self, cx| {
                        this.all = Some(all);
                        cx.notify();
                    });
                }
                cx.background_executor().timer(OFTEN).await;
            }
        })
        .detach();
        Helping {
            store,
            all: None,
            button,
        }
    }

    fn row(&self, h: &Help, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let id = h.id;
        let name = match h.name.is_empty() {
            true => h.address.clone(),
            false => text::shown(&h.name),
        };
        let is_open = matches!(h.state, HelpState::Connecting | HelpState::Active);
        let (words, colour) = match &h.state {
            HelpState::Connecting => (t!("Connecting…").to_owned(), l.dim),
            HelpState::Active => (t!("{} loaded for {}", text::size(h.done), h.address), l.dim),
            HelpState::Over => (t!("Completed. {} loaded.", text::size(h.done)), l.dim),
            HelpState::Failed(why) => (text::shown(why), l.bad),
        };
        let stop = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.store.update(cx, |s, cx| s.tell(Request::StopHelping { id }, cx));
            this.all.iter_mut().for_each(|all| all.retain(|h| h.id != id));
            cx.notify();
        });
        div()
            .row()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(10.))
            .rounded(l.capsule(10.))
            .bg(l.up2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().strong().child(one_line(name.clone())))
                    .child(div().text_color(colour).says(words)),
            )
            .child(
                Button::new(
                    ("stop-helping", id as usize),
                    if is_open { t!("Stop") } else { t!("Remove") },
                )
                .about(&name)
                .height(30.)
                .on_click(stop),
            )
            .into_any_element()
    }
}

impl Render for Helping {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let title = t!("Help other devices");
        let all = self.all.clone();
        let is_empty = all.as_ref().is_some_and(Vec::is_empty);
        let rows: Vec<AnyElement> = all.iter().flatten().map(|h| self.row(h, &l, cx)).collect();
        card(title, 520., window, cx)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .on_action(cx.listener(|_, _: &keys::Agree, _, cx| cx.emit(Closed)))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .child(div().title(20.).line_height(px(28.)).child(para(title)))
                    .child(div().mt(px(4.)).text_color(l.dim).says(t!(
                        "This computer loads parts of their downloads and passes them on. It saves nothing."
                    ))),
            )
            .when(is_empty, |c| {
                c.child(div().says(t!("This computer is not helping any device.")))
            })
            .children(rows)
            .child(
                div().row().justify_end().child(
                    Button::new("close", t!("Done"))
                        .key()
                        .wide(26.)
                        .focus(&self.button)
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Closed))),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_device_loads() {
        let piece = |start: u64, done, active, helper| Piece {
            start,
            end: start + 100,
            done,
            active,
            speed: if active { 7 } else { 0 },
            server: None,
            waiting: false,
            helper,
        };
        let pieces = [
            piece(0, 100, false, None),
            piece(100, 40, true, Some(1)),
            piece(200, 30, false, Some(1)),
            piece(300, 0, false, None),
        ];
        let share = |done, loading, speed| Share { done, loading, speed };
        let expected = [share(100, 0, 0), share(0, 0, 0), share(70, 60, 7)];
        assert_eq!(shares(&pieces, 0), expected);
        assert_eq!(shares(&pieces, 1).len(), 3);
        assert_eq!(shares(&[], 2).len(), 3);
    }
}
