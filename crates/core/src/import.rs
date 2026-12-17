//! Reads the settings of the program this one replaces and says what they would mean here.

use crate::operations::{MemoryOperation, MemoryOperationCatalog};

/// The settings of the program this one replaces, as values.
pub trait LegacySettingsSource {
    /// Whether the other program's settings exist on this PC at all.
    fn exists(&self) -> bool;

    /// Reads one value, named exactly as the other program writes it.
    fn try_get_value(&self, name: &str) -> Option<LegacyValue>;
}

/// One stored legacy value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyValue {
    Int(i64),
    Text(String),
    Bool(bool),
}

/// What importing the other program's settings would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyImportPreview {
    pub operations: Vec<MemoryOperation>,
    pub run_at_logon: bool,
    pub not_carried_over: Vec<String>,
}

impl LegacyImportPreview {
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }
}

/// The value the other program keeps its operation selection in.
pub const MEMORY_AREAS_VALUE_NAME: &str = "MemoryAreas";

/// The value the other program keeps its start-with-Windows choice in.
pub const RUN_ON_STARTUP_VALUE_NAME: &str = "RunOnStartup";

const SETTINGS_WITHOUT_EQUIVALENT: [&str; 8] = [
    "the optimize hotkey",
    "the tray icon colours and thresholds",
    "the window position and font size",
    "the automatic optimization interval",
    "the process exclusion list",
    "the language",
    "the update check",
    "the compact mode and always-on-top settings",
];

fn flag_operation(flag: i32) -> Option<MemoryOperation> {
    match flag {
        1 => Some(MemoryOperation::CombinedPageList),
        2 => Some(MemoryOperation::ModifiedFileCache),
        4 => Some(MemoryOperation::ModifiedPageList),
        8 => Some(MemoryOperation::RegistryCache),
        16 => Some(MemoryOperation::StandbyList),
        32 => Some(MemoryOperation::LowPriorityStandbyList),
        64 => Some(MemoryOperation::SystemFileCache),
        128 => Some(MemoryOperation::WorkingSets),
        _ => None,
    }
}

fn flag_value(name: &str) -> Option<i32> {
    match name.to_ascii_lowercase().as_str() {
        "combinedpagelist" => Some(1),
        "modifiedfilecache" => Some(2),
        "modifiedpagelist" => Some(4),
        "registrycache" => Some(8),
        "standbylist" => Some(16),
        "standbylistlowpriority" => Some(32),
        "systemfilecache" => Some(64),
        "workingset" => Some(128),
        _ => None,
    }
}

/// Reads the other program's settings. Returns `None` when there is nothing to import.
pub fn try_read(source: &dyn LegacySettingsSource) -> Option<LegacyImportPreview> {
    if !source.exists() {
        return None;
    }

    let areas = read_areas(source)?;

    let mut operations: Vec<MemoryOperation> = Vec::new();
    for flag in [1, 2, 4, 8, 16, 32, 64, 128] {
        if areas & flag != 0 {
            if let Some(operation) = flag_operation(flag) {
                operations.push(operation);
            }
        }
    }

    if operations.contains(&MemoryOperation::StandbyList) {
        operations.retain(|operation| *operation != MemoryOperation::LowPriorityStandbyList);
    }

    if operations.is_empty() {
        return None;
    }

    let run_at_logon = read_int32(source, RUN_ON_STARTUP_VALUE_NAME)
        .map(|value| value != 0)
        .unwrap_or(false);

    Some(LegacyImportPreview {
        operations: MemoryOperationCatalog::in_execution_order(&operations),
        run_at_logon,
        not_carried_over: SETTINGS_WITHOUT_EQUIVALENT
            .iter()
            .map(|item| (*item).to_string())
            .collect(),
    })
}

fn read_areas(source: &dyn LegacySettingsSource) -> Option<i32> {
    let raw = source.try_get_value(MEMORY_AREAS_VALUE_NAME)?;

    if let Some(value) = convert_to_i32(&raw) {
        return Some(value);
    }

    let text = match raw {
        LegacyValue::Text(text) => text,
        _ => return None,
    };

    let mut areas = 0i32;
    let mut any = false;
    for name in text
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        any = true;
        if let Some(flag) = flag_value(name) {
            areas |= flag;
        }
    }

    if any {
        Some(areas)
    } else {
        None
    }
}

fn read_int32(source: &dyn LegacySettingsSource, name: &str) -> Option<i32> {
    let raw = source.try_get_value(name)?;
    convert_to_i32(&raw)
}

fn convert_to_i32(raw: &LegacyValue) -> Option<i32> {
    match raw {
        LegacyValue::Int(number) => i32::try_from(*number).ok(),
        LegacyValue::Bool(flag) => Some(if *flag { 1 } else { 0 }),
        LegacyValue::Text(text) => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("true") {
                Some(1)
            } else if trimmed.eq_ignore_ascii_case("false") {
                Some(0)
            } else {
                trimmed.parse::<i32>().ok()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeSource {
        exists: bool,
        values: HashMap<String, LegacyValue>,
    }

    impl FakeSource {
        fn new(exists: bool, values: &[(&str, LegacyValue)]) -> Self {
            Self {
                exists,
                values: values
                    .iter()
                    .map(|(name, value)| ((*name).to_string(), value.clone()))
                    .collect(),
            }
        }
    }

    impl LegacySettingsSource for FakeSource {
        fn exists(&self) -> bool {
            self.exists
        }

        fn try_get_value(&self, name: &str) -> Option<LegacyValue> {
            self.values.get(name).cloned()
        }
    }

    #[test]
    fn nothing_is_offered_when_the_other_program_was_never_installed() {
        let source = FakeSource::new(false, &[]);
        assert!(try_read(&source).is_none());
    }

    #[test]
    fn nothing_is_offered_when_the_other_program_has_no_selection() {
        let source = FakeSource::new(true, &[(MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(0))]);
        assert!(try_read(&source).is_none());
    }

    #[test]
    fn every_flag_maps_to_the_operation_it_names() {
        let source = FakeSource::new(
            true,
            &[(
                MEMORY_AREAS_VALUE_NAME,
                LegacyValue::Int(1 | 2 | 4 | 8 | 16 | 64 | 128),
            )],
        );
        let preview = try_read(&source).unwrap();
        assert_eq!(
            preview.operations,
            vec![
                MemoryOperation::StandbyList,
                MemoryOperation::WorkingSets,
                MemoryOperation::ModifiedPageList,
                MemoryOperation::CombinedPageList,
                MemoryOperation::RegistryCache,
                MemoryOperation::ModifiedFileCache,
                MemoryOperation::SystemFileCache,
            ]
        );
    }

    #[test]
    fn the_low_priority_flag_is_dropped_when_the_full_standby_list_is_also_selected() {
        let source = FakeSource::new(
            true,
            &[(MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(16 | 32))],
        );
        assert_eq!(
            try_read(&source).unwrap().operations,
            vec![MemoryOperation::StandbyList]
        );
    }

    #[test]
    fn the_low_priority_flag_alone_is_kept() {
        let source = FakeSource::new(true, &[(MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(32))]);
        assert_eq!(
            try_read(&source).unwrap().operations,
            vec![MemoryOperation::LowPriorityStandbyList]
        );
    }

    #[test]
    fn an_unknown_flag_is_ignored_rather_than_failing_the_import() {
        let source = FakeSource::new(
            true,
            &[(MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(32 | 4096))],
        );
        assert_eq!(
            try_read(&source).unwrap().operations,
            vec![MemoryOperation::LowPriorityStandbyList]
        );
    }

    #[test]
    fn starting_with_windows_is_carried_over() {
        let source = FakeSource::new(
            true,
            &[
                (MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(32)),
                (RUN_ON_STARTUP_VALUE_NAME, LegacyValue::Int(1)),
            ],
        );
        assert!(try_read(&source).unwrap().run_at_logon);
    }

    #[test]
    fn a_value_stored_as_text_is_still_read() {
        let source = FakeSource::new(
            true,
            &[
                (MEMORY_AREAS_VALUE_NAME, LegacyValue::Text("32".to_string())),
                (
                    RUN_ON_STARTUP_VALUE_NAME,
                    LegacyValue::Text("1".to_string()),
                ),
            ],
        );
        let preview = try_read(&source).unwrap();
        assert_eq!(
            preview.operations,
            vec![MemoryOperation::LowPriorityStandbyList]
        );
        assert!(preview.run_at_logon);
    }

    #[test]
    fn a_selection_stored_as_flag_names_is_still_read() {
        let source = FakeSource::new(
            true,
            &[(
                MEMORY_AREAS_VALUE_NAME,
                LegacyValue::Text("StandbyList, RegistryCache".to_string()),
            )],
        );
        assert_eq!(
            try_read(&source).unwrap().operations,
            vec![MemoryOperation::StandbyList, MemoryOperation::RegistryCache]
        );
    }

    #[test]
    fn a_switch_stored_as_a_truth_word_is_still_read() {
        let source = FakeSource::new(
            true,
            &[
                (MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(32)),
                (
                    RUN_ON_STARTUP_VALUE_NAME,
                    LegacyValue::Text("True".to_string()),
                ),
            ],
        );
        assert!(try_read(&source).unwrap().run_at_logon);
    }

    #[test]
    fn the_settings_that_have_no_equivalent_here_are_named() {
        let source = FakeSource::new(true, &[(MEMORY_AREAS_VALUE_NAME, LegacyValue::Int(32))]);
        let preview = try_read(&source).unwrap();
        assert!(!preview.not_carried_over.is_empty());
        assert!(preview
            .not_carried_over
            .iter()
            .any(|item| item.contains("exclusion list")));
    }
}
