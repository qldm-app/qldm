//! Adds the extension to the installed browsers.

use qldm_language::t;
use std::time::Duration;

use gpui::{AnyElement, Context, Entity, EventEmitter, FocusHandle, Render, Window, div, prelude::*, px};
use qldm_system::browsers::Browser;

use crate::dialogs::Closed;
use crate::keys;
use crate::kit::{Button, Says, card, check, icon, para};
use crate::look::{Type, look};
use crate::settings::Section;
use crate::side::Side as _;
use crate::store::Store;

pub struct Connect {
    store: Entity<Store>,
    browsers: Vec<Browser>,
    /// The browsers whose store was opened.
    opened: Vec<&'static str>,
    again: bool,
    button: FocusHandle,
}

impl EventEmitter<Closed> for Connect {}

/// Whether browsers are installed and none of them has the extension.
pub fn is_needed(browsers: &[Browser]) -> bool {
    let mut installed = browsers.iter().filter(|b| b.installed).peekable();
    installed.peek().is_some() && installed.all(|b| b.seen.is_none())
}

impl Connect {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let button = cx.focus_handle();
        window.focus(&button, cx);
        // The list changes as soon as the extension in a browser reaches the application.
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            while let Ok(system) = this.update(cx, |this: &mut Self, cx| this.store.read(cx).system.clone()) {
                let found = cx.background_spawn(async move { system.browsers() }).await;
                let _ = this.update(cx, |this: &mut Self, cx| {
                    let found: Vec<_> = found.unwrap_or_default().into_iter().filter(|b| b.installed).collect();
                    if this.browsers != found {
                        this.browsers = found;
                        cx.notify();
                    }
                });
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        Connect {
            again: store.read(cx).prefs.offer_browsers,
            store,
            browsers: Vec::new(),
            opened: Vec::new(),
            button,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let again = self.again;
        if self.store.read(cx).prefs.offer_browsers != again {
            self.store
                .update(cx, |s, cx| s.prefer(|p| p.offer_browsers = again, cx));
        }
        cx.emit(Closed);
    }

    fn row(&self, b: &Browser, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let (name, in_store) = (b.name, b.store.is_some());
        let state = match (b.seen, self.opened.contains(&name)) {
            (Some(_), _) => t!("Connected"),
            (None, true) => t!("Confirm in the browser"),
            (None, false) => t!("Not added yet"),
        };
        let add = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            if !in_store {
                this.store.update(cx, |s, cx| s.go_to(Section::Browsers, cx));
                return this.close(cx);
            }
            this.opened.push(name);
            this.store
                .update(cx, |s, cx| s.let_system(cx, move |s| s.open_browser(name)));
            cx.notify();
        });
        let label = if in_store { t!("Add extension") } else { t!("Set up…") };
        div()
            .id(name)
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
                    .child(div().strong().says(name))
                    .child(div().text_color(l.dim).says(state)),
            )
            .child(match b.seen {
                Some(_) => icon("ok", 20., l.colours[1]).into_any_element(),
                None => Button::new(name, label)
                    .about(name)
                    .height(30.)
                    .on_click(add)
                    .into_any_element(),
            })
            .into_any_element()
    }
}

impl Render for Connect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let me = cx.entity().downgrade();
        let rows: Vec<AnyElement> = self.browsers.clone().iter().map(|b| self.row(b, cx)).collect();
        let is_done = self.browsers.iter().any(|b| b.seen.is_some());
        let never = check("never", t!("Don't show again"), !self.again, cx, move |on, _, cx| {
            let _ = me.update(cx, |w, cx| {
                w.again = !on;
                cx.notify();
            });
        });
        let how = if self.browsers.iter().any(|b| b.store.is_some()) {
            t!("The store of the browser opens. Add the extension there and confirm.")
        } else {
            t!("With the extension, downloads and videos in the browser open in QLDM.")
        };
        let title = t!("Add QLDM to your browser");
        card(title, 480., window, cx)
            .on_action(cx.listener(|w, _: &keys::Escape, _, cx| w.close(cx)))
            .on_action(cx.listener(|w, _: &keys::Agree, _, cx| w.close(cx)))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .child(div().title(20.).line_height(px(28.)).child(para(title)))
                    .child(div().mt(px(4.)).text_color(l.dim).says(how)),
            )
            .child(div().flex().flex_col().gap(px(8.)).children(rows))
            .child(
                div()
                    .row()
                    .items_center()
                    .justify_between()
                    .child(if is_done {
                        div().into_any_element()
                    } else {
                        never.into_any_element()
                    })
                    .child(
                        Button::new("close", if is_done { t!("Done") } else { t!("Later") })
                            .key()
                            .wide(26.)
                            .focus(&self.button)
                            .on_click(cx.listener(|w: &mut Self, _: &gpui::ClickEvent, _, cx| w.close(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needed_until_one_browser_is_connected() {
        let browser = |installed, seen| Browser {
            name: "Chrome",
            page: "",
            installed,
            registered: true,
            seen,
            store: None,
        };
        assert!(!is_needed(&[browser(false, None)]), "no browser");
        assert!(is_needed(&[browser(true, None), browser(false, None)]));
        assert!(!is_needed(&[browser(true, None), browser(true, Some(1))]));
    }
}
