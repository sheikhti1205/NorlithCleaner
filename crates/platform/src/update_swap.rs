//! Protected program-file swap, private trial readiness commit and crash
//! recovery driven by the durable update journal.

use std::fs;
use std::path::{Path, PathBuf};

use norlith_core::update::{ReleaseVersion, EXPECTED_ARCHIVE_FILES};
use norlith_core::update_journal::{
    parse_readiness_signal, validate_readiness_signal, JournalFileHashes, JournalPhase,
    ReadinessSignal, UpdateJournal,
};

use crate::update_journal::{read_journal, remove_journal, write_journal};
use crate::update_staging::{
    atomic_staged_write, ensure_protected_path, hash_file, staging_folder,
};

/// Result of handling any pending update journal at startup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    NoJournal,
    RemovedStaging,
    RestoredOld {
        blocked_version: ReleaseVersion,
    },
    FinishedCommitted,
    CleanedTemporary,
    Manual {
        reason: String,
        backup: Option<PathBuf>,
    },
}

/// Fixed protected backup folder for one update transaction.
pub fn backup_folder(update_root: &Path, journal: &UpdateJournal) -> PathBuf {
    update_root.join("backup").join(format!(
        "v{}-to-v{}",
        journal.from_version, journal.to_version
    ))
}

/// Fixed private trial readiness signal path.
pub fn readiness_path(update_root: &Path) -> PathBuf {
    update_root.join("readiness.json")
}

/// Fixed list of versions rolled back and suppressed from repeat offers.
pub fn failed_versions_path(update_root: &Path) -> PathBuf {
    update_root.join("failed-update-versions.txt")
}

fn hash_for<'a>(hashes: &'a JournalFileHashes, name: &str) -> &'a str {
    match name {
        "NorlithCleaner.exe" => &hashes.exe_sha256,
        "LICENSE" => &hashes.license_sha256,
        "NOTICE" => &hashes.notice_sha256,
        _ => "",
    }
}

fn verify_directory_files(
    directory: &Path,
    hashes: &JournalFileHashes,
    label: &str,
) -> Result<(), String> {
    ensure_protected_path(directory)?;
    for name in EXPECTED_ARCHIVE_FILES {
        let path = directory.join(name);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("The {label} file '{name}' is missing: {error}"))?;
        if !metadata.file_type().is_file() {
            return Err(format!("The {label} file '{name}' is not a regular file."));
        }
        let actual = hash_file(&path)?;
        let expected = hash_for(hashes, name);
        if expected.len() != 64 || !actual.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "The {label} file '{name}' no longer matches the update journal."
            ));
        }
    }
    Ok(())
}

fn read_and_verify_file(path: &Path, expected: &str, label: &str) -> Result<Vec<u8>, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("The {label} file could not be read: {error}"))?;
    let digest = norlith_core::sha256::sha256_hex(&bytes);
    if expected.len() != 64 || !digest.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "The {label} file does not match the update journal."
        ));
    }
    Ok(bytes)
}

/// Verifies staged and installed files, keeps a protected backup of the old
/// files, records `Swapped` durably, then replaces the installed files and
/// verifies the new hashes. The caller must recover on error.
pub fn swap_installed_files(
    update_root: &Path,
    install_dir: &Path,
    journal: UpdateJournal,
) -> Result<UpdateJournal, String> {
    if journal.phase != JournalPhase::Prepared {
        return Err("Only a prepared update journal can swap program files.".to_string());
    }
    ensure_protected_path(update_root)?;
    ensure_protected_path(install_dir)?;
    let staging = staging_folder(update_root, journal.to_version);
    verify_directory_files(&staging, &journal.new, "staged")?;
    verify_directory_files(install_dir, &journal.old, "installed")?;

    let backup = backup_folder(update_root, &journal);
    if backup.exists() {
        ensure_protected_path(&backup)?;
        fs::remove_dir_all(&backup)
            .map_err(|error| format!("The old update backup could not be cleared: {error}"))?;
    }
    fs::create_dir_all(&backup)
        .map_err(|error| format!("The update backup folder could not be created: {error}"))?;
    for name in EXPECTED_ARCHIVE_FILES {
        let installed = install_dir.join(name);
        let bytes = read_and_verify_file(&installed, hash_for(&journal.old, name), "installed")?;
        atomic_staged_write(&backup.join(name), &bytes)?;
    }
    verify_directory_files(&backup, &journal.old, "backup")?;

    let mut swapped = journal;
    swapped.set_phase(JournalPhase::Swapped)?;
    write_journal(update_root, &swapped)?;
    for name in EXPECTED_ARCHIVE_FILES {
        let staged =
            read_and_verify_file(&staging.join(name), hash_for(&swapped.new, name), "staged")?;
        atomic_staged_write(&install_dir.join(name), &staged)?;
    }
    verify_directory_files(install_dir, &swapped.new, "updated install")?;
    Ok(swapped)
}

/// Verifies a prepared journal's staging and installed hashes for the exit
/// helper before it accepts the waiting job.
pub fn verify_prepared_update(
    update_root: &Path,
    install_dir: &Path,
) -> Result<UpdateJournal, String> {
    let Some(journal) = read_journal(update_root)? else {
        return Err("No prepared update journal was found.".to_string());
    };
    if journal.phase != JournalPhase::Prepared {
        return Err("The pending update journal is not prepared.".to_string());
    }
    ensure_protected_path(update_root)?;
    ensure_protected_path(install_dir)?;
    verify_directory_files(
        &staging_folder(update_root, journal.to_version),
        &journal.new,
        "staged",
    )?;
    verify_directory_files(install_dir, &journal.old, "installed")?;
    Ok(journal)
}

/// Verifies a swapped journal and the installed new files during trial
/// readiness before the helper records the commit decision.
pub fn verify_swapped_update(
    update_root: &Path,
    install_dir: &Path,
) -> Result<UpdateJournal, String> {
    let Some(journal) = read_journal(update_root)? else {
        return Err("No swapped update journal was found.".to_string());
    };
    if journal.phase != JournalPhase::Swapped {
        return Err("The pending update journal is not swapped.".to_string());
    }
    ensure_protected_path(update_root)?;
    ensure_protected_path(install_dir)?;
    verify_directory_files(install_dir, &journal.new, "updated install")?;
    Ok(journal)
}

/// Writes the private trial readiness signal after the swapped install files
/// still verify against the journal.
pub fn write_readiness_signal(
    update_root: &Path,
    install_dir: &Path,
    journal: &UpdateJournal,
    profile_generation_after: u64,
    now_unix_ms: u64,
) -> Result<ReadinessSignal, String> {
    if journal.phase != JournalPhase::Swapped {
        return Err("Trial readiness requires a swapped update journal.".to_string());
    }
    ensure_protected_path(update_root)?;
    verify_directory_files(install_dir, &journal.new, "updated install")?;
    let signal = ReadinessSignal::new(
        journal.to_version,
        &journal.new.exe_sha256,
        profile_generation_after,
        now_unix_ms,
    )?;
    validate_readiness_signal(&signal, journal, now_unix_ms)?;
    atomic_staged_write(
        &readiness_path(update_root),
        signal.to_json_string().as_bytes(),
    )?;
    Ok(signal)
}

/// Validates a fresh private readiness signal and durably records the commit
/// decision before normal writes may begin.
pub fn commit_swapped_update(
    update_root: &Path,
    install_dir: &Path,
    journal: UpdateJournal,
    now_unix_ms: u64,
) -> Result<UpdateJournal, String> {
    if journal.phase != JournalPhase::Swapped {
        return Err("Only a swapped update journal can be committed.".to_string());
    }
    ensure_protected_path(update_root)?;
    verify_directory_files(install_dir, &journal.new, "updated install")?;
    let signal_bytes = fs::read(readiness_path(update_root))
        .map_err(|error| format!("The trial readiness signal could not be read: {error}"))?;
    let signal = parse_readiness_signal(&signal_bytes)?;
    validate_readiness_signal(&signal, &journal, now_unix_ms)?;
    let mut committed = journal;
    committed.commit(signal.profile_generation_after)?;
    write_journal(update_root, &committed)?;
    Ok(committed)
}

/// Adds a rolled-back version to the suppressed repeat-offer list.
pub fn block_update_version(update_root: &Path, version: ReleaseVersion) -> Result<(), String> {
    record_failed_version(update_root, version)
}

fn record_failed_version(update_root: &Path, version: ReleaseVersion) -> Result<(), String> {
    fs::create_dir_all(update_root)
        .map_err(|error| format!("The update folder could not be created: {error}"))?;
    let path = failed_versions_path(update_root);
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(format!(
                "The blocked update list could not be read: {error}"
            ))
        }
    };
    let target = version.to_string();
    if existing.lines().any(|line| line.trim() == target) {
        return Ok(());
    }
    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&target);
    updated.push('\n');
    atomic_staged_write(&path, updated.as_bytes())
}

/// Reads the list of rolled-back versions that must not be offered again.
pub fn failed_update_versions(update_root: &Path) -> Result<Vec<ReleaseVersion>, String> {
    let path = failed_versions_path(update_root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "The blocked update list could not be read: {error}"
            ))
        }
    };
    let mut versions = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let version = ReleaseVersion::parse(line)
            .map_err(|_| format!("The blocked update list contains invalid version '{line}'."))?;
        if !versions.contains(&version) {
            versions.push(version);
        }
    }
    Ok(versions)
}

/// Whether a failed update version is blocked from repeat offers.
pub fn is_update_blocked(update_root: &Path, version: ReleaseVersion) -> Result<bool, String> {
    Ok(failed_update_versions(update_root)?.contains(&version))
}

fn cleanup_after(update_root: &Path, journal: &UpdateJournal) -> Result<(), String> {
    let staging = staging_folder(update_root, journal.to_version);
    ensure_protected_path(&staging)?;
    if staging.exists() {
        fs::remove_dir_all(&staging)
            .map_err(|error| format!("The update staging folder could not be removed: {error}"))?;
    }
    let readiness = readiness_path(update_root);
    match fs::remove_file(&readiness) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "The trial readiness signal could not be removed: {error}"
            ))
        }
    }
    remove_journal(update_root)
}

fn restore_old_from_backup(
    update_root: &Path,
    install_dir: &Path,
    journal: &UpdateJournal,
) -> Result<(), String> {
    ensure_protected_path(install_dir)?;
    let backup = backup_folder(update_root, journal);
    verify_directory_files(&backup, &journal.old, "backup")?;
    for name in EXPECTED_ARCHIVE_FILES {
        let bytes =
            read_and_verify_file(&backup.join(name), hash_for(&journal.old, name), "backup")?;
        atomic_staged_write(&install_dir.join(name), &bytes)?;
    }
    verify_directory_files(install_dir, &journal.old, "restored install")
}

/// Recovers any pending update transaction before normal startup opens stores
/// or schedules. A missing journal is a clean start.
pub fn recover_update(update_root: &Path, install_dir: &Path) -> Result<RecoveryOutcome, String> {
    let Some(journal) = read_journal(update_root)? else {
        return Ok(RecoveryOutcome::NoJournal);
    };
    ensure_protected_path(update_root)?;
    match journal.phase {
        JournalPhase::Prepared => {
            cleanup_after(update_root, &journal)?;
            Ok(RecoveryOutcome::RemovedStaging)
        }
        JournalPhase::Swapped => {
            match restore_old_from_backup(update_root, install_dir, &journal) {
                Ok(()) => {
                    let mut rolled_back = journal.clone();
                    rolled_back.set_phase(JournalPhase::RolledBack)?;
                    write_journal(update_root, &rolled_back)?;
                    record_failed_version(update_root, journal.to_version)?;
                    cleanup_after(update_root, &rolled_back)?;
                    Ok(RecoveryOutcome::RestoredOld {
                        blocked_version: journal.to_version,
                    })
                }
                Err(reason) => {
                    let mut manual = journal.clone();
                    let _ = manual.set_phase(JournalPhase::NeedsManual);
                    let _ = write_journal(update_root, &manual);
                    Ok(RecoveryOutcome::Manual {
                        reason,
                        backup: Some(backup_folder(update_root, &journal)),
                    })
                }
            }
        }
        JournalPhase::Committed => {
            match verify_directory_files(install_dir, &journal.new, "updated install") {
                Ok(()) => {
                    cleanup_after(update_root, &journal)?;
                    Ok(RecoveryOutcome::FinishedCommitted)
                }
                Err(reason) => {
                    let mut manual = journal.clone();
                    let _ = manual.set_phase(JournalPhase::NeedsManual);
                    let _ = write_journal(update_root, &manual);
                    Ok(RecoveryOutcome::Manual {
                        reason: format!(
                            "The committed update did not verify: {reason}. The profile may already contain new writes; restore the previous program manually only after preserving them."
                        ),
                        backup: Some(backup_folder(update_root, &journal)),
                    })
                }
            }
        }
        JournalPhase::RolledBack => {
            cleanup_after(update_root, &journal)?;
            Ok(RecoveryOutcome::CleanedTemporary)
        }
        JournalPhase::NeedsManual => Ok(RecoveryOutcome::Manual {
            reason: "The update journal requires manual recovery.".to_string(),
            backup: Some(backup_folder(update_root, &journal)),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_staging::{hash_install_files, stage_verified_update};
    use norlith_core::update::{parse_update_manifest, UpdateManifest};

    fn hash(character: char) -> String {
        character.to_string().repeat(64)
    }

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut central = Vec::new();
        for (name, content) in entries {
            let local_offset = archive.len() as u32;
            let name = name.as_bytes();
            archive.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            archive.extend_from_slice(&20u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u32.to_le_bytes());
            archive.extend_from_slice(&(content.len() as u32).to_le_bytes());
            archive.extend_from_slice(&(content.len() as u32).to_le_bytes());
            archive.extend_from_slice(&(name.len() as u16).to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(name);
            archive.extend_from_slice(content);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let central_offset = archive.len() as u32;
        let central_size = central.len() as u32;
        archive.extend_from_slice(&central);
        archive.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&central_size.to_le_bytes());
        archive.extend_from_slice(&central_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    fn test_manifest(entries: &[(&str, &[u8])]) -> UpdateManifest {
        let files: Vec<String> = entries
            .iter()
            .map(|(name, content)| {
                format!(
                    r#"{{"name":"{name}","size":{},"sha256":"{}"}}"#,
                    content.len(),
                    norlith_core::sha256::sha256_hex(content)
                )
            })
            .collect();
        let text = format!(
            r#"{{"product":"norlith-cleaner","channel":"stable","version":"1.1.0","architecture":"x64","archive":{{"name":"NorlithCleaner-1.1.0-win-x64.zip","size":4096,"sha256":"{}"}},"files":[{}]}}"#,
            hash('a'),
            files.join(",")
        );
        parse_update_manifest(text.as_bytes()).unwrap()
    }

    fn unique_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "norlith-update-swap-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn prepared_update(label: &str) -> (PathBuf, PathBuf, UpdateManifest, UpdateJournal) {
        let root = unique_root(&format!("{label}-root"));
        let install = unique_root(&format!("{label}-install"));
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("NorlithCleaner.exe"), b"old-exe").unwrap();
        fs::write(install.join("LICENSE"), b"old-license").unwrap();
        fs::write(install.join("NOTICE"), b"old-notice").unwrap();
        let entries = [
            ("NorlithCleaner.exe", b"new-exe".as_slice()),
            ("LICENSE", b"new-license".as_slice()),
            ("NOTICE", b"new-notice".as_slice()),
        ];
        let manifest = test_manifest(&entries);
        let archive = stored_zip(&entries);
        let old = hash_install_files(&install).unwrap();
        let staged = stage_verified_update(
            &root,
            ReleaseVersion::parse("1.0.0").unwrap(),
            &manifest,
            &archive,
            old,
            7,
        )
        .unwrap();
        (root, install, manifest, staged.journal)
    }

    #[test]
    fn swap_readiness_commit_and_finish_flow() {
        let (root, install, manifest, journal) = prepared_update("happy");
        let swapped = swap_installed_files(&root, &install, journal).unwrap();
        assert_eq!(swapped.phase, JournalPhase::Swapped);
        assert_eq!(
            fs::read(install.join("NorlithCleaner.exe")).unwrap(),
            b"new-exe"
        );
        assert_eq!(fs::read(install.join("LICENSE")).unwrap(), b"new-license");
        let backup = backup_folder(&root, &swapped);
        assert_eq!(
            fs::read(backup.join("NorlithCleaner.exe")).unwrap(),
            b"old-exe"
        );

        let signal = write_readiness_signal(&root, &install, &swapped, 8, 1_000).unwrap();
        assert_eq!(signal.profile_generation_after, 8);
        assert_eq!(
            parse_readiness_signal(&fs::read(readiness_path(&root)).unwrap()).unwrap(),
            signal
        );
        let committed = commit_swapped_update(&root, &install, swapped, 1_100).unwrap();
        assert_eq!(committed.phase, JournalPhase::Committed);
        assert_eq!(committed.profile_generation_after, Some(8));
        assert_eq!(read_journal(&root).unwrap(), Some(committed));

        assert_eq!(
            recover_update(&root, &install).unwrap(),
            RecoveryOutcome::FinishedCommitted
        );
        assert_eq!(read_journal(&root).unwrap(), None);
        assert!(!staging_folder(&root, manifest.version).exists());
        assert!(!readiness_path(&root).exists());
        assert_eq!(
            fs::read(install.join("NorlithCleaner.exe")).unwrap(),
            b"new-exe"
        );
        assert!(!is_update_blocked(&root, manifest.version).unwrap());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn swapped_without_commit_rolls_back_and_blocks_repeat_version() {
        let (root, install, manifest, journal) = prepared_update("rollback");
        let swapped = swap_installed_files(&root, &install, journal).unwrap();
        assert_eq!(
            recover_update(&root, &install).unwrap(),
            RecoveryOutcome::RestoredOld {
                blocked_version: manifest.version
            }
        );
        assert_eq!(
            fs::read(install.join("NorlithCleaner.exe")).unwrap(),
            b"old-exe"
        );
        assert_eq!(fs::read(install.join("LICENSE")).unwrap(), b"old-license");
        assert_eq!(fs::read(install.join("NOTICE")).unwrap(), b"old-notice");
        assert_eq!(read_journal(&root).unwrap(), None);
        assert!(!staging_folder(&root, manifest.version).exists());
        assert!(!readiness_path(&root).exists());
        assert!(is_update_blocked(&root, manifest.version).unwrap());
        assert_eq!(
            failed_update_versions(&root).unwrap(),
            vec![ReleaseVersion::parse("1.1.0").unwrap()]
        );
        // A backup remains available for manual recovery of the old pair.
        assert_eq!(
            fs::read(backup_folder(&root, &swapped).join("NorlithCleaner.exe")).unwrap(),
            b"old-exe"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn stale_readiness_is_rejected_and_prepared_staging_is_cleaned() {
        let (root, install, _manifest, journal) = prepared_update("stale");
        let swapped = swap_installed_files(&root, &install, journal).unwrap();
        write_readiness_signal(&root, &install, &swapped, 8, 1_000).unwrap();
        assert!(
            commit_swapped_update(&root, &install, swapped, 1_000 + 60_001)
                .unwrap_err()
                .contains("expired")
        );
        assert_eq!(
            read_journal(&root).unwrap().unwrap().phase,
            JournalPhase::Swapped
        );
        assert!(matches!(
            recover_update(&root, &install).unwrap(),
            RecoveryOutcome::RestoredOld { .. }
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&install);

        let (root, install, manifest, _journal) = prepared_update("prepared");
        assert_eq!(
            recover_update(&root, &install).unwrap(),
            RecoveryOutcome::RemovedStaging
        );
        assert_eq!(
            fs::read(install.join("NorlithCleaner.exe")).unwrap(),
            b"old-exe"
        );
        assert!(!staging_folder(&root, manifest.version).exists());
        assert_eq!(read_journal(&root).unwrap(), None);
        assert_eq!(
            recover_update(&root, &install).unwrap(),
            RecoveryOutcome::NoJournal
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn missing_backup_stops_with_manual_recovery_and_keeps_journal() {
        let (root, install, _manifest, journal) = prepared_update("manual");
        let swapped = swap_installed_files(&root, &install, journal).unwrap();
        let backup = backup_folder(&root, &swapped);
        fs::remove_file(backup.join("NorlithCleaner.exe")).unwrap();
        match recover_update(&root, &install).unwrap() {
            RecoveryOutcome::Manual {
                reason,
                backup: Some(path),
            } => {
                assert!(reason.contains("backup"));
                assert_eq!(path, backup);
            }
            other => panic!("expected manual recovery, got {other:?}"),
        }
        assert_eq!(
            read_journal(&root).unwrap().unwrap().phase,
            JournalPhase::NeedsManual
        );
        assert_eq!(
            fs::read(install.join("NorlithCleaner.exe")).unwrap(),
            b"new-exe"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&install);
    }
}
