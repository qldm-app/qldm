//! Data of the speed graph.

use std::collections::VecDeque;

pub const SPAN: f64 = 60.0;
pub const STEP: f64 = 0.5;
const KEPT: usize = (SPAN / STEP) as usize + 4;
const EASE: f32 = 0.42;

struct Band {
    id: i64,
    colour: usize,
    speeds: VecDeque<f32>,
    eased: [f32; 2],
}

#[derive(Default)]
pub struct Flow {
    times: VecDeque<f64>,
    bands: Vec<Band>,
    full: f32,
}

pub struct Shape {
    pub id: i64,
    pub colour: usize,
    pub x: Vec<f32>,
    pub top: Vec<f32>,
    pub bottom: Vec<f32>,
}

impl Shape {
    pub fn alone(&mut self, part: f32) {
        let thick = |s: &Shape, i: usize| s.bottom[i] - s.top[i];
        let most = (0..self.x.len()).map(|i| thick(self, i)).fold(1e-6_f32, f32::max);
        let first = (0..self.x.len()).find(|i| thick(self, *i) > most * 0.02).unwrap_or(0);
        let start = self.x.get(first.saturating_sub(1)).copied().unwrap_or(0.0).min(0.85);
        for i in 0..self.x.len() {
            let half = thick(self, i) / most * part / 2.0;
            (self.top[i], self.bottom[i]) = (-half, half);
            self.x[i] = ((self.x[i] - start) / (1.0 - start)).max(0.0);
        }
    }
}

impl Flow {
    pub fn measure(&mut self, now: f64, speeds: &[(i64, usize, u64)]) {
        for (id, colour, _) in speeds {
            match self.bands.iter_mut().find(|b| b.id == *id) {
                Some(band) => band.colour = *colour,
                None => self.bands.push(Band {
                    id: *id,
                    colour: *colour,
                    speeds: std::iter::repeat_n(0.0, self.times.len()).collect(),
                    eased: [0.0; 2],
                }),
            }
        }
        for band in &mut self.bands {
            let target = speeds.iter().find(|(id, ..)| *id == band.id).map_or(0, |(.., s)| *s) as f32;
            band.eased[0] += (target - band.eased[0]) * EASE;
            band.eased[1] += (band.eased[0] - band.eased[1]) * EASE;
            let last = band.speeds.back().copied().unwrap_or(0.0);
            let next = last + (band.eased[1] - last) * EASE;
            band.speeds
                .push_back(if target == 0.0 && next < 512.0 { 0.0 } else { next });
        }
        self.times.push_back(now);
        while self.times.len() > KEPT {
            self.times.pop_front();
            for band in &mut self.bands {
                band.speeds.pop_front();
            }
        }
        self.bands
            .retain(|b| b.speeds.iter().any(|s| *s > 0.0) || speeds.iter().any(|(id, ..)| *id == b.id));
        let highest = (0..self.times.len()).map(|i| self.total(i)).fold(0.0, f32::max);
        self.full += (highest - self.full) * if self.full == 0.0 { 1.0 } else { 0.12 };
    }

    fn total(&self, i: usize) -> f32 {
        self.bands.iter().map(|b| b.speeds[i]).sum()
    }

    pub fn is_still(&self) -> bool {
        self.bands.is_empty()
    }

    pub fn full(&self, limit: u32) -> f32 {
        let limit = limit as f32;
        if limit > 0.0 && self.full > limit * 0.4 {
            self.full.max(limit * 1.08)
        } else {
            self.full
        }
        .max(1.0)
    }

    pub fn shapes(&self, now: f64, limit: u32) -> Vec<Shape> {
        let (full, n) = (self.full(limit), self.times.len());
        if n < 2 {
            return Vec::new();
        }
        let edge = (now - STEP).clamp(self.times[0], self.times[n - 1]);
        let last = self.times.partition_point(|t| *t < edge).clamp(1, n - 1);
        let part = ((edge - self.times[last - 1]) / (self.times[last] - self.times[last - 1]).max(1e-6)) as f32;
        let at = |band: &Band, i: usize| {
            if i < last {
                band.speeds[i]
            } else {
                band.speeds[last - 1] + (band.speeds[last] - band.speeds[last - 1]) * part
            }
        };
        let first = self
            .times
            .partition_point(|t| *t < edge - SPAN)
            .saturating_sub(1)
            .min(last - 1);
        let x: Vec<f32> = (first..=last)
            .map(|i| (1.0 - (edge - if i < last { self.times[i] } else { edge }) / SPAN).max(0.0) as f32)
            .collect();
        let mut base: Vec<f32> = (first..=last)
            .map(|i| -self.bands.iter().map(|b| at(b, i)).sum::<f32>() / full / 2.0)
            .collect();
        let shape = |band: &Band| {
            let top = base.clone();
            base.iter_mut()
                .zip(first..=last)
                .for_each(|(b, i)| *b += at(band, i) / full);
            Shape {
                id: band.id,
                colour: band.colour,
                x: x.clone(),
                top,
                bottom: base.clone(),
            }
        };
        self.bands.iter().map(shape).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(flow: &mut Flow, from: usize, steps: usize, speeds: &[(i64, usize, u64)]) -> f64 {
        (from..from + steps).for_each(|i| flow.measure(i as f64 * STEP, speeds));
        (from + steps) as f64 * STEP
    }

    #[test]
    fn bands_lie_on_each_other_and_are_as_thick_as_their_share() {
        let mut flow = Flow::default();
        let now = run(&mut flow, 0, 200, &[(1, 0, 3_000_000), (2, 1, 1_000_000)]);
        let shapes = flow.shapes(now, 0);
        assert_eq!(shapes.len(), 2);
        let end = shapes[0].x.len() - 1;
        assert_eq!(shapes[0].bottom, shapes[1].top);
        let thick = |s: &Shape| s.bottom[end] - s.top[end];
        assert!((thick(&shapes[0]) / thick(&shapes[1]) - 3.0).abs() < 0.01);
        assert!(
            (shapes[0].top[end] + shapes[1].bottom[end]).abs() < 1e-4,
            "around the middle"
        );
        assert_eq!((shapes[0].x[end], shapes[0].x[0]), (1.0, 0.0));
    }

    #[test]
    fn one_alone_fills_the_width() {
        let mut flow = Flow::default();
        run(&mut flow, 0, 100, &[(1, 0, 3_000_000)]);
        let now = run(&mut flow, 100, 60, &[(1, 0, 3_000_000), (2, 1, 1_000_000)]);
        let mut shape = flow.shapes(now, 0).pop().unwrap();
        shape.alone(0.3);
        let end = shape.x.len() - 1;
        assert_eq!((shape.x[end], shape.x[0]), (1.0, 0.0));
        assert!((shape.bottom[end] - 0.15).abs() < 0.01 && shape.top[end] == -shape.bottom[end]);
        let begins = shape.x.iter().zip(&shape.bottom).find(|(_, b)| **b > 0.01).unwrap();
        assert!(*begins.0 < 0.1, "{}", begins.0);
    }

    #[test]
    fn a_new_band_opens_softly_and_an_ended_one_leaves() {
        let mut flow = Flow::default();
        run(&mut flow, 0, 60, &[(1, 0, 1_000_000)]);
        flow.measure(30.0, &[(1, 0, 1_000_000), (2, 1, 1_000_000)]);
        assert!(flow.bands[1].speeds.back().unwrap() < &150_000.0);
        assert_eq!(flow.bands[1].speeds.len(), flow.times.len());
        run(&mut flow, 61, 80, &[(1, 0, 1_000_000)]);
        assert_eq!(flow.bands.len(), 2, "still in the picture");
        run(&mut flow, 141, 100, &[(1, 0, 1_000_000)]);
        assert_eq!(flow.bands.len(), 1);
        run(&mut flow, 241, 200, &[]);
        assert!(flow.is_still() && flow.shapes(300.0, 0).is_empty());
    }

    #[test]
    fn it_moves_without_jumps() {
        let mut flow = Flow::default();
        let mut last: Option<f32> = None;
        for i in 0..400 {
            let speed = if (i / 37) % 2 == 0 { 4_000_000 } else { 500_000 };
            flow.measure(i as f64 * STEP, &[(1, 0, speed)]);
            for part in 0..5 {
                let shapes = flow.shapes((i as f64 + part as f64 / 5.0) * STEP, 0);
                let Some(shape) = shapes.first() else { continue };
                assert!(shape.x.is_sorted());
                let thick = (shape.bottom.last().unwrap() - shape.top.last().unwrap()) * flow.full(0) / 4e6;
                if let Some(last) = last.replace(thick).filter(|_| i > 5) {
                    assert!((last - thick).abs() < 0.07, "{last} {thick} at {i}");
                }
            }
        }
    }

    #[test]
    fn a_limit_is_within_the_picture_when_it_matters() {
        let mut flow = Flow::default();
        run(&mut flow, 0, 100, &[(1, 0, 2_000_000)]);
        assert!(flow.full(2_100_000) > 2_100_000.0);
        assert!(flow.full(900_000_000) < 2_100_000.0);
    }
}
