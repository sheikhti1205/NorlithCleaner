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
    AppTheme, CleanerSettings, RailAccent, RailEdge, RailTheme, SettingsLoadResult, SettingsStore,
    SettingsStoreError,
};
use norlith_core::startup::is_supported_windows_build;
use norlith_platform::diagnostics::windows_version;
use norlith_platform::memory::WindowsMemorySnapshotProvider;
use norlith_platform::power::PowerSnapshot;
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
use crate::sampler::telemetry::{
    DriveKind, DriveSample, MachineSnapshot, MemorySnapshot as TelemetryMemorySnapshot,
    NetworkAdapterSample, NetworkSnapshot, StorageSnapshot, TelemetryBundle, TelemetryCollector,
};
use crate::state::{AutoStart, Capabilities, Page, Shell};
use crate::tray::TrayIdentity;
use crate::ui::dialogs::Dialog;
use crate::ui::pages;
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
    if let Some(folder) = named_folder(&arguments, "--music-probe") {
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
    let settings_layout = pages::settings::layout_for(settings_content_width);
    let alerts_scroll = (settings_layout.alerts_card.top - 30.0).max(0.0);
    let schedule_scroll = (settings_layout.schedule_card.top - 24.0).max(0.0);
    let rail_scroll = (settings_layout.rail_preview.top - 70.0).max(0.0);
    let bundle = capture_bundle();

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
    capture_with(
        &themed_shell,
        folder,
        "settings-rail-custom",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some((settings_layout.rail_accent_rows[0].label.top - 150.0).max(0.0)),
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
    capture_with(
        &schedule_shell,
        folder,
        "settings-rail-themes",
        SELF_CHECK_WIDTH,
        SELF_CHECK_HEIGHT,
        render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            scroll_offset: Some((settings_layout.rail_theme_row.label.top - 130.0).max(0.0)),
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
        assert_motion_frames(
            &shell,
            &root,
            "chart-reveal",
            motion::CHART,
            0.0,
            1.0,
            &options,
        );
        let mut view = pages::PageViewState::default();
        view.set_presentation(Page::Cpu, crate::ui::charts::ChartPresentation::Bars);
        let bar_options = render::CaptureOptions {
            telemetry: Some(bundle.clone()),
            view: Some(view),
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
        let viewport = crate::ui::content_viewport(&crate::ui::shell_layout(
            SELF_CHECK_WIDTH as f32,
            SELF_CHECK_HEIGHT as f32,
            false,
        ));
        let settings_layout = pages::settings::layout_for(pages::page_content_width(viewport));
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
}
