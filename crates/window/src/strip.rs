//! Segment display.

use gpui::{Bounds, Hsla, IntoElement, Pixels, Styled, Window, canvas, fill, point, px, size};
use qldm_ipc::{Download, Piece};
use qldm_language::is_rtl;

use crate::text;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    weight: f32,
    done: f32,
    active: bool,
}

impl Part {
    fn join(&mut self, next: Part) {
        let weight = self.weight + next.weight;
        self.done = (self.done * self.weight + next.done * next.weight) / weight;
        (self.weight, self.active) = (weight, self.active || next.active);
    }
}

fn parts(pieces: &[Piece], least: f32) -> Vec<Part> {
    let total = pieces.iter().map(|p| p.end.saturating_sub(p.start)).sum::<u64>().max(1) as f32;
    let mut parts: Vec<Part> = Vec::new();
    let mut sorted: Vec<&Piece> = pieces.iter().filter(|p| p.end > p.start).collect();
    sorted.sort_by_key(|p| p.start);
    for p in sorted {
        let size = (p.end - p.start) as f32;
        let new = Part {
            weight: size / total,
            done: (p.done as f32 / size).min(1.0),
            active: p.active && p.done < p.end - p.start,
        };
        match parts.last_mut() {
            Some(last) if last.weight < least => last.join(new),
            _ => parts.push(new),
        }
    }
    if parts.len() > 1 && parts.last().is_some_and(|p| p.weight < least) {
        let rest = parts.pop().expect("there are two");
        parts.last_mut().expect("there were two").join(rest);
    }
    parts
}

pub fn strip(
    d: &Download,
    pieces: Option<&Vec<Piece>>,
    colour: Hsla,
    track: Hsla,
    ink: Hsla,
    height: f32,
) -> impl IntoElement + use<> {
    let known = pieces.filter(|p| p.len() > 1 && d.total.is_some()).cloned();
    draw(known, text::progress(d), d.speed > 0, (colour, track, ink), height)
}

/// A progress bar without segments.
pub fn bar(done: f32, running: bool, colours: (Hsla, Hsla, Hsla), height: f32) -> impl IntoElement + use<> {
    draw(None, Some(done), running, colours, height)
}

fn draw(
    known: Option<Vec<Piece>>,
    whole: Option<f32>,
    running: bool,
    colours: (Hsla, Hsla, Hsla),
    height: f32,
) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let parts = match &known {
                Some(pieces) => parts(pieces, 14.0 / width.max(1.0)),
                None => vec![Part {
                    weight: 1.0,
                    done: whole.unwrap_or(0.0),
                    active: running && whole.is_some(),
                }],
            };
            let free = width - 2.0 * (parts.len() as f32 - 1.0);
            let mut x = px(0.);
            for part in parts {
                let wide = px(free * part.weight);
                let left = if is_rtl() {
                    bounds.right() - x - wide
                } else {
                    bounds.left() + x
                };
                let area = Bounds::new(point(left, bounds.top()), size(wide, bounds.size.height));
                paint_part(part, area, colours, window);
                x += wide + px(2.);
            }
        },
    )
    .w_full()
    .h(px(height))
}

fn paint_part(part: Part, area: Bounds<Pixels>, (colour, track, ink): (Hsla, Hsla, Hsla), window: &mut Window) {
    let round = px(2.5);
    window.paint_quad(fill(area, track).corner_radii(round));
    if part.done <= 0.0 && !part.active {
        return;
    }
    let long = (area.size.width * part.done).max(px(if part.active { 4. } else { 1. }));
    let left = if is_rtl() { area.right() - long } else { area.left() };
    let done = Bounds::new(point(left, area.top()), size(long, area.size.height));
    window.paint_quad(fill(done, colour).corner_radii(round));
    if part.active {
        let edge = Bounds::new(
            point(if is_rtl() { left } else { left + long - px(4.) }, area.top()),
            size(px(4.), area.size.height),
        );
        window.paint_quad(fill(edge, ink).corner_radii(px(2.)));
    }
}

pub const COLUMNS: usize = 24;

fn squares(pieces: &[Piece], total: u64, count: usize) -> Vec<(f32, bool)> {
    let edge = |i: usize| (total as u128 * i as u128 / count as u128) as u64;
    let mut squares = vec![(0.0, false); count];
    for (i, square) in squares.iter_mut().enumerate() {
        let (from, to) = (edge(i), edge(i + 1).max(edge(i) + 1));
        for p in pieces {
            let there = (p.start + p.done).min(to).saturating_sub(p.start.max(from));
            square.0 += there as f32 / (to - from) as f32;
            square.1 |= p.active && (from..to).contains(&(p.start + p.done));
        }
    }
    squares
}

pub fn map(pieces: Vec<Piece>, total: u64, rows: usize, colour: Hsla, track: Hsla, ink: Hsla) -> impl IntoElement {
    let gap = 2.5;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let side = (f32::from(bounds.size.width) - gap * (COLUMNS as f32 - 1.0)) / COLUMNS as f32;
            for (i, (done, active)) in squares(&pieces, total, COLUMNS * rows).into_iter().enumerate() {
                let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
                let at = point(
                    bounds.left() + px(column * (side + gap)),
                    bounds.top() + px(row * (side + gap)),
                );
                let square = Bounds::new(at, size(px(side), px(side)));
                window.paint_quad(fill(square, track).corner_radii(px(2.5)));
                let over = if active { ink } else { colour.opacity(done.min(1.0)) };
                if active || done > 0.0 {
                    window.paint_quad(fill(square, over).corner_radii(px(2.5)));
                }
            }
        },
    )
    .w_full()
    .h(px(rows as f32 * 13. - gap))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(start: u64, end: u64, done: u64, active: bool) -> Piece {
        Piece {
            start,
            end,
            done,
            active,
            speed: 0,
            server: None,
            waiting: false,
        }
    }

    #[test]
    fn small_pieces_are_drawn_together() {
        let two = [piece(0, 60, 60, false), piece(60, 100, 10, true)];
        let drawn = parts(&two, 0.05);
        assert_eq!(drawn.len(), 2);
        assert_eq!((drawn[1].done, drawn[1].active), (0.25, true));
        let many: Vec<Piece> = (0..500)
            .map(|i| piece(i * 10, i * 10 + 10, if i < 250 { 10 } else { 0 }, i == 250))
            .collect();
        let drawn = parts(&many, 0.02);
        assert!((25..=60).contains(&drawn.len()), "{}", drawn.len());
        let done: f32 = drawn.iter().map(|p| p.done * p.weight).sum();
        assert!((done - 0.5).abs() < 0.001);
        assert!((drawn.iter().map(|p| p.weight).sum::<f32>() - 1.0).abs() < 0.001);
        assert_eq!(drawn.iter().filter(|p| p.active).count(), 1);
    }

    #[test]
    fn the_map() {
        let map = squares(&[piece(0, 50, 50, false), piece(50, 100, 15, true)], 100, 10);
        assert_eq!(map[4], (1.0, false));
        assert_eq!(map[5], (1.0, false));
        assert_eq!(map[6], (0.5, true));
        assert_eq!(map[7], (0.0, false));
        assert_eq!(squares(&[piece(0, 3, 3, false)], 3, 10).len(), 10);
    }
}
