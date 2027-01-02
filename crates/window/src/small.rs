//! Dialogs for selected downloads: speed limit, new link and moving to the trash.

use gpui::{Context, Entity, EventEmitter, FocusHandle, Render, Subscription, Window, div, prelude::*, px};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::{Address, Download, Request, State as Doing};
use qldm_language::{n, t};

use crate::acts::{Act, page_of, sharing};
use crate::dialogs::Closed;
use crate::keys;
use crate::kit::{Button, Says, card, check, chip, field, label, para, trouble};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

pub struct Small {
    store: Entity<Store>,
    act: Act,
    ids: Vec<i64>,
    before: Vec<Download>,
    input: Option<Entity<InputState>>,
    button: FocusHandle,
    trouble: Option<String>,
    sent: bool,
    /// Whether the files of removed downloads are deleted too
    with_files: bool,
    _news: Option<Subscription>,
}

impl EventEmitter<Closed> for Small {}

const MB: u32 = 1 << 20;
pub const LIMITS: [u32; 6] = [0, MB / 2, MB, 2 * MB, 5 * MB, 10 * MB];

fn typed(limit: u32) -> String {
    match limit {
        0 => String::new(),
        l if l < MB => format!("{} KB/s", l / 1024),
        l => format!("{} MB/s", (l as f64 / MB as f64 * 100.0).round() / 100.0),
    }
}

pub fn limit_name(limit: u32) -> String {
    match limit {
        0 => t!("None").into(),
        l => typed(l),
    }
}

fn has_file(state: &crate::state::State, d: &Download) -> bool {
    d.state == Doing::Done && d.file.is_some() && !state.missing.contains(&d.id)
}

/// Where deleted files go
fn to_bin(count: usize) -> String {
    if cfg!(windows) {
        n!(
            count,
            "The file will be moved to the Recycle Bin.",
            "The files will be moved to the Recycle Bin."
        )
    } else {
        n!(
            count,
            "The file will be moved to the trash.",
            "The files will be moved to the trash."
        )
    }
}

fn loss(all: &[&Download], with_files: bool) -> String {
    let (done, rest): (Vec<&Download>, Vec<&Download>) = all.iter().partition(|d| d.state == Doing::Done);
    let mut said = Vec::new();
    let fetched: u64 = rest.iter().map(|d| d.done).sum();
    if fetched > 0 {
        said.push(t!("{} of downloaded data will be deleted.", text::size(fetched)));
    } else if !rest.is_empty() {
        said.push(t!("No data has been downloaded yet.").into());
    }
    match done.len() {
        0 => {}
        count if with_files => said.push(to_bin(count)),
        _ => said.push(t!("Completed files are not deleted.").into()),
    }
    said.join(" ")
}

impl Small {
    pub fn new(store: Entity<Store>, act: Act, ids: Vec<i64>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = ids
            .first()
            .and_then(|id| store.read(cx).state.downloads.get(id))
            .cloned();
        let start = match (act, &first) {
            (Act::Limit, d) => {
                let limit = d.as_ref().map(|d| d.rate_limit);
                let limit = limit.unwrap_or(store.read(cx).state.settings.rate_limit);
                Some((typed(limit), t!("None")))
            }
            (Act::Readdress, d) => {
                let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                let links = text::addresses(&copied);
                let new = links
                    .into_iter()
                    .next()
                    .filter(|l| d.as_ref().is_some_and(|d| d.url != *l));
                Some((new.unwrap_or_default(), "https://"))
            }
            _ => None,
        };
        let input =
            start.map(|(value, hint)| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value)));
        let button = cx.focus_handle();
        let news = input.as_ref().map(|i| {
            i.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
            cx.subscribe(i, |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.go(cx),
                InputEvent::Change => {
                    this.trouble = None;
                    cx.notify();
                }
                _ => {}
            })
        });
        if input.is_none() {
            window.focus(&button, cx);
        }
        let known = &store.read(cx).state.downloads;
        let before = ids.iter().filter_map(|id| known.get(id)).cloned().collect();
        Small {
            store,
            act,
            ids,
            before,
            input,
            button,
            trouble: None,
            sent: false,
            with_files: false,
            _news: news,
        }
    }

    fn typed(&self, cx: &gpui::App) -> String {
        self.input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    fn fail(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.sent = false;
        self.trouble = Some(text.into());
        cx.notify();
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        let id = self.ids.first().copied().unwrap_or_default();
        match self.act {
            Act::Limit => {
                let typed = self.typed(cx);
                let words = ["", "none", t!("none"), "0"];
                let rate = if words.contains(&&*typed.to_lowercase()) {
                    Some(0)
                } else {
                    text::rate(&typed)
                };
                match rate {
                    Some(rate) => self.limit(rate, cx),
                    None => self.fail(t!("Invalid speed. Examples: 2 MB/s, 800 KB/s."), cx),
                }
            }
            Act::Readdress => match text::addresses(&self.typed(cx)).into_iter().next() {
                Some(url) => {
                    let address = Some(Box::new(Address {
                        url,
                        ..Default::default()
                    }));
                    let request = Request::Change {
                        id,
                        priority: None,
                        rate_limit: None,
                        address,
                        place: None,
                    };
                    self.send(request, cx);
                }
                None => self.fail(t!("Invalid address. It must start with https:// or http://."), cx),
            },
            Act::Remove if !self.with_files => {
                let request = Request::Remove {
                    ids: self.ids.clone(),
                    delete_file: false,
                };
                self.send(request, cx);
            }
            _ => self.recycle(cx),
        }
    }

    fn limit(&mut self, rate: u32, cx: &mut Context<Self>) {
        let Some(id) = self.ids.first().copied() else {
            self.store.update(cx, |s, cx| s.set("rate_limit", rate.into(), cx));
            return cx.emit(Closed);
        };
        let request = Request::Change {
            id,
            priority: None,
            rate_limit: Some(rate),
            address: None,
            place: None,
        };
        self.send(request, cx);
    }

    fn send(&mut self, request: Request, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sent, true) {
            return;
        }
        let answer = self.store.read(cx).call(request, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |this: &mut Self, cx| match answer {
                Ok(_) => cx.emit(Closed),
                Err(e) => this.fail(e, cx),
            });
        })
        .detach();
    }

    fn recycle(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sent, true) {
            return;
        }
        let store = self.store.read(cx);
        let files: Vec<_> = self
            .ids
            .iter()
            .filter_map(|id| store.state.downloads.get(id))
            .filter(|d| has_file(&store.state, d))
            .filter_map(|d| Some((d.id, d.file.clone()?)))
            .collect();
        let system = store.system.clone();
        let shared = |id: &&i64| store.state.downloads.get(id).is_some_and(|d| sharing(d).is_some());
        let stops: Vec<_> = self.ids.iter().filter(shared).copied().collect();
        let stops: Vec<_> = stops
            .into_iter()
            .map(|id| store.call(Request::Share { id, on: false }, cx))
            .collect();
        let gone = cx.background_spawn(async move {
            for stop in stops {
                let _ = stop.await;
            }
            let mut gone = Vec::new();
            for (id, file) in files {
                match system.recycle(&file) {
                    Ok(()) => gone.push(id),
                    Err(e) => return (gone, Some(e)),
                }
            }
            (gone, None)
        });
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let (mut gone, trouble) = gone.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.ids.retain(|id| !gone.contains(id));
                if this.act == Act::Remove && trouble.is_none() {
                    gone.append(&mut this.ids);
                }
                if !gone.is_empty() {
                    let request = Request::Remove {
                        ids: gone,
                        delete_file: false,
                    };
                    this.store.update(cx, |s, cx| s.tell(request, cx));
                }
                match trouble {
                    Some(e) => this.fail(e, cx),
                    None => cx.emit(Closed),
                }
            });
        })
        .detach();
    }
}

impl Render for Small {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let store = self.store.read(cx);
        let mut all: Vec<&Download> = self.ids.iter().filter_map(|id| store.state.downloads.get(id)).collect();
        if self.sent || all.is_empty() {
            all = self.before.iter().collect();
        }
        let name = match all[..] {
            [d] => text::shown(&text::name(d)),
            [] => t!("All downloads").into(),
            _ => n!(all.len(), "1 download", "{n} downloads"),
        };
        let page = all.first().and_then(|d| page_of(d)).map(str::to_owned);
        let limit = all.first().map_or(store.state.settings.rate_limit, |d| d.rate_limit);
        let (title, words, yes) = match self.act {
            Act::Limit => (t!("Speed limit").to_owned(), name, t!("Set")),
            Act::Readdress => (
                t!("Update link").to_owned(),
                t!("Enter a new link for {name}. The download resumes if the file is the same."),
                t!("Resume"),
            ),
            Act::Remove => (t!("Remove {name}?"), loss(&all, self.with_files), t!("Remove")),
            _ => (t!("Delete {name}?"), to_bin(all.len()), t!("Delete")),
        };
        let can_delete = self.act == Act::Remove && all.iter().any(|d| has_file(&store.state, d));
        let close = cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.emit(Closed));
        let go = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| this.go(cx));
        let main = Button::new("yes", yes).key().wide(22.).disabled(self.sent).on_click(go);
        let main = if self.input.is_none() {
            main.focus(&self.button)
        } else {
            main
        };
        let name = if self.act == Act::Limit { "MB/s" } else { t!("Link") };
        card(title.clone(), 468., window, cx)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .px(px(24.))
            .py(px(20.))
            .child(div().title(20.).line_height(px(28.)).child(para(title)))
            .child(div().mt(px(4.)).text_color(l.dim).says(words))
            .children(self.input.as_ref().map(|i| {
                div()
                    .pt(px(15.))
                    .child(label(name, cx))
                    .child(field(name, i, window, cx))
            }))
            .when(self.act == Act::Limit, |c| {
                let chips = LIMITS.into_iter().map(|rate| {
                    let set = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| this.limit(rate, cx));
                    chip(("limit", rate as usize), limit_name(rate), rate == limit, cx, set).px(px(9.))
                });
                c.child(div().row().gap(px(6.)).mt(px(8.)).children(chips))
            })
            .when(can_delete, |c| {
                let this = cx.entity();
                let name = t!("Also delete from the disk");
                let set = move |on, _: &mut Window, cx: &mut gpui::App| {
                    this.update(cx, |this, cx| {
                        this.with_files = on;
                        cx.notify();
                    });
                };
                c.child(
                    div()
                        .mt(px(12.))
                        .child(check("with-files", name, self.with_files, cx, set)),
                )
            })
            .children(trouble(self.trouble.as_ref(), cx))
            .child(
                div()
                    .row()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(main)
                    .when_some(page.filter(|_| self.act == Act::Readdress), |r, page| {
                        r.child(
                            Button::new("page", t!("Open source page")).on_click(move |_, _, cx| cx.open_url(&page)),
                        )
                    })
                    .child(div().flex_1())
                    .child(Button::new("no", t!("Cancel")).quiet().on_click(close)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::download;

    #[test]
    fn what_is_lost_is_said() {
        let mut done = download("https://a.org/x.zip");
        (done.state, done.done) = (Doing::Done, 500);
        let mut half = download("https://a.org/y.zip");
        half.done = 3 << 20;
        assert_eq!(loss(&[&half], true), "3.00 MB of downloaded data will be deleted.");
        assert_eq!(loss(&[&done], false), "Completed files are not deleted.");
        assert_eq!(
            loss(&[&done, &half], false),
            "3.00 MB of downloaded data will be deleted. Completed files are not deleted."
        );
        assert_eq!(loss(&[&done], true), to_bin(1));
    }

    #[test]
    fn a_limit_can_be_read_back() {
        for limit in LIMITS {
            assert_eq!(text::rate(&typed(limit)).unwrap_or(0), limit);
        }
    }
}
