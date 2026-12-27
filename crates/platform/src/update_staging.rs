//! Protected staging of verified update files and the prepared journal.
//!
//! The archive is extracted and verified in memory against the signed manifest,
//! then each regular file is written to a fixed per-version folder under the
//! protected update root, flushed, read back and verified before an atomic
//! rename. A `Prepared` journal is written last so recovery can remove the
//! staged files if the transaction never advances.

use std::fs;
use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use norlith_core::archive::extract_verified_release_files;
use norlith_core::sha256::{sha256_hex, Sha256};
use norlith_core::update::{verify_staged_file, ReleaseVersion, UpdateManifest, MAX_ARCHIVE_BYTES};
use norlith_core::update_journal::{JournalFileHashes, UpdateJournal};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

use crate::update_journal::write_journal;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const STAGING_SUBDIR: &str = "staging";

/// Verified files and the prepared journal for one staged update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedUpdate {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
    pub journal: UpdateJournal,
}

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

/// Rejects relative paths, parent traversal and existing junctions/reparse
/// points on the path or any existing ancestor.
pub fn ensure_protected_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("The update folder must be an absolute path.".to_string());
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err("The update path must not contain relative components.".to_string());
    }
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Err(format!(
                        "The update path {} is a reparse point or junction.",
                        ancestor.display()
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "The update path {} could not be checked: {error}",
                    ancestor.display()
                ))
            }
        }
    }
    Ok(())
}

/// Validates and creates the protected update root folder.
pub fn prepare_update_root(update_root: &Path) -> Result<(), String> {
    ensure_protected_path(update_root)?;
    fs::create_dir_all(update_root)
        .map_err(|error| format!("The update folder could not be created: {error}"))?;
    ensure_protected_path(update_root)?;
    let metadata = fs::metadata(update_root)
        .map_err(|error| format!("The update folder could not be checked: {error}"))?;
    if !metadata.is_dir() {
        return Err("The update folder is not a directory.".to_string());
    }
    Ok(())
}

/// Fixed per-version staging folder under the protected update root.
pub fn staging_folder(update_root: &Path, version: ReleaseVersion) -> PathBuf {
    update_root.join(STAGING_SUBDIR).join(format!("v{version}"))
}

pub(crate) fn atomic_staged_write(destination: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "A staging folder is required.".to_string())?;
    let temporary = parent.join(format!(".norlith-stage-{}.tmp", unique_token()));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "A staged update file could not be written: {error}"
        ));
    }
    let check = match fs::read(&temporary) {
        Ok(check) => check,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "A staged update file could not be verified: {error}"
            ));
        }
    };
    if check != bytes {
        let _ = fs::remove_file(&temporary);
        return Err("A staged update file did not match the verified bytes.".to_string());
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
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "Windows could not place the staged file at {}.",
            destination.display()
        ));
    }
    Ok(())
}

/// Extracts and verifies the archive, stages each constant root file under the
/// protected update root and writes a `Prepared` journal from the manifest.
pub fn stage_verified_update(
    update_root: &Path,
    from_version: ReleaseVersion,
    manifest: &UpdateManifest,
    archive: &[u8],
    old_files: JournalFileHashes,
    profile_generation_before: u64,
) -> Result<StagedUpdate, String> {
    prepare_update_root(update_root)?;
    let extracted = extract_verified_release_files(archive, manifest)?;
    let folder = staging_folder(update_root, manifest.version);
    ensure_protected_path(&folder)?;
    if folder.exists() {
        fs::remove_dir_all(&folder)
            .map_err(|error| format!("The old staging folder could not be cleared: {error}"))?;
    }
    fs::create_dir_all(&folder)
        .map_err(|error| format!("The staging folder could not be created: {error}"))?;
    let mut files = Vec::with_capacity(extracted.len());
    for (name, bytes) in extracted {
        let destination = folder.join(&name);
        atomic_staged_write(&destination, &bytes)?;
        let stored = fs::read(&destination)
            .map_err(|error| format!("The staged file '{name}' could not be re-read: {error}"))?;
        verify_staged_file(manifest, &name, stored.len() as u64, &sha256_hex(&stored))?;
        files.push(destination);
    }
    let journal =
        UpdateJournal::from_manifest(from_version, manifest, old_files, profile_generation_before)?;
    if let Err(error) = write_journal(update_root, &journal) {
        let _ = fs::remove_dir_all(&folder);
        return Err(error);
    }
    Ok(StagedUpdate {
        folder,
        files,
        journal,
    })
}

/// Same as [`stage_verified_update`] reading a downloaded archive file with a
/// bounded read.
pub fn stage_verified_update_from_path(
    update_root: &Path,
    from_version: ReleaseVersion,
    manifest: &UpdateManifest,
    archive_path: &Path,
    old_files: JournalFileHashes,
    profile_generation_before: u64,
) -> Result<StagedUpdate, String> {
    let metadata = fs::metadata(archive_path)
        .map_err(|error| format!("The downloaded archive could not be checked: {error}"))?;
    if metadata.len() > MAX_ARCHIVE_BYTES + 1024 * 1024 {
        return Err("The downloaded archive is larger than the allowed limit.".to_string());
    }
    let bytes = fs::read(archive_path)
        .map_err(|error| format!("The downloaded archive could not be read: {error}"))?;
    stage_verified_update(
        update_root,
        from_version,
        manifest,
        &bytes,
        old_files,
        profile_generation_before,
    )
}

pub(crate) fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|error| {
        format!(
            "The installed file {} could not be read: {error}",
            path.display()
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            format!(
                "The installed file {} could not be read: {error}",
                path.display()
            )
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Hashes the three installed program files in `install_dir` for the journal.
pub fn hash_install_files(install_dir: &Path) -> Result<JournalFileHashes, String> {
    let exe = hash_file(&install_dir.join("NorlithCleaner.exe"))?;
    let license = hash_file(&install_dir.join("LICENSE"))?;
    let notice = hash_file(&install_dir.join("NOTICE"))?;
    Ok(JournalFileHashes {
        exe_sha256: exe,
        license_sha256: license,
        notice_sha256: notice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_journal::read_journal;
    use norlith_core::update::parse_update_manifest;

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
                    sha256_hex(content)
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

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("norlith-update-staging-{}", unique_token()))
    }

    #[test]
    fn staging_writes_verified_files_and_prepared_journal() {
        let entries = [
            ("NorlithCleaner.exe", b"MZ-new-build".as_slice()),
            ("LICENSE", b"GPL-3.0".as_slice()),
            ("NOTICE", b"Notices".as_slice()),
        ];
        let manifest = test_manifest(&entries);
        let archive = stored_zip(&entries);
        let root = temp_root();
        let old = JournalFileHashes::new(&hash('b'), &hash('c'), &hash('d')).unwrap();
        let from = ReleaseVersion::parse("1.0.0").unwrap();
        let staged =
            stage_verified_update(&root, from, &manifest, &archive, old.clone(), 7).unwrap();
        assert_eq!(staged.folder, staging_folder(&root, manifest.version));
        assert_eq!(staged.files.len(), 3);
        assert_eq!(
            fs::read(staged.folder.join("NorlithCleaner.exe")).unwrap(),
            b"MZ-new-build"
        );
        assert_eq!(fs::read(staged.folder.join("LICENSE")).unwrap(), b"GPL-3.0");
        assert_eq!(
            staged.journal.phase,
            norlith_core::update_journal::JournalPhase::Prepared
        );
        assert_eq!(staged.journal.old, old);
        assert_eq!(staged.journal.new.exe_sha256, sha256_hex(b"MZ-new-build"));
        assert_eq!(read_journal(&root).unwrap(), Some(staged.journal.clone()));
        assert!(fs::read_dir(&staged.folder).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));

        let bad = stored_zip(&[
            ("NorlithCleaner.exe", b"MZ-tampered!".as_slice()),
            ("LICENSE", b"GPL-3.0".as_slice()),
            ("NOTICE", b"Notices".as_slice()),
        ]);
        assert!(
            stage_verified_update(&root, from, &manifest, &bad, old.clone(), 7)
                .unwrap_err()
                .contains("SHA-256")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn protected_path_and_install_hashing_checks() {
        let relative = Path::new("relative\\updates");
        assert!(ensure_protected_path(relative)
            .unwrap_err()
            .contains("absolute"));
        let traversal = Path::new(r"C:\ProgramData\..\updates");
        assert!(ensure_protected_path(traversal)
            .unwrap_err()
            .contains("relative components"));

        let install = temp_root();
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("NorlithCleaner.exe"), b"exe").unwrap();
        fs::write(install.join("LICENSE"), b"license").unwrap();
        fs::write(install.join("NOTICE"), b"notice").unwrap();
        let hashes = hash_install_files(&install).unwrap();
        assert_eq!(hashes.exe_sha256, sha256_hex(b"exe"));
        assert_eq!(hashes.license_sha256, sha256_hex(b"license"));
        assert_eq!(hashes.notice_sha256, sha256_hex(b"notice"));
        let _ = fs::remove_dir_all(&install);
    }
}
