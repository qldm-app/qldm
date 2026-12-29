//! Corrects timestamps at discontinuities.

/// All tracks get the same offset, so that audio and video stay synchronized.
pub struct Timeline {
    tracks: Vec<(f64, Option<f64>)>,
    last: f64,
    longest_gap: Option<f64>,
}

const STEP_BACK: f64 = 1.0;

impl Timeline {
    pub fn new(tracks: usize, longest_gap: Option<f64>) -> Timeline {
        Timeline {
            tracks: vec![(0.0, None); tracks],
            last: 0.0,
            longest_gap,
        }
    }

    pub fn shift(&mut self, track: usize, dts: f64, duration: f64) -> f64 {
        let fits = |shift: f64, expected: f64| {
            let off = dts + shift - expected;
            off > -STEP_BACK && self.longest_gap.is_none_or(|g| off < g)
        };
        let (mut shift, expected) = self.tracks[track];
        if let Some(expected) = expected
            && !fits(shift, expected)
        {
            shift = if fits(self.last, expected) {
                self.last
            } else {
                expected - dts
            };
            self.last = shift;
        }
        self.tracks[track] = (shift, Some(dts + shift + duration));
        shift
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_starts_anew() {
        let mut t = Timeline::new(2, Some(10.0));
        assert_eq!(t.shift(0, 100.0, 0.04), 0.0);
        assert_eq!(t.shift(1, 100.1, 0.02), 0.0);
        assert_eq!(t.shift(0, 105.0, 0.04), 0.0, "a gap");
        let step = t.shift(0, 2.0, 0.04);
        assert!((step - 103.04).abs() < 1e-9);
        t.shift(1, 100.12, 4.9);
        assert_eq!(t.shift(1, 2.1, 0.02), step);
    }
}
