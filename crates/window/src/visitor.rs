//! The PIN for a device that wants to control this computer.

use gpui::prelude::*;
use gpui::{ClickEvent, Context, Entity, FocusHandle, SharedString, Subscription, Window, div, px};
use qldm_ipc::Request;
use qldm_language::t;

use crate::dialogs::Closed;
use crate::kit::{Button, Says, card, para};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

pub struct Visitor {
    store: Entity<Store>,
    /// The focus is not on a button, because the window can open while the user is typing.
    place: FocusHandle,
    _news: Subscription,
}

impl gpui::EventEmitter<Closed> for Visitor {}

/// `482913` becomes `482 913`.
fn spaced(pin: &str) -> String {
    let (first, rest) = pin.split_at_checked(3).unwrap_or((pin, ""));
    format!("{first} {rest}")
}

impl Visitor {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, store, cx| match store.read(cx).state.visitor {
            None => cx.emit(Closed),
            Some(_) => cx.notify(),
        });
        let place = cx.focus_handle();
        window.focus(&place, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            loop {
                let second = std::time::Duration::from_secs(1);
                cx.background_executor().timer(second).await;
                let shown = this.update(cx, |this: &mut Self, cx| match this.left(cx) {
                    0 => cx.emit(Closed),
                    _ => cx.notify(),
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        Visitor {
            store,
            place,
            _news: news,
        }
    }

    /// The seconds until the PIN ends
    fn left(&self, cx: &gpui::App) -> i64 {
        let visitor = self.store.read(cx).state.visitor.as_ref();
        visitor.map_or(0, |v| (v.until - text::now()).max(0))
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.store.read(cx).state.visitor.as_ref().map(|v| v.id) {
            self.store.update(cx, |s, cx| s.tell(Request::Reject { id }, cx));
        }
        cx.emit(Closed);
    }
}

impl Render for Visitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let title = t!("A device wants to connect");
        let left = text::clock(self.left(cx) as f64);
        let visitor = self.store.read(cx).state.visitor.clone();
        let (name, address, pin) = visitor.map_or_else(Default::default, |v| (v.name, v.address, v.pin));
        let name = match name.is_empty() {
            true => t!("Unknown device").to_owned(),
            false => text::shown(&name),
        };
        card(title, 520., window, cx)
            .track_focus(&self.place)
            .on_action(cx.listener(|_, _: &crate::keys::Escape, _, cx| cx.emit(Closed)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child(para(title)))
            .child(div().mt(px(4.)).text_color(l.dim).says(format!("{name} ({address})")))
            .child(div().mt(px(16.)).says(t!("Enter this PIN on the device:")))
            .child(
                div()
                    .mt(px(4.))
                    .title(44.)
                    .line_height(px(54.))
                    .read_as(t!("PIN: {pin}"))
                    .child(SharedString::from(spaced(&pin))),
            )
            .child(div().text_color(l.dim).says(t!("Valid for {left}")))
            .child(div().mt(px(14.)).says(t!(
                "If this is not your device, reject the request and do not tell anyone the PIN."
            )))
            .child(
                div().row().mt(px(20.)).child(
                    Button::new("reject", t!("Reject"))
                        .wide(24.)
                        .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.reject(cx))),
                ),
            )
    }
}
