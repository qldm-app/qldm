//! Selection of the video format.

use qldm_language::{n, t};
use std::collections::BTreeSet;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, EventEmitter, Render, Role, SharedString, Subscription, Toggled, Window, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::video::{Audio, Chapter, Choice, END, Found, InList, Kind, Page as Address, Wish, seconds_of};
use qldm_ipc::{NewDownload, Reply, Request};
use qldm_system::prefs::Taken;

use crate::dialogs::Closed;
use crate::entries::{Entries, Picked};
use crate::folder::FolderField;
use crate::keys;
use crate::kit::{Button, Says, card, check, chip, field, label, pick, tile};
use crate::look::{Look, Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

enum Step {
    Looking,
    Failed(String),
    Found(Box<Found>),
}

/// What is downloaded of a video
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    Time,
    /// Each chapter becomes a file.
    Chapters,
    Chapter(usize),
}

/// Address, name, format and playlist of a selected video.
type Wanted = (String, Option<String>, Wish, Option<InList>);

/// Languages offered for a list, whose subtitles are unknown until each video is opened.
const SUBTITLES: [(&str, &str); 20] = [
    ("en", "English"),
    ("ar", "العربية"),
    ("bn", "বাংলা"),
    ("zh", "中文"),
    ("nl", "Nederlands"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("fa", "فارسی"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("es", "Español"),
    ("tr", "Türkçe"),
    ("ur", "اردو"),
    ("vi", "Tiếng Việt"),
];

pub struct Video {
    store: Entity<Store>,
    url: String,
    list: bool,
    step: Step,
    quality: usize,
    more: bool,
    quality_scroll: gpui::ScrollHandle,
    subtitle_scroll: gpui::ScrollHandle,
    language: Option<String>,
    part: Part,
    /// Start and end of the part
    times: [Entity<InputState>; 2],
    subtitles: BTreeSet<String>,
    entries: Option<Entity<Entries>>,
    spoken: usize,
    watched: Option<Subscription>,
    name: Entity<InputState>,
    folder: Entity<FolderField>,
    trouble: Option<String>,
    sent: bool,
    focus: gpui::FocusHandle,
    _enter: [Subscription; 3],
}

impl EventEmitter<Closed> for Video {}

pub fn rules() -> Vec<(String, Taken)> {
    let rule = |sound, height, ext: &str| Taken {
        sound,
        height,
        ext: ext.into(),
        codec: String::new(),
    };
    let mut all = vec![(t!("Best quality").to_owned(), rule(false, None, ""))];
    let heights = [2160, 1440, 1080, 720, 480, 360];
    all.extend(heights.map(|h| (t!("{h}p or lower"), rule(false, Some(h), "mp4"))));
    all.push((t!("Audio only, MP3").into(), rule(true, None, "mp3")));
    all.push((t!("Audio only, M4A").into(), rule(true, None, "m4a")));
    all
}

pub fn taken_name(t: &Taken) -> String {
    match (t.sound, t.height) {
        (true, _) => t!("Audio only, {}", t.ext.to_uppercase()),
        (_, Some(h)) => format!("{h}p"),
        _ => t!("Best quality").into(),
    }
}

fn likely(choices: &[Choice], last: Option<&Taken>) -> usize {
    let usual = Taken {
        sound: false,
        height: Some(1080),
        ext: "mp4".into(),
        codec: "H.264".into(),
    };
    let last = last.unwrap_or(&usual);
    let far = |c: &Choice| {
        let kind = if (c.kind == Kind::Audio) == last.sound {
            0
        } else {
            1_000_000
        };
        let height = c.height.unwrap_or(0).abs_diff(last.height.unwrap_or(0)) * 10;
        kind + height + u32::from(c.codec != last.codec) + 2 * u32::from(c.ext != last.ext)
    };
    let nearest = choices.iter().enumerate().min_by_key(|(_, c)| far(c));
    nearest.map_or(0, |(i, _)| i)
}

fn words(c: &Choice) -> (String, String, String) {
    let ext = c.ext.to_uppercase();
    let quality = match (c.kind, c.height) {
        (Kind::Audio, _) => t!("Audio only").to_owned(),
        (_, None) => t!("Video").to_owned(),
        (_, Some(h)) => {
            let fps = c.fps.filter(|f| *f > 30).map_or(String::new(), |f| f.to_string());
            format!("{h}p{fps}{}", if c.hdr { " HDR" } else { "" })
        }
    };
    let mut about = vec![ext.clone()];
    if !c.codec.is_empty() && c.codec != ext && c.codec != "Opus" {
        about.push(c.codec.clone());
    }
    if c.codec == "H.264" && c.ext == "mp4" {
        about.push(t!("most compatible").into());
    }
    let size = c
        .bytes
        .map(text::size)
        .map(|size| if c.about { t!("about {}", size) } else { size });
    (quality, about.join(", "), size.unwrap_or_default())
}

fn language(code: &str, name: &str) -> String {
    text::shown(if name.is_empty() { code } else { name })
}

impl Video {
    pub fn new(store: Entity<Store>, url: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let folders = store.read(cx).video_folders();
        let first = folders[0].dir.clone();
        let folder = cx.new(|cx| FolderField::new(store.clone(), &first, folders, window, cx));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Video title")));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let time = |shown: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(shown))
        };
        let times = [time("0:00", window, cx), time(t!("End"), window, cx)];
        let enter = [&name, &times[0], &times[1]].map(|input| {
            cx.subscribe(input, |this: &mut Self, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.go(false, cx);
                }
            })
        });
        let mut this = Video {
            store,
            url,
            list: false,
            step: Step::Looking,
            quality: 0,
            more: false,
            quality_scroll: gpui::ScrollHandle::new(),
            subtitle_scroll: gpui::ScrollHandle::new(),
            language: None,
            part: Part::Whole,
            times,
            subtitles: BTreeSet::new(),
            entries: None,
            spoken: 0,
            watched: None,
            name,
            folder,
            trouble: None,
            sent: false,
            focus,
            _enter: enter,
        };
        this.look_up(false, window, cx);
        this
    }

    fn look_up(&mut self, list: bool, window: &mut Window, cx: &mut Context<Self>) {
        (self.list, self.step, self.more) = (list, Step::Looking, false);
        self.part = Part::Whole;
        self.entries = None;
        let page = Address {
            url: self.url.clone(),
            list,
            ..Default::default()
        };
        let found = self.store.read(cx).call(Request::LookUp(page), cx);
        let settings = self.store.read(cx).call(Request::Settings, cx);
        cx.spawn_in(window, async move |this, cx| {
            let (found, settings) = (found.await, settings.await);
            let _ = this.update_in(cx, |this: &mut Self, window, cx| match found {
                Ok(Reply::Found(found)) => {
                    let folders = this.store.update(cx, |s, cx| {
                        s.take_settings(settings, cx);
                        s.video_folders()
                    });
                    this.folder.update(cx, |f, cx| f.offer(folders, window, cx));
                    this.found(*found, window, cx);
                }
                Ok(_) => this.fail(t!("Unexpected response from the download service."), cx),
                Err(e) => this.fail(e, cx),
            });
        })
        .detach();
        cx.notify();
    }

    fn fail(&mut self, why: impl Into<String>, cx: &mut Context<Self>) {
        self.step = Step::Failed(why.into());
        cx.notify();
    }

    fn found(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.store.read(cx).prefs.video.clone();
        self.quality = if found.entries.is_empty() {
            likely(&found.choices, last.as_ref())
        } else {
            3
        };
        self.more = found.choices.get(self.quality).is_some_and(|c| c.more);
        if !found.entries.is_empty() {
            let (store, url, title) = (self.store.clone(), self.url.clone(), found.title.clone());
            let entries = found.entries.clone();
            let entries = cx.new(|cx| Entries::new(store, url, title, entries, window, cx));
            self.watched = Some(cx.subscribe(&entries, |_, _, _: &Picked, cx| cx.notify()));
            self.entries = Some(entries);
        }
        self.language = None;
        self.subtitles.clear();
        self.step = if found.entries.is_empty() && found.choices.is_empty() {
            Step::Failed(t!("No video found on this page.").into())
        } else {
            Step::Found(Box::new(found))
        };
        cx.notify();
    }

    fn as_file(&mut self, cx: &mut Context<Self>) {
        let url = self.url.clone();
        cx.emit(Closed);
        self.store.update(cx, |s, cx| crate::omni::add(s, vec![url], cx));
    }

    fn wishes(&self, found: &Found, cx: &gpui::App) -> Vec<Wanted> {
        let subtitles = |sound: bool| match sound {
            true => Vec::new(),
            false => self.subtitles.iter().cloned().collect(),
        };
        let kind = |sound| if sound { Kind::Audio } else { Kind::Video };
        if found.entries.is_empty() {
            let Some(c) = found.choices.get(self.quality) else {
                return Vec::new();
            };
            let typed = self.name.read(cx).value().trim().to_owned();
            let wish = Wish {
                kind: c.kind,
                title: Some(found.title.clone()),
                height: c.height,
                ext: c.ext.clone(),
                formats: c.formats.clone(),
                subtitles: subtitles(c.kind == Kind::Audio),
                audio: self.language.clone(),
                part: self.selected(found, cx),
                member: None,
            };
            if self.part == Part::Chapters {
                let folder = if typed.is_empty() { &found.title } else { &typed };
                return each_chapter(found, folder, &wish);
            }
            return vec![(found.url.clone(), Some(typed).filter(|t| !t.is_empty()), wish, None)];
        }
        let (_, rule) = rules().swap_remove(self.quality);
        let picked = self.entries.as_ref().map(|e| e.read(cx).picked()).unwrap_or_default();
        let subtitles = self.spoken.checked_sub(1).map(|i| SUBTITLES[i].0);
        let wanted = |(url, title, list)| {
            let wish = Wish {
                kind: kind(rule.sound),
                title,
                height: rule.height,
                ext: rule.ext.clone(),
                formats: Vec::new(),
                subtitles: subtitles.filter(|_| !rule.sound).map(Into::into).into_iter().collect(),
                audio: None,
                part: None,
                member: None,
            };
            (url, None, wish, Some(list))
        };
        picked.into_iter().map(wanted).collect()
    }

    fn go(&mut self, paused: bool, cx: &mut Context<Self>) {
        let Step::Found(found) = &self.step else { return };
        if self.part == Part::Time && self.selected(found, cx).is_none() {
            self.trouble = Some(t!("Enter times such as 1:20 and 3:45").into());
            cx.notify();
            return;
        }
        let wishes = self.wishes(found, cx);
        if wishes.is_empty() || std::mem::replace(&mut self.sent, true) {
            return;
        }
        if let Some(c) = found.choices.get(self.quality).filter(|_| found.entries.is_empty()) {
            let taken = Taken {
                sound: c.kind == Kind::Audio,
                height: c.height,
                ext: c.ext.clone(),
                codec: c.codec.clone(),
            };
            self.store.update(cx, |s, cx| s.prefer(|p| p.video = Some(taken), cx));
        }
        let dir = self.folder.read(cx).dir(cx);
        let store = self.store.clone();
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            for (at, (url, name, wish, list)) in wishes.into_iter().enumerate() {
                let new = NewDownload {
                    url: url.clone(),
                    name,
                    dir: dir.clone(),
                    paused,
                    video: Some(wish),
                    list,
                    ..Default::default()
                };
                let answer = store
                    .read_with(cx, |s, cx| s.call(Request::Add(Box::new(new)), cx))
                    .await;
                let failed = this.update(cx, |this: &mut Self, cx| {
                    match answer {
                        Ok(reply) => {
                            this.store.update(cx, |s, cx| match reply {
                                // Only the first video of a list opens the progress window.
                                Reply::Download(d) if at > 0 => s.learn(*d, cx),
                                reply => s.added(reply, cx),
                            });
                            if let Some(entries) = &this.entries {
                                entries.update(cx, |e, cx| e.unpick(&url, cx));
                            }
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
        cx.notify();
    }

    fn choices(&self, found: &Found, l: &Look, cx: &mut Context<Self>) -> AnyElement {
        let hidden = found.choices.iter().any(|c| c.more) && !self.more;
        let shown = found.choices.iter().enumerate().filter(|(_, c)| self.more || !c.more);
        let rows: Vec<_> = shown
            .map(|(i, c)| {
                let on = i == self.quality;
                let (quality, about, size) = words(c);
                let ink = if on { l.on_key } else { l.dim };
                div()
                    .id(("choice", i))
                    .role(Role::RadioButton)
                    .aria_label(format!("{quality}, {about}, {size}"))
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .focusable()
                    .tab_index(0)
                    .row()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .h(px(34.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .map(|d| {
                        if on {
                            d.bg(l.key).text_color(l.on_key)
                        } else {
                            d.hover(|s| s.bg(l.up2))
                        }
                    })
                    .focus_visible(|s| s.border_color(l.faint))
                    .on_click(cx.listener(move |v: &mut Self, _: &gpui::ClickEvent, _, cx| {
                        v.quality = i;
                        cx.notify();
                    }))
                    .child(div().w(px(92.)).strong().child(quality))
                    .child(div().flex_1().min_w_0().truncate().text_color(ink).child(about))
                    .child(div().flex_none().text_color(ink).child(size))
            })
            .collect();
        let more = cx.listener(|v: &mut Self, _: &gpui::ClickEvent, _, cx| {
            v.more = true;
            cx.notify();
        });
        div()
            .child(
                crate::kit::with_bar(
                    &self.quality_scroll,
                    div()
                        .id("choices")
                        .role(Role::RadioGroup)
                        .aria_label(t!("Quality"))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .max_h(px(214.))
                        .overflow_y_scroll()
                        .track_scroll(&self.quality_scroll)
                        // Space for the scroll bar
                        .when(rows.len() > 5, |d| d.pe(px(14.)))
                        .children(rows),
                )
                .mx(px(-12.)),
            )
            .when(hidden, |d| {
                d.child(
                    div().mx(px(-12.)).child(
                        Button::new("more", t!("All formats…"))
                            .quiet()
                            .height(30.)
                            .on_click(more),
                    ),
                )
            })
            .into_any_element()
    }

    fn rule(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let rules = rules();
        let chosen = rules[self.quality].0.clone();
        let names = rules
            .into_iter()
            .enumerate()
            .map(|(i, (n, _))| (n.into(), i == self.quality))
            .collect();
        pick("quality", t!("Quality"), chosen, names, cx, move |i, _, cx| {
            let _ = me.update(cx, |v, cx| {
                v.quality = i;
                cx.notify();
            });
        })
    }

    /// Subtitles for all videos of a list. Videos without them are downloaded all the same.
    fn subtitles_of_all(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let names: Vec<&str> = [t!("None")]
            .into_iter()
            .chain(SUBTITLES.map(|(_, name)| name))
            .collect();
        let choices = names.iter().enumerate();
        let choices = choices.map(|(i, name)| ((*name).into(), i == self.spoken)).collect();
        pick(
            "subtitles",
            t!("Subtitles"),
            names[self.spoken],
            choices,
            cx,
            move |i, _, cx| {
                let _ = me.update(cx, |v, cx| {
                    v.spoken = i;
                    cx.notify();
                });
            },
        )
    }

    /// How the files of a list are named, with an example.
    fn naming(&self, l: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entries = self.entries.clone()?;
        let e = entries.read(cx);
        let (folder, numbered) = (e.folder, e.numbered);
        let example = e.picked().into_iter().next().map(|(_, title, list)| {
            let season = list.season.map(InList::season_folder);
            let title = list.name(title.as_deref().unwrap_or(t!("Title")), None, None);
            let parts = [
                folder.then(|| list.title.clone()),
                season.filter(|_| folder),
                Some(title),
            ];
            parts.into_iter().flatten().collect::<Vec<_>>().join("\\")
        });
        let change = |f: fn(&mut Entries, bool)| {
            let entries = entries.clone();
            move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                entries.update(cx, |e, cx| {
                    f(e, on);
                    cx.emit(Picked);
                });
            }
        };
        let series = example.as_ref().is_some_and(|e| e.contains("\\Season "));
        let name = if series {
            t!("Folder for the series and each season")
        } else {
            t!("Folder for the playlist")
        };
        Some(
            div()
                .pt(px(12.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(check("own-folder", name, folder, cx, change(|e, on| e.folder = on)))
                .child(check(
                    "numbered",
                    t!("Number the files"),
                    numbered,
                    cx,
                    change(|e, on| e.numbered = on),
                ))
                .children(example.map(|e| {
                    div()
                        .truncate()
                        .text_color(l.dim)
                        .says(text::shown(&t!("Example: {e}")))
                }))
                .into_any_element(),
        )
    }

    /// The selected times. `None` for the whole video, and for times that are invalid.
    fn selected(&self, found: &Found, cx: &gpui::App) -> Option<(f64, f64)> {
        match self.part {
            Part::Whole | Part::Chapters => None,
            Part::Chapter(i) => found.chapters.get(i).map(|c| (c.start, c.end)),
            Part::Time => {
                let [from, to] = [(0, 0.0), (1, END)].map(|(i, empty)| {
                    let text = self.times[i].read(cx).value();
                    if text.trim().is_empty() {
                        Some(empty)
                    } else {
                        seconds_of(&text)
                    }
                });
                let (from, to) = (from?, to?);
                (from < to && found.seconds.is_none_or(|s| from < s)).then_some((from, to))
            }
        }
    }

    fn parts(&self, found: &Found, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut all = vec![
            (Part::Whole, t!("Whole video").to_owned()),
            (Part::Time, t!("Selected time").to_owned()),
        ];
        if !found.chapters.is_empty() {
            all.push((Part::Chapters, t!("Each chapter as a file").to_owned()));
        }
        let chapter = |(i, c): (usize, &Chapter)| {
            let title = if c.title.is_empty() {
                t!("Chapter {}", i + 1)
            } else {
                c.title.clone()
            };
            (
                Part::Chapter(i),
                format!("{}  {}", text::clock(c.start), text::shown(&title)),
            )
        };
        all.extend(found.chapters.iter().enumerate().map(chapter));
        let chosen = all.iter().find(|(p, _)| *p == self.part);
        let chosen = chosen.map(|(_, name)| name.clone()).unwrap_or_default();
        let names = all.iter().map(|(p, name)| (name.into(), *p == self.part)).collect();
        let me = cx.entity().downgrade();
        let menu = pick("part", t!("Part"), chosen, names, cx, move |i, window, cx| {
            let part = all[i].0;
            let _ = me.update(cx, |v, cx| {
                (v.part, v.trouble) = (part, None);
                if part == Part::Time {
                    v.times[0].update(cx, |t, cx| t.focus(window, cx));
                }
                cx.notify();
            });
        });
        let time = |i: usize, name: &'static str| {
            let input = field(name, &self.times[i], window, cx);
            div()
                .row()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(look(cx).dim).child(name))
                .child(input.w(px(92.)).h(px(34.)))
        };
        div()
            .row()
            .items_center()
            .gap(px(14.))
            .child(div().min_w_0().child(menu))
            .when(self.part == Part::Time, |d| {
                d.child(time(0, t!("From"))).child(time(1, t!("To")))
            })
            .into_any_element()
    }

    fn languages(&self, audio: &[Audio], cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let is = |a: &Audio| match &self.language {
            Some(l) => *l == a.language,
            None => a.main,
        };
        let name = |a: &Audio| -> SharedString {
            let more = if a.main { t!("original") } else { "" };
            text::list([&language(&a.language, &a.name), more]).into()
        };
        let chosen = audio.iter().find(|a| is(a)).map(name).unwrap_or(t!("Original").into());
        let codes: Vec<Option<String>> = audio.iter().map(|a| (!a.main).then(|| a.language.clone())).collect();
        let names = audio.iter().map(|a| (name(a), is(a))).collect();
        pick("language", t!("Language"), chosen, names, cx, move |i, _, cx| {
            let _ = me.update(cx, |v, cx| {
                v.language = codes[i].clone();
                cx.notify();
            });
        })
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let l = look(cx).clone();
        let part = |name: &'static str, content: AnyElement, cx: &gpui::App| {
            div()
                .pt(px(15.))
                .child(label(name, cx))
                .child(content)
                .into_any_element()
        };
        match &self.step {
            Step::Looking => vec![looking(&l)],
            Step::Failed(e) => vec![div().pt(px(14.)).text_color(l.ink).says(sentence(e)).into_any_element()],
            Step::Found(found) => {
                let mut parts = Vec::new();
                if found.entries.is_empty() {
                    parts.push(part(t!("Quality"), self.choices(found, &l, cx), cx));
                } else {
                    parts.push(div().pt(px(12.)).children(self.entries.clone()).into_any_element());
                    let quality = div().child(label(t!("Quality"), cx)).child(self.rule(cx));
                    let subtitles = (!rules()[self.quality].1.sound)
                        .then(|| div().child(label(t!("Subtitles"), cx)).child(self.subtitles_of_all(cx)));
                    parts.push(
                        div()
                            .pt(px(12.))
                            .row()
                            .gap(px(24.))
                            .child(quality)
                            .children(subtitles)
                            .into_any_element(),
                    );
                }
                if found.audio.len() > 1 {
                    let languages = self.languages(&found.audio, cx);
                    parts.push(part(
                        t!("Language"),
                        div().row().child(languages).into_any_element(),
                        cx,
                    ));
                }
                if found.entries.is_empty() {
                    parts.push(part(t!("Part"), self.parts(found, window, cx), cx));
                }
                let sound = found.choices.get(self.quality).is_some_and(|c| c.kind == Kind::Audio);
                if !found.subtitles.is_empty() && !sound {
                    let chips: Vec<_> = found
                        .subtitles
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let auto = if s.automatic { t!("auto-generated") } else { "" };
                            let name = text::list([&language(&s.language, &s.name), auto]);
                            let code = s.language.clone();
                            let set = cx.listener(move |v: &mut Self, _: &gpui::ClickEvent, _, cx| {
                                if !v.subtitles.remove(&code) {
                                    v.subtitles.insert(code.clone());
                                }
                                cx.notify();
                            });
                            chip(("subtitles", i), name, self.subtitles.contains(&s.language), cx, set)
                                .role(Role::CheckBox)
                        })
                        .collect();
                    let chips = div()
                        .id("subtitles")
                        .row()
                        .flex_wrap()
                        .gap(px(6.))
                        .max_h(px(70.))
                        .overflow_y_scroll()
                        .track_scroll(&self.subtitle_scroll)
                        .pe(px(14.))
                        .children(chips);
                    let chips = crate::kit::with_bar(&self.subtitle_scroll, chips);
                    parts.push(part(t!("Subtitles"), chips.into_any_element(), cx));
                }
                if found.entries.is_empty() {
                    parts.push(part(
                        t!("Name"),
                        field(t!("Name"), &self.name, window, cx).into_any_element(),
                        cx,
                    ));
                }
                parts.push(div().pt(px(15.)).child(self.folder.clone()).into_any_element());
                parts.extend(self.naming(&l, cx));
                parts
            }
        }
    }
}

fn each_chapter(found: &Found, folder: &str, wish: &Wish) -> Vec<Wanted> {
    let one = |(i, c): (usize, &Chapter)| {
        let title = if c.title.is_empty() {
            t!("Chapter {}", i + 1)
        } else {
            c.title.clone()
        };
        let wish = Wish {
            title: Some(title),
            part: Some((c.start, c.end)),
            ..wish.clone()
        };
        let list = InList {
            url: found.url.clone(),
            title: folder.into(),
            number: i as u32 + 1,
            count: found.chapters.len() as u32,
            folder: true,
            numbered: true,
            ..Default::default()
        };
        (found.url.clone(), None, wish, Some(list))
    };
    found.chapters.iter().enumerate().map(one).collect()
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut whole: String = chars.next().into_iter().flat_map(char::to_uppercase).collect();
    whole.extend(chars);
    if !whole.ends_with(['.', '!', '?']) {
        whole.push('.');
    }
    whole
}

fn looking(l: &Look) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    let bar = div()
        .absolute()
        .h_full()
        .w(gpui::relative(0.28))
        .rounded(px(2.5))
        .bg(l.colours[0]);
    let bar = bar.with_animation(
        "looking",
        Animation::new(Duration::from_millis(1500)).repeat(),
        |bar, t| {
            let there = (1.0 - (t * std::f32::consts::TAU).cos()) / 2.0;
            bar.start(gpui::relative(there * 0.72))
        },
    );
    div()
        .pt(px(18.))
        .pb(px(4.))
        .child(
            div()
                .relative()
                .h(px(5.))
                .w_full()
                .rounded(px(2.5))
                .bg(l.track)
                .overflow_hidden()
                .child(bar),
        )
        .into_any_element()
}

impl Render for Video {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let site = text::host(&self.url);
        let (title, about) = match &self.step {
            Step::Looking => (t!("Searching for videos…").to_owned(), site),
            Step::Failed(_) => (t!("No video found").to_owned(), site),
            Step::Found(f) => {
                let long = match (f.entries.len(), f.seconds) {
                    (0, Some(s)) => text::clock(s),
                    (0, None) => String::new(),
                    (n, _) => n!(n, "1 video", "{n} videos"),
                };
                (text::shown(&f.title), text::list([&site, &long]))
            }
        };
        let body = self.body(window, cx);
        let count = self.entries.as_ref().map_or(0, |e| e.read(cx).count());
        let (main, ready) = match &self.step {
            Step::Found(f) if !f.entries.is_empty() => {
                (n!(count, "Download 1 video", "Download {n} videos"), count > 0)
            }
            Step::Found(f) if self.part == Part::Chapters => {
                (n!(f.chapters.len(), "Download 1 file", "Download {n} files"), true)
            }
            Step::Found(_) => (t!("Download").to_owned(), true),
            Step::Failed(_) => (t!("Retry").to_owned(), true),
            Step::Looking => (t!("Download").to_owned(), false),
        };
        let found = matches!(self.step, Step::Found(_));
        let single = matches!(&self.step, Step::Found(f) if f.entries.is_empty());
        let go = cx.listener(|v: &mut Self, _: &gpui::ClickEvent, window, cx| match v.step {
            Step::Found(_) => v.go(false, cx),
            Step::Failed(_) => v.look_up(v.list, window, cx),
            Step::Looking => {}
        });
        let later = cx.listener(|v: &mut Self, _: &gpui::ClickEvent, _, cx| v.go(true, cx));
        let plain = cx.listener(|v: &mut Self, _: &gpui::ClickEvent, _, cx| v.as_file(cx));
        let whole = cx.listener(|v: &mut Self, _: &gpui::ClickEvent, window, cx| v.look_up(true, window, cx));
        let close = cx.listener(|_, _: &gpui::ClickEvent, _, cx| cx.emit(Closed));
        let in_list = single && text::is_in_list(&self.url);
        let enter = cx.listener(move |v: &mut Self, e: &gpui::KeyDownEvent, window, cx| {
            if e.keystroke.key == "enter" && found && v.focus.is_focused(window) {
                v.go(false, cx);
            }
        });
        card(title.clone(), 520., window, cx)
            .track_focus(&self.focus)
            .on_key_down(enter)
            .on_action(cx.listener(|_, _: &keys::Escape, _, cx| cx.emit(Closed)))
            .on_action(cx.listener(|v, _: &keys::Agree, _, cx| v.go(false, cx)))
            .px(px(24.))
            .py(px(20.))
            .child(
                div()
                    .row()
                    .items_center()
                    .gap(px(14.))
                    .child(tile("film", l.colours[0], 52., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .title(20.)
                                    .line_height(px(26.))
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .child(title),
                            )
                            .child(div().text_color(l.dim).says(about)),
                    ),
            )
            .children(body)
            .children(self.trouble.clone().map(|t| {
                div()
                    .id("trouble")
                    .role(Role::Alert)
                    .aria_label(t.clone())
                    .mt(px(12.))
                    .text_color(l.bad)
                    .child(sentence(&t))
            }))
            .child(
                div()
                    .row()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(
                        Button::new("yes", main)
                            .key()
                            .wide(22.)
                            .disabled(!ready || self.sent)
                            .on_click(go),
                    )
                    .when(found, |r| {
                        r.child(
                            Button::new("later", t!("Download later"))
                                .disabled(!ready || self.sent)
                                .on_click(later),
                        )
                    })
                    .when(in_list, |r| {
                        r.child(Button::new("whole", t!("Entire playlist…")).on_click(whole))
                    })
                    .when(!found, |r| {
                        r.child(Button::new("plain", t!("Download as a file")).quiet().on_click(plain))
                    })
                    .child(div().flex_1())
                    .child(Button::new("no", t!("Cancel")).quiet().on_click(close)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(kind: Kind, height: Option<u32>, ext: &str, codec: &str) -> Choice {
        Choice {
            kind,
            height,
            ext: ext.into(),
            codec: codec.into(),
            bytes: Some(412 << 20),
            ..Default::default()
        }
    }

    #[test]
    fn the_likely_choice() {
        let all = [
            choice(Kind::Video, Some(2160), "webm", "VP9"),
            choice(Kind::Video, Some(1080), "webm", "VP9"),
            choice(Kind::Video, Some(1080), "mp4", "H.264"),
            choice(Kind::Audio, None, "m4a", "AAC"),
        ];
        assert_eq!(likely(&all, None), 2);
        let taken = |sound, height, ext: &str, codec: &str| Taken {
            sound,
            height,
            ext: ext.into(),
            codec: codec.into(),
        };
        assert_eq!(likely(&all, Some(&taken(false, Some(1440), "webm", "VP9"))), 1);
        assert_eq!(likely(&all, Some(&taken(true, None, "mp3", ""))), 3);
        assert_eq!(likely(&[], None), 0);
    }

    #[test]
    fn what_a_choice_is_called() {
        let mut c = choice(Kind::Video, Some(1080), "mp4", "H.264");
        assert_eq!(
            words(&c),
            ("1080p".into(), "MP4, H.264, most compatible".into(), "412 MB".into())
        );
        (c.fps, c.hdr, c.about) = (Some(60), true, true);
        assert_eq!(
            (words(&c).0, words(&c).2),
            ("1080p60 HDR".into(), "about 412 MB".into())
        );
        let sound = choice(Kind::Audio, None, "m4a", "AAC");
        assert_eq!(
            (words(&sound).0, words(&sound).1),
            ("Audio only".into(), "M4A, AAC".into())
        );
    }

    #[test]
    fn a_rule_for_each_of_a_list() {
        assert_eq!(rules()[3].1.height, Some(1080));
        assert!(text::is_in_list("https://www.youtube.com/watch?v=a&list=b"));
        assert!(!text::is_in_list("https://www.youtube.com/playlist?list=b"));
        assert_eq!(sentence("no connection"), "No connection.");
        let list = "https://www.youtube.com/playlist?list=PL1";
        assert_eq!(
            text::list_address("https://www.youtube.com/watch?v=a&list=PL1&index=2"),
            list
        );
        assert_eq!(text::list_address(list), list);
        assert_eq!(text::list_address("https://a.org/x?list=1"), "https://a.org/x?list=1");
        assert_eq!(text::video_key("https://www.youtube.com/watch?list=b&v=a1"), "a1");
        assert_eq!(text::video_key("https://youtu.be/a1?t=5"), "a1");
        assert_eq!(
            text::video_key("https://a.org/x#qldm-item=3"),
            "https://a.org/x#qldm-item=3"
        );
    }
}
