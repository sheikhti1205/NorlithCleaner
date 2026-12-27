//! Bounded local cleanup run records for the Activity page.
//!
//! The product build keeps the records in a small line-based file beside
//! `settings.json` and rewrites it atomically. A diagnostic build keeps the
//! same records in memory only: it has no path, reads nothing and never writes.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use norlith_core::cleanup_plan::CleanupReceipt;
use norlith_core::operations::CleanupReport;

/// File name used beside the settings file in the product build.
pub const FILE_NAME: &str = "activity.txt";
/// Schema version written into the local activity file.
pub const SCHEMA_VERSION: u32 = 1;
/// Oldest records are dropped once this many runs are kept.
pub const MAX_RECORDS: usize = 50;

const FILE_HEADER: &str = "norlith-activity";

/// What started a recorded cleanup run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivitySource {
    Manual,
    Scheduled {
        schedule_id: String,
        schedule_name: String,
    },
}

/// Status filter choices for the Activity cleanup history browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ActivityFilter {
    #[default]
    All,
    Completed,
    Partial,
    Failed,
}

impl ActivityFilter {
    pub const ALL: [ActivityFilter; 4] = [
        ActivityFilter::All,
        ActivityFilter::Completed,
        ActivityFilter::Partial,
        ActivityFilter::Failed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ActivityFilter::All => "All",
            ActivityFilter::Completed => "Completed",
            ActivityFilter::Partial => "Partly completed",
            ActivityFilter::Failed => "Failed",
        }
    }

    pub fn matches(self, record: &ActivityRecord) -> bool {
        match self {
            ActivityFilter::All => true,
            ActivityFilter::Completed => record.failed_count == 0 && record.succeeded_count > 0,
            ActivityFilter::Partial => record.succeeded_count > 0 && record.failed_count > 0,
            ActivityFilter::Failed => record.succeeded_count == 0 && record.failed_count > 0,
        }
    }
}

impl ActivitySource {
    pub fn label(&self) -> String {
        match self {
            ActivitySource::Manual => "Manual cleanup".to_string(),
            ActivitySource::Scheduled { schedule_name, .. } => {
                format!("Scheduled: {schedule_name}")
            }
        }
    }
}

/// One operation outcome copied from a real cleanup report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityOperation {
    pub operation: String,
    pub display_name: String,
    pub succeeded: bool,
    pub duration_ms: u64,
    pub native_error_code: i32,
    pub failure_message: Option<String>,
}

/// One completed cleanup run retained for the Activity page and export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityRecord {
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub elapsed_ms: u64,
    pub available_before_bytes: u64,
    pub available_after_bytes: u64,
    pub succeeded_count: usize,
    pub failed_count: usize,
    pub source: ActivitySource,
    pub rows: Vec<ActivityOperation>,
}

impl ActivityRecord {
    /// Builds a record from the actual report, never from the preview.
    pub fn from_report(report: &CleanupReport, source: ActivitySource) -> Self {
        let receipt = CleanupReceipt::from_report(report);
        let rows = receipt
            .rows
            .iter()
            .map(|row| ActivityOperation {
                operation: row.operation.name().to_string(),
                display_name: row.display_name.to_string(),
                succeeded: row.succeeded,
                duration_ms: row.duration.as_millis().min(u128::from(u64::MAX)) as u64,
                native_error_code: row.native_error_code,
                failure_message: row.failure_message.clone(),
            })
            .collect();
        Self {
            started_at_ms: system_time_to_unix_ms(receipt.started_at),
            finished_at_ms: system_time_to_unix_ms(receipt.finished_at),
            elapsed_ms: receipt.elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            available_before_bytes: receipt.available_before_bytes,
            available_after_bytes: receipt.available_after_bytes,
            succeeded_count: receipt.succeeded_count,
            failed_count: receipt.failed_count,
            source,
            rows,
        }
    }

    pub fn available_change_bytes(&self) -> i64 {
        self.available_after_bytes as i64 - self.available_before_bytes as i64
    }
}

/// Bounded activity records, persistent in the product and memory-only in the
/// diagnostic build.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivityStore {
    path: Option<PathBuf>,
    records: Vec<ActivityRecord>,
    load_warning: Option<String>,
    write_locked: Option<String>,
}

impl ActivityStore {
    /// Opens the store beside `settings_path` when `persistent` is true and the
    /// product feature is enabled. Otherwise the store stays memory-only.
    pub fn open(settings_path: &Path, persistent: bool) -> Self {
        let mut store = Self::default();
        #[cfg(feature = "product")]
        {
            if persistent {
                let parent = settings_path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let path = parent.join(FILE_NAME);
                store.path = Some(path.clone());
                store.load(&path);
            }
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = (settings_path, persistent);
        }
        store
    }

    pub fn new_in_memory() -> Self {
        Self::default()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn is_persistent(&self) -> bool {
        cfg!(feature = "product") && self.path.is_some()
    }

    pub fn records(&self) -> &[ActivityRecord] {
        &self.records
    }

    pub fn load_warning(&self) -> Option<String> {
        self.load_warning.clone()
    }

    /// True when loading found a damaged or newer file and writes stay blocked.
    pub fn is_write_locked(&self) -> bool {
        self.write_locked.is_some()
    }

    /// Adds a record, keeps the newest `MAX_RECORDS`, and saves when persistent.
    pub fn push(&mut self, record: ActivityRecord) -> Result<(), String> {
        if let Some(message) = &self.write_locked {
            return Err(message.clone());
        }
        self.records.insert(0, record);
        if self.records.len() > MAX_RECORDS {
            self.records.truncate(MAX_RECORDS);
        }
        self.save()
    }

    /// Clears the retained runs. The diagnostic build only clears memory.
    pub fn clear(&mut self) -> Result<(), String> {
        if let Some(message) = &self.write_locked {
            return Err(message.clone());
        }
        self.records.clear();
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        #[cfg(feature = "product")]
        {
            if let Some(message) = &self.write_locked {
                return Err(message.clone());
            }
            let Some(path) = &self.path else {
                return Ok(());
            };
            let contents = serialize_records(&self.records);
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let token = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let temp = parent.join(format!(
                ".norlith-activity-{}-{token}.tmp",
                std::process::id()
            ));
            std::fs::write(&temp, contents.as_bytes())
                .map_err(|error| format!("The activity file could not be written: {error}"))?;
            if let Err(error) = std::fs::rename(&temp, path) {
                let _ = std::fs::remove_file(&temp);
                return Err(format!("The activity file could not be saved: {error}"));
            }
            Ok(())
        }
        #[cfg(not(feature = "product"))]
        {
            Ok(())
        }
    }

    #[cfg(feature = "product")]
    fn load(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                let message =
                    format!("Activity history could not be read and is left unchanged: {error}");
                self.write_locked = Some(message.clone());
                self.load_warning = Some(message);
                return;
            }
        };
        match parse_records(&text) {
            Ok((records, skipped)) => {
                self.records = records;
                if skipped {
                    let message = "Some activity records were malformed; the file is kept read-only so the original stays intact."
                        .to_string();
                    self.write_locked = Some(message.clone());
                    self.load_warning = Some(message);
                }
            }
            Err(message) => {
                let message =
                    format!("{message} The file is kept read-only so it is not overwritten.");
                self.write_locked = Some(message.clone());
                self.load_warning = Some(message);
            }
        }
    }
}

pub fn system_time_to_unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn escape_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn serialize_records(records: &[ActivityRecord]) -> String {
    let mut out = String::new();
    out.push_str(FILE_HEADER);
    out.push('\t');
    out.push_str(&SCHEMA_VERSION.to_string());
    out.push('\n');
    for record in records {
        let (source, schedule_id, schedule_name) = match &record.source {
            ActivitySource::Manual => ("manual", "", ""),
            ActivitySource::Scheduled {
                schedule_id,
                schedule_name,
            } => ("scheduled", schedule_id.as_str(), schedule_name.as_str()),
        };
        out.push_str("R\t");
        out.push_str(&record.started_at_ms.to_string());
        out.push('\t');
        out.push_str(&record.finished_at_ms.to_string());
        out.push('\t');
        out.push_str(&record.elapsed_ms.to_string());
        out.push('\t');
        out.push_str(&record.available_before_bytes.to_string());
        out.push('\t');
        out.push_str(&record.available_after_bytes.to_string());
        out.push('\t');
        out.push_str(&record.succeeded_count.to_string());
        out.push('\t');
        out.push_str(&record.failed_count.to_string());
        out.push('\t');
        out.push_str(source);
        out.push('\t');
        out.push_str(&escape_field(schedule_id));
        out.push('\t');
        out.push_str(&escape_field(schedule_name));
        out.push('\t');
        out.push_str(&record.rows.len().to_string());
        out.push('\n');
        for row in &record.rows {
            out.push_str("O\t");
            out.push_str(&escape_field(&row.operation));
            out.push('\t');
            out.push_str(&escape_field(&row.display_name));
            out.push('\t');
            out.push_str(if row.succeeded { "1" } else { "0" });
            out.push('\t');
            out.push_str(&row.duration_ms.to_string());
            out.push('\t');
            out.push_str(&row.native_error_code.to_string());
            out.push('\t');
            if let Some(message) = &row.failure_message {
                out.push('1');
                out.push('\t');
                out.push_str(&escape_field(message));
            } else {
                out.push('0');
                out.push('\t');
            }
            out.push('\n');
        }
    }
    out
}

fn parse_record(line: &str) -> Option<(ActivityRecord, usize)> {
    let fields: Vec<&str> = line.split('\t').collect();
    if fields.len() != 12 || fields[0] != "R" {
        return None;
    }
    let started_at_ms = fields[1].parse::<u64>().ok()?;
    let finished_at_ms = fields[2].parse::<u64>().ok()?;
    let elapsed_ms = fields[3].parse::<u64>().ok()?;
    let available_before_bytes = fields[4].parse::<u64>().ok()?;
    let available_after_bytes = fields[5].parse::<u64>().ok()?;
    let succeeded_count = fields[6].parse::<usize>().ok()?;
    let failed_count = fields[7].parse::<usize>().ok()?;
    let source = match fields[8] {
        "manual" => ActivitySource::Manual,
        "scheduled" => ActivitySource::Scheduled {
            schedule_id: unescape_field(fields[9]),
            schedule_name: unescape_field(fields[10]),
        },
        _ => return None,
    };
    let row_count = fields[11].parse::<usize>().ok()?;
    let record = ActivityRecord {
        started_at_ms,
        finished_at_ms,
        elapsed_ms,
        available_before_bytes,
        available_after_bytes,
        succeeded_count,
        failed_count,
        source,
        rows: Vec::with_capacity(row_count.min(64)),
    };
    Some((record, row_count))
}

fn parse_operation(line: &str) -> Option<ActivityOperation> {
    let fields: Vec<&str> = line.split('\t').collect();
    if fields.len() != 8 || fields[0] != "O" {
        return None;
    }
    let succeeded = match fields[3] {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    let duration_ms = fields[4].parse::<u64>().ok()?;
    let native_error_code = fields[5].parse::<i32>().ok()?;
    let failure_message = match fields[6] {
        "1" => Some(unescape_field(fields[7])),
        "0" => None,
        _ => return None,
    };
    Some(ActivityOperation {
        operation: unescape_field(fields[1]),
        display_name: unescape_field(fields[2]),
        succeeded,
        duration_ms,
        native_error_code,
        failure_message,
    })
}

fn parse_records(text: &str) -> Result<(Vec<ActivityRecord>, bool), String> {
    let mut lines = text.lines();
    let header = lines
        .next()
        .ok_or_else(|| "Activity history is empty and was ignored.".to_string())?;
    let expected_header = format!("{FILE_HEADER}\t{SCHEMA_VERSION}");
    if header.trim_end_matches('\r') != expected_header {
        return Err("Activity history has an unknown format and was ignored.".to_string());
    }
    let mut records = Vec::new();
    let mut pending: Option<(ActivityRecord, usize)> = None;
    let mut skipped = false;
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if line.starts_with("R\t") {
            if let Some((record, expected)) = pending.take() {
                if record.rows.len() == expected {
                    records.push(record);
                } else {
                    skipped = true;
                }
            }
            match parse_record(line) {
                Some(parsed) => pending = Some(parsed),
                None => skipped = true,
            }
        } else if line.starts_with("O\t") {
            if let Some((record, _)) = pending.as_mut() {
                match parse_operation(line) {
                    Some(operation) => record.rows.push(operation),
                    None => skipped = true,
                }
            } else {
                skipped = true;
            }
        } else {
            skipped = true;
        }
    }
    if let Some((record, expected)) = pending {
        if record.rows.len() == expected {
            records.push(record);
        } else {
            skipped = true;
        }
    }
    records.truncate(MAX_RECORDS);
    if records.is_empty() && skipped {
        return Err("Activity history was malformed and was ignored.".to_string());
    }
    Ok((records, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(index: u64) -> ActivityRecord {
        ActivityRecord {
            started_at_ms: 1_000 + index,
            finished_at_ms: 2_000 + index,
            elapsed_ms: 50 + index,
            available_before_bytes: 100,
            available_after_bytes: 200,
            succeeded_count: 1,
            failed_count: 0,
            source: ActivitySource::Manual,
            rows: vec![ActivityOperation {
                operation: "empty_working_sets".to_string(),
                display_name: "Empty working sets".to_string(),
                succeeded: true,
                duration_ms: 12,
                native_error_code: 0,
                failure_message: None,
            }],
        }
    }

    #[test]
    fn memory_store_bounds_records_and_never_writes() {
        let mut store = ActivityStore::new_in_memory();
        for index in 0..(MAX_RECORDS as u64 + 5) {
            store.push(record(index)).expect("push");
        }
        assert_eq!(store.records().len(), MAX_RECORDS);
        assert!(store.records()[0].started_at_ms > store.records()[1].started_at_ms);
        assert!(store.path().is_none());
        assert!(!store.is_persistent());
        assert!(store.load_warning().is_none());
    }

    #[test]
    fn serialized_records_round_trip_through_the_parser() {
        let mut store = ActivityStore::new_in_memory();
        store
            .push(ActivityRecord {
                source: ActivitySource::Scheduled {
                    schedule_id: "nightly\tone".to_string(),
                    schedule_name: "Nightly\\two\nthree".to_string(),
                },
                ..record(7)
            })
            .expect("push");
        let text = serialize_records(store.records());
        let parsed = parse_records(&text).expect("parse");
        assert_eq!(parsed.0, store.records());
        assert!(!parsed.1);
        assert_eq!(parsed.0[0].available_change_bytes(), 100);
    }

    #[test]
    fn malformed_records_are_skipped() {
        let text = format!(
            "{FILE_HEADER}\t{SCHEMA_VERSION}\nR\tbad\n{}",
            serialize_records(&[record(2)])
        );
        let parsed = parse_records(&text).expect("parse");
        assert_eq!(parsed.0.len(), 1);
        assert!(parsed.1);
        assert_eq!(parsed.0[0].started_at_ms, 1_002);
    }

    #[test]
    fn clear_empties_records_in_memory() {
        let mut store = ActivityStore::new_in_memory();
        store.push(record(1)).expect("push");
        store.clear().expect("clear");
        assert!(store.records().is_empty());
    }

    #[cfg(feature = "product")]
    #[test]
    fn persistent_store_round_trips_and_reloads() {
        let dir =
            std::env::temp_dir().join(format!("norlith-activity-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let settings_path = dir.join("settings.json");
        let mut store = ActivityStore::open(&settings_path, true);
        assert!(store.is_persistent());
        store.push(record(3)).expect("push");
        let reloaded = ActivityStore::open(&settings_path, true);
        assert_eq!(reloaded.records(), store.records());
        assert!(reloaded.load_warning().is_none());
        assert!(!reloaded.is_write_locked());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "product")]
    #[test]
    fn unsupported_activity_file_stays_unchanged_and_read_only() {
        let dir =
            std::env::temp_dir().join(format!("norlith-activity-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.json");
        let activity_path = dir.join(FILE_NAME);
        let original = "norlith-activity\t99\nR\tfuture\n";
        std::fs::write(&activity_path, original).unwrap();
        let mut store = ActivityStore::open(&settings_path, true);
        assert!(store.is_write_locked());
        assert!(store
            .load_warning()
            .unwrap_or_default()
            .contains("unknown format"));
        assert!(store.push(record(1)).is_err());
        assert!(store.clear().is_err());
        assert_eq!(std::fs::read_to_string(&activity_path).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
