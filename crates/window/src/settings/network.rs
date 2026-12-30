//! Speed, connections, proxies and the rules for sites.

use qldm_ipc::plan::{MAIN, ProxyUse, Site};

use super::*;
use crate::plans::queues;
use crate::table::name_of_queue;

/// The proxy that is being edited
pub struct ProxyForm {
    /// `None` for the SOCKS5 proxy of torrents
    kind: Option<ProxyUse>,
    address: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
}

/// The rule that is being edited
pub struct SiteForm {
    /// The position in the settings, or the end for a new rule
    at: usize,
    rule: Site,
    site: Entity<InputState>,
    user_agent: Entity<InputState>,
}

/// The host in what the user typed, such as `example.org` for `https://www.example.org/files`.
fn site_in(typed: &str) -> Option<String> {
    let typed = typed.trim().to_lowercase();
    let rest = typed.split_once("://").map_or(&*typed, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let host = host.trim_start_matches("*.").trim_start_matches("www.");
    let is_site = !host.is_empty() && !host.contains(|c: char| c.is_whitespace() || c == '@');
    is_site.then(|| host.to_owned())
}

fn or(zero: &'static str) -> impl Fn(u32) -> String + Copy {
    move |n| if n == 0 { zero.to_owned() } else { n.to_string() }
}

const CONNECTIONS: [u32; 7] = [0, 1, 2, 4, 8, 16, 32];

impl SettingsPage {
    pub(super) fn network(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.store.read(cx).state.settings.clone();
        const M: u32 = MB as u32;
        let mut all = vec![
            self.number(
                "rate_limit",
                t!("Speed limit"),
                t!("Applies to all downloads combined."),
                (s.rate_limit, &[0, M / 2, M, 2 * M, 5 * M, 10 * M, 25 * M]),
                (limit_name, combo::speed),
                cx,
            ),
            self.number(
                "connections",
                t!("Connections per download"),
                t!("Automatic adjusts the number while downloading."),
                (s.connections, &CONNECTIONS),
                (or(t!("Automatic")), count(0..=32, t!("Automatic"))),
                cx,
            ),
            self.number(
                "connections_per_host",
                t!("Connections per server"),
                t!("Applies to all downloads combined. Some servers reject too many connections."),
                (s.connections_per_host, &[0, 4, 8, 16, 32, 64]),
                (or(t!("No limit")), count(0..=256, t!("No limit"))),
                cx,
            ),
            self.number(
                "retries",
                t!("Retries after a connection error"),
                t!("The delay increases with each retry."),
                (s.retries, &[0, 1, 3, 5, 10, 50]),
                (or(t!("None")), count(0..=1000, t!("None"))),
                cx,
            ),
            group(t!("Proxy"), cx),
        ];
        all.extend(self.main_proxy(&s, window, cx));
        all.push(group(t!("Sites"), cx));
        all.push(words(
            t!("Use other settings for downloads from a site and its subdomains."),
            cx,
        ));
        all.extend(self.sites(&s, window, cx));
        all
    }

    fn main_proxy(&self, s: &qldm_ipc::Settings, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let form = self.proxy.as_ref().filter(|f| f.kind.is_some());
        let shown = form.and_then(|f| f.kind).unwrap_or(s.proxy);
        let uses = [ProxyUse::System, ProxyUse::None, ProxyUse::Http, ProxyUse::Socks];
        let names = [
            t!("System settings"),
            t!("No proxy"),
            t!("HTTP proxy"),
            t!("SOCKS5 proxy"),
        ];
        let index = uses.iter().position(|u| *u == shown).unwrap_or(0);
        let choices = names
            .iter()
            .enumerate()
            .map(|(i, n)| ((*n).into(), i == index))
            .collect();
        let this = cx.entity();
        let kinds = pick(
            "proxy-use",
            t!("Proxy"),
            names[index],
            choices,
            cx,
            move |i, window, cx| {
                this.update(cx, |this, cx| match uses[i] {
                    kind @ (ProxyUse::Http | ProxyUse::Socks) => this.edit_proxy(Some(kind), window, cx),
                    kind => {
                        this.proxy = None;
                        this.change("proxy", json!(kind), cx);
                        cx.notify();
                    }
                })
            },
        );
        let is_own = matches!(s.proxy, ProxyUse::Http | ProxyUse::Socks);
        let edit = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| {
            let kind = this.store.read(cx).state.settings.proxy;
            this.edit_proxy(Some(kind), window, cx)
        });
        let edit = Button::new("proxy-edit", t!("Change…")).height(30.).on_click(edit);
        let control = div().row().items_center().gap(px(8.));
        let control = control.when(is_own && form.is_none(), |d| d.child(edit)).child(kinds);
        let about = t!("For files and videos. Torrents have their own proxy setting.");
        let says = match is_own && form.is_none() {
            true => format!("{} · {about}", text::shown(&s.proxy_address)),
            false => about.into(),
        };
        let mut all = vec![line(t!("Proxy"), says, control, cx)];
        if let Some(form) = form {
            all.extend(self.proxy_form(form, is_own, window, cx));
        }
        all
    }

    pub(super) fn torrent_proxy(&self, now: Option<&str>, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let title = t!("SOCKS5 proxy");
        let about = t!("Torrents connect only through this proxy.");
        let Some(form) = self.proxy.as_ref().filter(|f| f.kind.is_none()) else {
            let edit =
                cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| this.edit_proxy(None, window, cx));
            let says = now.map_or(about.into(), |p| t!("{} is used for all torrents.", text::shown(p)));
            let label = match now {
                Some(_) => t!("Change…"),
                None => t!("Set up…"),
            };
            let button = Button::new("proxy", label).height(30.).on_click(edit);
            return vec![line(title, says, button, cx)];
        };
        let says = t!("DHT, UDP trackers and incoming connections are turned off while a proxy is used.");
        let mut all = vec![line(title, format!("{about} {says}"), div(), cx)];
        all.extend(self.proxy_form(form, now.is_some(), window, cx));
        all
    }

    fn proxy_form(&self, form: &ProxyForm, is_set: bool, window: &Window, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let save = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let Some(form) = &this.proxy else { return };
            let typed = [&form.address, &form.user, &form.password].map(|f| f.read(cx).value().to_string());
            let [address, user, password] = typed;
            let address = address.trim();
            let address = address.split_once("://").map_or(address, |(_, rest)| rest);
            let address = address.trim_end_matches('/');
            let is_none = address.is_empty() && form.kind.is_none();
            if !is_none && !is_host_and_port(address) {
                let why = t!("Enter the proxy as host and port, such as 127.0.0.1:1080.");
                this.store.update(cx, |s, cx| s.say(why, None, cx));
                return;
            }
            this.save_proxy(form.kind, address, user.trim(), &password, cx);
            this.proxy = None;
            cx.notify();
        });
        let cancel = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.proxy = None;
            cx.notify();
        });
        let remove = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let Some(form) = this.proxy.take() else { return };
            this.save_proxy(form.kind.map(|_| ProxyUse::System), "", "", "", cx);
            cx.notify();
        });
        let row = || div().row().gap(px(10.)).max_w(px(WIDE)).px(px(16.)).pb(px(12.));
        let fields = row()
            .child(field(t!("Proxy address"), &form.address, window, cx).flex_1().min_w_0())
            .child(field(t!("User name"), &form.user, window, cx).w(px(180.)).flex_none())
            .child(
                field(t!("Password"), &form.password, window, cx)
                    .w(px(180.))
                    .flex_none(),
            );
        let buttons = row()
            .child(Button::new("save-proxy", t!("Save")).key().on_click(save))
            .child(Button::new("cancel-proxy", t!("Cancel")).on_click(cancel))
            .when(is_set, |d| {
                d.child(Button::new("remove-proxy", t!("Remove")).quiet().on_click(remove))
            });
        [fields.into_any_element(), buttons.into_any_element()]
    }

    fn save_proxy(&self, kind: Option<ProxyUse>, address: &str, user: &str, password: &str, cx: &mut Context<Self>) {
        let changes = match kind {
            Some(kind) => vec![
                ("proxy", json!(kind)),
                ("proxy_address", json!(address)),
                ("proxy_user", json!(user)),
                ("proxy_password", json!(password)),
            ],
            None => vec![
                ("torrent_proxy", json!(Some(address).filter(|a| !a.is_empty()))),
                ("torrent_proxy_user", json!(user)),
                ("torrent_proxy_password", json!(password)),
            ],
        };
        let changes = changes.into_iter().map(|(name, value)| (name.into(), value));
        self.store.update(cx, |s, cx| s.set_all(changes.collect(), cx));
    }

    fn edit_proxy(&mut self, kind: Option<ProxyUse>, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.store.read(cx).state.settings.clone();
        let (address, user, password) = match kind {
            Some(_) => (s.proxy_address, s.proxy_user, s.proxy_password),
            None => (
                s.torrent_proxy.unwrap_or_default(),
                s.torrent_proxy_user,
                s.torrent_proxy_password,
            ),
        };
        let mut input = |value: String, example: &'static str, is_secret: bool| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(is_secret)
                    .placeholder(example)
                    .default_value(value)
            })
        };
        let form = ProxyForm {
            kind,
            address: input(address, t!("Host and port, e.g. 127.0.0.1:1080"), false),
            user: input(user, t!("User name"), false),
            password: input(password, t!("Password"), true),
        };
        form.address.update(cx, |i, cx| i.focus(window, cx));
        self.proxy = Some(form);
        cx.notify();
    }

    fn sites(&self, s: &qldm_ipc::Settings, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut all = Vec::new();
        for (i, rule) in s.sites.iter().enumerate() {
            match self.site.as_ref().filter(|f| f.at == i) {
                Some(form) => all.push(self.site_form(form, window, cx)),
                None => all.push(self.site_row(i, rule, s, cx)),
            }
        }
        if let Some(form) = self.site.as_ref().filter(|f| f.at >= s.sites.len()) {
            all.push(self.site_form(form, window, cx));
        } else {
            let end = s.sites.len();
            let add = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                this.edit_site(end, Site::default(), window, cx)
            });
            let add = Button::new("add-site", t!("Add site"))
                .icon("add")
                .quiet()
                .on_click(add);
            all.push(div().pt(px(6.)).row().child(add).into_any_element());
        }
        all
    }

    fn site_row(&self, i: usize, rule: &Site, s: &qldm_ipc::Settings, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let facts = [
            rule.dir.as_ref().map(|d| crate::folder::short_name(d).to_string()),
            rule.queue.map(|q| name_of_queue(q, s)),
            (rule.connections > 0).then(|| n!(rule.connections, "1 connection", "{n} connections")),
            (rule.rate_limit > 0).then(|| t!("up to {}", limit_name(rule.rate_limit))),
            rule.user_agent.as_ref().map(|_| t!("Own user agent").to_owned()),
        ];
        let facts: Vec<String> = facts.into_iter().flatten().collect();
        let facts = match facts.is_empty() {
            true => t!("No changes").to_owned(),
            false => facts.join(" · "),
        };
        let copy = rule.clone();
        let edit = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
            this.edit_site(i, copy.clone(), window, cx)
        });
        let remove = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let mut all = this.store.read(cx).state.settings.sites.clone();
            if i < all.len() {
                all.remove(i);
                this.site = None;
                this.change("sites", json!(all), cx);
            }
        });
        div()
            .row()
            .items_center()
            .gap(px(12.))
            .max_w(px(WIDE))
            .px(px(16.))
            .py(px(7.))
            .border_t_1()
            .border_color(l.line)
            .child(
                div()
                    .w(px(200.))
                    .flex_none()
                    .truncate()
                    .strong()
                    .child(text::shown(&rule.site)),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(l.dim).child(facts))
            .child(
                Button::icon_only(("site-edit", i), "edit", t!("Edit site"))
                    .height(30.)
                    .on_click(edit),
            )
            .child(
                Button::icon_only(("site-remove", i), "close", t!("Remove site"))
                    .height(30.)
                    .on_click(remove),
            )
            .into_any_element()
    }

    fn edit_site(&mut self, at: usize, rule: Site, window: &mut Window, cx: &mut Context<Self>) {
        let mut input = |value: &str, example: &'static str| {
            let value = value.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(value))
        };
        let form = SiteForm {
            at,
            site: input(&rule.site, "example.org"),
            user_agent: input(rule.user_agent.as_deref().unwrap_or_default(), t!("Automatic")),
            rule,
        };
        form.site.update(cx, |i, cx| i.focus(window, cx));
        self.site = Some(form);
        cx.notify();
    }

    fn site_form(&self, form: &SiteForm, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let save = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let Some(form) = &this.site else { return };
            let Some(site) = site_in(&form.site.read(cx).value()) else {
                let why = t!("Enter a site, such as example.org.");
                this.store.update(cx, |s, cx| s.say(why, None, cx));
                return;
            };
            let user_agent = form.user_agent.read(cx).value().trim().to_owned();
            let rule = Site {
                site,
                user_agent: Some(user_agent).filter(|u| !u.is_empty()),
                ..form.rule.clone()
            };
            let (at, mut all) = (form.at, this.store.read(cx).state.settings.sites.clone());
            match all.get_mut(at) {
                Some(old) => *old = rule,
                None => all.push(rule),
            }
            this.site = None;
            this.change("sites", json!(all), cx);
            cx.notify();
        });
        let cancel = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.site = None;
            cx.notify();
        });
        let folder = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.folder(cx, |this, dir, cx| {
                if let Some(form) = &mut this.site {
                    form.rule.dir = Some(dir);
                }
                cx.notify();
            });
        });
        let usual = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            if let Some(form) = &mut this.site {
                form.rule.dir = None;
            }
            cx.notify();
        });
        let store = self.store.read(cx);
        let settings = &store.state.settings;
        let ids: Vec<Option<u32>> = [None]
            .into_iter()
            .chain(
                queues(store)
                    .iter()
                    .map(|q| Some(q.id).filter(|id| *id != MAIN))
                    .filter(Option::is_some),
            )
            .collect();
        let named = |id: Option<u32>| name_of_queue(id.unwrap_or(MAIN), settings);
        let queue = form.rule.queue.filter(|id| *id != MAIN);
        let choices = ids.iter().map(|id| (named(*id).into(), *id == queue)).collect();
        let this = cx.entity();
        let queue = pick("site-queue", t!("Queue"), named(queue), choices, cx, move |i, _, cx| {
            this.update(cx, |this, cx| {
                if let Some(form) = &mut this.site {
                    form.rule.queue = ids[i];
                }
                cx.notify();
            })
        });
        let change = |change: fn(&mut Site, u32)| {
            let this = cx.entity();
            move |value: u32, cx: &mut App| {
                this.update(cx, |this, cx| {
                    if let Some(form) = &mut this.site {
                        change(&mut form.rule, value);
                    }
                    cx.notify();
                })
            }
        };
        let connections = combo(
            "site-connections",
            t!("Connections per download"),
            (form.rule.connections, &CONNECTIONS),
            or(t!("Automatic")),
            count(0..=32, t!("Automatic")),
            change(|rule, n| rule.connections = n),
        );
        let limit = combo(
            "site-limit",
            t!("Speed limit"),
            (form.rule.rate_limit, &crate::small::LIMITS),
            limit_name,
            combo::speed,
            change(|rule, n| rule.rate_limit = n),
        );
        let part = |name: &'static str, control: AnyElement| {
            div()
                .row()
                .items_center()
                .gap(px(12.))
                .child(div().w(px(200.)).flex_none().text_color(l.dim).child(name))
                .child(div().flex_1().min_w_0().row().gap(px(8.)).child(control))
        };
        let dir = match &form.rule.dir {
            Some(dir) => crate::folder::short_name(dir),
            None => t!("Same as other downloads").into(),
        };
        let dir = div()
            .row()
            .gap(px(8.))
            .child(
                Button::new("site-dir", dir)
                    .icon("folder")
                    .plain_text()
                    .height(30.)
                    .on_click(folder),
            )
            .when(form.rule.dir.is_some(), |d| {
                let usual = Button::icon_only("site-no-dir", "close", t!("Same as other downloads")).on_click(usual);
                d.child(usual.height(30.))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .max_w(px(WIDE))
            .px(px(16.))
            .py(px(14.))
            .border_t_1()
            .border_color(l.line)
            .child(part(
                t!("Site"),
                field(t!("Site"), &form.site, window, cx).w_full().into_any_element(),
            ))
            .child(part(t!("Folder"), dir.into_any_element()))
            .child(part(t!("Queue"), queue))
            .child(part(t!("Connections per download"), connections))
            .child(part(t!("Speed limit per download"), limit))
            .child(part(
                t!("User agent"),
                field(t!("User agent"), &form.user_agent, window, cx)
                    .w_full()
                    .into_any_element(),
            ))
            .child(
                div()
                    .row()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(Button::new("save-site", t!("Save")).key().on_click(save))
                    .child(Button::new("cancel-site", t!("Cancel")).on_click(cancel)),
            )
            .into_any_element()
    }
}

#[test]
fn sites_as_typed() {
    let typed = [
        "example.org",
        " https://www.Example.org/a?b ",
        "*.example.org",
        "example.org:8080",
    ];
    for text in typed {
        assert_eq!(site_in(text).as_deref(), Some("example.org"), "{text}");
    }
    for text in ["", "https://", "two words", "me@example.org"] {
        assert_eq!(site_in(text), None, "{text}");
    }
}
