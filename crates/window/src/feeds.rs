//! The page *Feeds*.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement, Render, Role, ScrollHandle, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::input::InputState;
use qldm_ipc::feed::{Contents, Feed, Item};
use qldm_ipc::plan::MAIN;
use qldm_ipc::{Reply, Request};
use qldm_language::{n, t};
use serde_json::json;

use crate::kit::{self, Button, Says, field, icon, one_line, para, pick, switch};
use crate::look::{Type, look};
use crate::plans::{page, plate, queues};
use crate::side::Side as _;
use crate::store::{Page, Store};
use crate::table::name_of_queue;
use crate::text;

const SHOWN: usize = 100;

struct Form {
    feed: Feed,
    url: Entity<InputState>,
    name: Entity<InputState>,
    words: Entity<InputState>,
}

pub struct Feeds {
    store: Entity<Store>,
    scroll: ScrollHandle,
    contents: HashMap<u32, Contents>,
    reading: HashSet<u32>,
    /// The feed whose items are shown
    open: Option<u32>,
    form: Option<Form>,
    visible: bool,
    _news: Subscription,
}

impl Feeds {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |this: &mut Self, store, cx| {
            let visible = store.read(cx).page == Page::Feeds;
            if visible {
                this.read_all(!this.visible, cx);
                cx.notify();
            }
            this.visible = visible;
        });
        let mut this = Feeds {
            visible: store.read(cx).page == Page::Feeds,
            store,
            scroll: ScrollHandle::new(),
            contents: HashMap::new(),
            reading: HashSet::new(),
            open: None,
            form: None,
            _news: news,
        };
        if this.visible {
            this.read_all(true, cx);
        }
        this
    }

    /// Asks for the contents that are missing, or for all.
    fn read_all(&mut self, all: bool, cx: &mut Context<Self>) {
        let feeds = self.store.read(cx).state.settings.feeds.clone();
        for feed in feeds {
            if (all || !self.contents.contains_key(&feed.id)) && !self.reading.contains(&feed.id) {
                self.read(feed.id, false, cx);
            }
        }
    }

    fn read(&mut self, id: u32, again: bool, cx: &mut Context<Self>) {
        self.reading.insert(id);
        let found = self.store.read(cx).call(Request::Feed { id, again }, cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.reading.remove(&id);
                let contents = match found {
                    Ok(Reply::Feed(contents)) => *contents,
                    Ok(_) => return,
                    Err(e) => Contents {
                        error: Some(e),
                        ..Default::default()
                    },
                };
                this.contents.insert(id, contents);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save(&mut self, change: impl FnOnce(&mut Vec<Feed>), cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            let mut all = s.state.settings.feeds.clone();
            change(&mut all);
            s.set("feeds", json!(all), cx);
        });
    }

    fn take(&mut self, id: u32, url: String, cx: &mut Context<Self>) {
        let urls = vec![url];
        let done = self.store.read(cx).call(Request::TakeItems { id, urls }, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                if let Err(e) = done {
                    this.store.update(cx, |s, cx| s.say(e, None, cx));
                }
                this.read(id, false, cx);
            });
        })
        .detach();
    }

    fn edit(&mut self, feed: Feed, window: &mut Window, cx: &mut Context<Self>) {
        let mut input = |value: &str, example: &'static str| {
            let value = value.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(value))
        };
        let form = Form {
            url: input(&feed.url, "https://example.org/feed.xml"),
            name: input(&feed.name, t!("Title of the feed")),
            words: input(&feed.words, t!("All items")),
            feed,
        };
        form.url.update(cx, |i, cx| i.focus(window, cx));
        self.form = Some(form);
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let feed = Feed {
            url: typed(&form.url),
            name: typed(&form.name),
            words: typed(&form.words),
            ..form.feed.clone()
        };
        if !feed.url.starts_with("https://") && !feed.url.starts_with("http://") {
            let why = t!("Enter the address of a feed, starting with https:// or http://.");
            return self.store.update(cx, |s, cx| s.say(why, None, cx));
        }
        self.form = None;
        self.contents.remove(&feed.id);
        let id = feed.id;
        self.save(
            |all| match all.iter_mut().find(|f| f.id == id) {
                Some(old) => *old = feed,
                None => all.push(feed),
            },
            cx,
        );
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Feed), cx: &mut Context<Self>) {
        if let Some(form) = &mut self.form {
            change(&mut form.feed);
        }
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(kit::one_folder());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut dirs))) = answer.await else { return };
            let _ = this.update(cx, |this: &mut Self, cx| this.change(|f| f.dir = dirs.pop(), cx));
        })
        .detach();
    }

    fn form(&self, form: &Form, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let feed = &form.feed;
        let hint = t!(
            "Only for automatic downloads. {minus} excludes items, {either} accepts either word.",
            minus = "-word",
            either = "one|two"
        );
        let part = |name: &'static str, about: &str, control: AnyElement| {
            let about = about.to_owned();
            div()
                .row()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(250.))
                        .flex_none()
                        .child(para(name))
                        .when(!about.is_empty(), |d| {
                            d.child(div().text_size(px(12.)).text_color(l.dim).child(para(about)))
                        }),
                )
                .child(div().flex_1().min_w_0().row().gap(px(8.)).child(control))
        };
        let text_field =
            |name: &'static str, input: &Entity<InputState>| field(name, input, window, cx).w_full().into_any_element();
        let (url, name, words) = (
            text_field(t!("Address"), &form.url),
            text_field(t!("Name"), &form.name),
            text_field(t!("Words in the title"), &form.words),
        );
        let this = cx.entity();
        let automatic = switch(
            "automatic",
            t!("Download new items automatically"),
            feed.automatic,
            cx,
            move |on, _, cx| this.update(cx, |this, cx| this.change(|f| f.automatic = on, cx)),
        );
        let store = self.store.read(cx);
        let settings = &store.state.settings;
        let ids: Vec<u32> = queues(store).iter().map(|q| q.id).collect();
        let named = ids
            .iter()
            .map(|id| (name_of_queue(*id, settings).into(), *id == feed.queue));
        let (choices, now) = (named.collect(), name_of_queue(feed.queue, settings));
        let this = cx.entity();
        let queue = pick("feed-queue", t!("Queue"), now, choices, cx, move |i, _, cx| {
            this.update(cx, |this, cx| this.change(|f| f.queue = ids[i], cx))
        });
        let rules: Vec<_> = crate::video::rules()
            .into_iter()
            .filter(|(_, r)| r.ext != "mp3")
            .collect();
        let is_now = |r: &qldm_system::prefs::Taken| (r.sound, r.height) == (feed.sound, feed.height);
        let choices: Vec<_> = rules.iter().map(|(name, r)| (name.clone().into(), is_now(r))).collect();
        let now = rules.iter().find(|(_, r)| is_now(r)).map(|(name, _)| name.clone());
        let this = cx.entity();
        let quality = pick(
            "feed-quality",
            t!("Quality of videos"),
            now.unwrap_or_default(),
            choices,
            cx,
            move |i, _, cx| {
                let (sound, height) = (rules[i].1.sound, rules[i].1.height);
                this.update(cx, |this, cx| {
                    this.change(|f| (f.sound, f.height) = (sound, height), cx)
                })
            },
        );
        let usual = t!("Same as other downloads");
        let dir = feed.dir.as_ref().map_or(usual.into(), |d| crate::folder::short_name(d));
        let folder = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.choose_folder(cx));
        let no_folder = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.change(|f| f.dir = None, cx));
        let dir = div()
            .row()
            .gap(px(8.))
            .child(
                Button::new("feed-dir", dir)
                    .icon("folder")
                    .plain_text()
                    .height(30.)
                    .on_click(folder),
            )
            .when(feed.dir.is_some(), |d| {
                d.child(
                    Button::icon_only("feed-no-dir", "close", usual)
                        .height(30.)
                        .on_click(no_folder),
                )
            });
        let save = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| this.finish(cx));
        let cancel = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.form = None;
            cx.notify();
        });
        plate(&l)
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(part(t!("Address"), "", url))
            .child(part(t!("Name"), "", name))
            .child(part(
                t!("Download new items automatically"),
                t!("Items that are already in the feed are not downloaded."),
                automatic.into_any_element(),
            ))
            .child(part(t!("Words in the title"), &hint, words))
            .child(part(t!("Folder"), "", dir.into_any_element()))
            .child(part(t!("Queue"), "", queue))
            .child(part(
                t!("Quality of videos"),
                t!("For feeds whose items are pages with a video."),
                quality,
            ))
            .child(
                div()
                    .row()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(Button::new("save-feed", t!("Save")).key().on_click(save))
                    .child(Button::new("cancel-feed", t!("Cancel")).on_click(cancel)),
            )
            .into_any_element()
    }

    fn item(&self, feed: u32, i: usize, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let facts = [
            item.at.map(|at| text::when(at, text::now())),
            item.size.map(text::size),
            item.is_page.then(|| t!("Video").to_owned()),
        ];
        let facts = facts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let title = match item.title.is_empty() {
            true => text::name_in(&item.url),
            false => item.title.clone(),
        };
        let title = text::shown(&title);
        let url = item.url.clone();
        let take = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.take(feed, url.clone(), cx));
        div()
            .id(("item", i))
            .row()
            .items_center()
            .gap(px(12.))
            .min_h(px(36.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .read_as(format!("{title}. {facts}"))
                    .child(div().flex_1().min_w_0().child(one_line(title.clone())))
                    .child(div().flex_none().text_color(l.dim).child(facts)),
            )
            .child(match item.added {
                true => div()
                    .w(px(38.))
                    .flex_none()
                    .row()
                    .justify_center()
                    .read_as(t!("Added to the downloads"))
                    .child(icon("ok", 16., l.dim))
                    .into_any_element(),
                false => Button::icon_only(("take", i), "download", t!("Download"))
                    .about(&title)
                    .height(30.)
                    .on_click(take)
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn feed(&self, feed: &Feed, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let id = feed.id;
        let contents = self.contents.get(&id);
        let title = contents.map(|c| c.title.as_str()).filter(|t| !t.is_empty());
        let name = match feed.name.is_empty() {
            true => title.map_or_else(|| text::host(&feed.url), str::to_owned),
            false => feed.name.clone(),
        };
        let name = text::shown(&name);
        let count = contents.map_or(0, |c| c.items.len());
        let facts = [
            text::host(&feed.url),
            n!(count, "1 item", "{n} items"),
            contents
                .and_then(|c| c.read_at)
                .map(|at| t!("updated {}", text::when(at, text::now())))
                .unwrap_or_default(),
            match (feed.automatic, feed.words.is_empty()) {
                (false, _) => String::new(),
                (true, true) => t!("automatic").to_owned(),
                (true, false) => t!("automatic: {}", feed.words),
            },
        ];
        let facts = facts
            .into_iter()
            .filter(|f| !f.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let open = self.open == Some(id);
        let toggle = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.open = (this.open != Some(id)).then_some(id);
            cx.notify();
        });
        let copy = feed.clone();
        let edit = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| this.edit(copy.clone(), window, cx));
        let again = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.read(id, true, cx));
        let remove = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.contents.remove(&id);
            this.save(|all| all.retain(|f| f.id != id), cx);
        });
        let error = contents.and_then(|c| c.error.clone());
        let items = contents.filter(|_| open).map(|c| {
            let rows = c.items.iter().take(SHOWN).enumerate();
            let rows: Vec<_> = rows.map(|(i, item)| self.item(id, i, item, cx)).collect();
            div()
                .mt(px(12.))
                .pt(px(8.))
                .border_t_1()
                .border_color(l.line)
                .when(rows.is_empty(), |d| {
                    d.text_color(l.dim).child(para(t!("The feed is empty.")))
                })
                .children(rows)
        });
        let key = id as usize;
        plate(&l)
            .id(("contents", key))
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(("feed", key))
                            .role(Role::Button)
                            .aria_label(format!("{name}. {facts}"))
                            .aria_expanded(open)
                            .focusable()
                            .tab_index(0)
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .row()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus_visible(|s| s.border_color(l.ink))
                            .on_click(toggle)
                            .child(icon(if open { "down" } else { "right" }, 16., l.dim))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(one_line(name.clone()).name())
                                    .child(div().text_color(l.dim).child(one_line(facts))),
                            ),
                    )
                    .child(
                        Button::icon_only(("feed-again", key), "again", t!("Update"))
                            .about(&name)
                            .height(32.)
                            .disabled(self.reading.contains(&id))
                            .on_click(again),
                    )
                    .child(
                        Button::icon_only(("feed-edit", key), "edit", t!("Edit"))
                            .about(&name)
                            .height(32.)
                            .on_click(edit),
                    )
                    .child(
                        Button::icon_only(("feed-remove", key), "remove", t!("Remove"))
                            .about(&name)
                            .height(32.)
                            .on_click(remove),
                    ),
            )
            .children(error.map(|e| div().mt(px(8.)).text_color(l.bad).says(t!("Update failed: {e}."))))
            .children(items)
            .into_any_element()
    }
}

impl Render for Feeds {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let all = self.store.read(cx).state.settings.feeds.clone();
        let next = all.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let edited = self.form.as_ref().map(|f| f.feed.id);
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(form) = self.form.as_ref().filter(|f| f.feed.id >= next) {
            parts.push(self.form(form, window, cx));
        }
        for feed in &all {
            parts.push(match self.form.as_ref().filter(|_| edited == Some(feed.id)) {
                Some(form) => self.form(form, window, cx),
                None => self.feed(feed, cx),
            });
        }
        if parts.is_empty() {
            parts.push(
                plate(&l)
                    .text_color(l.dim)
                    .says(t!(
                        "No feeds. Many podcasts, video channels and torrent sites offer one."
                    ))
                    .into_any_element(),
            );
        }
        let add = cx.listener(move |this: &mut Self, _: &ClickEvent, window, cx| {
            let feed = Feed {
                id: next,
                automatic: true,
                queue: MAIN,
                ..Default::default()
            };
            this.edit(feed, window, cx)
        });
        let add = Button::new("add-feed", t!("Add feed")).icon("add").on_click(add);
        page(
            t!("Feeds"),
            t!("Downloads new items of RSS and Atom feeds. Feeds are updated every 30 minutes."),
            Some(add.into_any_element()),
            &self.scroll,
            parts,
            cx,
        )
    }
}
