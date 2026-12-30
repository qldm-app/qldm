//! The page *Statistics*.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, Entity, IntoElement, Render, Role, ScrollHandle, Subscription, Window, div, prelude::*, px,
};
use gpui_component::tooltip::Tooltip;
use qldm_ipc::plan::Traffic;
use qldm_ipc::{Reply, Request};
use qldm_language::{n, t};

use crate::kit::{Says, chip, icon, one_line};
use crate::look::{Look, Type, look};
use crate::plans::{WIDE, page, plate};
use crate::side::Side as _;
use crate::store::{Page, Store};
use crate::text::{self, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Range {
    Week,
    Month,
    Year,
    All,
}

impl Range {
    const ALL: [Range; 4] = [Range::Week, Range::Month, Range::Year, Range::All];

    fn name(self) -> &'static str {
        match self {
            Range::Week => t!("7 days"),
            Range::Month => t!("30 days"),
            Range::Year => t!("12 months"),
            Range::All => t!("All time"),
        }
    }

    fn since(self, today: i32) -> i32 {
        match self {
            Range::Week => today - 6,
            Range::Month => today - 29,
            Range::Year => text::first_of_month(text::month_of(today) - 11),
            Range::All => 0,
        }
    }
}

#[derive(Debug, Default, PartialEq)]
struct Sums {
    /// Day or month, bytes and files, without gaps
    bars: Vec<(i32, u64, u32)>,
    sites: Vec<(String, u64)>,
    kinds: Vec<(Kind, u64)>,
    bytes: u64,
    files: u32,
    /// Days with downloads
    days: usize,
    best: Option<(i32, u64)>,
}

const SITES: usize = 8;
const MOST_MONTHS: i32 = 36;

fn sums(all: &[Traffic], range: Range, today: i32) -> Sums {
    let since = range.since(today);
    let by_month = matches!(range, Range::Year | Range::All);
    let mut sums = Sums::default();
    let (mut sites, mut kinds, mut days) = (BTreeMap::new(), Vec::new(), BTreeMap::new());
    let mut bars: BTreeMap<i32, (u64, u32)> = BTreeMap::new();
    for t in all.iter().filter(|t| t.day >= since && t.day <= today) {
        sums.bytes += t.bytes;
        sums.files += t.files;
        *days.entry(t.day).or_insert(0) += t.bytes;
        *sites.entry(t.site.clone()).or_insert(0) += t.bytes;
        let kind = match Kind::of(&format!("x.{}", t.extension)) {
            Kind::Disc => Kind::Archive,
            kind => kind,
        };
        match kinds.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, bytes)) => *bytes += t.bytes,
            None => kinds.push((kind, t.bytes)),
        }
        let bar = if by_month { text::month_of(t.day) } else { t.day };
        let bar = bars.entry(bar).or_default();
        (bar.0, bar.1) = (bar.0 + t.bytes, bar.1 + t.files);
    }
    let last = if by_month { text::month_of(today) } else { today };
    let first = match range {
        Range::All => bars
            .keys()
            .next()
            .copied()
            .unwrap_or(last)
            .max(last - MOST_MONTHS + 1)
            .min(last - 5),
        _ if by_month => last - 11,
        _ => since,
    };
    sums.bars = (first..=last)
        .map(|at| {
            let (bytes, files) = bars.get(&at).copied().unwrap_or_default();
            (at, bytes, files)
        })
        .collect();
    let mut sites: Vec<(String, u64)> = sites.into_iter().collect();
    sites.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    if sites.len() > SITES {
        let rest = sites.split_off(SITES - 1);
        sites.push((String::new(), rest.iter().map(|(_, bytes)| bytes).sum()));
    }
    kinds.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    (sums.sites, sums.kinds, sums.days) = (sites, kinds, days.len());
    sums.best = days.into_iter().max_by_key(|(_, bytes)| *bytes);
    sums
}

pub struct Statistics {
    store: Entity<Store>,
    all: Option<Vec<Traffic>>,
    range: Range,
    scroll: ScrollHandle,
    open: bool,
    _news: Subscription,
}

impl Statistics {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let news = cx.observe(&store, |this: &mut Self, store, cx| {
            let open = store.read(cx).page == Page::Statistics;
            if open && !std::mem::replace(&mut this.open, open) {
                this.fetch(cx);
            }
            this.open = open;
        });
        let mut this = Statistics {
            open: store.read(cx).page == Page::Statistics,
            store,
            all: None,
            range: Range::Month,
            scroll: ScrollHandle::new(),
            _news: news,
        };
        if this.open {
            this.fetch(cx);
        }
        this
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        let got = self.store.read(cx).call(Request::Traffic { since: 0 }, cx);
        cx.spawn(async move |this, cx: &mut gpui::AsyncApp| {
            let got = got.await;
            let _ = this.update(cx, |this: &mut Self, cx| {
                match got {
                    Ok(Reply::Traffic(all)) => this.all = Some(all),
                    Ok(_) => {}
                    Err(e) => this.store.update(cx, |s, cx| s.say(e, None, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn chart(&self, s: &Sums, l: &Look) -> AnyElement {
        const HIGH: f32 = 170.;
        let by_month = matches!(self.range, Range::Year | Range::All);
        let most = s.bars.iter().map(|b| b.1).max().unwrap_or(0).max(1);
        let count = s.bars.len();
        let every = count.div_ceil(if by_month { 12 } else { 8 }).max(1);
        let bars = s.bars.iter().enumerate().map(|(i, (at, bytes, files))| {
            let name = match by_month {
                true => text::month_name(*at),
                false => text::day_name(*at),
            };
            let said = match bytes {
                0 => t!("{name}: no downloads"),
                _ => {
                    let files = n!(*files, "1 file", "{n} files");
                    format!("{name}: {}", text::list([&text::size(*bytes), &files]))
                }
            };
            let short = match (by_month, self.range) {
                (true, _) => text::short_month(*at),
                (_, Range::Week) => text::short_weekday(text::weekday_of(*at)).into(),
                _ => text::short_day(*at),
            };
            let part = *bytes as f32 / most as f32;
            // Counted from the end, so that the current day has a label
            let labeled = (count - 1 - i).is_multiple_of(every);
            let tip = said.clone();
            let (colour, over) = (l.key, l.up2);
            div()
                .id(("bar", i))
                .role(Role::ListItem)
                .aria_label(said)
                .group("bar")
                .relative()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .flex_1()
                .min_w_0()
                .h(px(HIGH + 24.))
                .pb(px(24.))
                .rounded(px(4.))
                .hover(move |s| s.bg(over))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .child(
                    div()
                        .w_full()
                        .max_w(px(38.))
                        .h(px((HIGH * part).max(if *bytes > 0 { 2. } else { 0. })))
                        .rounded_t(px(4.))
                        .bg(colour),
                )
                .when(labeled, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(px(-40.))
                            .right(px(-40.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(l.dim)
                            .whitespace_nowrap()
                            .child(short),
                    )
                })
        });
        let line = |top: f32| div().absolute().left_0().right_0().top(px(top)).h(px(1.)).bg(l.line);
        plate(l)
            .child(
                div()
                    .row()
                    .justify_between()
                    .pb(px(16.))
                    .child(
                        div()
                            .strong()
                            .says(if by_month { t!("Per month") } else { t!("Per day") }),
                    )
                    .child(
                        div()
                            .text_color(l.dim)
                            .child(t!("Highest: {}", text::size(if s.bytes > 0 { most } else { 0 }))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .child(line(0.))
                    .child(line(HIGH / 2.))
                    .child(line(HIGH))
                    .child(
                        div()
                            .id("bars")
                            .role(Role::List)
                            .aria_label(t!("Downloaded"))
                            .row()
                            .gap(px(2.))
                            .children(bars),
                    ),
            )
            .into_any_element()
    }
}

fn ranking(title: &'static str, rows: Vec<(Option<&'static str>, String, u64)>, l: &Look) -> impl IntoElement + use<> {
    let most = rows.iter().map(|r| r.2).max().unwrap_or(1).max(1);
    let (dim, track, key) = (l.dim, l.track, l.key);
    plate(l)
        .flex_1()
        .min_w(px(280.))
        .child(div().strong().pb(px(10.)).says(title))
        .children(rows.into_iter().map(move |(picture, name, bytes)| {
            let part = bytes as f32 / most as f32;
            div()
                .read_as(format!("{name}: {}", text::size(bytes)))
                .py(px(5.))
                .child(
                    div()
                        .row()
                        .items_center()
                        .gap(px(9.))
                        .children(picture.map(|p| icon(p, 16., dim)))
                        .child(div().flex_1().min_w_0().child(one_line(name)))
                        .child(div().flex_none().text_color(dim).child(text::size(bytes))),
                )
                .child(
                    div()
                        .row()
                        .mt(px(4.))
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(track)
                        .child(div().h_full().w(gpui::relative(part.max(0.01))).rounded(px(2.)).bg(key)),
                )
        }))
}

impl Render for Statistics {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = look(cx).clone();
        let today = text::today();
        let chips = Range::ALL.map(|range| {
            let choose = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.range = range;
                cx.notify();
            });
            chip(("range", range as usize), range.name(), self.range == range, cx, choose)
        });
        let chips = div().row().gap(px(6.)).children(chips).into_any_element();
        let mut parts = Vec::new();
        if let Some(all) = &self.all {
            let s = sums(all, self.range, today);
            let best = s.best.map_or("–".into(), |(day, _)| text::day_name(day));
            let average = s.bytes / s.days.max(1) as u64;
            let facts = [
                (t!("Downloaded"), text::size(s.bytes)),
                (t!("Files"), text::number(s.files.into())),
                (t!("Average per active day"), text::size(average)),
                (t!("Busiest day"), best),
            ];
            let facts = facts.map(|(name, value)| {
                plate(&l)
                    .flex_1()
                    .min_w(px(150.))
                    .read_as(format!("{name}: {value}"))
                    .child(div().text_color(l.dim).child(name))
                    .child(div().title(22.).line_height(px(32.)).child(one_line(value)))
            });
            parts.push(
                div()
                    .row()
                    .flex_wrap()
                    .gap_x(px(14.))
                    .max_w(px(WIDE))
                    .children(facts)
                    .into_any_element(),
            );
            parts.push(self.chart(&s, &l));
            if s.bytes > 0 {
                let sites = s.sites.into_iter().map(|(site, bytes)| {
                    let name = if site.is_empty() {
                        t!("Other").into()
                    } else {
                        text::shown(&site)
                    };
                    (None, name, bytes)
                });
                let kinds = s
                    .kinds
                    .into_iter()
                    .map(|(k, bytes)| (Some(k.icon()), k.many().to_owned(), bytes));
                parts.push(
                    div()
                        .row()
                        .flex_wrap()
                        .items_start()
                        .gap_x(px(14.))
                        .max_w(px(WIDE))
                        .child(ranking(t!("Sources"), sites.collect(), &l))
                        .child(ranking(t!("File types"), kinds.collect(), &l))
                        .into_any_element(),
                );
            }
        }
        page(
            t!("Statistics"),
            t!("What you downloaded. The numbers stay on this computer."),
            Some(chips),
            &self.scroll,
            parts,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traffic(day: i32, site: &str, extension: &str, bytes: u64) -> Traffic {
        Traffic {
            day,
            site: site.into(),
            extension: extension.into(),
            bytes,
            files: 1,
        }
    }

    #[test]
    fn sums_of_a_week_and_a_year() {
        let today = 20_000;
        let all = [
            traffic(today, "a.org", "mp4", 100),
            traffic(today, "b.org", "iso", 50),
            traffic(today - 6, "a.org", "zip", 30),
            traffic(today - 7, "c.org", "pdf", 7),
        ];
        let week = sums(&all, Range::Week, today);
        assert_eq!((week.bytes, week.files, week.days, week.bars.len()), (180, 3, 2, 7));
        assert_eq!(week.best, Some((today, 150)));
        assert_eq!(week.sites, [("a.org".to_owned(), 130), ("b.org".to_owned(), 50)]);
        assert_eq!(week.kinds, [(Kind::Video, 100), (Kind::Archive, 80)]);
        assert_eq!((week.bars[0].1, week.bars[6].1), (30, 150));
        let year = sums(&all, Range::Year, today);
        assert_eq!((year.bytes, year.bars.len()), (187, 12));
        assert_eq!(year.bars.iter().map(|b| b.1).sum::<u64>(), 187);
        assert_eq!(sums(&[], Range::All, today).bars.len(), 6);
    }

    #[test]
    fn small_sites_are_counted_together() {
        let all: Vec<_> = (0..20).map(|i| traffic(9, &format!("{i}.org"), "", 1 + i)).collect();
        let s = sums(&all, Range::Week, 10);
        assert_eq!(s.sites.len(), SITES);
        assert_eq!(s.sites[0], ("19.org".into(), 20));
        assert_eq!(s.sites[SITES - 1].0, "");
        assert_eq!(s.sites.iter().map(|s| s.1).sum::<u64>(), s.bytes);
    }
}
