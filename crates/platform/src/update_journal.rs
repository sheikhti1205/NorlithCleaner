//! Durable local storage for the update transaction journal.
//!
//! One fixed journal file lives in a protected update folder. Writes go to a
//! sibling temporary file, flush to disk, reopen byte-for-byte, and replace the
//! destination with `MoveFileExW` so an interrupted write never leaves a half
//! journal behind.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use norlith_core::update_journal::{parse_update_journal, UpdateJournal, MAX_JOURNAL_BYTES};
use windows::core::PCWSTR;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

/// Fixed journal file name inside the update folder.
pub const JOURNAL_FILE_NAME: &str = "update-journal.json";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn unique_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;
    format!("{nanos:016x}{pid:08x}{count:08x}")
}

/// Path of the journal file under an update folder.
pub fn journal_path(update_root: &Path) -> PathBuf {
    update_root.join(JOURNAL_FILE_NAME)
}

/// Writes and verifies the journal atomically, creating the update folder when
/// needed.
pub fn write_journal(update_root: &Path, journal: &UpdateJournal) -> Result<PathBuf, String> {
    if update_root.as_os_str().is_empty() {
        return Err("An update journal folder is required.".to_string());
    }
    let text = journal.to_json_string();
    if text.trim().is_empty() || text.len() > MAX_JOURNAL_BYTES {
        return Err("The update journal is too large or empty to store.".to_string());
    }
    fs::create_dir_all(update_root)
        .map_err(|error| format!("The update journal folder could not be created: {error}"))?;
    let destination = journal_path(update_root);
    if destination.exists() {
        let existing = fs::read(&destination)
            .map_err(|error| format!("The existing update journal could not be read: {error}"))?;
        if parse_update_journal(&existing).is_err() {
            return Err(
                "The existing update journal is damaged and will not be overwritten.".to_string(),
            );
        }
    }
    let temporary = update_root.join(format!(".update-journal-{}.tmp", unique_token()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("The update journal could not be written: {error}"));
    }
    let stored = match fs::read(&temporary) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(format!("The update journal could not be verified: {error}"));
        }
    };
    if stored != text.as_bytes() {
        let _ = fs::remove_file(&temporary);
        return Err("The update journal did not match the bytes written.".to_string());
    }
    let temporary_wide = wide(&temporary.to_string_lossy());
    let destination_wide = wide(&destination.to_string_lossy());
    let moved = unsafe {
        MoveFileExW(
            PCWSTR::from_raw(temporary_wide.as_ptr()),
            PCWSTR::from_raw(destination_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved.is_err() {
        let error = unsafe { GetLastError().0 };
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "Windows could not replace the update journal at {}: {}",
            destination.display(),
            std::io::Error::from_raw_os_error(error as i32)
        ));
    }
    Ok(destination)
}

/// Reads and validates the stored journal, returning `None` when absent.
/// A damaged journal is an error and is left untouched for manual recovery.
pub fn read_journal(update_root: &Path) -> Result<Option<UpdateJournal>, String> {
    let path = journal_path(update_root);
    match fs::read(&path) {
        Ok(bytes) => {
            if bytes.len() > MAX_JOURNAL_BYTES {
                return Err("The update journal is too large.".to_string());
            }
            parse_update_journal(&bytes).map(Some)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("The update journal could not be read: {error}")),
    }
}

/// Removes the journal after recovery or a committed update; missing is fine.
pub fn remove_journal(update_root: &Path) -> Result<(), String> {
    let path = journal_path(update_root);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("The update journal could not be removed: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::update::ReleaseVersion;
    use norlith_core::update_journal::{JournalFileHashes, JournalPhase};

    fn hash(character: char) -> String {
        character.to_string().repeat(64)
    }

    fn sample() -> UpdateJournal {
        UpdateJournal::prepared(
            ReleaseVersion::parse("1.0.0").unwrap(),
            ReleaseVersion::parse("1.1.0").unwrap(),
            JournalFileHashes::new(&hash('a'), &hash('b'), &hash('c')).unwrap(),
            JournalFileHashes::new(&hash('d'), &hash('e'), &hash('f')).unwrap(),
            &hash('1'),
            7,
        )
        .unwrap()
    }

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("norlith-update-journal-{label}-{}", unique_token()))
    }

    #[test]
    fn journal_writes_verifies_replaces_and_removes_atomically() {
        let root = temp_root("roundtrip");
        assert_eq!(read_journal(&root).unwrap(), None);
        let mut journal = sample();
        let path = write_journal(&root, &journal).unwrap();
        assert_eq!(path, journal_path(&root));
        assert_eq!(read_journal(&root).unwrap(), Some(journal.clone()));
        assert!(fs::read_dir(&root).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));

        journal.set_phase(JournalPhase::Swapped).unwrap();
        journal.commit(8).unwrap();
        write_journal(&root, &journal).unwrap();
        let stored = read_journal(&root).unwrap().unwrap();
        assert_eq!(stored, journal);
        assert_eq!(stored.phase, JournalPhase::Committed);
        assert_eq!(stored.profile_generation_after, Some(8));

        remove_journal(&root).unwrap();
        assert_eq!(read_journal(&root).unwrap(), None);
        remove_journal(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn damaged_journal_is_reported_and_left_unchanged() {
        let root = temp_root("damaged");
        fs::create_dir_all(&root).unwrap();
        let path = journal_path(&root);
        let original = b"{ not a journal".to_vec();
        fs::write(&path, &original).unwrap();
        let error = read_journal(&root).unwrap_err();
        assert!(error.contains("JSON"));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(write_journal(&root, &sample())
            .unwrap_err()
            .contains("damaged"));
        assert_eq!(fs::read(&path).unwrap(), original);
        remove_journal(&root).unwrap();
        assert!(write_journal(&root, &sample()).is_ok());
        let _ = fs::remove_dir_all(&root);
    }
}
