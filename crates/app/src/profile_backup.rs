//! Keeps a point-in-time copy of the local profile files before a new program
//! version touches them.
//!
//! The profile's settings, reading history, usage archive and activity log are
//! plain files beside each other. On the first launch of a different version,
//! every file that exists is copied into `backups/pre-<version>/` before the
//! stores open, and a version marker is written only after the copy succeeds.
//! Nothing is deleted or pruned here; the newest verified backup protects older
//! data during upgrades and downgrades.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Profile file names copied before an upgrade.
pub const PROFILE_FILES: [&str; 4] = [
    "settings.json",
    "history.json",
    "usage.json",
    "activity.txt",
];

const VERSION_MARKER: &str = ".profile-version";

/// Result of checking the profile marker for the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupOutcome {
    /// The marker already names this version; nothing was written.
    Unchanged,
    /// No profile data existed yet; only the version marker was written.
    FreshProfile(PathBuf),
    /// Existing data was copied into the returned backup folder.
    BackedUp { folder: PathBuf, files: Vec<String> },
}

/// Copies existing profile files before a version change. Returns an error
/// without writing the marker when a backup cannot be written completely, so
/// the caller can stop before any store rewrites the originals.
pub fn backup_before_upgrade(
    profile_dir: &Path,
    current_version: &str,
) -> Result<BackupOutcome, String> {
    let marker = profile_dir.join(VERSION_MARKER);
    let previous = std::fs::read_to_string(&marker)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    if previous.as_deref() == Some(current_version) {
        return Ok(BackupOutcome::Unchanged);
    }
    let present: Vec<&str> = PROFILE_FILES
        .iter()
        .copied()
        .filter(|name| profile_dir.join(name).is_file())
        .collect();
    if present.is_empty() {
        std::fs::create_dir_all(profile_dir)
            .map_err(|error| format!("The profile folder could not be created: {error}"))?;
        std::fs::write(&marker, format!("{current_version}\n"))
            .map_err(|error| format!("The profile version marker could not be written: {error}"))?;
        return Ok(BackupOutcome::FreshProfile(profile_dir.to_path_buf()));
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let backups = profile_dir.join("backups");
    let label = match previous.as_deref() {
        Some(old) => format!("pre-{current_version}-from-{old}"),
        None => format!("pre-{current_version}"),
    };
    let mut folder = backups.join(&label);
    if folder.exists() {
        folder = backups.join(format!("{label}-{stamp}"));
    }
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("The backup folder could not be created: {error}"))?;
    let mut copied = Vec::with_capacity(present.len());
    for name in present {
        let source = profile_dir.join(name);
        let destination = folder.join(name);
        let temporary = folder.join(format!("{name}.tmp"));
        let bytes = std::fs::read(&source)
            .map_err(|error| format!("Could not read {name} before backup: {error}"))?;
        std::fs::write(&temporary, &bytes)
            .map_err(|error| format!("Could not write the backup of {name}: {error}"))?;
        let check = std::fs::read(&temporary)
            .map_err(|error| format!("Could not verify the backup of {name}: {error}"))?;
        if check != bytes {
            return Err(format!("The backup of {name} did not match the original."));
        }
        std::fs::rename(&temporary, &destination)
            .map_err(|error| format!("Could not finish the backup of {name}: {error}"))?;
        copied.push(name.to_string());
    }
    std::fs::write(&marker, format!("{current_version}\n"))
        .map_err(|error| format!("The profile version marker could not be written: {error}"))?;
    Ok(BackupOutcome::BackedUp {
        folder,
        files: copied,
    })
}

/// Runs the backup for the running package version and formats a short warning
/// when it fails, leaving the decision to continue to the caller.
pub fn prepare_profile_for_current_version(profile_dir: &Path) -> Result<BackupOutcome, String> {
    backup_before_upgrade(profile_dir, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_profile(label: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("norlith-backup-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp profile");
        path
    }

    #[test]
    fn upgrade_backup_copies_existing_files_and_is_idempotent() {
        let profile = temp_profile("upgrade");
        std::fs::write(profile.join("settings.json"), b"{\"version\":1}").unwrap();
        std::fs::write(profile.join("history.json"), b"{\"version\":1}").unwrap();
        let first = backup_before_upgrade(&profile, "1.2.3").unwrap();
        let BackupOutcome::BackedUp { folder, files } = first else {
            panic!("expected a backup");
        };
        assert_eq!(files, vec!["settings.json", "history.json"]);
        assert_eq!(
            std::fs::read(folder.join("settings.json")).unwrap(),
            b"{\"version\":1}"
        );
        assert_eq!(
            std::fs::read(folder.join("history.json")).unwrap(),
            b"{\"version\":1}"
        );
        assert_eq!(
            backup_before_upgrade(&profile, "1.2.3").unwrap(),
            BackupOutcome::Unchanged
        );
        let next = backup_before_upgrade(&profile, "1.3.0").unwrap();
        let BackupOutcome::BackedUp { folder, .. } = next else {
            panic!("expected a second backup on the next version");
        };
        assert!(folder.ends_with("pre-1.3.0-from-1.2.3"));
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn fresh_profile_gets_marker_without_a_backup_folder() {
        let profile = temp_profile("fresh");
        assert_eq!(
            backup_before_upgrade(&profile, "1.0.0").unwrap(),
            BackupOutcome::FreshProfile(profile.clone())
        );
        assert!(!profile.join("backups").exists());
        assert_eq!(
            std::fs::read_to_string(profile.join(VERSION_MARKER))
                .unwrap()
                .trim(),
            "1.0.0"
        );
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn older_profile_without_marker_is_backed_up_before_first_upgrade() {
        let profile = temp_profile("unmarked");
        std::fs::write(profile.join("activity.txt"), b"NORLITH-ACTIVITY\t1\n").unwrap();
        let outcome = backup_before_upgrade(&profile, "1.4.0").unwrap();
        let BackupOutcome::BackedUp { folder, files } = outcome else {
            panic!("expected a backup for an unmarked profile");
        };
        assert_eq!(files, vec!["activity.txt"]);
        assert_eq!(
            std::fs::read(folder.join("activity.txt")).unwrap(),
            b"NORLITH-ACTIVITY\t1\n"
        );
        let _ = std::fs::remove_dir_all(&profile);
    }
}
