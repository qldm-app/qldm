//! Options and sign-in for adding a download.

use gpui::{Context, Div, Entity, EventEmitter, FocusHandle, Render, Subscription, Window, div, prelude::*, px};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::{Address, NewDownload, Request};

use crate::combo::{combo, count};
use crate::dialogs::Closed;
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, Says, card, field, label, trouble};
use crate::look::{Type, look};
use crate::small::limit_name;
use crate::store::Store;
use crate::text;

const CONNECTIONS: [u32; 7] = [0, 1, 2, 4, 8, 16, 32];
const MB: u32 = 1 << 20;
const LIMITS: [u32; 6] = [0, MB / 2, MB, 2 * MB, 5 * MB, 10 * MB];

struct Login {
    user: Entity<InputState>,
    password: Entity<InputState>,
}

impl Login {
    fn new(window: &mut Window, cx: &mut gpui::App) -> Login {
        Login {
            user: cx.new(|cx| InputState::new(window, cx)),
            password: cx.new(|cx| InputState::new(window, cx).masked(true)),
        }
    }

    fn header(&self, cx: &gpui::App) -> Option<String> {
        let (user, password) = (self.user.read(cx).value(), self.password.read(cx).value());
        (!user.is_empty() || !password.is_empty()).then(|| text::basic(&user, &password))
    }

    fn row(&self, window: &Window, cx: &gpui::App) -> Div {
        let part = |name: &'static str, input| {
            div()
                .flex_1()
                .min_w_0()
                .child(label(name, cx))
                .child(field(name, input, window, cx))
        };
        div()
            .flex()
            .gap(px(12.))
            .pt(px(15.))
            .child(part("User name", &self.user))
            .child(part("Password", &self.password))
    }
}

pub struct Options {
    store: Entity<Store>,
    link: Entity<InputState>,
    name: Entity<InputState>,
    folder: Entity<FolderField>,
    login: Login,
    sum: Entity<InputState>,
    connections: u32,
    limit: u32,
    trouble: Option<String>,
    sent: bool,
    _news: Vec<Subscription>,
}

impl EventEmitter<Closed> for Options {}

impl Options {
    pub fn new(store: Entity<Store>, link: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (by_type, usual, folders) = {
            let s = store.read(cx);
            (!s.state.settings.categories.is_empty(), s.usual_folder(), s.folders())
        };
        let folder = cx.new(|cx| FolderField::new(store.clone(), &usual, folders, window, cx));
        folder.update(cx, |f, cx| {
            f.keep();
            if by_type {
                f.leave_open("Category folder", window, cx);
            }
        });
        let mut input = |hint: &'static str, value: String| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value))
        };
        let (named, link) = (!link.is_empty(), input("https://", link));
        let (name, sum) = (input("Automatic", String::new()), input("Optional", String::new()));
        let login = Login::new(window, cx);
        let first = if named { &name } else { &link };
        first.update(cx, |i, cx| i.focus(window, cx));
        let path = folder.read(cx).input.clone();
        let fields = [&link, &name, &path, &login.user, &login.password, &sum];
        let news = fields.map(|i| {
            cx.subscribe(i, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.go(false, cx),
                InputEvent::Change if this.trouble.take().is_some() => cx.notify(),
                _ => {}
            })
        });
        Options {
            store,
            link,
            name,
            folder,
            login,
            sum,
            connections: 0,
            limit: 0,
            trouble: None,
            sent: false,
            _news: news.into(),
        }
    }

    fn fail(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        (self.trouble, self.sent) = (Some(text.into()), false);
        cx.notify();
    }

    fn go(&mut self, paused: bool, cx: &mut Context<Self>) {
        let typed = |i: &Entity<InputState>, cx: &gpui::App| {
            Some(i.read(cx).value().trim().to_owned()).filter(|t| !t.is_empty())
        };
        let Some(url) = text::addresses(&typed(&self.link, cx).unwrap_or_default())
            .into_iter()
            .next()
        else {
            return self.fail("Invalid address. It must start with https:// or http://.", cx);
        };
        let sum = typed(&self.sum, cx).map(|s| s.to_lowercase());
        if sum
            .as_ref()
            .is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return self.fail("A SHA-256 checksum must have 64 hexadecimal characters.", cx);
        }
        let new = NewDownload {
            url,
            dir: self.folder.read(cx).dir(cx),
            name: typed(&self.name, cx),
            authorization: self.login.header(cx),
            sha256: sum,
            connections: self.connections,
            rate_limit: self.limit,
            paused,
            ..Default::default()
        };
        if std::mem::replace(&mut self.sent, true) {
            return;
        }
        let answer = self.store.read(cx).call(Request::Add(Box::new(new)), cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |this: &mut Self, cx| match answer {
                Ok(reply) => {
                    this.store.update(cx, |s, cx| s.added(reply, cx));
                    cx.emit(Closed);
                }
                Err(e) => this.fail(e, cx),
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Options {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let usual = self.store.read(cx).state.settings.connections;
        let name = move |n: u32| match n {
            0 if usual == 0 => "Automatic".into(),
            0 => format!("Default ({usual})"),
            n => n.to_string(),
        };
        let (me, him) = (cx.entity().downgrade(), cx.entity().downgrade());
        let connections = combo(
            "connections",
            "Connections",
            (self.connections, &CONNECTIONS),
            name,
            count(0..=32, "Automatic"),
            move |v, cx| {
                let _ = me.update(cx, |o, cx| {
                    o.connections = v;
                    cx.notify();
                });
            },
        );
        let limit = combo(
            "limit",
            "Speed limit",
            (self.limit, &LIMITS),
            limit_name,
            crate::combo::speed,
            move |v, cx| {
                let _ = him.update(cx, |o, cx| {
                    o.limit = v;
                    cx.notify();
                });
            },
        );
        let choice = |name: &'static str, pick| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_color(l.dim)
                .child(name)
                .child(pick)
        };
        let go = cx.listener(|o: &mut Self, _: &gpui::ClickEvent, _, cx| o.go(false, cx));
        let later = cx.listener(|o: &mut Self, _: &gpui::ClickEvent, _, cx| o.go(true, cx));
        let close = cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.emit(Closed));
        let line = |name: &'static str, input, top: f32| {
            div()
                .pt(px(top))
                .child(label(name, cx))
                .child(field(name, input, window, cx))
        };
        card("New download", 540., window, cx)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child("New download"))
            .child(line("Link", &self.link, 10.))
            .child(line("Name", &self.name, 15.))
            .child(div().pt(px(15.)).child(self.folder.clone()))
            .child(self.login.row(window, cx))
            .child(line("Checksum (SHA-256)", &self.sum, 15.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(20.))
                    .pt(px(16.))
                    .child(choice("Connections", connections))
                    .child(choice("Speed limit", limit)),
            )
            .children(trouble(self.trouble.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(
                        Button::new("yes", "Download")
                            .key()
                            .wide(26.)
                            .disabled(self.sent)
                            .on_click(go),
                    )
                    .child(
                        Button::new("later", "Download later")
                            .disabled(self.sent)
                            .on_click(later),
                    )
                    .child(div().flex_1())
                    .child(Button::new("no", "Cancel").quiet().on_click(close)),
            )
    }
}

pub struct SignIn {
    store: Entity<Store>,
    id: i64,
    login: Login,
    focus: FocusHandle,
    trouble: Option<String>,
    sent: bool,
    _news: [Subscription; 2],
}

impl EventEmitter<Closed> for SignIn {}

impl SignIn {
    pub fn new(store: Entity<Store>, id: i64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let login = Login::new(window, cx);
        login.user.update(cx, |i, cx| i.focus(window, cx));
        let news = [&login.user, &login.password].map(|i| {
            cx.subscribe(i, |this: &mut Self, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.go(cx);
                }
            })
        });
        SignIn {
            store,
            id,
            login,
            focus: cx.focus_handle(),
            trouble: None,
            sent: false,
            _news: news,
        }
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        let url = self.store.read(cx).state.downloads.get(&self.id).map(|d| d.url.clone());
        let (Some(url), Some(header)) = (url, self.login.header(cx)) else {
            self.trouble = Some("Enter a user name and password.".into());
            return cx.notify();
        };
        if std::mem::replace(&mut self.sent, true) {
            return;
        }
        let request = Request::Change {
            id: self.id,
            priority: None,
            rate_limit: None,
            address: Some(Box::new(Address {
                url,
                authorization: Some(header),
                ..Default::default()
            })),
            place: None,
        };
        let answer = self.store.read(cx).call(request, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |this: &mut Self, cx| match answer {
                Ok(_) => cx.emit(Closed),
                Err(e) => {
                    (this.trouble, this.sent) = (Some(e), false);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for SignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let d = self.store.read(cx).state.downloads.get(&self.id);
        let site = d.map(|d| text::host(&d.url)).unwrap_or_default();
        let plain = d.is_some_and(|d| d.url.starts_with("http://"));
        let mut words = "Stored encrypted and deleted when the download completes.".to_owned();
        if plain {
            words += " Warning: this site does not use HTTPS, so the password is sent unencrypted.";
        }
        let title = format!("Sign in to {site}");
        let go = cx.listener(|s: &mut Self, _: &gpui::ClickEvent, _, cx| s.go(cx));
        let close = cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.emit(Closed));
        card(title.clone(), 468., window, cx)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).truncate().child(title))
            .child(self.login.row(window, cx))
            .child(div().mt(px(12.)).text_color(l.dim).says(words))
            .children(trouble(self.trouble.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(
                        Button::new("yes", "Sign in")
                            .key()
                            .wide(22.)
                            .disabled(self.sent)
                            .on_click(go),
                    )
                    .child(div().flex_1())
                    .child(Button::new("no", "Cancel").quiet().on_click(close)),
            )
    }
}
