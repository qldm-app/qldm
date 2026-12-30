//! Small window that stays in front of others. It shows the speed and takes links.

use std::time::Duration;

use gpui::{Context, Entity, Role, Subscription, WeakEntity, Window, div, prelude::*, px};
use qldm_ipc::State as Doing;
use qldm_language::{n, t};

use crate::acts::Wish;
use crate::desk::Desk;
use crate::kit::{self, Button, Says, one_line};
use crate::look::{self, Type, look};
use crate::places::{self, Pane, Where};
use crate::side::Side as _;
use crate::store::{Measured, Store};
use crate::strip::bar;
use crate::text;

pub const SIZE: (f32, f32) = (212., 56.);

pub struct Mini {
    store: Entity<Store>,
    desk: WeakEntity<Desk>,
    over: bool,
    _news: [Subscription; 2],
}

impl Mini {
    pub fn new(store: Entity<Store>, desk: WeakEntity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let news = [
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&store, |_, _, _: &Measured, cx| cx.notify()),
        ];
        let pane = Pane::of(window);
        let at = store.read(cx).prefs.mini_at;
        places::soon(cx, move |cx| {
            let place = at.map_or(Where::Corner, |(x, y)| Where::At(x, y));
            pane.present(place, SIZE, false, cx);
        });
        cx.spawn(async move |mini, cx| {
            let mut hidden = false;
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let looked = mini.update(cx, |mini, cx| mini.keep_place(pane, cx));
                if looked.is_err() {
                    return;
                }
                let hide = qldm_system::places::is_screen_taken();
                if hide != hidden {
                    pane.set_visible(!hide);
                    hidden = hide;
                }
            }
        })
        .detach();
        #[cfg(windows)]
        crate::frame::take_drops(window, cx, Mini::dropped);
        Mini {
            store,
            desk,
            over: false,
            _news: news,
        }
    }

    /// Remembers where the window was moved to.
    fn keep_place(&self, pane: Pane, cx: &mut Context<Self>) {
        let at = pane.corner();
        if at.is_some() && self.store.read(cx).prefs.mini_at != at {
            self.store.update(cx, |s, cx| s.prefer(|p| p.mini_at = at, cx));
        }
    }

    #[cfg(windows)]
    fn dropped(&mut self, dropped: places::Drop, _: &mut Window, cx: &mut Context<Self>) {
        use places::Drop;
        let desk = self.desk.clone();
        let links = match dropped {
            Drop::Over(over) => return self.over = over,
            Drop::Text(text) => text::addresses(&text),
            Drop::Torrents(files) => files.iter().map(|f| f.display().to_string()).collect(),
        };
        self.over = false;
        if !links.is_empty() {
            cx.defer(move |cx| drop(desk.update(cx, |desk, cx| desk.take(links, cx))));
        }
    }

    /// Only files can be dropped on Linux, no links from browsers.
    #[cfg(unix)]
    fn receive_files(&mut self, files: &gpui::ExternalPaths, _: &mut Window, cx: &mut Context<Self>) {
        let is_torrent = |f: &&std::path::PathBuf| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent"));
        let torrents = files.paths().iter().filter(is_torrent);
        let torrents: Vec<_> = torrents.map(|f| f.display().to_string()).collect();
        let desk = self.desk.clone();
        if !torrents.is_empty() {
            cx.defer(move |cx| drop(desk.update(cx, |desk, cx| desk.take(torrents, cx))));
        }
    }
}

impl Render for Mini {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let state = &self.store.read(cx).state;
        let running = state.downloads.values().filter(|d| d.state == Doing::Running).count();
        let part = state.progress().filter(|_| running > 0);
        let (title, more) = if self.over {
            (t!("Drop links here").to_owned(), String::new())
        } else if running > 0 {
            let count = n!(running, "1 active", "{n} active");
            let more = match part {
                Some(percent) => text::list([count.as_str(), &format!("{percent} %")]),
                None => count,
            };
            (text::speed(state.speed()), more)
        } else {
            let hint = if cfg!(windows) { t!("Drop links here") } else { "" };
            (t!("No downloads").to_owned(), hint.to_owned())
        };
        let (open, close) = (self.store.clone(), self.store.clone());
        let open = Button::icon_only("open", "download", t!("Open QLDM"))
            .on_click(move |_, _, cx| open.update(cx, |_, cx| cx.emit(Wish::Main)));
        let close = Button::icon_only("close", "close", t!("Close the mini window"))
            .quiet()
            .on_click(move |_, _, cx| close.update(cx, |s, cx| s.prefer(|p| p.mini = false, cx)));
        let words = kit::drags(div().id("surface"))
            .flex()
            .flex_col()
            .justify_center()
            .h_full()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .read_as(text::list([title.as_str(), more.as_str()]))
                    .child(div().strong().child(one_line(title)))
                    .when(!more.is_empty(), |d| {
                        d.child(div().text_size(px(12.)).text_color(l.dim).child(one_line(more)))
                    }),
            );
        let progress = part.map(|percent| bar(percent as f32 / 100., false, (l.key, l.track, l.ink), 3.));
        let mini = div().id("mini");
        #[cfg(unix)]
        let mini = mini.on_drop(cx.listener(Mini::receive_files));
        mini.role(Role::Dialog)
            .aria_label(t!("Mini window"))
            .size_full()
            .children(look::ground(window, cx))
            .child(look::fitted(div().absolute().inset_0().bg(l.pane), window, cx))
            .text_color(l.ink)
            .body()
            .when(self.over, |d| d.border(px(2.)).border_color(l.key))
            .child(
                div()
                    .relative()
                    .size_full()
                    .row()
                    .items_center()
                    .gap(px(9.))
                    .ps(px(9.))
                    .pe(px(5.))
                    .child(open)
                    .child(words)
                    .child(close),
            )
            .children(progress.map(|p| div().absolute().bottom(px(3.)).left(px(12.)).right(px(12.)).child(p)))
    }
}
