//! Adding several links.

use gpui::{Context, Entity, EventEmitter, FocusHandle, Render, Window, div, prelude::*, px};
use qldm_ipc::{NewDownload, Request};
use qldm_language::{n, t};

use crate::dialogs::Closed;
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, card, check, icon, para, trouble};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text::{self, Kind};

pub struct Several {
    store: Entity<Store>,
    links: Vec<(String, bool, bool)>,
    folder: Entity<FolderField>,
    button: FocusHandle,
    scroll: gpui::ScrollHandle,
    trouble: Option<String>,
    sent: bool,
}

impl EventEmitter<Closed> for Several {}

impl Several {
    pub fn new(store: Entity<Store>, links: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (by_type, usual, folders) = {
            let s = store.read(cx);
            (!s.state.settings.categories.is_empty(), s.usual_folder(), s.folders())
        };
        let folder = cx.new(|cx| FolderField::new(store.clone(), &usual, folders, window, cx));
        folder.update(cx, |f, cx| {
            f.keep();
            if by_type {
                f.leave_open(t!("Category folders"), window, cx);
            }
        });
        let known = |l: &String| {
            let store = store.read(cx);
            store.state.downloads.values().any(|d| d.url == *l) || crate::omni::known(store, l).is_some()
        };
        let links = links
            .into_iter()
            .map(|l| (!known(&l), l))
            .map(|(new, l)| (l, new, !new));
        let links = links.collect();
        let button = cx.focus_handle();
        window.focus(&button, cx);
        Several {
            store,
            links,
            folder,
            button,
            scroll: gpui::ScrollHandle::new(),
            trouble: None,
            sent: false,
        }
    }

    fn count(&self) -> usize {
        self.links.iter().filter(|(_, on, _)| *on).count()
    }

    fn go(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.count() == 0 || std::mem::replace(&mut self.sent, true) {
            return;
        }
        let dir = self.folder.read(cx).dir(cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            loop {
                let next = this.update(cx, |this: &mut Self, _| {
                    let next = this.links.iter().find(|(_, on, _)| *on);
                    next.map(|(l, ..)| l.clone())
                });
                let Ok(Some(url)) = next else { break };
                let new = NewDownload {
                    url: url.clone(),
                    dir: dir.clone(),
                    paused,
                    ..Default::default()
                };
                let answer = store
                    .read_with(cx, |s, cx| s.call(Request::Add(Box::new(new)), cx))
                    .await;
                let failed = this.update(cx, |this, cx| {
                    match answer {
                        Ok(reply) => {
                            this.store.update(cx, |s, cx| s.added(reply, cx));
                            this.links.retain(|(l, ..)| *l != url);
                        }
                        Err(e) => (this.trouble, this.sent) = (Some(e), false),
                    }
                    cx.notify();
                    !this.sent
                });
                if failed.unwrap_or(true) {
                    return;
                }
            }
            let _ = this.update(cx, |_, cx| cx.emit(Closed));
        })
        .detach();
    }
}

impl Render for Several {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let count = self.count();
        let title = n!(self.links.len(), "1 link", "{n} links");
        let me = cx.entity().downgrade();
        let all = check("all", t!("Select all"), count == self.links.len(), cx, {
            let me = me.clone();
            move |on, _, cx| {
                let _ = me.update(cx, |s, cx| {
                    s.links.iter_mut().for_each(|l| l.1 = on);
                    cx.notify();
                });
            }
        });
        let rows = self.links.iter().enumerate().map(|(i, (link, on, known))| {
            let me = me.clone();
            let name = text::name_in(link);
            let set = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                let _ = me.update(cx, |s, cx| {
                    if let Some(l) = s.links.get_mut(i) {
                        l.1 = on;
                    }
                    cx.notify();
                });
            };
            div()
                .row()
                .items_center()
                .gap(px(10.))
                .h(px(32.))
                .child(check(("link", i), text::shown(&name), *on, cx, set).flex_1())
                .child(icon(Kind::of(&name).icon(), 16., l.dim))
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .truncate()
                        .text_color(l.dim)
                        .child(if *known {
                            t!("Already in the list").into()
                        } else {
                            text::host(link)
                        }),
                )
        });
        let rows: Vec<_> = rows.collect();
        let yes = n!(count, "Download 1 file", "Download {n} files");
        let stop = self.sent || count == 0;
        let go = cx.listener(|s: &mut Self, _: &gpui::ClickEvent, _, cx| s.go(false, cx));
        let later = cx.listener(|s: &mut Self, _: &gpui::ClickEvent, _, cx| s.go(true, cx));
        let close = cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.emit(Closed));
        card(title.clone(), 520., window, cx)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .on_action(cx.listener(|s, _: &keys::Agree, _, cx| s.go(false, cx)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child(para(title)))
            .child(
                div()
                    .mt(px(10.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(l.line)
                    .child(all),
            )
            .child(crate::kit::with_bar(
                &self.scroll,
                div()
                    .id("links")
                    .flex()
                    .flex_col()
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pe(px(14.))
                    .py(px(4.))
                    .children(rows),
            ))
            .child(div().pt(px(14.)).child(self.folder.clone()))
            .children(trouble(self.trouble.as_ref(), cx))
            .child(
                div()
                    .row()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(
                        Button::new("yes", yes)
                            .key()
                            .wide(22.)
                            .focus(&self.button)
                            .disabled(stop)
                            .on_click(go),
                    )
                    .child(
                        Button::new("later", t!("Download later"))
                            .disabled(stop)
                            .on_click(later),
                    )
                    .child(div().flex_1())
                    .child(Button::new("no", t!("Cancel")).quiet().on_click(close)),
            )
    }
}
