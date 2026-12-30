//! File selection for torrents.

use qldm_language::{n, t};
use std::path::MAIN_SEPARATOR_STR;

use gpui::{Context, Entity, Render, Role, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list};
use gpui_component::scroll::ScrollableElement;
use qldm_ipc::torrent::File;

use crate::kit::{Button, check, one_line};
use crate::look::{Type, look};
use crate::side::Side as _;
use crate::store::Store;
use crate::text;

const ROW: f32 = 30.;
const FEW: usize = 6;

pub struct Files {
    files: Vec<File>,
    choose: bool,
    /// The download whose files can be played
    of: Option<(Entity<Store>, i64)>,
    scroll: UniformListScrollHandle,
}

impl Files {
    pub fn new(files: Vec<File>, choose: bool) -> Files {
        Files {
            files,
            choose,
            of: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn playable(self, of: (Entity<Store>, i64)) -> Files {
        Files { of: Some(of), ..self }
    }

    pub fn update(&mut self, files: Vec<File>, cx: &mut Context<Self>) {
        if self.files != files {
            self.files = files;
            cx.notify();
        }
    }

    pub fn wanted(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|f| f.wanted)
    }

    pub fn size(&self) -> u64 {
        self.wanted().map(|f| f.size).sum()
    }

    pub fn choice(&self) -> Option<Vec<usize>> {
        let all = self.files.iter().all(|f| f.wanted);
        (!all).then(|| self.wanted().map(|f| f.number).collect())
    }

    fn want(&mut self, i: usize, on: bool, cx: &mut Context<Self>) {
        if let Some(f) = self.files.get_mut(i) {
            f.wanted = on;
        }
        cx.notify();
    }

    fn row(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let l = look(cx).clone();
        let (f, me) = (&self.files[i], cx.entity().downgrade());
        let name = text::shown(&f.path.to_string_lossy().replace(['/', '\\'], MAIN_SEPARATOR_STR));
        let row = div().row().items_center().gap(px(14.)).h(px(ROW)).w_full().pe(px(14.));
        let right = |text: String| div().flex_none().text_color(l.dim).whitespace_nowrap().child(text);
        if self.choose {
            let set = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                let _ = me.update(cx, |files, cx| files.want(i, on, cx));
            };
            return row
                .child(check(("file", i), name, f.wanted, cx, set).flex_1())
                .child(right(text::size(f.size)))
                .into_any_element();
        }
        let state = match f.size {
            _ if !f.wanted => "skipped".into(),
            size if f.done >= size => text::size(size),
            size => t!(
                "{:.0} % of {}",
                (f.done as f64 / size as f64 * 100.).min(99.),
                text::size(size)
            ),
        };
        let is_media = qldm_ipc::play::media_type(&f.path.to_string_lossy()).is_some();
        let play = self.of.clone().filter(|_| f.wanted && is_media).map(|(store, id)| {
            let number = f.number;
            Button::icon_only(("play", i), "watch", t!("Play"))
                .about(&name)
                .height(26.)
                .on_click(move |_, _, cx| store.update(cx, |s, cx| s.play(id, Some(number), cx)))
        });
        row.id(("file", i))
            .role(Role::ListItem)
            .aria_label(format!("{name}, {state}"))
            .child(
                one_line(name)
                    .flex_1()
                    .when(!f.wanted || f.done < f.size, |d| d.text_color(l.dim)),
            )
            .children(play)
            .child(right(state))
            .into_any_element()
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let count = self.files.len();
        let list = uniform_list(
            "files",
            count,
            cx.processor(|this: &mut Self, seen: std::ops::Range<usize>, _, cx| {
                seen.map(|i| this.row(i, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        if !self.choose {
            return div()
                .size_full()
                .relative()
                .child(list)
                .vertical_scrollbar(&self.scroll)
                .into_any_element();
        }
        let chosen = self.wanted().count();
        let me = cx.entity().downgrade();
        let all = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
            let _ = me.update(cx, |files, cx| {
                files.files.iter_mut().for_each(|f| f.wanted = on);
                cx.notify();
            });
        };
        let name = if chosen == count {
            n!(count, "The only file", "All {n} files")
        } else {
            n!(count, "{chosen} of 1 file", "{chosen} of {n} files")
        };
        div()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(l.bg)
            .ps(px(12.))
            .child(
                div()
                    .row()
                    .items_center()
                    .h(px(36.))
                    .pe(px(14.))
                    .border_b_1()
                    .border_color(l.line)
                    .strong()
                    .child(check("all-files", name, chosen == count, cx, all).flex_1())
                    .child(text::size(self.size())),
            )
            .child(
                div()
                    .relative()
                    .h(px(ROW * count.min(FEW) as f32 + if count > FEW { ROW / 2. } else { 6. }))
                    .w_full()
                    .child(list)
                    .vertical_scrollbar(&self.scroll),
            )
            .into_any_element()
    }
}
