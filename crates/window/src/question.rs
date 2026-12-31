//! Download confirmation.

use gpui::{
    Context, Entity, EventEmitter, Focusable, Render, SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::torrent::Link;
use qldm_ipc::{Decision, Destination, Download, Exception, Reply, Request, State as Doing};
use qldm_language::{n, t};

use crate::acts::{Act, Wish};
use crate::files::Files;
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, Says, card, check, field, label, para, pick, tile, trouble};
use crate::look::{Type, look};
use crate::settings::Section;
use crate::side::Side as _;
use crate::state::REST;
use crate::store::{Began, Measured, Store};
use crate::text::{self, Kind};

pub struct Answered;

impl EventEmitter<Answered> for Question {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    KindAndSite,
    Site,
    KindAnywhere,
}

pub struct Question {
    store: Entity<Store>,
    id: i64,
    asks: bool,
    name: Entity<InputState>,
    folder: Entity<FolderField>,
    own_name: String,
    same: Option<i64>,
    always: bool,
    scope: Scope,
    for_all: bool,
    files: Option<Entity<Files>>,
    looked: bool,
    trouble: Option<String>,
    sent: bool,
    _news: [Subscription; 3],
}

fn scope_name(scope: Scope, extension: &str, site: &str) -> String {
    let files = match extension {
        "" => t!("files").to_owned(),
        e => t!("{e} files"),
    };
    match scope {
        Scope::KindAndSite => t!("{files} from {site}"),
        Scope::Site => t!("all files from {site}"),
        Scope::KindAnywhere => t!("{files} from any site"),
    }
}

impl Question {
    pub fn new(store: Entity<Store>, id: i64, window: &mut Window, cx: &mut Context<Self>) -> Option<Self> {
        let d = store.read(cx).state.downloads.get(&id)?.clone();
        let own_name = if d.file.is_some() || d.to.is_some() || d.title.is_some() {
            text::name(&d)
        } else {
            String::new()
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Automatic"))
                .default_value(own_name.clone())
        });
        let dir = d.to.as_ref().and_then(|t| t.dir.clone()).unwrap_or(d.dir.clone());
        let folder = cx.new(|cx| FolderField::new(store.clone(), &dir, Vec::new(), window, cx));
        if !d.asks {
            folder.update(cx, |f, _| f.keep());
        }
        let enter =
            |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let InputEvent::PressEnter { .. } = event {
                    this.answer(Decision::Download, cx);
                }
            };
        let path = folder.read(cx).input.clone();
        let news = [
            cx.observe_in(&store, window, |this: &mut Self, _, window, cx| this.follow(window, cx)),
            cx.subscribe_in(&name, window, enter),
            cx.subscribe_in(&path, window, enter),
        ];
        cx.subscribe(&store, |_, _, _: &Measured, cx| cx.notify()).detach();
        let mut this = Question {
            store: store.clone(),
            id,
            asks: d.asks,
            name,
            folder,
            own_name,
            same: None,
            always: false,
            scope: Scope::KindAndSite,
            for_all: false,
            files: None,
            looked: false,
            trouble: None,
            sent: false,
            _news: news,
        };
        this.look_inside(cx);
        this.focus_name(window, cx);
        let found = store.read(cx).call(Request::Suggest { id }, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Reply::Suggestions(found)) = found.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.same = found.same;
                this.folder.update(cx, |f, cx| f.offer(found.folders, window, cx));
                cx.notify();
            });
        })
        .detach();
        Some(this)
    }

    fn look_inside(&mut self, cx: &mut Context<Self>) {
        let known = |d: &Download| d.torrent.as_ref().is_some_and(|t| t.known);
        if !self.asks || self.looked || !self.download(cx).is_some_and(known) {
            return;
        }
        self.looked = true;
        let found = self.store.read(cx).call(Request::Contents { id: self.id }, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let found = found.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                match found {
                    Ok(Reply::Contents(c)) if c.files.len() > 1 => {
                        let files = cx.new(|_| Files::new(c.files, true));
                        cx.observe(&files, |_, _, cx| cx.notify()).detach();
                        this.files = Some(files);
                    }
                    Ok(_) => {}
                    Err(e) => this.trouble = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn focus_name(&self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.download(cx).is_some_and(|d| Kind::of_download(d) == Kind::Folder);
        let length = match folder {
            true => self.own_name.len(),
            false => text::stem_len(&self.own_name),
        };
        self.name.update(cx, |i, cx| {
            i.focus(window, cx);
            i.set_selected_range(0..length, cx);
        });
    }

    fn download<'a>(&self, cx: &'a gpui::App) -> Option<&'a Download> {
        self.store.read(cx).state.downloads.get(&self.id)
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.download(cx) else {
            if !self.sent {
                cx.emit(Answered);
            }
            return;
        };
        if self.asks && !d.asks && !self.sent {
            return cx.emit(Answered);
        }
        self.look_inside(cx);
        let Some(d) = self.download(cx) else { return };
        let now = if d.file.is_some() || d.title.is_some() {
            text::name(d)
        } else {
            String::new()
        };
        if now != self.own_name && *self.name.read(cx).value() == self.own_name {
            self.own_name = now.clone();
            self.name.update(cx, |i, cx| i.set_value(now, window, cx));
            if self.name.read(cx).focus_handle(cx).is_focused(window) {
                self.focus_name(window, cx);
            }
        }
        cx.notify();
    }

    fn others(&self, cx: &gpui::App) -> Vec<i64> {
        let all = self.store.read(cx).state.downloads.values();
        all.filter(|d| self.asks && d.asks && d.id != self.id)
            .map(|d| d.id)
            .collect()
    }

    fn place(&self, cx: &gpui::App) -> Destination {
        let typed = self.name.read(cx).value().trim().to_owned();
        Destination {
            dir: self.folder.read(cx).dir(cx),
            name: (!typed.is_empty() && typed != self.own_name).then_some(typed),
        }
    }

    fn nothing_wanted(&self, cx: &gpui::App) -> bool {
        let files = self.files.as_ref().map(|f| f.read(cx));
        files.is_some_and(|f| f.wanted().next().is_none())
    }

    pub fn answer(&mut self, answer: Decision, cx: &mut Context<Self>) {
        if answer != Decision::Cancel && self.nothing_wanted(cx) {
            return;
        }
        if std::mem::replace(&mut self.sent, true) {
            return;
        }
        let (id, place) = (self.id, self.place(cx));
        let request = if self.asks {
            Request::Decide {
                id,
                answer,
                always: self.always && self.scope == Scope::KindAndSite && answer == Decision::Download,
                place: if answer == Decision::Cancel {
                    Destination::default()
                } else {
                    place.clone()
                },
                files: self.files.as_ref().and_then(|f| f.read(cx).choice()),
            }
        } else if answer == Decision::Cancel {
            return cx.emit(Answered);
        } else {
            Request::Change {
                id,
                priority: None,
                rate_limit: None,
                address: None,
                place: Some(Box::new(place.clone())),
            }
        };
        let others = if self.for_all { self.others(cx) } else { Vec::new() };
        let dir = place.dir.clone().filter(|_| answer != Decision::Cancel);
        let rule = self.rule(place.dir, cx).filter(|_| answer == Decision::Download);
        let name = self.download(cx).map(text::name).unwrap_or_default();
        let sent = self.store.read(cx).call(request, cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            if let Err(e) = sent.await {
                let _ = this.update(cx, |this: &mut Self, cx| {
                    this.sent = false;
                    this.trouble = Some(e);
                    cx.notify();
                });
                return;
            }
            for id in others {
                let request = Request::Decide {
                    id,
                    answer,
                    place: Destination {
                        dir: dir.clone(),
                        name: None,
                    },
                    always: false,
                    files: None,
                };
                let sent = store.update(cx, |s, cx| s.call(request, cx));
                let result = sent.await;
                store.update(cx, |s, cx| match result {
                    Ok(_) => {
                        s.settled(id);
                        if answer == Decision::Download {
                            cx.emit(Began(id));
                        }
                    }
                    Err(e) => s.say(e, None, cx),
                });
            }
            let _ = this.update(cx, |this: &mut Self, cx| this.answered(answer, rule, &name, cx));
        })
        .detach();
        cx.notify();
    }

    fn answered(&mut self, answer: Decision, rule: Option<Exception>, name: &str, cx: &mut Context<Self>) {
        let (id, asks) = (self.id, self.asks);
        self.store.update(cx, |store, cx| {
            store.settled(id);
            if let Some(rule) = rule {
                let mut all = store.state.settings.ask_except.clone();
                all.push(rule);
                store.set("ask_except", serde_json::to_value(all).unwrap_or_default(), cx);
            }
            match answer {
                Decision::Cancel if asks => {
                    let undo = Some((t!("Undo"), Request::Undo { id }));
                    store.say(t!("{} canceled.", text::shown(name)), undo, cx);
                }
                Decision::Download if asks => {
                    store.choose(id, cx);
                    cx.emit(Began(id));
                }
                _ => {}
            }
        });
        cx.emit(Answered);
    }

    fn rule(&self, dir: Option<std::path::PathBuf>, cx: &gpui::App) -> Option<Exception> {
        if !self.always || self.scope == Scope::KindAndSite || !self.asks {
            return None;
        }
        let d = self.download(cx)?;
        let extension = Some(text::extension(&text::name(d))).filter(|e| !e.is_empty());
        Some(match self.scope {
            Scope::Site => Exception {
                site: Some(text::host(d.page.as_deref().unwrap_or(&d.url))),
                extension: None,
                dir,
            },
            _ => Exception {
                site: None,
                extension,
                dir,
            },
        })
    }

    fn meanwhile(&self, d: &Download, cx: &gpui::App) -> String {
        if !self.asks {
            return match d.state {
                Doing::Done => t!("The file is moved when you save.").into(),
                _ => t!("The download continues in the background.").into(),
            };
        }
        if let (Some(t), None) = (&d.torrent, &d.error) {
            let others = match self.store.read(cx).state.settings.torrent_vpn {
                true => t!("Only with VPN"),
                false => t!("Your IP address is visible to other peers."),
            };
            return match t.known {
                _ if t.waits_for == Some(Link::Vpn) => t!("The file list is fetched when a VPN is connected.").into(),
                true => t!("Not started. {others}"),
                false => t!("Fetching the file list. {others}"),
            };
        }
        let settings = &self.store.read(cx).state.settings;
        if d.error.is_some() {
            return text::trouble(d).0;
        }
        if d.done == 0 {
            return match settings.fetch_while_asking {
                0 => t!("The download starts after you confirm.").into(),
                _ => t!("Downloading in the background.").into(),
            };
        }
        if d.total.is_some_and(|t| d.done >= t) {
            return t!("Downloaded in the background. Deleted if you cancel.").into();
        }
        t!(
            "{} downloaded in the background. Deleted if you cancel.",
            text::size(d.done)
        )
    }

    fn always_row(&self, d: &Download, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let (extension, site) = (
            text::extension(&text::name(d)),
            text::host(d.page.as_deref().unwrap_or(&d.url)),
        );
        let mut scopes = vec![Scope::KindAndSite, Scope::Site];
        if !extension.is_empty() {
            scopes.push(Scope::KindAnywhere);
        }
        let names = scopes.iter().map(|s| {
            let name: SharedString = scope_name(*s, &extension, &site).into();
            (name, *s == self.scope)
        });
        let (me, him) = (cx.entity().downgrade(), cx.entity().downgrade());
        let tick = check(
            "always",
            t!("Don't ask again for"),
            self.always,
            cx,
            move |on, _, cx| {
                let _ = me.update(cx, |q, cx| {
                    q.always = on;
                    cx.notify();
                });
            },
        );
        let choices = names.collect();
        let choose = move |i: usize, _: &mut Window, cx: &mut gpui::App| {
            let _ = him.update(cx, |q, cx| {
                (q.scope, q.always) = (scopes[i], true);
                cx.notify();
            });
        };
        div()
            .row()
            .items_center()
            .gap(px(8.))
            .mt(px(16.))
            .text_color(l.dim)
            .child(tick.flex_none())
            .child(pick(
                "scope",
                t!("Don't ask again for"),
                scope_name(self.scope, &extension, &site),
                choices,
                cx,
                choose,
            ))
    }

    fn known(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let id = self.same?;
        let d = self.store.read(cx).state.downloads.get(&id)?;
        let l = look(cx).clone();
        let day = text::when(d.finished_at.unwrap_or(d.added_at), text::now());
        let store = self.store.clone();
        Some(
            div()
                .row()
                .items_center()
                .gap(px(10.))
                .mt(px(14.))
                .ps(px(13.))
                .pe(px(7.))
                .py(px(6.))
                .rounded(px(10.))
                .bg(l.tint(l.warn, 0.13))
                .child(div().flex_1().says(t!("Already downloaded: {}.", day)))
                .child(
                    Button::new("open-same", t!("Open file"))
                        .height(30.)
                        .on_click(move |_, _, cx| store.update(cx, |s, cx| s.act(Act::Open, vec![id], cx))),
                ),
        )
    }
}

impl Render for Question {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let torrent = self.download(cx).is_some_and(|d| d.torrent.is_some());
        let title = if self.asks && torrent {
            t!("Download torrent")
        } else if self.asks {
            t!("Download file")
        } else {
            t!("Rename or move")
        };
        let Some(d) = self.download(cx).cloned() else {
            return card(title, 520., window, cx);
        };
        let store = self.store.read(cx);
        let colour = l.colours[store.state.colour(self.id).unwrap_or(REST)];
        let mut shapes = store.flow.shapes(store.clock(), 0);
        shapes.retain(|s| s.id == self.id);
        shapes.iter_mut().for_each(|s| s.alone(0.3));
        let name = text::name(&d);
        let kind = Kind::of_download(&d);
        let size = match self.files.as_ref().map(|f| f.read(cx).size()).or(d.total) {
            Some(t) if d.about => t!("about {}", text::size(t)),
            Some(t) => text::size(t),
            None => t!("unknown size").into(),
        };
        let about = match &d.torrent {
            Some(t) if !t.known => {
                let wait = text::torrent_wait(&d);
                wait.unwrap_or(t!("Searching for peers…")).into()
            }
            Some(_) => text::list([&kind.one(&name), &size]),
            None => text::list([&kind.one(&name), &size, &t!("from {}", text::source(&d))]),
        };
        let line = l.clone();
        let decide = |answer| cx.listener(move |q: &mut Self, _: &gpui::ClickEvent, _, cx| q.answer(answer, cx));
        let contents = cx.listener(|q: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let id = q.id;
            q.store.update(cx, |_, cx| cx.emit(crate::acts::Wish::Archive(id)));
        });
        let (yes, later, no) = (
            decide(Decision::Download),
            decide(Decision::Later),
            decide(Decision::Cancel),
        );
        let first = self.asks && !store.prefs.told_about_asking;
        let to_settings = cx.listener(|q: &mut Self, _: &gpui::ClickEvent, _, cx| {
            q.store.update(cx, |s, cx| {
                s.prefer(|p| p.told_about_asking = true, cx);
                s.go_to(Section::Asking, cx);
                cx.emit(Wish::Main);
            });
        });
        let nothing = self.nothing_wanted(cx);
        let (meanwhile, others) = (self.meanwhile(&d, cx), self.others(cx));
        card(title, 520., window, cx)
            .on_action(cx.listener(|q, _: &keys::Escape, _, cx| q.answer(Decision::Cancel, cx)))
            .on_action(cx.listener(|q, _: &keys::Agree, _, cx| q.answer(Decision::Download, cx)))
            .child(if self.asks && !torrent {
                div().h(px(54.)).child(
                    canvas(
                        |_, _, _| (),
                        move |area, (), window, _| crate::current::paint(&shapes, None, area, &line, window),
                    )
                    .size_full(),
                )
            } else {
                div().h(px(18.))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(24.))
                    .pt(px(6.))
                    .pb(px(20.))
                    .child(
                        div()
                            .row()
                            .items_center()
                            .gap(px(14.))
                            .child(tile(kind.icon(), colour, 52., cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .read_as(format!("{name}: {about}"))
                                    .child(div().title(20.).line_height(px(28.)).child(para(title)))
                                    .child(div().truncate().text_color(l.dim).child(about)),
                            ),
                    )
                    .children(self.known(cx))
                    .child(label(t!("Name"), cx).pt(px(15.)))
                    .child(field(t!("Name"), &self.name, window, cx))
                    .child(div().pt(px(15.)).child(self.folder.clone()))
                    .children(self.files.clone().map(|f| div().pt(px(15.)).child(f)))
                    .when(self.asks && !torrent, |c| c.child(self.always_row(&d, cx)))
                    .children((!others.is_empty()).then(|| {
                        let name = n!(
                            others.len(),
                            "Apply to 1 more pending download",
                            "Apply to {n} more pending downloads"
                        );
                        let me = cx.entity().downgrade();
                        let tick = check("for-all", name, self.for_all, cx, move |on, _, cx| {
                            let _ = me.update(cx, |q, cx| {
                                q.for_all = on;
                                cx.notify();
                            });
                        });
                        div().row().mt(px(12.)).text_color(l.dim).child(tick)
                    }))
                    .children(trouble(self.trouble.as_ref(), cx))
                    .child(
                        div()
                            .row()
                            .gap(px(8.))
                            .mt(px(18.))
                            .child(
                                Button::new("yes", if self.asks { t!("Download") } else { t!("Save") })
                                    .key()
                                    .wide(26.)
                                    .disabled(self.sent || nothing)
                                    .on_click(yes),
                            )
                            .when(self.asks, |r| {
                                r.child(
                                    Button::new("later", t!("Download later"))
                                        .disabled(self.sent || nothing)
                                        .on_click(later),
                                )
                            })
                            .child(div().flex_1())
                            .when(crate::acts::has_contents(&d), |r| {
                                r.child(Button::new("contents", t!("Contents…")).quiet().on_click(contents))
                            })
                            .child(Button::new("no", t!("Cancel")).quiet().on_click(no)),
                    ),
            )
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(10.))
                    .map(|d| match crate::desk::is_main(window, cx) {
                        true => d.rounded_b(look(cx).round(14.)),
                        false if cfg!(unix) => d.rounded_b(px(11.)),
                        false => d,
                    })
                    .bg(l.bg)
                    .text_color(l.dim)
                    .child(div().flex_1().min_w_0().says(meanwhile))
                    .when(first, |r| {
                        r.child(
                            Button::new("when", t!("Settings…"))
                                .quiet()
                                .height(24.)
                                .on_click(to_settings),
                        )
                    }),
            )
    }
}
