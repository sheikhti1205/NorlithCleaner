//! Local-only persistent usage archive: foreground sessions, app usage,
//! battery sessions and recorded metric history.
//!
//! In the product build this wraps [`norlith_core::usage::UsageStore`] and
//! reads and writes its versioned JSON document beside `settings.json`. Saves
//! are atomic. A diagnostic build keeps usage in memory only, has no default
//! path and never writes a file.

#![allow(dead_code)]

use std::fmt;
#[cfg(feature = "product")]
use std::fs::{self, File};
#[cfg(feature = "product")]
use std::io::Write;
use std::path::{Path, PathBuf};

use norlith_core::usage::{AppUsage, BatterySessionKind, UsageError, UsageStore as CoreUsageStore};

/// The file name used beside the settings file.
pub const FILE_NAME: &str = "usage.json";

/// Why usage could not be saved or loaded as a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageStoreError {
    MemoryOnly,
    Usage(UsageError),
    Io(String),
    ReadOnly(String),
}

impl fmt::Display for UsageStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UsageStoreError::MemoryOnly => formatter.write_str(
                "Usage history is kept in memory only for this build; nothing was saved to disk.",
            ),
            UsageStoreError::Usage(error) => fmt::Display::fmt(error, formatter),
            UsageStoreError::Io(message) => {
                write!(formatter, "Usage history could not be saved: {message}")
            }
            UsageStoreError::ReadOnly(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for UsageStoreError {}

/// What happened when persisted usage was loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageLoadOutcome {
    Loaded,
    Missing,
    Unreadable(String),
    InMemory,
}

impl UsageLoadOutcome {
    pub fn warning(&self) -> Option<&str> {
        match self {
            UsageLoadOutcome::Unreadable(message) => Some(message),
            _ => None,
        }
    }
}

/// Stored usage archive backed by a local file or memory.
#[derive(Debug, Clone)]
pub struct UsageStore {
    usage: CoreUsageStore,
    path: Option<PathBuf>,
    write_locked: Option<String>,
}

impl Default for UsageStore {
    fn default() -> Self {
        Self::open_default()
    }
}

impl UsageStore {
    pub fn new_in_memory() -> Self {
        Self {
            usage: CoreUsageStore::new(0),
            path: None,
            write_locked: None,
        }
    }

    pub fn default_path() -> Option<PathBuf> {
        #[cfg(feature = "product")]
        {
            Some(norlith_platform::settings_location::default_path().with_file_name(FILE_NAME))
        }
        #[cfg(not(feature = "product"))]
        {
            None
        }
    }

    pub fn open_default() -> Self {
        match Self::default_path() {
            Some(path) => Self::open_path(path),
            None => Self::new_in_memory(),
        }
    }

    pub fn open_path(path: impl Into<PathBuf>) -> Self {
        #[cfg(feature = "product")]
        {
            Self {
                usage: CoreUsageStore::new(0),
                path: Some(path.into()),
                write_locked: None,
            }
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = path;
            Self::new_in_memory()
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    /// True when loading found a damaged or newer file and writes stay blocked.
    pub fn is_write_locked(&self) -> bool {
        self.write_locked.is_some()
    }

    pub fn snapshot(&self) -> CoreUsageStore {
        self.usage.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.usage.is_empty()
    }

    pub fn load(&mut self) -> UsageLoadOutcome {
        #[cfg(feature = "product")]
        {
            let Some(path) = &self.path else {
                return UsageLoadOutcome::InMemory;
            };
            let text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.write_locked = None;
                    return UsageLoadOutcome::Missing;
                }
                Err(error) => {
                    let message = format!(
                        "The usage file {} could not be read and is left unchanged: {error}",
                        path.display()
                    );
                    self.write_locked = Some(message.clone());
                    return UsageLoadOutcome::Unreadable(message);
                }
            };
            match CoreUsageStore::from_json(&text) {
                Ok(usage) => {
                    self.usage = usage;
                    self.write_locked = None;
                    UsageLoadOutcome::Loaded
                }
                Err(error) => {
                    let message = format!(
                        "The usage file {} needs attention (read-only): {error}. The file was not changed.",
                        path.display()
                    );
                    self.write_locked = Some(message.clone());
                    UsageLoadOutcome::Unreadable(message)
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            UsageLoadOutcome::InMemory
        }
    }

    pub fn save(&self) -> Result<(), UsageStoreError> {
        #[cfg(feature = "product")]
        {
            if let Some(message) = &self.write_locked {
                return Err(UsageStoreError::ReadOnly(message.clone()));
            }
            if let Some(path) = &self.path {
                let text = self.to_json_text()?;
                return write_atomic(path, &text).map_err(UsageStoreError::Io);
            }
        }
        Err(UsageStoreError::MemoryOnly)
    }

    pub fn flush(&self) -> Result<(), UsageStoreError> {
        self.save()
    }

    pub fn to_json_text(&self) -> Result<String, UsageStoreError> {
        self.usage.to_json().map_err(UsageStoreError::Usage)
    }

    pub fn replace_from_text(&mut self, text: &str) -> Result<(), UsageStoreError> {
        self.usage = CoreUsageStore::from_json(text).map_err(UsageStoreError::Usage)?;
        Ok(())
    }

    pub fn clear(&mut self) -> Result<(), UsageStoreError> {
        let mut cleared = self.usage.clone();
        cleared.clear();
        #[cfg(feature = "product")]
        {
            if let Some(message) = &self.write_locked {
                return Err(UsageStoreError::ReadOnly(message.clone()));
            }
            if let Some(path) = &self.path {
                let text = cleared.to_json().map_err(UsageStoreError::Usage)?;
                write_atomic(path, &text).map_err(UsageStoreError::Io)?;
            }
        }
        self.usage = cleared;
        Ok(())
    }

    pub fn app(&self, executable_path: &str) -> Option<&AppUsage> {
        self.usage.app(executable_path)
    }

    pub fn record_foreground_sample(
        &mut self,
        executable_path: &str,
        display_name: &str,
        at_ms: i64,
        delta_ms: u64,
        activated: bool,
    ) -> bool {
        self.usage.record_foreground_sample(
            executable_path,
            display_name,
            at_ms,
            delta_ms,
            activated,
        )
    }

    pub fn finish_foreground_session(&mut self, at_ms: i64) -> bool {
        self.usage.finish_foreground_session(at_ms)
    }

    pub fn record_memory_sample(
        &mut self,
        executable_path: &str,
        at_ms: i64,
        working_set_bytes: u64,
    ) -> bool {
        self.usage
            .record_memory_sample(executable_path, at_ms, working_set_bytes)
    }

    pub fn record_cpu_sample(
        &mut self,
        executable_path: &str,
        at_ms: i64,
        delta_cpu_ms: u64,
    ) -> bool {
        self.usage
            .record_cpu_sample(executable_path, at_ms, delta_cpu_ms)
    }

    pub fn record_battery_sample(
        &mut self,
        at_ms: i64,
        kind: BatterySessionKind,
        percent: Option<f64>,
        capacity_mwh: Option<f64>,
        watts: Option<f64>,
    ) -> u64 {
        self.usage
            .record_battery_sample(at_ms, kind, percent, capacity_mwh, watts)
    }

    pub fn finish_battery_session(
        &mut self,
        at_ms: i64,
        percent: Option<f64>,
        capacity_mwh: Option<f64>,
        watts: Option<f64>,
    ) -> bool {
        self.usage
            .finish_battery_session(at_ms, percent, capacity_mwh, watts)
    }

    pub fn record_metric_sample(
        &mut self,
        metric: &str,
        unit: &str,
        at_ms: i64,
        value: f64,
    ) -> bool {
        self.usage.record_metric_sample(metric, unit, at_ms, value)
    }
}

#[cfg(feature = "product")]
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no usable file name.", path.display()))?;
    let temp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = File::create(&temp_path)
            .map_err(|error| format!("{}: {error}", temp_path.display()))?;
        file.write_all(text.as_bytes())
            .map_err(|error| format!("{}: {error}", temp_path.display()))?;
        file.sync_all()
            .map_err(|error| format!("{}: {error}", temp_path.display()))?;
        drop(file);
        fs::rename(&temp_path, path)
            .map_err(|error| format!("{} -> {}: {error}", temp_path.display(), path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_usage_refuses_persistence_and_keeps_samples() {
        let mut store = UsageStore::new_in_memory();
        assert!(store.path().is_none());
        assert!(!store.is_persistent());
        assert_eq!(store.save(), Err(UsageStoreError::MemoryOnly));
        assert!(store.record_foreground_sample("C:\\Apps\\demo.exe", "demo", 1_000, 500, true));
        assert_eq!(store.snapshot().apps.len(), 1);
        assert!(store.clear().is_ok());
        assert!(store.is_empty());
    }

    #[cfg(feature = "product")]
    #[test]
    fn damaged_or_newer_usage_file_stays_unchanged_and_read_only() {
        let dir = std::env::temp_dir().join(format!("norlith-usage-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let original = r#"{"version": 99}"#;
        std::fs::write(&path, original).unwrap();
        let mut store = UsageStore::open_path(path.as_path());
        let outcome = store.load();
        assert!(matches!(outcome, UsageLoadOutcome::Unreadable(_)));
        assert!(outcome.warning().unwrap_or_default().contains("read-only"));
        assert!(store.is_write_locked());
        assert!(matches!(store.save(), Err(UsageStoreError::ReadOnly(_))));
        assert!(matches!(store.clear(), Err(UsageStoreError::ReadOnly(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::write(&path, "{ broken").unwrap();
        let mut broken = UsageStore::open_path(path.as_path());
        assert!(matches!(broken.load(), UsageLoadOutcome::Unreadable(_)));
        assert!(broken.is_write_locked());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
