//! Dialogs.

use std::rc::Rc;

use gpui::{AnyView, App, AppContext, Entity, EventEmitter, Render, Subscription, Window};

use crate::acts::{Act, Wish};
use crate::connect::Connect;
use crate::crew::{Crew, Helping};
use crate::invited::Invited;
use crate::options::{Options, SignIn};
use crate::plans::Ending;
use crate::question::{Answered, Question};
use crate::several::Several;
use crate::small::Small;
use crate::store::Store;
use crate::video::Video;
use crate::visitor::Visitor;
use crate::welcome::Welcome;

pub type Close = Rc<dyn Fn(&mut Window, &mut App)>;
pub type Watch = Box<dyn FnOnce(&mut Window, &mut App, Close) -> Subscription>;

pub struct Closed;

fn shown<E: 'static, T: Render + EventEmitter<E>>(dialog: Entity<T>) -> (AnyView, Watch) {
    let watched = dialog.clone();
    let watch = move |window: &mut Window, cx: &mut App, close: Close| {
        window.subscribe(&watched, cx, move |_, _: &E, window, cx| {
            let close = close.clone();
            window.defer(cx, move |window, cx| close(window, cx));
        })
    };
    (dialog.into(), Box::new(watch))
}

pub fn open(wish: &Wish, store: Entity<Store>, window: &mut Window, cx: &mut App) -> Option<(AnyView, Watch)> {
    match wish {
        Wish::Ask(Act::Decide | Act::Settle, ids) => {
            let id = *ids.first()?;
            store.read(cx).state.downloads.get(&id)?;
            let question = cx.new(|cx| Question::new(store, id, window, cx).expect("it is on the list"));
            Some(shown::<Answered, _>(question))
        }
        Wish::Ask(Act::SignIn, ids) => {
            let id = *ids.first()?;
            store.read(cx).state.downloads.get(&id)?;
            Some(shown::<Closed, _>(cx.new(|cx| SignIn::new(store, id, window, cx))))
        }
        Wish::Ask(act, ids) => {
            let there = |id: &i64| store.read(cx).state.downloads.contains_key(id);
            if !(ids.iter().any(there) || (*act == Act::Limit && ids.is_empty())) {
                return None;
            }
            Some(shown::<Closed, _>(
                cx.new(|cx| Small::new(store, *act, ids.clone(), window, cx)),
            ))
        }
        Wish::Several(links) => Some(shown::<Closed, _>(
            cx.new(|cx| Several::new(store, links.clone(), window, cx)),
        )),
        Wish::Links(page) => Some(shown::<Closed, _>(
            cx.new(|cx| Several::of_page(store, page.clone(), false, window, cx)),
        )),
        Wish::Images(page) => Some(shown::<Closed, _>(
            cx.new(|cx| Several::of_page(store, page.clone(), true, window, cx)),
        )),
        Wish::Archive(id) => {
            store.read(cx).state.downloads.get(id)?;
            Some(shown::<Closed, _>(
                cx.new(|cx| Several::of_archive(store, *id, window, cx)),
            ))
        }
        Wish::Crew(id) => {
            store.read(cx).state.downloads.get(id)?;
            Some(shown::<Closed, _>(cx.new(|cx| Crew::new(store, *id, window, cx))))
        }
        Wish::Helping => Some(shown::<Closed, _>(cx.new(|cx| Helping::new(store, window, cx)))),
        Wish::Options(link) => Some(shown::<Closed, _>(
            cx.new(|cx| Options::new(store, link.clone(), window, cx)),
        )),
        Wish::Welcome => Some(shown::<Closed, _>(cx.new(|cx| Welcome::new(store, window, cx)))),
        Wish::Ending => Some(shown::<Closed, _>(cx.new(|cx| Ending::new(store, window, cx)))),
        Wish::Invited => Some(shown::<Closed, _>(cx.new(|cx| Invited::new(store, window, cx)))),
        Wish::Visitor => Some(shown::<Closed, _>(cx.new(|cx| Visitor::new(store, window, cx)))),
        Wish::Connect => Some(shown::<Closed, _>(cx.new(|cx| Connect::new(store, window, cx)))),
        Wish::Video(link) => Some(shown::<Closed, _>(
            cx.new(|cx| Video::new(store, link.clone(), window, cx)),
        )),
        Wish::Menu(..) | Wish::Main | Wish::Details(_) => None,
    }
}
