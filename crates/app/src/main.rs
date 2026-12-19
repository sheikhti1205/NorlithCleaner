//! Norlith Cleaner.
//!
//! One executable, one process: the window, the notification-area icon and the
//! edge rail all belong to this program. The rules live in `norlith-core`, the
//! native calls in `norlith-platform`, and this crate draws and drives them.

#![windows_subsystem = "windows"]

mod activity_store;
mod alerts;
mod clock;
mod history_store;
mod host;
mod media;
mod paint;
mod rail;
mod rail_paint;
mod render;
mod sampler;
mod schedules;
mod state;
mod theme;
mod tray;
mod ui;

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::SystemTime;

use norlith_core::memory::MemorySnapshotProvider;
use norlith_core::operations::{CleanupCoordinator, MemoryOperationExecutor};
use norlith_core::rail::{RailLayout, RailPanel, RailVariant, RectF};
use norlith_core::settings::{AppTheme, RailEdge};
use norlith_core::startup::is_supported_windows_build;
use norlith_platform::diagnostics::windows_version;
use norlith_platform::memory::WindowsMemorySnapshotProvider;
use norlith_platform::settings_location;
use norlith_platform::single_instance::{SingleInstanceGuard, DEFAULT_NAME as INSTANCE_NAME};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
};

use crate::activity_store::system_time_to_unix_ms;
use crate::host::{HostIdentity, HostOptions, TrayReport, WM_APP_BRING_TO_FRONT};
use crate::rail::RailIdentity;
use crate::state::{Page, Shell};
use crate::tray::TrayIdentity;

const PRODUCT_IDENTITY: HostIdentity = HostIdentity {
    name: "Norlith Cleaner",
    main_class: w!("NorlithCleanerMainWindow"),
    main_title: w!("Norlith Cleaner"),
    rail: RailIdentity {
        class: w!("NorlithCleanerRailWindow"),
        title: w!("Norlith Cleaner Rail"),
        allow_media_transport: true,
    },
    tray: TrayIdentity {
        class: w!("NorlithCleaner.TrayWindow"),
        title: w!("Norlith Cleaner notification area"),
        menu_open: w!("Open Norlith Cleaner"),
        menu_clean: w!("Clean now"),
        menu_exit: w!("Exit"),
    },
};

const SELF_CHECK_WIDTH: u32 = 760;
const SELF_CHECK_HEIGHT: u32 = 620;

fn folder_from(arguments: &[String]) -> Option<PathBuf> {
    named_folder(arguments, "--self-check")
}

fn named_value(arguments: &[String], flag: &str) -> Option<String> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == flag && !pair[1].trim().is_empty())
        .map(|pair| pair[1].clone())
}

/// Runs one named cleanup schedule headlessly for its Task Scheduler task.
///
/// This path never creates a window, rail or tray, and it does not use the single
/// instance guard so a scheduled run still executes while the main window is open.
/// It runs only the schedule's chosen operations with its protected process names
/// and the global protected names, records the real report in Activity and updates
/// the schedule's last-run time before returning.
fn run_schedule_launch(schedule_id: &str) -> u8 {
    let shell = Shell::new(settings_location::default_path());
    let runtime = shell.schedule_runtime();
    let now_unix_ms = system_time_to_unix_ms(SystemTime::now());
    let due = match runtime.launch_plan(schedule_id, now_unix_ms, true, None) {
        Ok(Some(due)) => due,
        Ok(None) => return 0,
        Err(error) => {
            eprintln!("Norlith Cleaner schedule: {error}");
            return 1;
        }
    };
    let executor: Arc<dyn MemoryOperationExecutor> = Arc::new(due.executor());
    let snapshots: Arc<dyn MemorySnapshotProvider> = Arc::new(WindowsMemorySnapshotProvider::new());
    let coordinator = CleanupCoordinator::new(snapshots, executor);
    let report = match coordinator.run(&due.plan.operations, None, None) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("Norlith Cleaner schedule: the cleanup could not run: {error}");
            return 1;
        }
    };
    let finished_unix_ms = system_time_to_unix_ms(SystemTime::now());
    match shell.record_scheduled_report(
        &report,
        &due.plan.schedule_id,
        &due.plan.schedule_name,
        finished_unix_ms,
    ) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Norlith Cleaner schedule: the run could not be saved: {error}");
            1
        }
    }
}

fn named_folder(arguments: &[String], flag: &str) -> Option<PathBuf> {
    for index in 0..arguments.len().saturating_sub(1) {
        if arguments[index] == flag && !arguments[index + 1].trim().is_empty() {
            return Some(PathBuf::from(&arguments[index + 1]));
        }
    }
    None
}

/// Renders the rail, its panels and both themes into PNGs for CI inspection.
fn run_rail_render(folder: &Path) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Norlith Cleaner rail render: the folder could not be created: {error}");
        return 2;
    }
    let mut sampler = crate::sampler::Sampler::new();
    let _ = sampler.sample();
    std::thread::sleep(std::time::Duration::from_millis(350));
    let readings = sampler.sample();
    let mut media = crate::media::Media::new();
    let _ = media.refresh();
    let music = media.info().clone();
    let scene =
        |light: bool, variant: RailVariant, elapsed_ms: u64, panel: RailPanel| rail_paint::Scene {
            light,
            variant,
            elapsed_ms,
            panel,
            values: readings.values,
            cards: readings.cards.clone(),
            music: music.clone(),
        };
    let work = RectF::new(0.0, 0.0, 1280.0, 720.0);
    let cases = [
        (
            "rail-68-dark",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene(false, RailVariant::Balloon, u64::MAX, RailPanel::Card(0)),
        ),
        (
            "rail-51-dark",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            scene(false, RailVariant::Balloon, u64::MAX, RailPanel::Music),
        ),
        (
            "rail-51-light",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            scene(true, RailVariant::Fade, u64::MAX, RailPanel::Sheet),
        ),
        (
            "rail-balloon-260",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene(false, RailVariant::Balloon, 260, RailPanel::None),
        ),
        (
            "rail-balloon-540",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene(false, RailVariant::Balloon, 540, RailPanel::None),
        ),
        (
            "rail-slide-110",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            scene(false, RailVariant::Slide, 110, RailPanel::None),
        ),
        (
            "rail-glow-140",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            scene(true, RailVariant::GlowOnly, 140, RailPanel::None),
        ),
    ];

    let mut failed = false;
    let mut lines = String::new();
    for (name, layout, scene) in &cases {
        let path = folder.join(format!("{name}.png"));
        match render::capture_rail(layout, scene, &path, 1280, 720) {
            Ok((colours, bytes)) => {
                let line = format!("rail={name}.png colours={colours} bytes={bytes}\n");
                print!("{line}");
                lines.push_str(&line);
            }
            Err(error) => {
                eprintln!("Norlith Cleaner rail render: {name}: {error}");
                failed = true;
            }
        }
    }
    let _ = std::fs::write(folder.join("rail-summary.txt"), &lines);
    if failed {
        2
    } else {
        0
    }
}

fn run() -> u8 {
    crate::rail::mark_process_start();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let (_, _, build) = windows_version();
    if !is_supported_windows_build(build as i32) {
        unsafe {
            let _ = MessageBoxW(
                None,
                w!("Norlith Cleaner needs Windows 11 (build 22000 or later). This copy of Windows is older, so the program will not start."),
                w!("Norlith Cleaner"),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
        return 1;
    }

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .iter()
        .any(|argument| argument == "--run-schedule")
    {
        let Some(schedule_id) = named_value(&arguments, "--run-schedule") else {
            eprintln!("Norlith Cleaner schedule: --run-schedule needs a schedule id.");
            return 2;
        };
        return run_schedule_launch(&schedule_id);
    }
    if let Some(folder) = named_folder(&arguments, "--rail-render") {
        return run_rail_render(&folder);
    }
    let self_check = folder_from(&arguments);
    let rail_capture = named_folder(&arguments, "--rail-show");
    if rail_capture.is_some() {
        rail::keep_display_awake(true);
    }
    if let Some(folder) = &rail_capture {
        if let Err(error) = std::fs::create_dir_all(folder) {
            eprintln!("Norlith Cleaner rail capture: the folder could not be created: {error}");
            return 2;
        }
    }

    let instance = match SingleInstanceGuard::new(INSTANCE_NAME) {
        Ok(instance) => instance,
        Err(error) => {
            eprintln!("Norlith Cleaner could not start: {error}");
            return 1;
        }
    };

    if !instance.is_first_instance() {
        instance.signal_owner();
        return 0;
    }

    let shell = Shell::new(settings_location::default_path());

    // A second launch posts this message to bring the first window forward.
    let instance_cell = RefCell::new(instance);
    let on_ready: Box<dyn Fn(HWND)> = Box::new(move |window| {
        let raw_window = window.0 as isize;
        if let Err(error) = instance_cell.borrow_mut().listen(move || unsafe {
            let target = HWND(raw_window as *mut c_void);
            let _ = PostMessageW(Some(target), WM_APP_BRING_TO_FRONT, WPARAM(0), LPARAM(0));
        }) {
            eprintln!("Norlith Cleaner: the activation listener could not start: {error}");
        }
    });

    let self_check_hook: Option<Box<dyn Fn(&Arc<Shell>, &TrayReport) -> u8>> =
        self_check.map(|folder| {
            let hook: Box<dyn Fn(&Arc<Shell>, &TrayReport) -> u8> =
                Box::new(move |shell: &Arc<Shell>, report: &TrayReport| {
                    run_self_check(
                        shell,
                        &folder,
                        report.created,
                        report.restart,
                        report.setup_failure.as_deref(),
                    )
                });
            hook
        });

    host::run(
        shell,
        PRODUCT_IDENTITY,
        HostOptions {
            rail_capture,
            on_ready: Some(on_ready),
            self_check: self_check_hook,
        },
    )
}

fn run_self_check(
    shell: &Arc<Shell>,
    folder: &Path,
    tray_created: bool,
    tray_restart: Option<bool>,
    tray_setup_failure: Option<&str>,
) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Norlith Cleaner self-check: the folder could not be created: {error}");
        return 2;
    }

    let mut summary = String::new();
    let mut failures = 0u32;

    summary.push_str("Norlith Cleaner self-check\n");
    summary.push_str(&format!("Generated: {}\n", clock::timestamp_line()));

    let restart = match tray_restart {
        None => "not-run",
        Some(true) => "ok",
        Some(false) => "failed",
    };
    summary.push_str(&format!(
        "tray={}\n",
        if tray_created { "added" } else { "unavailable" }
    ));
    summary.push_str(&format!("tray-restart={restart}\n"));
    if let Some(message) = tray_setup_failure {
        summary.push_str(&format!("tray-setup={message}\n"));
    }
    let program = std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    summary.push_str(&format!("program={program}\n"));

    if tray_created && tray_restart != Some(true) {
        summary
            .push_str("problem=tray the icon did not come back after the Explorer-restart message");
        if let Some(message) = tray_setup_failure {
            summary.push_str(&format!(" ({message})"));
        }
        summary.push('\n');
        failures += 1;
    }

    fn capture(
        shell: &Shell,
        folder: &Path,
        name: &str,
        theme: Option<AppTheme>,
        summary: &mut String,
        failures: &mut u32,
    ) {
        let path = folder.join(format!("{name}.png"));
        match render::capture_page_with_theme(
            shell,
            &path,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            theme,
        ) {
            Ok((colours, bytes)) => {
                summary.push_str(&format!(
                    "page={name} width={SELF_CHECK_WIDTH} height={SELF_CHECK_HEIGHT} colours={colours} bytes={bytes}\n"
                ));
                if colours < 8 {
                    summary.push_str(&format!(
                        "problem={name} rendered only {colours} colours at {SELF_CHECK_WIDTH}x{SELF_CHECK_HEIGHT}\n"
                    ));
                    *failures += 1;
                }
            }
            Err(error) => {
                summary.push_str(&format!("problem={name} {error}\n"));
                *failures += 1;
            }
        }
    }

    for (name, page) in [
        ("overview", Page::Overview),
        ("cpu", Page::Cpu),
        ("memory", Page::Memory),
        ("gpu", Page::Gpu),
        ("storage", Page::Storage),
        ("battery", Page::Battery),
        ("cleanup", Page::Cleanup),
        ("activity", Page::Activity),
        ("settings", Page::Settings),
    ] {
        shell.navigate(page);
        tray::pump_for(600);
        capture(shell, folder, name, None, &mut summary, &mut failures);
    }

    shell.navigate(Page::Overview);
    capture(
        shell,
        folder,
        "overview-dark",
        Some(AppTheme::Dark),
        &mut summary,
        &mut failures,
    );
    capture(
        shell,
        folder,
        "overview-amoled",
        Some(AppTheme::Amoled),
        &mut summary,
        &mut failures,
    );

    shell.navigate(Page::Settings);
    capture(
        shell,
        folder,
        "settings-dark",
        Some(AppTheme::Dark),
        &mut summary,
        &mut failures,
    );

    let previous_collapsed = shell.sidebar_collapsed();
    shell.navigate(Page::Overview);
    shell.set_sidebar_collapsed(true);
    capture(
        shell,
        folder,
        "overview-collapsed",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_sidebar_collapsed(previous_collapsed);

    let previous_query = shell.search_query();
    let previous_selection = shell.search_selection();
    shell.navigate(Page::Overview);
    shell.open_search();
    capture(
        shell,
        folder,
        "search-open",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_search_query("memory");
    shell.set_search_selection(0);
    capture(
        shell,
        folder,
        "search-filtered",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_search_query("zzzzzz");
    shell.set_search_selection(0);
    capture(
        shell,
        folder,
        "search-empty",
        None,
        &mut summary,
        &mut failures,
    );
    shell.close_search();
    shell.set_search_query(previous_query);
    shell.set_search_selection(previous_selection);

    let previous_preview = shell.preview_data();
    shell.navigate(Page::Cleanup);
    shell.set_preview_data(true);
    capture(
        shell,
        folder,
        "cleanup-preview",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_preview_data(previous_preview);

    shell.navigate(Page::Settings);
    shell.set_scroll_offset(Page::Settings, 360.0);
    capture(
        shell,
        folder,
        "settings-scrolled",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_scroll_offset(Page::Settings, 0.0);

    if failures == 0 {
        summary.push_str("result=ok\n");
    } else {
        summary.push_str(&format!("result={failures} page(s) failed\n"));
    }

    if let Err(error) = std::fs::write(folder.join("summary.txt"), summary) {
        eprintln!("Norlith Cleaner self-check: the summary could not be written: {error}");
        return 2;
    }

    if failures == 0 {
        0
    } else {
        2
    }
}

fn main() -> ExitCode {
    let code = run();
    ExitCode::from(code)
}
