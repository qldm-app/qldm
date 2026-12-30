//! Selection of the videos of a playlist or series.

use qldm_language::{n, t};
use std::collections::{BTreeSet, HashMap};

use gpui::{
    AnyElement, Context, Entity, EventEmitter, Render, Role, SharedString, Subscription, UniformListScrollHandle,
    Window, div, prelude::*, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use qldm_ipc::video::{Entry, InList, Page};
use qldm_ipc::{Download, Reply, Request, State as Doing};

use crate::kit::{check, field, one_line};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

const ROW: f32 = 30.;
/// Rows that are visible without scrolling.
const FEW: usize = 7;
/// Titles that are requested at once, and in total.
const AT_ONCE: usize = 10;
const MOST_TITLES: usize = 300;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Part(String, Vec<usize>),
    Entry(usize),
}

/// The selection has changed.
pub struct Picked;

pub struct Entries {
    store: Entity<Store>,
    url: String,
    title: String,
    entries: Vec<Entry>,
    there: HashMap<usize, &'static str>,
    picked: BTreeSet<usize>,
    find: Entity<InputState>,
    range: Entity<InputState>,
    asked: usize,
    to_ask: usize,
    pub folder: bool,
    pub numbered: bool,
    scroll: UniformListScrollHandle,
    _news: [Subscription; 2],
}

impl EventEmitter<Picked> for Entries {}

impl Entries {
    pub fn new(
        store: Entity<Store>,
        url: String,
        title: String,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search")));
        let range = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Range: 1-20")));
        let news = [
            cx.subscribe(&find, |this: &mut Self, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
                    cx.notify();
                }
            }),
            cx.subscribe(&range, |this: &mut Self, range, event: &InputEvent, cx| {
                if let InputEvent::Change = event
                    && let Some(numbers) = numbers(&range.read(cx).value())
                {
                    let chosen = |(i, e): (usize, &Entry)| {
                        let is_in = |(from, to): &(u32, u32)| (*from..=*to).contains(&e.number);
                        numbers.iter().any(is_in).then_some(i)
                    };
                    this.picked = this.entries.iter().enumerate().filter_map(chosen).collect();
                    this.changed(cx);
                }
            }),
        ];
        let there = {
            let state = &store.read(cx).state;
            let known = |d: &Download| match d.state {
                Doing::Done if state.missing.contains(&d.id) => None,
                Doing::Done => Some(t!("Downloaded")),
                _ => Some(t!("In the list")),
            };
            let all = state.downloads.values().filter(|d| d.video.is_some());
            let all: HashMap<&str, &'static str> =
                all.filter_map(|d| Some((text::video_key(&d.url), known(d)?))).collect();
            let there = |(i, e): (usize, &Entry)| Some((i, *all.get(text::video_key(&e.url))?));
            entries.iter().enumerate().filter_map(there).collect::<HashMap<_, _>>()
        };
        let mut this = Entries {
            store,
            url: text::list_address(&url),
            title,
            picked: (0..entries.len()).filter(|i| !there.contains_key(i)).collect(),
            to_ask: entries.iter().filter(|e| e.untitled).count().min(MOST_TITLES),
            entries,
            there,
            find,
            range,
            asked: 0,
            folder: true,
            numbered: true,
            scroll: UniformListScrollHandle::new(),
            _news: news,
        };
        this.ask_titles(url, cx);
        this
    }

    pub fn count(&self) -> usize {
        self.picked.len()
    }

    pub fn unpick(&mut self, url: &str, cx: &mut Context<Self>) {
        let at = self.entries.iter().position(|e| e.url == url);
        at.map(|i| self.picked.remove(&i));
        cx.notify();
    }

    /// The selected videos: address, title if it is known, and position.
    pub fn picked(&self) -> Vec<(String, Option<String>, InList)> {
        let mut picked: Vec<&Entry> = self.picked.iter().filter_map(|i| self.entries.get(*i)).collect();
        picked.sort_by_key(|e| place(e));
        let member = |e: &Entry| {
            let list = InList {
                url: self.url.clone(),
                title: self.title.clone(),
                number: e.number,
                count: self.entries.len() as u32,
                season: e.season,
                episode: e.episode,
                folder: self.folder,
                numbered: self.numbered,
            };
            (e.url.clone(), (!e.untitled).then(|| e.title.clone()), list)
        };
        picked.into_iter().map(member).collect()
    }

    fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(Picked);
        cx.notify();
    }

    /// Requests the titles, seasons and episodes that the site does not state in its playlist.
    fn ask_titles(&mut self, url: String, cx: &mut Context<Self>) {
        let untitled = self.entries.iter().filter(|e| e.untitled).take(MOST_TITLES);
        let untitled: Vec<String> = untitled.map(|e| e.url.clone()).collect();
        if untitled.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            for part in untitled.chunks(AT_ONCE) {
                let page = Page {
                    url: url.clone(),
                    list: true,
                    entries: part.to_vec(),
                    ..Default::default()
                };
                let answer = this.update(cx, |this: &mut Self, cx| {
                    this.store.read(cx).call(Request::LookUp(page), cx)
                });
                let Ok(answer) = answer else { return };
                let answer = answer.await;
                let goes_on = this.update(cx, |this: &mut Self, cx| {
                    cx.notify();
                    let Ok(Reply::Found(found)) = answer else {
                        this.to_ask = this.asked;
                        return false;
                    };
                    this.asked += part.len();
                    this.learn(found.entries);
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn learn(&mut self, details: Vec<Entry>) {
        for new in details {
            if let Some(e) = self.entries.iter_mut().find(|e| e.url == new.url) {
                (e.title, e.untitled) = (new.title, false);
                e.seconds = new.seconds.or(e.seconds);
                e.season = e.season.or(new.season);
                e.episode = new.episode.or(e.episode);
            }
        }
    }

    fn rows(&self, words: &str) -> Vec<Row> {
        rows(&self.entries, words)
    }

    fn set(&mut self, which: &[usize], on: bool, cx: &mut Context<Self>) {
        for i in which {
            if on {
                self.picked.insert(*i);
            } else {
                self.picked.remove(i);
            }
        }
        self.changed(cx);
    }

    fn row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let me = cx.entity().downgrade();
        let line = div().row().items_center().gap(px(12.)).h(px(ROW)).w_full().pe(px(14.));
        match row {
            Row::Part(name, which) => {
                let on = which.iter().all(|i| self.picked.contains(i));
                let count = n!(which.len(), "1 video", "{n} videos");
                let id = SharedString::from(format!("part-{}", which[0]));
                let which = which.clone();
                let set = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                    let _ = me.update(cx, |this, cx| this.set(&which, on, cx));
                };
                line.strong()
                    .child(check(id, text::shown(name), on, cx, set).flex_1())
                    .child(div().flex_none().text_color(l.dim).child(count))
                    .into_any_element()
            }
            Row::Entry(i) => {
                let (i, e) = (*i, &self.entries[*i]);
                let number = match (e.season, e.episode) {
                    (Some(_), Some(episode)) => episode,
                    _ => e.number,
                };
                let name = format!("{number}. {}", text::shown(&e.title));
                let set = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                    let _ = me.update(cx, |this, cx| this.set(&[i], on, cx));
                };
                let right = match self.there.get(&i) {
                    Some(there) => (*there).into(),
                    None => e.seconds.map(text::clock).unwrap_or_default(),
                };
                line.child(check(("entry", i), name, self.picked.contains(&i), cx, set).flex_1())
                    .child(div().flex_none().text_color(l.dim).child(right))
                    .into_any_element()
            }
        }
    }
}

/// Sorts by season and episode. Videos without a season keep their order and come last.
fn place(e: &Entry) -> (u32, u32) {
    match e.season {
        Some(season) => (season, e.episode.unwrap_or(u32::MAX)),
        None => (u32::MAX, 0),
    }
}

/// The entries that contain `words`, below a heading for each season or section.
fn rows(entries: &[Entry], words: &str) -> Vec<Row> {
    let words = words.to_lowercase();
    let fits = |e: &Entry| {
        let title = e.title.to_lowercase();
        words.split_whitespace().all(|w| title.contains(w))
    };
    let part = |e: &Entry| match (e.season, &e.part) {
        (Some(season), _) => t!("Season {season}"),
        (None, Some(part)) => part.clone(),
        _ => t!("Other videos").into(),
    };
    let has_parts = entries.iter().any(|e| e.season.is_some() || e.part.is_some());
    let shown = entries.iter().enumerate().filter(|(_, e)| fits(e)).map(|(i, _)| i);
    if !has_parts {
        return shown.map(Row::Entry).collect();
    }
    let mut shown: Vec<usize> = shown.collect();
    shown.sort_by_key(|i| place(&entries[*i]));
    let mut parts: Vec<(String, Vec<usize>)> = Vec::new();
    for i in shown {
        let name = part(&entries[i]);
        match parts.iter_mut().find(|(n, _)| *n == name) {
            Some((_, which)) => which.push(i),
            None => parts.push((name, vec![i])),
        }
    }
    let part = |(name, which): (String, Vec<usize>)| {
        let entries: Vec<Row> = which.iter().map(|i| Row::Entry(*i)).collect();
        std::iter::once(Row::Part(name, which)).chain(entries)
    };
    parts.into_iter().flat_map(part).collect()
}

/// Reads a range such as `1-20, 25` or `30-`.
fn numbers(text: &str) -> Option<Vec<(u32, u32)>> {
    let one = |part: &str| {
        let part = part.trim().replace('–', "-");
        match part.split_once('-') {
            Some((from, to)) if to.trim().is_empty() => Some((from.trim().parse().ok()?, u32::MAX)),
            Some((from, to)) => Some((from.trim().parse().ok()?, to.trim().parse().ok()?)),
            None => part.parse().ok().map(|n| (n, n)),
        }
    };
    let parts = text.split([',', ';']).filter(|p| !p.trim().is_empty());
    let all: Option<Vec<_>> = parts.map(one).collect();
    all.filter(|a| !a.is_empty())
}

impl Render for Entries {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let words = self.find.read(cx).value().to_string();
        let rows = self.rows(&words);
        let shown: Vec<usize> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Entry(i) => Some(*i),
                Row::Part(..) => None,
            })
            .collect();
        let count = rows.len();
        let me = cx.entity().downgrade();
        let all_on = !shown.is_empty() && shown.iter().all(|i| self.picked.contains(i));
        let all = check("all", t!("Select all"), all_on, cx, move |on, _, cx| {
            let _ = me.update(cx, |this, cx| this.set(&shown, on, cx));
        });
        let selected = if self.asked < self.to_ask {
            t!("Loading titles, {} of {}", self.asked, self.to_ask)
        } else {
            t!("{} of {} selected", self.picked.len(), self.entries.len())
        };
        let list = uniform_list(
            "entries",
            count,
            cx.processor(move |this: &mut Self, seen: std::ops::Range<usize>, _, cx| {
                seen.filter_map(|i| rows.get(i).map(|r| this.row(r, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(10.))
                    .child(field(t!("Search"), &self.find, window, cx).flex_1().h(px(34.)))
                    .child(field(t!("Numbers"), &self.range, window, cx).w(px(130.)).h(px(34.))),
            )
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(12.))
                    .pb(px(6.))
                    .pe(px(14.))
                    .border_b_1()
                    .border_color(l.line)
                    .child(all.flex_1())
                    .child(
                        div()
                            .id("selected")
                            .role(Role::Status)
                            .aria_label(selected.clone())
                            .flex_none()
                            .text_color(l.dim)
                            .child(selected),
                    ),
            )
            .child(match count {
                0 => one_line(t!("No matches"))
                    .py(px(10.))
                    .text_color(l.dim)
                    .into_any_element(),
                _ => div()
                    .relative()
                    .h(px(ROW * count.min(FEW) as f32 + 4.))
                    .w_full()
                    .child(list)
                    .vertical_scrollbar(&self.scroll)
                    .into_any_element(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(number: u32, title: &str, season: Option<u32>) -> Entry {
        Entry {
            number,
            title: title.into(),
            season,
            ..Default::default()
        }
    }

    #[test]
    fn seasons_get_a_heading() {
        let plain = [entry(1, "One", None), entry(2, "Two", None)];
        assert_eq!(rows(&plain, ""), [Row::Entry(0), Row::Entry(1)]);
        assert_eq!(rows(&plain, "TW"), [Row::Entry(1)]);
        assert!(rows(&plain, "three").is_empty());
        let series = [
            Entry {
                episode: Some(2),
                ..entry(1, "One", Some(2))
            },
            entry(2, "Two", Some(1)),
            entry(3, "Trailer", None),
            Entry {
                episode: Some(1),
                ..entry(4, "Three", Some(2))
            },
        ];
        let part = |name: &str, which: &[usize]| Row::Part(name.into(), which.to_vec());
        assert_eq!(
            rows(&series, ""),
            [
                part("Season 1", &[1]),
                Row::Entry(1),
                part("Season 2", &[3, 0]),
                Row::Entry(3),
                Row::Entry(0),
                part("Other videos", &[2]),
                Row::Entry(2)
            ]
        );
    }

    #[test]
    fn ranges() {
        assert_eq!(numbers("1-20, 25"), Some(vec![(1, 20), (25, 25)]));
        assert_eq!(numbers(" 3 – 5;7- "), Some(vec![(3, 5), (7, u32::MAX)]));
        assert_eq!((numbers(""), numbers("1-20, x"), numbers("-4")), (None, None, None));
    }
}
