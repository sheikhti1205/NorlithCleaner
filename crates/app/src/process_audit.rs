//! Bounded local audit trail for process actions.
//!
//! The product build appends one escaped line per attempt beside the settings
//! file. It records only the action, process identity and outcome, never command
//! lines or environment values. The diagnostic build has no path and appends
//! nothing.

#![cfg_attr(not(feature = "product"), allow(dead_code))]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// File name used beside `settings.json` in the product build.
pub const FILE_NAME: &str = "process-actions.log";
/// Maximum current audit file size in bytes before it rotates to `.old`.
pub const MAX_AUDIT_BYTES: u64 = 512 * 1024;
/// Schema version written into each audit line.
pub const RECORD_VERSION: u32 = 1;

static NEXT_ACTION_ID: AtomicU64 = AtomicU64::new(0);
static AUDIT_LOCK: Mutex<()> = Mutex::new(());

/// A readable action identifier, unique within one process run.
pub fn new_action_id(now_unix_ms: u64) -> String {
    let sequence = NEXT_ACTION_ID.fetch_add(1, Ordering::Relaxed);
    format!("{now_unix_ms}-{sequence}")
}

/// Final or intermediate state of an audited process action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditResult {
    Pending,
    Succeeded,
    Failed,
    Refused,
}

impl AuditResult {
    pub fn name(self) -> &'static str {
        match self {
            AuditResult::Pending => "pending",
            AuditResult::Succeeded => "succeeded",
            AuditResult::Failed => "failed",
            AuditResult::Refused => "refused",
        }
    }
}

/// One audited process action intent or outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    pub action_id: String,
    pub timestamp_unix_ms: u64,
    pub action: String,
    pub pid: u32,
    pub process_name: String,
    pub executable_path: String,
    pub creation_time_100ns: u64,
    pub result: AuditResult,
    pub detail: String,
}

/// Append-only local audit file. `None` path disables writes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditLog {
    path: Option<PathBuf>,
}

impl AuditLog {
    /// Opens the product audit file beside the settings file; diagnostic is off.
    pub fn open_default() -> Self {
        #[cfg(feature = "product")]
        {
            let path = norlith_platform::settings_location::default_path()
                .with_file_name(FILE_NAME);
            Self { path: Some(path) }
        }
        #[cfg(not(feature = "product"))]
        {
            Self { path: None }
        }
    }

    /// A log that writes nothing, used by the diagnostic build and tests.
    #[cfg(test)]
    pub fn disabled() -> Self {
        Self { path: None }
    }

    #[cfg(test)]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    #[cfg(test)]
    pub fn is_enabled(&self) -> bool {
        self.path.is_some()
    }

    /// Appends one record, rotating an oversized file to `.old` first.
    pub fn append(&self, record: &AuditRecord) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let line = serialize_record(record);
        append_line(path, &line)
    }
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

fn push_field(line: &mut String, value: &str) {
    line.push('\t');
    line.push_str(&escape_field(value));
}

/// Serializes one escaped, single-line audit record.
pub fn serialize_record(record: &AuditRecord) -> String {
    let mut line = String::new();
    line.push_str("A\t");
    line.push_str(&RECORD_VERSION.to_string());
    push_field(&mut line, &record.action_id);
    push_field(&mut line, &record.timestamp_unix_ms.to_string());
    push_field(&mut line, &record.action);
    push_field(&mut line, &record.pid.to_string());
    push_field(&mut line, &record.process_name);
    push_field(&mut line, &record.executable_path);
    push_field(&mut line, &record.creation_time_100ns.to_string());
    push_field(&mut line, record.result.name());
    push_field(&mut line, &record.detail);
    line.push('\n');
    line
}

fn rotated_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(FILE_NAME);
    path.with_file_name(format!("{name}.old"))
}

fn append_line(path: &Path, line: &str) -> Result<(), String> {
    let _guard = AUDIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!("The process audit folder could not be created: {error}")
            })?;
        }
    }
    if let Ok(metadata) = std::fs::metadata(path) {
        let next_size = metadata.len().saturating_add(line.len() as u64);
        if metadata.len() > 0 && next_size > MAX_AUDIT_BYTES {
            let old = rotated_path(path);
            let _ = std::fs::remove_file(&old);
            std::fs::rename(path, &old).map_err(|error| {
                format!("The process audit file could not be rotated: {error}")
            })?;
        }
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("The process audit file could not be opened: {error}"))?;
    file.write_all(line.as_bytes())
        .map_err(|error| format!("The process audit file could not be written: {error}"))?;
    file.flush()
        .map_err(|error| format!("The process audit file could not be flushed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record() -> AuditRecord {
        AuditRecord {
            action_id: "1700000000000-0".to_string(),
            timestamp_unix_ms: 1_700_000_000_000,
            action: "stop".to_string(),
            pid: 4_242,
            process_name: "sample.exe".to_string(),
            executable_path: r"C:\Apps\sample.exe".to_string(),
            creation_time_100ns: 133_000_000_000_000_000,
            result: AuditResult::Pending,
            detail: "confirmed".to_string(),
        }
    }

    #[test]
    fn serialization_orders_fields_and_ends_with_one_newline() {
        let line = serialize_record(&sample_record());
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let fields: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        assert_eq!(fields.len(), 11);
        assert_eq!(fields[0], "A");
        assert_eq!(fields[1], "1");
        assert_eq!(fields[2], "1700000000000-0");
        assert_eq!(fields[3], "1700000000000");
        assert_eq!(fields[4], "stop");
        assert_eq!(fields[5], "4242");
        assert_eq!(fields[6], "sample.exe");
        assert_eq!(fields[7], r"C:\\Apps\\sample.exe");
        assert_eq!(fields[8], "133000000000000000");
        assert_eq!(fields[9], "pending");
        assert_eq!(fields[10], "confirmed");
    }

    #[test]
    fn escaping_keeps_hostile_fields_in_one_line() {
        let mut record = sample_record();
        record.action_id = "id\twith\ttabs".to_string();
        record.process_name = "line\nbreak".to_string();
        record.executable_path = "C:\\Dir\\odd\tname.exe".to_string();
        record.detail = "carriage\rreturn and \\ slash".to_string();
        let line = serialize_record(&record);
        assert_eq!(line.matches('\n').count(), 1);
        let fields: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        assert_eq!(fields.len(), 11);
        assert_eq!(fields[2], r"id\twith\ttabs");
        assert_eq!(fields[6], r"line\nbreak");
        assert_eq!(fields[7], r"C:\\Dir\\odd\tname.exe");
        assert_eq!(fields[10], r"carriage\rreturn and \\ slash");
    }

    #[test]
    fn result_names_cover_every_outcome() {
        let cases = [
            (AuditResult::Pending, "pending"),
            (AuditResult::Succeeded, "succeeded"),
            (AuditResult::Failed, "failed"),
            (AuditResult::Refused, "refused"),
        ];
        for (result, name) in cases {
            assert_eq!(result.name(), name);
            let mut record = sample_record();
            record.result = result;
            let line = serialize_record(&record);
            let fields: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
            assert_eq!(fields[9], name);
        }
    }

    #[test]
    fn disabled_log_appends_nothing() {
        let log = AuditLog::disabled();
        assert!(!log.is_enabled());
        assert_eq!(log.path(), None);
        assert!(log.append(&sample_record()).is_ok());
    }
}
