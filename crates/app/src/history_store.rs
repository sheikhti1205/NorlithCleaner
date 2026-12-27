//! Local-only persistent history of live samples for the dashboard.
//!
//! In the product build this wraps [`norlith_core::history::History`] and reads
//! and writes a versioned JSON document under the app's local data folder,
//! beside `settings.json`. Saves are atomic: the document is written to a
//! temporary file in the same folder and renamed over the destination.
//!
//! A diagnostic build keeps history in memory only. It has no default path,
//! refuses to save, and never creates a folder or file. Only live samples enter
//! history; preview, estimate, stored-history and unavailable provenance are
//! refused before core history is called, which refuses them again.

#![allow(dead_code)]

use std::fmt;
#[cfg(feature = "product")]
use std::fs::{self, File};
#[cfg(feature = "product")]
use std::io::Write;
use std::path::{Path, PathBuf};

use norlith_core::history::{
    ChartBucketPlan, ChartRangeSpec, History, HistoryBucket, HistoryError, HistoryResolution,
    HistorySample, HistorySeries, HistorySnapshot, HistoryWindow, HistoryWindowSeries,
    RollupAggregate, CHART_MAX_BUCKETS,
};
use norlith_core::metrics::{MetricId, Provenance, Range};

/// The file name used beside the settings file.
pub const FILE_NAME: &str = "history.json";

/// Why history could not be saved or loaded as a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryStoreError {
    /// The store lives in memory only, so there is nothing to save to disk.
    MemoryOnly,
    /// Building or parsing the versioned JSON document failed.
    History(HistoryError),
    /// Writing the file failed.
    Io(String),
    /// Loading found an unreadable, damaged or newer file, so this store stays
    /// read-only to avoid overwriting the original data.
    ReadOnly(String),
}

impl fmt::Display for HistoryStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HistoryStoreError::MemoryOnly => formatter.write_str(
                "History is kept in memory only for this build; nothing was saved to disk.",
            ),
            HistoryStoreError::History(error) => fmt::Display::fmt(error, formatter),
            HistoryStoreError::Io(message) => {
                write!(formatter, "History could not be saved: {message}")
            }
            HistoryStoreError::ReadOnly(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for HistoryStoreError {}

/// What happened when persisted history was loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome {
    /// A saved history file was read.
    Loaded,
    /// No file exists yet, so history starts empty.
    Missing,
    /// The file was unreadable or not valid history. History starts empty and
    /// the message explains what was ignored.
    Unreadable(String),
    /// This store has no file; its history stays in memory.
    InMemory,
}

impl LoadOutcome {
    /// The warning to show for a file that was ignored, if any.
    pub fn warning(&self) -> Option<&str> {
        match self {
            LoadOutcome::Unreadable(message) => Some(message),
            _ => None,
        }
    }
}

/// Stored history of live samples backed by a local file or memory.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryStore {
    history: History,
    path: Option<PathBuf>,
    write_locked: Option<String>,
}

impl Default for HistoryStore {
    fn default() -> Self {
        Self::open_default()
    }
}

impl HistoryStore {
    /// An in-memory store that never persists anything.
    pub fn new_in_memory() -> Self {
        Self {
            history: History::new(),
            path: None,
            write_locked: None,
        }
    }

    /// The history file for this build, or `None` when persistence is disabled.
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

    /// Opens the default local history store. In the diagnostic build this is
    /// an in-memory store with no path, so no file is ever created.
    pub fn open_default() -> Self {
        match Self::default_path() {
            Some(path) => Self::open_path(path),
            None => Self::new_in_memory(),
        }
    }

    /// Opens a store at `path` in the product build. Other builds ignore the
    /// path and stay in memory so they cannot write history.
    pub fn open_path(path: impl Into<PathBuf>) -> Self {
        #[cfg(feature = "product")]
        {
            Self {
                history: History::new(),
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

    /// The file this store persists to, or `None` for an in-memory store.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether [`HistoryStore::save`] can write to a file.
    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    /// True when loading found a damaged or newer file and writes stay blocked
    /// so the original bytes are not replaced with an empty document.
    pub fn is_write_locked(&self) -> bool {
        self.write_locked.is_some()
    }

    /// The underlying core history for read-only queries.
    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn is_empty(&self) -> bool {
        self.history.is_empty()
    }

    /// Applies a user-chosen retention cutoff (Unix ms) to stored history.
    /// Returns whether anything was removed; callers persist by flushing.
    pub fn prune_before(&mut self, cutoff_at_ms: i64) -> bool {
        self.history.prune_before(cutoff_at_ms.div_euclid(1_000))
    }

    pub fn metric_names(&self) -> Vec<String> {
        self.history.metric_names()
    }

    /// Loads persisted history into this store.
    ///
    /// A missing file starts empty with no warning. A corrupt, unsupported or
    /// unreadable file starts empty and returns [`LoadOutcome::Unreadable`] with
    /// a warning instead of failing. An in-memory store is left as it is.
    pub fn load(&mut self) -> LoadOutcome {
        #[cfg(feature = "product")]
        {
            let Some(path) = &self.path else {
                return LoadOutcome::InMemory;
            };
            let text = match fs::read_to_string(path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.history = History::new();
                    self.write_locked = None;
                    return LoadOutcome::Missing;
                }
                Err(error) => {
                    let message = format!(
                        "The history file {} could not be read and is left unchanged: {error}",
                        path.display()
                    );
                    self.history = History::new();
                    self.write_locked = Some(message.clone());
                    return LoadOutcome::Unreadable(message);
                }
            };
            match History::from_json(&text) {
                Ok(history) => {
                    self.history = history;
                    self.write_locked = None;
                    LoadOutcome::Loaded
                }
                Err(error) => {
                    let message = format!(
                        "The history file {} needs attention (read-only): {error}. The file was not changed.",
                        path.display()
                    );
                    self.history = History::new();
                    self.write_locked = Some(message.clone());
                    LoadOutcome::Unreadable(message)
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            LoadOutcome::InMemory
        }
    }

    /// Writes the versioned JSON document atomically.
    ///
    /// An in-memory or diagnostic store returns
    /// [`HistoryStoreError::MemoryOnly`] instead of pretending it saved.
    pub fn save(&self) -> Result<(), HistoryStoreError> {
        #[cfg(feature = "product")]
        {
            if let Some(message) = &self.write_locked {
                return Err(HistoryStoreError::ReadOnly(message.clone()));
            }
            if let Some(path) = &self.path {
                let text = self.to_json_text()?;
                return write_atomic(path, &text).map_err(HistoryStoreError::Io);
            }
        }
        Err(HistoryStoreError::MemoryOnly)
    }

    /// Explicit flush for a periodic timer; identical to [`HistoryStore::save`].
    pub fn flush(&self) -> Result<(), HistoryStoreError> {
        self.save()
    }

    /// Replaces the in-memory history from a versioned JSON document. The
    /// previous history is kept when the document does not parse. This does not
    /// write to disk; call [`HistoryStore::save`] to persist it.
    pub fn replace_from_text(&mut self, text: &str) -> Result<(), HistoryStoreError> {
        let history = History::from_json(text).map_err(HistoryStoreError::History)?;
        self.history = history;
        Ok(())
    }

    /// The current history as its versioned JSON document.
    pub fn to_json_text(&self) -> Result<String, HistoryStoreError> {
        self.history.to_json().map_err(HistoryStoreError::History)
    }

    /// Current serialized size of the stored reading history in bytes, used for
    /// storage reporting and pressure warnings.
    pub fn storage_bytes(&self) -> u64 {
        self.to_json_text()
            .map(|text| text.len() as u64)
            .unwrap_or(0)
    }

    /// Clears samples, rollups and lifetime totals. When backed by a file, the
    /// empty document is saved atomically; a failed save leaves the store as it
    /// was and returns the error.
    pub fn clear(&mut self) -> Result<(), HistoryStoreError> {
        let cleared = History::new();
        #[cfg(feature = "product")]
        {
            if let Some(message) = &self.write_locked {
                return Err(HistoryStoreError::ReadOnly(message.clone()));
            }
            if let Some(path) = &self.path {
                let text = cleared.to_json().map_err(HistoryStoreError::History)?;
                write_atomic(path, &text).map_err(HistoryStoreError::Io)?;
            }
        }
        self.history = cleared;
        Ok(())
    }

    /// Records one live sample at a Unix time in milliseconds. The timestamp is
    /// kept in whole Unix seconds by core history, which also enforces the
    /// bounded retention limits.
    pub fn record_live(&mut self, at_unix_ms: i64, metric: &str, unit: &str, value: f64) -> bool {
        self.record_with_provenance(at_unix_ms, metric, unit, value, Provenance::Live)
    }

    /// Records one live sample named by a core metric id.
    pub fn record_metric(
        &mut self,
        at_unix_ms: i64,
        metric: MetricId,
        unit: &str,
        value: f64,
    ) -> bool {
        self.record_live(at_unix_ms, metric.as_str(), unit, value)
    }

    /// Records a sample only when its provenance is Live. Preview, Estimate,
    /// History and Unavailable are refused here before core history is called.
    pub fn record_with_provenance(
        &mut self,
        at_unix_ms: i64,
        metric: &str,
        unit: &str,
        value: f64,
        provenance: Provenance,
    ) -> bool {
        if !provenance.is_live() {
            return false;
        }
        let sample = HistorySample::live(at_unix_ms.div_euclid(1000), metric, unit, value);
        self.history.record(sample)
    }

    pub fn latest_at(&self) -> Option<i64> {
        self.history.latest_at()
    }

    /// When recorded tracking began, or None before the first sample and after Clear.
    pub fn tracking_started_at(&self) -> Option<i64> {
        self.history.tracking_started_at()
    }

    pub fn series(&self, metric: &str, range: Range) -> Option<HistorySeries> {
        self.history.series(metric, range)
    }

    pub fn series_in_window(
        &self,
        metric: &str,
        window: HistoryWindow,
        resolution: HistoryResolution,
    ) -> Option<HistoryWindowSeries> {
        self.history.series_in_window(metric, window, resolution)
    }

    pub fn aggregate_chart_buckets(
        &self,
        metric: &str,
        spec: ChartRangeSpec,
        window: HistoryWindow,
    ) -> Option<Vec<HistoryBucket>> {
        self.history.aggregate_chart_buckets(metric, spec, window)
    }

    pub fn aggregate_chart_buckets_with_resolution(
        &self,
        metric: &str,
        spec: ChartRangeSpec,
        window: HistoryWindow,
        resolution: HistoryResolution,
    ) -> Option<Vec<HistoryBucket>> {
        self.history
            .aggregate_chart_buckets_with_resolution(metric, spec, window, resolution)
    }

    pub fn chart_bucket_plan(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> Option<ChartBucketPlan> {
        self.history.chart_bucket_plan(metric, range, window)
    }

    pub fn aggregate_chart_buckets_on_plan(
        &self,
        metric: &str,
        plan: &ChartBucketPlan,
    ) -> Option<Vec<HistoryBucket>> {
        self.history.aggregate_chart_buckets_on_plan(metric, plan)
    }

    pub fn chart_buckets(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> Option<Vec<HistoryBucket>> {
        self.history.chart_buckets(metric, range, window)
    }

    pub fn has_chart_observations(
        &self,
        metric: &str,
        range: Range,
        window: HistoryWindow,
    ) -> bool {
        self.history.has_chart_observations(metric, range, window)
    }

    pub fn lifetime(&self, metric: &str) -> Option<RollupAggregate> {
        self.history.lifetime(metric)
    }

    pub fn snapshot(&self) -> HistorySnapshot {
        self.history.snapshot()
    }
}

/// Writes `text` to a temporary file in the same folder and renames it over
/// `path`, removing the temporary file if anything fails.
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

#[cfg(all(test, feature = "product"))]
static NEXT_TEMP_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(all(test, feature = "product"))]
struct TempDir {
    path: PathBuf,
}

#[cfg(all(test, feature = "product"))]
impl TempDir {
    fn new(name: &str) -> Self {
        let serial = NEXT_TEMP_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "norlith-history-{name}-{}-{serial}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

#[cfg(all(test, feature = "product"))]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Serialized history size at which the app warns that reading history is
/// approaching a practical working size. Nothing is deleted automatically.
pub const HISTORY_STORAGE_WARNING_BYTES: u64 = 64 * 1024 * 1024;

/// Compact human-readable storage size, e.g. `0.8 MB` or `512 B`.
pub fn format_storage_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= MIB {
        format!("{:.1} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::history::{RAW_RETENTION_MAX_SAMPLES, RAW_RETENTION_SECONDS};

    #[test]
    fn live_samples_record_in_seconds_and_query_by_range() {
        let mut store = HistoryStore::new_in_memory();
        assert!(store.is_empty());
        assert_eq!(store.tracking_started_at(), None);
        assert!(store.record_live(1_999, "cpu.total", "percent", 12.5));
        assert!(store.record_live(20_500, "cpu.total", "percent", 42.5));
        assert!(store.record_metric(61_000, MetricId("cpu.total"), "percent", 22.5));
        assert_eq!(store.tracking_started_at(), Some(1));
        assert_eq!(store.metric_names(), vec!["cpu.total".to_string()]);
        assert_eq!(
            store.history().metric_names(),
            vec!["cpu.total".to_string()]
        );

        let live = store.series("cpu.total", Range::Live).unwrap();
        assert_eq!(live.provenance, Provenance::History);
        assert_eq!(live.unit, "percent");
        let live_points: Vec<_> = live
            .points
            .iter()
            .map(|point| (point.at, point.value))
            .collect();
        assert_eq!(live_points, vec![(1, 12.5), (20, 42.5), (61, 22.5)]);

        let day = store.series("cpu.total", Range::Day).unwrap();
        assert_eq!(day.len(), 2);
        assert_eq!(day.points[0].at, 0);
        assert_eq!(day.points[0].value, 27.5);
        assert_eq!(day.points[0].aggregate.count, 2);
        assert_eq!(day.points[1].at, 60);
        assert_eq!(day.points[1].value, 22.5);

        let lifetime = store.lifetime("cpu.total").unwrap();
        assert_eq!(lifetime.count, 3);
        assert_eq!(lifetime.sum, 77.5);
        assert_eq!(lifetime.min, 12.5);
        assert_eq!(lifetime.max, 42.5);
        assert_eq!(lifetime.last, 22.5);

        let snapshot = store.snapshot();
        assert_eq!(snapshot.metrics.len(), 1);
        assert_eq!(snapshot.metrics[0].raw.len(), 3);
        assert_eq!(snapshot.metrics[0].metric, "cpu.total");
    }

    #[test]
    fn non_live_provenance_is_refused_before_history() {
        let mut store = HistoryStore::new_in_memory();
        for provenance in [
            Provenance::Preview,
            Provenance::Estimate,
            Provenance::History,
            Provenance::Unavailable,
        ] {
            assert!(!store.record_with_provenance(1_000, "gpu.usage", "percent", 50.0, provenance,));
        }
        assert!(store.is_empty());
        assert_eq!(store.tracking_started_at(), None);
        assert!(store.series("gpu.usage", Range::Live).is_none());
        assert!(store.lifetime("gpu.usage").is_none());
        assert_eq!(store.snapshot(), HistorySnapshot::default());

        assert!(!store.record_live(1_000, "  ", "percent", 1.0));
        assert!(!store.record_live(1_000, "cpu.total", "percent", f64::NAN));
        assert!(!store.record_live(1_000, "cpu.total", "percent", f64::INFINITY));
        assert!(store.is_empty());

        assert!(store.record_with_provenance(
            1_000,
            "cpu.total",
            "percent",
            10.0,
            Provenance::Live,
        ));
        assert_eq!(store.tracking_started_at(), Some(1));
    }

    #[test]
    fn retention_limits_are_enforced_by_the_store() {
        let mut store = HistoryStore::new_in_memory();
        let total = RAW_RETENTION_MAX_SAMPLES as i64 + 100;
        for index in 0_i64..total {
            assert!(store.record_live(index * 400, "cpu.total", "percent", index as f64));
        }
        let snapshot = store.snapshot();
        let metric = &snapshot.metrics[0];
        assert_eq!(metric.raw.len(), RAW_RETENTION_MAX_SAMPLES);
        assert_eq!(metric.raw.first().unwrap().at, 40);
        assert_eq!(metric.raw.last().unwrap().at, 519);
        assert_eq!(
            store.series("cpu.total", Range::Live).unwrap().len(),
            RAW_RETENTION_MAX_SAMPLES
        );
        assert_eq!(store.lifetime("cpu.total").unwrap().count, total as u64);

        let mut windowed = HistoryStore::new_in_memory();
        assert!(windowed.record_live(0, "m", "count", 1.0));
        let later = (RAW_RETENTION_SECONDS + 10) * 1_000;
        assert!(windowed.record_live(later, "m", "count", 2.0));
        let metric = &windowed.snapshot().metrics[0];
        assert_eq!(metric.raw.len(), 1);
        assert_eq!(metric.raw[0].at, RAW_RETENTION_SECONDS + 10);
    }

    #[test]
    fn replace_from_text_replaces_only_when_the_document_parses() {
        let mut source = HistoryStore::new_in_memory();
        assert!(source.record_live(10_000, "cpu.total", "percent", 12.5));
        assert!(source.record_live(20_000, "cpu.total", "percent", 42.5));
        let text = source.to_json_text().unwrap();
        assert!(text.contains("\"version\": 1"));

        let mut store = HistoryStore::new_in_memory();
        assert!(store.record_live(5_000, "memory.used", "bytes", 1024.0));
        assert_eq!(store.replace_from_text(&text), Ok(()));
        assert_eq!(store.snapshot(), source.snapshot());
        let before = store.snapshot();

        let error = store.replace_from_text("{ broken").unwrap_err();
        assert!(matches!(error, HistoryStoreError::History(_)));
        assert!(error.to_string().contains("not valid JSON"));
        assert_eq!(store.snapshot(), before);

        assert!(store.replace_from_text("").is_ok());
        assert!(store.is_empty());
    }

    #[test]
    fn in_memory_store_reports_memory_only_and_clears_memory() {
        let mut store = HistoryStore::new_in_memory();
        assert!(!store.is_persistent());
        assert_eq!(store.path(), None);
        assert_eq!(store.save(), Err(HistoryStoreError::MemoryOnly));
        assert_eq!(store.flush(), Err(HistoryStoreError::MemoryOnly));
        assert!(store.record_live(1_000, "cpu.total", "percent", 12.5));
        assert_eq!(store.load(), LoadOutcome::InMemory);
        assert!(!store.is_empty());
        assert_eq!(store.save(), Err(HistoryStoreError::MemoryOnly));
        assert!(store.clear().is_ok());
        assert!(store.is_empty());
        assert_eq!(store.lifetime("cpu.total"), None);
        assert_eq!(store.snapshot(), HistorySnapshot::default());
    }

    #[cfg(feature = "product")]
    #[test]
    fn default_path_lives_beside_settings_in_local_app_data() {
        let path = HistoryStore::default_path().expect("product builds have a history path");
        assert_eq!(path.file_name().unwrap(), "history.json");
        assert_eq!(
            path.parent().unwrap().file_name().unwrap(),
            "Norlith Cleaner"
        );
        let settings = norlith_platform::settings_location::default_path();
        assert_eq!(path.parent().unwrap(), settings.parent().unwrap());
    }

    #[cfg(not(feature = "product"))]
    #[test]
    fn diagnostic_history_stays_in_memory_and_never_creates_files() {
        assert!(HistoryStore::default_path().is_none());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!(
            "norlith-history-diagnostic-{}-{nanos}",
            std::process::id()
        ));
        let path = base.join("history.json");

        let mut store = HistoryStore::open_path(path.as_path());
        assert!(!store.is_persistent());
        assert_eq!(store.path(), None);
        assert!(store.record_live(1_000, "cpu.total", "percent", 12.5));
        assert_eq!(store.save(), Err(HistoryStoreError::MemoryOnly));
        assert_eq!(store.flush(), Err(HistoryStoreError::MemoryOnly));
        assert_eq!(store.load(), LoadOutcome::InMemory);
        assert!(store.clear().is_ok());
        assert!(store.is_empty());
        assert!(!base.exists());
        assert!(!path.exists());

        let mut opened = HistoryStore::open_default();
        assert!(!opened.is_persistent());
        assert_eq!(opened.path(), None);
        assert!(opened.record_live(1_000, "cpu.total", "percent", 12.5));
        assert_eq!(opened.save(), Err(HistoryStoreError::MemoryOnly));
        assert!(!base.exists());
    }

    #[cfg(feature = "product")]
    #[test]
    fn save_and_load_round_trip_through_a_temporary_directory() {
        let dir = TempDir::new("round-trip");
        let path = dir.path.join("data").join("history.json");
        let mut store = HistoryStore::open_path(path.as_path());
        assert!(store.is_persistent());
        assert_eq!(store.path(), Some(path.as_path()));
        assert_eq!(store.load(), LoadOutcome::Missing);
        assert!(store.is_empty());

        assert!(store.record_live(10_000, "cpu.total", "percent", 12.5));
        assert!(store.record_live(20_000, "cpu.total", "percent", 42.5));
        assert!(store.record_live(60_000, "memory.used", "bytes", 1024.0));
        assert_eq!(store.save(), Ok(()));
        assert!(path.is_file());

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"version\": 1"));
        assert!(!text.contains("Preview"));
        assert!(!text.contains("Estimate"));
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        let mut loaded = HistoryStore::open_path(path.as_path());
        assert_eq!(loaded.load(), LoadOutcome::Loaded);
        assert_eq!(loaded.snapshot(), store.snapshot());
        assert_eq!(
            loaded.series("cpu.total", Range::Live),
            store.series("cpu.total", Range::Live)
        );
        assert_eq!(loaded.lifetime("cpu.total"), store.lifetime("cpu.total"));

        assert!(store.record_live(90_000, "cpu.total", "percent", 52.5));
        assert_eq!(store.save(), Ok(()));
        let mut reloaded = HistoryStore::open_path(path.as_path());
        assert_eq!(reloaded.load(), LoadOutcome::Loaded);
        assert_eq!(reloaded.series("cpu.total", Range::Live).unwrap().len(), 3);
    }

    #[cfg(feature = "product")]
    #[test]
    fn corrupt_and_missing_files_load_empty_with_a_visible_warning() {
        let dir = TempDir::new("corrupt");
        let path = dir.path.join("history.json");

        let mut missing = HistoryStore::open_path(path.as_path());
        assert_eq!(missing.load(), LoadOutcome::Missing);
        assert!(missing.is_empty());

        std::fs::write(&path, "{ not valid json").unwrap();
        let mut corrupt = HistoryStore::open_path(path.as_path());
        let outcome = corrupt.load();
        assert!(matches!(&outcome, LoadOutcome::Unreadable(_)));
        assert!(outcome
            .warning()
            .unwrap_or_default()
            .contains("not valid JSON"));
        assert!(corrupt.is_empty());
        assert_eq!(corrupt.tracking_started_at(), None);
        assert_eq!(corrupt.snapshot(), HistorySnapshot::default());

        let original = r#"{"version": 99}"#;
        std::fs::write(&path, original).unwrap();
        let mut unsupported = HistoryStore::open_path(path.as_path());
        let outcome = unsupported.load();
        assert!(matches!(&outcome, LoadOutcome::Unreadable(_)));
        assert!(outcome.warning().unwrap_or_default().contains("version 99"));
        assert!(unsupported.is_empty());
        assert!(corrupt.is_write_locked());
        assert!(unsupported.is_write_locked());

        // A damaged or newer file stays byte-for-byte intact: recording and
        // saving must not replace it with an empty document, and explicit
        // clear is refused as well.
        let _ = corrupt.record_live(1_000, "cpu.total", "percent", 12.5);
        assert!(matches!(
            corrupt.save(),
            Err(HistoryStoreError::ReadOnly(_))
        ));
        assert!(matches!(
            corrupt.clear(),
            Err(HistoryStoreError::ReadOnly(_))
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let mut reloaded = HistoryStore::open_path(path.as_path());
        assert!(matches!(reloaded.load(), LoadOutcome::Unreadable(_)));
        assert!(reloaded.is_write_locked());
    }

    #[cfg(feature = "product")]
    #[test]
    fn clear_resets_history_and_wipes_the_saved_file() {
        let dir = TempDir::new("clear");
        let path = dir.path.join("history.json");
        let mut store = HistoryStore::open_path(path.as_path());
        assert!(store.record_live(10_000, "cpu.total", "percent", 12.5));
        assert!(store.record_live(20_000, "cpu.total", "percent", 42.5));
        assert_eq!(store.save(), Ok(()));
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(before.contains("cpu.total"));

        assert_eq!(store.clear(), Ok(()));
        assert!(store.is_empty());
        assert_eq!(store.tracking_started_at(), None);
        assert_eq!(store.lifetime("cpu.total"), None);
        assert!(store.series("cpu.total", Range::Live).is_none());
        assert_eq!(store.snapshot(), HistorySnapshot::default());

        let after = std::fs::read_to_string(&path).unwrap();
        assert!(!after.contains("cpu.total"));
        assert!(after.contains("\"version\": 1"));
        assert!(History::from_json(&after).unwrap().is_empty());

        let mut reloaded = HistoryStore::open_path(path.as_path());
        assert_eq!(reloaded.load(), LoadOutcome::Loaded);
        assert!(reloaded.is_empty());
    }

    #[cfg(feature = "product")]
    #[test]
    fn save_failure_is_reported_and_leaves_history_unchanged() {
        let dir = TempDir::new("save-failure");
        let blocker = dir.path.join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let path = blocker.join("history.json");
        let mut store = HistoryStore::open_path(path.as_path());
        assert!(store.record_live(1_000, "cpu.total", "percent", 12.5));

        let error = store.save().unwrap_err();
        assert!(matches!(error, HistoryStoreError::Io(_)));
        assert!(error.to_string().contains("History could not be saved"));

        assert!(store.clear().is_err());
        assert!(!store.is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn chart_buckets_convert_milliseconds_and_keep_empty_intervals() {
        let mut store = HistoryStore::new_in_memory();
        assert!(store.record_live(999, "cpu.total", "percent", 10.0));
        assert!(store.record_live(300_500, "cpu.total", "percent", 20.0));

        let window = HistoryWindow::new(0, 1200);
        let buckets = store
            .chart_buckets("cpu.total", Range::Live, window)
            .unwrap();
        assert_eq!(buckets.len(), 20);
        assert_eq!(buckets[0].start, 0);
        assert_eq!(buckets[0].end, 60);
        assert_eq!(buckets[0].average, Some(10.0));
        assert_eq!(buckets[0].observations, 1);
        for bucket in &buckets[1..5] {
            assert!(bucket.is_empty());
            assert_eq!(bucket.average, None);
        }
        assert_eq!(buckets[5].start, 300);
        assert_eq!(buckets[5].end, 360);
        assert_eq!(buckets[5].average, Some(20.0));
        assert_eq!(buckets[5].observations, 1);
        for bucket in &buckets[6..] {
            assert!(bucket.is_empty());
            assert_eq!(bucket.average, None);
        }
        assert_eq!(buckets[0].resolution, HistoryResolution::Minute);

        let series = store
            .series_in_window("cpu.total", window, HistoryResolution::Raw)
            .unwrap();
        assert_eq!(series.resolution, HistoryResolution::Minute);
        assert_eq!(series.points.len(), 2);
        assert_eq!(series.points[0].at, 0);
        assert_eq!(series.points[1].at, 300);

        let plan = store
            .chart_bucket_plan("cpu.total", Range::Live, window)
            .unwrap();
        assert_eq!(plan.len(), 20);
        assert_eq!(
            store
                .aggregate_chart_buckets_on_plan("cpu.total", &plan)
                .unwrap(),
            buckets
        );

        let spec = ChartRangeSpec::for_range(Range::Live);
        let spec_buckets = store
            .aggregate_chart_buckets("cpu.total", spec, window)
            .unwrap();
        assert_eq!(spec_buckets.len(), 20);
        let explicit_buckets = store
            .aggregate_chart_buckets_with_resolution(
                "cpu.total",
                spec,
                window,
                HistoryResolution::Raw,
            )
            .unwrap();
        assert_eq!(explicit_buckets.len(), 20);
        let full_window = spec.window_ending_at(21_600);
        let full_buckets = store
            .chart_buckets("cpu.total", Range::Live, full_window)
            .unwrap();
        assert_eq!(full_buckets.len(), CHART_MAX_BUCKETS);
        assert!(store.has_chart_observations("cpu.total", Range::Live, window));
        assert!(store
            .chart_buckets("missing", Range::Live, window)
            .is_none());
        assert!(!store.has_chart_observations("missing", Range::Live, window));
    }

    #[test]
    fn storage_size_counts_serialized_history_and_formats_units() {
        let mut store = HistoryStore::new_in_memory();
        let empty_bytes = store.storage_bytes();
        assert!(empty_bytes > 0);
        assert!(store.record_live(1_000, "cpu.total", "percent", 12.5));
        assert!(store.storage_bytes() > empty_bytes);
        assert_eq!(format_storage_size(512), "512 B");
        assert_eq!(format_storage_size(1536), "1.5 KB");
        assert_eq!(format_storage_size(64 * 1024 * 1024), "64.0 MB");
    }
}
