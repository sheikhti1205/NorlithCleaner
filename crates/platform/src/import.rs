//! Reads the settings of the program this one replaces from the registry, where that
//! program keeps them.
//!
//! The key is under HKEY_LOCAL_MACHINE and is read-only here, which needs no elevation.
//! Nothing in the other program's key is changed, deleted or written to.

use norlith_core::import::{LegacySettingsSource, LegacyValue};
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
    REG_EXPAND_SZ, REG_QWORD, REG_SZ, REG_VALUE_TYPE,
};

use crate::memory::wide;

/// The key Windows Memory Cleaner writes its settings to.
pub const SETTINGS_KEY_PATH: &str = "SOFTWARE\\WinMemoryCleaner";

/// Reads the settings of Windows Memory Cleaner from the registry.
pub struct RegistryLegacySettingsSource {
    key_path: String,
}

impl RegistryLegacySettingsSource {
    /// Reads from the other program's usual key.
    pub fn new() -> Self {
        Self {
            key_path: SETTINGS_KEY_PATH.to_string(),
        }
    }

    /// Reads from a named key, for a test or a copy.
    pub fn with_key_path(key_path: impl Into<String>) -> Self {
        Self {
            key_path: key_path.into(),
        }
    }

    /// The key path under HKEY_LOCAL_MACHINE.
    pub fn key_path(&self) -> &str {
        &self.key_path
    }

    fn open(&self) -> Option<HKEY> {
        let path = wide(&self.key_path);
        let mut key = HKEY::default();

        let error = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR::from_raw(path.as_ptr()),
                None,
                KEY_READ,
                &mut key,
            )
        };

        if error == ERROR_SUCCESS {
            Some(key)
        } else {
            None
        }
    }
}

impl Default for RegistryLegacySettingsSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LegacySettingsSource for RegistryLegacySettingsSource {
    fn exists(&self) -> bool {
        match self.open() {
            Some(key) => {
                let _ = unsafe { RegCloseKey(key) };
                true
            }
            None => false,
        }
    }

    fn try_get_value(&self, name: &str) -> Option<LegacyValue> {
        if name.trim().is_empty() {
            return None;
        }

        let key = self.open()?;

        let result = read_value(key, name);

        let _ = unsafe { RegCloseKey(key) };
        result
    }
}

fn read_value(key: HKEY, name: &str) -> Option<LegacyValue> {
    let name_wide = wide(name);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size: u32 = 0;

    let error = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR::from_raw(name_wide.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };

    if error != ERROR_SUCCESS {
        return None;
    }

    let mut data = vec![0u8; size as usize];

    let error = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR::from_raw(name_wide.as_ptr()),
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };

    if error != ERROR_SUCCESS {
        return None;
    }

    data.truncate(size as usize);

    if value_type == REG_DWORD {
        if data.len() < 4 {
            return None;
        }
        let value = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        return Some(LegacyValue::Int(value as i64));
    }

    if value_type == REG_QWORD {
        if data.len() < 8 {
            return None;
        }
        let value = u64::from_le_bytes([
            data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
        ]);
        return Some(LegacyValue::Int(value as i64));
    }

    if value_type == REG_SZ || value_type == REG_EXPAND_SZ {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let length = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..length]);
        return Some(LegacyValue::Text(text));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_key_is_not_reported_as_existing() {
        let source = RegistryLegacySettingsSource::with_key_path(
            "SOFTWARE\\NorlithCleanerTests\\DefinitelyDoesNotExist",
        );
        assert!(!source.exists());
        assert!(source.try_get_value("MemoryAreas").is_none());
    }

    #[test]
    fn the_default_source_reads_the_other_programs_key() {
        let source = RegistryLegacySettingsSource::new();
        assert_eq!(source.key_path(), "SOFTWARE\\WinMemoryCleaner");
    }

    #[test]
    fn an_empty_value_name_is_not_read() {
        let source = RegistryLegacySettingsSource::with_key_path(
            "SOFTWARE\\NorlithCleanerTests\\DefinitelyDoesNotExist",
        );
        assert!(source.try_get_value("   ").is_none());
    }
}
