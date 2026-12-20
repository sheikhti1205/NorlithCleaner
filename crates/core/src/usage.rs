//! Complete local usage archive for the Usage history page.
//!
//! Nothing here reads the clock, the local timezone or files: timestamps come
//! from the caller and the store layer owns reading and writing the versioned
//! JSON document. Every calendar bucket is a timezone-neutral UTC day index
//! derived with Euclidean division from Unix time (`at_ms.div_euclid(DAY_MS)`),
//! so day boundaries never depend on the machine's timezone or daylight saving.
//!
//! # Complete archive growth policy
//!
//! There is no automatic pruning and no cap that silently drops recorded
//! history. Every recorded daily summary, foreground session, app lifetime
//! total, battery session and metric day aggregate stays in the archive until
//! the caller explicitly calls [`UsageStore::clear`]. Growth is linear in real
//! activity: at most one day bucket per app per active UTC day, one foreground
//! session per observed foreground change, one battery session per observed
//! charge/discharge stretch, and one metric day aggregate per metric per active
//! day. The store layer may rotate complete monthly files or export them, but
//! must preserve every record when loading or merging.
//!
//! # Honest limits
//!
//! Foreground activations are observed foreground changes between samples, not
//! true launches or clicks. Memory and CPU figures are attributed by executable
//! and may aggregate multi-process apps. Battery averages use complete
//! discharging sessions with real readings; partial sessions keep an explicit
//! reason. No per-process battery drain is recorded, because Windows does not
//! expose a reliable source for it, and no expected battery lifespan in years is
//! invented.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{json, Map, Value};

/// Version written in the usage archive JSON document.
pub const USAGE_SCHEMA_VERSION: u32 = 1;

/// Seconds in one UTC day.
pub const SECONDS_PER_DAY: i64 = 86_400;
/// Milliseconds in one hour.
pub const HOUR_MS: i64 = 3_600_000;
/// Milliseconds in one UTC day.
pub const DAY_MS: i64 = 86_400_000;

/// Partial reason when a battery session has fewer than two readings.
pub const BATTERY_PARTIAL_FEWER_THAN_TWO_SAMPLES: &str = "fewer than two samples";
/// Partial reason when a battery session has no elapsed time.
pub const BATTERY_PARTIAL_ZERO_DURATION: &str = "zero duration";
/// Partial reason when a battery session lacks a valid start or end percent.
pub const BATTERY_PARTIAL_MISSING_PERCENT: &str = "missing battery percent";

/// Why expected battery lifespan years are never shown.
pub const BATTERY_LIFESPAN_UNAVAILABLE_REASON: &str = "Windows does not expose a verified battery lifespan rating or a long-term capacity trend, so expected lifespan years are unavailable.";

/// Why no per-process battery drain is shown.
pub const PER_PROCESS_BATTERY_UNAVAILABLE_REASON: &str = "Windows does not expose reliable per-process battery drain; no per-app battery use is recorded.";

/// Why a percentage comparison cannot be shown.
pub const NO_BASELINE_DATA_REASON: &str =
    "No data was recorded in the baseline period; a percentage change is unavailable.";
/// Why a percentage comparison cannot be shown when the baseline is zero.
pub const ZERO_BASELINE_REASON: &str =
    "The baseline value is zero; a percentage change is not defined.";

/// Why a usage JSON document could not be read, validated or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageError {
    MalformedJson(String),
    InvalidDocument(String),
    UnsupportedVersion(i64),
    Serialize(String),
}

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UsageError::MalformedJson(message) => {
                write!(formatter, "The usage archive is not valid JSON: {message}")
            }
            UsageError::InvalidDocument(message) => formatter.write_str(message),
            UsageError::UnsupportedVersion(version) => {
                write!(
                    formatter,
                    "The usage archive schema version {version} is not supported."
                )
            }
            UsageError::Serialize(message) => {
                write!(
                    formatter,
                    "The usage archive could not be written: {message}"
                )
            }
        }
    }
}

impl std::error::Error for UsageError {}

/// Timezone-neutral UTC day index from Unix seconds.
pub fn utc_day_index_from_seconds(at_seconds: i64) -> i64 {
    at_seconds.div_euclid(SECONDS_PER_DAY)
}

/// Timezone-neutral UTC day index from Unix milliseconds.
pub fn utc_day_index_from_ms(at_ms: i64) -> i64 {
    at_ms.div_euclid(DAY_MS)
}

/// First millisecond of a UTC day index, saturating at the `i64` limits.
pub fn day_start_ms(day: i64) -> i64 {
    day.saturating_mul(DAY_MS)
}

/// Exclusive end millisecond of a UTC day index, saturating at the `i64` limits.
pub fn day_end_ms_exclusive(day: i64) -> i64 {
    day.saturating_add(1).saturating_mul(DAY_MS)
}

/// A proleptic Gregorian calendar date derived from a UTC day index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CivilDate {
    pub year: i64,
    pub month: u32,
    pub day: u32,
}

/// Converts a UTC day index to a civil date without consulting any timezone.
pub fn civil_date_from_day(day: i64) -> CivilDate {
    let z = i128::from(day) + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day_of_month = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    let year = i64::try_from(year).unwrap_or(if year < 0 { i64::MIN } else { i64::MAX });
    CivilDate {
        year,
        month: month as u32,
        day: day_of_month as u32,
    }
}

/// Converts a valid proleptic Gregorian date to a UTC day index.
pub fn day_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day > max_day {
        return None;
    }
    let y = i128::from(year) - if month <= 2 { 1 } else { 0 };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = i128::from(month) + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i128::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    i64::try_from(days).ok()
}

/// Month index where `1970-01` is zero; `year` may be any representable year.
pub fn month_index(year: i64, month: u32) -> Option<i64> {
    if !(1..=12).contains(&month) {
        return None;
    }
    year.checked_sub(1970)?
        .checked_mul(12)?
        .checked_add(i64::from(month) - 1)
}

/// Year and 1-based month for a month index.
pub fn month_parts(index: i64) -> (i64, u32) {
    let year = index.div_euclid(12) + 1970;
    let month = (index.rem_euclid(12) + 1) as u32;
    (year, month)
}

/// First day inclusive and last day exclusive for a month index.
pub fn month_day_bounds(index: i64) -> Option<(i64, i64)> {
    let (year, month) = month_parts(index);
    let start = day_from_civil(year, month, 1)?;
    let (next_year, next_month) = if month == 12 {
        (year.checked_add(1)?, 1)
    } else {
        (year, month + 1)
    };
    let end = day_from_civil(next_year, next_month, 1)?;
    Some((start, end))
}

/// A calendar range for usage queries. Days and months are UTC day/month indexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsageRange {
    Day(i64),
    Month(i64),
    AllTime,
}

impl UsageRange {
    pub fn month(year: i64, month: u32) -> Option<Self> {
        month_index(year, month).map(UsageRange::Month)
    }

    /// Bounded day window `[start_day, end_day_exclusive)` or all time.
    pub fn day_bounds(self) -> Option<(i64, i64)> {
        match self {
            UsageRange::Day(day) => day.checked_add(1).map(|end| (day, end)),
            UsageRange::Month(index) => month_day_bounds(index),
            UsageRange::AllTime => None,
        }
    }

    pub fn contains_day(self, day: i64) -> bool {
        match self.day_bounds() {
            Some((start, end)) => day >= start && day < end,
            None => true,
        }
    }

    pub fn label(self) -> String {
        match self {
            UsageRange::Day(day) => {
                let date = civil_date_from_day(day);
                format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
            }
            UsageRange::Month(index) => {
                let (year, month) = month_parts(index);
                format!("{year:04}-{month:02}")
            }
            UsageRange::AllTime => "All time".to_string(),
        }
    }
}

/// Usage accumulated in one UTC day for one app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppDayUsage {
    pub foreground_ms: u64,
    pub observed_activations: u64,
    pub cpu_time_ms: u64,
    pub working_set_byte_ms: u64,
    pub peak_working_set_bytes: u64,
}

impl AppDayUsage {
    fn is_empty(&self) -> bool {
        self.foreground_ms == 0
            && self.observed_activations == 0
            && self.cpu_time_ms == 0
            && self.working_set_byte_ms == 0
            && self.peak_working_set_bytes == 0
    }

    fn merge(&mut self, other: &AppDayUsage) {
        self.foreground_ms = self.foreground_ms.saturating_add(other.foreground_ms);
        self.observed_activations = self
            .observed_activations
            .saturating_add(other.observed_activations);
        self.cpu_time_ms = self.cpu_time_ms.saturating_add(other.cpu_time_ms);
        self.working_set_byte_ms = self
            .working_set_byte_ms
            .saturating_add(other.working_set_byte_ms);
        if other.peak_working_set_bytes > self.peak_working_set_bytes {
            self.peak_working_set_bytes = other.peak_working_set_bytes;
        }
    }
}

/// Lifetime and per-day observed usage for one executable, keyed by its lowercased path.
#[derive(Debug, Clone, PartialEq)]
pub struct AppUsage {
    pub executable_key: String,
    pub executable_path: String,
    pub display_name: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub foreground_ms: u64,
    /// Observed foreground changes into this app, not sample count.
    pub observed_activations: u64,
    pub peak_working_set_bytes: u64,
    /// Working set integrated over time between memory samples, in byte-milliseconds.
    pub working_set_byte_ms: u64,
    pub cpu_time_ms: u64,
    /// Complete daily archive keyed by UTC day index; never pruned automatically.
    pub daily: BTreeMap<i64, AppDayUsage>,
    /// Previous memory sample used to integrate `working_set_byte_ms`.
    pub last_memory_at_ms: Option<i64>,
    /// Working set reported at `last_memory_at_ms`.
    pub last_working_set_bytes: u64,
}

impl AppUsage {
    fn new(
        executable_key: String,
        executable_path: String,
        display_name: String,
        at_ms: i64,
    ) -> Self {
        Self {
            executable_key,
            executable_path,
            display_name,
            first_seen_ms: at_ms,
            last_seen_ms: at_ms,
            foreground_ms: 0,
            observed_activations: 0,
            peak_working_set_bytes: 0,
            working_set_byte_ms: 0,
            cpu_time_ms: 0,
            daily: BTreeMap::new(),
            last_memory_at_ms: None,
            last_working_set_bytes: 0,
        }
    }

    fn day_mut(&mut self, day: i64) -> &mut AppDayUsage {
        self.daily.entry(day).or_default()
    }

    fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "executableKey".to_string(),
            Value::String(self.executable_key.clone()),
        );
        object.insert(
            "executablePath".to_string(),
            Value::String(self.executable_path.clone()),
        );
        object.insert(
            "displayName".to_string(),
            Value::String(self.display_name.clone()),
        );
        object.insert("firstSeenMs".to_string(), json!(self.first_seen_ms));
        object.insert("lastSeenMs".to_string(), json!(self.last_seen_ms));
        object.insert("foregroundMs".to_string(), json!(self.foreground_ms));
        object.insert(
            "observedActivations".to_string(),
            json!(self.observed_activations),
        );
        object.insert(
            "peakWorkingSetBytes".to_string(),
            json!(self.peak_working_set_bytes),
        );
        object.insert(
            "workingSetByteMs".to_string(),
            json!(self.working_set_byte_ms),
        );
        object.insert("cpuTimeMs".to_string(), json!(self.cpu_time_ms));
        if let Some(at) = self.last_memory_at_ms {
            object.insert("lastMemoryAtMs".to_string(), json!(at));
        }
        object.insert(
            "lastWorkingSetBytes".to_string(),
            json!(self.last_working_set_bytes),
        );
        object.insert(
            "daily".to_string(),
            Value::Array(
                self.daily
                    .iter()
                    .map(|(day, usage)| {
                        json!({
                            "day": day,
                            "foregroundMs": usage.foreground_ms,
                            "observedActivations": usage.observed_activations,
                            "cpuTimeMs": usage.cpu_time_ms,
                            "workingSetByteMs": usage.working_set_byte_ms,
                            "peakWorkingSetBytes": usage.peak_working_set_bytes,
                        })
                    })
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let path = object
            .get("executablePath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let stored_key = object
            .get("executableKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let executable_key = if stored_key.is_empty() {
            normalize_executable_key(&path)?
        } else {
            stored_key.to_lowercase()
        };
        if executable_key.is_empty() {
            return None;
        }
        let executable_path = if path.is_empty() {
            executable_key.clone()
        } else {
            path
        };
        let display_name = object
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let display_name = if display_name.is_empty() {
            executable_path.clone()
        } else {
            display_name.to_string()
        };
        let first_seen_ms = object
            .get("firstSeenMs")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let last_seen_ms = object
            .get("lastSeenMs")
            .and_then(Value::as_i64)
            .unwrap_or(first_seen_ms)
            .max(first_seen_ms);
        let daily = parse_app_days(object.get("daily"));
        Some(Self {
            executable_key,
            executable_path,
            display_name,
            first_seen_ms,
            last_seen_ms,
            foreground_ms: object
                .get("foregroundMs")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            observed_activations: object
                .get("observedActivations")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            peak_working_set_bytes: object
                .get("peakWorkingSetBytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            working_set_byte_ms: object
                .get("workingSetByteMs")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cpu_time_ms: object.get("cpuTimeMs").and_then(Value::as_u64).unwrap_or(0),
            daily,
            last_memory_at_ms: object.get("lastMemoryAtMs").and_then(Value::as_i64),
            last_working_set_bytes: object
                .get("lastWorkingSetBytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }
}

fn normalize_executable_key(executable_path: &str) -> Option<String> {
    let trimmed = executable_path.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_lowercase())
    }
}

fn parse_app_days(value: Option<&Value>) -> BTreeMap<i64, AppDayUsage> {
    let mut days: BTreeMap<i64, AppDayUsage> = BTreeMap::new();
    if let Some(Value::Array(items)) = value {
        for item in items {
            let Some(object) = item.as_object() else {
                continue;
            };
            let Some(day) = object
                .get("day")
                .or_else(|| object.get("bucket"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let usage = AppDayUsage {
                foreground_ms: object
                    .get("foregroundMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                observed_activations: object
                    .get("observedActivations")
                    .or_else(|| object.get("activations"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                cpu_time_ms: object.get("cpuTimeMs").and_then(Value::as_u64).unwrap_or(0),
                working_set_byte_ms: object
                    .get("workingSetByteMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                peak_working_set_bytes: object
                    .get("peakWorkingSetBytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            };
            days.entry(day).or_default().merge(&usage);
        }
    }
    days
}

/// One observed foreground stretch of an executable.
///
/// The span is `start_ms..=end_ms` derived from observations; `foreground_ms`
/// is the observed active time within it (idle and locked periods add nothing).
/// `cpu_time_ms`, `peak_working_set_bytes` and `working_set_byte_ms` record
/// samples observed while this foreground session was open, not the process's
/// whole background lifetime.
#[derive(Debug, Clone, PartialEq)]
pub struct AppForegroundSession {
    pub id: u64,
    pub executable_key: String,
    pub executable_path: String,
    pub display_name: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub foreground_ms: u64,
    pub observed_activations: u64,
    pub cpu_time_ms: u64,
    pub peak_working_set_bytes: u64,
    pub working_set_byte_ms: u64,
}

impl AppForegroundSession {
    /// Observed span in milliseconds, saturating at zero for malformed fields.
    pub fn duration_ms(&self) -> u64 {
        if self.end_ms > self.start_ms {
            self.end_ms.saturating_sub(self.start_ms) as u64
        } else {
            0
        }
    }

    /// UTC day index on which the session started.
    pub fn start_day(&self) -> i64 {
        utc_day_index_from_ms(self.start_ms)
    }

    /// UTC day index on which the session ended.
    pub fn end_day(&self) -> i64 {
        utc_day_index_from_ms(self.end_ms)
    }

    fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_string(), json!(self.id));
        object.insert(
            "executableKey".to_string(),
            Value::String(self.executable_key.clone()),
        );
        object.insert(
            "executablePath".to_string(),
            Value::String(self.executable_path.clone()),
        );
        object.insert(
            "displayName".to_string(),
            Value::String(self.display_name.clone()),
        );
        object.insert("startMs".to_string(), json!(self.start_ms));
        object.insert("endMs".to_string(), json!(self.end_ms));
        object.insert("foregroundMs".to_string(), json!(self.foreground_ms));
        object.insert(
            "observedActivations".to_string(),
            json!(self.observed_activations),
        );
        object.insert("cpuTimeMs".to_string(), json!(self.cpu_time_ms));
        object.insert(
            "peakWorkingSetBytes".to_string(),
            json!(self.peak_working_set_bytes),
        );
        object.insert(
            "workingSetByteMs".to_string(),
            json!(self.working_set_byte_ms),
        );
        Value::Object(object)
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let start_ms = object.get("startMs")?.as_i64()?;
        let end_ms = object
            .get("endMs")
            .and_then(Value::as_i64)
            .unwrap_or(start_ms)
            .max(start_ms);
        let path = object
            .get("executablePath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let stored_key = object
            .get("executableKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let executable_key = if stored_key.is_empty() {
            normalize_executable_key(&path)?
        } else {
            stored_key.to_lowercase()
        };
        if executable_key.is_empty() {
            return None;
        }
        let executable_path = if path.is_empty() {
            executable_key.clone()
        } else {
            path
        };
        let display_name = object
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let display_name = if display_name.is_empty() {
            executable_path.clone()
        } else {
            display_name.to_string()
        };
        Some(Self {
            id: object.get("id").and_then(Value::as_u64).unwrap_or(0),
            executable_key,
            executable_path,
            display_name,
            start_ms,
            end_ms,
            foreground_ms: object
                .get("foregroundMs")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            observed_activations: object
                .get("observedActivations")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            cpu_time_ms: object.get("cpuTimeMs").and_then(Value::as_u64).unwrap_or(0),
            peak_working_set_bytes: object
                .get("peakWorkingSetBytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            working_set_byte_ms: object
                .get("workingSetByteMs")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }
}

/// Whether a battery session is charging or discharging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySessionKind {
    Charging,
    Discharging,
}

impl BatterySessionKind {
    pub fn name(self) -> &'static str {
        match self {
            BatterySessionKind::Charging => "Charging",
            BatterySessionKind::Discharging => "Discharging",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("Charging") {
            Some(BatterySessionKind::Charging)
        } else if trimmed.eq_ignore_ascii_case("Discharging") {
            Some(BatterySessionKind::Discharging)
        } else {
            None
        }
    }
}

/// One observed charging or discharging stretch.
///
/// A session is open while `complete` is false and `partial_reason` is none.
/// End readings keep the latest valid sample for the current end time.
#[derive(Debug, Clone, PartialEq)]
pub struct BatterySession {
    pub id: u64,
    pub start_ms: i64,
    /// Latest sample time (or closing time) in the session, never before `start_ms`.
    pub end_ms: i64,
    pub kind: BatterySessionKind,
    pub start_percent: Option<f64>,
    pub end_percent: Option<f64>,
    /// Battery capacity readings in mWh, when Windows exposed them.
    pub start_capacity_mwh: Option<f64>,
    pub end_capacity_mwh: Option<f64>,
    /// Power readings in watts for this session's kind, when exposed.
    pub start_watts: Option<f64>,
    pub end_watts: Option<f64>,
    pub sample_count: u32,
    pub complete: bool,
    pub partial_reason: Option<String>,
}

impl BatterySession {
    fn is_open(&self) -> bool {
        !self.complete && self.partial_reason.is_none()
    }

    /// Observed session duration, saturating at zero for malformed fields.
    pub fn duration_ms(&self) -> u64 {
        if self.end_ms > self.start_ms {
            self.end_ms.saturating_sub(self.start_ms) as u64
        } else {
            0
        }
    }

    /// Mean of the valid start and end watt readings, or none when neither is usable.
    pub fn average_watts(&self) -> Option<f64> {
        let mut sum = 0.0;
        let mut count = 0u32;
        for value in [self.start_watts, self.end_watts] {
            if let Some(watts) = value {
                if watts.is_finite() && watts >= 0.0 {
                    sum += watts;
                    count += 1;
                }
            }
        }
        if count == 0 {
            None
        } else {
            let average = sum / f64::from(count);
            if average.is_finite() {
                Some(average)
            } else {
                None
            }
        }
    }

    /// Observed percent drop per hour for a discharging session.
    ///
    /// Returns none for charging sessions, missing or invalid percent readings,
    /// zero duration, or a percent that did not fall.
    pub fn discharge_percent_per_hour(&self) -> Option<f64> {
        if self.kind != BatterySessionKind::Discharging {
            return None;
        }
        let start = self.start_percent?;
        let end = self.end_percent?;
        if !valid_percent(start) || !valid_percent(end) {
            return None;
        }
        let duration_ms = self.duration_ms();
        if duration_ms == 0 {
            return None;
        }
        let drop = start - end;
        if !drop.is_finite() || drop < 0.0 {
            return None;
        }
        let hours = duration_ms as f64 / HOUR_MS as f64;
        let rate = drop / hours;
        if rate.is_finite() && rate >= 0.0 {
            Some(rate)
        } else {
            None
        }
    }

    fn overlap_ms(&self, start_ms: i64, end_ms_exclusive: i64) -> u64 {
        if end_ms_exclusive <= start_ms {
            return 0;
        }
        let start = self.start_ms.max(start_ms);
        let end = self.end_ms.min(end_ms_exclusive);
        if end > start {
            end.saturating_sub(start) as u64
        } else {
            0
        }
    }

    fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("id".to_string(), json!(self.id));
        object.insert("startMs".to_string(), json!(self.start_ms));
        object.insert("endMs".to_string(), json!(self.end_ms));
        object.insert(
            "kind".to_string(),
            Value::String(self.kind.name().to_string()),
        );
        insert_optional_number(&mut object, "startPercent", self.start_percent);
        insert_optional_number(&mut object, "endPercent", self.end_percent);
        insert_optional_number(&mut object, "startCapacityMwh", self.start_capacity_mwh);
        insert_optional_number(&mut object, "endCapacityMwh", self.end_capacity_mwh);
        insert_optional_number(&mut object, "startWatts", self.start_watts);
        insert_optional_number(&mut object, "endWatts", self.end_watts);
        object.insert("sampleCount".to_string(), json!(self.sample_count));
        object.insert("complete".to_string(), json!(self.complete));
        if let Some(reason) = &self.partial_reason {
            object.insert("partialReason".to_string(), Value::String(reason.clone()));
        }
        Value::Object(object)
    }

    fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let kind = BatterySessionKind::parse(object.get("kind")?.as_str()?)?;
        let start_ms = object.get("startMs")?.as_i64()?;
        let end_ms = object
            .get("endMs")
            .and_then(Value::as_i64)
            .unwrap_or(start_ms)
            .max(start_ms);
        let id = object.get("id").and_then(Value::as_u64).unwrap_or(0);
        let complete = object
            .get("complete")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let partial_reason = if complete {
            None
        } else {
            object
                .get("partialReason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(str::to_string)
        };
        let sample_count = object
            .get("sampleCount")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .min(u64::from(u32::MAX)) as u32;
        Some(Self {
            id,
            start_ms,
            end_ms,
            kind,
            start_percent: sanitize_percent(object.get("startPercent").and_then(Value::as_f64)),
            end_percent: sanitize_percent(object.get("endPercent").and_then(Value::as_f64)),
            start_capacity_mwh: sanitize_capacity_mwh(
                object.get("startCapacityMwh").and_then(Value::as_f64),
            ),
            end_capacity_mwh: sanitize_capacity_mwh(
                object.get("endCapacityMwh").and_then(Value::as_f64),
            ),
            start_watts: sanitize_watts(object.get("startWatts").and_then(Value::as_f64)),
            end_watts: sanitize_watts(object.get("endWatts").and_then(Value::as_f64)),
            sample_count,
            complete,
            partial_reason,
        })
    }
}

/// Summary derived from stored battery sessions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BatterySummary {
    pub total_sessions: usize,
    pub completed_sessions: usize,
    pub partial_sessions: usize,
    /// Total observed discharging time, in whole seconds.
    pub total_on_battery_seconds: u64,
    /// Mean discharge rate across completed discharging sessions with valid percent readings.
    pub average_discharge_percent_per_hour: Option<f64>,
    /// Mean discharge power across completed discharging sessions with valid watt readings.
    pub average_watts: Option<f64>,
}

/// Battery health as a percentage of design capacity, clamped to 0..=100.
///
/// Returns none unless both capacities are finite and above zero.
pub fn health_percent(full_mwh: f64, design_mwh: f64) -> Option<f64> {
    if !full_mwh.is_finite() || !design_mwh.is_finite() || full_mwh <= 0.0 || design_mwh <= 0.0 {
        return None;
    }
    let percent = (full_mwh / design_mwh) * 100.0;
    if percent.is_finite() {
        Some(percent.clamp(0.0, 100.0))
    } else {
        None
    }
}

/// Estimated discharge percent per hour from constant power and full capacity.
///
/// Returns none unless both arguments are finite and above zero.
pub fn discharge_percent_per_hour(watts: f64, full_capacity_mwh: f64) -> Option<f64> {
    if !watts.is_finite()
        || !full_capacity_mwh.is_finite()
        || watts <= 0.0
        || full_capacity_mwh <= 0.0
    {
        return None;
    }
    let rate = watts * 100_000.0 / full_capacity_mwh;
    if rate.is_finite() && rate > 0.0 {
        Some(rate)
    } else {
        None
    }
}

/// Estimated remaining runtime in hours at constant power.
///
/// This is an estimate from the supplied percent, full capacity and power, not
/// a prediction of battery lifespan. Returns none for invalid or out-of-range
/// inputs.
pub fn remaining_hours(percent: f64, full_capacity_mwh: f64, watts: f64) -> Option<f64> {
    if !percent.is_finite() || !full_capacity_mwh.is_finite() || !watts.is_finite() {
        return None;
    }
    if !(0.0..=100.0).contains(&percent) || full_capacity_mwh <= 0.0 || watts <= 0.0 {
        return None;
    }
    let hours = full_capacity_mwh * percent / (watts * 100_000.0);
    if hours.is_finite() {
        Some(hours)
    } else {
        None
    }
}

/// Battery health from real Windows readings only, with an honest reason when missing.
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryHealth {
    pub health_percent: Option<f64>,
    pub cycle_count: Option<u32>,
    pub unavailable_reason: Option<&'static str>,
}

/// Derives health from optional real readings; never guesses a missing capacity.
pub fn battery_health(
    full_charge_capacity_mwh: Option<f64>,
    design_capacity_mwh: Option<f64>,
    cycle_count: Option<f64>,
) -> BatteryHealth {
    let cycle_count = cycle_count.and_then(|value| {
        if value.is_finite() && value > 0.0 && value <= f64::from(u32::MAX) {
            Some(value.round() as u32)
        } else {
            None
        }
    });
    let (full, design) = match (full_charge_capacity_mwh, design_capacity_mwh) {
        (Some(full), Some(design)) => (full, design),
        (None, _) => {
            return BatteryHealth {
                health_percent: None,
                cycle_count,
                unavailable_reason: Some("The battery did not report a full-charge capacity."),
            }
        }
        (_, None) => {
            return BatteryHealth {
                health_percent: None,
                cycle_count,
                unavailable_reason: Some("The battery did not report a design capacity."),
            }
        }
    };
    match health_percent(full, design) {
        Some(percent) => BatteryHealth {
            health_percent: Some(percent),
            cycle_count,
            unavailable_reason: None,
        },
        None => BatteryHealth {
            health_percent: None,
            cycle_count,
            unavailable_reason: Some("The reported battery capacities are not usable."),
        },
    }
}

/// Expected battery lifespan outcome. It is always unavailable: no verified
/// rating or long-term capacity trend is recorded, so no years are invented.
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryLifespan {
    pub expected_years: Option<f64>,
    pub unavailable_reason: &'static str,
}

/// Returns the honest unavailable lifespan state for the Usage history page.
pub fn battery_lifespan() -> BatteryLifespan {
    BatteryLifespan {
        expected_years: None,
        unavailable_reason: BATTERY_LIFESPAN_UNAVAILABLE_REASON,
    }
}

fn valid_percent(value: f64) -> bool {
    value.is_finite() && (0.0..=100.0).contains(&value)
}

fn sanitize_percent(value: Option<f64>) -> Option<f64> {
    let value = value?;
    if value.is_finite() {
        Some(value.clamp(0.0, 100.0))
    } else {
        None
    }
}

fn sanitize_capacity_mwh(value: Option<f64>) -> Option<f64> {
    let value = value?;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

fn sanitize_watts(value: Option<f64>) -> Option<f64> {
    let value = value?;
    if value.is_finite() && value >= 0.0 {
        Some(value)
    } else {
        None
    }
}

fn insert_optional_number(object: &mut Map<String, Value>, key: &str, value: Option<f64>) {
    if let Some(number) = value {
        if number.is_finite() {
            object.insert(key.to_string(), json!(number));
        }
    }
}

fn finite_number(value: Option<&Value>) -> Option<f64> {
    let number = value?.as_f64()?;
    if number.is_finite() {
        Some(number)
    } else {
        None
    }
}

/// Aggregated statistics for one metric in a UTC day or over all recorded time.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MetricAggregate {
    pub count: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
    pub last: f64,
}

impl MetricAggregate {
    pub const EMPTY: MetricAggregate = MetricAggregate {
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
        if !value.is_finite() {
            return;
        }
        if self.count == 0 {
            *self = Self::single(value);
            return;
        }
        self.count = self.count.saturating_add(1);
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
    pub fn merge(&mut self, other: &MetricAggregate) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = *other;
            return;
        }
        self.count = self.count.saturating_add(other.count);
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

    pub fn is_valid(&self) -> bool {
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
        let sum = finite_number(object.get("sum"))?;
        let min = finite_number(object.get("min"))?;
        let max = finite_number(object.get("max"))?;
        let last = finite_number(object.get("last"))?;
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

/// Complete daily metric archive for one metric.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricUsage {
    pub unit: String,
    pub days: BTreeMap<i64, MetricAggregate>,
    pub lifetime: MetricAggregate,
}

impl MetricUsage {
    fn new(unit: String) -> Self {
        Self {
            unit,
            days: BTreeMap::new(),
            lifetime: MetricAggregate::EMPTY,
        }
    }

    fn record_aggregate(&mut self, day: i64, aggregate: &MetricAggregate) -> bool {
        if aggregate.is_empty() || !aggregate.is_valid() {
            return false;
        }
        let latest_day = self.days.keys().next_back().copied();
        self.days
            .entry(day)
            .and_modify(|existing| existing.merge(aggregate))
            .or_insert(*aggregate);
        self.lifetime.merge(aggregate);
        if latest_day.is_some_and(|latest| day < latest) {
            if let Some((_, latest)) = self.days.iter().next_back() {
                self.lifetime.last = latest.last;
            }
        }
        true
    }

    fn to_value(&self, metric: &str) -> Value {
        let mut object = Map::new();
        object.insert("metric".to_string(), Value::String(metric.to_string()));
        object.insert("unit".to_string(), Value::String(self.unit.clone()));
        object.insert("lifetime".to_string(), self.lifetime.to_value());
        object.insert(
            "days".to_string(),
            Value::Array(
                self.days
                    .iter()
                    .map(|(day, aggregate)| {
                        let mut entry = match aggregate.to_value() {
                            Value::Object(map) => map,
                            _ => Map::new(),
                        };
                        entry.insert("day".to_string(), json!(day));
                        Value::Object(entry)
                    })
                    .collect(),
            ),
        );
        Value::Object(object)
    }

    fn from_value(value: &Value) -> Option<(String, Self)> {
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
        let mut days = BTreeMap::new();
        if let Some(Value::Array(items)) = object.get("days") {
            for item in items {
                let Some(entry) = item.as_object() else {
                    continue;
                };
                let Some(day) = entry.get("day").and_then(Value::as_i64) else {
                    continue;
                };
                if let Some(aggregate) = MetricAggregate::from_value(item) {
                    days.entry(day)
                        .and_modify(|existing: &mut MetricAggregate| existing.merge(&aggregate))
                        .or_insert(aggregate);
                }
            }
        }
        let mut lifetime = object
            .get("lifetime")
            .and_then(MetricAggregate::from_value)
            .unwrap_or(MetricAggregate::EMPTY);
        if lifetime.is_empty() {
            let mut merged = MetricAggregate::EMPTY;
            for aggregate in days.values() {
                merged.merge(aggregate);
            }
            lifetime = merged;
        }
        Some((
            metric.to_string(),
            Self {
                unit,
                days,
                lifetime,
            },
        ))
    }
}

/// App usage summed over a range, for lists and exports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUsageSummary {
    pub executable_key: String,
    pub executable_path: String,
    pub display_name: String,
    pub foreground_ms: u64,
    pub observed_activations: u64,
    pub peak_working_set_bytes: u64,
    pub working_set_byte_ms: u64,
    pub cpu_time_ms: u64,
}

impl AppUsageSummary {
    /// Metric value for sorting and display; zero means no recorded value.
    pub fn metric(&self, metric: AppMetric) -> u64 {
        match metric {
            AppMetric::Foreground => self.foreground_ms,
            AppMetric::Activations => self.observed_activations,
            AppMetric::PeakMemory => self.peak_working_set_bytes,
            AppMetric::WeightedMemory => self.working_set_byte_ms,
            AppMetric::Cpu => self.cpu_time_ms,
        }
    }
}

/// Ranking metric for app usage summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppMetric {
    Foreground,
    Activations,
    PeakMemory,
    WeightedMemory,
    Cpu,
}

impl AppMetric {
    pub const ALL: [AppMetric; 5] = [
        AppMetric::Foreground,
        AppMetric::Activations,
        AppMetric::PeakMemory,
        AppMetric::WeightedMemory,
        AppMetric::Cpu,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AppMetric::Foreground => "Foreground",
            AppMetric::Activations => "Activations",
            AppMetric::PeakMemory => "Peak memory",
            AppMetric::WeightedMemory => "Weighted memory",
            AppMetric::Cpu => "CPU time",
        }
    }
}

/// One metric's aggregate for one UTC day.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricDaySummary {
    pub metric: String,
    pub unit: String,
    pub day: i64,
    pub aggregate: MetricAggregate,
}

/// One metric aggregated over a range.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricRangeSummary {
    pub metric: String,
    pub unit: String,
    pub aggregate: MetricAggregate,
}

/// Summary of one UTC calendar day for the Usage history calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct CalendarDaySummary {
    pub day: i64,
    pub year: i64,
    pub month: u32,
    pub day_of_month: u32,
    pub has_data: bool,
    pub foreground_ms: u64,
    pub observed_activations: u64,
    pub cpu_time_ms: u64,
    pub working_set_byte_ms: u64,
    pub peak_working_set_bytes: u64,
    pub app_count: usize,
    pub battery_sessions: usize,
    pub battery_charging_ms: u64,
    pub battery_discharging_ms: u64,
    pub metric_samples: u64,
}

/// Recorded totals and coverage for one range.
#[derive(Debug, Clone, PartialEq)]
pub struct UsagePeriodSummary {
    pub range: UsageRange,
    pub first_recorded_day: Option<i64>,
    pub last_recorded_day: Option<i64>,
    pub recorded_days: usize,
    pub earliest_recorded_ms: Option<i64>,
    pub latest_recorded_ms: Option<i64>,
    /// Observed span between the earliest and latest recorded timestamp in the
    /// range; day-granularity records cover their whole UTC day.
    pub recorded_duration_ms: u64,
    pub foreground_ms: u64,
    pub observed_activations: u64,
    pub cpu_time_ms: u64,
    pub working_set_byte_ms: u64,
    pub peak_working_set_bytes: u64,
    pub battery_charging_ms: u64,
    pub battery_discharging_ms: u64,
    pub battery_charging_sessions: usize,
    pub battery_discharging_sessions: usize,
    pub metric_samples: u64,
}

/// Absolute difference and optional percentage change for one measured value.
///
/// The absolute delta is always available for recorded counts. A percentage is
/// only present when the baseline is above zero and the baseline period has
/// data; otherwise it is `None` with the reason recorded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricDelta {
    pub current: u64,
    pub baseline: u64,
    pub absolute_delta: i128,
    pub percent_change: Option<f64>,
    pub percent_unavailable_reason: Option<&'static str>,
}

/// Comparison between two recorded periods, with coverage carried for context.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageComparison {
    pub current: UsagePeriodSummary,
    pub baseline: UsagePeriodSummary,
    pub foreground: MetricDelta,
    pub observed_activations: MetricDelta,
    pub cpu_time: MetricDelta,
    pub working_set_byte_memory: MetricDelta,
    pub peak_working_set_bytes: MetricDelta,
    pub battery_charging_duration: MetricDelta,
    pub battery_discharging_duration: MetricDelta,
    pub recorded_duration: MetricDelta,
}

/// Compares one recorded count against another without inventing a percentage.
pub fn compare_metric(current: u64, baseline: u64) -> MetricDelta {
    compare_metric_with_context(current, baseline, true)
}

fn compare_metric_with_context(
    current: u64,
    baseline: u64,
    baseline_has_data: bool,
) -> MetricDelta {
    let absolute_delta = i128::from(current) - i128::from(baseline);
    if !baseline_has_data {
        return MetricDelta {
            current,
            baseline,
            absolute_delta,
            percent_change: None,
            percent_unavailable_reason: Some(NO_BASELINE_DATA_REASON),
        };
    }
    if baseline == 0 {
        return MetricDelta {
            current,
            baseline,
            absolute_delta,
            percent_change: None,
            percent_unavailable_reason: Some(ZERO_BASELINE_REASON),
        };
    }
    let percent = (i128::from(current) - i128::from(baseline)) as f64 / baseline as f64 * 100.0;
    if percent.is_finite() {
        MetricDelta {
            current,
            baseline,
            absolute_delta,
            percent_change: Some(percent),
            percent_unavailable_reason: None,
        }
    } else {
        MetricDelta {
            current,
            baseline,
            absolute_delta,
            percent_change: None,
            percent_unavailable_reason: Some(ZERO_BASELINE_REASON),
        }
    }
}

/// Complete local usage archive.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageStore {
    pub schema_version: u32,
    pub created_at_ms: i64,
    /// Apps keyed by lowercased executable path, iterated in key order.
    pub apps: BTreeMap<String, AppUsage>,
    /// Complete foreground session archive, sorted by start time and id.
    pub foreground_sessions: Vec<AppForegroundSession>,
    /// The session still receiving foreground samples, when one is open.
    pub open_foreground_session_id: Option<u64>,
    /// Complete battery session archive, sorted by start time and id.
    pub battery_sessions: Vec<BatterySession>,
    /// Per-metric daily aggregates and lifetime figures, never pruned automatically.
    pub metrics: BTreeMap<String, MetricUsage>,
}

impl Default for UsageStore {
    fn default() -> Self {
        Self::new(0)
    }
}

impl UsageStore {
    pub fn new(created_at_ms: i64) -> Self {
        Self {
            schema_version: USAGE_SCHEMA_VERSION,
            created_at_ms,
            apps: BTreeMap::new(),
            foreground_sessions: Vec::new(),
            open_foreground_session_id: None,
            battery_sessions: Vec::new(),
            metrics: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
            && self.foreground_sessions.is_empty()
            && self.battery_sessions.is_empty()
            && self.metrics.is_empty()
    }

    /// Looks up an app by path, case-insensitively.
    pub fn app(&self, executable_path: &str) -> Option<&AppUsage> {
        let key = normalize_executable_key(executable_path)?;
        self.apps.get(&key)
    }

    /// Removes all recorded usage, sessions, battery history and metric summaries.
    ///
    /// The schema version and `created_at_ms` stay, because no clock is read here.
    pub fn clear(&mut self) {
        self.apps.clear();
        self.foreground_sessions.clear();
        self.open_foreground_session_id = None;
        self.battery_sessions.clear();
        self.metrics.clear();
    }

    /// Validates invariants of the archive. Corrupt documents should normally be
    /// sanitized by `from_json`; this catches hand-built or merged invalid state.
    pub fn validate(&self) -> Result<(), UsageError> {
        if self.schema_version != USAGE_SCHEMA_VERSION {
            return Err(UsageError::UnsupportedVersion(i64::from(
                self.schema_version,
            )));
        }
        for (key, app) in &self.apps {
            if key.trim().is_empty() || app.executable_key != *key {
                return Err(UsageError::InvalidDocument(
                    "An app key does not match its map key.".to_string(),
                ));
            }
            if app.executable_key.trim().is_empty()
                || app.executable_key != app.executable_key.to_lowercase()
                || app.executable_path.trim().is_empty()
                || app.display_name.trim().is_empty()
            {
                return Err(UsageError::InvalidDocument(
                    "An app entry has an empty or unnormalized identity.".to_string(),
                ));
            }
            if app.first_seen_ms > app.last_seen_ms {
                return Err(UsageError::InvalidDocument(
                    "An app entry has last_seen_ms before first_seen_ms.".to_string(),
                ));
            }
        }
        let mut session_ids = BTreeSet::new();
        for session in &self.foreground_sessions {
            if session.id == 0 || !session_ids.insert(session.id) {
                return Err(UsageError::InvalidDocument(
                    "Foreground sessions must have unique non-zero ids.".to_string(),
                ));
            }
            if session.executable_key.trim().is_empty()
                || session.executable_path.trim().is_empty()
                || session.display_name.trim().is_empty()
            {
                return Err(UsageError::InvalidDocument(
                    "A foreground session has an empty executable identity.".to_string(),
                ));
            }
            if session.start_ms > session.end_ms {
                return Err(UsageError::InvalidDocument(
                    "A foreground session ends before it starts.".to_string(),
                ));
            }
        }
        if let Some(open_id) = self.open_foreground_session_id {
            if !session_ids.contains(&open_id) {
                return Err(UsageError::InvalidDocument(
                    "The open foreground session id does not exist.".to_string(),
                ));
            }
        }
        let mut battery_ids = BTreeSet::new();
        for session in &self.battery_sessions {
            if session.id == 0 || !battery_ids.insert(session.id) {
                return Err(UsageError::InvalidDocument(
                    "Battery sessions must have unique non-zero ids.".to_string(),
                ));
            }
            if session.start_ms > session.end_ms {
                return Err(UsageError::InvalidDocument(
                    "A battery session ends before it starts.".to_string(),
                ));
            }
            if let Some(percent) = session.start_percent {
                if !valid_percent(percent) {
                    return Err(UsageError::InvalidDocument(
                        "A battery session has an out-of-range percent.".to_string(),
                    ));
                }
            }
            if let Some(percent) = session.end_percent {
                if !valid_percent(percent) {
                    return Err(UsageError::InvalidDocument(
                        "A battery session has an out-of-range percent.".to_string(),
                    ));
                }
            }
            for capacity in [session.start_capacity_mwh, session.end_capacity_mwh] {
                if let Some(value) = capacity {
                    if !value.is_finite() || value <= 0.0 {
                        return Err(UsageError::InvalidDocument(
                            "A battery session has an invalid capacity.".to_string(),
                        ));
                    }
                }
            }
            for watts in [session.start_watts, session.end_watts] {
                if let Some(value) = watts {
                    if !value.is_finite() || value < 0.0 {
                        return Err(UsageError::InvalidDocument(
                            "A battery session has an invalid watt reading.".to_string(),
                        ));
                    }
                }
            }
            if session.complete && session.partial_reason.is_some() {
                return Err(UsageError::InvalidDocument(
                    "A complete battery session cannot carry a partial reason.".to_string(),
                ));
            }
        }
        for (metric, archive) in &self.metrics {
            if metric.trim().is_empty() || metric.as_str() != metric.trim() {
                return Err(UsageError::InvalidDocument(
                    "A metric entry has an empty or untrimmed name.".to_string(),
                ));
            }
            if !archive.lifetime.is_valid() {
                return Err(UsageError::InvalidDocument(
                    "A metric entry has an invalid lifetime aggregate.".to_string(),
                ));
            }
            for aggregate in archive.days.values() {
                if !aggregate.is_valid() {
                    return Err(UsageError::InvalidDocument(
                        "A metric day has an invalid aggregate.".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn touch_app(
        &mut self,
        executable_path: &str,
        display_name: &str,
        at_ms: i64,
    ) -> Option<&mut AppUsage> {
        let key = normalize_executable_key(executable_path)?;
        if !self.apps.contains_key(&key) {
            let trimmed_path = executable_path.trim().to_string();
            let name = display_name.trim();
            let resolved_name = if name.is_empty() {
                trimmed_path.clone()
            } else {
                name.to_string()
            };
            self.apps.insert(
                key.clone(),
                AppUsage::new(key.clone(), trimmed_path, resolved_name, at_ms),
            );
        }
        let app = self.apps.get_mut(&key)?;
        if at_ms < app.first_seen_ms {
            app.first_seen_ms = at_ms;
        }
        if at_ms > app.last_seen_ms {
            app.last_seen_ms = at_ms;
        }
        let name = display_name.trim();
        if !name.is_empty() && name != app.display_name {
            app.display_name = name.to_string();
        }
        if app.executable_path.is_empty() {
            app.executable_path = executable_path.trim().to_string();
        }
        Some(app)
    }

    fn next_foreground_session_id(&self) -> u64 {
        self.foreground_sessions
            .iter()
            .map(|session| session.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    fn update_open_foreground_session(
        &mut self,
        key: &str,
        executable_path: &str,
        display_name: &str,
        at_ms: i64,
        delta_ms: u64,
        activated: bool,
    ) {
        if let Some(open_id) = self.open_foreground_session_id {
            let open_info = self
                .foreground_sessions
                .iter()
                .find(|session| session.id == open_id)
                .map(|session| (session.executable_key.clone(), session.start_ms));
            if let Some((open_key, old_start)) = open_info {
                if open_key.as_str() == key {
                    if let Some(session) = self
                        .foreground_sessions
                        .iter_mut()
                        .find(|session| session.id == open_id)
                    {
                        if at_ms >= session.start_ms {
                            if at_ms > session.end_ms {
                                session.end_ms = at_ms;
                            }
                            session.foreground_ms = session.foreground_ms.saturating_add(delta_ms);
                            if activated {
                                session.observed_activations =
                                    session.observed_activations.saturating_add(1);
                            }
                            let name = display_name.trim();
                            if !name.is_empty() {
                                session.display_name = name.to_string();
                            }
                        }
                    }
                    return;
                }
                if let Some(previous) = self
                    .foreground_sessions
                    .iter_mut()
                    .find(|session| session.id == open_id)
                {
                    if at_ms >= old_start && at_ms > previous.end_ms {
                        previous.end_ms = at_ms;
                    }
                }
            }
        }
        let id = self.next_foreground_session_id();
        let path = executable_path.trim().to_string();
        let name = display_name.trim();
        let display_name = if name.is_empty() {
            path.clone()
        } else {
            name.to_string()
        };
        let session = AppForegroundSession {
            id,
            executable_key: key.to_string(),
            executable_path: path,
            display_name,
            start_ms: at_ms,
            end_ms: at_ms,
            foreground_ms: delta_ms,
            observed_activations: if activated { 1 } else { 0 },
            cpu_time_ms: 0,
            peak_working_set_bytes: 0,
            working_set_byte_ms: 0,
        };
        let position = self
            .foreground_sessions
            .partition_point(|existing| existing.start_ms <= at_ms);
        self.foreground_sessions.insert(position, session);
        self.open_foreground_session_id = Some(id);
    }

    /// Records a foreground sample.
    ///
    /// `delta_ms` adds foreground time to lifetime totals, the UTC day bucket
    /// and the current foreground session; `activated` marks one observed
    /// foreground change. A foreground change closes the previous session and
    /// opens a new one. Returns false when the path is blank.
    pub fn record_foreground_sample(
        &mut self,
        executable_path: &str,
        display_name: &str,
        at_ms: i64,
        delta_ms: u64,
        activated: bool,
    ) -> bool {
        let Some(key) = normalize_executable_key(executable_path) else {
            return false;
        };
        if self
            .touch_app(executable_path, display_name, at_ms)
            .is_none()
        {
            return false;
        }
        let day = utc_day_index_from_ms(at_ms);
        if let Some(app) = self.apps.get_mut(&key) {
            app.foreground_ms = app.foreground_ms.saturating_add(delta_ms);
            if activated {
                app.observed_activations = app.observed_activations.saturating_add(1);
            }
            let bucket = app.day_mut(day);
            bucket.foreground_ms = bucket.foreground_ms.saturating_add(delta_ms);
            if activated {
                bucket.observed_activations = bucket.observed_activations.saturating_add(1);
            }
        }
        self.update_open_foreground_session(
            &key,
            executable_path,
            display_name,
            at_ms,
            delta_ms,
            activated,
        );
        true
    }

    /// Closes the currently open foreground session, optionally marking its end.
    /// Returns false when no session is open.
    pub fn finish_foreground_session(&mut self, at_ms: i64) -> bool {
        let Some(id) = self.open_foreground_session_id else {
            return false;
        };
        if let Some(session) = self
            .foreground_sessions
            .iter_mut()
            .find(|session| session.id == id)
        {
            if at_ms >= session.start_ms && at_ms > session.end_ms {
                session.end_ms = at_ms;
            }
        }
        self.open_foreground_session_id = None;
        true
    }

    /// Records a working-set reading and integrates byte-milliseconds from the
    /// previous memory sample for the same app.
    ///
    /// Out-of-order samples update the peak but do not rewind integration.
    /// The day bucket and the open foreground session of the same app receive
    /// the reading; other apps' sessions are untouched. Returns false when the
    /// path is blank.
    pub fn record_memory_sample(
        &mut self,
        executable_path: &str,
        at_ms: i64,
        working_set_bytes: u64,
    ) -> bool {
        let Some(key) = normalize_executable_key(executable_path) else {
            return false;
        };
        if self.touch_app(executable_path, "", at_ms).is_none() {
            return false;
        }
        let day = utc_day_index_from_ms(at_ms);
        let mut integrated = 0u64;
        if let Some(app) = self.apps.get_mut(&key) {
            if working_set_bytes > app.peak_working_set_bytes {
                app.peak_working_set_bytes = working_set_bytes;
            }
            match app.last_memory_at_ms {
                None => {
                    app.last_memory_at_ms = Some(at_ms);
                    app.last_working_set_bytes = working_set_bytes;
                }
                Some(previous_at) if at_ms > previous_at => {
                    let delta_ms = at_ms.saturating_sub(previous_at) as u64;
                    integrated = app.last_working_set_bytes.saturating_mul(delta_ms);
                    app.working_set_byte_ms = app.working_set_byte_ms.saturating_add(integrated);
                    app.last_memory_at_ms = Some(at_ms);
                    app.last_working_set_bytes = working_set_bytes;
                }
                Some(previous_at) if at_ms == previous_at => {
                    app.last_working_set_bytes = working_set_bytes;
                }
                Some(_) => {}
            }
            let bucket = app.day_mut(day);
            bucket.working_set_byte_ms = bucket.working_set_byte_ms.saturating_add(integrated);
            if working_set_bytes > bucket.peak_working_set_bytes {
                bucket.peak_working_set_bytes = working_set_bytes;
            }
        }
        if let Some(id) = self.open_foreground_session_id {
            if let Some(session) = self
                .foreground_sessions
                .iter_mut()
                .find(|session| session.id == id && session.executable_key == key)
            {
                if at_ms >= session.start_ms {
                    if working_set_bytes > session.peak_working_set_bytes {
                        session.peak_working_set_bytes = working_set_bytes;
                    }
                    session.working_set_byte_ms =
                        session.working_set_byte_ms.saturating_add(integrated);
                }
            }
        }
        true
    }

    /// Records CPU time accumulated by the app since the previous sample.
    /// Returns false when the path is blank.
    pub fn record_cpu_sample(
        &mut self,
        executable_path: &str,
        at_ms: i64,
        delta_cpu_ms: u64,
    ) -> bool {
        let Some(key) = normalize_executable_key(executable_path) else {
            return false;
        };
        if self.touch_app(executable_path, "", at_ms).is_none() {
            return false;
        }
        let day = utc_day_index_from_ms(at_ms);
        if let Some(app) = self.apps.get_mut(&key) {
            app.cpu_time_ms = app.cpu_time_ms.saturating_add(delta_cpu_ms);
            let bucket = app.day_mut(day);
            bucket.cpu_time_ms = bucket.cpu_time_ms.saturating_add(delta_cpu_ms);
        }
        if let Some(id) = self.open_foreground_session_id {
            if let Some(session) = self
                .foreground_sessions
                .iter_mut()
                .find(|session| session.id == id && session.executable_key == key)
            {
                if at_ms >= session.start_ms {
                    session.cpu_time_ms = session.cpu_time_ms.saturating_add(delta_cpu_ms);
                }
            }
        }
        true
    }

    /// Records a battery reading, extending the open session of the same kind
    /// or creating a new session. A kind change closes any other open session.
    /// Returns the session id.
    pub fn record_battery_sample(
        &mut self,
        at_ms: i64,
        kind: BatterySessionKind,
        percent: Option<f64>,
        capacity_mwh: Option<f64>,
        watts: Option<f64>,
    ) -> u64 {
        let percent = sanitize_percent(percent);
        let capacity_mwh = sanitize_capacity_mwh(capacity_mwh);
        let watts = sanitize_watts(watts);

        for session in &mut self.battery_sessions {
            if session.is_open() && session.kind != kind {
                finalize_session(session);
            }
        }

        let open_index = self
            .battery_sessions
            .iter()
            .enumerate()
            .rev()
            .find(|(_, session)| session.is_open() && session.kind == kind)
            .map(|(index, _)| index);
        if let Some(index) = open_index {
            let session = &mut self.battery_sessions[index];
            if at_ms >= session.end_ms {
                if at_ms > session.end_ms {
                    session.end_ms = at_ms;
                }
                session.sample_count = session.sample_count.saturating_add(1);
                apply_end_sample(session, percent, capacity_mwh, watts);
            }
            return session.id;
        }

        let id = next_battery_id(&self.battery_sessions);
        let session = BatterySession {
            id,
            start_ms: at_ms,
            end_ms: at_ms,
            kind,
            start_percent: percent,
            end_percent: percent,
            start_capacity_mwh: capacity_mwh,
            end_capacity_mwh: capacity_mwh,
            start_watts: watts,
            end_watts: watts,
            sample_count: 1,
            complete: false,
            partial_reason: None,
        };
        self.battery_sessions.push(session);
        sort_battery_sessions(&mut self.battery_sessions);
        id
    }

    /// Closes the latest open battery session, optionally with a final reading
    /// at `at_ms`. Returns false when there is no open session.
    pub fn finish_battery_session(
        &mut self,
        at_ms: i64,
        percent: Option<f64>,
        capacity_mwh: Option<f64>,
        watts: Option<f64>,
    ) -> bool {
        let Some(index) = self
            .battery_sessions
            .iter()
            .rposition(|session| session.is_open())
        else {
            return false;
        };
        let percent = sanitize_percent(percent);
        let capacity_mwh = sanitize_capacity_mwh(capacity_mwh);
        let watts = sanitize_watts(watts);
        let session = &mut self.battery_sessions[index];
        if at_ms > session.end_ms {
            session.end_ms = at_ms;
            session.sample_count = session.sample_count.saturating_add(1);
            apply_end_sample(session, percent, capacity_mwh, watts);
        } else if at_ms == session.end_ms {
            apply_end_sample(session, percent, capacity_mwh, watts);
        }
        finalize_session(session);
        true
    }

    /// Records one live metric sample into its UTC day aggregate and lifetime.
    pub fn record_metric_sample(
        &mut self,
        metric: &str,
        unit: &str,
        at_ms: i64,
        value: f64,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        let day = utc_day_index_from_ms(at_ms);
        let aggregate = MetricAggregate::single(value);
        self.record_metric_day_aggregate(metric, unit, day, aggregate)
    }

    /// Records an aggregate for a metric day, such as a rollup imported from
    /// metric history, merging with any aggregate already stored for that day.
    pub fn record_metric_day_aggregate(
        &mut self,
        metric: &str,
        unit: &str,
        day: i64,
        aggregate: MetricAggregate,
    ) -> bool {
        let name = metric.trim();
        if name.is_empty() || aggregate.is_empty() || !aggregate.is_valid() {
            return false;
        }
        let archive = self
            .metrics
            .entry(name.to_string())
            .or_insert_with(|| MetricUsage::new(unit.trim().to_string()));
        if archive.unit.trim().is_empty() && !unit.trim().is_empty() {
            archive.unit = unit.trim().to_string();
        }
        archive.record_aggregate(day, &aggregate)
    }

    fn app_summary_in_bounds(
        &self,
        app: &AppUsage,
        bounds: Option<(i64, i64)>,
    ) -> Option<AppUsageSummary> {
        let (foreground_ms, observed_activations, peak, weighted, cpu) = match bounds {
            None => (
                app.foreground_ms,
                app.observed_activations,
                app.peak_working_set_bytes,
                app.working_set_byte_ms,
                app.cpu_time_ms,
            ),
            Some((start_day, end_day_exclusive)) => {
                let mut foreground_ms = 0u64;
                let mut observed_activations = 0u64;
                let mut peak = 0u64;
                let mut weighted = 0u64;
                let mut cpu = 0u64;
                for usage in app
                    .daily
                    .range(start_day..end_day_exclusive)
                    .map(|(_, usage)| usage)
                {
                    foreground_ms = foreground_ms.saturating_add(usage.foreground_ms);
                    observed_activations =
                        observed_activations.saturating_add(usage.observed_activations);
                    weighted = weighted.saturating_add(usage.working_set_byte_ms);
                    cpu = cpu.saturating_add(usage.cpu_time_ms);
                    if usage.peak_working_set_bytes > peak {
                        peak = usage.peak_working_set_bytes;
                    }
                }
                (foreground_ms, observed_activations, peak, weighted, cpu)
            }
        };
        if foreground_ms == 0 && observed_activations == 0 && peak == 0 && weighted == 0 && cpu == 0
        {
            return None;
        }
        Some(AppUsageSummary {
            executable_key: app.executable_key.clone(),
            executable_path: app.executable_path.clone(),
            display_name: app.display_name.clone(),
            foreground_ms,
            observed_activations,
            peak_working_set_bytes: peak,
            working_set_byte_ms: weighted,
            cpu_time_ms: cpu,
        })
    }

    /// App totals over an explicit day window `[start_day, end_day_exclusive)`.
    pub fn app_usage_between_days(
        &self,
        start_day: i64,
        end_day_exclusive: i64,
    ) -> Vec<AppUsageSummary> {
        if end_day_exclusive <= start_day {
            return Vec::new();
        }
        self.apps
            .values()
            .filter_map(|app| self.app_summary_in_bounds(app, Some((start_day, end_day_exclusive))))
            .collect()
    }

    /// App totals for a day, month or all recorded time.
    pub fn app_usage_in_range(&self, range: UsageRange) -> Vec<AppUsageSummary> {
        let bounds = match range {
            UsageRange::AllTime => None,
            _ => match range.day_bounds() {
                Some(bounds) => Some(bounds),
                None => return Vec::new(),
            },
        };
        self.apps
            .values()
            .filter_map(|app| self.app_summary_in_bounds(app, bounds))
            .collect()
    }

    pub fn app_usage_for_day(&self, day: i64) -> Vec<AppUsageSummary> {
        self.app_usage_in_range(UsageRange::Day(day))
    }

    pub fn app_usage_for_month(&self, year: i64, month: u32) -> Vec<AppUsageSummary> {
        match UsageRange::month(year, month) {
            Some(range) => self.app_usage_in_range(range),
            None => Vec::new(),
        }
    }

    /// Apps ranked by one metric in a range, highest first, key ascending on ties.
    pub fn top_apps_in_range(
        &self,
        range: UsageRange,
        metric: AppMetric,
        limit: usize,
    ) -> Vec<AppUsageSummary> {
        if limit == 0 {
            return Vec::new();
        }
        let mut ranked = self.app_usage_in_range(range);
        ranked.retain(|app| app.metric(metric) > 0);
        ranked.sort_by(|left, right| {
            right
                .metric(metric)
                .cmp(&left.metric(metric))
                .then_with(|| left.executable_key.cmp(&right.executable_key))
        });
        ranked.truncate(limit);
        ranked
    }

    /// Apps with the most foreground time, highest first, key ascending on ties.
    pub fn top_by_foreground(&self, limit: usize) -> Vec<AppUsageSummary> {
        self.top_apps_in_range(UsageRange::AllTime, AppMetric::Foreground, limit)
    }

    /// Apps with the most observed foreground changes, highest first.
    pub fn top_by_activations(&self, limit: usize) -> Vec<AppUsageSummary> {
        self.top_apps_in_range(UsageRange::AllTime, AppMetric::Activations, limit)
    }

    /// Apps with the highest peak working set, highest first.
    pub fn top_by_peak_memory(&self, limit: usize) -> Vec<AppUsageSummary> {
        self.top_apps_in_range(UsageRange::AllTime, AppMetric::PeakMemory, limit)
    }

    /// Apps with the most working-set byte-milliseconds, highest first.
    pub fn top_by_weighted_memory(&self, limit: usize) -> Vec<AppUsageSummary> {
        self.top_apps_in_range(UsageRange::AllTime, AppMetric::WeightedMemory, limit)
    }

    /// Apps with the most accumulated CPU time, highest first.
    pub fn top_by_cpu(&self, limit: usize) -> Vec<AppUsageSummary> {
        self.top_apps_in_range(UsageRange::AllTime, AppMetric::Cpu, limit)
    }

    /// All stored foreground sessions.
    pub fn foreground_sessions(&self) -> &[AppForegroundSession] {
        &self.foreground_sessions
    }

    /// Foreground sessions overlapping `[start_ms, end_ms_exclusive)`.
    pub fn foreground_sessions_in_ms_range(
        &self,
        start_ms: i64,
        end_ms_exclusive: i64,
    ) -> Vec<&AppForegroundSession> {
        if end_ms_exclusive <= start_ms {
            return Vec::new();
        }
        self.foreground_sessions
            .iter()
            .filter(|session| session_overlaps(session, start_ms, end_ms_exclusive))
            .collect()
    }

    pub fn foreground_sessions_in_range(&self, range: UsageRange) -> Vec<&AppForegroundSession> {
        match range.day_bounds() {
            Some((start_day, end_day)) => self.foreground_sessions_in_ms_range(
                day_start_ms(start_day),
                day_end_ms_exclusive(end_day.saturating_sub(1)),
            ),
            None if matches!(range, UsageRange::AllTime) => {
                self.foreground_sessions.iter().collect()
            }
            None => Vec::new(),
        }
    }

    pub fn foreground_sessions_for_day(&self, day: i64) -> Vec<&AppForegroundSession> {
        self.foreground_sessions_in_range(UsageRange::Day(day))
    }

    /// Battery summary over all stored sessions.
    pub fn battery_summary(&self) -> BatterySummary {
        self.battery_summary_in_range(UsageRange::AllTime)
    }

    /// Battery summary over sessions overlapping a day, month or all time.
    ///
    /// For a bounded range, on-battery seconds count the overlap with the range;
    /// averages still use only complete discharging sessions with real readings
    /// that overlap the range. Averages never include partial sessions.
    pub fn battery_summary_in_range(&self, range: UsageRange) -> BatterySummary {
        let bounds = range.day_bounds().map(|(start_day, end_day)| {
            (
                day_start_ms(start_day),
                day_end_ms_exclusive(end_day.saturating_sub(1)),
            )
        });
        let mut summary = BatterySummary::default();
        let mut rate_sum = 0.0;
        let mut rate_count = 0u32;
        let mut watts_sum = 0.0;
        let mut watts_count = 0u32;
        let mut on_battery_ms: u128 = 0;
        for session in &self.battery_sessions {
            if let Some((start_ms, end_ms_exclusive)) = bounds {
                if !battery_session_overlaps(session, start_ms, end_ms_exclusive) {
                    continue;
                }
            }
            summary.total_sessions += 1;
            if session.complete {
                summary.completed_sessions += 1;
            } else {
                summary.partial_sessions += 1;
            }
            if session.kind != BatterySessionKind::Discharging {
                continue;
            }
            let duration = match bounds {
                Some((start_ms, end_ms_exclusive)) => {
                    session.overlap_ms(start_ms, end_ms_exclusive)
                }
                None => session.duration_ms(),
            };
            on_battery_ms = on_battery_ms.saturating_add(u128::from(duration));
            if !session.complete {
                continue;
            }
            if let Some(rate) = session.discharge_percent_per_hour() {
                rate_sum += rate;
                rate_count += 1;
            }
            if let Some(watts) = session.average_watts() {
                watts_sum += watts;
                watts_count += 1;
            }
        }
        summary.total_on_battery_seconds = u64::try_from(on_battery_ms / 1000).unwrap_or(u64::MAX);
        if rate_count > 0 {
            let average = rate_sum / f64::from(rate_count);
            if average.is_finite() {
                summary.average_discharge_percent_per_hour = Some(average);
            }
        }
        if watts_count > 0 {
            let average = watts_sum / f64::from(watts_count);
            if average.is_finite() {
                summary.average_watts = Some(average);
            }
        }
        summary
    }

    /// Battery sessions overlapping a day, month or all recorded time.
    pub fn battery_sessions_in_range(&self, range: UsageRange) -> Vec<&BatterySession> {
        match range.day_bounds() {
            Some((start_day, end_day)) => {
                let start_ms = day_start_ms(start_day);
                let end_ms_exclusive = day_end_ms_exclusive(end_day.saturating_sub(1));
                self.battery_sessions
                    .iter()
                    .filter(|session| battery_session_overlaps(session, start_ms, end_ms_exclusive))
                    .collect()
            }
            None if matches!(range, UsageRange::AllTime) => self.battery_sessions.iter().collect(),
            None => Vec::new(),
        }
    }

    /// Metric day aggregates for one UTC day, ordered by metric name.
    pub fn metric_day_summaries(&self, day: i64) -> Vec<MetricDaySummary> {
        let mut summaries = Vec::new();
        for (metric, archive) in &self.metrics {
            if let Some(aggregate) = archive.days.get(&day) {
                summaries.push(MetricDaySummary {
                    metric: metric.clone(),
                    unit: archive.unit.clone(),
                    day,
                    aggregate: *aggregate,
                });
            }
        }
        summaries
    }

    fn metric_aggregate_range(archive: &MetricUsage, range: UsageRange) -> MetricAggregate {
        match range.day_bounds() {
            None => archive.lifetime,
            Some((start_day, end_day_exclusive)) => {
                let mut aggregate = MetricAggregate::EMPTY;
                for day_aggregate in archive
                    .days
                    .range(start_day..end_day_exclusive)
                    .map(|(_, aggregate)| aggregate)
                {
                    aggregate.merge(day_aggregate);
                }
                aggregate
            }
        }
    }

    /// Aggregate for one metric over a range, or none when no sample was recorded.
    pub fn metric_aggregate_in_range(
        &self,
        metric: &str,
        range: UsageRange,
    ) -> Option<MetricAggregate> {
        let archive = self.metrics.get(metric)?;
        let aggregate = Self::metric_aggregate_range(archive, range);
        if aggregate.is_empty() {
            None
        } else {
            Some(aggregate)
        }
    }

    /// All recorded metrics aggregated over a range, ordered by metric name.
    pub fn metric_summaries_in_range(&self, range: UsageRange) -> Vec<MetricRangeSummary> {
        let mut summaries = Vec::new();
        for (metric, archive) in &self.metrics {
            let aggregate = Self::metric_aggregate_range(archive, range);
            if !aggregate.is_empty() {
                summaries.push(MetricRangeSummary {
                    metric: metric.clone(),
                    unit: archive.unit.clone(),
                    aggregate,
                });
            }
        }
        summaries
    }

    fn calendar_summary_for_day(&self, day: i64) -> CalendarDaySummary {
        let date = civil_date_from_day(day);
        let mut foreground_ms = 0u64;
        let mut observed_activations = 0u64;
        let mut cpu_time_ms = 0u64;
        let mut working_set_byte_ms = 0u64;
        let mut peak_working_set_bytes = 0u64;
        let mut app_count = 0usize;
        for app in self.apps.values() {
            let Some(usage) = app.daily.get(&day) else {
                continue;
            };
            if usage.is_empty() {
                continue;
            }
            app_count += 1;
            foreground_ms = foreground_ms.saturating_add(usage.foreground_ms);
            observed_activations = observed_activations.saturating_add(usage.observed_activations);
            cpu_time_ms = cpu_time_ms.saturating_add(usage.cpu_time_ms);
            working_set_byte_ms = working_set_byte_ms.saturating_add(usage.working_set_byte_ms);
            if usage.peak_working_set_bytes > peak_working_set_bytes {
                peak_working_set_bytes = usage.peak_working_set_bytes;
            }
        }
        let day_start = day_start_ms(day);
        let day_end_exclusive = day_end_ms_exclusive(day);
        let mut battery_sessions = 0usize;
        let mut battery_charging_ms = 0u64;
        let mut battery_discharging_ms = 0u64;
        for session in &self.battery_sessions {
            if !battery_session_overlaps(session, day_start, day_end_exclusive) {
                continue;
            }
            battery_sessions += 1;
            let overlap = session.overlap_ms(day_start, day_end_exclusive);
            match session.kind {
                BatterySessionKind::Charging => {
                    battery_charging_ms = battery_charging_ms.saturating_add(overlap)
                }
                BatterySessionKind::Discharging => {
                    battery_discharging_ms = battery_discharging_ms.saturating_add(overlap)
                }
            }
        }
        let mut metric_samples = 0u64;
        for archive in self.metrics.values() {
            if let Some(aggregate) = archive.days.get(&day) {
                metric_samples = metric_samples.saturating_add(aggregate.count);
            }
        }
        let has_data = app_count > 0
            || battery_sessions > 0
            || metric_samples > 0
            || foreground_ms > 0
            || observed_activations > 0
            || cpu_time_ms > 0
            || working_set_byte_ms > 0
            || peak_working_set_bytes > 0;
        CalendarDaySummary {
            day,
            year: date.year,
            month: date.month,
            day_of_month: date.day,
            has_data,
            foreground_ms,
            observed_activations,
            cpu_time_ms,
            working_set_byte_ms,
            peak_working_set_bytes,
            app_count,
            battery_sessions,
            battery_charging_ms,
            battery_discharging_ms,
            metric_samples,
        }
    }

    /// Calendar summary for one UTC day, including an empty day honestly.
    pub fn calendar_day(&self, day: i64) -> CalendarDaySummary {
        self.calendar_summary_for_day(day)
    }

    /// Every day in a month index, including empty days with `has_data == false`.
    pub fn calendar_month(&self, month_index_value: i64) -> Vec<CalendarDaySummary> {
        let Some((start, end)) = month_day_bounds(month_index_value) else {
            return Vec::new();
        };
        let mut days = Vec::new();
        let mut day = start;
        while day < end {
            days.push(self.calendar_summary_for_day(day));
            match day.checked_add(1) {
                Some(next) => day = next,
                None => break,
            }
        }
        days
    }

    /// Every day in a calendar year/month, including empty days.
    pub fn calendar_month_parts(&self, year: i64, month: u32) -> Vec<CalendarDaySummary> {
        match month_index(year, month) {
            Some(index) => self.calendar_month(index),
            None => Vec::new(),
        }
    }

    /// Days that have any recorded app, battery or metric data, sorted by day.
    pub fn recorded_calendar_days(&self) -> Vec<CalendarDaySummary> {
        let mut observed = BTreeSet::new();
        for app in self.apps.values() {
            for (&day, usage) in &app.daily {
                if !usage.is_empty() {
                    observed.insert(day);
                }
            }
        }
        for archive in self.metrics.values() {
            for (&day, aggregate) in &archive.days {
                if !aggregate.is_empty() {
                    observed.insert(day);
                }
            }
        }
        for session in &self.battery_sessions {
            let start = utc_day_index_from_ms(session.start_ms);
            let end = utc_day_index_from_ms(session.end_ms).max(start);
            let mut day = start;
            loop {
                observed.insert(day);
                if day >= end {
                    break;
                }
                match day.checked_add(1) {
                    Some(next) => day = next,
                    None => break,
                }
            }
        }
        observed
            .into_iter()
            .map(|day| self.calendar_summary_for_day(day))
            .filter(|summary| summary.has_data)
            .collect()
    }

    /// Calendar day summaries for a range: one day, every day of a month, or
    /// all recorded days for all time.
    pub fn calendar_days_in_range(&self, range: UsageRange) -> Vec<CalendarDaySummary> {
        match range {
            UsageRange::Day(day) => vec![self.calendar_summary_for_day(day)],
            UsageRange::Month(index) => self.calendar_month(index),
            UsageRange::AllTime => self.recorded_calendar_days(),
        }
    }

    fn observe_battery_days(
        observed_days: &mut BTreeSet<i64>,
        session: &BatterySession,
        bounds: Option<(i64, i64)>,
    ) {
        let start_ms = match bounds {
            Some((start_day, _)) => session.start_ms.max(day_start_ms(start_day)),
            None => session.start_ms,
        };
        let end_ms = match bounds {
            Some((_, end_day_exclusive)) => session
                .end_ms
                .min(day_end_ms_exclusive(end_day_exclusive.saturating_sub(1)).saturating_sub(1)),
            None => session.end_ms,
        };
        if start_ms > end_ms {
            return;
        }
        let start = utc_day_index_from_ms(start_ms);
        let end = utc_day_index_from_ms(end_ms).max(start);
        let mut day = start;
        loop {
            observed_days.insert(day);
            if day >= end {
                break;
            }
            match day.checked_add(1) {
                Some(next) => day = next,
                None => break,
            }
        }
    }

    /// Recorded totals and coverage for a day, month or all recorded time.
    pub fn period_summary(&self, range: UsageRange) -> UsagePeriodSummary {
        let bounds = match range {
            UsageRange::AllTime => None,
            _ => match range.day_bounds() {
                Some(bounds) => Some(bounds),
                None => {
                    return UsagePeriodSummary {
                        range,
                        first_recorded_day: None,
                        last_recorded_day: None,
                        recorded_days: 0,
                        earliest_recorded_ms: None,
                        latest_recorded_ms: None,
                        recorded_duration_ms: 0,
                        foreground_ms: 0,
                        observed_activations: 0,
                        cpu_time_ms: 0,
                        working_set_byte_ms: 0,
                        peak_working_set_bytes: 0,
                        battery_charging_ms: 0,
                        battery_discharging_ms: 0,
                        battery_charging_sessions: 0,
                        battery_discharging_sessions: 0,
                        metric_samples: 0,
                    }
                }
            },
        };
        let mut observed_days = BTreeSet::new();
        let mut earliest: Option<i64> = None;
        let mut latest: Option<i64> = None;
        let mut foreground_ms = 0u64;
        let mut observed_activations = 0u64;
        let mut cpu_time_ms = 0u64;
        let mut working_set_byte_ms = 0u64;
        let mut peak_working_set_bytes = 0u64;
        for app in self.apps.values() {
            match bounds {
                None => {
                    foreground_ms = foreground_ms.saturating_add(app.foreground_ms);
                    observed_activations =
                        observed_activations.saturating_add(app.observed_activations);
                    cpu_time_ms = cpu_time_ms.saturating_add(app.cpu_time_ms);
                    working_set_byte_ms =
                        working_set_byte_ms.saturating_add(app.working_set_byte_ms);
                    if app.peak_working_set_bytes > peak_working_set_bytes {
                        peak_working_set_bytes = app.peak_working_set_bytes;
                    }
                    for (&day, usage) in &app.daily {
                        if usage.is_empty() {
                            continue;
                        }
                        observed_days.insert(day);
                        observe_span(
                            &mut earliest,
                            &mut latest,
                            day_start_ms(day),
                            day_end_ms_exclusive(day),
                        );
                    }
                }
                Some((start_day, end_day_exclusive)) => {
                    for (&day, usage) in app.daily.range(start_day..end_day_exclusive) {
                        if usage.is_empty() {
                            continue;
                        }
                        observed_days.insert(day);
                        foreground_ms = foreground_ms.saturating_add(usage.foreground_ms);
                        observed_activations =
                            observed_activations.saturating_add(usage.observed_activations);
                        cpu_time_ms = cpu_time_ms.saturating_add(usage.cpu_time_ms);
                        working_set_byte_ms =
                            working_set_byte_ms.saturating_add(usage.working_set_byte_ms);
                        if usage.peak_working_set_bytes > peak_working_set_bytes {
                            peak_working_set_bytes = usage.peak_working_set_bytes;
                        }
                        observe_span(
                            &mut earliest,
                            &mut latest,
                            day_start_ms(day),
                            day_end_ms_exclusive(day),
                        );
                    }
                }
            }
        }
        for session in &self.foreground_sessions {
            if session.foreground_ms == 0 && session.observed_activations == 0 {
                continue;
            }
            let session_days = match bounds {
                Some((start_day, end_day_exclusive)) => {
                    let range_start = day_start_ms(start_day);
                    let range_end = day_end_ms_exclusive(end_day_exclusive.saturating_sub(1));
                    if !session_overlaps(session, range_start, range_end) {
                        continue;
                    }
                    Some((start_day, end_day_exclusive))
                }
                None => None,
            };
            let start = match session_days {
                Some((start_day, _)) => session.start_ms.max(day_start_ms(start_day)),
                None => session.start_ms,
            };
            let end = match session_days {
                Some((_, end_day_exclusive)) => session.end_ms.min(
                    day_end_ms_exclusive(end_day_exclusive.saturating_sub(1)).saturating_sub(1),
                ),
                None => session.end_ms,
            };
            if start <= end {
                observe_span(&mut earliest, &mut latest, start, end.saturating_add(1));
            }
        }
        let mut battery_charging_ms = 0u64;
        let mut battery_discharging_ms = 0u64;
        let mut battery_charging_sessions = 0usize;
        let mut battery_discharging_sessions = 0usize;
        for session in &self.battery_sessions {
            if let Some((start_day, end_day_exclusive)) = bounds {
                let range_start = day_start_ms(start_day);
                let range_end = day_end_ms_exclusive(end_day_exclusive.saturating_sub(1));
                if !battery_session_overlaps(session, range_start, range_end) {
                    continue;
                }
            }
            Self::observe_battery_days(&mut observed_days, session, bounds);
            let start = match bounds {
                Some((start_day, _)) => session.start_ms.max(day_start_ms(start_day)),
                None => session.start_ms,
            };
            let end = match bounds {
                Some((_, end_day_exclusive)) => session.end_ms.min(
                    day_end_ms_exclusive(end_day_exclusive.saturating_sub(1)).saturating_sub(1),
                ),
                None => session.end_ms,
            };
            if start <= end {
                observe_span(&mut earliest, &mut latest, start, end.saturating_add(1));
            }
            let duration = match bounds {
                Some((start_day, end_day_exclusive)) => session.overlap_ms(
                    day_start_ms(start_day),
                    day_end_ms_exclusive(end_day_exclusive.saturating_sub(1)),
                ),
                None => session.duration_ms(),
            };
            match session.kind {
                BatterySessionKind::Charging => {
                    battery_charging_ms = battery_charging_ms.saturating_add(duration);
                    battery_charging_sessions += 1;
                }
                BatterySessionKind::Discharging => {
                    battery_discharging_ms = battery_discharging_ms.saturating_add(duration);
                    battery_discharging_sessions += 1;
                }
            }
        }
        let mut metric_samples = 0u64;
        for archive in self.metrics.values() {
            match bounds {
                None => {
                    metric_samples = metric_samples.saturating_add(archive.lifetime.count);
                    for (&day, aggregate) in &archive.days {
                        if aggregate.is_empty() {
                            continue;
                        }
                        observed_days.insert(day);
                        observe_span(
                            &mut earliest,
                            &mut latest,
                            day_start_ms(day),
                            day_end_ms_exclusive(day),
                        );
                    }
                }
                Some((start_day, end_day_exclusive)) => {
                    for (&day, aggregate) in archive.days.range(start_day..end_day_exclusive) {
                        if aggregate.is_empty() {
                            continue;
                        }
                        metric_samples = metric_samples.saturating_add(aggregate.count);
                        observed_days.insert(day);
                        observe_span(
                            &mut earliest,
                            &mut latest,
                            day_start_ms(day),
                            day_end_ms_exclusive(day),
                        );
                    }
                }
            }
        }
        let first_recorded_day = observed_days.iter().next().copied();
        let last_recorded_day = observed_days.iter().next_back().copied();
        let recorded_duration_ms = match (earliest, latest) {
            (Some(start), Some(end)) if end > start => end.saturating_sub(start) as u64,
            _ => 0,
        };
        UsagePeriodSummary {
            range,
            first_recorded_day,
            last_recorded_day,
            recorded_days: observed_days.len(),
            earliest_recorded_ms: earliest,
            latest_recorded_ms: latest,
            recorded_duration_ms,
            foreground_ms,
            observed_activations,
            cpu_time_ms,
            working_set_byte_ms,
            peak_working_set_bytes,
            battery_charging_ms,
            battery_discharging_ms,
            battery_charging_sessions,
            battery_discharging_sessions,
            metric_samples,
        }
    }

    /// Compares two explicit ranges, carrying recorded coverage alongside deltas.
    pub fn compare_ranges(&self, current: UsageRange, baseline: UsageRange) -> UsageComparison {
        let current_summary = self.period_summary(current);
        let baseline_summary = self.period_summary(baseline);
        let baseline_has_data = baseline_summary.recorded_days > 0;
        UsageComparison {
            foreground: compare_metric_with_context(
                current_summary.foreground_ms,
                baseline_summary.foreground_ms,
                baseline_has_data,
            ),
            observed_activations: compare_metric_with_context(
                current_summary.observed_activations,
                baseline_summary.observed_activations,
                baseline_has_data,
            ),
            cpu_time: compare_metric_with_context(
                current_summary.cpu_time_ms,
                baseline_summary.cpu_time_ms,
                baseline_has_data,
            ),
            working_set_byte_memory: compare_metric_with_context(
                current_summary.working_set_byte_ms,
                baseline_summary.working_set_byte_ms,
                baseline_has_data,
            ),
            peak_working_set_bytes: compare_metric_with_context(
                current_summary.peak_working_set_bytes,
                baseline_summary.peak_working_set_bytes,
                baseline_has_data,
            ),
            battery_charging_duration: compare_metric_with_context(
                current_summary.battery_charging_ms,
                baseline_summary.battery_charging_ms,
                baseline_has_data,
            ),
            battery_discharging_duration: compare_metric_with_context(
                current_summary.battery_discharging_ms,
                baseline_summary.battery_discharging_ms,
                baseline_has_data,
            ),
            recorded_duration: compare_metric_with_context(
                current_summary.recorded_duration_ms,
                baseline_summary.recorded_duration_ms,
                baseline_has_data,
            ),
            current: current_summary,
            baseline: baseline_summary,
        }
    }

    /// Compares a day or month with the immediately previous one.
    /// All-time has no previous period, so it returns none.
    pub fn compare_with_previous(&self, range: UsageRange) -> Option<UsageComparison> {
        let previous = match range {
            UsageRange::Day(day) => UsageRange::Day(day.checked_sub(1)?),
            UsageRange::Month(index) => UsageRange::Month(index.checked_sub(1)?),
            UsageRange::AllTime => return None,
        };
        Some(self.compare_ranges(range, previous))
    }

    /// CSV rows for every app lifetime total (RFC-4180, CRLF line endings).
    pub fn apps_csv(&self) -> String {
        let mut output = String::new();
        output.push_str("executable_key,executable_path,display_name,first_seen_ms,last_seen_ms,foreground_ms,observed_activations,peak_working_set_bytes,working_set_byte_ms,cpu_time_ms\r\n");
        for app in self.apps.values() {
            push_csv_field(&mut output, &app.executable_key);
            output.push(',');
            push_csv_field(&mut output, &app.executable_path);
            output.push(',');
            push_csv_field(&mut output, &app.display_name);
            output.push(',');
            output.push_str(&app.first_seen_ms.to_string());
            output.push(',');
            output.push_str(&app.last_seen_ms.to_string());
            output.push(',');
            output.push_str(&app.foreground_ms.to_string());
            output.push(',');
            output.push_str(&app.observed_activations.to_string());
            output.push(',');
            output.push_str(&app.peak_working_set_bytes.to_string());
            output.push(',');
            output.push_str(&app.working_set_byte_ms.to_string());
            output.push(',');
            output.push_str(&app.cpu_time_ms.to_string());
            output.push_str("\r\n");
        }
        output
    }

    /// CSV rows for app totals in a range.
    pub fn range_apps_csv(&self, range: UsageRange) -> String {
        let mut output = String::new();
        output.push_str("executable_key,executable_path,display_name,foreground_ms,observed_activations,peak_working_set_bytes,working_set_byte_ms,cpu_time_ms\r\n");
        for app in self.app_usage_in_range(range) {
            push_csv_field(&mut output, &app.executable_key);
            output.push(',');
            push_csv_field(&mut output, &app.executable_path);
            output.push(',');
            push_csv_field(&mut output, &app.display_name);
            output.push(',');
            output.push_str(&app.foreground_ms.to_string());
            output.push(',');
            output.push_str(&app.observed_activations.to_string());
            output.push(',');
            output.push_str(&app.peak_working_set_bytes.to_string());
            output.push(',');
            output.push_str(&app.working_set_byte_ms.to_string());
            output.push(',');
            output.push_str(&app.cpu_time_ms.to_string());
            output.push_str("\r\n");
        }
        output
    }

    /// CSV rows for every foreground session.
    pub fn foreground_sessions_csv(&self) -> String {
        let mut output = String::new();
        output.push_str("id,executable_key,executable_path,display_name,start_ms,end_ms,duration_ms,foreground_ms,observed_activations,cpu_time_ms,peak_working_set_bytes,working_set_byte_ms\r\n");
        for session in &self.foreground_sessions {
            output.push_str(&session.id.to_string());
            output.push(',');
            push_csv_field(&mut output, &session.executable_key);
            output.push(',');
            push_csv_field(&mut output, &session.executable_path);
            output.push(',');
            push_csv_field(&mut output, &session.display_name);
            output.push(',');
            output.push_str(&session.start_ms.to_string());
            output.push(',');
            output.push_str(&session.end_ms.to_string());
            output.push(',');
            output.push_str(&session.duration_ms().to_string());
            output.push(',');
            output.push_str(&session.foreground_ms.to_string());
            output.push(',');
            output.push_str(&session.observed_activations.to_string());
            output.push(',');
            output.push_str(&session.cpu_time_ms.to_string());
            output.push(',');
            output.push_str(&session.peak_working_set_bytes.to_string());
            output.push(',');
            output.push_str(&session.working_set_byte_ms.to_string());
            output.push_str("\r\n");
        }
        output
    }

    /// CSV rows for every battery session, leaving missing real readings blank.
    pub fn battery_sessions_csv(&self) -> String {
        let mut output = String::new();
        output.push_str("id,kind,start_ms,end_ms,duration_ms,start_percent,end_percent,start_capacity_mwh,end_capacity_mwh,start_watts,end_watts,sample_count,complete,partial_reason,discharge_percent_per_hour,average_watts\r\n");
        for session in &self.battery_sessions {
            output.push_str(&session.id.to_string());
            output.push(',');
            push_csv_field(&mut output, session.kind.name());
            output.push(',');
            output.push_str(&session.start_ms.to_string());
            output.push(',');
            output.push_str(&session.end_ms.to_string());
            output.push(',');
            output.push_str(&session.duration_ms().to_string());
            output.push(',');
            push_optional_f64_csv(&mut output, session.start_percent);
            output.push(',');
            push_optional_f64_csv(&mut output, session.end_percent);
            output.push(',');
            push_optional_f64_csv(&mut output, session.start_capacity_mwh);
            output.push(',');
            push_optional_f64_csv(&mut output, session.end_capacity_mwh);
            output.push(',');
            push_optional_f64_csv(&mut output, session.start_watts);
            output.push(',');
            push_optional_f64_csv(&mut output, session.end_watts);
            output.push(',');
            output.push_str(&session.sample_count.to_string());
            output.push(',');
            output.push_str(if session.complete { "true" } else { "false" });
            output.push(',');
            push_csv_field(&mut output, session.partial_reason.as_deref().unwrap_or(""));
            output.push(',');
            push_optional_f64_csv(&mut output, session.discharge_percent_per_hour());
            output.push(',');
            push_optional_f64_csv(&mut output, session.average_watts());
            output.push_str("\r\n");
        }
        output
    }

    /// CSV rows for every stored metric day aggregate.
    pub fn metric_days_csv(&self) -> String {
        let mut output = String::new();
        output.push_str("metric,unit,day,count,sum,min,max,last,average\r\n");
        for (metric, archive) in &self.metrics {
            for (&day, aggregate) in &archive.days {
                push_csv_field(&mut output, metric);
                output.push(',');
                push_csv_field(&mut output, &archive.unit);
                output.push(',');
                output.push_str(&day.to_string());
                output.push(',');
                output.push_str(&aggregate.count.to_string());
                output.push(',');
                push_optional_f64_csv(&mut output, Some(aggregate.sum));
                output.push(',');
                push_optional_f64_csv(&mut output, Some(aggregate.min));
                output.push(',');
                push_optional_f64_csv(&mut output, Some(aggregate.max));
                output.push(',');
                push_optional_f64_csv(&mut output, Some(aggregate.last));
                output.push(',');
                push_optional_f64_csv(&mut output, Some(aggregate.average()));
                output.push_str("\r\n");
            }
        }
        output
    }

    /// Complete CSV archive: every app, foreground session, battery session
    /// and metric day aggregate, with a section marker before each table.
    /// No recorded record is omitted or pruned by this export.
    pub fn archive_csv(&self) -> String {
        let mut output = String::new();
        output.push_str("# apps\r\n");
        output.push_str(&self.apps_csv());
        output.push_str("\r\n# foreground_sessions\r\n");
        output.push_str(&self.foreground_sessions_csv());
        output.push_str("\r\n# battery_sessions\r\n");
        output.push_str(&self.battery_sessions_csv());
        output.push_str("\r\n# metric_days\r\n");
        output.push_str(&self.metric_days_csv());
        output
    }

    /// JSON export of one range for the Usage history dashboard/export button.
    pub fn range_export_json(
        &self,
        range: UsageRange,
        exported_at_ms: i64,
    ) -> Result<String, UsageError> {
        let period = self.period_summary(range);
        let apps = self
            .app_usage_in_range(range)
            .into_iter()
            .map(|app| app_summary_to_value(&app))
            .collect::<Vec<_>>();
        let battery = self.battery_summary_in_range(range);
        let days = self
            .calendar_days_in_range(range)
            .into_iter()
            .map(|day| calendar_day_to_value(&day))
            .collect::<Vec<_>>();
        let document = json!({
            "version": USAGE_SCHEMA_VERSION,
            "exportedAtMs": exported_at_ms,
            "range": range.label(),
            "period": {
                "range": period.range.label(),
                "firstRecordedDay": period.first_recorded_day,
                "lastRecordedDay": period.last_recorded_day,
                "recordedDays": period.recorded_days,
                "earliestRecordedMs": period.earliest_recorded_ms,
                "latestRecordedMs": period.latest_recorded_ms,
                "recordedDurationMs": period.recorded_duration_ms,
                "foregroundMs": period.foreground_ms,
                "observedActivations": period.observed_activations,
                "cpuTimeMs": period.cpu_time_ms,
                "workingSetByteMs": period.working_set_byte_ms,
                "peakWorkingSetBytes": period.peak_working_set_bytes,
                "batteryChargingMs": period.battery_charging_ms,
                "batteryDischargingMs": period.battery_discharging_ms,
                "batteryChargingSessions": period.battery_charging_sessions,
                "batteryDischargingSessions": period.battery_discharging_sessions,
                "metricSamples": period.metric_samples,
            },
            "apps": apps,
            "battery": {
                "totalSessions": battery.total_sessions,
                "completedSessions": battery.completed_sessions,
                "partialSessions": battery.partial_sessions,
                "totalOnBatterySeconds": battery.total_on_battery_seconds,
                "averageDischargePercentPerHour": battery.average_discharge_percent_per_hour,
                "averageWatts": battery.average_watts,
            },
            "days": days,
        });
        serde_json::to_string_pretty(&document)
            .map_err(|error| UsageError::Serialize(error.to_string()))
    }

    /// Writes the complete archive as a versioned JSON document.
    pub fn to_json(&self) -> Result<String, UsageError> {
        let mut document = Map::new();
        document.insert("version".to_string(), json!(self.schema_version));
        document.insert("createdAtMs".to_string(), json!(self.created_at_ms));
        document.insert(
            "apps".to_string(),
            Value::Array(self.apps.values().map(AppUsage::to_value).collect()),
        );
        document.insert(
            "foregroundSessions".to_string(),
            Value::Array(
                self.foreground_sessions
                    .iter()
                    .map(AppForegroundSession::to_value)
                    .collect(),
            ),
        );
        if let Some(open_id) = self.open_foreground_session_id {
            document.insert("openForegroundSessionId".to_string(), json!(open_id));
        }
        document.insert(
            "batterySessions".to_string(),
            Value::Array(
                self.battery_sessions
                    .iter()
                    .map(BatterySession::to_value)
                    .collect(),
            ),
        );
        document.insert(
            "metrics".to_string(),
            Value::Array(
                self.metrics
                    .iter()
                    .map(|(metric, archive)| archive.to_value(metric))
                    .collect(),
            ),
        );
        serde_json::to_string_pretty(&Value::Object(document))
            .map_err(|error| UsageError::Serialize(error.to_string()))
    }

    /// Reads a versioned JSON archive. Corrupt app, session, battery or metric
    /// entries are skipped; malformed JSON, a non-object document or an
    /// unsupported schema version is returned as an error. No old records are
    /// pruned on load.
    pub fn from_json(text: &str) -> Result<Self, UsageError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(Self::default());
        }
        let document: Value = serde_json::from_str(trimmed)
            .map_err(|error| UsageError::MalformedJson(error.to_string()))?;
        if document.is_null() {
            return Ok(Self::default());
        }
        let object = document.as_object().ok_or_else(|| {
            UsageError::InvalidDocument(
                "The usage archive document was not a JSON object.".to_string(),
            )
        })?;
        if let Some(version_value) = object.get("version") {
            let version = version_value.as_i64().ok_or_else(|| {
                UsageError::InvalidDocument(
                    "The usage archive schema version was not an integer.".to_string(),
                )
            })?;
            if version != i64::from(USAGE_SCHEMA_VERSION) {
                return Err(UsageError::UnsupportedVersion(version));
            }
        }
        let created_at_ms = object
            .get("createdAtMs")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        let mut apps: BTreeMap<String, AppUsage> = BTreeMap::new();
        if let Some(Value::Array(items)) = object.get("apps") {
            for item in items {
                if let Some(app) = AppUsage::from_value(item) {
                    if apps.contains_key(&app.executable_key) {
                        continue;
                    }
                    apps.insert(app.executable_key.clone(), app);
                }
            }
        }

        let mut foreground_sessions: Vec<AppForegroundSession> = Vec::new();
        if let Some(Value::Array(items)) = object.get("foregroundSessions") {
            for item in items {
                if let Some(session) = AppForegroundSession::from_value(item) {
                    foreground_sessions.push(session);
                }
            }
        }
        let mut max_session_id = 0u64;
        for session in &foreground_sessions {
            max_session_id = max_session_id.max(session.id);
        }
        let mut used_session_ids = BTreeSet::new();
        for session in &mut foreground_sessions {
            if session.id != 0 && used_session_ids.insert(session.id) {
                continue;
            }
            max_session_id = max_session_id.saturating_add(1);
            while used_session_ids.contains(&max_session_id) {
                max_session_id = max_session_id.saturating_add(1);
            }
            session.id = max_session_id;
            used_session_ids.insert(max_session_id);
        }
        foreground_sessions.sort_by(|left, right| {
            left.start_ms
                .cmp(&right.start_ms)
                .then_with(|| left.id.cmp(&right.id))
        });
        let open_foreground_session_id = object
            .get("openForegroundSessionId")
            .and_then(Value::as_u64)
            .filter(|id| used_session_ids.contains(id));

        let mut battery_sessions: Vec<BatterySession> = Vec::new();
        if let Some(Value::Array(items)) = object.get("batterySessions") {
            for item in items {
                if let Some(session) = BatterySession::from_value(item) {
                    battery_sessions.push(session);
                }
            }
        }
        let mut max_battery_id = 0u64;
        for session in &battery_sessions {
            max_battery_id = max_battery_id.max(session.id);
        }
        let mut used_battery_ids = BTreeSet::new();
        for session in &mut battery_sessions {
            if session.id != 0 && used_battery_ids.insert(session.id) {
                continue;
            }
            max_battery_id = max_battery_id.saturating_add(1);
            while used_battery_ids.contains(&max_battery_id) {
                max_battery_id = max_battery_id.saturating_add(1);
            }
            session.id = max_battery_id;
            used_battery_ids.insert(max_battery_id);
        }
        sort_battery_sessions(&mut battery_sessions);

        let mut metrics: BTreeMap<String, MetricUsage> = BTreeMap::new();
        if let Some(Value::Array(items)) = object.get("metrics") {
            for item in items {
                if let Some((metric, archive)) = MetricUsage::from_value(item) {
                    if metric_archive_is_usable(&archive) && !metrics.contains_key(&metric) {
                        metrics.insert(metric, archive);
                    }
                }
            }
        }

        Ok(Self {
            schema_version: USAGE_SCHEMA_VERSION,
            created_at_ms,
            apps,
            foreground_sessions,
            open_foreground_session_id,
            battery_sessions,
            metrics,
        })
    }

    /// Like `from_json`, but any unreadable archive becomes an empty store.
    pub fn from_json_or_default(text: &str) -> Self {
        Self::from_json(text).unwrap_or_default()
    }
}

fn metric_archive_is_usable(archive: &MetricUsage) -> bool {
    archive.lifetime.is_valid() && archive.days.values().all(|aggregate| aggregate.is_valid())
}

fn session_overlaps(session: &AppForegroundSession, start_ms: i64, end_ms_exclusive: i64) -> bool {
    if end_ms_exclusive <= start_ms {
        return false;
    }
    if session.end_ms == session.start_ms {
        session.start_ms >= start_ms && session.start_ms < end_ms_exclusive
    } else {
        session.start_ms < end_ms_exclusive && session.end_ms > start_ms
    }
}

fn battery_session_overlaps(
    session: &BatterySession,
    start_ms: i64,
    end_ms_exclusive: i64,
) -> bool {
    if end_ms_exclusive <= start_ms {
        return false;
    }
    if session.end_ms == session.start_ms {
        session.start_ms >= start_ms && session.start_ms < end_ms_exclusive
    } else {
        session.start_ms < end_ms_exclusive && session.end_ms > start_ms
    }
}

fn observe_span(
    earliest: &mut Option<i64>,
    latest: &mut Option<i64>,
    start_ms: i64,
    end_ms_exclusive: i64,
) {
    let last = if end_ms_exclusive > start_ms {
        end_ms_exclusive.saturating_sub(1)
    } else {
        start_ms
    };
    *earliest = Some(match *earliest {
        Some(value) => value.min(start_ms),
        None => start_ms,
    });
    *latest = Some(match *latest {
        Some(value) => value.max(last),
        None => last,
    });
}

fn sort_battery_sessions(sessions: &mut [BatterySession]) {
    sessions.sort_by(|left, right| {
        left.start_ms
            .cmp(&right.start_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
}

fn next_battery_id(sessions: &[BatterySession]) -> u64 {
    sessions
        .iter()
        .map(|session| session.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

fn apply_end_sample(
    session: &mut BatterySession,
    percent: Option<f64>,
    capacity_mwh: Option<f64>,
    watts: Option<f64>,
) {
    if percent.is_some() {
        session.end_percent = percent;
    }
    if capacity_mwh.is_some() {
        session.end_capacity_mwh = capacity_mwh;
    }
    if watts.is_some() {
        session.end_watts = watts;
    }
}

fn finalize_session(session: &mut BatterySession) {
    let has_percents = match (session.start_percent, session.end_percent) {
        (Some(start), Some(end)) => valid_percent(start) && valid_percent(end),
        _ => false,
    };
    let reason = if session.sample_count < 2 {
        Some(BATTERY_PARTIAL_FEWER_THAN_TWO_SAMPLES)
    } else if session.end_ms <= session.start_ms {
        Some(BATTERY_PARTIAL_ZERO_DURATION)
    } else if !has_percents {
        Some(BATTERY_PARTIAL_MISSING_PERCENT)
    } else {
        None
    };
    match reason {
        Some(reason) => {
            session.complete = false;
            session.partial_reason = Some(reason.to_string());
        }
        None => {
            session.complete = true;
            session.partial_reason = None;
        }
    }
}

fn push_csv_field(output: &mut String, field: &str) {
    let needs_quotes = field
        .chars()
        .any(|character| matches!(character, ',' | '"' | '\r' | '\n'));
    if !needs_quotes {
        output.push_str(field);
        return;
    }
    output.push('"');
    for character in field.chars() {
        if character == '"' {
            output.push('"');
        }
        output.push(character);
    }
    output.push('"');
}

fn push_optional_f64_csv(output: &mut String, value: Option<f64>) {
    if let Some(number) = value {
        if number.is_finite() {
            output.push_str(&number.to_string());
        }
    }
}

fn app_summary_to_value(app: &AppUsageSummary) -> Value {
    json!({
        "executableKey": app.executable_key.clone(),
        "executablePath": app.executable_path.clone(),
        "displayName": app.display_name.clone(),
        "foregroundMs": app.foreground_ms,
        "observedActivations": app.observed_activations,
        "peakWorkingSetBytes": app.peak_working_set_bytes,
        "workingSetByteMs": app.working_set_byte_ms,
        "cpuTimeMs": app.cpu_time_ms,
    })
}

fn calendar_day_to_value(day: &CalendarDaySummary) -> Value {
    json!({
        "day": day.day,
        "year": day.year,
        "month": day.month,
        "dayOfMonth": day.day_of_month,
        "hasData": day.has_data,
        "foregroundMs": day.foreground_ms,
        "observedActivations": day.observed_activations,
        "cpuTimeMs": day.cpu_time_ms,
        "workingSetByteMs": day.working_set_byte_ms,
        "peakWorkingSetBytes": day.peak_working_set_bytes,
        "appCount": day.app_count,
        "batterySessions": day.battery_sessions,
        "batteryChargingMs": day.battery_charging_ms,
        "batteryDischargingMs": day.battery_discharging_ms,
        "metricSamples": day.metric_samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_and_order(store: &UsageStore) -> Vec<String> {
        store
            .battery_sessions
            .iter()
            .map(|session| format!("{}:{}", session.id, session.kind.name()))
            .collect()
    }

    #[test]
    fn empty_store_queries_and_clear() {
        let mut store = UsageStore::new(1_000);
        assert_eq!(store.schema_version, USAGE_SCHEMA_VERSION);
        assert_eq!(store.created_at_ms, 1_000);
        assert!(store.is_empty());
        assert!(store.validate().is_ok());
        assert!(store.app("anything.exe").is_none());
        assert!(store.top_by_foreground(5).is_empty());
        assert!(store.top_by_activations(5).is_empty());
        assert!(store.top_by_peak_memory(5).is_empty());
        assert!(store.top_by_weighted_memory(5).is_empty());
        assert!(store.top_by_cpu(5).is_empty());
        assert!(store
            .top_apps_in_range(UsageRange::AllTime, AppMetric::Cpu, 5)
            .is_empty());
        assert!(store.foreground_sessions().is_empty());
        assert!(store
            .battery_sessions_in_range(UsageRange::AllTime)
            .is_empty());
        let summary = store.battery_summary();
        assert_eq!(summary.total_sessions, 0);
        assert_eq!(summary.completed_sessions, 0);
        assert_eq!(summary.partial_sessions, 0);
        assert_eq!(summary.total_on_battery_seconds, 0);
        assert!(summary.average_discharge_percent_per_hour.is_none());
        assert!(summary.average_watts.is_none());
        assert!(store.metric_day_summaries(0).is_empty());
        assert!(store
            .metric_aggregate_in_range("missing", UsageRange::AllTime)
            .is_none());
        let day = store.calendar_day(0);
        assert!(!day.has_data);
        assert_eq!(day.year, 1970);
        assert_eq!(day.month, 1);
        assert_eq!(day.day_of_month, 1);
        assert!(store.recorded_calendar_days().is_empty());
        assert!(store.period_summary(UsageRange::AllTime).recorded_days == 0);

        store.record_foreground_sample("a.exe", "A", 10, 5, true);
        store.clear();
        assert!(store.is_empty());
        assert_eq!(store.created_at_ms, 1_000);
        assert_eq!(store.schema_version, USAGE_SCHEMA_VERSION);
        assert!(store.open_foreground_session_id.is_none());
        assert!(store.top_by_foreground(5).is_empty());
        assert_eq!(store.battery_summary().total_sessions, 0);
    }

    #[test]
    fn day_bucketing_is_timezone_neutral_from_unix_time() {
        assert_eq!(utc_day_index_from_seconds(0), 0);
        assert_eq!(utc_day_index_from_seconds(SECONDS_PER_DAY - 1), 0);
        assert_eq!(utc_day_index_from_seconds(SECONDS_PER_DAY), 1);
        assert_eq!(utc_day_index_from_seconds(-1), -1);
        assert_eq!(utc_day_index_from_ms(DAY_MS - 1), 0);
        assert_eq!(utc_day_index_from_ms(DAY_MS), 1);
        assert_eq!(utc_day_index_from_ms(-1), -1);
        assert_eq!(day_start_ms(-1), -DAY_MS);
        assert_eq!(day_end_ms_exclusive(-1), 0);

        assert_eq!(
            civil_date_from_day(0),
            CivilDate {
                year: 1970,
                month: 1,
                day: 1
            }
        );
        assert_eq!(
            civil_date_from_day(-1),
            CivilDate {
                year: 1969,
                month: 12,
                day: 31
            }
        );
        let leap_day = day_from_civil(2024, 2, 29).unwrap();
        assert_eq!(
            civil_date_from_day(leap_day),
            CivilDate {
                year: 2024,
                month: 2,
                day: 29
            }
        );
        assert!(day_from_civil(2023, 2, 29).is_none());
        assert!(day_from_civil(2024, 13, 1).is_none());
        assert!(day_from_civil(2024, 4, 31).is_none());

        assert_eq!(month_index(1970, 1), Some(0));
        assert_eq!(month_index(1970, 12), Some(11));
        assert_eq!(month_index(1969, 12), Some(-1));
        assert_eq!(month_index(2024, 0), None);
        assert_eq!(month_parts(0), (1970, 1));
        assert_eq!(month_parts(-1), (1969, 12));
        let feb = month_index(2024, 2).unwrap();
        let (start, end) = month_day_bounds(feb).unwrap();
        assert_eq!(end - start, 29);
        assert_eq!(start, day_from_civil(2024, 2, 1).unwrap());
        assert_eq!(end, day_from_civil(2024, 3, 1).unwrap());

        assert!(UsageRange::Day(0).contains_day(0));
        assert!(!UsageRange::Day(0).contains_day(-1));
        assert!(UsageRange::month(2024, 2).unwrap().contains_day(leap_day));
        assert!(UsageRange::AllTime.contains_day(-100_000));
        assert_eq!(UsageRange::Day(0).label(), "1970-01-01");
        assert_eq!(UsageRange::Month(-1).label(), "1969-12");
        assert_eq!(UsageRange::AllTime.label(), "All time");
    }

    #[test]
    fn foreground_sessions_days_and_attribution_work() {
        let mut store = UsageStore::new(0);
        let day0_t = 2 * HOUR_MS;
        let day1_t = DAY_MS + 3 * HOUR_MS;
        assert!(store.record_foreground_sample(
            "C:\\Apps\\Edit.exe",
            "Editor",
            day0_t,
            1_500,
            true
        ));
        assert!(store.record_foreground_sample(
            "c:\\apps\\edit.exe",
            "Editor Pro",
            day0_t + 5_000,
            2_500,
            false
        ));
        assert!(store.record_foreground_sample(
            "C:\\Apps\\Browser.exe",
            "Browser",
            day1_t,
            500,
            true
        ));
        assert!(store.record_memory_sample("C:\\Apps\\Browser.exe", day1_t + 1_000, 1_000));
        assert!(store.record_memory_sample("C:\\Apps\\Browser.exe", day1_t + 3_000, 2_000));
        assert!(store.record_cpu_sample("C:\\Apps\\Browser.exe", day1_t + 3_500, 300));
        assert!(store.record_foreground_sample(
            "C:\\Apps\\Browser.exe",
            "Browser",
            day1_t + 4_000,
            1_000,
            false
        ));
        assert!(!store.record_foreground_sample("   ", "Ghost", 1, 10, true));

        assert_eq!(store.apps.len(), 2);
        let edit = store.app("C:\\APPS\\EDIT.EXE").unwrap();
        assert_eq!(edit.display_name, "Editor Pro");
        assert_eq!(edit.foreground_ms, 4_000);
        assert_eq!(edit.observed_activations, 1);
        assert_eq!(edit.daily[&0].foreground_ms, 4_000);
        assert_eq!(edit.daily[&0].observed_activations, 1);

        let browser = store.app("c:\\apps\\browser.exe").unwrap();
        assert_eq!(browser.foreground_ms, 1_500);
        assert_eq!(browser.observed_activations, 1);
        assert_eq!(browser.peak_working_set_bytes, 2_000);
        assert_eq!(browser.working_set_byte_ms, 2_000_000);
        assert_eq!(browser.cpu_time_ms, 300);
        assert_eq!(browser.daily[&1].foreground_ms, 1_500);
        assert_eq!(browser.daily[&1].observed_activations, 1);
        assert_eq!(browser.daily[&1].cpu_time_ms, 300);
        assert_eq!(browser.daily[&1].working_set_byte_ms, 2_000_000);
        assert_eq!(browser.daily[&1].peak_working_set_bytes, 2_000);

        assert_eq!(store.foreground_sessions.len(), 2);
        let first = &store.foreground_sessions[0];
        assert_eq!(first.id, 1);
        assert_eq!(first.display_name, "Editor Pro");
        assert_eq!(first.start_ms, day0_t);
        assert_eq!(first.end_ms, day1_t);
        assert_eq!(first.foreground_ms, 4_000);
        assert_eq!(first.observed_activations, 1);
        let second = &store.foreground_sessions[1];
        assert_eq!(second.id, 2);
        assert_eq!(second.executable_key, "c:\\apps\\browser.exe");
        assert_eq!(second.start_ms, day1_t);
        assert_eq!(second.end_ms, day1_t + 4_000);
        assert_eq!(second.foreground_ms, 1_500);
        assert_eq!(second.observed_activations, 1);
        assert_eq!(second.cpu_time_ms, 300);
        assert_eq!(second.peak_working_set_bytes, 2_000);
        assert_eq!(second.working_set_byte_ms, 2_000_000);
        assert_eq!(second.end_day(), 1);
        assert_eq!(store.open_foreground_session_id, Some(2));

        let top_foreground = store.top_by_foreground(10);
        let ranked: Vec<&str> = top_foreground
            .iter()
            .map(|app| app.executable_key.as_str())
            .collect();
        assert_eq!(ranked, vec!["c:\\apps\\edit.exe", "c:\\apps\\browser.exe"]);
        assert_eq!(store.top_by_cpu(10).len(), 1);
        assert_eq!(store.top_by_cpu(10)[0].cpu_time_ms, 300);
        assert_eq!(
            store.top_by_peak_memory(10)[0].peak_working_set_bytes,
            2_000
        );
        assert_eq!(
            store.top_by_weighted_memory(10)[0].working_set_byte_ms,
            2_000_000
        );
        assert_eq!(store.top_by_activations(10).len(), 2);
        assert!(store.top_by_foreground(0).is_empty());

        let day0_apps = store.app_usage_for_day(0);
        assert_eq!(day0_apps.len(), 1);
        assert_eq!(day0_apps[0].display_name, "Editor Pro");
        assert_eq!(day0_apps[0].foreground_ms, 4_000);
        let day1_apps = store.app_usage_in_range(UsageRange::Month(0));
        assert_eq!(day1_apps.len(), 2);
        let sessions_day1 = store.foreground_sessions_for_day(1);
        assert_eq!(sessions_day1.len(), 2);
        assert_eq!(sessions_day1[0].id, 1);
        assert_eq!(sessions_day1[1].id, 2);
        let between = store.app_usage_between_days(1, 2);
        assert_eq!(between.len(), 1);
        assert_eq!(between[0].executable_key, "c:\\apps\\browser.exe");
        assert!(store.app_usage_between_days(2, 2).is_empty());

        assert!(store.finish_foreground_session(day1_t + 6_000));
        assert!(!store.finish_foreground_session(day1_t + 7_000));
        assert!(store.open_foreground_session_id.is_none());
        assert_eq!(store.foreground_sessions[1].end_ms, day1_t + 6_000);
        assert!(store.validate().is_ok());
    }

    #[test]
    fn complete_archive_keeps_old_days_sessions_and_metrics_without_pruning() {
        let mut store = UsageStore::new(10);
        let old_day = -500i64;
        assert!(old_day < -90);
        let old_at = day_start_ms(old_day) + HOUR_MS;
        let recent_at = day_start_ms(0) + 2 * HOUR_MS;
        assert!(store.record_foreground_sample("old.exe", "Old", old_at, 1_500, true));
        assert!(store.record_foreground_sample("old.exe", "Old", recent_at, 2_500, false));
        assert!(store.record_memory_sample("old.exe", old_at, 1_000));
        assert!(store.record_memory_sample("old.exe", old_at + 2_000, 2_000));
        assert!(store.record_cpu_sample("old.exe", old_at + 2_500, 100));
        store.record_battery_sample(
            old_at,
            BatterySessionKind::Discharging,
            Some(80.0),
            Some(40_000.0),
            Some(10.0),
        );
        store.record_battery_sample(
            old_at + HOUR_MS,
            BatterySessionKind::Discharging,
            Some(70.0),
            Some(35_000.0),
            Some(10.0),
        );
        assert!(store.finish_battery_session(old_at + HOUR_MS, None, None, None));
        assert!(store.record_metric_sample("cpu.total", "percent", old_at, 12.5));
        assert!(store.record_metric_sample("cpu.total", "percent", recent_at, 25.0));

        let json = store.to_json().expect("serialize");
        assert!(json.contains("\"version\": 1"));
        let restored = UsageStore::from_json(&json).expect("parse");
        assert_eq!(restored, store);
        assert!(restored.validate().is_ok());

        let app = restored.app("old.exe").unwrap();
        assert!(app.daily.contains_key(&old_day));
        assert!(app.daily.contains_key(&0));
        assert_eq!(app.daily.len(), 2);
        assert_eq!(app.foreground_ms, 4_000);
        assert_eq!(app.working_set_byte_ms, 2_000_000);
        assert_eq!(app.cpu_time_ms, 100);
        assert_eq!(restored.foreground_sessions.len(), 1);
        assert_eq!(restored.foreground_sessions[0].start_ms, old_at);
        assert_eq!(restored.battery_sessions.len(), 1);
        assert!(restored.battery_sessions[0].complete);
        assert_eq!(restored.metrics["cpu.total"].days.len(), 2);
        assert!(restored.metrics["cpu.total"].days.contains_key(&old_day));
        assert_eq!(
            restored
                .metric_aggregate_in_range("cpu.total", UsageRange::AllTime)
                .unwrap()
                .count,
            2
        );
        let old_summary = restored.calendar_day(old_day);
        assert!(old_summary.has_data);
        assert_eq!(old_summary.year, 1968);
        assert_eq!(old_summary.month, 8);
        assert_eq!(old_summary.day_of_month, 19);
    }

    #[test]
    fn battery_sessions_track_complete_and_partial_with_honest_averages() {
        let mut store = UsageStore::new(0);
        let first_id = store.record_battery_sample(
            0,
            BatterySessionKind::Discharging,
            Some(80.0),
            Some(40_000.0),
            Some(30.0),
        );
        assert_eq!(first_id, 1);
        let same_id = store.record_battery_sample(
            HOUR_MS,
            BatterySessionKind::Discharging,
            Some(60.0),
            Some(30_000.0),
            None,
        );
        assert_eq!(same_id, first_id);
        assert_eq!(
            store.record_battery_sample(
                HOUR_MS / 2,
                BatterySessionKind::Discharging,
                Some(89.0),
                None,
                None
            ),
            first_id
        );
        assert!(store.finish_battery_session(HOUR_MS, None, None, None));
        assert!(!store.finish_battery_session(HOUR_MS, None, None, None));

        let session = &store.battery_sessions[0];
        assert!(session.complete);
        assert!(session.partial_reason.is_none());
        assert_eq!(session.sample_count, 2);
        assert_eq!(session.start_percent, Some(80.0));
        assert_eq!(session.end_percent, Some(60.0));
        assert_eq!(session.start_capacity_mwh, Some(40_000.0));
        assert_eq!(session.end_capacity_mwh, Some(30_000.0));
        assert_eq!(session.start_watts, Some(30.0));
        assert_eq!(session.end_watts, Some(30.0));
        assert_eq!(session.average_watts(), Some(30.0));
        assert_eq!(session.duration_ms(), HOUR_MS as u64);
        assert_eq!(session.discharge_percent_per_hour(), Some(20.0));

        let charge_id = store.record_battery_sample(
            HOUR_MS + 1_000,
            BatterySessionKind::Charging,
            Some(60.0),
            Some(30_000.0),
            Some(45.0),
        );
        assert_eq!(charge_id, 2);
        let discharge_id = store.record_battery_sample(
            2 * HOUR_MS,
            BatterySessionKind::Discharging,
            Some(70.0),
            Some(35_000.0),
            Some(20.0),
        );
        assert_eq!(discharge_id, 3);
        assert_eq!(
            kinds_and_order(&store),
            vec!["1:Discharging", "2:Charging", "3:Discharging"]
        );
        let charging = &store.battery_sessions[1];
        assert!(!charging.complete);
        assert_eq!(
            charging.partial_reason.as_deref(),
            Some(BATTERY_PARTIAL_FEWER_THAN_TWO_SAMPLES)
        );
        assert_eq!(charging.discharge_percent_per_hour(), None);
        assert_eq!(charging.average_watts(), Some(45.0));

        store.record_battery_sample(
            2 * HOUR_MS + 30 * 60 * 1_000,
            BatterySessionKind::Discharging,
            Some(65.0),
            Some(32_500.0),
            Some(20.0),
        );
        assert!(store.finish_battery_session(3 * HOUR_MS, Some(50.0), Some(25_000.0), Some(20.0)));
        let summary = store.battery_summary();
        assert_eq!(summary.total_sessions, 3);
        assert_eq!(summary.completed_sessions, 2);
        assert_eq!(summary.partial_sessions, 1);
        assert_eq!(summary.total_on_battery_seconds, 7_200);
        assert_eq!(summary.average_discharge_percent_per_hour, Some(20.0));
        assert_eq!(summary.average_watts, Some(25.0));

        let day0 = store.battery_summary_in_range(UsageRange::Day(0));
        assert_eq!(day0, summary);
        let day1 = store.battery_summary_in_range(UsageRange::Day(1));
        assert_eq!(day1.total_sessions, 0);
        assert_eq!(day1.total_on_battery_seconds, 0);
        assert!(day1.average_discharge_percent_per_hour.is_none());
        assert!(store
            .battery_sessions_in_range(UsageRange::Day(1))
            .is_empty());

        let mut partial_store = UsageStore::new(0);
        let id = partial_store.record_battery_sample(
            0,
            BatterySessionKind::Discharging,
            Some(50.0),
            None,
            Some(10.0),
        );
        assert!(partial_store.finish_battery_session(0, None, None, None));
        let session = &partial_store.battery_sessions[0];
        assert_eq!(session.id, id);
        assert!(!session.complete);
        assert_eq!(
            session.partial_reason.as_deref(),
            Some(BATTERY_PARTIAL_FEWER_THAN_TWO_SAMPLES)
        );
        assert_eq!(session.discharge_percent_per_hour(), None);
        let summary = partial_store.battery_summary();
        assert_eq!(summary.completed_sessions, 0);
        assert_eq!(summary.partial_sessions, 1);
        assert_eq!(summary.total_on_battery_seconds, 0);
        assert!(summary.average_discharge_percent_per_hour.is_none());
        assert!(summary.average_watts.is_none());

        let mut missing_percent = UsageStore::new(0);
        missing_percent.record_battery_sample(
            0,
            BatterySessionKind::Discharging,
            None,
            None,
            Some(5.0),
        );
        missing_percent.record_battery_sample(
            1_000,
            BatterySessionKind::Discharging,
            None,
            None,
            Some(5.0),
        );
        assert!(missing_percent.finish_battery_session(1_000, None, None, None));
        let session = &missing_percent.battery_sessions[0];
        assert!(!session.complete);
        assert_eq!(session.sample_count, 2);
        assert_eq!(
            session.partial_reason.as_deref(),
            Some(BATTERY_PARTIAL_MISSING_PERCENT)
        );
        assert!(session.discharge_percent_per_hour().is_none());
        assert_eq!(missing_percent.battery_summary().average_watts, None);
        assert!(missing_percent.validate().is_ok());
    }

    #[test]
    fn battery_helpers_reject_invalid_inputs_and_never_invent_lifespan() {
        assert_eq!(health_percent(25_000.0, 50_000.0), Some(50.0));
        assert_eq!(health_percent(60_000.0, 50_000.0), Some(100.0));
        assert_eq!(health_percent(0.0, 50_000.0), None);
        assert_eq!(health_percent(40_000.0, 0.0), None);
        assert_eq!(health_percent(f64::NAN, 50_000.0), None);
        assert_eq!(health_percent(40_000.0, f64::INFINITY), None);

        assert_eq!(discharge_percent_per_hour(10.0, 50_000.0), Some(20.0));
        assert_eq!(discharge_percent_per_hour(0.0, 50_000.0), None);
        assert_eq!(discharge_percent_per_hour(-5.0, 50_000.0), None);
        assert_eq!(discharge_percent_per_hour(10.0, 0.0), None);
        assert_eq!(discharge_percent_per_hour(f64::NAN, 50_000.0), None);

        assert_eq!(remaining_hours(50.0, 50_000.0, 10.0), Some(2.5));
        assert_eq!(remaining_hours(0.0, 50_000.0, 10.0), Some(0.0));
        assert_eq!(remaining_hours(-1.0, 50_000.0, 10.0), None);
        assert_eq!(remaining_hours(101.0, 50_000.0, 10.0), None);
        assert_eq!(remaining_hours(50.0, 0.0, 10.0), None);
        assert_eq!(remaining_hours(50.0, 50_000.0, 0.0), None);
        assert_eq!(remaining_hours(50.0, f64::INFINITY, 10.0), None);

        let health = battery_health(Some(25_000.0), Some(50_000.0), Some(120.4));
        assert_eq!(health.health_percent, Some(50.0));
        assert_eq!(health.cycle_count, Some(120));
        assert!(health.unavailable_reason.is_none());
        let no_full = battery_health(None, Some(50_000.0), Some(f64::NAN));
        assert!(no_full.health_percent.is_none());
        assert!(no_full.cycle_count.is_none());
        assert!(no_full.unavailable_reason.is_some());
        assert!(battery_health(Some(25_000.0), None, None)
            .unavailable_reason
            .is_some());
        assert!(battery_health(Some(0.0), Some(50_000.0), None)
            .unavailable_reason
            .is_some());

        let lifespan = battery_lifespan();
        assert!(lifespan.expected_years.is_none());
        assert_eq!(
            lifespan.unavailable_reason,
            BATTERY_LIFESPAN_UNAVAILABLE_REASON
        );
        assert!(BATTERY_LIFESPAN_UNAVAILABLE_REASON.contains("does not expose"));
        assert!(PER_PROCESS_BATTERY_UNAVAILABLE_REASON.contains("no per-app battery"));
    }

    #[test]
    fn calendar_days_and_months_cover_utc_boundaries_and_empty_days() {
        let mut store = UsageStore::new(0);
        let jan31 = day_from_civil(2024, 1, 31).unwrap();
        let feb1 = jan31 + 1;
        let late_jan = day_start_ms(jan31) + 23 * HOUR_MS + 30 * 60 * 1_000;
        let early_feb = day_start_ms(feb1) + 30 * 60 * 1_000;
        assert!(store.record_foreground_sample(
            "C:\\Apps\\Calendar.exe",
            "Calendar",
            day_start_ms(jan31) + HOUR_MS,
            1_000,
            true
        ));
        assert!(store.record_foreground_sample(
            "C:\\Apps\\Calendar.exe",
            "Calendar",
            day_start_ms(feb1) + HOUR_MS,
            2_000,
            false
        ));
        store.record_battery_sample(
            late_jan,
            BatterySessionKind::Discharging,
            Some(80.0),
            Some(40_000.0),
            Some(10.0),
        );
        store.record_battery_sample(
            early_feb,
            BatterySessionKind::Discharging,
            Some(79.0),
            Some(39_500.0),
            Some(10.0),
        );
        assert!(store.finish_battery_session(early_feb, None, None, None));
        assert!(store.record_metric_sample(
            "cpu.total",
            "percent",
            day_start_ms(jan31) + 12 * HOUR_MS,
            20.0
        ));

        let jan_month = store.calendar_month_parts(2024, 1);
        assert_eq!(jan_month.len(), 31);
        assert_eq!(jan_month[0].year, 2024);
        assert_eq!(jan_month[0].month, 1);
        assert_eq!(jan_month[0].day_of_month, 1);
        assert!(!jan_month[0].has_data);
        assert_eq!(jan_month[30].day_of_month, 31);
        assert!(jan_month[30].has_data);
        let jan_summary = &jan_month[30];
        assert_eq!(jan_summary.app_count, 1);
        assert_eq!(jan_summary.foreground_ms, 1_000);
        assert_eq!(jan_summary.observed_activations, 1);
        assert_eq!(jan_summary.battery_sessions, 1);
        assert_eq!(jan_summary.battery_discharging_ms, 1_800_000);
        assert_eq!(jan_summary.battery_charging_ms, 0);
        assert_eq!(jan_summary.metric_samples, 1);

        let feb_summary = store.calendar_day(feb1);
        assert_eq!(feb_summary.year, 2024);
        assert_eq!(feb_summary.month, 2);
        assert_eq!(feb_summary.day_of_month, 1);
        assert!(feb_summary.has_data);
        assert_eq!(feb_summary.app_count, 1);
        assert_eq!(feb_summary.foreground_ms, 2_000);
        assert_eq!(feb_summary.observed_activations, 0);
        assert_eq!(feb_summary.battery_sessions, 1);
        assert_eq!(feb_summary.battery_discharging_ms, 1_800_000);
        assert_eq!(feb_summary.metric_samples, 0);

        let recorded = store.recorded_calendar_days();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].day, jan31);
        assert_eq!(recorded[1].day, feb1);
        assert_eq!(
            store
                .calendar_days_in_range(UsageRange::Month(month_index(2024, 1).unwrap()))
                .len(),
            31
        );
        assert_eq!(store.calendar_days_in_range(UsageRange::Day(feb1)).len(), 1);
        assert_eq!(store.calendar_days_in_range(UsageRange::AllTime), recorded);
        assert!(store.calendar_month_parts(2024, 13).is_empty());
        assert_eq!(store.calendar_month_parts(2024, 2).len(), 29);
    }

    #[test]
    fn metrics_record_days_lifetime_ranges_and_ignore_invalid_samples() {
        let mut store = UsageStore::new(0);
        let day0 = 0;
        let day1 = 1;
        assert!(store.record_metric_sample(
            "cpu.total",
            "percent",
            day_start_ms(day0) + 1_000,
            10.0
        ));
        assert!(store.record_metric_sample(
            "cpu.total",
            "percent",
            day_start_ms(day0) + 2_000,
            12.0
        ));
        assert!(store.record_metric_sample(
            "cpu.total",
            "percent",
            day_start_ms(day1) + 1_000,
            2.0
        ));
        assert!(store.record_metric_day_aggregate(
            "cpu.total",
            "percent",
            day0,
            MetricAggregate::single(8.0)
        ));
        assert!(!store.record_metric_sample("cpu.total", "percent", 0, f64::NAN));
        assert!(!store.record_metric_sample("   ", "percent", 0, 1.0));
        assert!(!store.record_metric_day_aggregate(
            "cpu.total",
            "percent",
            day0,
            MetricAggregate::default()
        ));
        let invalid = MetricAggregate {
            count: 1,
            sum: 1.0,
            min: 2.0,
            max: 1.0,
            last: 1.0,
        };
        assert!(!store.record_metric_day_aggregate("bad.metric", "x", day0, invalid));

        let mut memory = MetricAggregate::single(50.0);
        memory.push(70.0);
        assert!(store.record_metric_day_aggregate("memory.free.gb", "GB", day0, memory));

        let cpu_day0 = store
            .metric_aggregate_in_range("cpu.total", UsageRange::Day(day0))
            .unwrap();
        assert_eq!(cpu_day0.count, 3);
        assert_eq!(cpu_day0.sum, 30.0);
        assert_eq!(cpu_day0.min, 8.0);
        assert_eq!(cpu_day0.max, 12.0);
        assert_eq!(cpu_day0.last, 8.0);
        assert_eq!(cpu_day0.average(), 10.0);

        let cpu_day1 = store
            .metric_aggregate_in_range("cpu.total", UsageRange::Day(day1))
            .unwrap();
        assert_eq!(cpu_day1.count, 1);
        assert_eq!(cpu_day1.sum, 2.0);

        let cpu_all = store
            .metric_aggregate_in_range("cpu.total", UsageRange::AllTime)
            .unwrap();
        assert_eq!(cpu_all.count, 4);
        assert_eq!(cpu_all.sum, 32.0);
        assert_eq!(cpu_all.min, 2.0);
        assert_eq!(cpu_all.max, 12.0);
        assert_eq!(cpu_all.last, 2.0);
        assert_eq!(cpu_all.average(), 8.0);

        let cpu_month = store
            .metric_aggregate_in_range("cpu.total", UsageRange::Month(0))
            .unwrap();
        assert_eq!(cpu_month, cpu_all);
        assert!(store
            .metric_aggregate_in_range("cpu.total", UsageRange::Day(2))
            .is_none());
        assert!(store
            .metric_aggregate_in_range("missing", UsageRange::AllTime)
            .is_none());

        let day0_summaries = store.metric_day_summaries(day0);
        assert_eq!(day0_summaries.len(), 2);
        assert_eq!(day0_summaries[0].metric, "cpu.total");
        assert_eq!(day0_summaries[0].unit, "percent");
        assert_eq!(day0_summaries[0].aggregate, cpu_day0);
        assert_eq!(day0_summaries[1].metric, "memory.free.gb");
        assert_eq!(day0_summaries[1].unit, "GB");
        assert_eq!(day0_summaries[1].aggregate.count, 2);
        assert_eq!(day0_summaries[1].aggregate.sum, 120.0);
        assert_eq!(day0_summaries[1].aggregate.average(), 60.0);

        let summaries_day1 = store.metric_summaries_in_range(UsageRange::Day(day1));
        assert_eq!(summaries_day1.len(), 1);
        assert_eq!(summaries_day1[0].metric, "cpu.total");
        assert_eq!(summaries_day1[0].aggregate, cpu_day1);
        assert!(store
            .metric_summaries_in_range(UsageRange::Day(2))
            .is_empty());

        let mut aggregate = MetricAggregate::single(3.0);
        aggregate.push(f64::INFINITY);
        aggregate.push(5.0);
        assert_eq!(aggregate.count, 2);
        assert_eq!(aggregate.sum, 8.0);
        assert_eq!(aggregate.min, 3.0);
        assert_eq!(aggregate.max, 5.0);
        assert_eq!(aggregate.last, 5.0);
        assert_eq!(aggregate.average(), 4.0);
        assert!(!aggregate.is_empty());
        assert!(aggregate.is_valid());
        assert!(MetricAggregate::EMPTY.is_empty());
        assert!(!MetricAggregate::EMPTY.is_valid());
        assert_eq!(MetricAggregate::EMPTY.average(), 0.0);
    }

    #[test]
    fn comparisons_report_absolute_delta_and_refuse_misleading_percentages() {
        let plus = compare_metric(150, 100);
        assert_eq!(plus.current, 150);
        assert_eq!(plus.baseline, 100);
        assert_eq!(plus.absolute_delta, 50);
        assert_eq!(plus.percent_change, Some(50.0));
        assert!(plus.percent_unavailable_reason.is_none());
        let minus = compare_metric(50, 100);
        assert_eq!(minus.absolute_delta, -50);
        assert_eq!(minus.percent_change, Some(-50.0));
        let equal = compare_metric(7, 7);
        assert_eq!(equal.absolute_delta, 0);
        assert_eq!(equal.percent_change, Some(0.0));
        let zero_baseline = compare_metric(25, 0);
        assert_eq!(zero_baseline.absolute_delta, 25);
        assert!(zero_baseline.percent_change.is_none());
        assert_eq!(
            zero_baseline.percent_unavailable_reason,
            Some(ZERO_BASELINE_REASON)
        );

        let mut store = UsageStore::new(0);
        let t0 = day_start_ms(0) + HOUR_MS;
        let t1 = day_start_ms(1) + 2 * HOUR_MS;
        assert!(store.record_foreground_sample("a.exe", "A", t0, 4_000, true));
        assert!(store.record_cpu_sample("a.exe", t0 + 500, 100));
        assert!(store.record_foreground_sample("a.exe", "A", t1, 6_000, true));
        assert!(store.record_cpu_sample("a.exe", t1 + 500, 300));

        let day_comparison = store.compare_with_previous(UsageRange::Day(1)).unwrap();
        assert_eq!(day_comparison.current.range, UsageRange::Day(1));
        assert_eq!(day_comparison.baseline.range, UsageRange::Day(0));
        assert_eq!(day_comparison.current.foreground_ms, 6_000);
        assert_eq!(day_comparison.baseline.foreground_ms, 4_000);
        assert_eq!(day_comparison.foreground.current, 6_000);
        assert_eq!(day_comparison.foreground.baseline, 4_000);
        assert_eq!(day_comparison.foreground.absolute_delta, 2_000);
        assert_eq!(day_comparison.foreground.percent_change, Some(50.0));
        assert_eq!(day_comparison.observed_activations.absolute_delta, 0);
        assert_eq!(
            day_comparison.observed_activations.percent_change,
            Some(0.0)
        );
        assert_eq!(day_comparison.cpu_time.current, 300);
        assert_eq!(day_comparison.cpu_time.baseline, 100);
        assert_eq!(day_comparison.cpu_time.absolute_delta, 200);
        assert_eq!(day_comparison.cpu_time.percent_change, Some(200.0));
        assert_eq!(day_comparison.working_set_byte_memory.current, 0);
        assert_eq!(day_comparison.working_set_byte_memory.baseline, 0);
        assert!(day_comparison
            .working_set_byte_memory
            .percent_change
            .is_none());
        assert_eq!(
            day_comparison
                .working_set_byte_memory
                .percent_unavailable_reason,
            Some(ZERO_BASELINE_REASON)
        );
        assert_eq!(
            day_comparison.recorded_duration.current,
            (DAY_MS - 1) as u64
        );
        assert_eq!(
            day_comparison.recorded_duration.baseline,
            (DAY_MS - 1) as u64
        );
        assert_eq!(day_comparison.recorded_duration.absolute_delta, 0);
        assert_eq!(day_comparison.recorded_duration.percent_change, Some(0.0));

        let no_baseline = store.compare_with_previous(UsageRange::Day(0)).unwrap();
        assert_eq!(no_baseline.baseline.recorded_days, 0);
        assert_eq!(no_baseline.current.recorded_days, 1);
        assert_eq!(no_baseline.foreground.current, 4_000);
        assert_eq!(no_baseline.foreground.baseline, 0);
        assert_eq!(no_baseline.foreground.absolute_delta, 4_000);
        assert!(no_baseline.foreground.percent_change.is_none());
        assert_eq!(
            no_baseline.foreground.percent_unavailable_reason,
            Some(NO_BASELINE_DATA_REASON)
        );
        assert_eq!(no_baseline.recorded_duration.current, (DAY_MS - 1) as u64);
        assert_eq!(no_baseline.recorded_duration.baseline, 0);
        assert_eq!(
            no_baseline.recorded_duration.percent_unavailable_reason,
            Some(NO_BASELINE_DATA_REASON)
        );

        let month_comparison = store.compare_with_previous(UsageRange::Month(0)).unwrap();
        assert_eq!(month_comparison.current.range, UsageRange::Month(0));
        assert_eq!(month_comparison.baseline.range, UsageRange::Month(-1));
        assert_eq!(month_comparison.current.recorded_days, 2);
        assert_eq!(month_comparison.current.foreground_ms, 10_000);
        assert_eq!(month_comparison.baseline.recorded_days, 0);
        assert!(store.compare_with_previous(UsageRange::AllTime).is_none());
        assert!(store
            .compare_with_previous(UsageRange::Day(i64::MIN))
            .is_none());

        let mut battery_store = UsageStore::new(0);
        let b0 = day_start_ms(0);
        let b1 = day_start_ms(1);
        battery_store.record_battery_sample(
            b0,
            BatterySessionKind::Discharging,
            Some(80.0),
            None,
            Some(10.0),
        );
        battery_store.record_battery_sample(
            b0 + HOUR_MS,
            BatterySessionKind::Discharging,
            Some(70.0),
            None,
            Some(10.0),
        );
        assert!(battery_store.finish_battery_session(b0 + HOUR_MS, None, None, None));
        battery_store.record_battery_sample(
            b1,
            BatterySessionKind::Discharging,
            Some(80.0),
            None,
            Some(20.0),
        );
        battery_store.record_battery_sample(
            b1 + 2 * HOUR_MS,
            BatterySessionKind::Discharging,
            Some(60.0),
            None,
            Some(20.0),
        );
        assert!(battery_store.finish_battery_session(b1 + 2 * HOUR_MS, None, None, None));
        let battery_comparison = battery_store
            .compare_with_previous(UsageRange::Day(1))
            .unwrap();
        assert_eq!(
            battery_comparison.current.recorded_duration_ms,
            2 * HOUR_MS as u64
        );
        assert_eq!(
            battery_comparison.baseline.recorded_duration_ms,
            HOUR_MS as u64
        );
        assert_eq!(
            battery_comparison.recorded_duration.absolute_delta,
            HOUR_MS as i128
        );
        assert_eq!(
            battery_comparison.recorded_duration.percent_change,
            Some(100.0)
        );
        assert_eq!(
            battery_comparison
                .battery_discharging_duration
                .absolute_delta,
            HOUR_MS as i128
        );
        assert_eq!(
            battery_comparison
                .battery_discharging_duration
                .percent_change,
            Some(100.0)
        );
        assert_eq!(battery_comparison.battery_charging_duration.current, 0);
        assert!(battery_comparison
            .battery_charging_duration
            .percent_change
            .is_none());
        assert_eq!(
            battery_comparison
                .battery_charging_duration
                .percent_unavailable_reason,
            Some(ZERO_BASELINE_REASON)
        );
    }

    #[test]
    fn json_handles_corrupt_entries_versions_validation_and_defaults() {
        assert!(UsageStore::from_json("").unwrap().is_empty());
        assert!(UsageStore::from_json("   ").unwrap().is_empty());
        assert!(UsageStore::from_json("null").unwrap().is_empty());
        assert!(matches!(
            UsageStore::from_json("{broken"),
            Err(UsageError::MalformedJson(_))
        ));
        assert!(matches!(
            UsageStore::from_json("[]"),
            Err(UsageError::InvalidDocument(_))
        ));
        assert!(matches!(
            UsageStore::from_json("{\"version\":2}"),
            Err(UsageError::UnsupportedVersion(2))
        ));
        assert!(matches!(
            UsageStore::from_json("{\"version\":\"1\"}"),
            Err(UsageError::InvalidDocument(_))
        ));

        let corrupt = r#"{
  "version": 1,
  "createdAtMs": 42,
  "apps": [
    {
      "executablePath": "C:\\Good.exe",
      "displayName": "Good",
      "firstSeenMs": 10,
      "lastSeenMs": 20,
      "foregroundMs": 5,
      "observedActivations": 1,
      "daily": [
        {"day": -5, "foregroundMs": 5, "observedActivations": 1},
        {"bad": 1}
      ]
    },
    {"executablePath": "   "},
    17
  ],
  "foregroundSessions": [
    {"id": 3, "executablePath": "C:\\Good.exe", "startMs": 10, "endMs": 20, "foregroundMs": 5},
    {"id": 3, "executablePath": "C:\\Dup.exe", "startMs": 5, "endMs": 9, "foregroundMs": 4},
    {"executablePath": "C:\\MissingStart.exe"},
    {"id": 0, "startMs": 30, "displayName": "NoPath"}
  ],
  "openForegroundSessionId": 999,
  "batterySessions": [
    {
      "id": 2,
      "kind": "Discharging",
      "startMs": 0,
      "endMs": 3600000,
      "startPercent": 120,
      "endPercent": 50,
      "startWatts": -1,
      "endWatts": 5,
      "sampleCount": 2,
      "complete": true
    },
    {"id": 2, "kind": "Bogus", "startMs": 0, "endMs": 1},
    {
      "id": 0,
      "kind": "Charging",
      "startMs": 5,
      "endMs": 3,
      "complete": false,
      "partialReason": "fewer than two samples"
    }
  ],
  "metrics": [
    {
      "metric": "cpu.total",
      "unit": "percent",
      "lifetime": {"count": 1, "sum": 5, "min": 5, "max": 5, "last": 5},
      "days": [
        {"day": 0, "count": 1, "sum": 5, "min": 5, "max": 5, "last": 5},
        {"day": 1, "count": 1, "sum": "bad"}
      ]
    },
    {"metric": "", "unit": "percent"},
    {
      "metric": "bad.metric",
      "lifetime": {"count": 1, "sum": 1, "min": 2, "max": 1, "last": 1}
    }
  ]
}"#;
        let restored = UsageStore::from_json(corrupt).expect("parse document");
        assert!(restored.validate().is_ok());
        assert_eq!(restored.created_at_ms, 42);
        assert_eq!(restored.apps.len(), 1);
        let good = restored.app("c:\\GOOD.EXE").unwrap();
        assert_eq!(good.display_name, "Good");
        assert_eq!(good.foreground_ms, 5);
        assert_eq!(good.daily.len(), 1);
        assert_eq!(good.daily[&-5].foreground_ms, 5);
        assert_eq!(restored.foreground_sessions.len(), 2);
        assert_eq!(restored.foreground_sessions[0].id, 4);
        assert_eq!(restored.foreground_sessions[0].start_ms, 5);
        assert_eq!(restored.foreground_sessions[1].id, 3);
        assert_eq!(restored.foreground_sessions[1].start_ms, 10);
        assert!(restored.open_foreground_session_id.is_none());
        assert_eq!(restored.battery_sessions.len(), 2);
        assert_eq!(restored.battery_sessions[0].id, 2);
        assert!(restored.battery_sessions[0].complete);
        assert_eq!(restored.battery_sessions[0].start_percent, Some(100.0));
        assert_eq!(restored.battery_sessions[0].start_watts, None);
        assert_eq!(restored.battery_sessions[0].end_watts, Some(5.0));
        assert_eq!(restored.battery_sessions[1].id, 3);
        assert_eq!(restored.battery_sessions[1].end_ms, 5);
        assert!(!restored.battery_sessions[1].complete);
        assert_eq!(
            restored.battery_sessions[1].partial_reason.as_deref(),
            Some(BATTERY_PARTIAL_FEWER_THAN_TWO_SAMPLES)
        );
        assert_eq!(restored.metrics.len(), 1);
        assert_eq!(restored.metrics["cpu.total"].days.len(), 1);
        assert_eq!(restored.metrics["cpu.total"].lifetime.count, 1);
        assert!(UsageStore::from_json_or_default("{bad").is_empty());

        let mut invalid = UsageStore::new(0);
        invalid.schema_version = 2;
        assert_eq!(invalid.validate(), Err(UsageError::UnsupportedVersion(2)));
        invalid.schema_version = USAGE_SCHEMA_VERSION;
        assert!(invalid.record_foreground_sample("a.exe", "A", 0, 1, true));
        assert!(invalid.validate().is_ok());
        let mut duplicate = invalid.clone();
        let duplicate_session = duplicate.foreground_sessions[0].clone();
        duplicate.foreground_sessions.push(duplicate_session);
        assert!(matches!(
            duplicate.validate(),
            Err(UsageError::InvalidDocument(_))
        ));

        let mut bad_battery = UsageStore::new(0);
        bad_battery.record_battery_sample(0, BatterySessionKind::Charging, Some(50.0), None, None);
        bad_battery.battery_sessions[0].start_percent = Some(150.0);
        assert!(matches!(
            bad_battery.validate(),
            Err(UsageError::InvalidDocument(_))
        ));

        let mut complete_with_reason = UsageStore::new(0);
        complete_with_reason.record_battery_sample(
            0,
            BatterySessionKind::Charging,
            Some(50.0),
            None,
            None,
        );
        assert!(complete_with_reason.finish_battery_session(1_000, Some(60.0), None, None));
        assert!(complete_with_reason.battery_sessions[0].complete);
        complete_with_reason.battery_sessions[0].partial_reason =
            Some("should not be present".to_string());
        assert!(matches!(
            complete_with_reason.validate(),
            Err(UsageError::InvalidDocument(_))
        ));

        let mut bad_app = UsageStore::new(0);
        bad_app.record_foreground_sample("a.exe", "A", 0, 1, true);
        bad_app.apps.get_mut("a.exe").unwrap().last_seen_ms = -1;
        assert!(matches!(
            bad_app.validate(),
            Err(UsageError::InvalidDocument(_))
        ));
        assert!(UsageError::UnsupportedVersion(3)
            .to_string()
            .contains("not supported"));
    }

    #[test]
    fn csv_and_range_export_helpers_escape_and_report_real_values() {
        let mut store = UsageStore::new(0);
        let path = "C:\\Apps\\My, \"App\".exe";
        let name = "My \"App\", Main";
        let t = day_start_ms(0) + 5 * HOUR_MS;
        assert!(store.record_foreground_sample(path, name, t, 2_500, true));
        assert!(store.record_memory_sample(path, t, 4_096));
        assert!(store.record_memory_sample(path, t + 1_000, 8_192));
        assert!(store.record_cpu_sample(path, t + 1_500, 250));
        assert!(store.record_foreground_sample(path, name, t + 2_500, 0, false));
        store.record_battery_sample(
            t,
            BatterySessionKind::Discharging,
            Some(80.0),
            None,
            Some(12.5),
        );
        store.record_battery_sample(
            t + HOUR_MS,
            BatterySessionKind::Discharging,
            Some(70.0),
            None,
            Some(10.0),
        );
        assert!(store.finish_battery_session(t + HOUR_MS, None, None, None));
        assert!(store.record_metric_sample("cpu.total", "percent", t, 15.0));
        assert!(store.record_metric_sample("cpu.total", "percent", t + 1_000, 25.0));

        let apps = store.apps_csv();
        assert!(apps.starts_with("executable_key,executable_path,display_name,first_seen_ms,last_seen_ms,foreground_ms,observed_activations,peak_working_set_bytes,working_set_byte_ms,cpu_time_ms\r\n"));
        assert!(apps.ends_with("\r\n"));
        assert_eq!(apps.lines().count(), 2);
        assert!(apps.contains("\"c:\\apps\\my, \"\"app\"\".exe\""));
        assert!(apps.contains("\"C:\\Apps\\My, \"\"App\"\".exe\""));
        assert!(apps.contains("\"My \"\"App\"\", Main\""));
        assert!(apps.contains(format!(",{},{},2500,1,8192,4096000,250\r", t, t + 2_500).as_str()));

        let range_apps = store.range_apps_csv(UsageRange::Day(0));
        assert!(range_apps.starts_with("executable_key,executable_path,display_name,foreground_ms,observed_activations,peak_working_set_bytes,working_set_byte_ms,cpu_time_ms\r\n"));
        assert_eq!(range_apps.lines().count(), 2);
        assert!(range_apps.contains(",2500,1,8192,4096000,250\r"));
        assert_eq!(store.range_apps_csv(UsageRange::Day(2)).lines().count(), 1);

        let sessions = store.foreground_sessions_csv();
        assert!(sessions.starts_with("id,executable_key,executable_path,display_name,start_ms,end_ms,duration_ms,foreground_ms,observed_activations,cpu_time_ms,peak_working_set_bytes,working_set_byte_ms\r\n"));
        assert_eq!(sessions.lines().count(), 2);
        assert!(sessions.contains("\"My \"\"App\"\", Main\""));
        assert!(sessions
            .contains(format!(",{},{},2500,2500,1,250,8192,4096000\r", t, t + 2_500).as_str()));

        let battery_csv = store.battery_sessions_csv();
        assert!(battery_csv.starts_with("id,kind,start_ms,end_ms,duration_ms,start_percent,end_percent,start_capacity_mwh,end_capacity_mwh,start_watts,end_watts,sample_count,complete,partial_reason,discharge_percent_per_hour,average_watts\r\n"));
        assert_eq!(battery_csv.lines().count(), 2);
        let battery_line = battery_csv.lines().nth(1).unwrap();
        assert_eq!(
            battery_line,
            format!(
                "1,Discharging,{},{},3600000,80,70,,,12.5,10,2,true,,10,11.25",
                t,
                t + HOUR_MS
            )
            .as_str()
        );

        let metric_csv = store.metric_days_csv();
        assert!(metric_csv.starts_with("metric,unit,day,count,sum,min,max,last,average\r\n"));
        assert_eq!(metric_csv.lines().count(), 2);
        assert_eq!(
            metric_csv.lines().nth(1),
            Some("cpu.total,percent,0,2,40,15,25,25,20")
        );

        let exported = store
            .range_export_json(UsageRange::Day(0), 12_345)
            .expect("export");
        let value: Value = serde_json::from_str(&exported).expect("valid export json");
        assert_eq!(value["version"].as_u64(), Some(1));
        assert_eq!(value["exportedAtMs"].as_i64(), Some(12_345));
        assert_eq!(value["range"].as_str(), Some("1970-01-01"));
        assert_eq!(value["period"]["range"].as_str(), Some("1970-01-01"));
        assert_eq!(value["period"]["recordedDays"].as_u64(), Some(1));
        assert_eq!(value["period"]["foregroundMs"].as_u64(), Some(2_500));
        assert_eq!(value["period"]["observedActivations"].as_u64(), Some(1));
        assert_eq!(value["period"]["cpuTimeMs"].as_u64(), Some(250));
        assert_eq!(
            value["period"]["workingSetByteMs"].as_u64(),
            Some(4_096_000)
        );
        assert_eq!(value["period"]["peakWorkingSetBytes"].as_u64(), Some(8_192));
        assert_eq!(
            value["period"]["batteryDischargingMs"].as_u64(),
            Some(3_600_000)
        );
        assert_eq!(value["period"]["batteryChargingMs"].as_u64(), Some(0));
        assert_eq!(
            value["period"]["batteryDischargingSessions"].as_u64(),
            Some(1)
        );
        assert_eq!(value["period"]["metricSamples"].as_u64(), Some(2));
        assert_eq!(value["apps"].as_array().unwrap().len(), 1);
        assert_eq!(
            value["apps"][0]["displayName"].as_str(),
            Some("My \"App\", Main")
        );
        assert_eq!(value["apps"][0]["foregroundMs"].as_u64(), Some(2_500));
        assert_eq!(
            value["apps"][0]["workingSetByteMs"].as_u64(),
            Some(4_096_000)
        );
        assert_eq!(value["battery"]["totalSessions"].as_u64(), Some(1));
        assert_eq!(value["battery"]["completedSessions"].as_u64(), Some(1));
        assert_eq!(value["battery"]["partialSessions"].as_u64(), Some(0));
        assert_eq!(
            value["battery"]["totalOnBatterySeconds"].as_u64(),
            Some(3_600)
        );
        assert_eq!(
            value["battery"]["averageDischargePercentPerHour"].as_f64(),
            Some(10.0)
        );
        assert_eq!(value["battery"]["averageWatts"].as_f64(), Some(11.25));
        assert_eq!(value["days"].as_array().unwrap().len(), 1);
        let day_json = &value["days"][0];
        assert_eq!(day_json["day"].as_i64(), Some(0));
        assert_eq!(day_json["year"].as_i64(), Some(1970));
        assert_eq!(day_json["month"].as_u64(), Some(1));
        assert_eq!(day_json["dayOfMonth"].as_u64(), Some(1));
        assert_eq!(day_json["hasData"].as_bool(), Some(true));
        assert_eq!(day_json["foregroundMs"].as_u64(), Some(2_500));
        assert_eq!(day_json["observedActivations"].as_u64(), Some(1));
        assert_eq!(day_json["cpuTimeMs"].as_u64(), Some(250));
        assert_eq!(day_json["workingSetByteMs"].as_u64(), Some(4_096_000));
        assert_eq!(day_json["peakWorkingSetBytes"].as_u64(), Some(8_192));
        assert_eq!(day_json["appCount"].as_u64(), Some(1));
        assert_eq!(day_json["batterySessions"].as_u64(), Some(1));
        assert_eq!(day_json["batteryDischargingMs"].as_u64(), Some(3_600_000));
        assert_eq!(day_json["batteryChargingMs"].as_u64(), Some(0));
        assert_eq!(day_json["metricSamples"].as_u64(), Some(2));

        let empty_export = store
            .range_export_json(UsageRange::Day(2), 1)
            .expect("export empty day");
        let empty_value: Value = serde_json::from_str(&empty_export).expect("valid");
        assert!(empty_value["apps"].as_array().unwrap().is_empty());
        assert_eq!(empty_value["period"]["recordedDays"].as_u64(), Some(0));
        assert_eq!(empty_value["battery"]["totalSessions"].as_u64(), Some(0));
        assert_eq!(empty_value["days"].as_array().unwrap().len(), 1);
        assert_eq!(empty_value["days"][0]["hasData"].as_bool(), Some(false));
        assert_eq!(empty_value["days"][0]["day"].as_i64(), Some(2));

        let all_export = store
            .range_export_json(UsageRange::AllTime, 5)
            .expect("export all time");
        let all_value: Value = serde_json::from_str(&all_export).expect("valid");
        assert_eq!(all_value["range"].as_str(), Some("All time"));
        assert_eq!(all_value["days"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn invalid_samples_and_out_of_order_memory_do_not_corrupt_store() {
        let mut store = UsageStore::new(0);
        assert!(!store.record_foreground_sample("  ", "A", 0, 10, true));
        assert!(!store.record_memory_sample("", 0, 10));
        assert!(!store.record_memory_sample("   ", 0, 10));
        assert!(!store.record_cpu_sample("", 0, 10));
        assert!(!store.record_cpu_sample("   ", 0, 10));
        assert!(store.is_empty());

        assert!(store.record_memory_sample("m.exe", 1_000, 100));
        assert!(store.record_memory_sample("m.exe", 3_000, 200));
        assert!(store.record_memory_sample("m.exe", 2_000, 999));
        let app = store.app("m.exe").unwrap();
        assert_eq!(app.peak_working_set_bytes, 999);
        assert_eq!(app.working_set_byte_ms, 200_000);
        assert_eq!(app.last_memory_at_ms, Some(3_000));
        assert_eq!(app.last_working_set_bytes, 200);

        assert!(store.record_memory_sample("m.exe", 3_000, 300));
        let app = store.app("m.exe").unwrap();
        assert_eq!(app.working_set_byte_ms, 200_000);
        assert_eq!(app.peak_working_set_bytes, 999);
        assert_eq!(app.last_memory_at_ms, Some(3_000));
        assert_eq!(app.last_working_set_bytes, 300);
        assert!(store.validate().is_ok());
    }
}
