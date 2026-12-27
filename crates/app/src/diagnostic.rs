//! NorlithCleanerDiagnostic: the shared pages, rail drawing and read-only memory
//! readings, built without the product's native cleaner capabilities.
//!
//! This executable never compiles or links the memory operation executor, the sign-in
//! task registration, the legacy registry import, the settings file or the single
//! instance guard. They are removed at compile time by the `diagnostic` feature, which
//! is built with the default features off so `norlith-platform` leaves them out too.
//!
//! A normal launch opens the live main window and the hidden rail under diagnostic
//! identities, so the CI probe can exercise the real desktop surfaces. The existing
//! `--self-check <folder>` renders the three pages offscreen and is unchanged.

#![windows_subsystem = "windows"]

#[cfg(all(feature = "product", feature = "diagnostic"))]
compile_error!(
    "NorlithCleanerDiagnostic is built with --no-default-features --features diagnostic; \
     the product and diagnostic features must not be combined."
);
#[cfg(not(feature = "diagnostic"))]
compile_error!("NorlithCleanerDiagnostic requires --features diagnostic.");

// Workspace feature unification can turn on `norlith-platform`'s `product`
// feature for this build, for example because another workspace member such as
// the probe depends on the default features. Fail the build in that case
// instead of shipping a diagnostic executable that carries native capabilities.
const _: () = assert!(
    !norlith_platform::PRODUCT_ENABLED,
    "NorlithCleanerDiagnostic must not link a norlith-platform built with the product feature."
);

mod activity_store;
mod alerts;
mod clock;
mod history_store;
mod host;
mod media;
mod paint;
#[allow(dead_code)]
mod process_audit;
mod rail;
mod rail_paint;
mod render;
mod sampler;
mod schedules;
mod state;
mod theme;
mod tray;
mod ui;
mod usage_store;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use norlith_core::memory::MemorySnapshotProvider;
use norlith_core::operations::{MemoryOperation, MemoryOperationExecutor, OperationOutcome};
use norlith_core::settings::{
    CleanerSettings, SettingsLoadResult, SettingsStore, SettingsStoreError,
};
use norlith_platform::memory::WindowsMemorySnapshotProvider;
use windows::core::w;

use crate::host::{HostIdentity, HostOptions};
use crate::rail::RailIdentity;
use crate::state::{AutoStart, Capabilities, Page, Shell};
use crate::tray::TrayIdentity;

const SELF_CHECK_WIDTH: u32 = 760;
const SELF_CHECK_HEIGHT: u32 = 620;

const DIAGNOSTIC_IDENTITY: HostIdentity = HostIdentity {
    name: "Norlith Cleaner Diagnostic",
    main_class: w!("NorlithCleanerDiagnosticMainWindow"),
    main_title: w!("Norlith Cleaner Diagnostic"),
    rail: RailIdentity {
        class: w!("NorlithCleanerDiagnosticRailWindow"),
        title: w!("Norlith Cleaner Diagnostic Rail"),
        allow_media_transport: false,
    },
    tray: TrayIdentity {
        class: w!("NorlithCleanerDiagnostic.TrayWindow"),
        title: w!("Norlith Cleaner Diagnostic notification area"),
        menu_open: w!("Open Norlith Cleaner Diagnostic"),
        menu_clean: w!("Clean now"),
        menu_exit: w!("Exit"),
    },
};

/// Settings held for this process only. Nothing is read from or written to disk.
struct InMemorySettingsStore {
    current: Mutex<CleanerSettings>,
}

impl InMemorySettingsStore {
    fn new() -> Self {
        Self {
            current: Mutex::new(CleanerSettings::default_settings()),
        }
    }
}

impl SettingsStore for InMemorySettingsStore {
    fn load(&self) -> SettingsLoadResult {
        SettingsLoadResult {
            settings: self.current.lock().unwrap().clone(),
            warning: Some(
                "NorlithCleanerDiagnostic keeps settings in memory only; changes are discarded when it exits."
                    .to_string(),
            ),
        }
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        *self.current.lock().unwrap() = settings.clone();
        Ok(())
    }
}

/// Performs no memory operation: every request is refused and reported as not run.
struct RefusingExecutor;

impl MemoryOperationExecutor for RefusingExecutor {
    fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
        OperationOutcome::failure(
            operation,
            0,
            "NorlithCleanerDiagnostic does not run memory cleanup.",
        )
    }
}

/// Builds the diagnostic shell: read-only memory snapshots, in-memory settings, and
/// explicit refusals in place of cleanup, sign-in changes and legacy import.
fn diagnostic_shell() -> Arc<Shell> {
    let snapshots: Arc<dyn MemorySnapshotProvider> = Arc::new(WindowsMemorySnapshotProvider::new());
    Shell::with_capabilities(Capabilities {
        settings_path: PathBuf::from("in memory (NorlithCleanerDiagnostic)"),
        store: Box::new(InMemorySettingsStore::new()),
        snapshots,
        executor: Arc::new(RefusingExecutor),
        auto_start: AutoStart::Unavailable(
            "NorlithCleanerDiagnostic does not read or change a sign-in task.".to_string(),
        ),
        import_preview: None,
        cleanup_refusal: Some("NorlithCleanerDiagnostic does not run memory cleanup.".to_string()),
        import_refusal: Some(
            "NorlithCleanerDiagnostic does not read or import legacy settings.".to_string(),
        ),
        native_protected_cleanup: false,
    })
}

fn named_folder(arguments: &[String], flag: &str) -> Option<PathBuf> {
    for index in 0..arguments.len().saturating_sub(1) {
        if arguments[index] == flag && !arguments[index + 1].trim().is_empty() {
            return Some(PathBuf::from(&arguments[index + 1]));
        }
    }
    None
}

/// Renders the three real pages offscreen through the shared drawing path.
fn run_self_check(folder: &Path) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("NorlithCleanerDiagnostic self-check: the folder could not be created: {error}");
        return 2;
    }

    let shell = diagnostic_shell();
    let mut summary = String::new();
    let mut failures = 0u32;

    summary.push_str("NorlithCleanerDiagnostic self-check\n");
    summary.push_str(&format!("Generated: {}\n", clock::timestamp_line()));
    summary.push_str("artifact=NorlithCleanerDiagnostic\n");
    summary.push_str(
        "capabilities=none; memory cleanup refused, sign-in task not read or changed, legacy import not read, settings in memory only\n",
    );
    let program = std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    summary.push_str(&format!("program={program}\n"));

    for (name, page) in [
        ("overview", Page::Overview),
        ("cleanup", Page::Cleanup),
        ("settings", Page::Settings),
    ] {
        shell.navigate(page);
        let path = folder.join(format!("{name}.png"));
        match render::capture_page(&shell, &path, SELF_CHECK_WIDTH, SELF_CHECK_HEIGHT) {
            Ok((colours, bytes)) => {
                summary.push_str(&format!(
                    "page={name} width={SELF_CHECK_WIDTH} height={SELF_CHECK_HEIGHT} colours={colours} bytes={bytes}\n"
                ));
                if colours < 8 {
                    summary.push_str(&format!(
                        "problem={name} rendered only {colours} colours at {SELF_CHECK_WIDTH}x{SELF_CHECK_HEIGHT}\n"
                    ));
                    failures += 1;
                }
            }
            Err(error) => {
                summary.push_str(&format!("problem={name} {error}\n"));
                failures += 1;
            }
        }
    }

    if failures == 0 {
        summary.push_str("result=ok\n");
    } else {
        summary.push_str(&format!("result={failures} page(s) failed\n"));
    }

    if let Err(error) = std::fs::write(folder.join("summary.txt"), summary) {
        eprintln!("NorlithCleanerDiagnostic self-check: the summary could not be written: {error}");
        return 2;
    }

    if failures == 0 {
        0
    } else {
        2
    }
}

fn run() -> u8 {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .iter()
        .any(|argument| argument == "--run-schedule")
    {
        eprintln!("NorlithCleanerDiagnostic does not run memory cleanup or scheduled tasks.");
        return 2;
    }
    if let Some(folder) = named_folder(&arguments, "--self-check") {
        return run_self_check(&folder);
    }
    if !arguments.is_empty() {
        return 2;
    }
    host::run(
        diagnostic_shell(),
        DIAGNOSTIC_IDENTITY,
        HostOptions::default(),
    )
}

fn main() -> ExitCode {
    ExitCode::from(run())
}

#[cfg(test)]
mod tests {
    use super::{diagnostic_shell, InMemorySettingsStore, RefusingExecutor};
    use norlith_core::operations::{MemoryOperation, MemoryOperationExecutor};
    use norlith_core::settings::{CleanerSettings, SettingsStore};

    #[test]
    fn the_in_memory_store_keeps_settings_for_the_process_only() {
        let store = InMemorySettingsStore::new();
        let loaded = store.load();
        assert_eq!(loaded.settings, CleanerSettings::default_settings());
        assert_eq!(
            loaded.warning.as_deref(),
            Some(
                "NorlithCleanerDiagnostic keeps settings in memory only; \
                 changes are discarded when it exits.",
            )
        );

        let mut changed = CleanerSettings::default_settings();
        changed.run_at_logon = true;
        changed.rail_size_dip = 64;
        assert!(store.save(&changed).is_ok());

        let reloaded = store.load();
        assert_eq!(reloaded.settings, changed);
        assert!(reloaded.warning.is_some());
    }

    #[test]
    fn the_executor_refuses_every_memory_operation() {
        let executor = RefusingExecutor;
        for operation in MemoryOperation::ALL {
            let outcome = executor.execute(operation);
            assert_eq!(outcome.operation, operation);
            assert!(!outcome.succeeded);
            assert_eq!(outcome.native_error_code, 0);
            assert_eq!(
                outcome.failure_message.as_deref(),
                Some("NorlithCleanerDiagnostic does not run memory cleanup.")
            );
        }
    }

    #[test]
    fn the_diagnostic_shell_refuses_cleanup_import_and_sign_in() {
        let shell = diagnostic_shell();
        assert!(shell.diagnostic);

        shell.start_cleanup();
        assert!(!shell.is_running());
        assert!(shell.last_run().is_none());
        assert_eq!(
            shell.status_text(),
            "NorlithCleanerDiagnostic does not run memory cleanup."
        );

        shell.import_legacy();
        assert_eq!(
            shell.status_text(),
            "NorlithCleanerDiagnostic does not read or import legacy settings."
        );

        shell.toggle_auto_start();
        assert!(!shell.sign_in_registered());
        assert!(!shell.current_settings().run_at_logon);
        assert_eq!(
            shell.sign_in_message().as_deref(),
            Some("NorlithCleanerDiagnostic does not read or change a sign-in task.")
        );
    }
}
