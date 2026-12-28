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
mod process_audit;
mod profile_backup;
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

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use norlith_core::memory::{MemorySnapshot as CoreMemorySnapshot, MemorySnapshotProvider};
use norlith_core::operations::{
    CleanupCoordinator, CleanupReport, MemoryOperation, MemoryOperationExecutor, OperationOutcome,
};
use norlith_core::rail::{
    RailLayout, RailMetric, RailPanel, RailVariant, RailVisualStyle, RectF, RING_COUNT,
};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use norlith_core::settings::{
    AppTheme, ChartComboStyleSetting, ChartFillDirection, CleanerSettings, ComboLayerStyle,
    IconPack, RailAccent, RailEdge, RailTheme, SettingsLoadResult, SettingsStore,
    SettingsStoreError,
};
use norlith_core::startup::is_supported_windows_build;
use norlith_platform::diagnostics::windows_version;
use norlith_platform::memory::WindowsMemorySnapshotProvider;
use norlith_platform::power::PowerSnapshot;
use norlith_platform::settings_location;
use norlith_platform::single_instance::{SingleInstanceGuard, DEFAULT_NAME as INSTANCE_NAME};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
};

use crate::activity_store::system_time_to_unix_ms;
use crate::history_store::HistoryStore;
use crate::host::{HostIdentity, HostOptions, TrayReport, WM_APP_BRING_TO_FRONT};
use crate::rail::RailIdentity;
use crate::sampler::telemetry::{
    DriveKind, DriveSample, MachineSnapshot, MemorySnapshot as TelemetryMemorySnapshot,
    NetworkAdapterSample, NetworkSnapshot, StorageSnapshot, TelemetryBundle, TelemetryCollector,
};
use crate::state::{AutoStart, Capabilities, Page, Shell};
use crate::tray::TrayIdentity;
use crate::ui::charts::ChartPresentation;
use crate::ui::dialogs::Dialog;
use crate::ui::pages;
use crate::ui::pages::data_chart::{DataChartMode, DataChartSection};
use crate::ui::pages::{ChartMenuKind, ChartMenuState};
use crate::ui::tokens::{MIN_CLIENT_HEIGHT_DIP, MIN_CLIENT_WIDTH_DIP};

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

fn update_root_from_environment() -> Option<PathBuf> {
    let program_data = std::env::var_os("PROGRAMDATA")?;
    norlith_platform::update::update_root_from_programdata(&program_data.to_string_lossy())
}

/// Keeps the recorder service and diagnostic capture modes from starting while
/// an update helper holds the installation lock, so no other process locks the
/// program files being replaced.
fn ensure_update_not_in_progress_for_service() -> Result<(), String> {
    let Some(update_root) = update_root_from_environment() else {
        return Ok(());
    };
    let _ = norlith_platform::update_helper::clear_exited_install_lock(&update_root)?;
    if norlith_platform::update_helper::update_in_progress(&update_root) {
        return Err(
            "An update is being installed, so the recorder service did not start. It will start again on the next boot or manual start."
                .to_string(),
        );
    }
    Ok(())
}

fn ensure_update_not_in_progress_for_launch() -> Result<(), String> {
    let Some(update_root) = update_root_from_environment() else {
        return Ok(());
    };
    let _ = norlith_platform::update_helper::clear_exited_install_lock(&update_root)?;
    if norlith_platform::update_helper::update_in_progress(&update_root) {
        return Err(
            "An update is being installed. Try this launch again once it finishes.".to_string(),
        );
    }
    Ok(())
}

/// Recovers any pending update journal transaction before profile backup or
/// stores open. A manual-recovery outcome stops startup with instructions.
fn ensure_update_recovery() -> Result<(), String> {
    let Some(program_data) = std::env::var_os("PROGRAMDATA") else {
        return Ok(());
    };
    let Some(update_root) =
        norlith_platform::update::update_root_from_programdata(&program_data.to_string_lossy())
    else {
        return Ok(());
    };
    let _ = norlith_platform::update_helper::clear_exited_install_lock(&update_root)?;
    if norlith_platform::update_helper::update_in_progress(&update_root) {
        return Err(
            "An update is already being installed. Start Norlith Cleaner again once it finishes."
                .to_string(),
        );
    }
    let executable = std::env::current_exe()
        .map_err(|error| format!("The running program path could not be checked: {error}"))?;
    let Some(install_dir) = executable.parent() else {
        return Ok(());
    };
    match norlith_platform::update_swap::recover_update(&update_root, install_dir)? {
        norlith_platform::update_swap::RecoveryOutcome::Manual { reason, backup } => {
            let backup_text = backup
                .map(|path| format!("\nProtected backup: {}", path.display()))
                .unwrap_or_default();
            Err(format!(
                "Norlith Cleaner stopped to protect your data while recovering an update.\n\n{reason}{backup_text}"
            ))
        }
        _ => {
            let _ = norlith_platform::update_helper::cleanup_helper_copy(install_dir);
            Ok(())
        }
    }
}

/// Trial-mode validation for a swapped update: back up the old profile,
/// validate the profile stores and initialize the shell without normal writes,
/// then write the private readiness signal for the helper to commit.
fn trial_validate_profile() -> Result<(), String> {
    let settings_path = settings_location::default_path();
    let Some(profile_dir) = settings_path.parent() else {
        return Ok(());
    };
    for name in profile_backup::PROFILE_FILES {
        let path = profile_dir.join(name);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "The profile file '{name}' could not be read: {error}"
                ))
            }
        };
        norlith_core::profile_check::validate_profile_file(name, &bytes)?;
    }
    // A disabled recorder must still have a readable compatible machine log;
    // validation is read-only and never starts the service.
    if let Some(program_data) = std::env::var_os("PROGRAMDATA") {
        if let Some(dir) = norlith_platform::machine_log::machine_log_dir_from_programdata(
            &program_data.to_string_lossy(),
        ) {
            if dir
                .join(norlith_platform::machine_log::MACHINE_LOG_FILE)
                .is_file()
            {
                norlith_platform::machine_log::read_machine_samples(&dir).map_err(|error| {
                    format!("The recorder machine log could not be validated: {error}")
                })?;
            }
        }
    }
    // Constructing the shell loads settings, stores, legacy import and the
    // sign-in state; it does not run cleanup, schedules or ordinary writes.
    let _shell = Shell::new(settings_location::default_path());
    Ok(())
}

fn run_update_trial() -> u8 {
    match run_update_trial_inner() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Norlith Cleaner update trial: {error}");
            1
        }
    }
}

fn run_update_trial_inner() -> Result<(), String> {
    let program_data = std::env::var_os("PROGRAMDATA")
        .ok_or_else(|| "The trial could not find the ProgramData folder.".to_string())?;
    let update_root =
        norlith_platform::update::update_root_from_programdata(&program_data.to_string_lossy())
            .ok_or_else(|| "The trial could not resolve the update folder.".to_string())?;
    let executable = std::env::current_exe()
        .map_err(|error| format!("The trial program path could not be read: {error}"))?;
    let install_dir = executable
        .parent()
        .ok_or_else(|| "The trial has no installation folder.".to_string())?;
    let journal = norlith_platform::update_swap::verify_swapped_update(&update_root, install_dir)?;
    if let Err(error) = ensure_profile_backup() {
        return Err(format!(
            "The profile could not be backed up before the trial: {error}"
        ));
    }
    trial_validate_profile()?;
    let generation = journal
        .profile_generation_before
        .checked_add(1)
        .ok_or_else(|| "The profile generation overflowed.".to_string())?;
    let now = crate::activity_store::system_time_to_unix_ms(SystemTime::now());
    norlith_platform::update_swap::write_readiness_signal(
        &update_root,
        install_dir,
        &journal,
        generation,
        now,
    )?;
    Ok(())
}

/// Copies the local profile files into `backups/` before a new program version
/// opens its stores. A failed copy stops startup rather than risking overwrites.
fn ensure_profile_backup() -> Result<(), String> {
    let settings = settings_location::default_path();
    let Some(profile_dir) = settings.parent() else {
        return Ok(());
    };
    profile_backup::prepare_profile_for_current_version(profile_dir).map(|_| ())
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
    if let Err(error) = ensure_update_recovery() {
        eprintln!("Norlith Cleaner schedule: {error}");
        return 1;
    }
    if let Err(error) = ensure_profile_backup() {
        eprintln!("Norlith Cleaner schedule: {error}");
        return 1;
    }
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
    let settings = CleanerSettings::default_settings();
    let items = settings.rail_items.clone();
    let scene = |theme, variant, style, elapsed_ms, panel, scroll_offset: usize| {
        let scroll_offset = scroll_offset.min(items.len().saturating_sub(RING_COUNT));
        let visible_slots = items.len().min(RING_COUNT);
        let mut values = [None; RING_COUNT];
        let mut cards: [rail_paint::CardMetric; RING_COUNT] =
            std::array::from_fn(|_| readings.cards[0].clone());
        let mut mapped = [RailMetric::Cpu; RING_COUNT];
        let mut trends = [[0.0_f32; rail_paint::TREND_POINTS]; RING_COUNT];
        for slot in 0..visible_slots {
            let metric = items[scroll_offset + slot];
            let index = metric.index();
            mapped[slot] = metric;
            values[slot] = readings.values[index];
            cards[slot] = readings.cards[index].clone();
            let sample = readings.values[index].unwrap_or(0.0);
            trends[slot] = [sample; rail_paint::TREND_POINTS];
        }
        rail_paint::Scene {
            theme,
            look: rail_paint::RailLook::from_settings(&settings),
            variant,
            rail_text_scale_percent: settings.rail_text_scale_percent,
            elapsed_ms,
            entry_fraction: 0.5,
            armed: false,
            panel,
            style,
            values,
            cards,
            items: mapped,
            trends,
            visible_slots,
            item_count: items.len(),
            scroll_offset,
            scroll_progress: 1.0,
            sheet_hover: None,
            music: music.clone(),
        }
    };
    let scene_with_look = |theme,
                           variant,
                           style,
                           elapsed_ms,
                           panel,
                           scroll_offset: usize,
                           look: rail_paint::RailLook| {
        let mut built = scene(theme, variant, style, elapsed_ms, panel, scroll_offset);
        built.look = look;
        built
    };
    let aurora_look = rail_paint::RailLook {
        rail_theme: RailTheme::Aurora,
        gradient_rings: true,
        ..rail_paint::RailLook::default()
    };
    let custom_look = rail_paint::RailLook {
        metric_accents: [
            RailAccent::Mint,
            RailAccent::Cyan,
            RailAccent::Sky,
            RailAccent::Blue,
            RailAccent::Violet,
            RailAccent::Amber,
        ],
        music_accent: RailAccent::Pink,
        settings_accent: RailAccent::Mono,
        ..rail_paint::RailLook::default()
    };
    let work = RectF::new(0.0, 0.0, 1280.0, 720.0);
    let cases = [
        (
            "rail-68-dark",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Ring,
                u64::MAX,
                RailPanel::Card(0),
                0,
            ),
        ),
        (
            "rail-51-dark",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            scene(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Ring,
                u64::MAX,
                RailPanel::Music,
                0,
            ),
        ),
        (
            "rail-51-light",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            scene(
                AppTheme::Light,
                RailVariant::Fade,
                RailVisualStyle::Ring,
                u64::MAX,
                RailPanel::Sheet,
                0,
            ),
        ),
        (
            "rail-balloon-260",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            rail_paint::Scene {
                entry_fraction: 0.25,
                ..scene(
                    AppTheme::Dark,
                    RailVariant::Balloon,
                    RailVisualStyle::Ring,
                    260,
                    RailPanel::None,
                    0,
                )
            },
        ),
        (
            "rail-balloon-540",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Ring,
                540,
                RailPanel::None,
                0,
            ),
        ),
        (
            "rail-slide-110",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            scene(
                AppTheme::Dark,
                RailVariant::Slide,
                RailVisualStyle::Ring,
                110,
                RailPanel::None,
                0,
            ),
        ),
        (
            "rail-glow-140",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            scene(
                AppTheme::Light,
                RailVariant::GlowOnly,
                RailVisualStyle::Ring,
                140,
                RailPanel::None,
                0,
            ),
        ),
        (
            "rail-bar-51",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            scene(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Bar,
                u64::MAX,
                RailPanel::Card(2),
                2,
            ),
        ),
        (
            "rail-graph-34",
            RailLayout::compute(work, 96.0, 34, RailEdge::Left),
            scene(
                AppTheme::Amoled,
                RailVariant::Fade,
                RailVisualStyle::Graph,
                u64::MAX,
                RailPanel::None,
                0,
            ),
        ),
        (
            "rail-gradient-aurora",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene_with_look(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Ring,
                u64::MAX,
                RailPanel::Card(0),
                0,
                aurora_look,
            ),
        ),
        (
            "rail-colors-custom",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            scene_with_look(
                AppTheme::Dark,
                RailVariant::Balloon,
                RailVisualStyle::Ring,
                u64::MAX,
                RailPanel::Card(2),
                0,
                custom_look,
            ),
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

fn sanitized_media_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// `--music-probe <folder>`: waits briefly for a real Windows media session,
/// reports the metadata the rail observes, and renders the music panel using
/// the live session so CI can verify real playback sources and providers.
fn run_music_probe(folder: &Path) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Norlith Cleaner music probe: the folder could not be created: {error}");
        return 2;
    }
    let mut media = crate::media::Media::new();
    let started = std::time::Instant::now();
    let deadline = started + std::time::Duration::from_secs(4);
    loop {
        let _ = media.refresh();
        let info = media.info();
        let ready = info.has_rail_media()
            && (info.has_timeline || started.elapsed() >= std::time::Duration::from_millis(1500));
        if ready || std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    let info = media.info().clone();
    let mut sampler = crate::sampler::Sampler::new();
    let _ = sampler.sample();
    std::thread::sleep(std::time::Duration::from_millis(250));
    let readings = sampler.sample();
    let settings = CleanerSettings::default_settings();
    let items = settings.rail_items.clone();
    let visible_slots = items.len().min(RING_COUNT);
    let mut values = [None; RING_COUNT];
    let mut cards: [rail_paint::CardMetric; RING_COUNT] =
        std::array::from_fn(|_| readings.cards[0].clone());
    let mut mapped = [RailMetric::Cpu; RING_COUNT];
    let mut trends = [[0.0_f32; rail_paint::TREND_POINTS]; RING_COUNT];
    for slot in 0..visible_slots {
        let metric = items[slot];
        let index = metric.index();
        mapped[slot] = metric;
        values[slot] = readings.values[index];
        cards[slot] = readings.cards[index].clone();
        let sample = readings.values[index].unwrap_or(0.0);
        trends[slot] = [sample; rail_paint::TREND_POINTS];
    }
    let work = RectF::new(0.0, 0.0, 1280.0, 720.0);
    let layout = RailLayout::compute(work, 96.0, 51, RailEdge::Right);
    let scene = rail_paint::Scene {
        theme: AppTheme::Dark,
        look: rail_paint::RailLook::from_settings(&settings),
        variant: RailVariant::Balloon,
        rail_text_scale_percent: settings.rail_text_scale_percent,
        elapsed_ms: u64::MAX,
        entry_fraction: 0.5,
        armed: false,
        panel: RailPanel::Music,
        style: RailVisualStyle::Ring,
        values,
        cards,
        items: mapped,
        trends,
        visible_slots,
        item_count: items.len(),
        scroll_offset: 0,
        scroll_progress: 1.0,
        sheet_hover: None,
        music: info.clone(),
    };
    let image_path = folder.join("music-panel.png");
    let capture = render::capture_rail(&layout, &scene, &image_path, 1280, 720);

    // With auto-hide enabled (the product default), the music disc is present
    // only while a real media session is actively playing. The layout uses the
    // product's own `music_disc_visible` decision, not a hardcoded flag, so CI
    // exercises the same path the live rail uses.
    let rail_media_visible = info.has_rail_media();
    let disc_visible = crate::rail::music_disc_visible(&settings, &info);
    let auto_layout =
        RailLayout::compute_at_with_music(work, 96.0, 51, RailEdge::Right, 50, disc_visible);
    let mut auto_scene = scene;
    auto_scene.panel = RailPanel::None;
    let auto_path = folder.join("rail-auto-hide.png");
    let auto_capture = render::capture_rail(&auto_layout, &auto_scene, &auto_path, 1280, 720);

    println!("music-session={}", info.has_session);
    println!("music-playing={}", info.playing);
    println!("music-app={}", sanitized_media_line(&info.app));
    println!("music-title={}", sanitized_media_line(&info.title));
    println!("music-artist={}", sanitized_media_line(&info.artist));
    println!("music-album={}", sanitized_media_line(&info.album));
    println!("music-timeline={}", info.has_timeline);
    println!("music-elapsed={}", sanitized_media_line(&info.elapsed));
    println!("music-total={}", sanitized_media_line(&info.total));
    println!("music-position={:.3}", info.position);
    println!("music-rail-visible={rail_media_visible}");
    println!("music-autohide-setting={}", settings.rail_music_autohide);
    println!("music-disc-visible={}", auto_layout.music_visible);
    match (capture, auto_capture) {
        (Ok((colours, bytes)), Ok((hide_colours, hide_bytes))) => {
            println!("music-panel=ok colours={colours} bytes={bytes}");
            println!("music-auto-hide-panel=ok colours={hide_colours} bytes={hide_bytes}");
            0
        }
        (Err(error), _) => {
            eprintln!("Norlith Cleaner music probe: the panel render failed: {error}");
            2
        }
        (_, Err(error)) => {
            eprintln!("Norlith Cleaner music probe: the auto-hide rail render failed: {error}");
            2
        }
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
        .any(|argument| argument == "--update-helper")
    {
        let Some(pid_text) = named_value(&arguments, "--update-helper") else {
            eprintln!("Norlith Cleaner update helper: --update-helper needs a parent process id.");
            return 2;
        };
        let Ok(parent_pid) = pid_text.parse::<u32>() else {
            eprintln!("Norlith Cleaner update helper: the parent process id is invalid.");
            return 2;
        };
        return match norlith_platform::update_helper::run_update_helper(parent_pid) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("Norlith Cleaner update helper: {error}");
                1
            }
        };
    }
    if arguments
        .iter()
        .any(|argument| argument == "--update-trial")
    {
        return run_update_trial();
    }
    if norlith_platform::service_host::is_service_launch(&arguments) {
        if let Err(error) = ensure_update_not_in_progress_for_service() {
            eprintln!("Norlith Cleaner recorder: {error}");
            return 1;
        }
        return match norlith_platform::service_host::run_service_host() {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("{error}");
                1
            }
        };
    }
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
        if let Err(error) = ensure_update_not_in_progress_for_launch() {
            eprintln!("Norlith Cleaner rail render: {error}");
            return 1;
        }
        return run_rail_render(&folder);
    }
    if let Some(folder) = named_folder(&arguments, "--music-probe") {
        if let Err(error) = ensure_update_not_in_progress_for_launch() {
            eprintln!("Norlith Cleaner music probe: {error}");
            return 1;
        }
        return run_music_probe(&folder);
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

    if let Err(error) = ensure_update_recovery() {
        unsafe {
            let message: Vec<u16> = error.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = MessageBoxW(
                None,
                PCWSTR(message.as_ptr()),
                w!("Norlith Cleaner"),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
        return 1;
    }

    if let Err(error) = ensure_profile_backup() {
        unsafe {
            let message: Vec<u16> = format!(
                "Norlith Cleaner could not back up the local profile before starting this version, so it stopped to protect your data.\n\n{error}"
            )
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
            let _ = MessageBoxW(
                None,
                PCWSTR(message.as_ptr()),
                w!("Norlith Cleaner"),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
        return 1;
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

struct CaptureSettingsStore {
    current: Mutex<CleanerSettings>,
}

impl CaptureSettingsStore {
    fn new(settings: CleanerSettings) -> Self {
        Self {
            current: Mutex::new(settings),
        }
    }
}

impl SettingsStore for CaptureSettingsStore {
    fn load(&self) -> SettingsLoadResult {
        SettingsLoadResult {
            settings: self.current.lock().unwrap().clone(),
            warning: None,
        }
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        *self.current.lock().unwrap() = settings.clone();
        Ok(())
    }
}

struct CaptureExecutor;

impl MemoryOperationExecutor for CaptureExecutor {
    fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
        OperationOutcome::failure(operation, 0, "The capture shell runs no memory operations.")
    }
}

fn capture_shell(folder: &Path, settings: CleanerSettings) -> Arc<Shell> {
    let settings_path = folder.join(".capture-state").join("settings.json");
    let snapshots: Arc<dyn MemorySnapshotProvider> = Arc::new(WindowsMemorySnapshotProvider::new());
    Shell::with_capabilities(Capabilities {
        settings_path,
        store: Box::new(CaptureSettingsStore::new(settings)),
        snapshots,
        executor: Arc::new(CaptureExecutor),
        auto_start: AutoStart::Unavailable(
            "The capture shell does not read or change a sign-in task.".to_string(),
        ),
        import_preview: None,
        cleanup_refusal: None,
        import_refusal: Some(
            "The capture shell does not read or import legacy settings.".to_string(),
        ),
        native_protected_cleanup: false,
    })
}

fn capture_bundle() -> TelemetryBundle {
    let total = 16 * 1024 * 1024 * 1024u64;
    let available = total / 10;
    let disk_total = 512 * 1024 * 1024 * 1024u64;
    let disk_free = disk_total / 25;
    let snapshot = MachineSnapshot {
        captured_at_unix: 100,
        memory: TelemetryMemorySnapshot {
            total_bytes: Some(total),
            used_bytes: Some(total - available),
            available_bytes: Some(available),
            ..Default::default()
        },
        storage: StorageSnapshot {
            drives: Some(vec![DriveSample {
                letter: "C:".to_string(),
                kind: DriveKind::Fixed,
                total_bytes: Some(disk_total),
                free_bytes: Some(disk_free),
                used_bytes: Some(disk_total - disk_free),
                error: None,
            }]),
            physical_disks: Some(vec![crate::sampler::telemetry::PhysicalDiskSample {
                disk_number: 0,
                model: "YMTC PC300-512GB-D".to_string(),
                bus_type: "NVMe".to_string(),
                size_bytes: disk_total,
                health_percent: Some(70.0),
                temperature_celsius: Some(38.0),
                health_reason: None,
                temperature_reason: None,
                error: None,
            }]),
            volume_disks: Some(vec![crate::sampler::telemetry::VolumeDiskSample {
                letter: Some('C'),
                disk_number: 0,
            }]),
            ..Default::default()
        },
        network: NetworkSnapshot {
            adapters: Some(vec![
                NetworkAdapterSample {
                    id: 1,
                    alias: "Wi-Fi".to_string(),
                    description: "Intel(R) Wi-Fi 6E AX211 160MHz".to_string(),
                    oper_up: true,
                    connected: true,
                    receive_link_speed_bps: 520_000_000,
                    transmit_link_speed_bps: 520_000_000,
                    receive_rate_bytes_per_second: Some(1_250_000.0),
                    transmit_rate_bytes_per_second: Some(180_000.0),
                    received_bytes_total: 84_000_000,
                    sent_bytes_total: 12_000_000,
                },
                NetworkAdapterSample {
                    id: 2,
                    alias: "Bluetooth".to_string(),
                    description: "Bluetooth Device (Personal Area Network)".to_string(),
                    ..Default::default()
                },
            ]),
            error: None,
        },
        power: PowerSnapshot {
            ac_online: Some(false),
            battery_present: Some(true),
            charging: Some(false),
            percent: Some(12.0),
            rate_watts: Some(10.0),
            remaining_seconds: Some(3600.0),
            full_charge_capacity_mwh: Some(49_000.0),
            design_capacity_mwh: Some(70_000.0),
            cycle_count: Some(145.0),
            error: None,
        },
        ..Default::default()
    };
    TelemetryCollector::new().update(snapshot, 100)
}

fn capture_report() -> CleanupReport {
    let started = SystemTime::UNIX_EPOCH + Duration::from_secs(1_760_000_000);
    let finished = started + Duration::from_millis(620);
    let total = 16 * 1024 * 1024 * 1024u64;
    let before_available = total / 4;
    let after_available = before_available + total / 8;
    let operations = [
        MemoryOperation::StandbyList,
        MemoryOperation::WorkingSets,
        MemoryOperation::CombinedPageList,
    ];
    let mut outcomes = Vec::new();
    for (index, operation) in operations.into_iter().enumerate() {
        let mut outcome = if index == 2 {
            OperationOutcome::failure(operation, 5, "Access is denied.")
        } else {
            OperationOutcome::success(operation)
        };
        outcome.duration = Duration::from_millis(180 + index as u64 * 70);
        outcomes.push(outcome);
    }
    CleanupReport {
        before: CoreMemorySnapshot {
            total_physical_bytes: total,
            available_physical_bytes: before_available,
            commit_limit_bytes: total * 3 / 2,
            commit_charge_bytes: total * 3 / 4,
            captured_at: started,
        },
        after: CoreMemorySnapshot {
            total_physical_bytes: total,
            available_physical_bytes: after_available,
            commit_limit_bytes: total * 3 / 2,
            commit_charge_bytes: total / 2,
            captured_at: finished,
        },
        outcomes,
        started_at: started,
        finished_at: finished,
    }
}

fn capture_usage_archive() -> norlith_core::usage::UsageStore {
    use norlith_core::usage::{BatterySessionKind, UsageStore};
    let day_ms = 86_400_000_i64;
    let day_one = 1_760_000_000_000_i64 / day_ms * day_ms;
    let day_two = day_one + day_ms;
    let mut archive = UsageStore::new(day_one);
    let day_one_apps: [(&str, &str, i64, u64, u64, u64); 5] = [
        (
            "C:\\Apps\\Browser.exe",
            "Browser",
            9,
            900_000,
            640 * 1024 * 1024,
            52_000,
        ),
        (
            "C:\\Apps\\Editor.exe",
            "Editor",
            10,
            720_000,
            320 * 1024 * 1024,
            31_000,
        ),
        (
            "C:\\Apps\\Terminal.exe",
            "Terminal",
            11,
            540_000,
            96 * 1024 * 1024,
            12_000,
        ),
        (
            "C:\\Apps\\Music.exe",
            "Music",
            12,
            360_000,
            210 * 1024 * 1024,
            8_000,
        ),
        (
            "C:\\Apps\\Notes.exe",
            "Notes",
            13,
            180_000,
            72 * 1024 * 1024,
            4_000,
        ),
    ];
    for (path, name, hour, duration, memory, cpu) in day_one_apps {
        let start = day_one + hour * 3_600_000;
        let _ = archive.record_foreground_sample(path, name, start, duration, true);
        let _ = archive.record_memory_sample(path, start, memory);
        let _ = archive.record_memory_sample(path, start + 1_000, memory / 2);
        let _ = archive.record_cpu_sample(path, start + 500, cpu);
        let _ = archive.finish_foreground_session(start + duration as i64);
    }
    let day_two_apps: [(&str, &str, i64, u64, u64, u64); 2] = [
        (
            "C:\\Apps\\Browser.exe",
            "Browser",
            10,
            1_200_000,
            700 * 1024 * 1024,
            64_000,
        ),
        (
            "C:\\Apps\\Editor.exe",
            "Editor",
            11,
            600_000,
            300 * 1024 * 1024,
            26_000,
        ),
    ];
    for (path, name, hour, duration, memory, cpu) in day_two_apps {
        let start = day_two + hour * 3_600_000;
        let _ = archive.record_foreground_sample(path, name, start, duration, true);
        let _ = archive.record_memory_sample(path, start, memory);
        let _ = archive.record_cpu_sample(path, start + 500, cpu);
        let _ = archive.finish_foreground_session(start + duration as i64);
    }
    let battery_start = day_one + 8 * 3_600_000;
    let _ = archive.record_battery_sample(
        battery_start,
        BatterySessionKind::Discharging,
        Some(92.0),
        Some(48_000.0),
        Some(6.4),
    );
    let _ = archive.record_battery_sample(
        battery_start + 1_800_000,
        BatterySessionKind::Discharging,
        Some(78.0),
        Some(48_000.0),
        Some(6.0),
    );
    let _ = archive.finish_battery_session(
        battery_start + 1_800_000,
        Some(78.0),
        Some(48_000.0),
        Some(6.0),
    );
    let charging_start = day_two + 14 * 3_600_000;
    let _ = archive.record_battery_sample(
        charging_start,
        BatterySessionKind::Charging,
        Some(35.0),
        Some(48_000.0),
        Some(22.0),
    );
    let _ = archive.record_battery_sample(
        charging_start + 1_200_000,
        BatterySessionKind::Charging,
        Some(50.0),
        Some(48_000.0),
        Some(19.0),
    );
    let _ = archive.finish_battery_session(
        charging_start + 1_200_000,
        Some(50.0),
        Some(48_000.0),
        Some(19.0),
    );
    archive
}

fn capture_history_store() -> HistoryStore {
    let day_ms = 86_400_000_i64;
    let day_one = 1_760_000_000_000_i64 / day_ms * day_ms;
    let day_two = day_one + day_ms;
    let mut store = HistoryStore::new_in_memory();
    let metrics = [
        ("cpu.total", "%", [18.0, 27.5, 41.0]),
        ("memory.used", "GB", [8.0, 11.0, 14.0]),
        ("gpu.temp", "C", [48.0, 55.0, 62.0]),
        ("disk.read", "MB/s", [3.0, 9.5, 16.0]),
        ("battery.rate", "W", [12.0, 18.0, 24.0]),
    ];
    for (index, (metric, unit, values)) in metrics.into_iter().enumerate() {
        for (slot, value) in values.into_iter().enumerate() {
            let day = if slot == 2 { day_two } else { day_one };
            let at = day + (8 + slot as i64 * 2) * 3_600_000 + index as i64 * 60_000;
            let _ = store.record_live(at, metric, unit, value);
        }
    }
    store
}

fn record_capture_chart_sample(store: &mut HistoryStore, at: i64, chart_start: i64) {
    let elapsed = (at - chart_start).rem_euclid(3_600) as f64;
    let wave = if elapsed <= 1_800.0 {
        elapsed / 1_800.0
    } else {
        (3_600.0 - elapsed) / 1_800.0
    };
    let total = 20.0 + 46.0 * wave;
    let kernel = 6.0 + 14.0 * wave;
    let user = total - kernel;
    let _ = store.record_live(at * 1_000, "cpu.total", "percent", total);
    let _ = store.record_live(at * 1_000, "cpu.kernel", "percent", kernel);
    let _ = store.record_live(at * 1_000, "cpu.user", "percent", user);
}

/// Deterministic six-hour Live CPU history ending at a fixed day boundary, with
/// dense raw samples in the final two-minute bucket for drill-down captures.
fn capture_chart_history() -> (HistoryStore, i64, i64) {
    let day_seconds = 86_400_i64;
    let base = 1_760_000_000_000_i64 / (day_seconds * 1000) * day_seconds;
    let chart_start = base + 18 * 3_600;
    let chart_end = base + 24 * 3_600;
    let mut store = HistoryStore::new_in_memory();
    let last_minute = chart_start + 358 * 60;
    for minute in 0..=358_i64 {
        record_capture_chart_sample(&mut store, chart_start + minute * 60, chart_start);
    }
    for offset in [15_i64, 30, 45, 60, 75, 90, 105, 119] {
        record_capture_chart_sample(&mut store, last_minute + offset, chart_start);
    }
    (store, chart_start, chart_end)
}

fn capture_activity_report(index: u64) -> CleanupReport {
    let mut report = capture_report();
    let started = SystemTime::UNIX_EPOCH + Duration::from_secs(1_760_000_000 + index * 3_600);
    let finished = started + Duration::from_millis(620);
    let delta = 512 * 1024 * 1024_u64 * (index + 1);
    report.started_at = started;
    report.finished_at = finished;
    report.before.captured_at = started;
    report.after.captured_at = finished;
    report.before.available_physical_bytes =
        report.before.available_physical_bytes.saturating_sub(delta);
    report.after.available_physical_bytes =
        report.before.available_physical_bytes.saturating_add(delta);
    report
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

    fn capture_with(
        shell: &Shell,
        folder: &Path,
        name: &str,
        width: u32,
        height: u32,
        options: render::CaptureOptions,
        summary: &mut String,
        failures: &mut u32,
    ) {
        let path = folder.join(format!("{name}.png"));
        match render::capture_page_with_options(shell, &path, width, height, options) {
            Ok((colours, bytes)) => {
                summary.push_str(&format!(
                    "page={name} width={width} height={height} colours={colours} bytes={bytes}\n"
                ));
                if colours < 8 {
                    summary.push_str(&format!(
                        "problem={name} rendered only {colours} colours at {width}x{height}\n"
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

    fn capture(
        shell: &Shell,
        folder: &Path,
        name: &str,
        theme: Option<AppTheme>,
        summary: &mut String,
        failures: &mut u32,
    ) {
        let options = render::CaptureOptions {
            theme,
            ..render::CaptureOptions::default()
        };
        capture_with(
            shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            options,
            summary,
            failures,
        );
    }

    for (name, page) in [
        ("overview", Page::Overview),
        ("cpu", Page::Cpu),
        ("memory", Page::Memory),
        ("gpu", Page::Gpu),
        ("npu", Page::Npu),
        ("storage", Page::Storage),
        ("battery", Page::Battery),
        ("network", Page::Network),
        ("usage", Page::Usage),
        ("cleanup", Page::Cleanup),
        ("schedule", Page::Schedule),
        ("activity", Page::Activity),
        ("settings", Page::Settings),
        ("about", Page::About),
    ] {
        shell.navigate(page);
        tray::pump_for(600);
        capture(shell, folder, name, None, &mut summary, &mut failures);
    }

    for (theme_name, theme) in [("dark", AppTheme::Dark), ("amoled", AppTheme::Amoled)] {
        for (name, page) in [
            ("overview", Page::Overview),
            ("cpu", Page::Cpu),
            ("memory", Page::Memory),
            ("gpu", Page::Gpu),
            ("npu", Page::Npu),
            ("storage", Page::Storage),
            ("battery", Page::Battery),
            ("network", Page::Network),
            ("usage", Page::Usage),
            ("cleanup", Page::Cleanup),
            ("schedule", Page::Schedule),
            ("activity", Page::Activity),
            ("settings", Page::Settings),
            ("about", Page::About),
        ] {
            shell.navigate(page);
            tray::pump_for(600);
            let capture_name = format!("{name}-{theme_name}");
            capture(
                shell,
                folder,
                &capture_name,
                Some(theme),
                &mut summary,
                &mut failures,
            );
        }
    }

    shell.navigate(Page::Overview);
    for (name, width, height) in [
        (
            "overview-min-window",
            MIN_CLIENT_WIDTH_DIP as u32,
            MIN_CLIENT_HEIGHT_DIP as u32,
        ),
        ("overview-wide-window", 1280, 800),
    ] {
        capture_with(
            shell,
            folder,
            name,
            width,
            height,
            render::CaptureOptions::default(),
            &mut summary,
            &mut failures,
        );
    }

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
    shell.set_search_selection(1);
    capture(
        shell,
        folder,
        "search-selected",
        None,
        &mut summary,
        &mut failures,
    );
    shell.set_search_query("export");
    shell.set_search_selection(0);
    capture(
        shell,
        folder,
        "search-actions",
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

    shell.navigate(Page::Overview);
    shell.set_preview_data(true);
    for (name, range) in [
        ("overview-1w-preview", norlith_core::metrics::Range::Week),
        ("overview-1m-preview", norlith_core::metrics::Range::Month),
        (
            "overview-all-preview",
            norlith_core::metrics::Range::Lifetime,
        ),
    ] {
        let mut view = pages::PageViewState::default();
        view.set_range(Page::Overview, range);
        capture_with(
            shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                view: Some(view),
                scroll_offset: Some(220.0),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }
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

    let settings_viewport = ui::content_viewport(&ui::shell_layout(
        SELF_CHECK_WIDTH as f32,
        SELF_CHECK_HEIGHT as f32,
        false,
    ));
    let settings_content_width = pages::page_content_width(settings_viewport);
    let appearance_layout = pages::settings::layout_for_state_selected(
        settings_content_width,
        0,
        true,
        pages::settings::SettingsSection::Appearance,
    );
    let rail_layout = pages::settings::layout_for_state_selected(
        settings_content_width,
        0,
        true,
        pages::settings::SettingsSection::Rail,
    );
    let alerts_scroll = 0.0;
    let schedule_scroll = 0.0;
    let rail_scroll = (rail_layout.rail_preview.top - 70.0).max(0.0);
    let bundle = capture_bundle();
    let charts_scroll = 0.0;
    for (name, theme) in [
        ("settings-charts", None),
        ("settings-charts-dark", Some(AppTheme::Dark)),
        ("settings-charts-amoled", Some(AppTheme::Amoled)),
    ] {
        let chart_shell = capture_shell(folder, CleanerSettings::default_settings());
        chart_shell.navigate(Page::Settings);
        chart_shell.select_settings_section(pages::settings::SettingsSection::Charts);
        capture_with(
            &chart_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                theme,
                telemetry: Some(bundle.clone()),
                scroll_offset: Some(charts_scroll),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }
    let fill_right_shell = capture_shell(folder, CleanerSettings::default_settings());
    fill_right_shell.navigate(Page::Settings);
    fill_right_shell.select_settings_section(pages::settings::SettingsSection::Charts);
    fill_right_shell.set_chart_fill_direction(ChartFillDirection::FromRight);
    capture_with(
        &fill_right_shell,
        folder,
        "settings-charts-from-right",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(charts_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    let mut large_text_settings = CleanerSettings::default_settings();
    large_text_settings.app_ui_scale_percent = 125;
    large_text_settings.app_text_scale_percent = 125;
    let large_text_shell = capture_shell(folder, large_text_settings);
    large_text_shell.navigate(Page::Settings);
    large_text_shell.select_settings_section(pages::settings::SettingsSection::Charts);
    capture_with(
        &large_text_shell,
        folder,
        "settings-charts-narrow-large-text",
        MIN_CLIENT_WIDTH_DIP as u32,
        900,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(charts_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let insufficient_shell = capture_shell(folder, CleanerSettings::default_settings());
    insufficient_shell.navigate(Page::Overview);
    let mut insufficient_view = pages::PageViewState::default();
    insufficient_view.set_range(Page::Overview, norlith_core::metrics::Range::Month);
    capture_with(
        &insufficient_shell,
        folder,
        "overview-1m-insufficient",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            view: Some(insufficient_view),
            scroll_offset: Some(220.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let cleanup_shell = capture_shell(folder, CleanerSettings::default_settings());
    cleanup_shell.navigate(Page::Cleanup);
    capture_with(
        &cleanup_shell,
        folder,
        "cleanup-idle",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(0.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    cleanup_shell.capture_set_running(true);
    capture_with(
        &cleanup_shell,
        folder,
        "cleanup-running",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(0.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    cleanup_shell.capture_set_running(false);
    cleanup_shell.capture_set_last_run(Some(capture_report()));
    capture_with(
        &cleanup_shell,
        folder,
        "cleanup-result",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(1_000_000.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut alert_settings = CleanerSettings::default_settings();
    alert_settings.health_alerts.enabled = true;
    alert_settings.health_alerts.tray_notifications = true;
    let alerts_shell = capture_shell(folder, alert_settings.clone());
    alerts_shell.navigate(Page::Settings);
    alerts_shell.select_settings_section(pages::settings::SettingsSection::Alerts);
    alerts_shell.evaluate_alerts(&bundle, 0, 12 * 60);
    capture_with(
        &alerts_shell,
        folder,
        "settings-alerts",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(alerts_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    let mut quiet_settings = alert_settings;
    quiet_settings.health_alerts.quiet_mode_manual = true;
    let quiet_shell = capture_shell(folder, quiet_settings);
    quiet_shell.navigate(Page::Settings);
    quiet_shell.select_settings_section(pages::settings::SettingsSection::Alerts);
    quiet_shell.evaluate_alerts(&bundle, 0, 12 * 60);
    capture_with(
        &quiet_shell,
        folder,
        "settings-quiet",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(alerts_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut schedule_settings = CleanerSettings::default_settings();
    let mut schedule = CleanupSchedule::new(
        "schedule-1",
        "Workstation cleanup",
        ScheduleTrigger::Interval { minutes: 60 },
        schedule_settings.operations.clone(),
    );
    schedule.enabled = true;
    schedule.protected_process_names = vec!["explorer.exe".to_string()];
    schedule_settings.schedules.push(schedule);
    let schedule_shell = capture_shell(folder, schedule_settings);
    schedule_shell.navigate(Page::Settings);
    schedule_shell.select_settings_section(pages::settings::SettingsSection::Schedule);
    schedule_shell.set_schedule_selection(0);
    capture_with(
        &schedule_shell,
        folder,
        "settings-schedule",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(schedule_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    let data_shell = capture_shell(folder, CleanerSettings::default_settings());
    data_shell.navigate(Page::Settings);
    data_shell.select_settings_section(pages::settings::SettingsSection::Data);
    capture_with(
        &data_shell,
        folder,
        "settings-data",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(0.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    capture_with(
        &schedule_shell,
        folder,
        "settings-rail-preview",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(rail_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut themed_settings = CleanerSettings::default_settings();
    themed_settings.rail_theme = RailTheme::Aurora;
    themed_settings.rail_gradient_rings = true;
    themed_settings.rail_metric_accents = [
        RailAccent::Mint,
        RailAccent::Cyan,
        RailAccent::Sky,
        RailAccent::Blue,
        RailAccent::Violet,
        RailAccent::Amber,
    ];
    themed_settings.rail_music_accent = RailAccent::Pink;
    themed_settings.rail_settings_accent = RailAccent::Mono;
    let themed_shell = capture_shell(folder, themed_settings);
    themed_shell.navigate(Page::Settings);
    themed_shell.select_settings_section(pages::settings::SettingsSection::Rail);
    capture_with(
        &themed_shell,
        folder,
        "settings-rail-custom",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some((rail_layout.rail_accent_rows[0].label.top - 150.0).max(0.0)),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    capture_with(
        &themed_shell,
        folder,
        "settings-rail-themed",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(rail_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    schedule_shell.select_settings_section(pages::settings::SettingsSection::Rail);
    capture_with(
        &schedule_shell,
        folder,
        "settings-rail-themes",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some((rail_layout.rail_theme_row.label.top - 130.0).max(0.0)),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    let mut gradient_settings = CleanerSettings::default_settings();
    gradient_settings.rail_theme = RailTheme::Aurora;
    gradient_settings.rail_gradient_rings = true;
    let gradient_shell = capture_shell(folder, gradient_settings);
    gradient_shell.navigate(Page::Settings);
    gradient_shell.select_settings_section(pages::settings::SettingsSection::Rail);
    capture_with(
        &gradient_shell,
        folder,
        "settings-rail-gradient",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(rail_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    schedule_shell.navigate(Page::Schedule);
    schedule_shell.set_schedule_selection(0);
    let _ = schedule_shell.open_schedule_draft_new();
    capture_with(
        &schedule_shell,
        folder,
        "schedule-add-popup",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(0.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    schedule_shell.cancel_schedule_draft();
    let _ = schedule_shell.open_schedule_draft_existing(0);
    capture_with(
        &schedule_shell,
        folder,
        "schedule-edit-popup",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(0.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );
    schedule_shell.cancel_schedule_draft();

    let icon_pack_scroll = 0.0;
    for (name, pack) in [
        ("settings-icons-lucide", IconPack::Lucide),
        ("settings-icons-tabler", IconPack::Tabler),
        ("settings-icons-classic", IconPack::Classic),
    ] {
        let mut icon_settings = CleanerSettings::default_settings();
        icon_settings.icon_pack = pack;
        let icon_shell = capture_shell(folder, icon_settings);
        icon_shell.navigate(Page::Settings);
        icon_shell.select_settings_section(pages::settings::SettingsSection::Appearance);
        capture_with(
            &icon_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                scroll_offset: Some(icon_pack_scroll),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }

    let scales_scroll = (appearance_layout.app_ui_scale_row.row.top
        - appearance_layout.appearance_card.top)
        .max(0.0);
    let scales_shell = capture_shell(folder, CleanerSettings::default_settings());
    scales_shell.navigate(Page::Settings);
    scales_shell.select_settings_section(pages::settings::SettingsSection::Appearance);
    capture_with(
        &scales_shell,
        folder,
        "settings-scales",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(scales_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut scaled_settings = CleanerSettings::default_settings();
    scaled_settings.app_ui_scale_percent = 125;
    scaled_settings.app_text_scale_percent = 125;
    let scaled_shell = capture_shell(folder, scaled_settings);
    scaled_shell.navigate(Page::Overview);
    capture_with(
        &scaled_shell,
        folder,
        "overview-ui-scale-125",
        1280,
        800,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut rail_text_settings = CleanerSettings::default_settings();
    rail_text_settings.rail_text_scale_percent = 140;
    let rail_text_shell = capture_shell(folder, rail_text_settings);
    rail_text_shell.navigate(Page::Settings);
    rail_text_shell.select_settings_section(pages::settings::SettingsSection::Rail);
    capture_with(
        &rail_text_shell,
        folder,
        "settings-rail-preview-text-140",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(rail_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let _ = std::fs::create_dir_all(folder.join(".capture-state"));
    let mut usage_settings = CleanerSettings::default_settings();
    let mut usage_schedule = CleanupSchedule::new(
        "schedule-1",
        "Workstation cleanup",
        ScheduleTrigger::Interval { minutes: 60 },
        usage_settings.operations.clone(),
    );
    usage_schedule.enabled = true;
    usage_schedule.protected_process_names = vec!["explorer.exe".to_string()];
    usage_settings.schedules.push(usage_schedule);
    let usage_shell = capture_shell(folder, usage_settings);
    usage_shell.set_usage_archive(capture_usage_archive());
    for index in 0..3u64 {
        let report = capture_activity_report(index);
        let finished_ms = 1_760_000_000_000_u64 + index * 3_600_000 + 620;
        let _ = usage_shell.record_scheduled_report(
            &report,
            "schedule-1",
            "Workstation cleanup",
            finished_ms,
        );
    }
    usage_shell.set_data_chart_mode(DataChartSection::UsageTopApps, DataChartMode::Line);
    usage_shell.set_data_chart_mode(DataChartSection::UsageMetrics, DataChartMode::Line);
    usage_shell.set_data_chart_mode(DataChartSection::UsageActivity, DataChartMode::Dotted);
    usage_shell.set_data_chart_mode(DataChartSection::ActivityCleanupRuns, DataChartMode::Line);

    let usage_history = capture_history_store();
    let measure_tokens = ui::tokens::for_settings(
        &usage_shell.current_settings(),
        crate::theme::system_is_light(),
    );
    let measure_width = SELF_CHECK_WIDTH as f32;
    let measure_height = SELF_CHECK_HEIGHT as f32;
    let measure_layout = ui::shell_layout(measure_width, measure_height, false);
    let measure_viewport = ui::content_viewport(&measure_layout);
    let measure_motion = crate::ui::motion::MotionState::new(true);
    let measure_view = pages::PageViewState::default();
    let measure_context = pages::PageContext {
        page: Page::Usage,
        shell: usage_shell.as_ref(),
        telemetry: &bundle,
        previous_telemetry: None,
        value_tween: 1.0,
        history: &usage_history,
        tokens: &measure_tokens,
        layout: &measure_layout,
        viewport: measure_viewport,
        viewport_width: measure_viewport.right - measure_viewport.left,
        viewport_height: measure_viewport.bottom - measure_viewport.top,
        content_width: pages::page_content_width(measure_viewport),
        scroll_offset: 0.0,
        motion: &measure_motion,
        now_ms: 0,
        hover: None,
        mouse: None,
        pressed_action: None,
        focused: None,
        view: &measure_view,
    };
    let usage_layout = pages::usage_history::layout(&measure_context);
    let activity_context = pages::PageContext {
        page: Page::Activity,
        ..measure_context
    };
    let activity_layout = pages::activity::layout(&activity_context);

    usage_shell.navigate(Page::Usage);
    for (name, top) in [
        ("usage-top-apps-line", usage_layout.apps_card.top),
        ("usage-metrics-percent", usage_layout.metrics_card.top),
        ("usage-cleanup-runs-chart", usage_layout.activity_card.top),
    ] {
        capture_with(
            &usage_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                history: Some(usage_history.clone()),
                scroll_offset: Some((top - 12.0).max(0.0)),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }
    usage_shell.navigate(Page::Activity);
    capture_with(
        &usage_shell,
        folder,
        "activity-cleanup-chart",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(usage_history.clone()),
            scroll_offset: Some((activity_layout.history_card.top - 12.0).max(0.0)),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    shell.navigate(Page::Overview);
    capture_with(
        shell,
        folder,
        "overview-wide",
        1060,
        720,
        render::CaptureOptions::default(),
        &mut summary,
        &mut failures,
    );

    shell.navigate(Page::Activity);
    let export_dialog = Dialog::export(
        "Export report?",
        "Choose a local file with the Windows Save dialog. Nothing is uploaded.",
        [
            "Range: Today".to_string(),
            "Format: CSV".to_string(),
            "Local cleanup runs and stored history samples are exported.".to_string(),
        ],
    );
    capture_with(
        shell,
        folder,
        "export-dialog",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            dialog: Some(export_dialog),
            focused: Some(crate::ui::dialogs::DIALOG_CONFIRM_ID),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    shell.navigate(Page::Settings);
    for (name, offset) in [
        ("settings-top", 0.0),
        ("settings-middle", 360.0),
        ("settings-bottom", 1_000_000.0),
    ] {
        capture_with(
            shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                scroll_offset: Some(offset),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }

    let (chart_history, chart_start, chart_newest) = capture_chart_history();
    let mut overview_chart_view = pages::PageViewState::default();
    overview_chart_view.set_range(Page::Overview, norlith_core::metrics::Range::Live);
    let _ = overview_chart_view.set_live_window_seconds(Page::Overview, 21_600);
    let mut cpu_chart_view = pages::PageViewState::default();
    cpu_chart_view.set_range(Page::Cpu, norlith_core::metrics::Range::Live);

    let overview_range_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_range_shell.navigate(Page::Overview);
    overview_range_shell.set_chart_menu(Some(ChartMenuState {
        page: Page::Overview,
        kind: ChartMenuKind::Range,
        highlighted: 0,
        scroll_start: 0,
    }));
    capture_with(
        &overview_range_shell,
        folder,
        "overview-range-menu-open",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(overview_chart_view.clone()),
            scroll_offset: Some(500.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let cpu_presentation_shell = capture_shell(folder, CleanerSettings::default_settings());
    cpu_presentation_shell.navigate(Page::Cpu);
    cpu_presentation_shell.set_chart_menu(Some(ChartMenuState {
        page: Page::Cpu,
        kind: ChartMenuKind::Presentation,
        highlighted: 0,
        scroll_start: 0,
    }));
    capture_with(
        &cpu_presentation_shell,
        folder,
        "cpu-presentation-menu-open",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(cpu_chart_view.clone()),
            scroll_offset: Some(280.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let cpu_combo_editor_shell = capture_shell(folder, CleanerSettings::default_settings());
    cpu_combo_editor_shell.navigate(Page::Cpu);
    let combo_editor_styles = cpu_chart_view.combo_styles(Page::Cpu).to_vec();
    if let Some(draft) = pages::ComboCustomizeDraft::new(
        Page::Cpu,
        &combo_editor_styles,
        cpu_chart_view.presentation(Page::Cpu),
    ) {
        cpu_combo_editor_shell.set_combo_customize(Some(draft));
    }
    capture_with(
        &cpu_combo_editor_shell,
        folder,
        "cpu-combo-editor",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(cpu_chart_view.clone()),
            scroll_offset: Some(280.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut cpu_custom_view = cpu_chart_view.clone();
    cpu_custom_view.set_presentation(Page::Cpu, ChartPresentation::Combo);
    let custom_combo_styles = [
        ChartComboStyleSetting {
            metric: "cpu.total".to_string(),
            style: ComboLayerStyle::Line,
            overlay: None,
        },
        ChartComboStyleSetting {
            metric: "cpu.kernel".to_string(),
            style: ComboLayerStyle::Dots,
            overlay: None,
        },
        ChartComboStyleSetting {
            metric: "cpu.user".to_string(),
            style: ComboLayerStyle::Area,
            overlay: None,
        },
    ];
    cpu_custom_view.set_combo_styles(Page::Cpu, &custom_combo_styles);
    let cpu_custom_shell = capture_shell(folder, CleanerSettings::default_settings());
    cpu_custom_shell.navigate(Page::Cpu);
    capture_with(
        &cpu_custom_shell,
        folder,
        "cpu-combo-custom",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(cpu_custom_view),
            scroll_offset: Some(280.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut overview_min_view = overview_chart_view.clone();
    overview_min_view.set_chart_height_dip(278);
    let overview_min_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_min_shell.navigate(Page::Overview);
    capture_with(
        &overview_min_shell,
        folder,
        "overview-chart-min",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(overview_min_view),
            scroll_offset: Some(500.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut overview_expanded_view = overview_chart_view.clone();
    overview_expanded_view.set_chart_height_dip(640);
    let overview_expanded_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_expanded_shell.navigate(Page::Overview);
    capture_with(
        &overview_expanded_shell,
        folder,
        "overview-chart-expanded",
        SELF_CHECK_WIDTH,
        1_000,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(overview_expanded_view),
            scroll_offset: Some(500.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut overview_inspecting_view = overview_chart_view.clone();
    let _ = overview_inspecting_view.inspect_chart_bucket(
        Page::Overview,
        chart_newest - 7_200,
        chart_newest,
        chart_newest,
        Some(chart_start),
    );
    let overview_inspecting_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_inspecting_shell.navigate(Page::Overview);
    capture_with(
        &overview_inspecting_shell,
        folder,
        "overview-inspecting",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(overview_inspecting_view),
            scroll_offset: Some(500.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let mut cpu_inspection_view = cpu_chart_view.clone();
    let _ = cpu_inspection_view.inspect_chart_bucket(
        Page::Cpu,
        chart_newest - 120,
        chart_newest,
        chart_newest,
        Some(chart_start),
    );
    let cpu_inspection_shell = capture_shell(folder, CleanerSettings::default_settings());
    cpu_inspection_shell.navigate(Page::Cpu);
    capture_with(
        &cpu_inspection_shell,
        folder,
        "cpu-bar-inspection",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(cpu_inspection_view),
            scroll_offset: Some(280.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    for (name, direction) in [
        ("overview-1d-fill-left", ChartFillDirection::FromLeft),
        ("overview-1d-fill-right", ChartFillDirection::FromRight),
    ] {
        let mut fill_settings = CleanerSettings::default_settings();
        fill_settings.chart_fill_direction = direction;
        let fill_shell = capture_shell(folder, fill_settings);
        fill_shell.navigate(Page::Overview);
        let mut fill_view = pages::PageViewState::default();
        fill_view.set_range(Page::Overview, norlith_core::metrics::Range::Day);
        capture_with(
            &fill_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                history: Some(chart_history.clone()),
                view: Some(fill_view),
                scroll_offset: Some(500.0),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }

    let full_fill_history = capture_history_store();
    for (name, direction) in [
        ("overview-1d-fill-left-full", ChartFillDirection::FromLeft),
        ("overview-1d-fill-right-full", ChartFillDirection::FromRight),
    ] {
        let mut fill_settings = CleanerSettings::default_settings();
        fill_settings.chart_fill_direction = direction;
        let fill_shell = capture_shell(folder, fill_settings);
        fill_shell.navigate(Page::Overview);
        let mut fill_view = pages::PageViewState::default();
        fill_view.set_range(Page::Overview, norlith_core::metrics::Range::Day);
        capture_with(
            &fill_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                history: Some(full_fill_history.clone()),
                view: Some(fill_view),
                scroll_offset: Some(500.0),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }

    for (name, direction) in [
        (
            "overview-1d-inspected-fill-left",
            ChartFillDirection::FromLeft,
        ),
        (
            "overview-1d-inspected-fill-right",
            ChartFillDirection::FromRight,
        ),
    ] {
        let mut fill_settings = CleanerSettings::default_settings();
        fill_settings.chart_fill_direction = direction;
        let fill_shell = capture_shell(folder, fill_settings);
        fill_shell.navigate(Page::Overview);
        let mut fill_view = pages::PageViewState::default();
        fill_view.set_range(Page::Overview, norlith_core::metrics::Range::Day);
        let _ = fill_view.inspect_chart_bucket(
            Page::Overview,
            chart_newest - 7_200,
            chart_newest,
            chart_newest,
            Some(chart_start),
        );
        capture_with(
            &fill_shell,
            folder,
            name,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            render::CaptureOptions {
                telemetry: Some(bundle.clone()),
                history: Some(chart_history.clone()),
                view: Some(fill_view),
                scroll_offset: Some(500.0),
                ..render::CaptureOptions::default()
            },
            &mut summary,
            &mut failures,
        );
    }

    let overview_trends_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_trends_shell.navigate(Page::Overview);
    capture_with(
        &overview_trends_shell,
        folder,
        "overview-trends",
        SELF_CHECK_WIDTH,
        1_000,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history.clone()),
            view: Some(overview_chart_view.clone()),
            scroll_offset: Some(520.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let overview_live_shell = capture_shell(folder, CleanerSettings::default_settings());
    overview_live_shell.navigate(Page::Overview);
    capture_with(
        &overview_live_shell,
        folder,
        "overview-live-6h",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            history: Some(chart_history),
            view: Some(overview_chart_view),
            scroll_offset: Some(500.0),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    let latency_scroll = (rail_layout.update_latency_row.row.top - 140.0).max(0.0);
    let latency_shell = capture_shell(folder, CleanerSettings::default_settings());
    latency_shell.navigate(Page::Settings);
    latency_shell.select_settings_section(pages::settings::SettingsSection::Rail);
    latency_shell.set_update_latency_open(true);
    capture_with(
        &latency_shell,
        folder,
        "settings-latency-dropdown",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(latency_scroll),
            ..render::CaptureOptions::default()
        },
        &mut summary,
        &mut failures,
    );

    // Full-page captures at the fixed self-check viewport, stitched from
    // overlapping native strips so every section is visible without scrolling.
    let scroll_shell = capture_shell(folder, CleanerSettings::default_settings());
    scroll_shell.set_preview_data(true);
    let scroll_options = render::CaptureOptions {
        telemetry: Some(bundle.clone()),
        ..render::CaptureOptions::default()
    };
    for (name, page) in [
        ("overview", Page::Overview),
        ("cpu", Page::Cpu),
        ("memory", Page::Memory),
        ("gpu", Page::Gpu),
        ("npu", Page::Npu),
        ("storage", Page::Storage),
        ("battery", Page::Battery),
        ("network", Page::Network),
        ("usage", Page::Usage),
        ("cleanup", Page::Cleanup),
        ("schedule", Page::Schedule),
        ("activity", Page::Activity),
        ("settings", Page::Settings),
        ("about", Page::About),
    ] {
        scroll_shell.navigate(page);
        let path = folder.join(format!("full-{name}.png"));
        match render::capture_full_scroll_page(
            &scroll_shell,
            &path,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            &scroll_options,
        ) {
            Ok((colours, bytes)) => {
                summary.push_str(&format!(
                    "full-{name}.png colours={colours} bytes={bytes}\n"
                ));
            }
            Err(error) => {
                failures += 1;
                summary.push_str(&format!("full-{name}.png FAILED: {error}\n"));
            }
        }
    }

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

#[cfg(test)]
mod motion_frame_tests {
    use super::*;
    use crate::ui::motion::{self, MotionState};
    use norlith_core::motion::Easing;

    const FRAME_DURATION_MS: u64 = 180;

    fn frame(
        shell: &Arc<Shell>,
        folder: &Path,
        name: &str,
        channel: &'static str,
        from: f32,
        to: f32,
        at_ms: u64,
        reduced: bool,
        template: &render::CaptureOptions,
    ) -> Vec<u8> {
        let mut motion = MotionState::new(reduced);
        motion.set(channel, from);
        motion.retarget(channel, to, 0, FRAME_DURATION_MS as u32, Easing::Standard);
        let options = render::CaptureOptions {
            theme: template.theme,
            theme_from: template.theme_from,
            telemetry: template.telemetry.clone(),
            scroll_offset: template.scroll_offset,
            dialog: template.dialog.clone(),
            focused: template.focused,
            view: template.view.clone(),
            history: template.history.clone(),
            motion: Some(motion),
            now_ms: at_ms,
        };
        let path = folder.join(format!("{name}.png"));
        render::capture_page_with_options(
            shell,
            &path,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            options,
        )
        .expect("the motion frame should render");
        std::fs::read(&path).expect("the motion frame should be written")
    }

    fn assert_motion_frames(
        shell: &Arc<Shell>,
        folder: &Path,
        label: &str,
        channel: &'static str,
        from: f32,
        to: f32,
        options: &render::CaptureOptions,
    ) {
        let start = frame(
            shell,
            folder,
            &format!("{label}-start"),
            channel,
            from,
            to,
            0,
            false,
            options,
        );
        let mid = frame(
            shell,
            folder,
            &format!("{label}-mid"),
            channel,
            from,
            to,
            FRAME_DURATION_MS / 2,
            false,
            options,
        );
        let settled = frame(
            shell,
            folder,
            &format!("{label}-settled"),
            channel,
            from,
            to,
            FRAME_DURATION_MS,
            false,
            options,
        );
        let reduced = frame(
            shell,
            folder,
            &format!("{label}-reduced"),
            channel,
            from,
            to,
            FRAME_DURATION_MS / 2,
            true,
            options,
        );
        assert_ne!(start, settled, "{label} start frame equals settled");
        assert_ne!(mid, settled, "{label} mid frame equals settled");
        assert_eq!(
            reduced, settled,
            "{label} reduced frame differs from settled"
        );
    }

    #[test]
    fn pinned_time_rendered_frames_differ_and_reduced_motion_matches_settled() {
        let root = std::env::temp_dir().join(format!("norlith-motion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the motion folder should be created");
        let bundle = capture_bundle();
        let options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            ..render::CaptureOptions::default()
        };

        let shell = capture_shell(&root, CleanerSettings::default_settings());
        shell.navigate(Page::Overview);
        assert_motion_frames(
            &shell,
            &root,
            "page-switch",
            motion::PAGE,
            0.0,
            1.0,
            &options,
        );
        assert_motion_frames(
            &shell,
            &root,
            "cards-entrance",
            motion::CARDS,
            0.0,
            1.0,
            &options,
        );
        assert_motion_frames(
            &shell,
            &root,
            "alert-card",
            motion::ALERT,
            0.0,
            1.0,
            &options,
        );

        let theme_options = render::CaptureOptions {
            theme: Some(AppTheme::Light),
            theme_from: Some(AppTheme::Dark),
            telemetry: Some(bundle.clone()),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &shell,
            &root,
            "theme-switch",
            motion::THEME,
            0.0,
            1.0,
            &theme_options,
        );

        shell.set_sidebar_collapsed(true);
        assert_motion_frames(
            &shell,
            &root,
            "sidebar-collapse",
            motion::SIDEBAR,
            1.0,
            0.0,
            &options,
        );
        shell.set_sidebar_collapsed(false);

        shell.open_search();
        assert_motion_frames(
            &shell,
            &root,
            "search-open",
            motion::SEARCH,
            0.0,
            1.0,
            &options,
        );
        shell.close_search();

        shell.navigate(Page::Activity);
        let dialog = Dialog::export(
            "Export report?",
            "Choose a local file with the Windows Save dialog. Nothing is uploaded.",
            [
                "Range: Today".to_string(),
                "Format: CSV".to_string(),
                "Local cleanup runs and stored history samples are exported.".to_string(),
            ],
        );
        let dialog_options = render::CaptureOptions {
            dialog: Some(dialog),
            telemetry: Some(bundle.clone()),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &shell,
            &root,
            "dialog-open",
            motion::DIALOG,
            0.0,
            1.0,
            &dialog_options,
        );

        shell.navigate(Page::Cpu);
        shell.set_preview_data(true);
        // Scroll so the chart card and its animated plot stay inside the
        // 760x620 motion capture viewport.
        let chart_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(300.0),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &shell,
            &root,
            "chart-reveal",
            motion::CHART,
            0.0,
            1.0,
            &chart_options,
        );
        let mut view = pages::PageViewState::default();
        view.set_presentation(Page::Cpu, crate::ui::charts::ChartPresentation::Bars);
        let bar_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            view: Some(view),
            scroll_offset: Some(300.0),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &shell,
            &root,
            "bar-reveal",
            motion::BAR,
            0.0,
            1.0,
            &bar_options,
        );
        shell.set_preview_data(false);

        let cleanup_shell = capture_shell(&root, CleanerSettings::default_settings());
        cleanup_shell.navigate(Page::Cleanup);
        let cleanup_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &cleanup_shell,
            &root,
            "cleanup-cards",
            motion::CARDS,
            0.0,
            1.0,
            &cleanup_options,
        );
        cleanup_shell.capture_set_running(false);
        cleanup_shell.capture_set_last_run(Some(capture_report()));
        let cleanup_result_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(1_000_000.0),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &cleanup_shell,
            &root,
            "cleanup-result",
            motion::RESULT,
            0.0,
            1.0,
            &cleanup_result_options,
        );
        assert_motion_frames(
            &cleanup_shell,
            &root,
            "cleanup-number",
            motion::NUMBER,
            0.0,
            1.0,
            &cleanup_result_options,
        );

        let activity_shell = capture_shell(&root, CleanerSettings::default_settings());
        activity_shell.navigate(Page::Activity);
        assert_motion_frames(
            &activity_shell,
            &root,
            "activity-cards",
            motion::CARDS,
            0.0,
            1.0,
            &cleanup_options,
        );

        let settings_shell = capture_shell(&root, CleanerSettings::default_settings());
        settings_shell.navigate(Page::Settings);
        assert_motion_frames(
            &settings_shell,
            &root,
            "settings-cards",
            motion::CARDS,
            0.0,
            1.0,
            &cleanup_options,
        );

        let mut rail_settings = CleanerSettings::default_settings();
        rail_settings.rail_enabled = true;
        let rail_shell = capture_shell(&root, rail_settings);
        rail_shell.navigate(Page::Settings);
        rail_shell.select_settings_section(pages::settings::SettingsSection::Rail);
        let viewport = crate::ui::content_viewport(&crate::ui::shell_layout(
            SELF_CHECK_WIDTH as f32,
            SELF_CHECK_HEIGHT as f32,
            false,
        ));
        let settings_layout = pages::settings::layout_for_state_selected(
            pages::page_content_width(viewport),
            0,
            true,
            pages::settings::SettingsSection::Rail,
        );
        let rail_scroll = (settings_layout.rail_preview.top - 70.0).max(0.0);
        let rail_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some(rail_scroll),
            ..render::CaptureOptions::default()
        };
        assert_motion_frames(
            &rail_shell,
            &root,
            "rail-preview",
            motion::RAIL_PREVIEW,
            0.0,
            1.0,
            &rail_options,
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn full_scroll_capture_stitches_a_tall_page_at_fixed_viewport() {
        let root = std::env::temp_dir().join(format!("norlith-full-scroll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the capture folder should be created");
        let shell = capture_shell(&root, CleanerSettings::default_settings());
        shell.navigate(Page::Settings);
        shell.select_settings_section(pages::settings::SettingsSection::Rail);
        let options = render::CaptureOptions {
            telemetry: Some(capture_bundle()),
            ..render::CaptureOptions::default()
        };
        let path = root.join("settings-full.png");
        render::capture_full_scroll_page(
            &shell,
            &path,
            SELF_CHECK_WIDTH,
            SELF_CHECK_HEIGHT,
            &options,
        )
        .expect("the full page should capture and stitch");
        let bytes = std::fs::read(&path).expect("the stitched PNG should exist");
        assert_eq!(&bytes[1..4], b"PNG");
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        assert!(width > 0 && width <= SELF_CHECK_WIDTH);
        assert!(
            height > SELF_CHECK_HEIGHT,
            "the stitched page should be taller than one viewport, got {height}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
