//! Protected exit-helper copy and trial handoff for in-app updates.
//!
//! The running program cannot replace its own executable on Windows. It copies
//! itself to a fixed protected helper name in the same installation folder,
//! launches that copy with only the fixed `--update-helper <parent-pid>` role,
//! then exits. The helper waits for the parent to exit, performs the journaled
//! swap, launches the installed executable with `--update-trial`, waits for the
//! trial's private readiness signal, commits the journal, and starts the new
//! normal program. Any failure rolls back the old verified pair and records
//! the version as blocked from repeat offers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use norlith_core::sha256::sha256_hex;
use norlith_core::update::{verify_release_asset_against_manifest, ReleaseAsset, ReleaseVersion};
use norlith_core::update_journal::{JournalPhase, UpdateJournal};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

use crate::update::{
    download_archive_to_path, fetch_update_manifest, update_root_from_programdata,
};
use crate::update_journal::read_journal;
use crate::update_staging::{
    atomic_staged_write, ensure_protected_path, hash_file, hash_install_files,
    stage_verified_update_from_path, StagedUpdate,
};
use crate::update_swap::{
    block_update_version, commit_swapped_update, recover_update, swap_installed_files,
    verify_prepared_update,
};

/// Fixed protected temporary helper executable name next to the installed EXE.
pub const HELPER_FILE_NAME: &str = ".NorlithCleaner-update-helper.exe";
const PARENT_WAIT_TIMEOUT_MS: u32 = 120_000;
const TRIAL_TIMEOUT_MS: u64 = 60_000;
const INSTALLED_EXE_NAME: &str = "NorlithCleaner.exe";

/// Path of the protected temporary helper copy beside the installed program.
pub fn helper_path(install_dir: &Path) -> PathBuf {
    install_dir.join(HELPER_FILE_NAME)
}

/// Installation lock shared by the helper and every normal/scheduled launch.
pub fn install_lock_path(update_root: &Path) -> PathBuf {
    update_root.join("update.lock")
}

/// Whether an update transaction currently holds the installation lock.
pub fn update_in_progress(update_root: &Path) -> bool {
    install_lock_path(update_root).exists()
}

fn create_install_lock(update_root: &Path) -> Result<(), String> {
    let path = install_lock_path(update_root);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            use std::io::Write;
            let _ = file.write_all(format!("{}\n", std::process::id()).as_bytes());
            let _ = file.sync_all();
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err("An update is already being installed. Try again once it finishes.".to_string())
        }
        Err(error) => Err(format!(
            "The update installation lock could not be created: {error}"
        )),
    }
}

fn remove_install_lock(update_root: &Path) {
    let _ = fs::remove_file(install_lock_path(update_root));
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn wait_for_process_exit(parent_pid: u32, timeout_ms: u32) -> Result<(), String> {
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) } {
        Ok(handle) if !handle.is_invalid() => handle,
        // The parent already exited (or cannot be opened after exit); continue.
        _ => return Ok(()),
    };
    let wait = unsafe { WaitForSingleObject(handle, timeout_ms) };
    let _ = unsafe { CloseHandle(handle) };
    if wait == WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(format!(
            "The running program did not exit within {} seconds, so the update was not applied.",
            timeout_ms / 1000
        ))
    }
}

/// Copies the running executable to the fixed protected helper name after
/// verifying a prepared update journal and the installed/staged hashes.
pub fn install_helper_copy(
    update_root: &Path,
    install_dir: &Path,
    current_exe: &Path,
) -> Result<(UpdateJournal, PathBuf), String> {
    ensure_protected_path(update_root)?;
    ensure_protected_path(install_dir)?;
    let journal = verify_prepared_update(update_root, install_dir)?;
    let current_name = current_exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if current_name.eq_ignore_ascii_case(HELPER_FILE_NAME) {
        return Err("The update helper cannot start another helper copy.".to_string());
    }
    let bytes = fs::read(current_exe).map_err(|error| {
        format!("The running program could not be read for the update helper: {error}")
    })?;
    let running_hash = sha256_hex(&bytes);
    if !running_hash.eq_ignore_ascii_case(&journal.old.exe_sha256) {
        return Err(
            "The running program does not match the update journal's previous executable hash."
                .to_string(),
        );
    }
    let destination = helper_path(install_dir);
    ensure_protected_path(&destination)?;
    if destination.exists() {
        let _ = fs::remove_file(&destination);
    }
    atomic_staged_write(&destination, &bytes)?;
    let helper_hash = hash_file(&destination)?;
    if !helper_hash.eq_ignore_ascii_case(&journal.old.exe_sha256) {
        let _ = fs::remove_file(&destination);
        return Err("The update helper copy did not match the installed executable.".to_string());
    }
    Ok((journal, destination))
}

/// Installs the protected helper copy and launches it to wait for this process
/// to exit before swapping in the staged update.
pub fn launch_update_helper(
    update_root: &Path,
    install_dir: &Path,
    current_exe: &Path,
) -> Result<u32, String> {
    let (_journal, helper) = install_helper_copy(update_root, install_dir, current_exe)?;
    create_install_lock(update_root)?;
    let child = match Command::new(&helper)
        .arg("--update-helper")
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            remove_install_lock(update_root);
            let _ = fs::remove_file(&helper);
            return Err(format!("The update helper could not be started: {error}"));
        }
    };
    Ok(child.id())
}

/// Removes a stale helper copy during a later clean start; missing is fine.
pub fn cleanup_helper_copy(install_dir: &Path) -> Result<bool, String> {
    let path = helper_path(install_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "The update helper copy could not be removed: {error}"
        )),
    }
}

fn wait_for_trial(child: &mut std::process::Child, timeout_ms: u64) -> Result<bool, String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => {}
            Err(error) => {
                return Err(format!(
                    "The trial update process could not be checked: {error}"
                ))
            }
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The trial update did not finish within 60 seconds.".to_string());
        }
        sleep(Duration::from_millis(100));
    }
}

/// Runs the fixed helper transaction: wait for the original process, swap
/// files, launch the trial program, commit on verified readiness, or roll back
/// and block the failed version.
pub fn run_update_helper(parent_pid: u32) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("The update helper path could not be read: {error}"))?;
    let current_name = current_exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !current_name.eq_ignore_ascii_case(HELPER_FILE_NAME) {
        return Err("The update helper must run from its protected temporary copy.".to_string());
    }
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "The update helper has no installation folder.".to_string())?
        .to_path_buf();
    let program_data = std::env::var_os("PROGRAMDATA")
        .ok_or_else(|| "The update helper could not find the ProgramData folder.".to_string())?;
    let update_root = update_root_from_programdata(&program_data.to_string_lossy())
        .ok_or_else(|| "The update helper could not resolve the update folder.".to_string())?;
    ensure_protected_path(&update_root)?;
    ensure_protected_path(&install_dir)?;
    let installed_exe = install_dir.join(INSTALLED_EXE_NAME);
    let result = (|| -> Result<bool, String> {
        wait_for_process_exit(parent_pid, PARENT_WAIT_TIMEOUT_MS)?;
        let Some(journal) = read_journal(&update_root)? else {
            return Err("No update journal was found for the helper.".to_string());
        };
        if journal.phase != JournalPhase::Prepared {
            let _ = recover_update(&update_root, &install_dir);
            return Ok(false);
        }
        let journal_to_version = journal.to_version;
        let swapped = match swap_installed_files(&update_root, &install_dir, journal) {
            Ok(swapped) => swapped,
            Err(error) => {
                let _ = block_update_version(&update_root, journal_to_version);
                let _ = recover_update(&update_root, &install_dir);
                return Err(error);
            }
        };
        let mut trial = match Command::new(&installed_exe)
            .arg("--update-trial")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                let _ = block_update_version(&update_root, journal_to_version);
                let _ = recover_update(&update_root, &install_dir);
                return Err(format!("The trial update could not be started: {error}"));
            }
        };
        let trial_ok = wait_for_trial(&mut trial, TRIAL_TIMEOUT_MS);
        let committed = match trial_ok {
            Ok(true) => commit_swapped_update(&update_root, &install_dir, swapped, now_unix_ms()),
            Ok(false) => Err("The trial update did not report success.".to_string()),
            Err(error) => Err(error),
        };
        match committed {
            Ok(_) => Ok(true),
            Err(error) => {
                let _ = block_update_version(&update_root, journal_to_version);
                let _ = recover_update(&update_root, &install_dir);
                Err(error)
            }
        }
    })();
    remove_install_lock(&update_root);
    match result {
        Ok(true) => {
            let _ = Command::new(&installed_exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            Ok(())
        }
        Ok(false) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Downloads the signed manifest/signature and verified archive, stages the
/// three files under the protected update folder and writes a prepared journal.
pub fn download_and_stage_update(
    current_version: ReleaseVersion,
    manifest_asset: &ReleaseAsset,
    signature_asset: &ReleaseAsset,
    archive_asset: &ReleaseAsset,
    public_key: &[u8; 32],
    update_root: &Path,
    install_dir: &Path,
    profile_generation_before: u64,
) -> Result<StagedUpdate, String> {
    ensure_protected_path(update_root)?;
    ensure_protected_path(install_dir)?;
    let manifest = fetch_update_manifest(
        current_version,
        &manifest_asset.download_url,
        &signature_asset.download_url,
        public_key,
    )?;
    verify_release_asset_against_manifest(archive_asset, &manifest)?;
    let downloads = update_root.join("downloads");
    ensure_protected_path(&downloads)?;
    fs::create_dir_all(&downloads)
        .map_err(|error| format!("The update download folder could not be created: {error}"))?;
    let archive_path = downloads.join(&manifest.archive.name);
    let downloaded =
        download_archive_to_path(&archive_asset.download_url, &archive_path, &manifest)?;
    if downloaded.size_bytes != manifest.archive.size_bytes
        || !downloaded
            .sha256
            .eq_ignore_ascii_case(&manifest.archive.sha256)
    {
        let _ = fs::remove_file(&archive_path);
        return Err("The downloaded archive did not match the signed manifest.".to_string());
    }
    let old_files = hash_install_files(install_dir)?;
    let staged = stage_verified_update_from_path(
        update_root,
        current_version,
        &manifest,
        &archive_path,
        old_files,
        profile_generation_before,
    );
    let _ = fs::remove_file(&archive_path);
    staged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_path_is_fixed_inside_the_install_folder() {
        assert_eq!(
            helper_path(Path::new(r"C:\Program Files\NorlithCleaner")),
            PathBuf::from(r"C:\Program Files\NorlithCleaner\.NorlithCleaner-update-helper.exe")
        );
        let root = std::env::temp_dir().join(format!(
            "norlith-update-helper-clean-{}-{}",
            std::process::id(),
            now_unix_ms()
        ));
        fs::create_dir_all(&root).unwrap();
        assert_eq!(cleanup_helper_copy(&root).unwrap(), false);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn helper_role_refuses_to_run_from_a_non_helper_executable() {
        let error = run_update_helper(std::process::id()).unwrap_err();
        assert!(error.contains("protected temporary copy"));
    }

    #[test]
    fn helper_copy_requires_a_prepared_journal_and_matching_running_hash() {
        let root = std::env::temp_dir().join(format!(
            "norlith-update-helper-{}-{}",
            std::process::id(),
            now_unix_ms()
        ));
        let install = root.join("install");
        let update_root = root.join("updates");
        let current = root.join(INSTALLED_EXE_NAME);
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&update_root).unwrap();
        fs::write(&current, b"running-exe").unwrap();
        let error = install_helper_copy(&update_root, &install, &current).unwrap_err();
        assert!(error.contains("journal"));
        let _ = fs::remove_dir_all(&root);
    }
}
