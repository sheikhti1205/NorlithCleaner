//! Crash-safe update transaction journal rules.
//!
//! The journal records the old and new program file hashes, the release
//! archive hash, profile generations and the transaction phase. On startup a
//! helper or the next launch reads it to decide whether to remove staging
//! files, restore the previous program, finish a committed swap or stop for
//! manual recovery.

use crate::update::{ReleaseVersion, UpdateManifest};

/// Longest journal document accepted from disk.
pub const MAX_JOURNAL_BYTES: usize = 32 * 1024;
/// Private trial readiness must arrive within this window after migration.
pub const READINESS_TIMEOUT_MS: u64 = 60_000;
/// Longest readiness signal document accepted from disk.
pub const MAX_READINESS_BYTES: usize = 4 * 1024;

/// Transaction stage recorded durably before the matching filesystem work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalPhase {
    /// Verified files are staged; the active program and profile are untouched.
    Prepared,
    /// The active executable/notices were replaced and the old copy is backed up.
    Swapped,
    /// The trial validated its stores; normal writes may begin under the new build.
    Committed,
    /// The previous executable and profile were restored after a pre-commit failure.
    RolledBack,
    /// Recovery cannot verify a complete matching pair and needs manual action.
    NeedsManual,
}

impl JournalPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            JournalPhase::Prepared => "prepared",
            JournalPhase::Swapped => "swapped",
            JournalPhase::Committed => "committed",
            JournalPhase::RolledBack => "rolled-back",
            JournalPhase::NeedsManual => "needs-manual",
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "prepared" => Ok(JournalPhase::Prepared),
            "swapped" => Ok(JournalPhase::Swapped),
            "committed" => Ok(JournalPhase::Committed),
            "rolled-back" => Ok(JournalPhase::RolledBack),
            "needs-manual" => Ok(JournalPhase::NeedsManual),
            other => Err(format!("Unknown update journal phase '{other}'.")),
        }
    }

    fn can_transition_to(self, next: Self) -> bool {
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (JournalPhase::Prepared, JournalPhase::Swapped)
                | (JournalPhase::Prepared, JournalPhase::RolledBack)
                | (JournalPhase::Prepared, JournalPhase::NeedsManual)
                | (JournalPhase::Swapped, JournalPhase::Committed)
                | (JournalPhase::Swapped, JournalPhase::RolledBack)
                | (JournalPhase::Swapped, JournalPhase::NeedsManual)
                | (JournalPhase::Committed, JournalPhase::NeedsManual)
                | (JournalPhase::RolledBack, JournalPhase::NeedsManual)
        )
    }
}

/// What startup recovery should do with the files named by a journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Delete staging and temporary files; keep the active old program and profile.
    RemoveStaging,
    /// Restore the verified old program/notices and keep the untouched old profile.
    RestoreOld,
    /// Finish committed cleanup and continue with the new program/profile.
    FinishCommit,
    /// Clean temporary files after an already completed rollback.
    CleanTemporary,
    /// Stop and show the protected backup location and manual instructions.
    StopManual,
}

impl RecoveryAction {
    pub fn description(self) -> &'static str {
        match self {
            RecoveryAction::RemoveStaging => {
                "Remove the staged update files and keep the current program and profile."
            }
            RecoveryAction::RestoreOld => {
                "Restore the verified previous program and notices from the protected backup and keep the previous profile."
            }
            RecoveryAction::FinishCommit => {
                "Finish the committed update and continue with the verified new program and profile."
            }
            RecoveryAction::CleanTemporary => {
                "Remove temporary update files left after the previous program was restored."
            }
            RecoveryAction::StopManual => {
                "Neither program copy could be verified. Stop and show the protected backup location and manual recovery steps."
            }
        }
    }
}

/// SHA-256 hashes of the three regular files carried by the release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalFileHashes {
    pub exe_sha256: String,
    pub license_sha256: String,
    pub notice_sha256: String,
}

impl JournalFileHashes {
    pub fn new(
        exe_sha256: &str,
        license_sha256: &str,
        notice_sha256: &str,
    ) -> Result<Self, String> {
        Ok(Self {
            exe_sha256: normalize_sha256(exe_sha256, "executable")?,
            license_sha256: normalize_sha256(license_sha256, "license")?,
            notice_sha256: normalize_sha256(notice_sha256, "notice")?,
        })
    }
}

fn normalize_sha256(value: &str, label: &str) -> Result<String, String> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "The update journal's {label} SHA-256 digest is invalid."
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// One update transaction journal record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateJournal {
    pub from_version: ReleaseVersion,
    pub to_version: ReleaseVersion,
    pub old: JournalFileHashes,
    pub new: JournalFileHashes,
    pub archive_sha256: String,
    pub profile_generation_before: u64,
    pub profile_generation_after: Option<u64>,
    pub phase: JournalPhase,
}

impl UpdateJournal {
    /// Creates a `Prepared` journal after validating both program file sets and
    /// the archive hash.
    pub fn prepared(
        from_version: ReleaseVersion,
        to_version: ReleaseVersion,
        old: JournalFileHashes,
        new: JournalFileHashes,
        archive_sha256: &str,
        profile_generation_before: u64,
    ) -> Result<Self, String> {
        if to_version <= from_version {
            return Err(format!(
                "Update journal target {to_version} is not newer than {from_version}."
            ));
        }
        if old.exe_sha256 == new.exe_sha256 {
            return Err(
                "The update journal names the same executable for old and new copies.".to_string(),
            );
        }
        Ok(Self {
            from_version,
            to_version,
            old,
            new,
            archive_sha256: normalize_sha256(archive_sha256, "archive")?,
            profile_generation_before,
            profile_generation_after: None,
            phase: JournalPhase::Prepared,
        })
    }

    /// Builds a `Prepared` journal from a verified update manifest and the
    /// hashes of the currently installed files.
    pub fn from_manifest(
        from_version: ReleaseVersion,
        manifest: &UpdateManifest,
        old: JournalFileHashes,
        profile_generation_before: u64,
    ) -> Result<Self, String> {
        let digest = |name: &str| -> Result<String, String> {
            manifest
                .files
                .iter()
                .find(|file| file.name == name)
                .map(|file| file.sha256.clone())
                .ok_or_else(|| format!("The update manifest is missing {name}."))
        };
        let new = JournalFileHashes {
            exe_sha256: digest("NorlithCleaner.exe")?,
            license_sha256: digest("LICENSE")?,
            notice_sha256: digest("NOTICE")?,
        };
        Self::prepared(
            from_version,
            manifest.version,
            old,
            new,
            &manifest.archive.sha256,
            profile_generation_before,
        )
    }

    /// Moves the journal to a new allowed phase; repeating the current phase is
    /// accepted so a retry can rewrite the same durable state.
    pub fn set_phase(&mut self, next: JournalPhase) -> Result<(), String> {
        if !self.phase.can_transition_to(next) {
            return Err(format!(
                "The update journal cannot move from {} to {}.",
                self.phase.as_str(),
                next.as_str()
            ));
        }
        self.phase = next;
        Ok(())
    }

    /// Records the durably committed decision and the new profile generation.
    pub fn commit(&mut self, profile_generation_after: u64) -> Result<(), String> {
        if profile_generation_after <= self.profile_generation_before {
            return Err(format!(
                "The committed profile generation {profile_generation_after} must be newer than {}.",
                self.profile_generation_before
            ));
        }
        self.set_phase(JournalPhase::Committed)?;
        self.profile_generation_after = Some(profile_generation_after);
        Ok(())
    }

    /// Action the next startup or recovery helper must take for this phase.
    pub fn recovery_action(&self) -> RecoveryAction {
        match self.phase {
            JournalPhase::Prepared => RecoveryAction::RemoveStaging,
            JournalPhase::Swapped => RecoveryAction::RestoreOld,
            JournalPhase::Committed => RecoveryAction::FinishCommit,
            JournalPhase::RolledBack => RecoveryAction::CleanTemporary,
            JournalPhase::NeedsManual => RecoveryAction::StopManual,
        }
    }

    /// Canonical JSON encoding of this journal.
    pub fn to_json_string(&self) -> String {
        let old = serde_json::json!({
            "exe": self.old.exe_sha256,
            "license": self.old.license_sha256,
            "notice": self.old.notice_sha256,
        });
        let new = serde_json::json!({
            "exe": self.new.exe_sha256,
            "license": self.new.license_sha256,
            "notice": self.new.notice_sha256,
        });
        let document = serde_json::json!({
            "schema": 1,
            "fromVersion": self.from_version.to_string(),
            "toVersion": self.to_version.to_string(),
            "old": old,
            "new": new,
            "archiveSha256": self.archive_sha256,
            "profileGenerationBefore": self.profile_generation_before,
            "profileGenerationAfter": self.profile_generation_after,
            "phase": self.phase.as_str(),
        });
        document.to_string()
    }
}

/// Private readiness signal written by a validated trial generation before the
/// commit decision becomes durable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadinessSignal {
    pub version: ReleaseVersion,
    pub exe_sha256: String,
    pub profile_generation_after: u64,
    pub written_at_unix_ms: u64,
}

impl ReadinessSignal {
    pub fn new(
        version: ReleaseVersion,
        exe_sha256: &str,
        profile_generation_after: u64,
        written_at_unix_ms: u64,
    ) -> Result<Self, String> {
        Ok(Self {
            version,
            exe_sha256: normalize_sha256(exe_sha256, "executable")?,
            profile_generation_after,
            written_at_unix_ms,
        })
    }

    pub fn to_json_string(&self) -> String {
        serde_json::json!({
            "schema": 1,
            "version": self.version.to_string(),
            "exeSha256": self.exe_sha256,
            "profileGenerationAfter": self.profile_generation_after,
            "writtenAtUnixMs": self.written_at_unix_ms,
        })
        .to_string()
    }
}

/// Parses one strict readiness signal document.
pub fn parse_readiness_signal(bytes: &[u8]) -> Result<ReadinessSignal, String> {
    if bytes.is_empty() || bytes.len() > MAX_READINESS_BYTES {
        return Err("The update readiness signal size is out of bounds.".to_string());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "The update readiness signal is not UTF-8 text.".to_string())?;
    let document: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("The update readiness signal is not valid JSON: {error}"))?;
    let object = document
        .as_object()
        .ok_or_else(|| "The update readiness signal is not a JSON object.".to_string())?;
    reject_unknown_keys(
        object,
        &[
            "schema",
            "version",
            "exeSha256",
            "profileGenerationAfter",
            "writtenAtUnixMs",
        ],
        "the readiness signal",
    )?;
    if object.get("schema").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err("The update readiness signal schema version is not supported.".to_string());
    }
    let version = object
        .get("version")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update readiness signal has no version.".to_string())?;
    let version = ReleaseVersion::parse(version)?;
    let exe_sha256 = object
        .get("exeSha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update readiness signal has no executable digest.".to_string())?;
    let exe_sha256 = normalize_sha256(exe_sha256, "readiness executable")?;
    let profile_generation_after = object
        .get("profileGenerationAfter")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "The update readiness signal has no new profile generation.".to_string())?;
    let written_at_unix_ms = object
        .get("writtenAtUnixMs")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "The update readiness signal has no timestamp.".to_string())?;
    Ok(ReadinessSignal {
        version,
        exe_sha256,
        profile_generation_after,
        written_at_unix_ms,
    })
}

/// Validates a readiness signal against a `Swapped` journal and the current
/// time, including the private 60-second window.
pub fn validate_readiness_signal(
    signal: &ReadinessSignal,
    journal: &UpdateJournal,
    now_unix_ms: u64,
) -> Result<(), String> {
    if journal.phase != JournalPhase::Swapped {
        return Err("Trial readiness only commits a swapped update journal.".to_string());
    }
    if signal.version != journal.to_version {
        return Err(format!(
            "The update readiness signal is for version {} but the journal targets {}.",
            signal.version, journal.to_version
        ));
    }
    if !signal
        .exe_sha256
        .eq_ignore_ascii_case(&journal.new.exe_sha256)
    {
        return Err(
            "The update readiness signal does not match the journal's new executable hash."
                .to_string(),
        );
    }
    if signal.profile_generation_after <= journal.profile_generation_before {
        return Err(format!(
            "The update readiness profile generation {} is not newer than {}.",
            signal.profile_generation_after, journal.profile_generation_before
        ));
    }
    if signal.written_at_unix_ms > now_unix_ms {
        return Err("The update readiness signal is in the future.".to_string());
    }
    if now_unix_ms.saturating_sub(signal.written_at_unix_ms) > READINESS_TIMEOUT_MS {
        return Err("The update readiness signal expired before the commit decision.".to_string());
    }
    Ok(())
}

fn reject_unknown_keys(
    object: &serde_json::Map<String, serde_json::Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "The update journal has an unexpected field '{key}' in {context}."
            ));
        }
    }
    Ok(())
}

fn parse_hashes(value: &serde_json::Value, context: &str) -> Result<JournalFileHashes, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("The update journal's {context} hashes are not an object."))?;
    reject_unknown_keys(object, &["exe", "license", "notice"], context)?;
    let field = |name: &str, label: &str| -> Result<String, String> {
        let raw = object
            .get(name)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                format!("The update journal is missing its {context} {label} digest.")
            })?;
        normalize_sha256(raw, &format!("{context} {label}"))
    };
    Ok(JournalFileHashes {
        exe_sha256: field("exe", "executable")?,
        license_sha256: field("license", "license")?,
        notice_sha256: field("notice", "notice")?,
    })
}

/// Parses and strictly validates one journal document.
pub fn parse_update_journal(bytes: &[u8]) -> Result<UpdateJournal, String> {
    if bytes.is_empty() {
        return Err("The update journal is empty.".to_string());
    }
    if bytes.len() > MAX_JOURNAL_BYTES {
        return Err("The update journal is too large.".to_string());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "The update journal is not UTF-8 text.".to_string())?;
    let document: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| format!("The update journal is not valid JSON: {error}"))?;
    let object = document
        .as_object()
        .ok_or_else(|| "The update journal is not a JSON object.".to_string())?;
    reject_unknown_keys(
        object,
        &[
            "schema",
            "fromVersion",
            "toVersion",
            "old",
            "new",
            "archiveSha256",
            "profileGenerationBefore",
            "profileGenerationAfter",
            "phase",
        ],
        "the journal",
    )?;
    if object.get("schema").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err("The update journal schema version is not supported.".to_string());
    }
    let from_version = object
        .get("fromVersion")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update journal has no previous version.".to_string())?;
    let from_version = ReleaseVersion::parse(from_version)?;
    let to_version = object
        .get("toVersion")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update journal has no target version.".to_string())?;
    let to_version = ReleaseVersion::parse(to_version)?;
    let old = parse_hashes(
        object
            .get("old")
            .ok_or_else(|| "The update journal has no old file hashes.".to_string())?,
        "old",
    )?;
    let new = parse_hashes(
        object
            .get("new")
            .ok_or_else(|| "The update journal has no new file hashes.".to_string())?,
        "new",
    )?;
    let archive_sha256 = object
        .get("archiveSha256")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update journal has no archive digest.".to_string())?;
    let archive_sha256 = normalize_sha256(archive_sha256, "archive")?;
    let profile_generation_before = object
        .get("profileGenerationBefore")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "The update journal has no previous profile generation.".to_string())?;
    let profile_generation_after = match object.get("profileGenerationAfter") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(value.as_u64().ok_or_else(|| {
            "The update journal's new profile generation is invalid.".to_string()
        })?),
    };
    let phase = object
        .get("phase")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The update journal has no phase.".to_string())?;
    let phase = JournalPhase::parse(phase)?;
    let mut journal = UpdateJournal::prepared(
        from_version,
        to_version,
        old,
        new,
        &archive_sha256,
        profile_generation_before,
    )?;
    journal.profile_generation_after = profile_generation_after;
    match phase {
        JournalPhase::Prepared => {}
        JournalPhase::Swapped => journal.set_phase(JournalPhase::Swapped)?,
        JournalPhase::Committed => {
            let after = journal.profile_generation_after.ok_or_else(|| {
                "A committed update journal must record its new profile generation.".to_string()
            })?;
            journal.set_phase(JournalPhase::Swapped)?;
            journal.commit(after)?;
        }
        JournalPhase::RolledBack => journal.set_phase(JournalPhase::RolledBack)?,
        JournalPhase::NeedsManual => journal.set_phase(JournalPhase::NeedsManual)?,
    }
    if journal.profile_generation_after.is_some()
        && journal.phase != JournalPhase::Committed
        && journal.profile_generation_after == Some(journal.profile_generation_before)
    {
        return Err("The update journal's new profile generation is invalid.".to_string());
    }
    Ok(journal)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn journal_validates_versions_hashes_and_phase_transitions() {
        let seed = JournalFileHashes::new(&hash('a'), &hash('b'), &hash('c')).unwrap();
        let next = JournalFileHashes::new(&hash('d'), &hash('e'), &hash('f')).unwrap();
        let from = ReleaseVersion::parse("1.0.0").unwrap();
        let same = UpdateJournal::prepared(from, from, seed.clone(), next.clone(), &hash('1'), 7);
        assert!(same.unwrap_err().contains("not newer"));
        let duplicate_exe = UpdateJournal::prepared(
            from,
            ReleaseVersion::parse("1.1.0").unwrap(),
            seed.clone(),
            JournalFileHashes::new(&hash('a'), &hash('e'), &hash('f')).unwrap(),
            &hash('1'),
            7,
        );
        assert!(duplicate_exe.unwrap_err().contains("same executable"));
        assert!(UpdateJournal::prepared(
            from,
            ReleaseVersion::parse("1.1.0").unwrap(),
            seed.clone(),
            next.clone(),
            "abcd",
            7,
        )
        .is_err());

        let mut journal = sample();
        assert_eq!(journal.phase, JournalPhase::Prepared);
        assert_eq!(journal.recovery_action(), RecoveryAction::RemoveStaging);
        assert!(journal.commit(8).unwrap_err().contains("cannot move"));
        journal.set_phase(JournalPhase::Swapped).unwrap();
        assert_eq!(journal.recovery_action(), RecoveryAction::RestoreOld);
        assert!(journal.commit(7).unwrap_err().contains("must be newer"));
        journal.commit(8).unwrap();
        assert_eq!(journal.phase, JournalPhase::Committed);
        assert_eq!(journal.profile_generation_after, Some(8));
        assert_eq!(journal.recovery_action(), RecoveryAction::FinishCommit);
        journal.set_phase(JournalPhase::NeedsManual).unwrap();
        assert_eq!(journal.recovery_action(), RecoveryAction::StopManual);
        assert!(journal.set_phase(JournalPhase::Swapped).is_err());
        // Repeating the current phase keeps durable retries idempotent.
        journal.set_phase(JournalPhase::NeedsManual).unwrap();

        let mut rolled_back = sample();
        rolled_back.set_phase(JournalPhase::RolledBack).unwrap();
        assert_eq!(
            rolled_back.recovery_action(),
            RecoveryAction::CleanTemporary
        );
        assert!(rolled_back.set_phase(JournalPhase::Committed).is_err());
    }

    #[test]
    fn journal_is_built_from_a_verified_manifest_and_old_hashes() {
        let file_digest = |character: char| character.to_string().repeat(64);
        let document = serde_json::json!({
            "product": "norlith-cleaner",
            "channel": "stable",
            "version": "1.1.0",
            "architecture": "x64",
            "archive": {
                "name": "NorlithCleaner-1.1.0-win-x64.zip",
                "size": 4096,
                "sha256": file_digest('1'),
            },
            "files": [
                {"name": "NorlithCleaner.exe", "size": 2, "sha256": file_digest('d')},
                {"name": "LICENSE", "size": 2, "sha256": file_digest('e')},
                {"name": "NOTICE", "size": 2, "sha256": file_digest('f')},
            ],
        });
        let manifest =
            crate::update::parse_update_manifest(document.to_string().as_bytes()).unwrap();
        let old = JournalFileHashes::new(&hash('a'), &hash('b'), &hash('c')).unwrap();
        let journal = UpdateJournal::from_manifest(
            ReleaseVersion::parse("1.0.0").unwrap(),
            &manifest,
            old.clone(),
            7,
        )
        .unwrap();
        assert_eq!(
            journal.from_version,
            ReleaseVersion::parse("1.0.0").unwrap()
        );
        assert_eq!(journal.to_version, ReleaseVersion::parse("1.1.0").unwrap());
        assert_eq!(journal.old, old);
        assert_eq!(journal.new.exe_sha256, file_digest('d'));
        assert_eq!(journal.new.license_sha256, file_digest('e'));
        assert_eq!(journal.new.notice_sha256, file_digest('f'));
        assert_eq!(journal.archive_sha256, file_digest('1'));
        assert_eq!(journal.profile_generation_before, 7);
        assert_eq!(journal.phase, JournalPhase::Prepared);
        assert!(UpdateJournal::from_manifest(
            ReleaseVersion::parse("1.1.0").unwrap(),
            &manifest,
            old,
            7,
        )
        .is_err());
    }

    #[test]
    fn readiness_signal_round_trips_and_enforces_window_and_binding() {
        let mut journal = sample();
        journal.set_phase(JournalPhase::Swapped).unwrap();
        let signal =
            ReadinessSignal::new(journal.to_version, &journal.new.exe_sha256, 8, 1_000).unwrap();
        let parsed = parse_readiness_signal(signal.to_json_string().as_bytes()).unwrap();
        assert_eq!(parsed, signal);
        validate_readiness_signal(&signal, &journal, 1_000).unwrap();
        validate_readiness_signal(&signal, &journal, 1_000 + READINESS_TIMEOUT_MS).unwrap();
        assert!(
            validate_readiness_signal(&signal, &journal, 1_000 + READINESS_TIMEOUT_MS + 1)
                .unwrap_err()
                .contains("expired")
        );
        assert!(validate_readiness_signal(&signal, &journal, 999)
            .unwrap_err()
            .contains("future"));

        let wrong_version = ReadinessSignal::new(
            ReleaseVersion::parse("9.9.9").unwrap(),
            &journal.new.exe_sha256,
            8,
            1_000,
        )
        .unwrap();
        assert!(validate_readiness_signal(&wrong_version, &journal, 1_000)
            .unwrap_err()
            .contains("targets"));
        let wrong_hash = ReadinessSignal::new(journal.to_version, &hash('9'), 8, 1_000).unwrap();
        assert!(validate_readiness_signal(&wrong_hash, &journal, 1_000)
            .unwrap_err()
            .contains("executable hash"));
        let old_generation =
            ReadinessSignal::new(journal.to_version, &journal.new.exe_sha256, 7, 1_000).unwrap();
        assert!(validate_readiness_signal(&old_generation, &journal, 1_000)
            .unwrap_err()
            .contains("not newer"));
        let prepared = sample();
        assert!(validate_readiness_signal(&signal, &prepared, 1_000)
            .unwrap_err()
            .contains("swapped"));

        assert!(parse_readiness_signal(b"").is_err());
        assert!(parse_readiness_signal(b"not json").is_err());
        let mut value: serde_json::Value = serde_json::from_str(&signal.to_json_string()).unwrap();
        value["extra"] = serde_json::json!(true);
        assert!(parse_readiness_signal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("unexpected field"));
        let mut value: serde_json::Value = serde_json::from_str(&signal.to_json_string()).unwrap();
        value["exeSha256"] = serde_json::json!("bad");
        assert!(parse_readiness_signal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("invalid"));
    }

    #[test]
    fn journal_round_trips_and_rejects_malformed_documents() {
        let mut journal = sample();
        journal.set_phase(JournalPhase::Swapped).unwrap();
        journal.commit(9).unwrap();
        let json = journal.to_json_string();
        assert_eq!(parse_update_journal(json.as_bytes()).unwrap(), journal);

        let prepared_json = sample().to_json_string();
        assert_eq!(
            parse_update_journal(prepared_json.as_bytes())
                .unwrap()
                .phase,
            JournalPhase::Prepared
        );

        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["phase"] = serde_json::json!("bogus");
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("Unknown update journal phase"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["schema"] = serde_json::json!(2);
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("schema"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["extra"] = serde_json::json!(true);
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("unexpected field"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["new"]["exe"] = serde_json::json!("not-a-hash");
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("invalid"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["profileGenerationAfter"] = serde_json::Value::Null;
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("must record"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value["toVersion"] = serde_json::json!("0.9.0");
        assert!(parse_update_journal(value.to_string().as_bytes())
            .unwrap_err()
            .contains("not newer"));
        assert!(parse_update_journal(b"").is_err());
        assert!(parse_update_journal(&vec![b'x'; MAX_JOURNAL_BYTES + 1]).is_err());
    }
}
