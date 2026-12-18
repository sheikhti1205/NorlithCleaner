//! Smoothed battery remaining-time estimate. Pure and deterministic: samples
//! carry their own timestamps, so nothing here reads a clock or touches Windows.
//!
//! Every available result is labelled `Estimate`. Values that cannot be
//! estimated return no minutes with a reason instead of a guessed number.

use std::collections::VecDeque;

use crate::metrics::Provenance;

/// Drain rates above this many percent points per hour are rejected as bad
/// readings; draining a whole battery within an hour is outside the useful range.
pub const MAX_DRAIN_PERCENT_PER_HOUR: f64 = 100.0;
/// A rate this many times away from the current average is treated as an outlier.
pub const RATE_OUTLIER_FACTOR: f64 = 3.0;
/// How many accepted rates form the smoothing window.
pub const SMOOTHING_WINDOW: usize = 5;
/// A gap longer than this makes earlier rates stale and clears the window.
pub const STALE_SAMPLE_SECONDS: f64 = 120.0;

const REASON_STALE: &str = "The battery reading is stale or out of order.";
const REASON_NO_BATTERY: &str = "No battery is present or its charge level is unknown.";
const REASON_OUT_OF_RANGE: &str = "The battery charge level is out of range.";
const REASON_FULL: &str = "The battery is full.";
const REASON_AC_CHARGING: &str = "The battery is charging on AC power.";
const REASON_AC: &str = "AC power is connected.";
const REASON_CHARGING: &str = "The battery is charging.";
const REASON_NO_RATE: &str = "The battery drain rate is not available yet.";

/// One battery observation. Timestamps are the caller's clock in seconds and only
/// differences between them are used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatterySample {
    pub observed_at: f64,
    pub ac_online: bool,
    pub charging: bool,
    /// Charge level in percent, 0..=100, or None when no battery is present.
    pub percent: Option<f64>,
    /// Discharge rate in percent points per hour, if known.
    pub rate_percent_per_hour: Option<f64>,
    /// Windows' own remaining-minutes reading, used when no drain rate is usable.
    pub raw_remaining_minutes: Option<f64>,
}

/// The labelled result of one observation.
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryEstimate {
    /// Whole minutes, rounded to the nearest minute and never negative.
    pub minutes: Option<u32>,
    pub provenance: Provenance,
    /// Why no estimate exists; None when minutes is present.
    pub reason: Option<String>,
}

impl BatteryEstimate {
    fn available(minutes: u32) -> Self {
        Self {
            minutes: Some(minutes),
            provenance: Provenance::Estimate,
            reason: None,
        }
    }

    fn unavailable(reason: &str) -> Self {
        Self {
            minutes: None,
            provenance: Provenance::Unavailable,
            reason: Some(reason.to_string()),
        }
    }

    pub fn is_available(&self) -> bool {
        self.minutes.is_some()
    }

    /// The provenance word for display: "Estimate" or "Unavailable".
    pub fn label(&self) -> &'static str {
        self.provenance.name()
    }
}

/// Sliding-window smoother for discharge rates. AC and charging observations
/// produce no estimate and clear the window, because no drain is happening.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BatteryEstimator {
    window: VecDeque<f64>,
    last_observed_at: Option<f64>,
}

impl BatteryEstimator {
    pub fn new() -> Self {
        Self {
            window: VecDeque::with_capacity(SMOOTHING_WINDOW),
            last_observed_at: None,
        }
    }

    pub fn reset(&mut self) {
        self.window.clear();
        self.last_observed_at = None;
    }

    /// The current smoothed rate, in percent points per hour, if any rate is accepted.
    pub fn smoothed_rate_percent_per_hour(&self) -> Option<f64> {
        if self.window.is_empty() {
            return None;
        }
        let total: f64 = self.window.iter().sum();
        Some(total / self.window.len() as f64)
    }

    /// Adds one observation and returns the labelled estimate or reason.
    pub fn observe(&mut self, sample: BatterySample) -> BatteryEstimate {
        if !sample.observed_at.is_finite() {
            return BatteryEstimate::unavailable(REASON_STALE);
        }
        if let Some(previous) = self.last_observed_at {
            let elapsed = sample.observed_at - previous;
            if !elapsed.is_finite() || elapsed <= 0.0 {
                return BatteryEstimate::unavailable(REASON_STALE);
            }
            if elapsed > STALE_SAMPLE_SECONDS {
                self.window.clear();
            }
        }
        self.last_observed_at = Some(sample.observed_at);

        let Some(percent) = sample.percent else {
            self.window.clear();
            return BatteryEstimate::unavailable(REASON_NO_BATTERY);
        };
        if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
            self.window.clear();
            return BatteryEstimate::unavailable(REASON_OUT_OF_RANGE);
        }
        if percent >= 100.0 {
            self.window.clear();
            return BatteryEstimate::unavailable(REASON_FULL);
        }
        if sample.ac_online {
            self.window.clear();
            let reason = if sample.charging {
                REASON_AC_CHARGING
            } else {
                REASON_AC
            };
            return BatteryEstimate::unavailable(reason);
        }
        if sample.charging {
            self.window.clear();
            return BatteryEstimate::unavailable(REASON_CHARGING);
        }
        if percent <= 0.0 {
            return BatteryEstimate::available(0);
        }

        if let Some(rate) = sample.rate_percent_per_hour {
            if valid_rate(rate) && !self.is_outlier(rate) {
                self.window.push_back(rate);
                while self.window.len() > SMOOTHING_WINDOW {
                    self.window.pop_front();
                }
            }
        }

        if let Some(rate) = self.smoothed_rate_percent_per_hour() {
            if rate.is_finite() && rate > 0.0 {
                let minutes = percent / rate * 60.0;
                if minutes.is_finite() {
                    return BatteryEstimate::available(clamp_minutes(minutes));
                }
            }
        }

        if let Some(raw) = sample.raw_remaining_minutes {
            if raw.is_finite() {
                return BatteryEstimate::available(clamp_minutes(raw));
            }
        }

        BatteryEstimate::unavailable(REASON_NO_RATE)
    }

    fn is_outlier(&self, rate: f64) -> bool {
        match self.smoothed_rate_percent_per_hour() {
            Some(average) => {
                rate > average * RATE_OUTLIER_FACTOR || rate < average / RATE_OUTLIER_FACTOR
            }
            None => false,
        }
    }
}

fn valid_rate(rate: f64) -> bool {
    rate.is_finite() && rate > 0.0 && rate <= MAX_DRAIN_PERCENT_PER_HOUR
}

fn clamp_minutes(minutes: f64) -> u32 {
    if !minutes.is_finite() || minutes <= 0.0 {
        return 0;
    }
    let rounded = minutes.round();
    if rounded >= u32::MAX as f64 {
        u32::MAX
    } else {
        rounded as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery_sample(observed_at: f64, percent: f64, rate: f64) -> BatterySample {
        BatterySample {
            observed_at,
            ac_online: false,
            charging: false,
            percent: Some(percent),
            rate_percent_per_hour: Some(rate),
            raw_remaining_minutes: None,
        }
    }

    fn raw_only_sample(observed_at: f64, percent: f64, raw: Option<f64>) -> BatterySample {
        BatterySample {
            observed_at,
            ac_online: false,
            charging: false,
            percent: Some(percent),
            rate_percent_per_hour: None,
            raw_remaining_minutes: raw,
        }
    }

    #[test]
    fn valid_drain_rate_produces_a_labelled_estimate() {
        let mut estimator = BatteryEstimator::new();
        let estimate = estimator.observe(battery_sample(0.0, 50.0, 25.0));

        assert_eq!(estimate.minutes, Some(120));
        assert_eq!(estimate.provenance, Provenance::Estimate);
        assert_eq!(estimate.reason, None);
        assert!(estimate.is_available());
        assert_eq!(estimate.label(), "Estimate");
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(25.0));
    }

    #[test]
    fn whole_minutes_are_rounded_and_clamped() {
        let mut rate_rounding = BatteryEstimator::new();
        let estimate = rate_rounding.observe(battery_sample(0.0, 50.0, 45.0));
        assert_eq!(estimate.minutes, Some(67));

        let mut tiny_rate = BatteryEstimator::new();
        assert_eq!(
            tiny_rate.observe(battery_sample(0.0, 0.4, 60.0)).minutes,
            Some(0)
        );

        let raw_rounding = raw_only_sample(0.0, 50.0, Some(42.6));
        assert_eq!(
            BatteryEstimator::new().observe(raw_rounding).minutes,
            Some(43)
        );

        let tiny_raw = raw_only_sample(0.0, 50.0, Some(0.4));
        assert_eq!(
            BatteryEstimator::new().observe(tiny_raw).minutes,
            Some(0)
        );

        let negative_raw = raw_only_sample(0.0, 50.0, Some(-12.4));
        assert_eq!(
            BatteryEstimator::new().observe(negative_raw).minutes,
            Some(0)
        );

        let huge_raw = raw_only_sample(0.0, 50.0, Some(1.0e20));
        assert_eq!(
            BatteryEstimator::new().observe(huge_raw).minutes,
            Some(u32::MAX)
        );
    }

    #[test]
    fn ac_power_and_charging_are_unavailable_and_clear_the_window() {
        let mut estimator = BatteryEstimator::new();
        estimator.observe(battery_sample(0.0, 50.0, 20.0));
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(20.0));

        let mut on_ac = battery_sample(10.0, 50.0, 20.0);
        on_ac.ac_online = true;
        let estimate = estimator.observe(on_ac);
        assert_eq!(estimate.minutes, None);
        assert_eq!(estimate.provenance, Provenance::Unavailable);
        assert_eq!(estimate.reason.as_deref(), Some("AC power is connected."));
        assert!(!estimate.is_available());
        assert_eq!(estimate.label(), "Unavailable");
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);

        let mut on_ac_charging = battery_sample(20.0, 50.0, 20.0);
        on_ac_charging.ac_online = true;
        on_ac_charging.charging = true;
        let estimate = estimator.observe(on_ac_charging);
        assert_eq!(
            estimate.reason.as_deref(),
            Some("The battery is charging on AC power.")
        );
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);

        let mut charging = battery_sample(30.0, 50.0, 20.0);
        charging.charging = true;
        let estimate = estimator.observe(charging);
        assert_eq!(estimate.reason.as_deref(), Some("The battery is charging."));
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);
    }

    #[test]
    fn missing_invalid_and_full_battery_states_are_unavailable() {
        let mut estimator = BatteryEstimator::new();
        estimator.observe(battery_sample(0.0, 50.0, 20.0));

        let mut no_battery = battery_sample(10.0, 50.0, 20.0);
        no_battery.percent = None;
        let estimate = estimator.observe(no_battery);
        assert_eq!(estimate.minutes, None);
        assert_eq!(
            estimate.reason.as_deref(),
            Some("No battery is present or its charge level is unknown.")
        );
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);

        for (index, percent) in [f64::NAN, f64::INFINITY, -1.0, 100.5]
            .into_iter()
            .enumerate()
        {
            let estimate = estimator.observe(battery_sample(20.0 + index as f64, percent, 20.0));
            assert_eq!(estimate.minutes, None);
            assert_eq!(estimate.provenance, Provenance::Unavailable);
            assert_eq!(
                estimate.reason.as_deref(),
                Some("The battery charge level is out of range.")
            );
        }

        let full = estimator.observe(battery_sample(30.0, 100.0, 20.0));
        assert_eq!(full.minutes, None);
        assert_eq!(full.reason.as_deref(), Some("The battery is full."));

        let empty = estimator.observe(battery_sample(40.0, 0.0, 20.0));
        assert_eq!(empty.minutes, Some(0));
        assert_eq!(empty.provenance, Provenance::Estimate);
    }

    #[test]
    fn smoothing_averages_the_window_and_keeps_only_the_latest_rates() {
        let mut estimator = BatteryEstimator::new();
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);

        assert_eq!(
            estimator.observe(battery_sample(0.0, 50.0, 12.0)).minutes,
            Some(250)
        );
        assert_eq!(
            estimator.observe(battery_sample(10.0, 48.0, 12.0)).minutes,
            Some(240)
        );
        assert_eq!(
            estimator.observe(battery_sample(20.0, 42.0, 18.0)).minutes,
            Some(180)
        );
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(14.0));

        let mut capped = BatteryEstimator::new();
        for (index, rate) in [10.0, 15.0, 20.0, 25.0, 30.0].into_iter().enumerate() {
            capped.observe(battery_sample(index as f64 * 10.0, 50.0, rate));
        }
        assert_eq!(capped.smoothed_rate_percent_per_hour(), Some(20.0));

        let estimate = capped.observe(battery_sample(50.0, 50.0, 35.0));
        assert_eq!(capped.smoothed_rate_percent_per_hour(), Some(25.0));
        assert_eq!(estimate.minutes, Some(120));
    }

    #[test]
    fn outlier_rates_are_rejected_without_changing_the_smoothed_rate() {
        let mut estimator = BatteryEstimator::new();
        assert_eq!(
            estimator.observe(battery_sample(0.0, 50.0, 20.0)).minutes,
            Some(150)
        );

        let high = estimator.observe(battery_sample(10.0, 50.0, 100.0));
        assert_eq!(high.minutes, Some(150));
        assert_eq!(high.provenance, Provenance::Estimate);
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(20.0));

        let low = estimator.observe(battery_sample(20.0, 50.0, 5.0));
        assert_eq!(low.minutes, Some(150));
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(20.0));
    }

    #[test]
    fn invalid_rate_falls_back_to_raw_remaining_minutes() {
        for bad_rate in [0.0, -5.0, f64::NAN, f64::INFINITY, 150.0] {
            let mut estimator = BatteryEstimator::new();
            let mut sample = battery_sample(0.0, 30.0, bad_rate);
            sample.raw_remaining_minutes = Some(88.0);
            let estimate = estimator.observe(sample);
            assert_eq!(estimate.minutes, Some(88));
            assert_eq!(estimate.provenance, Provenance::Estimate);
            assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);
        }

        let missing = raw_only_sample(0.0, 30.0, None);
        let estimate = BatteryEstimator::new().observe(missing);
        assert_eq!(estimate.minutes, None);
        assert_eq!(estimate.provenance, Provenance::Unavailable);
        assert_eq!(
            estimate.reason.as_deref(),
            Some("The battery drain rate is not available yet.")
        );

        let nan_raw = raw_only_sample(0.0, 30.0, Some(f64::NAN));
        let estimate = BatteryEstimator::new().observe(nan_raw);
        assert_eq!(estimate.minutes, None);
        assert_eq!(
            estimate.reason.as_deref(),
            Some("The battery drain rate is not available yet.")
        );

        let mut valid_with_raw = battery_sample(0.0, 60.0, 20.0);
        valid_with_raw.raw_remaining_minutes = Some(999.0);
        assert_eq!(
            BatteryEstimator::new().observe(valid_with_raw).minutes,
            Some(180)
        );
    }

    #[test]
    fn stale_and_out_of_order_observations_keep_the_existing_state() {
        let mut estimator = BatteryEstimator::new();
        assert_eq!(
            estimator.observe(battery_sample(0.0, 50.0, 20.0)).minutes,
            Some(150)
        );

        let rejected = [
            battery_sample(0.0, 50.0, 55.0),
            battery_sample(-5.0, 50.0, 55.0),
            battery_sample(f64::NAN, 50.0, 55.0),
            battery_sample(f64::INFINITY, 50.0, 55.0),
        ];
        for sample in rejected {
            let estimate = estimator.observe(sample);
            assert_eq!(estimate.minutes, None);
            assert_eq!(estimate.provenance, Provenance::Unavailable);
            assert_eq!(
                estimate.reason.as_deref(),
                Some("The battery reading is stale or out of order.")
            );
            assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(20.0));
        }

        let mut extreme = BatteryEstimator::new();
        assert_eq!(
            extreme
                .observe(battery_sample(-f64::MAX, 50.0, 20.0))
                .minutes,
            Some(150)
        );
        let overflow = extreme.observe(battery_sample(f64::MAX, 50.0, 15.0));
        assert_eq!(overflow.minutes, None);
        assert_eq!(
            overflow.reason.as_deref(),
            Some("The battery reading is stale or out of order.")
        );
        assert_eq!(extreme.smoothed_rate_percent_per_hour(), Some(20.0));

        assert_eq!(
            estimator.observe(battery_sample(10.0, 50.0, 40.0)).minutes,
            Some(100)
        );
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(30.0));

        assert_eq!(
            estimator.observe(battery_sample(131.0, 50.0, 60.0)).minutes,
            Some(50)
        );
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(60.0));
    }

    #[test]
    fn reset_clears_the_window_and_the_last_timestamp() {
        let mut estimator = BatteryEstimator::new();
        assert_eq!(estimator, BatteryEstimator::default());

        estimator.observe(battery_sample(0.0, 50.0, 20.0));
        estimator.observe(battery_sample(10.0, 50.0, 30.0));
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), Some(25.0));

        estimator.reset();
        assert_eq!(estimator.smoothed_rate_percent_per_hour(), None);
        assert_eq!(estimator, BatteryEstimator::new());

        assert_eq!(
            estimator.observe(battery_sample(0.0, 60.0, 20.0)).minutes,
            Some(180)
        );
    }

    #[test]
    fn the_same_sample_sequence_is_deterministic() {
        let sequence = [
            battery_sample(0.0, 80.0, 10.0),
            battery_sample(10.0, 75.0, 12.0),
            battery_sample(20.0, 70.0, 14.0),
        ];
        let mut first = BatteryEstimator::new();
        let mut second = BatteryEstimator::new();
        let first_results: Vec<BatteryEstimate> = sequence
            .iter()
            .map(|sample| first.observe(*sample))
            .collect();
        let second_results: Vec<BatteryEstimate> = sequence
            .iter()
            .map(|sample| second.observe(*sample))
            .collect();

        assert_eq!(first_results, second_results);
        assert_eq!(first_results.len(), 3);
        assert!(first_results.iter().all(BatteryEstimate::is_available));
        assert_eq!(first, second);
    }
}
