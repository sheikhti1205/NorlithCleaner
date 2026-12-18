//! Deterministic preview series for metrics that have no real source yet.
//!
//! The numbers come from a fixed algorithm seeded by the caller, so the same spec draws the
//! same line on every run and every machine. Every series is marked `Provenance::Preview`;
//! nothing here is written to history and nothing here may be shown as a live reading.

use crate::metrics::{MetricId, MetricUnit, Series, SeriesPoint};

/// SplitMix64, a small generator with a long period and no state beyond one word. It is
/// spelled out here rather than taken from a crate so a preview line cannot change when a
/// dependency does.
struct PreviewRng {
    state: u64,
}

impl PreviewRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    /// A fraction in [0, 1). 53 bits is the most an f64 holds exactly.
    fn next_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / 9_007_199_254_740_992.0
    }
}

/// Everything needed to draw one preview series.
///
/// Bounds are swapped when given the wrong way round, and a bound that is not a finite number
/// draws nothing, so a spec always produces a series inside its range or an empty one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewSpec {
    pub metric: MetricId,
    pub unit: MetricUnit,
    pub min: f64,
    pub max: f64,
    pub points: usize,
    pub seed: u64,
    pub start_at: i64,
    pub step_seconds: i64,
    /// How much of the previous sample carries over, from 0 to 1. Larger is smoother.
    pub smoothness: f64,
    /// How strongly a slow oscillation shapes the line, from 0 to 1.
    pub wave: f64,
}

impl PreviewSpec {
    pub const DEFAULT_SEED: u64 = 1;
    pub const DEFAULT_START_AT: i64 = 0;
    pub const DEFAULT_STEP_SECONDS: i64 = 1;
    pub const DEFAULT_SMOOTHNESS: f64 = 0.7;
    pub const DEFAULT_WAVE: f64 = 0.35;

    pub fn new(metric: MetricId, unit: MetricUnit, min: f64, max: f64, points: usize) -> Self {
        Self {
            metric,
            unit,
            min,
            max,
            points,
            seed: Self::DEFAULT_SEED,
            start_at: Self::DEFAULT_START_AT,
            step_seconds: Self::DEFAULT_STEP_SECONDS,
            smoothness: Self::DEFAULT_SMOOTHNESS,
            wave: Self::DEFAULT_WAVE,
        }
    }

    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    pub fn with_start_at(mut self, start_at: i64) -> Self {
        self.start_at = start_at;
        self
    }

    pub fn with_step_seconds(mut self, step_seconds: i64) -> Self {
        self.step_seconds = step_seconds;
        self
    }

    pub fn with_smoothness(mut self, smoothness: f64) -> Self {
        self.smoothness = smoothness;
        self
    }

    pub fn with_wave(mut self, wave: f64) -> Self {
        self.wave = wave;
        self
    }

    /// Draws the series. A sample is a mean-reverting random walk inside the bounds, shaped
    /// by one slow oscillation so the line reads like a reading rather than noise.
    pub fn series(&self) -> Series {
        let (low, high) = if self.min <= self.max {
            (self.min, self.max)
        } else {
            (self.max, self.min)
        };

        if self.points == 0 || !low.is_finite() || !high.is_finite() {
            return Series::preview(self.metric, self.unit, Vec::new());
        }

        let span = high - low;
        let smoothness = if self.smoothness.is_finite() {
            self.smoothness.clamp(0.0, 0.95)
        } else {
            Self::DEFAULT_SMOOTHNESS
        };
        let wave = if self.wave.is_finite() {
            self.wave.clamp(0.0, 1.0)
        } else {
            Self::DEFAULT_WAVE
        };
        let step = self.step_seconds.max(1);

        let mut rng = PreviewRng::new(self.seed);
        let mut position = 0.5;
        let mut points = Vec::with_capacity(self.points);

        for index in 0..self.points {
            let noise = rng.next_unit() - 0.5;
            let drift = noise * (1.0 - smoothness) * 0.6;
            let pull = (0.5 - position) * 0.08;
            position = (position + drift + pull).clamp(0.0, 1.0);

            let phase = index as f64 / self.points as f64;
            // Two cycles of a triangle wave, which is exact arithmetic rather than a call
            // into the platform's maths library.
            let oscillation = 4.0 * ((phase * 2.0).fract() - 0.5).abs() - 1.0;
            let unit_position = (position + wave * 0.15 * oscillation).clamp(0.0, 1.0);

            points.push(SeriesPoint {
                at: self.start_at + index as i64 * step,
                value: (low + unit_position * span).clamp(low, high),
            });
        }

        Series::preview(self.metric, self.unit, points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Provenance;

    #[test]
    fn the_same_spec_draws_the_same_line_every_time() {
        let spec = PreviewSpec::new(MetricId("gpu.usage"), MetricUnit::Percent, 5.0, 95.0, 48)
            .with_seed(12);
        assert_eq!(spec.series(), spec.series());
    }

    #[test]
    fn a_different_seed_draws_a_different_line() {
        let first = PreviewSpec::new(MetricId("gpu.usage"), MetricUnit::Percent, 5.0, 95.0, 48)
            .with_seed(1)
            .series();
        let second = PreviewSpec::new(MetricId("gpu.usage"), MetricUnit::Percent, 5.0, 95.0, 48)
            .with_seed(2)
            .series();
        assert_ne!(first, second);
    }

    #[test]
    fn every_preview_value_stays_inside_the_bounds_and_is_finite() {
        let spec = PreviewSpec::new(
            MetricId("disk.read"),
            MetricUnit::BytesPerSecond,
            1_000.0,
            9_000_000.0,
            120,
        )
        .with_seed(99);
        let series = spec.series();

        assert_eq!(series.len(), 120);
        for point in &series.points {
            assert!(point.value.is_finite());
            assert!(
                point.value >= spec.min,
                "{} is below {}",
                point.value,
                spec.min
            );
            assert!(
                point.value <= spec.max,
                "{} is above {}",
                point.value,
                spec.max
            );
        }
    }

    #[test]
    fn a_preview_series_is_always_marked_preview() {
        let series =
            PreviewSpec::new(MetricId("cpu.total"), MetricUnit::Percent, 0.0, 100.0, 10).series();
        assert_eq!(series.provenance, Provenance::Preview);
        assert!(!series.provenance.is_live());
    }

    #[test]
    fn the_points_are_evenly_spaced_from_the_start() {
        let series = PreviewSpec::new(MetricId("cpu.total"), MetricUnit::Percent, 0.0, 100.0, 6)
            .with_start_at(1_700_000_000)
            .with_step_seconds(60)
            .series();

        let times: Vec<i64> = series.points.iter().map(|point| point.at).collect();
        assert_eq!(
            times,
            vec![
                1_700_000_000,
                1_700_000_060,
                1_700_000_120,
                1_700_000_180,
                1_700_000_240,
                1_700_000_300
            ]
        );
    }

    #[test]
    fn no_points_draws_nothing_but_stays_a_preview() {
        let series =
            PreviewSpec::new(MetricId("cpu.total"), MetricUnit::Percent, 0.0, 100.0, 0).series();
        assert!(series.is_empty());
        assert_eq!(series.provenance, Provenance::Preview);
    }

    #[test]
    fn bounds_given_the_wrong_way_round_are_put_in_order() {
        let spec = PreviewSpec::new(MetricId("cpu.total"), MetricUnit::Percent, 90.0, 10.0, 32);
        for point in &spec.series().points {
            assert!((10.0..=90.0).contains(&point.value));
        }
    }

    #[test]
    fn a_bound_that_is_not_a_number_draws_nothing() {
        let series = PreviewSpec::new(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            f64::NAN,
            100.0,
            10,
        )
        .series();
        assert!(series.is_empty());
        assert_eq!(series.provenance, Provenance::Preview);
    }

    #[test]
    fn smoothness_and_wave_outside_their_range_still_stay_bounded() {
        let spec = PreviewSpec::new(MetricId("cpu.total"), MetricUnit::Percent, 0.0, 100.0, 64)
            .with_smoothness(5.0)
            .with_wave(-3.0);

        for point in &spec.series().points {
            assert!(point.value.is_finite());
            assert!((0.0..=100.0).contains(&point.value));
        }
    }

    #[test]
    fn the_generator_repeats_itself_for_the_same_seed() {
        let mut first = PreviewRng::new(7);
        let mut second = PreviewRng::new(7);
        for _ in 0..8 {
            assert_eq!(first.next_u64(), second.next_u64());
        }

        let mut seven = PreviewRng::new(7);
        let mut eight = PreviewRng::new(8);
        assert_ne!(seven.next_u64(), eight.next_u64());
    }

    #[test]
    fn a_unit_sample_is_a_fraction() {
        let mut rng = PreviewRng::new(3);
        for _ in 0..16 {
            let value = rng.next_unit();
            assert!((0.0..1.0).contains(&value));
        }
    }
}
