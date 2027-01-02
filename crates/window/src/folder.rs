//! Folder field.

use qldm_language::t;
use std::path::{Path, PathBuf};

use gpui::{App, Context, Entity, Render, Subscription, Window, div, prelude::*, px};
use gpui_component::input::{InputEvent, InputState};
use qldm_ipc::{Folder, Why};
use qldm_system::disks::Room;

use crate::kit::{self, Button, chip, field, icon, label};
use crate::look::look;
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

const MOST: usize = 4;

pub struct FolderField {
    store: Entity<Store>,
    pub input: Entity<InputState>,
    folders: Vec<Folder>,
    room: Option<Room>,
    chosen: bool,
    own: String,
    _news: Subscription,
}

/// The last two parts of a path, for places where the full path does not fit.
pub fn short_name(dir: &Path) -> String {
    use std::path::Component;
    let names = dir.components().filter(|c| matches!(c, Component::Normal(_)));
    if names.count() <= 2 {
        return text::shown(&dir.display().to_string());
    }
    let parts: Vec<_> = dir.components().rev().take(2).collect();
    let short: std::path::PathBuf = parts.into_iter().rev().collect();
    text::shown(&format!("…{}{}", std::path::MAIN_SEPARATOR, short.display()))
}

pub fn base_name(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    text::shown(&name.unwrap_or_else(|| dir.display().to_string()))
}

fn name(folder: &Folder) -> String {
    match (&folder.name, folder.why) {
        (Some(name), _) => text::shown(name),
        (None, Why::Site) => t!("{}, used for this site", base_name(&folder.dir)),
        _ => base_name(&folder.dir),
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || (cfg!(windows) && a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()))
}

impl FolderField {
    pub fn new(
        store: Entity<Store>,
        dir: &Path,
        folders: Vec<Folder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let own = dir.display().to_string();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(own.clone()));
        let news = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.chosen |= *this.input.read(cx).value() != this.own;
                this.look_for_room(cx);
                cx.notify();
            }
        });
        let this = FolderField {
            store,
            input,
            folders,
            room: None,
            chosen: false,
            own,
            _news: news,
        };
        this.look_for_room(cx);
        this
    }

    pub fn dir(&self, cx: &gpui::App) -> Option<PathBuf> {
        let typed = self.input.read(cx).value();
        let typed = typed.trim().trim_matches('"');
        (!typed.is_empty()).then(|| typed.into())
    }

    /// Starts with the usual folder, or with `hint` if the folders depend on the categories.
    pub fn by_type(store: &Entity<Store>, hint: &'static str, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let (by_type, usual, folders) = {
            let s = store.read(cx);
            (!s.state.settings.categories.is_empty(), s.usual_folder(), s.folders())
        };
        let field = cx.new(|cx| FolderField::new(store.clone(), &usual, folders, window, cx));
        field.update(cx, |f, cx| {
            f.keep();
            if by_type {
                f.leave_open(hint, window, cx);
            }
        });
        field
    }

    pub fn keep(&mut self) {
        self.chosen = true;
    }

    pub fn leave_open(&mut self, hint: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.own.clear();
        self.room = None;
        self.input.update(cx, |i, cx| {
            i.set_placeholder(hint, window, cx);
            i.set_value("", window, cx);
        });
    }

    pub fn offer(&mut self, folders: Vec<Folder>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(first) = folders.first().filter(|_| !self.chosen) {
            self.put(&first.dir.clone(), window, cx);
        }
        self.folders = folders;
        cx.notify();
    }

    fn put(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.own = dir.display().to_string();
        let text = self.own.clone();
        self.input.update(cx, |i, cx| i.set_value(text, window, cx));
        self.look_for_room(cx);
        cx.notify();
    }

    fn look_for_room(&self, cx: &mut Context<Self>) {
        let (dir, system) = (self.dir(cx), self.store.read(cx).system.clone());
        let asked = dir.clone();
        let room = cx.background_spawn(async move { asked.and_then(|d| system.room(&d)) });
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let room = room.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                if this.dir(cx) == dir {
                    this.room = room;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(kit::one_folder());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dirs))) = answer.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(dir) = dirs.first() {
                    this.chosen = true;
                    this.put(dir, window, cx);
                }
            });
        })
        .detach();
    }
}

impl Render for FolderField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let dir = self.dir(cx).unwrap_or_default();
        let chips: Vec<_> = self
            .folders
            .iter()
            .take(MOST)
            .enumerate()
            .map(|(i, f)| {
                let to = f.dir.clone();
                let pick = cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    this.chosen = true;
                    this.put(&to, window, cx);
                });
                chip(("folder", i), name(f), same(&f.dir, &dir), cx, pick).max_w(px(220.))
            })
            .collect();
        let other = cx.listener(|this, _: &gpui::ClickEvent, window, cx| this.browse(window, cx));
        div()
            .flex()
            .flex_col()
            .child(label(t!("Save to"), cx))
            .child(
                field(t!("Save to"), &self.input, window, cx)
                    .row_back()
                    .justify_end()
                    .child(icon("folder", 16., l.dim))
                    .map(|d| {
                        let free = self.room.map(|r| t!("{} free", text::size(r.free)));
                        div()
                            .relative()
                            .child(d.when(free.is_some(), |d| d.pe(px(100.))))
                            .children(
                                free.map(|f| div().absolute().end(px(13.)).top(px(10.)).text_color(l.dim).child(f)),
                            )
                    }),
            )
            .child(
                div().row().flex_wrap().gap(px(7.)).mt(px(8.)).children(chips).child(
                    Button::new("other-folder", t!("Browse…"))
                        .plain_text()
                        .height(30.)
                        .on_click(other),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_called_by_what_they_are_for() {
        let folder = |dir: &str, why, name: Option<&str>| Folder {
            dir: dir.into(),
            why,
            name: name.map(Into::into),
        };
        let dir = if cfg!(windows) { r"D:\a\Godot" } else { "/a/Godot" };
        assert_eq!(
            name(&folder(dir, Why::Site, None)),
            text::shown("Godot") + ", used for this site"
        );
        assert_eq!(name(&folder(dir, Why::Recent, None)), text::shown("Godot"));
        assert_eq!(
            name(&folder(dir, Why::Category, Some("Archives"))),
            text::shown("Archives")
        );
        assert_eq!(same(Path::new(r"D:\A"), Path::new(r"d:\a")), cfg!(windows));
    }
}
