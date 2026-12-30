//! Adding several links: pasted ones, numbered ones and those of a web page.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, Render, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use qldm_ipc::archive::Member;
use qldm_ipc::plan::MAIN;
use qldm_ipc::video::{InList, Page, Wish};
use qldm_ipc::{Link, NewDownload, Reply, Request};
use qldm_language::{n, t};

use crate::dialogs::Closed;
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, Says, card, check, chip, field, icon, one_line, para, pick, trouble};
use crate::look::{Type, look};
use crate::plans::queues;
use crate::side::Side as _;
use crate::store::Store;
use crate::table::name_of_queue;
use crate::text::{self, Kind};

struct Row {
    url: String,
    name: String,
    /// The text of the link on the page
    text: String,
    kind: Kind,
    on: bool,
    known: bool,
    member: Option<Member>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    /// Everything except web pages
    Files,
    Kind(Kind),
}

impl Filter {
    fn has(self, kind: Kind) -> bool {
        match self {
            Filter::All => true,
            Filter::Files => kind != Kind::Other,
            Filter::Kind(k) => k.covers(kind),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Filter::All => t!("All"),
            Filter::Files => t!("Files"),
            Filter::Kind(kind) => kind.many(),
        }
    }
}

pub struct Several {
    store: Entity<Store>,
    rows: Vec<Row>,
    /// The page of the links
    page: Option<String>,
    /// Shows only the images of the page.
    images: bool,
    /// The download whose archive contains the files
    archive: Option<i64>,
    loading: bool,
    filter: Filter,
    words: Entity<InputState>,
    /// The rows that match the filter and the words
    seen: Rc<Vec<usize>>,
    folder: Entity<FolderField>,
    queue: Option<u32>,
    button: FocusHandle,
    scroll: UniformListScrollHandle,
    trouble: Option<String>,
    sent: bool,
    _news: Subscription,
}

const ROW: f32 = 32.;
const SHOWN: f32 = 8.;

impl EventEmitter<Closed> for Several {}

impl Several {
    pub fn new(store: Entity<Store>, links: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(store, window, cx);
        let links = links.into_iter().map(|url| Link {
            url,
            text: String::new(),
        });
        this.take(links.collect(), true, cx);
        this
    }

    /// The links of a web page, from the browser if it has sent them.
    pub fn of_page(
        store: Entity<Store>,
        page: String,
        images: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::empty(store, window, cx);
        let request = Request::Links(Page {
            url: page.clone(),
            ..Default::default()
        });
        (this.page, this.images, this.loading) = (Some(page), images, true);
        let found = this.store.read(cx).call(request, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let found = found.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.loading = false;
                match found {
                    Ok(Reply::Links(links)) => this.take(links, this.images, cx),
                    Ok(_) => {}
                    Err(e) => this.trouble = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        this
    }

    /// The files in the archive of a download.
    pub fn of_archive(store: Entity<Store>, id: i64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(store, window, cx);
        (this.archive, this.loading) = (Some(id), true);
        let found = this.store.read(cx).call(Request::Archive { id }, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let found = found.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                this.loading = false;
                match found {
                    Ok(Reply::Archive(files)) => this.unfold(files, cx),
                    Ok(_) => {}
                    Err(e) => this.trouble = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        this
    }

    fn unfold(&mut self, files: Vec<Member>, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(url) = self
            .archive
            .and_then(|id| store.state.downloads.get(&id))
            .map(|d| d.url.clone())
        else {
            return;
        };
        let row = |m: Member| Row {
            url: url.clone(),
            name: m.file_name().to_owned(),
            text: m.name.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned(),
            kind: Kind::of(&m.name),
            on: false,
            known: false,
            member: Some(m),
        };
        self.rows = files.into_iter().map(row).collect();
        self.sieve(cx);
    }

    fn empty(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let words = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Filter by name")));
        let typed = cx.subscribe(&words, |this: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.sieve(cx);
            }
        });
        let button = cx.focus_handle();
        window.focus(&button, cx);
        Several {
            store,
            rows: Vec::new(),
            page: None,
            images: false,
            archive: None,
            loading: false,
            filter: Filter::All,
            words,
            seen: Rc::default(),
            folder,
            queue: None,
            button,
            scroll: UniformListScrollHandle::new(),
            trouble: None,
            sent: false,
            _news: typed,
        }
    }

    fn take(&mut self, links: Vec<Link>, on: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let there: BTreeSet<&str> = store.state.downloads.values().map(|d| d.url.as_str()).collect();
        let row = |link: Link| {
            let known = there.contains(link.url.as_str()) || crate::omni::known(store, &link.url).is_some();
            let name = text::name_in(&link.url);
            Row {
                // Many addresses of images have no extension.
                kind: if self.images { Kind::Picture } else { Kind::of(&name) },
                text: link.text.split_whitespace().collect::<Vec<_>>().join(" "),
                name,
                on: on && !known,
                known,
                url: link.url,
                member: None,
            }
        };
        let is_wanted = |l: &Link| matches!(Kind::of(&text::name_in(&l.url)), Kind::Picture | Kind::Other);
        let links = links.into_iter().filter(|l| !self.images || is_wanted(l));
        self.rows = links.map(row).collect();
        let files = self.rows.iter().any(|r| Filter::Files.has(r.kind));
        self.filter = match self.page.is_some() && files {
            true => Filter::Files,
            false => Filter::All,
        };
        self.sieve(cx);
    }

    fn sieve(&mut self, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().to_lowercase();
        let fits = |r: &Row| {
            let whole = format!("{} {} {}", r.name, r.text, r.url).to_lowercase();
            words.split_whitespace().all(|w| whole.contains(w))
        };
        let rows = self.rows.iter().enumerate();
        let seen = rows.filter(|(_, r)| self.filter.has(r.kind) && fits(r));
        self.seen = Rc::new(seen.map(|(i, _)| i).collect());
        cx.notify();
    }

    fn count(&self) -> usize {
        self.rows.iter().filter(|r| r.on).count()
    }

    fn go(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.count() == 0 || std::mem::replace(&mut self.sent, true) {
            return;
        }
        let dir = self.folder.read(cx).dir(cx);
        let (store, queue, referer) = (self.store.clone(), self.queue, self.page.clone());
        // Several files of an archive get a folder with its name.
        let list = self.archive.filter(|_| self.count() > 1).and_then(|id| {
            let d = store.read(cx).state.downloads.get(&id)?;
            let name = text::name(d);
            let title = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem).to_owned();
            Some(InList {
                url: d.url.clone(),
                title,
                count: self.count() as u32,
                folder: true,
                ..Default::default()
            })
        });
        let like = self.archive;
        let mut number = 0;
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            loop {
                let next = this.update(cx, |this: &mut Self, _| {
                    let next = this.rows.iter().position(|r| r.on)?;
                    Some((next, this.rows[next].url.clone(), this.rows[next].member.clone()))
                });
                let Ok(Some((at, url, member))) = next else { break };
                number += 1;
                let video = member.map(|m| Wish {
                    title: Some(m.file_name().to_owned()),
                    member: Some(m),
                    ..Default::default()
                });
                let new = NewDownload {
                    url: url.clone(),
                    dir: dir.clone(),
                    paused,
                    queue,
                    referer: referer.clone(),
                    video,
                    like,
                    list: list.clone().map(|l| InList { number, ..l }),
                    ..Default::default()
                };
                let answer = store
                    .read_with(cx, |s, cx| s.call(Request::Add(Box::new(new)), cx))
                    .await;
                let failed = this.update(cx, |this, cx| {
                    match answer {
                        Ok(reply) => {
                            this.store.update(cx, |s, cx| s.added(reply, cx));
                            this.rows.remove(at);
                        }
                        Err(e) => (this.trouble, this.sent) = (Some(e), false),
                    }
                    this.sieve(cx);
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

    fn filters(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kinds = Kind::FILTERS.map(Filter::Kind);
        let all = [Filter::Files, Filter::All].into_iter().chain(kinds);
        let count = |f: Filter| self.rows.iter().filter(|r| f.has(r.kind)).count();
        all.map(|f| (f, count(f)))
            .filter(|(f, count)| *count > 0 || *f == self.filter)
            // Everything in an archive is a file.
            .filter(|(f, _)| self.archive.is_none() || *f != Filter::Files)
            .enumerate()
            .map(|(i, (f, count))| {
                let label = format!("{} {}", f.name(), text::number(count as u64));
                let choose = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                    this.filter = f;
                    this.sieve(cx);
                });
                chip(("filter", i), label, self.filter == f, cx, choose).into_any_element()
            })
            .collect()
    }

    fn row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let l = look(cx).clone();
        let Some(r) = self.rows.get(i) else {
            return div().into_any_element();
        };
        let this = cx.entity().downgrade();
        let set = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
            let _ = this.update(cx, |s, cx| {
                if let Some(r) = s.rows.get_mut(i) {
                    r.on = on;
                }
                cx.notify();
            });
        };
        let more = match () {
            _ if r.known => t!("Already in the list").into(),
            _ if !r.text.is_empty() && r.text != r.name => text::shown(&r.text),
            _ if r.member.is_some() => String::new(),
            _ => text::host(&r.url),
        };
        let link = r.member.as_ref().map_or(&r.url, |m| &m.name).clone();
        let size = r.member.as_ref().map(|m| text::size(m.size));
        div()
            .id(("row", i))
            .row()
            .items_center()
            .gap(px(10.))
            .h(px(ROW))
            .w_full()
            .pe(px(16.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(link.clone()).build(w, cx))
            .child(check(("link", i), text::shown(&r.name), r.on, cx, set).flex_1())
            .child(icon(r.kind.icon(), 16., l.dim))
            .child(
                div()
                    .flex_none()
                    .w(px(if size.is_some() { 120. } else { 190. }))
                    .text_color(l.dim)
                    .child(one_line(more)),
            )
            .children(size.map(|size| div().flex_none().w(px(70.)).text_color(l.dim).text_end().child(size)))
            .into_any_element()
    }

    fn queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let settings = &store.state.settings;
        let ids: Vec<u32> = queues(store).iter().map(|q| q.id).collect();
        if ids.len() < 2 {
            return None;
        }
        let now = self.queue.unwrap_or(MAIN);
        let choices = ids
            .iter()
            .map(|id| (SharedString::from(name_of_queue(*id, settings)), *id == now));
        let (choices, name) = (choices.collect(), name_of_queue(now, settings));
        let this = cx.entity();
        let queue = pick("queue", t!("Queue"), name, choices, cx, move |i, _, cx| {
            this.update(cx, |this, cx| {
                this.queue = Some(ids[i]);
                cx.notify();
            })
        });
        Some(
            div()
                .row()
                .items_center()
                .gap(px(10.))
                .mt(px(12.))
                .child(div().text_color(look(cx).dim).child(t!("Queue")))
                .child(queue)
                .into_any_element(),
        )
    }
}

impl Render for Several {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let count = self.count();
        let title = match &self.page {
            Some(page) if self.images => t!("Images on {}", text::host(page)),
            Some(page) => t!("Links on {}", text::host(page)),
            None if self.archive.is_some() => t!("Contents of the archive").into(),
            None => n!(self.rows.len(), "1 link", "{n} links"),
        };
        let seen = self.seen.clone();
        let all_on = !seen.is_empty() && seen.iter().all(|i| self.rows[*i].on);
        let me = cx.entity().downgrade();
        let all = check("all", t!("Select all"), all_on, cx, move |on, _, cx| {
            let _ = me.update(cx, |s, cx| {
                for i in s.seen.clone().iter() {
                    s.rows[*i].on = on;
                }
                cx.notify();
            });
        });
        let sieves = self.page.is_some() || self.archive.is_some() || self.rows.len() > 12;
        let filters = if sieves { self.filters(cx) } else { Vec::new() };
        let filters = if self.images { Vec::new() } else { filters };
        let me = cx.entity();
        let shown = seen.len();
        let rows = uniform_list("links", shown, move |range, _, cx| {
            me.update(cx, |s, cx| {
                let ids: Vec<usize> = seen.get(range).unwrap_or_default().to_vec();
                ids.into_iter().map(|i| s.row(i, cx)).collect::<Vec<_>>()
            })
        });
        let high = ROW * (shown as f32).clamp(if sieves { SHOWN } else { 1. }, SHOWN);
        let nothing = (shown == 0 && self.trouble.is_none()).then(|| {
            let words = match self.loading {
                true if self.archive.is_some() => t!("Reading archive…"),
                true => t!("Reading page"),
                false if self.archive.is_some() => t!("No files found."),
                false if self.images => t!("No images found."),
                false => t!("No links found."),
            };
            div().absolute().top(px(10.)).text_color(l.dim).says(words)
        });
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
            .when(sieves, |d| {
                d.child(div().mt(px(12.)).child(field(t!("Filter"), &self.words, window, cx)))
                    .child(div().row().flex_wrap().gap(px(6.)).mt(px(10.)).children(filters))
            })
            .child(
                div()
                    .mt(px(10.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(l.line)
                    .child(all),
            )
            .child(
                div()
                    .relative()
                    .h(px(high + 8.))
                    .py(px(4.))
                    .child(rows.track_scroll(&self.scroll).size_full())
                    .children(nothing)
                    .vertical_scrollbar(&self.scroll),
            )
            .child(div().pt(px(14.)).child(self.folder.clone()))
            .children(self.queue(cx))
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
