//! Asks whether this computer helps a known device with its download.

use gpui::prelude::*;
use gpui::{ClickEvent, Context, Entity, EventEmitter, FocusHandle, Subscription, Window, div, px};
use qldm_ipc::Request;
use qldm_language::t;

use crate::dialogs::Closed;
use crate::kit::{Button, Says, card, one_line, para};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

pub struct Invited {
    store: Entity<Store>,
    /// The focus is not on a button, because the window can open while the user is typing.
    place: FocusHandle,
    _news: Subscription,
}

impl EventEmitter<Closed> for Invited {}

impl Invited {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |_, store, cx| match store.read(cx).state.invited {
            None => cx.emit(Closed),
            Some(_) => cx.notify(),
        });
        let place = cx.focus_handle();
        window.focus(&place, cx);
        Invited {
            store,
            place,
            _news: news,
        }
    }

    fn answer(&mut self, helps: bool, cx: &mut Context<Self>) {
        if let Some(invited) = self.store.read(cx).state.invited.clone() {
            let request = match helps {
                true => Request::Help {
                    link: invited.link,
                    mobile: false,
                },
                false => Request::Decline { id: invited.id },
            };
            self.store.update(cx, |s, cx| s.tell(request, cx));
        }
        cx.emit(Closed);
    }
}

impl Render for Invited {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let title = t!("Help with a download?");
        let invited = self.store.read(cx).state.invited.clone();
        let (host, name) = invited.map_or_else(Default::default, |i| (text::shown(&i.host), text::shown(&i.name)));
        card(title, 520., window, cx)
            .track_focus(&self.place)
            .on_action(cx.listener(|this: &mut Self, _: &crate::keys::Escape, _, cx| this.answer(false, cx)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child(para(title)))
            .child(div().mt(px(4.)).strong().child(one_line(name)))
            .child(div().mt(px(12.)).says(t!(
                "This device loads parts of a file for {} and passes them on. It saves nothing.",
                host
            )))
            .child(div().mt(px(6.)).text_color(l.dim).says(t!(
                "The parts count towards the data usage of this device. Only help devices that you know."
            )))
            .child(
                div()
                    .row()
                    .justify_end()
                    .gap(px(10.))
                    .mt(px(20.))
                    .child(
                        Button::new("decline", t!("Decline"))
                            .wide(24.)
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.answer(false, cx))),
                    )
                    .child(
                        Button::new("help", t!("Start"))
                            .key()
                            .wide(24.)
                            .on_click(cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.answer(true, cx))),
                    ),
            )
    }
}
