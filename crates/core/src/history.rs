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
}
