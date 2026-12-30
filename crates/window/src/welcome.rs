//! First-run setup.

use gpui::{Context, Entity, EventEmitter, FocusHandle, Render, Window, canvas, div, prelude::*, px};
use qldm_ipc::Ask;
use qldm_language::t;

use crate::acts::Wish;
use crate::dialogs::Closed;
use crate::flow::Flow;
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, Says, card, check};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

pub struct Welcome {
    store: Entity<Store>,
    folder: Entity<FolderField>,
    ask: bool,
    autostart: bool,
    vpn: bool,
    flow: Flow,
    button: FocusHandle,
}

impl EventEmitter<Closed> for Welcome {}

impl Welcome {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let usual = store.read(cx).usual_folder();
        let folder = cx.new(|cx| FolderField::new(store.clone(), &usual, Vec::new(), window, cx));
        folder.update(cx, |f, _| f.keep());
        let button = cx.focus_handle();
        window.focus(&button, cx);
        let mut flow = Flow::default();
        for i in 0..=120 {
            let at = i as f64 * 0.5;
            let one = |id: i64, from: f64, speed: f64| {
                let wave = 1.0 + 0.25 * (at * 0.21 + id as f64 * 2.0).sin();
                let grown = ((at - from) / 9.0).clamp(0.0, 1.0);
                (id, id as usize - 1, (speed * wave * grown) as u64)
            };
            flow.measure(at, &[one(1, 0.0, 9e6), one(2, 14.0, 6e6), one(3, 30.0, 4e6)]);
        }
        let vpn = store.read(cx).state.settings.torrent_vpn;
        Welcome {
            store,
            folder,
            ask: true,
            autostart: true,
            vpn,
            flow,
            button,
        }
    }

    fn done(&mut self, connect: bool, cx: &mut Context<Self>) {
        let dir = self.folder.read(cx).dir(cx);
        let (ask, autostart, vpn) = (self.ask, self.autostart, self.vpn);
        self.store.update(cx, |s, cx| {
            if let Some(dir) = dir.filter(|d| *d != s.usual_folder()) {
                s.set("download_dir", serde_json::to_value(dir).unwrap_or_default(), cx);
            }
            let wanted = if ask { Ask::Always } else { Ask::Never };
            if (s.state.settings.ask != Ask::Never) != ask {
                s.set("ask", serde_json::to_value(wanted).unwrap_or_default(), cx);
            }
            if s.state.settings.torrent_vpn != vpn {
                s.set("torrent_vpn", vpn.into(), cx);
            }
            s.let_system(cx, move |system| {
                if system.autostart() == autostart {
                    return Ok(());
                }
                system.set_autostart(autostart)
            });
            s.prefer(|p| p.welcomed = true, cx);
        });
        cx.emit(Closed);
        if connect {
            self.store.update(cx, |_, cx| cx.emit(Wish::Connect));
        }
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let shapes = self.flow.shapes(60.0, 0);
        let line = l.clone();
        let (me, him) = (cx.entity().downgrade(), cx.entity().downgrade());
        let ask = check(
            "ask",
            t!("Confirm each browser download"),
            self.ask,
            cx,
            move |on, _, cx| {
                let _ = me.update(cx, |w, cx| {
                    w.ask = on;
                    cx.notify();
                });
            },
        );
        let label = text::by_system(
            t!("Start with Windows and resume downloads"),
            t!("Start at login and resume downloads"),
        );
        let start = check("autostart", label, self.autostart, cx, move |on, _, cx| {
            let _ = him.update(cx, |w, cx| {
                w.autostart = on;
                cx.notify();
            });
        });
        let this = cx.entity().downgrade();
        let vpn = check(
            "vpn",
            t!("Download torrents only while a VPN is connected"),
            self.vpn,
            cx,
            move |on, _, cx| {
                let _ = this.update(cx, |w, cx| {
                    w.vpn = on;
                    cx.notify();
                });
            },
        );
        let go = cx.listener(|w: &mut Self, _: &gpui::ClickEvent, _, cx| w.done(false, cx));
        let connect = cx.listener(|w: &mut Self, _: &gpui::ClickEvent, _, cx| w.done(true, cx));
        card(t!("Welcome to QaisLaib Download Manager"), 560., window, cx)
            .on_action(cx.listener(|w, _: &keys::Escape, _, cx| w.done(false, cx)))
            .on_action(cx.listener(|w, _: &keys::Agree, _, cx| w.done(false, cx)))
            .child(
                div().h(px(116.)).child(
                    canvas(
                        |_, _, _| (),
                        move |area, (), window, _| crate::current::paint(&shapes, None, area, &line, window),
                    )
                    .size_full(),
                ),
            )
            .child(
                div()
                    .px(px(28.))
                    .pt(px(14.))
                    .pb(px(24.))
                    .child(
                        div()
                            .title(22.)
                            .line_height(px(30.))
                            .child(t!("Welcome to QaisLaib Download Manager")),
                    )
                    .child(
                        div()
                            .mt(px(6.))
                            .text_color(l.dim)
                            .says(t!("Paste a link to start a download, or connect your browser.")),
                    )
                    .child(div().pt(px(18.)).child(self.folder.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .column_start()
                            .gap(px(8.))
                            .mt(px(16.))
                            .child(ask)
                            .child(start)
                            .child(vpn)
                            .child(
                                div()
                                    .ps(px(27.))
                                    .text_color(l.dim)
                                    .says(t!("Torrents show your IP address to other peers. A VPN hides it. You can change this in the settings.")),
                            ),
                    )
                    .child(
                        div()
                            .row()
                            .gap(px(8.))
                            .mt(px(22.))
                            .child(
                                Button::new("yes", t!("Start"))
                                    .key()
                                    .wide(30.)
                                    .focus(&self.button)
                                    .on_click(go),
                            )
                            .child(Button::new("connect", t!("Connect a browser…")).on_click(connect)),
                    ),
            )
    }
}
