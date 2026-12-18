//! Settings remembered between launches, the JSON file that holds them, and the session
//! that applies changes one at a time.

use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::operations::{CleanupPresetCatalog, MemoryOperation, MemoryOperationCatalog};
use crate::rail::RailVariant;

/// Which colour scheme the window uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTheme {
    System,
    Light,
    Dark,
    Amoled,
}

impl AppTheme {
    pub fn name(self) -> &'static str {
        match self {
            AppTheme::System => "System",
            AppTheme::Light => "Light",
            AppTheme::Dark => "Dark",
            AppTheme::Amoled => "AMOLED",
        }
    }

    pub fn parse(value: &str) -> AppTheme {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("Light") {
            AppTheme::Light
        } else if trimmed.eq_ignore_ascii_case("Dark") {
            AppTheme::Dark
        } else if trimmed.eq_ignore_ascii_case("AMOLED") {
            AppTheme::Amoled
        } else {
            AppTheme::System
        }
    }
}

impl fmt::Display for AppTheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Which side of the screen the rail sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailEdge {
    Left,
    Right,
}

impl RailEdge {
    pub fn name(self) -> &'static str {
        match self {
            RailEdge::Left => "Left",
            RailEdge::Right => "Right",
        }
    }

    pub fn parse(value: &str) -> RailEdge {
        if value.trim().eq_ignore_ascii_case("Left") {
            RailEdge::Left
        } else {
            RailEdge::Right
        }
    }
}

impl fmt::Display for RailEdge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// The rail slab's width at its reviewed size, in DIPs.
pub const RAIL_WIDTH_DIP: u32 = 68;
/// The smallest rail size the slider offers, in DIPs.
pub const RAIL_SIZE_MIN_DIP: u32 = 34;
/// The largest rail size the slider offers, in DIPs.
pub const RAIL_SIZE_MAX_DIP: u32 = 68;
/// The rail size a fresh install uses, in DIPs (0.75 of the reviewed size).
pub const RAIL_SIZE_DEFAULT_DIP: u32 = 51;

/// What the program remembers between launches. A valid instance is always usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanerSettings {
    pub operations: Vec<MemoryOperation>,
    pub run_at_logon: bool,
    pub theme: AppTheme,
    pub close_to_tray: bool,
    pub rail_enabled: bool,
    pub rail_edge: RailEdge,
    pub rail_size_dip: u32,
    pub rail_variant: RailVariant,
}

impl CleanerSettings {
    pub fn default_settings() -> Self {
        Self {
            operations: MemoryOperationCatalog::default_selection(),
            run_at_logon: false,
            theme: AppTheme::System,
            close_to_tray: false,
            rail_enabled: true,
            rail_edge: RailEdge::Right,
            rail_size_dip: RAIL_SIZE_DEFAULT_DIP,
            rail_variant: RailVariant::Balloon,
        }
    }

    /// The single scale factor the rail is drawn through.
    pub fn rail_scale(&self) -> f32 {
        self.rail_size_dip
            .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP) as f32
            / RAIL_WIDTH_DIP as f32
    }
}

impl Default for CleanerSettings {
    fn default() -> Self {
        CleanerSettings::default_settings()
    }
}

/// The result of reading the settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsLoadResult {
    pub settings: CleanerSettings,
    pub warning: Option<String>,
}

/// Why a settings write could not be completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStoreError {
    pub message: String,
}

impl SettingsStoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for SettingsStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SettingsStoreError {}

/// Reads and writes the settings the program remembers.
pub trait SettingsStore: Send + Sync {
    /// Reads the settings, falling back to the defaults for any bad file.
    fn load(&self) -> SettingsLoadResult;

    /// Writes the settings so that they survive a crash part-way through.
    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError>;
}

/// A shared store can be handed to a session like an owned one.
impl<T: SettingsStore + ?Sized> SettingsStore for std::sync::Arc<T> {
    fn load(&self) -> SettingsLoadResult {
        (**self).load()
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        (**self).save(settings)
    }
}

/// Stores the settings as JSON in one file.
pub struct JsonSettingsStore {
    path: PathBuf,
}

impl JsonSettingsStore {
    /// The version written in the file, so a future format can be recognised.
    pub const CURRENT_VERSION: i64 = 1;

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn file_path(&self) -> &PathBuf {
        &self.path
    }

    fn fallback(warning: impl Into<String>) -> SettingsLoadResult {
        SettingsLoadResult {
            settings: CleanerSettings::default_settings(),
            warning: Some(warning.into()),
        }
    }
}

impl SettingsStore for JsonSettingsStore {
    fn load(&self) -> SettingsLoadResult {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return SettingsLoadResult {
                    settings: CleanerSettings::default_settings(),
                    warning: None,
                }
            }
            Err(error) => {
                return JsonSettingsStore::fallback(format!(
                    "The settings file could not be read: {error}"
                ))
            }
        };

        if text.trim().is_empty() {
            return SettingsLoadResult {
                settings: CleanerSettings::default_settings(),
                warning: None,
            };
        }

        let cleaned = strip_comments_and_trailing_commas(&text);
        let document: Value = match serde_json::from_str(&cleaned) {
            Ok(value) => value,
            Err(error) => {
                return JsonSettingsStore::fallback(format!(
                    "The settings file is not valid JSON: {error}"
                ))
            }
        };

        if document.is_null() {
            return JsonSettingsStore::fallback("The settings file was empty.");
        }

        if !document.is_object() {
            return JsonSettingsStore::fallback("The settings file was not a JSON object.");
        }

        let mut warnings: Vec<String> = Vec::new();

        let version = get_ci(&document, "version")
            .and_then(Value::as_i64)
            .unwrap_or(JsonSettingsStore::CURRENT_VERSION);

        if version > JsonSettingsStore::CURRENT_VERSION {
            warnings.push(format!(
                "The settings file was written by a newer version of the program (format {version})."
            ));
        }

        let mut operations: Vec<MemoryOperation> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();

        if let Some(Value::Array(items)) = get_ci(&document, "operations") {
            for item in items {
                let Some(name) = item.as_str() else {
                    continue;
                };
                if name.trim().is_empty() {
                    continue;
                }
                if let Some(operation) = MemoryOperation::parse(name) {
                    if !operations.contains(&operation) {
                        operations.push(operation);
                    }
                } else {
                    dropped.push(name.to_string());
                }
            }
        }

        if !dropped.is_empty() {
            warnings.push(format!(
                "These operations in the settings file are not recognised and were ignored: {}.",
                dropped.join(", ")
            ));
        }

        let selected = if operations.is_empty() {
            warnings.push("The default selection is in use.".to_string());
            MemoryOperationCatalog::default_selection()
        } else {
            MemoryOperationCatalog::in_execution_order(&operations)
        };

        let theme = get_ci(&document, "theme")
            .and_then(Value::as_str)
            .map(AppTheme::parse)
            .unwrap_or(AppTheme::System);

        let run_at_logon = get_ci(&document, "runAtLogon")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let close_to_tray = get_ci(&document, "closeToTray")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let rail_enabled = get_ci(&document, "railEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let rail_edge = get_ci(&document, "railEdge")
            .and_then(Value::as_str)
            .map(RailEdge::parse)
            .unwrap_or(RailEdge::Right);

        let rail_size_dip = get_ci(&document, "railSizeDip")
            .and_then(Value::as_u64)
            .map(|value| value as u32)
            .unwrap_or(RAIL_SIZE_DEFAULT_DIP)
            .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP);

        let rail_variant = get_ci(&document, "railVariant")
            .and_then(Value::as_str)
            .map(RailVariant::parse)
            .unwrap_or(RailVariant::Balloon);

        SettingsLoadResult {
            settings: CleanerSettings {
                operations: selected,
                run_at_logon,
                theme,
                close_to_tray,
                rail_enabled,
                rail_edge,
                rail_size_dip,
                rail_variant,
            },
            warning: if warnings.is_empty() {
                None
            } else {
                Some(warnings.join(" "))
            },
        }
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        let mut document = Map::new();
        document.insert(
            "version".to_string(),
            json!(JsonSettingsStore::CURRENT_VERSION),
        );
        document.insert(
            "operations".to_string(),
            Value::Array(
                settings
                    .operations
                    .iter()
                    .map(|operation| Value::String(operation.name().to_string()))
                    .collect(),
            ),
        );
        document.insert("runAtLogon".to_string(), json!(settings.run_at_logon));
        document.insert("theme".to_string(), json!(settings.theme.name()));
        document.insert("closeToTray".to_string(), json!(settings.close_to_tray));
        document.insert("railEnabled".to_string(), json!(settings.rail_enabled));
        document.insert("railEdge".to_string(), json!(settings.rail_edge.name()));
        document.insert(
            "railSizeDip".to_string(),
            json!(settings
                .rail_size_dip
                .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP)),
        );
        document.insert(
            "railVariant".to_string(),
            json!(settings.rail_variant.name()),
        );

        let json_text = serde_json::to_string_pretty(&Value::Object(document))
            .map_err(|error| SettingsStoreError::new(error.to_string()))?;

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|error| SettingsStoreError::new(error.to_string()))?;
            }
        }

        let temporary = self.path.with_file_name(format!(
            "{}.tmp",
            self.path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "settings.json".to_string())
        ));

        fs::write(&temporary, json_text).map_err(|error| {
            SettingsStoreError::new(format!("The settings file could not be written: {error}"))
        })?;

        fs::rename(&temporary, &self.path).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            SettingsStoreError::new(format!("The settings file could not be replaced: {error}"))
        })
    }
}

/// Finds a property name without regard to case, matching the original reader.
fn get_ci<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    let object = value.as_object()?;
    for (key, item) in object {
        if key.eq_ignore_ascii_case(name) {
            return Some(item);
        }
    }
    None
}

/// Removes `//` and `/* */` comments and trailing commas outside string literals so a
/// hand-edited settings file still reads.
fn strip_comments_and_trailing_commas(text: &str) -> String {
    let source: Vec<char> = text.chars().collect();
    let mut without_comments = String::with_capacity(text.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;

    while index < source.len() {
        let current = source[index];
        if in_string {
            without_comments.push(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if current == '"' {
            in_string = true;
            without_comments.push(current);
            index += 1;
            continue;
        }

        if current == '/' && index + 1 < source.len() && source[index + 1] == '/' {
            index += 2;
            while index < source.len() && source[index] != '\n' {
                index += 1;
            }
            continue;
        }

        if current == '/' && index + 1 < source.len() && source[index + 1] == '*' {
            index += 2;
            while index + 1 < source.len() && !(source[index] == '*' && source[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(source.len());
            continue;
        }

        without_comments.push(current);
        index += 1;
    }

    let cleaned: Vec<char> = without_comments.chars().collect();
    let mut result = String::with_capacity(cleaned.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;

    while index < cleaned.len() {
        let current = cleaned[index];

        if in_string {
            result.push(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if current == '"' {
            in_string = true;
            result.push(current);
            index += 1;
            continue;
        }

        if current == ',' {
            let mut look = index + 1;
            while look < cleaned.len() && cleaned[look].is_whitespace() {
                look += 1;
            }
            if look < cleaned.len() && (cleaned[look] == '}' || cleaned[look] == ']') {
                index += 1;
                continue;
            }
        }

        result.push(current);
        index += 1;
    }

    result
}

/// The settings in force, and the one place that writes them.
pub struct SettingsSession {
    store: Box<dyn SettingsStore>,
    state: Mutex<SessionState>,
    subscribers: Mutex<Vec<Box<dyn Fn(&CleanerSettings) + Send + Sync>>>,
}

struct SessionState {
    current: CleanerSettings,
    load_warning: Option<String>,
}

impl SettingsSession {
    pub fn new(store: Box<dyn SettingsStore>) -> Self {
        Self {
            store,
            state: Mutex::new(SessionState {
                current: CleanerSettings::default_settings(),
                load_warning: None,
            }),
            subscribers: Mutex::new(Vec::new()),
        }
    }

    /// The settings in force.
    pub fn current(&self) -> CleanerSettings {
        self.state.lock().unwrap().current.clone()
    }

    /// What was wrong with the stored settings, shown once at startup.
    pub fn load_warning(&self) -> Option<String> {
        self.state.lock().unwrap().load_warning.clone()
    }

    /// Reads the stored settings. Never fails for a bad file.
    pub fn load(&self) {
        let loaded = self.store.load();
        let mut state = self.state.lock().unwrap();
        state.current = loaded.settings;
        state.load_warning = loaded.warning;
    }

    /// Registers a handler run after a change has been written and applied.
    pub fn subscribe(&self, handler: impl Fn(&CleanerSettings) + Send + Sync + 'static) {
        self.subscribers.lock().unwrap().push(Box::new(handler));
    }

    /// Applies a change to the current settings and writes the result. A change that
    /// cannot be written is not applied.
    pub fn change(
        &self,
        change: impl FnOnce(&CleanerSettings) -> CleanerSettings,
    ) -> Result<(), SettingsStoreError> {
        let next = {
            let mut state = self.state.lock().unwrap();
            let next = change(&state.current);
            self.store.save(&next)?;
            state.current = next.clone();
            next
        };

        let subscribers = self.subscribers.lock().unwrap();
        for handler in subscribers.iter() {
            handler(&next);
        }

        Ok(())
    }
}

/// The current selection named as the preset it matches, if any.
pub fn current_preset(settings: &CleanerSettings) -> crate::operations::CleanupPreset {
    CleanupPresetCatalog::name_for(&settings.operations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "norlith-tests-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn file(&self) -> PathBuf {
            self.path.join("settings.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn a_missing_file_gives_the_defaults_without_a_warning() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(!result.settings.run_at_logon);
        assert!(result.warning.is_none());
    }

    #[test]
    fn settings_survive_a_save_and_a_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                operations: vec![
                    MemoryOperation::WorkingSets,
                    MemoryOperation::LowPriorityStandbyList,
                ],
                run_at_logon: true,
                theme: AppTheme::Dark,
                close_to_tray: true,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::WorkingSets
            ]
        );
        assert!(result.settings.run_at_logon);
        assert_eq!(result.settings.theme, AppTheme::Dark);
        assert!(result.settings.close_to_tray);
        assert!(result.warning.is_none());
    }

    #[test]
    fn operations_are_written_by_name() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                operations: vec![MemoryOperation::LowPriorityStandbyList],
                run_at_logon: false,
                theme: AppTheme::System,
                close_to_tray: false,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"LowPriorityStandbyList\""));
        assert!(!json.contains("\"0\""));
    }

    #[test]
    fn a_save_leaves_no_temporary_file_behind() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store.save(&CleanerSettings::default_settings()).unwrap();

        assert!(dir.file().exists());
        assert!(!dir.path.join("settings.json.tmp").exists());
    }

    #[test]
    fn a_broken_file_gives_the_defaults_and_a_warning() {
        let dir = TempDir::new();
        fs::write(dir.file(), "{ this is not json").unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.warning.is_some());
    }

    #[test]
    fn an_unknown_operation_is_ignored_and_the_rest_are_kept() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "version": 1, "operations": ["WorkingSets", "PurgeEverything", "SystemFileCache"], "runAtLogon": false }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            vec![
                MemoryOperation::WorkingSets,
                MemoryOperation::SystemFileCache
            ]
        );
        let warning = result.warning.unwrap();
        assert!(warning.contains("PurgeEverything"));
    }

    #[test]
    fn a_file_with_no_usable_operations_falls_back_to_the_default_selection() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "version": 1, "operations": [], "runAtLogon": true }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.settings.run_at_logon);
        assert!(result.warning.is_some());
    }

    #[test]
    fn app_theme_names_and_parsing_include_amoled() {
        assert_eq!(AppTheme::System.name(), "System");
        assert_eq!(AppTheme::Light.name(), "Light");
        assert_eq!(AppTheme::Dark.name(), "Dark");
        assert_eq!(AppTheme::Amoled.name(), "AMOLED");
        assert_eq!(AppTheme::parse("amoled"), AppTheme::Amoled);
        assert_eq!(AppTheme::parse(" AMOLED "), AppTheme::Amoled);
        assert_eq!(AppTheme::parse("dark"), AppTheme::Dark);
        assert_eq!(AppTheme::parse("Light"), AppTheme::Light);
        assert_eq!(AppTheme::parse("Midnight"), AppTheme::System);
        assert_eq!(AppTheme::Amoled.to_string(), "AMOLED");
    }

    #[test]
    fn amoled_survives_a_save_and_a_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                theme: AppTheme::Amoled,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"theme\": \"AMOLED\""));
        let result = store.load();
        assert_eq!(result.settings.theme, AppTheme::Amoled);
        assert!(result.warning.is_none());
    }

    #[test]
    fn an_unknown_theme_falls_back_to_following_the_system() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "theme": "Midnight" }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.theme, AppTheme::System);
    }

    #[test]
    fn a_hand_edited_file_may_carry_comments_and_trailing_commas() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            "{\n  // Which operations the button runs.\n  \"operations\": [\"StandbyList\",],\n  \"runAtLogon\": false,\n}\n",
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![MemoryOperation::StandbyList]
        );
        assert!(result.warning.is_none());
    }

    #[test]
    fn a_repeated_operation_is_stored_once() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList", "StandbyList"], "runAtLogon": false }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![MemoryOperation::StandbyList]
        );
    }

    #[test]
    fn an_empty_file_gives_the_defaults_without_a_warning() {
        let dir = TempDir::new();
        fs::write(dir.file(), "   ").unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.warning.is_none());
    }

    struct RecordingStore {
        saves: Mutex<Vec<CleanerSettings>>,
        save_failure: Option<String>,
        hold_first: AtomicUsize,
        first_started: Arc<(Mutex<bool>, std::sync::Condvar)>,
        release: Arc<(Mutex<bool>, std::sync::Condvar)>,
    }

    impl RecordingStore {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: None,
                hold_first: AtomicUsize::new(usize::MAX),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            })
        }

        fn failing(message: &str) -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: Some(message.to_string()),
                hold_first: AtomicUsize::new(usize::MAX),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(true), std::sync::Condvar::new())),
            })
        }

        fn holding_first() -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: None,
                hold_first: AtomicUsize::new(1),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            })
        }

        fn releases(&self) {
            let (lock, cv) = &*self.release;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
    }

    impl SettingsStore for RecordingStore {
        fn load(&self) -> SettingsLoadResult {
            SettingsLoadResult {
                settings: CleanerSettings::default_settings(),
                warning: None,
            }
        }

        fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
            if let Some(message) = &self.save_failure {
                return Err(SettingsStoreError::new(message.clone()));
            }

            if self.hold_first.fetch_sub(1, Ordering::SeqCst) == 1 {
                let (lock, cv) = &*self.first_started;
                *lock.lock().unwrap() = true;
                cv.notify_all();

                let (lock, cv) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = cv.wait(released).unwrap();
                }
            }

            self.saves.lock().unwrap().push(settings.clone());
            Ok(())
        }
    }

    #[test]
    fn two_changes_at_once_both_survive() {
        let store = RecordingStore::holding_first();
        let session = Arc::new(SettingsSession::new(Box::new(Arc::clone(&store))));

        let first = {
            let session = Arc::clone(&session);
            std::thread::spawn(move || {
                session.change(|settings| CleanerSettings {
                    theme: AppTheme::Dark,
                    ..settings.clone()
                })
            })
        };

        {
            let (lock, cv) = &*store.first_started;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        let second = {
            let session = Arc::clone(&session);
            std::thread::spawn(move || {
                session.change(|settings| CleanerSettings {
                    close_to_tray: true,
                    ..settings.clone()
                })
            })
        };

        store.releases();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();

        assert_eq!(session.current().theme, AppTheme::Dark);
        assert!(session.current().close_to_tray);
        let last = store.saves.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.theme, AppTheme::Dark);
        assert!(last.close_to_tray);
    }

    #[test]
    fn a_change_that_cannot_be_written_is_not_applied() {
        let store = RecordingStore::failing("The disk is full.");
        let session = SettingsSession::new(Box::new(store));
        let raised = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&raised);
        session.subscribe(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });

        let result = session.change(|settings| CleanerSettings {
            theme: AppTheme::Dark,
            ..settings.clone()
        });

        assert!(result.is_err());
        assert_eq!(session.current().theme, AppTheme::System);
        assert_eq!(raised.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_change_is_current_by_the_time_it_is_announced() {
        let store = RecordingStore::new();
        let session = Arc::new(SettingsSession::new(Box::new(store)));
        let observed = Arc::new(Mutex::new(AppTheme::System));
        {
            let session_ref = Arc::clone(&session);
            let observed_ref = Arc::clone(&observed);
            session.subscribe(move |_| {
                *observed_ref.lock().unwrap() = session_ref.current().theme;
            });
        }

        session
            .change(|settings| CleanerSettings {
                theme: AppTheme::Light,
                ..settings.clone()
            })
            .unwrap();

        assert_eq!(*observed.lock().unwrap(), AppTheme::Light);
    }

    #[test]
    fn the_selection_survives_a_change_that_only_touches_the_theme() {
        let store = RecordingStore::new();
        let session = SettingsSession::new(Box::new(store));

        session
            .change(|settings| CleanerSettings {
                operations: vec![MemoryOperation::WorkingSets],
                ..settings.clone()
            })
            .unwrap();
        session
            .change(|settings| CleanerSettings {
                theme: AppTheme::Dark,
                ..settings.clone()
            })
            .unwrap();

        assert_eq!(
            session.current().operations,
            vec![MemoryOperation::WorkingSets]
        );
        assert_eq!(session.current().theme, AppTheme::Dark);
    }

    #[test]
    fn the_rail_opens_at_the_product_default_and_keeps_its_size_and_edge() {
        let defaults = CleanerSettings::default_settings();
        assert!(defaults.rail_enabled);
        assert_eq!(defaults.rail_edge, RailEdge::Right);
        assert_eq!(defaults.rail_size_dip, RAIL_SIZE_DEFAULT_DIP);
        assert!((defaults.rail_scale() - 0.75).abs() < 0.0001);

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                rail_enabled: false,
                rail_edge: RailEdge::Left,
                rail_size_dip: 68,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let result = store.load();
        assert!(!result.settings.rail_enabled);
        assert_eq!(result.settings.rail_edge, RailEdge::Left);
        assert_eq!(result.settings.rail_size_dip, 68);
        assert!((result.settings.rail_scale() - 1.0).abs() < 0.0001);
    }

    #[test]
    fn the_rail_variant_defaults_to_balloon_and_survives_a_round_trip() {
        assert_eq!(
            CleanerSettings::default_settings().rail_variant,
            RailVariant::Balloon
        );
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                rail_variant: RailVariant::GlowOnly,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let result = store.load();
        assert_eq!(result.settings.rail_variant, RailVariant::GlowOnly);
    }

    #[test]
    fn an_unknown_rail_variant_falls_back_to_balloon() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railVariant": "Comet" }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_variant, RailVariant::Balloon);
    }

    #[test]
    fn a_rail_size_outside_the_slider_is_clamped() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railSizeDip": 900 }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_size_dip, RAIL_SIZE_MAX_DIP);
    }
}
