//! Pure local history of live samples: bounded raw samples and rollups, range
//! queries, lifetime totals, clear rules and a versioned JSON snapshot.
//!
//! Nothing here touches files or the system clock; the store layer owns reading
//! and writing the JSON text. Only live samples enter history, so preview and
//! estimated values can never be shown or exported as measurements.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{json, Map, Value};

use crate::metrics::{Provenance, Range};

/// Version written in the JSON document.
pub const HISTORY_SCHEMA_VERSION: u32 = 1;

/// Raw samples are kept for this recent window, in seconds.
pub const RAW_RETENTION_SECONDS: i64 = 10 * 60;
/// Hard cap on raw points per metric, bounding memory when samples arrive quickly.
pub const RAW_RETENTION_MAX_SAMPLES: usize = 1200;

pub const MINUTE_BUCKET_SECONDS: i64 = 60;
pub const HOUR_BUCKET_SECONDS: i64 = 60 * 60;
pub const DAY_BUCKET_SECONDS: i64 = 24 * 60 * 60;

/// Minute rollups cover the recent days.
pub const MINUTE_RETENTION_SECONDS: i64 = 3 * 24 * HOUR_BUCKET_SECONDS;
/// Hourly rollups cover the recent weeks.
pub const HOURLY_RETENTION_SECONDS: i64 = 42 * 24 * HOUR_BUCKET_SECONDS;

pub const MAX_MINUTE_BUCKETS: usize =
    (MINUTE_RETENTION_SECONDS / MINUTE_BUCKET_SECONDS) as usize + 1;
pub const MAX_HOURLY_BUCKETS: usize = (HOURLY_RETENTION_SECONDS / HOUR_BUCKET_SECONDS) as usize + 1;

const DAY_RANGE_SECONDS: i64 = 24 * HOUR_BUCKET_SECONDS;
const WEEK_RANGE_SECONDS: i64 = 7 * DAY_RANGE_SECONDS;
const MONTH_RANGE_SECONDS: i64 = 30 * DAY_RANGE_SECONDS;

/// Longest span a Lifetime chart shows; daily rollups and lifetime totals keep
/// older data until Clear.
pub const CHART_LIFETIME_MAX_SECONDS: i64 = 365 * DAY_RANGE_SECONDS;

/// Hard maximum number of buckets a chart query may return. Display buckets
/// are widened when a window would need more, so every presentation plots the
/// same bounded bins.
pub const CHART_MAX_BUCKETS: usize = 180;

/// Smallest chart bucket width, matching the one-second raw sample resolution.
pub const CHART_MIN_BUCKET_SECONDS: i64 = 1;

/// Why a history JSON document could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryError {
    MalformedJson(String),
    InvalidDocument(String),
    UnsupportedVersion(i64),
    Serialize(String),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HistoryError::MalformedJson(message) => {
                write!(formatter, "The history is not valid JSON: {message}")
            }
            HistoryError::InvalidDocument(message) => formatter.write_str(message),
            HistoryError::UnsupportedVersion(version) => {
                write!(
                    formatter,
                    "The history schema version {version} is not supported."
                )
            }
            HistoryError::Serialize(message) => {
                write!(formatter, "The history could not be written: {message}")
            }
        }
    }
}

impl std::error::Error for HistoryError {}

/// One live reading offered to history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistorySample {
    pub at: i64,
    pub metric: String,
    pub unit: String,
    pub value: f64,
    pub provenance: Provenance,
}

impl HistorySample {
    /// A sample measured live now. The provenance starts as Live and is checked
    /// again by `History::record`, which refuses anything else.
    pub fn live(at: i64, metric: impl Into<String>, unit: impl Into<String>, value: f64) -> Self {
        Self {
            at,
            metric: metric.into(),
            unit: unit.into(),
            value,
            provenance: Provenance::Live,
        }
    }
}

/// Aggregated statistics for a bucket, or for a lifetime total.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RollupAggregate {
    pub count: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
    pub last: f64,
}

impl RollupAggregate {
    pub const EMPTY: RollupAggregate = RollupAggregate {
        count: 0,
        sum: 0.0,
        min: 0.0,
        max: 0.0,
        last: 0.0,
    };

    pub fn single(value: f64) -> Self {
        Self {
            count: 1,
            sum: value,
            min: value,
            max: value,
            last: value,
        }
    }

    pub fn push(&mut self, value: f64) {
        if self.count == 0 {
            *self = Self::single(value);
            return;
        }
        self.count += 1;
        self.sum += value;
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }
        self.last = value;
    }

    /// Adds `other` after this aggregate's data.
    pub fn merge(&mut self, other: &RollupAggregate) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = *other;
            return;
        }
        self.count += other.count;
        self.sum += other.sum;
        if other.min < self.min {
            self.min = other.min;
        }
        if other.max > self.max {
            self.max = other.max;
        }
        self.last = other.last;
    }

    pub fn average(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum / self.count as f64
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn is_valid(&self) -> bool {
        self.count > 0
            && self.sum.is_finite()
            && self.min.is_finite()
            && self.max.is_finite()
            && self.last.is_finite()
            && self.min <= self.max
    }

    fn to_value(&self) -> Value {
        json!({
            "count": self.count,
            "sum": self.sum,
            "min": self.min,
            "max": self.max,
            "last": self.last,
        })
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let count = object.get("count")?.as_u64()?;
        if count == 0 {
            return None;
        }
        let sum = finite_number(object.get("sum")?)?;
        let min = finite_number(object.get("min")?)?;
        let max = finite_number(object.get("max")?)?;
        let last = finite_number(object.get("last")?)?;
        if min > max {
            return None;
        }
        Some(Self {
            count,
            sum,
            min,
            max,
            last,
        })
    }
}

impl Default for RollupAggregate {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// One rollup bucket and the time its bucket starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RollupBucket {
    pub at: i64,
    pub aggregate: RollupAggregate,
}

impl RollupBucket {
    pub fn value(&self) -> f64 {
        self.aggregate.average()
    }

    fn to_value(&self) -> Value {
        json!({
            "at": self.at,
            "count": self.aggregate.count,
            "sum": self.aggregate.sum,
            "min": self.aggregate.min,
            "max": self.aggregate.max,
            "last": self.aggregate.last,
        })
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let at = object.get("at")?.as_i64()?;
        let aggregate = RollupAggregate::from_value(value)?;
        Some(Self { at, aggregate })
    }
}

/// One raw point retained for the short term.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawSample {
    pub at: i64,
    pub value: f64,
}

/// One point of a range query. Raw points carry a single-sample aggregate; rollup
/// points carry their bucket aggregate, with `value` set to the average.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistoryPoint {
    pub at: i64,
    pub value: f64,
    pub aggregate: RollupAggregate,
}

/// A range query result, always labelled as stored history.
#[derive(Debug, Clone, PartialEq)]
pub struct HistorySeries {
    pub metric: String,
    pub unit: String,
    pub range: Range,
    pub provenance: Provenance,
    pub points: Vec<HistoryPoint>,
}

impl HistorySeries {
    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
}

/// A half-open span of history in Unix seconds, `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HistoryWindow {
    pub start: i64,
    pub end: i64,
}

impl HistoryWindow {
    pub const fn new(start: i64, end: i64) -> Self {
        Self { start, end }
    }

    /// The window ending at `end` with the given length, clamped at zero.
    pub fn ending_at(end: i64, duration_seconds: i64) -> Self {
        let duration_seconds = duration_seconds.max(0);
        Self {
            start: end.saturating_sub(duration_seconds),
            end,
        }
    }

    /// Window length in seconds; zero when the window is empty or reversed.
    pub const fn duration_seconds(self) -> i64 {
        let duration = self.end.saturating_sub(self.start);
        if duration > 0 {
            duration
        } else {
            0
        }
    }

    /// The trailing one-calendar-month window ending at `end`. The start keeps
    /// the same wall-clock day and time in the previous month, clamped to that
    /// month's last day, so the span is 28-31 days instead of a fixed 30.
    pub fn calendar_month_ending_at(end: i64) -> Self {
        if end <= 0 {
            return Self::new(0, end.max(0));
        }
        const DAY: i64 = 86_400;
        let days = end.div_euclid(DAY);
        let seconds_of_day = end.rem_euclid(DAY);
        let (year, month, day) = civil_from_days(days);
        let (prev_year, prev_month) = if month == 1 {
            (year - 1, 12)
        } else {
            (year, month - 1)
        };
        let prev_day = day.min(days_in_month(prev_year, prev_month));
        let start = days_from_civil(prev_year, prev_month, prev_day)
            .saturating_mul(DAY)
            .saturating_add(seconds_of_day)
            .min(end);
        Self::new(start, end)
    }

    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }

    /// True when `at` falls in `[start, end)`.
    pub const fn contains(self, at: i64) -> bool {
        at >= self.start && at < self.end
    }
}

/// Stored granularity used to answer a history window query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryResolution {
    Raw,
    Minute,
    Hour,
    Day,
}

impl HistoryResolution {
    /// Minimum width of one bucket at this resolution; raw samples resolve to
    /// one second.
    pub const fn bucket_seconds(self) -> i64 {
        match self {
            HistoryResolution::Raw => CHART_MIN_BUCKET_SECONDS,
            HistoryResolution::Minute => MINUTE_BUCKET_SECONDS,
            HistoryResolution::Hour => HOUR_BUCKET_SECONDS,
            HistoryResolution::Day => DAY_BUCKET_SECONDS,
        }
    }

    /// How far back stored data at this resolution reaches, or `None` when it
    /// is kept until Clear (day rollups).
    pub const fn retention_seconds(self) -> Option<i64> {
        match self {
            HistoryResolution::Raw => Some(RAW_RETENTION_SECONDS),
            HistoryResolution::Minute => Some(MINUTE_RETENTION_SECONDS),
            HistoryResolution::Hour => Some(HOURLY_RETENTION_SECONDS),
            HistoryResolution::Day => None,
        }
    }

    /// The finest stored resolution that covers a window of this length.
    pub const fn for_duration(duration_seconds: i64) -> Self {
        if duration_seconds <= RAW_RETENTION_SECONDS {
            HistoryResolution::Raw
        } else if duration_seconds <= MINUTE_RETENTION_SECONDS {
            HistoryResolution::Minute
        } else if duration_seconds <= HOURLY_RETENTION_SECONDS {
            HistoryResolution::Hour
        } else {
            HistoryResolution::Day
        }
    }

    /// The finest stored resolution that covers `window`.
    pub const fn for_window(window: HistoryWindow) -> Self {
        Self::for_duration(window.duration_seconds())
    }

    const fn rank(self) -> u8 {
        match self {
            HistoryResolution::Raw => 0,
            HistoryResolution::Minute => 1,
            HistoryResolution::Hour => 2,
            HistoryResolution::Day => 3,
        }
    }

    /// Coarsens `self` only as far as needed for its retention to cover
    /// `window`. It never picks a finer resolution than requested.
    pub const fn fit_to_window(self, window: HistoryWindow) -> Self {
        let needed = Self::for_window(window);
        if self.rank() < needed.rank() {
            needed
        } else {
            self
        }
    }

    /// The next coarser stored resolution, or `None` for day rollups.
    pub const fn coarser(self) -> Option<Self> {
        match self {
            HistoryResolution::Raw => Some(HistoryResolution::Minute),
            HistoryResolution::Minute => Some(HistoryResolution::Hour),
            HistoryResolution::Hour => Some(HistoryResolution::Day),
            HistoryResolution::Day => None,
        }
    }
}

/// How a range maps to a default window and display buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChartRangeSpec {
    pub range: Range,
    /// Default window length in seconds for this range.
    pub default_duration_seconds: i64,
    /// Preferred display bucket width for the default window.
    pub display_bucket_seconds: i64,
}

impl ChartRangeSpec {
    /// The approved chart defaults for each range.
    pub const fn for_range(range: Range) -> Self {
        let (default_duration_seconds, display_bucket_seconds) = match range {
            Range::Live => (6 * HOUR_BUCKET_SECONDS, 2 * MINUTE_BUCKET_SECONDS),
            Range::Day => (DAY_RANGE_SECONDS, 8 * MINUTE_BUCKET_SECONDS),
            Range::Week => (WEEK_RANGE_SECONDS, HOUR_BUCKET_SECONDS),
            Range::Month => (MONTH_RANGE_SECONDS, 4 * HOUR_BUCKET_SECONDS),
            Range::Lifetime => (
                CHART_LIFETIME_MAX_SECONDS,
                CHART_LIFETIME_MAX_SECONDS / CHART_MAX_BUCKETS as i64,
            ),
        };
        Self {
            range,
            default_duration_seconds,
            display_bucket_seconds,
        }
    }

    /// Number of display buckets in the default window.
    pub fn default_bucket_count(self) -> usize {
        let window = self.window_ending_at(self.default_duration_seconds);
        ChartBucketPlan::for_window(self, window).len()
    }

    /// The default window ending at `end`, half-open `[end - duration, end)`.
    pub fn window_ending_at(self, end: i64) -> HistoryWindow {
        HistoryWindow::new(end.saturating_sub(self.default_duration_seconds), end)
    }

    /// The default window whose end is aligned down to the preferred display
    /// bucket edge, giving the same full default bucket count.
    pub fn aligned_window_ending_at(self, end: i64) -> HistoryWindow {
        let aligned_end = bucket_start(end, self.display_bucket_seconds);
        self.window_ending_at(aligned_end)
    }
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * month_index + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Gregorian year, month and day for days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + if month <= 2 { 1 } else { 0 }, month, day)
}

/// One half-open interval `[start, end)` in a chart bucket plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartBucketInterval {
    pub start: i64,
    pub end: i64,
}

/// Shared display intervals for one chart window. Every chart presentation
/// plots the same boundaries; missing observations stay empty and are never
/// interpolated or shown as zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartBucketPlan {
    pub range: Range,
    pub window: HistoryWindow,
    pub resolution: HistoryResolution,
    pub intervals: Vec<ChartBucketInterval>,
}

impl ChartBucketPlan {
    /// Builds the plan for a range and window, choosing the finest retained
    /// resolution that covers the window. The plan is recomputed from the
    /// window on every call and never extends an earlier plan.
    pub fn for_window(spec: ChartRangeSpec, window: HistoryWindow) -> Self {
        Self::with_resolution(spec, window, HistoryResolution::for_window(window))
    }

    /// Builds the plan with an explicit requested resolution. The resolution
    /// is coarsened when its retention cannot cover the window.
    pub fn with_resolution(
        spec: ChartRangeSpec,
        window: HistoryWindow,
        resolution: HistoryResolution,
    ) -> Self {
        let resolution = resolution.fit_to_window(window);
        let intervals = chart_intervals(spec, window, resolution);
        Self {
            range: spec.range,
            window,
            resolution,
            intervals,
        }
    }

    pub fn len(&self) -> usize {
        self.intervals.len()
    }

    pub fn is_empty(&self) -> bool {
        self.intervals.is_empty()
    }

    pub fn intervals(&self) -> &[ChartBucketInterval] {
        &self.intervals
    }
}

/// Picks equal-width intervals starting at `window.start`, widened as needed
/// so the count stays within the cap; a shorter final interval at `window.end`
/// counts toward the cap. Equal widths keep bars and time-positioned curves on
/// the same horizontal scale for every range, including the 365-day Lifetime.
fn chart_intervals(
    _spec: ChartRangeSpec,
    window: HistoryWindow,
    resolution: HistoryResolution,
) -> Vec<ChartBucketInterval> {
    if window.is_empty() {
        return Vec::new();
    }
    let duration = window.duration_seconds();
    let cap = CHART_MAX_BUCKETS as i64;
    let needed_width = (duration + cap - 1) / cap;
    let source_width = resolution.bucket_seconds().max(CHART_MIN_BUCKET_SECONDS);
    let width = source_width.max(needed_width);
    let mut intervals = Vec::new();
    let mut start = window.start;
    while start < window.end {
        let end = start.saturating_add(width).min(window.end);
        intervals.push(ChartBucketInterval { start, end });
        if end <= start {
            break;
        }
        start = end;
    }
    intervals
}

/// One chart display bucket covering a half-open interval `[start, end)`.
/// Empty buckets carry `None` values and zero observations, so a gap is never
/// shown as a measured zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HistoryBucket {
    pub start: i64,
    pub end: i64,
    pub average: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub observations: u64,
    pub resolution: HistoryResolution,
}

impl HistoryBucket {
    pub fn is_empty(&self) -> bool {
        self.observations == 0
    }

    fn from_aggregate(
        start: i64,
        end: i64,
        aggregate: RollupAggregate,
        resolution: HistoryResolution,
    ) -> Self {
        if aggregate.is_empty() {
            Self {
                start,
                end,
                average: None,
                min: None,
                max: None,
                observations: 0,
                resolution,
            }
        } else {
            Self {
                start,
                end,
                average: Some(aggregate.average()),
                min: Some(aggregate.min),
                max: Some(aggregate.max),
                observations: aggregate.count,
                resolution,
            }
        }
    }
}

/// Stored points selected from one resolution for an explicit window.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryWindowSeries {
    pub metric: String,
    pub unit: String,
    pub window: HistoryWindow,
    pub resolution: HistoryResolution,
    pub provenance: Provenance,
    pub points: Vec<HistoryPoint>,
}

impl HistoryWindowSeries {
    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// True when at least one point carries a real observation. Empty history
    /// and zero-valued observations are distinguished by the aggregate counts.
    pub fn has_observations(&self) -> bool {
        self.points.iter().any(|point| point.aggregate.count > 0)
    }
}

/// Public snapshot of one metric's stored history.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSnapshot {
    pub metric: String,
    pub unit: String,
    pub latest_at: Option<i64>,
    pub raw: Vec<RawSample>,
    pub minutes: Vec<RollupBucket>,
    pub hours: Vec<RollupBucket>,
    pub days: Vec<RollupBucket>,
    pub lifetime: RollupAggregate,
}

/// Public snapshot of all stored history.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistorySnapshot {
    pub started_at: Option<i64>,
    pub metrics: Vec<MetricSnapshot>,
}

fn finite_number(value: &Value) -> Option<f64> {
    let number = value.as_f64()?;
    if number.is_finite() {
        Some(number)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
struct MetricHistory {
    unit: String,
    raw: Vec<RawSample>,
    minutes: BTreeMap<i64, RollupAggregate>,
    hours: BTreeMap<i64, RollupAggregate>,
    days: BTreeMap<i64, RollupAggregate>,
    lifetime: RollupAggregate,
    latest_at: Option<i64>,
}

impl MetricHistory {
    fn new(unit: String) -> Self {
        Self {
            unit,
            raw: Vec::new(),
            minutes: BTreeMap::new(),
            hours: BTreeMap::new(),
            days: BTreeMap::new(),
            lifetime: RollupAggregate::EMPTY,
            latest_at: None,
        }
    }

    fn record(&mut self, at: i64, value: f64) {
        let latest = match self.latest_at {
            Some(previous) => previous.max(at),
            None => at,
        };
        self.latest_at = Some(latest);

        let position = self.raw.partition_point(|sample| sample.at <= at);
        self.raw.insert(position, RawSample { at, value });
        self.lifetime.push(value);

        push_bucket(
            &mut self.minutes,
            bucket_start(at, MINUTE_BUCKET_SECONDS),
            value,
        );
        push_bucket(
            &mut self.hours,
            bucket_start(at, HOUR_BUCKET_SECONDS),
            value,
        );
        push_bucket(&mut self.days, bucket_start(at, DAY_BUCKET_SECONDS), value);

        self.prune(latest);
    }

    fn prune(&mut self, latest: i64) {
        let raw_cutoff = latest - RAW_RETENTION_SECONDS;
        self.raw.retain(|sample| sample.at >= raw_cutoff);
        if self.raw.len() > RAW_RETENTION_MAX_SAMPLES {
            let excess = self.raw.len() - RAW_RETENTION_MAX_SAMPLES;
            self.raw.drain(0..excess);
        }
        prune_buckets(
            &mut self.minutes,
            latest,
            MINUTE_RETENTION_SECONDS,
            MINUTE_BUCKET_SECONDS,
            MAX_MINUTE_BUCKETS,
        );
        prune_buckets(
            &mut self.hours,
            latest,
            HOURLY_RETENTION_SECONDS,
            HOUR_BUCKET_SECONDS,
            MAX_HOURLY_BUCKETS,
        );
        // Daily rollups and the lifetime total stay until Clear.
    }

    fn sanitize(&mut self) {
        self.raw.retain(|sample| sample.value.is_finite());
        self.raw.sort_by_key(|sample| sample.at);
        self.minutes.retain(|_, aggregate| aggregate.is_valid());
        self.hours.retain(|_, aggregate| aggregate.is_valid());
        self.days.retain(|_, aggregate| aggregate.is_valid());

        let mut latest = self.latest_at;
        for sample in &self.raw {
            latest = Some(match latest {
                Some(value) => value.max(sample.at),
                None => sample.at,
            });
        }
        for &at in self
            .minutes
            .keys()
            .chain(self.hours.keys())
            .chain(self.days.keys())
        {
            latest = Some(match latest {
                Some(value) => value.max(at),
                None => at,
            });
        }
        self.latest_at = latest;

        if !self.lifetime.is_valid() {
            self.lifetime = RollupAggregate::EMPTY;
        }
        if self.lifetime.is_empty() {
            self.lifetime = derive_lifetime(self);
        }

        match self.latest_at {
            Some(latest) => self.prune(latest),
            None => self.raw.clear(),
        }
    }
}

fn bucket_start(at: i64, width: i64) -> i64 {
    at.div_euclid(width) * width
}

fn push_bucket(buckets: &mut BTreeMap<i64, RollupAggregate>, at: i64, value: f64) {
    buckets
        .entry(at)
        .and_modify(|aggregate| aggregate.push(value))
        .or_insert(RollupAggregate::single(value));
}

fn prune_buckets(
    buckets: &mut BTreeMap<i64, RollupAggregate>,
    latest: i64,
    retention_seconds: i64,
    bucket_seconds: i64,
    max_buckets: usize,
) {
    let cutoff = bucket_start(latest - retention_seconds, bucket_seconds);
    buckets.retain(|&at, _| at >= cutoff);
    while buckets.len() > max_buckets {
        if buckets.pop_first().is_none() {
            break;
        }
    }
}

fn derive_lifetime(history: &MetricHistory) -> RollupAggregate {
    let mut aggregate = RollupAggregate::EMPTY;
    if !history.days.is_empty() {
        for &value in history.days.values() {
            aggregate.merge(&value);
        }
        return aggregate;
    }
    if !history.hours.is_empty() {
        for &value in history.hours.values() {
            aggregate.merge(&value);
        }
        return aggregate;
    }
    if !history.minutes.is_empty() {
        for &value in history.minutes.values() {
            aggregate.merge(&value);
        }
        return aggregate;
    }
    for sample in &history.raw {
        aggregate.push(sample.value);
    }
    aggregate
}

fn to_buckets(buckets: &BTreeMap<i64, RollupAggregate>) -> Vec<RollupBucket> {
    buckets
        .iter()
        .map(|(&at, &aggregate)| RollupBucket { at, aggregate })
        .collect()
}

fn buckets_to_map(buckets: Vec<RollupBucket>) -> BTreeMap<i64, RollupAggregate> {
    let mut map = BTreeMap::new();
    for bucket in buckets {
        map.insert(bucket.at, bucket.aggregate);
    }
    map
}

fn push_window_bucket_points(
    buckets: &BTreeMap<i64, RollupAggregate>,
    window: HistoryWindow,
    bucket_seconds: i64,
    include_overlap: bool,
    points: &mut Vec<HistoryPoint>,
) {
    let bucket_seconds = bucket_seconds.max(1);
    for (&at, &aggregate) in buckets {
        let inside = if include_overlap {
            at.saturating_add(bucket_seconds) > window.start && at < window.end
        } else {
            window.contains(at)
        };
        if !inside {
            continue;
        }
        points.push(HistoryPoint {
            at,
            value: aggregate.average(),
            aggregate,
        });
    }
}

fn collect_window_points(
    history: &MetricHistory,
    window: HistoryWindow,
    resolution: HistoryResolution,
    include_overlap: bool,
) -> Vec<HistoryPoint> {
    let mut points = Vec::new();
    match resolution {
        HistoryResolution::Raw => {
            for sample in &history.raw {
                if window.contains(sample.at) {
                    points.push(HistoryPoint {
                        at: sample.at,
                        value: sample.value,
                        aggregate: RollupAggregate::single(sample.value),
                    });
                }
            }
        }
        HistoryResolution::Minute => {
            push_window_bucket_points(
                &history.minutes,
                window,
                resolution.bucket_seconds(),
                include_overlap,
                &mut points,
            );
        }
        HistoryResolution::Hour => {
            push_window_bucket_points(
                &history.hours,
                window,
                resolution.bucket_seconds(),
                include_overlap,
                &mut points,
            );
        }
        HistoryResolution::Day => {
            push_window_bucket_points(
                &history.days,
                window,
                resolution.bucket_seconds(),
                include_overlap,
                &mut points,
            );
        }
    }
    points
}

fn merge_points_to_cap(points: Vec<HistoryPoint>) -> Vec<HistoryPoint> {
    if points.len() <= CHART_MAX_BUCKETS {
        return points;
    }
    let chunk_size = (points.len() + CHART_MAX_BUCKETS - 1) / CHART_MAX_BUCKETS;
    let mut merged = Vec::with_capacity((points.len() + chunk_size - 1) / chunk_size);
    for chunk in points.chunks(chunk_size) {
        let mut aggregate = RollupAggregate::EMPTY;
        for point in chunk {
            aggregate.merge(&point.aggregate);
        }
        merged.push(HistoryPoint {
            at: chunk[0].at,
            value: aggregate.average(),
            aggregate,
        });
    }
    merged
}

fn points_in_window(
    buckets: &BTreeMap<i64, RollupAggregate>,
    latest_at: Option<i64>,
    window_seconds: Option<i64>,
    bucket_seconds: i64,
) -> Vec<HistoryPoint> {
    let cutoff = match (window_seconds, latest_at) {
        (Some(seconds), Some(latest)) => Some(bucket_start(latest - seconds, bucket_seconds)),
        (Some(_), None) => return Vec::new(),
        (None, _) => None,
    };
    let mut points = Vec::new();
    for (&at, &aggregate) in buckets {
        let outside = match cutoff {
            Some(cutoff) => at < cutoff,
            None => false,
        };
        if outside {
            continue;
        }
        points.push(HistoryPoint {
            at,
            value: aggregate.average(),
            aggregate,
        });
    }
    points
}

fn infer_started_at(metrics: &BTreeMap<String, MetricHistory>) -> Option<i64> {
    let mut earliest: Option<i64> = None;
    for history in metrics.values() {
        let at_values = history
            .raw
            .iter()
            .map(|sample| sample.at)
            .chain(history.minutes.keys().copied())
            .chain(history.hours.keys().copied())
            .chain(history.days.keys().copied());
        for at in at_values {
            earliest = Some(match earliest {
                Some(value) => value.min(at),
                None => at,
            });
        }
    }
    earliest
}

/// Stored history of live samples, bounded by the retention constants above.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    started_at: Option<i64>,
    metrics: BTreeMap<String, MetricHistory>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            started_at: None,
            metrics: BTreeMap::new(),
        }
    }

    /// When tracking began, or None before the first sample and after Clear.
    pub fn tracking_started_at(&self) -> Option<i64> {
        self.started_at
    }

    pub fn is_empty(&self) -> bool {
        self.metrics.is_empty()
    }

    /// Metric names in sorted order.
    pub fn metric_names(&self) -> Vec<String> {
        self.metrics.keys().cloned().collect()
    }

    /// Records one live sample. Returns false and stores nothing when the
    /// provenance is not Live or the sample is not usable.
    pub fn record(&mut self, sample: HistorySample) -> bool {
        if !sample.provenance.is_live()
            || !sample.value.is_finite()
            || sample.metric.trim().is_empty()
        {
            return false;
        }
        let metric = sample.metric.trim().to_string();
        let unit = sample.unit.clone();
        let at = sample.at;
        let value = sample.value;

        self.started_at = Some(match self.started_at {
            Some(existing) => existing.min(at),
            None => at,
        });

        let history = self
            .metrics
            .entry(metric)
            .or_insert_with(|| MetricHistory::new(unit));
        history.record(at, value);
        true
    }

    /// Removes all history and lifetime totals, returning to the empty state.
    pub fn clear(&mut self) {
        self.started_at = None;
        self.metrics.clear();
    }

    /// Drops stored samples and rollups older than `cutoff_seconds` (Unix
    /// seconds). Only the user's retention policy calls this; the default keeps
    /// everything. Returns whether any stored entry was removed.
    pub fn prune_before(&mut self, cutoff_seconds: i64) -> bool {
        let mut removed = false;
        self.metrics.retain(|_, history| {
            let before = history.raw.len()
                + history.minutes.len()
                + history.hours.len()
                + history.days.len();
            history.raw.retain(|sample| sample.at >= cutoff_seconds);
            history
                .minutes
                .retain(|&at, _| at.saturating_add(MINUTE_BUCKET_SECONDS) > cutoff_seconds);
            history
                .hours
                .retain(|&at, _| at.saturating_add(HOUR_BUCKET_SECONDS) > cutoff_seconds);
            history
                .days
                .retain(|&at, _| at.saturating_add(DAY_BUCKET_SECONDS) > cutoff_seconds);
            let after = history.raw.len()
                + history.minutes.len()
                + history.hours.len()
                + history.days.len();
            if before != after {
                removed = true;
            }
            let still_has_data = after > 0 || !history.lifetime.is_empty();
            history.lifetime = if after > 0 {
                derive_lifetime(history)
            } else {
                RollupAggregate::EMPTY
            };
            still_has_data
        });
        self.started_at = infer_started_at(&self.metrics);
        removed
    }

    /// The points for a range: raw samples for Live, minute rollups for Day,
    /// hourly for Week, daily for Month and all daily rollups for Lifetime.
    pub fn series(&self, metric: &str, range: Range) -> Option<HistorySeries> {
        let history = self.metrics.get(metric)?;
        let points = match range {
            Range::Live => history
                .raw
                .iter()
                .map(|sample| HistoryPoint {
                    at: sample.at,
                    value: sample.value,
                    aggregate: RollupAggregate::single(sample.value),
                })
                .collect(),
            Range::Day => points_in_window(
                &history.minutes,
                history.latest_at,
                Some(DAY_RANGE_SECONDS),
                MINUTE_BUCKET_SECONDS,
            ),
            Range::Week => points_in_window(
                &history.hours,
                history.latest_at,
                Some(WEEK_RANGE_SECONDS),
                HOUR_BUCKET_SECONDS,
            ),
            Range::Month => points_in_window(
                &history.days,
                history.latest_at,
                Some(MONTH_RANGE_SECONDS),
                DAY_BUCKET_SECONDS,
            ),
            Range::Lifetime => {
                points_in_window(&history.days, history.latest_at, None, DAY_BUCKET_SECONDS)
            }
        };
        Some(HistorySeries {
            metric: metric.to_string(),
            unit: history.unit.clone(),
            range,
            provenance: Provenance::History,
            points,
        })
    }

    /// The same range as `series`, with full aggregates kept per point.
    pub fn rollups(&self, metric: &str, range: Range) -> Option<Vec<RollupBucket>> {
        let series = self.series(metric, range)?;
        Some(
            series
                .points
                .into_iter()
                .map(|point| RollupBucket {
                    at: point.at,
                    aggregate: point.aggregate,
                })
                .collect(),
        )
    }

    /// Points for an explicit window at the requested resolution. The
    /// resolution is coarsened when its retention cannot cover the window, and
    /// further when the selected points would exceed [`CHART_MAX_BUCKETS`]. As
    /// a last resort, day points are merged into weighted chunks so this query
    /// never returns more than 180 points. Raw samples match `[start, end)`
    /// exactly; rollup buckets are selected by their bucket start.
    pub fn series_in_window(
        &self,
        metric: &str,
        window: HistoryWindow,
        resolution: HistoryResolution,
    ) -> Option<HistoryWindowSeries> {
        let history = self.metrics.get(metric)?;
        let mut resolution = resolution.fit_to_window(window);
        let make_series =
            |resolution: HistoryResolution, points: Vec<HistoryPoint>| HistoryWindowSeries {
                metric: metric.to_string(),
                unit: history.unit.clone(),
                window,
                resolution,
                provenance: Provenance::History,
                points,
            };
        loop {
            let points = collect_window_points(history, window, resolution, false);
            if points.len() <= CHART_MAX_BUCKETS {
                return Some(make_series(resolution, points));
            }
            match resolution.coarser() {
                Some(coarser) => resolution = coarser,
                None => return Some(make_series(resolution, merge_points_to_cap(points))),
            }
        }
    }

    /// Shared bucket boundaries for a range and window, or `None` when the
    /// metric is not stored. Every presentation should use this one plan.
    pub fn chart_bucket_plan(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> Option<ChartBucketPlan> {
        self.metrics.get(metric)?;
        Some(ChartBucketPlan::for_window(
            ChartRangeSpec::for_range(range),
            window,
        ))
    }

    /// Display buckets for a chart range across an explicit window. Empty
    /// buckets are retained with `None` values. Boundaries come from the shared
    /// [`ChartBucketPlan`], so every presentation uses identical timestamps.
    pub fn aggregate_chart_buckets(
        &self,
        metric: &str,
        spec: ChartRangeSpec,
        window: HistoryWindow,
    ) -> Option<Vec<HistoryBucket>> {
        let plan = ChartBucketPlan::for_window(spec, window);
        self.aggregate_chart_buckets_on_plan(metric, &plan)
    }

    /// As `aggregate_chart_buckets`, with an explicit source resolution. The
    /// resolution is coarsened when its retention cannot cover `window`, and
    /// the display width is widened as needed to keep [`CHART_MAX_BUCKETS`].
    pub fn aggregate_chart_buckets_with_resolution(
        &self,
        metric: &str,
        spec: ChartRangeSpec,
        window: HistoryWindow,
        resolution: HistoryResolution,
    ) -> Option<Vec<HistoryBucket>> {
        let plan = ChartBucketPlan::with_resolution(spec, window, resolution);
        self.aggregate_chart_buckets_on_plan(metric, &plan)
    }

    /// Fills a shared bucket plan from stored history. Empty intervals keep
    /// `None` values; gaps are never interpolated or treated as zero.
    pub fn aggregate_chart_buckets_on_plan(
        &self,
        metric: &str,
        plan: &ChartBucketPlan,
    ) -> Option<Vec<HistoryBucket>> {
        let history = self.metrics.get(metric)?;
        let points = collect_window_points(history, plan.window, plan.resolution, true);
        let mut aggregates = vec![RollupAggregate::EMPTY; plan.intervals.len()];
        for point in &points {
            let point_at = point.at.max(plan.window.start);
            let index = plan
                .intervals
                .partition_point(|interval| interval.end <= point_at);
            let Some(interval) = plan.intervals.get(index) else {
                continue;
            };
            if !(interval.start <= point_at && point_at < interval.end) {
                continue;
            }
            if let Some(aggregate) = aggregates.get_mut(index) {
                aggregate.merge(&point.aggregate);
            }
        }
        Some(
            plan.intervals
                .iter()
                .zip(aggregates)
                .map(|(interval, aggregate)| {
                    HistoryBucket::from_aggregate(
                        interval.start,
                        interval.end,
                        aggregate,
                        plan.resolution,
                    )
                })
                .collect(),
        )
    }

    /// Chart buckets for a range using its approved defaults.
    pub fn chart_buckets(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> Option<Vec<HistoryBucket>> {
        self.aggregate_chart_buckets(metric, ChartRangeSpec::for_range(range), window)
    }

    /// True when the chart query for `range` has an observation in `window`.
    pub fn has_chart_observations(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> bool {
        self.chart_buckets(metric, range, window)
            .map(|buckets| buckets.iter().any(|bucket| !bucket.is_empty()))
            .unwrap_or(false)
    }

    /// Most recent recorded sample time across stored metrics, in Unix seconds.
    pub fn latest_at(&self) -> Option<i64> {
        self.metrics
            .values()
            .filter_map(|history| history.latest_at)
            .max()
    }

    /// Lifetime totals for a metric since tracking began, kept until Clear.
    pub fn lifetime(&self, metric: &str) -> Option<RollupAggregate> {
        let aggregate = self.metrics.get(metric)?.lifetime;
        if aggregate.is_empty() {
            None
        } else {
            Some(aggregate)
        }
    }

    pub fn snapshot(&self) -> HistorySnapshot {
        HistorySnapshot {
            started_at: self.started_at,
            metrics: self
                .metrics
                .iter()
                .map(|(metric, history)| MetricSnapshot {
                    metric: metric.clone(),
                    unit: history.unit.clone(),
                    latest_at: history.latest_at,
                    raw: history.raw.clone(),
                    minutes: to_buckets(&history.minutes),
                    hours: to_buckets(&history.hours),
                    days: to_buckets(&history.days),
                    lifetime: history.lifetime,
                })
                .collect(),
        }
    }

    /// Rebuilds history from a snapshot, dropping unusable entries and
    /// enforcing the retention limits again.
    pub fn from_snapshot(snapshot: HistorySnapshot) -> Self {
        let mut metrics = BTreeMap::new();
        for entry in snapshot.metrics {
            let metric = entry.metric.trim().to_string();
            if metric.is_empty() || metrics.contains_key(&metric) {
                continue;
            }
            let mut history = MetricHistory {
                unit: entry.unit,
                raw: entry.raw,
                minutes: buckets_to_map(entry.minutes),
                hours: buckets_to_map(entry.hours),
                days: buckets_to_map(entry.days),
                lifetime: entry.lifetime,
                latest_at: entry.latest_at,
            };
            history.sanitize();
            metrics.insert(metric, history);
        }
        let started_at = snapshot.started_at.or_else(|| infer_started_at(&metrics));
        History {
            started_at,
            metrics,
        }
    }
}

impl History {
    /// Writes the snapshot as a versioned JSON document.
    pub fn to_json(&self) -> Result<String, HistoryError> {
        let snapshot = self.snapshot();
        let mut metrics = Vec::with_capacity(snapshot.metrics.len());
        for entry in &snapshot.metrics {
            let mut object = Map::new();
            object.insert("metric".to_string(), Value::String(entry.metric.clone()));
            object.insert("unit".to_string(), Value::String(entry.unit.clone()));
            if let Some(latest) = entry.latest_at {
                object.insert("latestAt".to_string(), json!(latest));
            }
            object.insert("lifetime".to_string(), entry.lifetime.to_value());
            object.insert(
                "raw".to_string(),
                Value::Array(
                    entry
                        .raw
                        .iter()
                        .map(|sample| json!({ "at": sample.at, "value": sample.value }))
                        .collect(),
                ),
            );
            object.insert(
                "minutes".to_string(),
                Value::Array(entry.minutes.iter().map(RollupBucket::to_value).collect()),
            );
            object.insert(
                "hours".to_string(),
                Value::Array(entry.hours.iter().map(RollupBucket::to_value).collect()),
            );
            object.insert(
                "days".to_string(),
                Value::Array(entry.days.iter().map(RollupBucket::to_value).collect()),
            );
            metrics.push(Value::Object(object));
        }

        let mut document = Map::new();
        document.insert("version".to_string(), json!(HISTORY_SCHEMA_VERSION));
        if let Some(started) = snapshot.started_at {
            document.insert("startedAt".to_string(), json!(started));
        }
        document.insert("metrics".to_string(), Value::Array(metrics));

        serde_json::to_string_pretty(&Value::Object(document))
            .map_err(|error| HistoryError::Serialize(error.to_string()))
    }

    /// Reads a versioned JSON document. Corrupt entries are skipped; a
    /// malformed document or unsupported schema is returned as an error.
    pub fn from_json(text: &str) -> Result<Self, HistoryError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(Self::new());
        }
        let document: Value = serde_json::from_str(trimmed)
            .map_err(|error| HistoryError::MalformedJson(error.to_string()))?;
        if document.is_null() {
            return Ok(Self::new());
        }
        let object = document.as_object().ok_or_else(|| {
            HistoryError::InvalidDocument("The history document was not a JSON object.".to_string())
        })?;

        if let Some(version_value) = object.get("version") {
            let version = version_value.as_i64().ok_or_else(|| {
                HistoryError::InvalidDocument(
                    "The history schema version was not an integer.".to_string(),
                )
            })?;
            if version != HISTORY_SCHEMA_VERSION as i64 {
                return Err(HistoryError::UnsupportedVersion(version));
            }
        }

        let started_at = object.get("startedAt").and_then(Value::as_i64);
        let mut metrics: Vec<MetricSnapshot> = Vec::new();
        if let Some(Value::Array(items)) = object.get("metrics") {
            for item in items {
                if let Some(entry) = parse_metric_snapshot(item) {
                    if metrics
                        .iter()
                        .any(|existing| existing.metric == entry.metric)
                    {
                        continue;
                    }
                    metrics.push(entry);
                }
            }
        }

        Ok(History::from_snapshot(HistorySnapshot {
            started_at,
            metrics,
        }))
    }

    /// Like `from_json`, but any unreadable document becomes empty history.
    pub fn from_json_or_default(text: &str) -> Self {
        Self::from_json(text).unwrap_or_default()
    }
}

fn parse_metric_snapshot(value: &Value) -> Option<MetricSnapshot> {
    let object = value.as_object()?;
    let metric = object.get("metric")?.as_str()?.trim();
    if metric.is_empty() {
        return None;
    }
    let unit = object
        .get("unit")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let latest_at = object.get("latestAt").and_then(Value::as_i64);

    let raw = object
        .get("raw")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let entry = item.as_object()?;
                    let at = entry.get("at")?.as_i64()?;
                    let value = finite_number(entry.get("value")?)?;
                    Some(RawSample { at, value })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let parse_buckets = |key: &str| -> Vec<RollupBucket> {
        object
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(RollupBucket::from_value).collect())
            .unwrap_or_default()
    };
    let minutes = parse_buckets("minutes");
    let hours = parse_buckets("hours");
    let days = parse_buckets("days");
    let lifetime = object
        .get("lifetime")
        .and_then(RollupAggregate::from_value)
        .unwrap_or(RollupAggregate::EMPTY);

    Some(MetricSnapshot {
        metric: metric.to_string(),
        unit,
        latest_at,
        raw,
        minutes,
        hours,
        days,
        lifetime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, value: f64) -> HistorySample {
        HistorySample::live(at, "m", "count", value)
    }

    #[test]
    fn live_samples_record_and_query_with_rollup_aggregates() {
        let mut history = History::new();
        assert!(history.is_empty());
        for (index, value) in [10.0, 20.0, 30.0].iter().enumerate() {
            assert!(history.record(HistorySample::live(
                1 + index as i64,
                "cpu.total",
                "percent",
                *value,
            )));
        }
        assert_eq!(history.metric_names(), vec!["cpu.total".to_string()]);
        assert_eq!(history.tracking_started_at(), Some(1));

        let live = history.series("cpu.total", Range::Live).unwrap();
        assert_eq!(live.provenance, Provenance::History);
        assert_eq!(live.unit, "percent");
        assert_eq!(live.len(), 3);
        assert_eq!(
            live.points
                .iter()
                .map(|point| point.value)
                .collect::<Vec<_>>(),
            vec![10.0, 20.0, 30.0]
        );
        assert!(live.points.iter().all(|point| point.aggregate.count == 1));

        let day = history.series("cpu.total", Range::Day).unwrap();
        assert_eq!(day.len(), 1);
        assert_eq!(day.points[0].at, 0);
        assert_eq!(day.points[0].value, 20.0);
        assert_eq!(day.points[0].aggregate.count, 3);
        assert_eq!(day.points[0].aggregate.sum, 60.0);
        assert_eq!(day.points[0].aggregate.min, 10.0);
        assert_eq!(day.points[0].aggregate.max, 30.0);
        assert_eq!(day.points[0].aggregate.last, 30.0);
        assert_eq!(day.points[0].aggregate.average(), 20.0);

        let expected = RollupAggregate {
            count: 3,
            sum: 60.0,
            min: 10.0,
            max: 30.0,
            last: 30.0,
        };
        assert_eq!(history.lifetime("cpu.total"), Some(expected));
        assert_eq!(
            history.rollups("cpu.total", Range::Day),
            Some(vec![RollupBucket {
                at: 0,
                aggregate: expected,
            }])
        );
        assert!(history.series("missing", Range::Live).is_none());
        assert!(history.rollups("missing", Range::Live).is_none());
        assert!(history.lifetime("missing").is_none());
    }

    #[test]
    fn non_live_samples_are_refused() {
        let mut history = History::new();
        for provenance in [
            Provenance::Preview,
            Provenance::Estimate,
            Provenance::History,
            Provenance::Unavailable,
        ] {
            let mut offered = sample(100, 99.0);
            offered.provenance = provenance;
            assert!(!history.record(offered));
        }
        assert!(history.is_empty());
        assert_eq!(history.tracking_started_at(), None);
        assert!(history.metric_names().is_empty());
        assert!(history.series("m", Range::Live).is_none());

        assert!(!history.record(HistorySample::live(1, "  ", "percent", 1.0)));
        assert!(!history.record(HistorySample::live(1, "m", "percent", f64::NAN)));
        assert!(!history.record(HistorySample::live(1, "m", "percent", f64::INFINITY,)));
        assert!(history.is_empty());
        assert!(history.record(HistorySample::live(5, "m", "count", 2.0)));
        assert_eq!(history.tracking_started_at(), Some(5));
    }

    #[test]
    fn raw_retention_window_and_cap_are_bounded() {
        let mut history = History::new();
        for index in 0..RAW_RETENTION_MAX_SAMPLES + 60 {
            assert!(history.record(sample(1000, index as f64)));
        }
        let snapshot = history.snapshot();
        let metric = &snapshot.metrics[0];
        assert_eq!(metric.raw.len(), RAW_RETENTION_MAX_SAMPLES);
        assert_eq!(metric.raw.first().unwrap().value, 60.0);
        assert_eq!(
            metric.raw.last().unwrap().value,
            (RAW_RETENTION_MAX_SAMPLES + 59) as f64
        );

        let mut windowed = History::new();
        windowed.record(sample(0, 1.0));
        windowed.record(sample(RAW_RETENTION_SECONDS + 10, 2.0));
        let metric = &windowed.snapshot().metrics[0];
        assert_eq!(metric.raw.len(), 1);
        assert_eq!(metric.raw[0].at, RAW_RETENTION_SECONDS + 10);
    }

    #[test]
    fn minute_and_hourly_buckets_are_capped_and_days_stay_until_clear() {
        let mut minutes = History::new();
        let minute_samples = MAX_MINUTE_BUCKETS as i64 + 10;
        for index in 0..minute_samples {
            let at = index * MINUTE_BUCKET_SECONDS;
            assert!(minutes.record(sample(at, index as f64)));
        }
        let snapshot = minutes.snapshot();
        let metric = &snapshot.metrics[0];
        let latest = metric.latest_at.unwrap();
        assert_eq!(metric.minutes.len(), MAX_MINUTE_BUCKETS);
        assert!(metric.minutes.first().unwrap().at >= latest - MINUTE_RETENTION_SECONDS);
        assert_eq!(metric.minutes.last().unwrap().at, bucket_start(latest, 60));
        assert_eq!(metric.days.len(), 4);

        let mut hours = History::new();
        let hour_samples = 60 * 24 + 4;
        for index in 0_i64..hour_samples {
            assert!(hours.record(sample(index * HOUR_BUCKET_SECONDS, index as f64)));
        }
        let snapshot = hours.snapshot();
        let metric = &snapshot.metrics[0];
        let latest = metric.latest_at.unwrap();
        assert_eq!(metric.hours.len(), MAX_HOURLY_BUCKETS);
        assert!(metric.hours.first().unwrap().at >= latest - HOURLY_RETENTION_SECONDS);
        assert_eq!(metric.days.len(), 61);
        assert_eq!(metric.days.first().unwrap().at, 0);
        assert!(metric.raw.len() <= RAW_RETENTION_MAX_SAMPLES);
        assert!(metric.minutes.len() <= MAX_MINUTE_BUCKETS);
    }

    #[test]
    fn range_queries_pick_the_finest_rollup_and_respect_their_window() {
        let mut history = History::new();
        history.record(sample(0, 10.0));
        history.record(sample(60, 20.0));
        history.record(sample(7200, 30.0));

        let live = history.series("m", Range::Live).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live.points[0].at, 7200);
        assert_eq!(live.points[0].value, 30.0);

        let day = history.series("m", Range::Day).unwrap();
        assert_eq!(day.len(), 3);
        assert_eq!(
            day.points
                .iter()
                .map(|point| point.value)
                .collect::<Vec<_>>(),
            vec![10.0, 20.0, 30.0]
        );

        let week = history.series("m", Range::Week).unwrap();
        assert_eq!(week.len(), 2);
        assert_eq!(week.points[0].at, 0);
        assert_eq!(week.points[0].value, 15.0);
        assert_eq!(week.points[0].aggregate.count, 2);
        assert_eq!(week.points[1].at, 7200);
        assert_eq!(week.points[1].value, 30.0);

        let month = history.series("m", Range::Month).unwrap();
        assert_eq!(month.len(), 1);
        assert_eq!(month.points[0].at, 0);
        assert_eq!(month.points[0].value, 20.0);
        assert_eq!(month.points[0].aggregate.count, 3);

        let lifetime_range = history.series("m", Range::Lifetime).unwrap();
        assert_eq!(lifetime_range.points, month.points);
        assert_eq!(
            history.rollups("m", Range::Week).unwrap(),
            week.points
                .iter()
                .map(|point| RollupBucket {
                    at: point.at,
                    aggregate: point.aggregate,
                })
                .collect::<Vec<_>>()
        );

        let day_step = DAY_BUCKET_SECONDS;
        let mut long = History::new();
        long.record(sample(0, 1.0));
        long.record(sample(10 * day_step, 2.0));
        long.record(sample(50 * day_step, 3.0));
        let lifetime_points = long.series("m", Range::Lifetime).unwrap().points;
        assert_eq!(
            lifetime_points
                .iter()
                .map(|point| point.at)
                .collect::<Vec<_>>(),
            vec![0, 10 * day_step, 50 * day_step]
        );
        assert_eq!(long.series("m", Range::Month).unwrap().len(), 1);
        assert_eq!(long.series("m", Range::Week).unwrap().len(), 1);
        assert_eq!(long.series("m", Range::Day).unwrap().len(), 1);
        let lifetime = long.lifetime("m").unwrap();
        assert_eq!(lifetime.count, 3);
        assert_eq!(lifetime.sum, 6.0);
        assert_eq!(lifetime.min, 1.0);
        assert_eq!(lifetime.max, 3.0);
        assert_eq!(lifetime.last, 3.0);
        assert_eq!(lifetime.average(), 2.0);
        assert_eq!(long.tracking_started_at(), Some(0));
    }

    #[test]
    fn clear_resets_samples_rollups_and_lifetime_totals() {
        let mut history = History::new();
        history.record(sample(10, 4.0));
        history.record(sample(20, 6.0));
        history.clear();
        assert!(history.is_empty());
        assert_eq!(history.tracking_started_at(), None);
        assert!(history.metric_names().is_empty());
        assert!(history.series("m", Range::Live).is_none());
        assert!(history.lifetime("m").is_none());
        assert_eq!(history.snapshot(), HistorySnapshot::default());

        assert!(history.record(sample(100, 8.0)));
        assert_eq!(history.tracking_started_at(), Some(100));
        let lifetime = history.lifetime("m").unwrap();
        assert_eq!(lifetime.count, 1);
        assert_eq!(lifetime.sum, 8.0);
    }

    #[test]
    fn json_round_trip_keeps_snapshot_and_aggregates() {
        let mut history = History::new();
        history.record(HistorySample::live(10, "cpu.total", "percent", 12.5));
        history.record(HistorySample::live(20, "cpu.total", "percent", 42.5));
        history.record(HistorySample::live(60, "cpu.total", "percent", 22.5));
        history.record(HistorySample::live(5, "memory.used", "bytes", 1024.0));

        let json = history.to_json().unwrap();
        assert!(json.contains("\"version\": 1"));
        assert!(!json.contains("Preview"));
        assert!(!json.contains("Estimate"));

        let loaded = History::from_json(&json).unwrap();
        assert_eq!(loaded.snapshot(), history.snapshot());
        assert_eq!(loaded.tracking_started_at(), Some(5));
        assert_eq!(
            loaded.series("cpu.total", Range::Live),
            history.series("cpu.total", Range::Live)
        );
        assert_eq!(
            loaded.series("cpu.total", Range::Week),
            history.series("cpu.total", Range::Week)
        );
        assert_eq!(loaded.lifetime("cpu.total"), history.lifetime("cpu.total"));
    }

    #[test]
    fn json_handles_missing_corrupt_and_unsupported_documents() {
        assert!(History::from_json("").unwrap().is_empty());
        assert!(History::from_json(" null ").unwrap().is_empty());
        assert!(matches!(
            History::from_json("{ not json"),
            Err(HistoryError::MalformedJson(_))
        ));
        assert!(matches!(
            History::from_json("[1, 2]"),
            Err(HistoryError::InvalidDocument(_))
        ));
        assert_eq!(
            History::from_json(r#"{"version": 0}"#),
            Err(HistoryError::UnsupportedVersion(0))
        );
        assert_eq!(
            History::from_json(r#"{"version": 2}"#),
            Err(HistoryError::UnsupportedVersion(2))
        );
        assert!(matches!(
            History::from_json(r#"{"version": "one"}"#),
            Err(HistoryError::InvalidDocument(_))
        ));
        assert!(History::from_json_or_default("{ broken").is_empty());
        assert!(History::from_json_or_default(r#"{"version": 2}"#).is_empty());
        assert!(History::from_json(r#"{"version": 1}"#).unwrap().is_empty());
        assert!(History::from_json(r#"{"version": 1, "metrics": "bad"}"#)
            .unwrap()
            .is_empty());

        let text = r#"{
            "startedAt": 10,
            "metrics": [
                {
                    "metric": "cpu.total",
                    "unit": "percent",
                    "raw": [
                        {"at": "bad", "value": 1.0},
                        {"at": 20, "value": "bad"},
                        {"at": 30, "value": 4.5},
                        {"at": 40, "value": 6.5}
                    ],
                    "minutes": [
                        {"at": 30, "count": 2, "sum": 11.0, "min": 4.5, "max": 6.5, "last": 6.5},
                        {"at": 0, "count": 0, "sum": 0.0, "min": 0.0, "max": 0.0, "last": 0.0},
                        "not a bucket"
                    ]
                },
                {"unit": "percent"},
                "not a metric"
            ]
        }"#;
        let loaded = History::from_json(text).unwrap();
        assert_eq!(loaded.tracking_started_at(), Some(10));
        let snapshot = loaded.snapshot();
        assert_eq!(snapshot.metrics.len(), 1);
        assert_eq!(snapshot.metrics[0].metric, "cpu.total");
        assert_eq!(snapshot.metrics[0].raw.len(), 2);
        assert_eq!(snapshot.metrics[0].raw[0].at, 30);
        assert_eq!(snapshot.metrics[0].minutes.len(), 1);
        let lifetime = loaded.lifetime("cpu.total").unwrap();
        assert_eq!(lifetime.count, 2);
        assert_eq!(lifetime.sum, 11.0);
        assert_eq!(lifetime.min, 4.5);
        assert_eq!(lifetime.max, 6.5);
        assert_eq!(lifetime.last, 6.5);
    }

    #[test]
    fn chart_range_specs_match_approved_defaults() {
        assert_eq!(CHART_MAX_BUCKETS, 180);
        assert_eq!(CHART_MIN_BUCKET_SECONDS, 1);
        assert_eq!(HistoryResolution::Raw.bucket_seconds(), 1);
        assert_eq!(
            HistoryResolution::Minute.bucket_seconds(),
            MINUTE_BUCKET_SECONDS
        );
        assert_eq!(
            HistoryResolution::Hour.bucket_seconds(),
            HOUR_BUCKET_SECONDS
        );
        assert_eq!(HistoryResolution::Day.bucket_seconds(), DAY_BUCKET_SECONDS);

        let live = ChartRangeSpec::for_range(Range::Live);
        assert_eq!(live.range, Range::Live);
        assert_eq!(live.default_duration_seconds, 6 * HOUR_BUCKET_SECONDS);
        assert_eq!(live.display_bucket_seconds, 2 * MINUTE_BUCKET_SECONDS);
        assert_eq!(live.default_bucket_count(), 180);

        let day = ChartRangeSpec::for_range(Range::Day);
        assert_eq!(day.default_duration_seconds, DAY_RANGE_SECONDS);
        assert_eq!(day.display_bucket_seconds, 8 * MINUTE_BUCKET_SECONDS);
        assert_eq!(day.default_bucket_count(), 180);

        let week = ChartRangeSpec::for_range(Range::Week);
        assert_eq!(week.default_duration_seconds, WEEK_RANGE_SECONDS);
        assert_eq!(week.display_bucket_seconds, HOUR_BUCKET_SECONDS);
        assert_eq!(week.default_bucket_count(), 168);

        let month = ChartRangeSpec::for_range(Range::Month);
        assert_eq!(month.default_duration_seconds, MONTH_RANGE_SECONDS);
        assert_eq!(month.display_bucket_seconds, 4 * HOUR_BUCKET_SECONDS);
        assert_eq!(month.default_bucket_count(), 180);

        let lifetime = ChartRangeSpec::for_range(Range::Lifetime);
        assert_eq!(lifetime.default_duration_seconds, 365 * DAY_BUCKET_SECONDS);
        assert_eq!(
            lifetime.display_bucket_seconds,
            CHART_LIFETIME_MAX_SECONDS / CHART_MAX_BUCKETS as i64
        );
        assert_eq!(lifetime.default_bucket_count(), 180);
        assert_eq!(CHART_LIFETIME_MAX_SECONDS, 365 * DAY_BUCKET_SECONDS);
        for range in Range::ALL {
            assert!(ChartRangeSpec::for_range(range).default_bucket_count() <= CHART_MAX_BUCKETS);
        }

        let window = live.window_ending_at(21_600);
        assert_eq!(window, HistoryWindow::new(0, 21_600));
        assert_eq!(HistoryWindow::ending_at(21_600, 21_600), window);
        assert_eq!(HistoryWindow::new(0, 10).duration_seconds(), 10);
        assert_eq!(HistoryWindow::new(10, 0).duration_seconds(), 0);
        assert!(HistoryWindow::new(10, 0).is_empty());
        assert_eq!(
            live.aligned_window_ending_at(21_650),
            HistoryWindow::new(0, 21_600)
        );
    }

    #[test]
    fn chart_buckets_cover_each_default_window_with_exact_boundaries() {
        let mut history = History::new();
        assert!(history.record(sample(0, 1.0)));

        for range in Range::ALL {
            let spec = ChartRangeSpec::for_range(range);
            let window = spec.window_ending_at(spec.default_duration_seconds);
            assert_eq!(window.start, 0);
            assert_eq!(window.end, spec.default_duration_seconds);
            let plan = history.chart_bucket_plan("m", range, window).unwrap();
            assert_eq!(plan, ChartBucketPlan::for_window(spec, window));
            assert_eq!(plan.range, range);
            assert_eq!(plan.window, window);
            assert_eq!(plan.resolution, HistoryResolution::for_window(window));
            assert_eq!(plan.len(), spec.default_bucket_count(), "{range:?}");
            assert!(plan.len() <= CHART_MAX_BUCKETS, "{range:?}");
            assert_eq!(plan.intervals()[0].start, window.start);
            assert_eq!(plan.intervals()[plan.len() - 1].end, window.end);
            for pair in plan.intervals().windows(2) {
                assert_eq!(pair[0].end, pair[1].start, "{range:?}");
            }
            for interval in plan.intervals() {
                assert_eq!(
                    interval.end - interval.start,
                    spec.display_bucket_seconds,
                    "{range:?}"
                );
            }
            let buckets = history.chart_buckets("m", range, window).unwrap();
            assert_eq!(buckets.len(), plan.len());
            for (bucket, interval) in buckets.iter().zip(plan.intervals()) {
                assert_eq!(bucket.start, interval.start);
                assert_eq!(bucket.end, interval.end);
                assert_eq!(bucket.resolution, plan.resolution);
            }
            assert_eq!(buckets[0].average, Some(1.0));
            assert_eq!(buckets[0].min, Some(1.0));
            assert_eq!(buckets[0].max, Some(1.0));
            assert_eq!(buckets[0].observations, 1);
            for bucket in &buckets[1..] {
                assert!(bucket.is_empty());
                assert_eq!(bucket.average, None);
                assert_eq!(bucket.min, None);
                assert_eq!(bucket.max, None);
                assert_eq!(bucket.observations, 0);
            }
        }
    }

    #[test]
    fn chart_buckets_weight_averages_by_observation_counts() {
        let mut history = History::new();
        assert!(history.record(sample(0, 10.0)));
        assert!(history.record(sample(60, 20.0)));
        assert!(history.record(sample(61, 60.0)));
        assert!(history.record(sample(62, 100.0)));
        assert!(history.record(sample(300, 50.0)));
        assert!(history.record(sample(1500, 7.0)));

        let window = HistoryWindow::new(0, 6 * HOUR_BUCKET_SECONDS);
        let buckets = history.chart_buckets("m", Range::Live, window).unwrap();
        assert_eq!(buckets.len(), 180);
        assert_eq!(buckets[0].start, 0);
        assert_eq!(buckets[0].end, 120);
        assert_eq!(buckets[0].average, Some(47.5));
        assert_eq!(buckets[0].min, Some(10.0));
        assert_eq!(buckets[0].max, Some(100.0));
        assert_eq!(buckets[0].observations, 4);
        assert!(buckets[1].is_empty());
        assert_eq!(buckets[2].start, 240);
        assert_eq!(buckets[2].end, 360);
        assert_eq!(buckets[2].average, Some(50.0));
        assert_eq!(buckets[2].min, Some(50.0));
        assert_eq!(buckets[2].max, Some(50.0));
        assert_eq!(buckets[2].observations, 1);
        for bucket in &buckets[3..12] {
            assert!(bucket.is_empty());
            assert_eq!(bucket.average, None);
        }
        assert_eq!(buckets[12].start, 1440);
        assert_eq!(buckets[12].end, 1560);
        assert_eq!(buckets[12].average, Some(7.0));
        assert_eq!(buckets[12].observations, 1);
        assert_eq!(buckets[0].resolution, HistoryResolution::Minute);
    }

    #[test]
    fn chart_buckets_keep_gaps_and_measured_zeros_distinct() {
        let mut history = History::new();
        let day = DAY_BUCKET_SECONDS;
        assert!(history.record(sample(0, 0.0)));
        assert!(history.record(sample(3 * day, 5.0)));

        let window = HistoryWindow::new(0, 7 * day);
        let buckets = history.chart_buckets("m", Range::Week, window).unwrap();
        assert_eq!(buckets.len(), 168);
        assert_eq!(buckets[0].average, Some(0.0));
        assert_eq!(buckets[0].min, Some(0.0));
        assert_eq!(buckets[0].max, Some(0.0));
        assert_eq!(buckets[0].observations, 1);
        assert!(!buckets[0].is_empty());

        let observed = (3 * day / HOUR_BUCKET_SECONDS) as usize;
        assert_eq!(buckets[observed].average, Some(5.0));
        assert_eq!(buckets[observed].min, Some(5.0));
        assert_eq!(buckets[observed].max, Some(5.0));
        assert_eq!(buckets[observed].observations, 1);

        for (index, bucket) in buckets.iter().enumerate() {
            if index == 0 || index == observed {
                continue;
            }
            assert!(bucket.is_empty());
            assert_eq!(bucket.average, None);
            assert_eq!(bucket.min, None);
            assert_eq!(bucket.max, None);
            assert_eq!(bucket.observations, 0);
        }

        assert!(history.has_chart_observations("m", Range::Week, window));
        assert!(history
            .aggregate_chart_buckets("missing", ChartRangeSpec::for_range(Range::Week), window)
            .is_none());
        assert!(!history.has_chart_observations("missing", Range::Week, window));
        assert!(!history.has_chart_observations(
            "m",
            Range::Week,
            HistoryWindow::new(10 * day, 11 * day)
        ));
    }

    #[test]
    fn chart_buckets_clip_partial_final_bucket_and_allow_empty_windows() {
        let mut history = History::new();
        assert!(history.record(sample(0, 10.0)));
        assert!(history.record(sample(900, 20.0)));

        let spec = ChartRangeSpec::for_range(Range::Day);
        let window = HistoryWindow::new(0, 1000);
        let buckets = history.aggregate_chart_buckets("m", spec, window).unwrap();
        assert_eq!(buckets.len(), 17);
        assert_eq!(buckets[0].start, 0);
        assert_eq!(buckets[0].end, 60);
        assert_eq!(buckets[0].average, Some(10.0));
        assert_eq!(buckets[15].start, 900);
        assert_eq!(buckets[15].end, 960);
        assert_eq!(buckets[15].average, Some(20.0));
        assert_eq!(buckets[15].observations, 1);
        assert_eq!(buckets[16].start, 960);
        assert_eq!(buckets[16].end, 1000);
        assert!(buckets[16].is_empty());
        assert!(buckets.len() <= CHART_MAX_BUCKETS);

        let empty_window = HistoryWindow::new(1000, 1000);
        let no_buckets = history
            .aggregate_chart_buckets("m", spec, empty_window)
            .unwrap();
        assert!(no_buckets.is_empty());
        let empty_series = history
            .series_in_window("m", empty_window, HistoryResolution::Minute)
            .unwrap();
        assert_eq!(empty_series.resolution, HistoryResolution::Minute);
        assert!(empty_series.is_empty());
        assert!(!empty_series.has_observations());
    }

    #[test]
    fn resolution_selection_falls_back_by_window_length() {
        assert_eq!(
            HistoryResolution::for_duration(RAW_RETENTION_SECONDS),
            HistoryResolution::Raw
        );
        assert_eq!(
            HistoryResolution::for_duration(RAW_RETENTION_SECONDS + 1),
            HistoryResolution::Minute
        );
        assert_eq!(
            HistoryResolution::for_duration(6 * HOUR_BUCKET_SECONDS),
            HistoryResolution::Minute
        );
        assert_eq!(
            HistoryResolution::for_duration(MINUTE_RETENTION_SECONDS),
            HistoryResolution::Minute
        );
        assert_eq!(
            HistoryResolution::for_duration(MINUTE_RETENTION_SECONDS + 1),
            HistoryResolution::Hour
        );
        assert_eq!(
            HistoryResolution::for_duration(WEEK_RANGE_SECONDS),
            HistoryResolution::Hour
        );
        assert_eq!(
            HistoryResolution::for_duration(MONTH_RANGE_SECONDS),
            HistoryResolution::Hour
        );
        assert_eq!(
            HistoryResolution::for_duration(HOURLY_RETENTION_SECONDS + 1),
            HistoryResolution::Day
        );
        assert_eq!(
            HistoryResolution::for_duration(CHART_LIFETIME_MAX_SECONDS),
            HistoryResolution::Day
        );
        assert_eq!(
            HistoryResolution::Minute.retention_seconds(),
            Some(MINUTE_RETENTION_SECONDS)
        );
        assert_eq!(HistoryResolution::Day.retention_seconds(), None);

        let live_window = HistoryWindow::new(0, 6 * HOUR_BUCKET_SECONDS);
        assert_eq!(
            HistoryResolution::fit_to_window(HistoryResolution::Raw, live_window),
            HistoryResolution::Minute
        );
        let week_window = HistoryWindow::new(0, WEEK_RANGE_SECONDS);
        assert_eq!(
            HistoryResolution::fit_to_window(HistoryResolution::Minute, week_window),
            HistoryResolution::Hour
        );
        let lifetime_window = HistoryWindow::new(0, CHART_LIFETIME_MAX_SECONDS);
        assert_eq!(
            HistoryResolution::fit_to_window(HistoryResolution::Hour, lifetime_window),
            HistoryResolution::Day
        );
        assert_eq!(
            HistoryResolution::fit_to_window(HistoryResolution::Day, live_window),
            HistoryResolution::Day
        );

        let mut history = History::new();
        assert!(history.record(sample(100, 1.0)));
        assert!(history.record(sample(200, 2.0)));

        let raw_window = HistoryWindow::new(150, 250);
        let raw = history
            .series_in_window("m", raw_window, HistoryResolution::Raw)
            .unwrap();
        assert_eq!(raw.resolution, HistoryResolution::Raw);
        assert_eq!(raw.points.len(), 1);
        assert_eq!(raw.points[0].at, 200);
        assert_eq!(raw.points[0].value, 2.0);
        assert!(raw.has_observations());

        assert!(history.record(sample(1000, 3.0)));
        let fallback = history
            .series_in_window("m", live_window, HistoryResolution::Raw)
            .unwrap();
        assert_eq!(fallback.resolution, HistoryResolution::Minute);
        assert_eq!(
            fallback
                .points
                .iter()
                .map(|point| point.at)
                .collect::<Vec<_>>(),
            vec![60, 180, 960]
        );
        assert!(fallback.has_observations());

        let week = history
            .series_in_window("m", week_window, HistoryResolution::Minute)
            .unwrap();
        assert_eq!(week.resolution, HistoryResolution::Hour);
        assert_eq!(
            week.points.iter().map(|point| point.at).collect::<Vec<_>>(),
            vec![0]
        );
        assert_eq!(week.points[0].aggregate.count, 3);
        assert_eq!(week.provenance, Provenance::History);
        assert_eq!(week.unit, "count");
        assert!(history
            .series_in_window("missing", live_window, HistoryResolution::Minute)
            .is_none());
    }

    #[test]
    fn lifetime_chart_caps_the_window_but_keeps_older_rollups() {
        let day = DAY_BUCKET_SECONDS;
        let mut history = History::new();
        assert!(history.record(sample(0, 1.0)));
        assert!(history.record(sample(200 * day, 2.0)));
        assert!(history.record(sample(490 * day, 3.0)));

        let spec = ChartRangeSpec::for_range(Range::Lifetime);
        assert_eq!(spec.default_duration_seconds, 365 * day);
        assert_eq!(spec.default_bucket_count(), 180);

        let end = 500 * day;
        let window = spec.window_ending_at(end);
        assert_eq!(window.start, 135 * day);
        let buckets = history.aggregate_chart_buckets("m", spec, window).unwrap();
        assert_eq!(buckets.len(), 180);
        assert_eq!(buckets.first().unwrap().start, 135 * day);
        assert_eq!(buckets.last().unwrap().end, end);
        assert_eq!(buckets[32].average, Some(2.0));
        assert_eq!(buckets[175].average, Some(3.0));
        assert!(buckets.iter().all(|bucket| bucket.start != 0));

        let snapshot = history.snapshot();
        let metric = &snapshot.metrics[0];
        assert_eq!(metric.days.len(), 3);
        assert!(metric.days.iter().any(|bucket| bucket.at == 0));
        assert_eq!(history.lifetime("m").unwrap().count, 3);
    }

    #[test]
    fn lifetime_chart_plan_covers_each_day_once_within_the_cap() {
        let day = DAY_BUCKET_SECONDS;
        let spec = ChartRangeSpec::for_range(Range::Lifetime);
        let window = HistoryWindow::new(0, 365 * day);
        let plan = ChartBucketPlan::for_window(spec, window);
        assert_eq!(plan.resolution, HistoryResolution::Day);
        assert_eq!(plan.len(), 180);
        assert!(plan.len() <= CHART_MAX_BUCKETS);
        assert_eq!(plan.intervals()[0].start, 0);
        assert_eq!(plan.intervals()[179].end, window.end);
        let width = CHART_LIFETIME_MAX_SECONDS / CHART_MAX_BUCKETS as i64;
        let mut start = 0;
        for interval in plan.intervals() {
            assert_eq!(interval.start, start);
            assert_eq!(interval.end - interval.start, width);
            start = interval.end;
        }
        assert_eq!(start, 365 * day);
        let two_day = plan
            .intervals()
            .iter()
            .filter(|interval| (interval.end - interval.start) == 2 * day)
            .count();
        assert_eq!(two_day, 0);
        let mut history = History::new();
        for day_index in 0..365 {
            assert!(history.record(sample(day_index * day, day_index as f64 + 1.0)));
        }
        let buckets = history
            .chart_buckets("m", Range::Lifetime, window)
            .expect("buckets");
        assert_eq!(buckets.len(), 180);
        assert_eq!(
            buckets.iter().filter(|bucket| !bucket.is_empty()).count(),
            180
        );
        assert_eq!(
            buckets
                .iter()
                .map(|bucket| bucket.observations)
                .sum::<u64>(),
            365
        );
    }

    #[test]
    fn chart_plans_are_shared_and_capped_for_wide_windows() {
        let day = DAY_BUCKET_SECONDS;
        let mut history = History::new();
        assert!(history.record(sample(0, 1.0)));

        for range in Range::ALL {
            let spec = ChartRangeSpec::for_range(range);
            let default_window = spec.window_ending_at(spec.default_duration_seconds);
            let plan = history
                .chart_bucket_plan("m", range, default_window)
                .unwrap();
            assert!(plan.len() <= CHART_MAX_BUCKETS, "{range:?}");
            assert_eq!(
                history
                    .chart_buckets("m", range, default_window)
                    .unwrap()
                    .len(),
                plan.len()
            );

            let wide_window = HistoryWindow::new(0, 1_000 * day);
            for resolution in [
                HistoryResolution::Raw,
                HistoryResolution::Minute,
                HistoryResolution::Hour,
                HistoryResolution::Day,
            ] {
                let wide_plan = ChartBucketPlan::with_resolution(spec, wide_window, resolution);
                assert!(wide_plan.len() <= CHART_MAX_BUCKETS, "{range:?}");
                assert_eq!(wide_plan.resolution, HistoryResolution::Day);
                assert_eq!(wide_plan.intervals()[0].start, wide_window.start);
                assert_eq!(
                    wide_plan.intervals()[wide_plan.len() - 1].end,
                    wide_window.end
                );
                for pair in wide_plan.intervals().windows(2) {
                    assert_eq!(pair[0].end, pair[1].start);
                }
                let buckets = history
                    .aggregate_chart_buckets_with_resolution("m", spec, wide_window, resolution)
                    .unwrap();
                assert_eq!(buckets.len(), wide_plan.len());
                assert!(buckets.len() <= CHART_MAX_BUCKETS);
                for (bucket, interval) in buckets.iter().zip(wide_plan.intervals()) {
                    assert_eq!(bucket.start, interval.start);
                    assert_eq!(bucket.end, interval.end);
                }
            }
        }

        let live = ChartRangeSpec::for_range(Range::Live);
        let full = ChartBucketPlan::for_window(live, live.window_ending_at(21_600));
        assert_eq!(full.len(), 180);
        let zoomed = ChartBucketPlan::for_window(live, HistoryWindow::new(0, 3_600));
        assert_eq!(zoomed.resolution, HistoryResolution::Minute);
        assert_eq!(zoomed.len(), 60);
        assert!(zoomed
            .intervals()
            .iter()
            .all(|interval| interval.end - interval.start == 60));
        let partial = ChartBucketPlan::for_window(
            live,
            HistoryWindow::new(0, 180 * MINUTE_BUCKET_SECONDS + 1),
        );
        assert!(partial.len() <= CHART_MAX_BUCKETS);
        assert_eq!(
            partial.intervals()[partial.len() - 1].end,
            180 * MINUTE_BUCKET_SECONDS + 1
        );
    }

    #[test]
    fn series_in_window_caps_points_and_coarsens_resolution() {
        let mut dense = History::new();
        for second in 0..300 {
            assert!(dense.record(sample(second, second as f64)));
        }
        let dense_series = dense
            .series_in_window("m", HistoryWindow::new(0, 300), HistoryResolution::Raw)
            .unwrap();
        assert_eq!(dense_series.resolution, HistoryResolution::Minute);
        assert_eq!(dense_series.len(), 5);
        assert!(dense_series.len() <= CHART_MAX_BUCKETS);
        assert_eq!(
            dense_series
                .points
                .iter()
                .map(|point| point.aggregate.count)
                .sum::<u64>(),
            300
        );

        let mut daily = History::new();
        let day = DAY_BUCKET_SECONDS;
        for day_index in 0..365 {
            assert!(daily.record(sample(day_index * day, day_index as f64)));
        }
        let daily_series = daily
            .series_in_window(
                "m",
                HistoryWindow::new(0, 365 * day),
                HistoryResolution::Day,
            )
            .unwrap();
        assert_eq!(daily_series.resolution, HistoryResolution::Day);
        assert_eq!(daily_series.len(), 122);
        assert!(daily_series.len() <= CHART_MAX_BUCKETS);
        assert_eq!(
            daily_series
                .points
                .iter()
                .map(|point| point.aggregate.count)
                .sum::<u64>(),
            365
        );

        let mut minutes = History::new();
        for minute in 0..360 {
            assert!(minutes.record(sample(minute * MINUTE_BUCKET_SECONDS, minute as f64)));
        }
        let live_window = HistoryWindow::new(0, 6 * HOUR_BUCKET_SECONDS);
        let buckets = minutes
            .chart_buckets("m", Range::Live, live_window)
            .unwrap();
        assert_eq!(buckets.len(), CHART_MAX_BUCKETS);
        assert_eq!(buckets[0].average, Some(0.5));
        assert_eq!(buckets[0].observations, 2);
        assert_eq!(buckets[179].average, Some(358.5));
        assert_eq!(buckets[179].observations, 2);
        assert_eq!(
            buckets
                .iter()
                .map(|bucket| bucket.observations)
                .sum::<u64>(),
            360
        );
        let capped = minutes
            .series_in_window("m", live_window, HistoryResolution::Minute)
            .unwrap();
        assert_eq!(capped.resolution, HistoryResolution::Hour);
        assert_eq!(capped.len(), 6);
        assert!(capped.len() <= CHART_MAX_BUCKETS);
    }

    #[test]
    fn prune_before_drops_old_days_and_keeps_newer_ones() {
        let day = DAY_BUCKET_SECONDS;
        let mut history = History::new();
        for d in 0..10 {
            assert!(history.record(sample(d * day + 1, d as f64)));
        }
        let cutoff = 5 * day;
        assert!(history.prune_before(cutoff));
        // Older days are gone; the cutoff day and newer are retained.
        let month = history.series("m", Range::Month).unwrap();
        assert!(month.points.iter().all(|point| point.at >= cutoff));
        assert!(month.points.iter().any(|point| point.at >= 9 * day));
        // Pruning again with the same cutoff removes nothing.
        assert!(!history.prune_before(cutoff));
        // A far-future cutoff drops every metric.
        assert!(history.prune_before(100 * day));
        assert!(history.is_empty());
        assert_eq!(history.tracking_started_at(), None);
    }
}
