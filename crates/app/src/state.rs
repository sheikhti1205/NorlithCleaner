//! The state every surface of the program works through: settings, memory readings,
//! the cleanup coordinator, the sign-in entry and the legacy import.

#[cfg(all(feature = "product", feature = "diagnostic"))]
compile_error!(
    "Build the product or the diagnostic, never both: the product uses the default \
     features and NorlithCleanerDiagnostic uses --no-default-features --features diagnostic."
);

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};

use norlith_core::alerts::{AlertKind, QuietWindow};
use norlith_core::cleanup_plan::{CleanupPreviewRow, CleanupPreviewSnapshot, CleanupReceipt};
use norlith_core::diagnostics::build_report;
#[cfg(feature = "product")]
use norlith_core::import::try_read as read_legacy;
use norlith_core::import::LegacyImportPreview;
use norlith_core::memory::{MemoryDisplay, MemorySnapshot, MemorySnapshotProvider};
use norlith_core::metrics::Range;
use norlith_core::operations::MemoryOperationExecutor;
use norlith_core::operations::{
    CleanupCoordinator, CleanupPreset, CleanupPresetCatalog, CleanupReport, MemoryOperation,
    MemoryOperationCatalog,
};
use norlith_core::rail::{RailMetric, RailVariant, RailVisualStyle};
use norlith_core::report::{ReportDocument, ReportRow};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
#[cfg(feature = "product")]
use norlith_core::settings::JsonSettingsStore;
use norlith_core::settings::{
    clamp_chart_height_dip, clamp_rail_close_grace_ms, clamp_rail_dwell_ms,
    clamp_rail_position_percent, clamp_rail_retract_ms, clamp_toast_duration_ms,
    clamp_update_latency_ms, normalize_data_chart_mode_name, AppTheme, ChartFillDirection,
    CleanerSettings, HealthAlertSettings, IconPack, RailAccentSlot, RailEdge, RailTheme,
    RetentionMode, SettingsSession, SettingsStore, CHART_HEIGHT_DEFAULT_DIP, CHART_HEIGHT_MAX_DIP,
    CHART_HEIGHT_MIN_DIP, RAIL_CLOSE_GRACE_MAX_MS, RAIL_CLOSE_GRACE_MIN_MS, RAIL_DWELL_MAX_MS,
    RAIL_DWELL_MIN_MS, RAIL_RETRACT_MAX_MS, RAIL_RETRACT_MIN_MS, RAIL_SIZE_MAX_DIP,
    RAIL_SIZE_MIN_DIP, TOAST_DURATION_MAX_MS, TOAST_DURATION_MIN_MS,
};
use norlith_core::startup::{
    capture_sign_in, reconcile_sign_in, AutoStartRegistration, AutoStartState,
    SignInCaptureProblem, SignInProblem,
};
use norlith_platform::diagnostics::diagnostics_input;
#[cfg(feature = "product")]
use norlith_platform::import::RegistryLegacySettingsSource;
#[cfg(feature = "product")]
use norlith_platform::memory::WindowsMemoryOperationExecutor;
#[cfg(feature = "product")]
use norlith_platform::memory::WindowsMemorySnapshotProvider;
#[cfg(feature = "product")]
use norlith_platform::startup::WindowsAutoStartRegistration;

use crate::activity_store::{ActivityRecord, ActivitySource, ActivityStore};
use crate::alerts::{AlertBridge, AlertOutput, AlertStatus, NotificationRequest, QuietState};
use crate::history_store::HistoryStore;
use crate::sampler::telemetry::TelemetryBundle;
use crate::schedules::{DueSchedule, ScheduleRuntime};
use crate::ui::pages::data_chart::{DataChartMode, DataChartSection, DATA_CHART_MODES};
use crate::ui::pages::schedule::{initial_calendar_state, CalendarState, ScheduleDate};
use crate::ui::pages::settings::SettingsSection;
use crate::ui::pages::usage_history::UsageCalendarState;
use crate::ui::pages::{ChartMenuState, ComboCustomizeDraft};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

impl DataChartMode {
    /// Name stored in settings; matches the selector label.
    pub fn name(self) -> &'static str {
        self.label()
    }

    /// Matches a stored mode name without regard to case or surrounding space.
    pub fn parse(value: &str) -> Option<DataChartMode> {
        let normalized = normalize_data_chart_mode_name(value)?;
        DATA_CHART_MODES
            .iter()
            .copied()
            .find(|mode| mode.label() == normalized)
    }
}

/// Whether a trigger is backed by a Task Scheduler task rather than the in-process
/// low-memory monitor.
#[cfg(feature = "product")]
fn schedule_trigger_uses_task_scheduler(trigger: ScheduleTrigger) -> bool {
    matches!(
        trigger,
        ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. }
    )
}

/// The running executable and account used to register cleanup schedule tasks.
#[cfg(feature = "product")]
fn current_schedule_task_identity() -> Result<(String, String), String> {
    let executable = std::env::current_exe()
        .map_err(|_| "The path of the running program could not be determined.".to_string())?;
    let user = norlith_platform::startup::current_user_name()
        .ok_or_else(|| "The current account name could not be read.".to_string())?;
    Ok((executable.to_string_lossy().to_string(), user))
}

/// Posted to the window when a cleanup run has finished.
pub const WM_APP_CLEAN_DONE: u32 = WM_APP + 1;
/// Posted by the background update-check thread when it has a result.
pub const WM_APP_UPDATE_RESULT: u32 = WM_APP + 24;

/// Which page the main window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Page {
    Overview = 0,
    Cpu = 1,
    Memory = 2,
    Gpu = 3,
    DiscreteGpu = 4,
    Npu = 5,
    Storage = 6,
    Battery = 7,
    Network = 8,
    Usage = 9,
    Cleanup = 10,
    Schedule = 11,
    Activity = 12,
    Settings = 13,
    About = 14,
}

impl Page {
    /// Every route in discriminant and sidebar order.
    pub const ALL: [Page; Page::COUNT] = [
        Page::Overview,
        Page::Cpu,
        Page::Memory,
        Page::Gpu,
        Page::DiscreteGpu,
        Page::Npu,
        Page::Storage,
        Page::Battery,
        Page::Network,
        Page::Usage,
        Page::Cleanup,
        Page::Schedule,
        Page::Activity,
        Page::Settings,
        Page::About,
    ];

    /// Number of routes in the registry.
    pub const COUNT: usize = 15;

    pub fn from_u8(value: u8) -> Page {
        match value {
            0 => Page::Overview,
            1 => Page::Cpu,
            2 => Page::Memory,
            3 => Page::Gpu,
            4 => Page::DiscreteGpu,
            5 => Page::Npu,
            6 => Page::Storage,
            7 => Page::Battery,
            8 => Page::Network,
            9 => Page::Usage,
            10 => Page::Cleanup,
            11 => Page::Schedule,
            12 => Page::Activity,
            13 => Page::Settings,
            14 => Page::About,
            _ => Page::Overview,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Cpu => "CPU",
            Page::Memory => "Memory",
            Page::Gpu => "GPU & devices",
            Page::DiscreteGpu => "Discrete GPU",
            Page::Npu => "NPU",
            Page::Storage => "Storage",
            Page::Battery => "Battery",
            Page::Network => "Network",
            Page::Usage => "Usage history",
            Page::Cleanup => "Cleanup",
            Page::Schedule => "Schedule",
            Page::Activity => "Activity",
            Page::Settings => "Settings",
            Page::About => "About",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => "Current readings at a glance, with cleanup and recent activity.",
            Page::Cpu => "Processor activity, per core and in total.",
            Page::Memory => "How much memory is in use and available, with the apps using it.",
            Page::Gpu => "Graphics adapters and their memory use.",
            Page::DiscreteGpu => "Dedicated graphics adapter and its live memory.",
            Page::Npu => "Neural processor (NPU) activity and memory use.",
            Page::Storage => "Drive space, health and live read and write activity.",
            Page::Battery => "Battery level, charging and estimated time remaining.",
            Page::Network => "Network adapters, download and upload rates.",
            Page::Usage => "What you used on this PC, stored only here.",
            Page::Cleanup => "Review what a cleanup will do before you run it.",
            Page::Schedule => "When cleanup runs automatically and what it did.",
            Page::Activity => "Cleanup history kept on this PC.",
            Page::Settings => "Change how Norlith Cleaner looks, behaves and stores history.",
            Page::About => "How each page and control works.",
        }
    }
}

/// Threshold fields the Settings page can adjust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertField {
    MemoryUsed,
    DiskFree,
    BatteryLow,
    BatteryHealth,
}

/// Rail timing fields the Settings page can adjust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailTimingField {
    Dwell,
    CloseGrace,
    Retract,
    Toast,
}

/// Process names offered as quick protected-process choices in Settings.
pub const PROTECTED_PROCESS_CANDIDATES: [&str; 3] = ["explorer.exe", "csrss.exe", "dwm.exe"];

/// Page size of the expanded Activity cleanup history browser.
pub const ACTIVITY_HISTORY_PAGE_SIZE: usize = 25;

/// Number of pages for `record_count` filtered Activity runs.
pub fn activity_page_count(record_count: usize) -> usize {
    ((record_count + ACTIVITY_HISTORY_PAGE_SIZE - 1) / ACTIVITY_HISTORY_PAGE_SIZE).max(1)
}

/// Validates and normalizes one typed executable name for the protected list.
/// Only a bare `.exe` file name is accepted; folders, separators and spaces
/// are refused.
pub fn normalize_protected_process_name(input: &str) -> Result<String, &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter an executable name such as notepad.exe.");
    }
    if trimmed.chars().count() > 128 {
        return Err("Process names are limited to 128 characters.");
    }
    if trimmed
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("Enter just the executable file name, without spaces.");
    }
    if trimmed
        .chars()
        .any(|character| matches!(character, '/' | '\\' | ':'))
    {
        return Err("Enter just the executable file name, without a folder.");
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.ends_with(".exe") || lower.len() <= 4 {
        return Err("Process names must end with .exe, for example notepad.exe.");
    }
    Ok(lower)
}

/// Process-table sort columns backed by real per-process telemetry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessSortKey {
    Cpu,
    Memory,
    Name,
    Pid,
    Gpu,
}

impl ProcessSortKey {
    pub const ALL: [ProcessSortKey; 5] = [
        ProcessSortKey::Cpu,
        ProcessSortKey::Memory,
        ProcessSortKey::Name,
        ProcessSortKey::Pid,
        ProcessSortKey::Gpu,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProcessSortKey::Cpu => "CPU",
            ProcessSortKey::Memory => "Memory",
            ProcessSortKey::Name => "Name",
            ProcessSortKey::Pid => "PID",
            ProcessSortKey::Gpu => "GPU",
        }
    }

    pub fn defaults_descending(self) -> bool {
        !matches!(self, ProcessSortKey::Name | ProcessSortKey::Pid)
    }
}

/// Current process-table ordering; default is CPU descending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessSort {
    pub key: ProcessSortKey,
    pub descending: bool,
}

impl Default for ProcessSort {
    fn default() -> Self {
        Self {
            key: ProcessSortKey::Cpu,
            descending: true,
        }
    }
}

/// Selected process key: PID alone can be reused, so the real creation time
/// and executable path anchor the selection when Windows facts were available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedProcess {
    pub pid: u32,
    pub creation_time_100ns: Option<u64>,
    pub executable_path: Option<String>,
}

impl SelectedProcess {
    pub fn matches(&self, pid: u32, creation_time_100ns: Option<u64>, path: Option<&str>) -> bool {
        if self.pid != pid {
            return false;
        }
        match (
            &self.creation_time_100ns,
            &self.executable_path,
            creation_time_100ns,
            path,
        ) {
            (Some(saved_created), Some(saved_path), Some(current_created), Some(current_path)) => {
                *saved_created == current_created && saved_path.eq_ignore_ascii_case(current_path)
            }
            _ => true,
        }
    }
}

/// Ordering keys for the Usage history sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageSortKey {
    Foreground,
    Activations,
    Memory,
    Cpu,
    Name,
}

impl UsageSortKey {
    pub const ALL: [UsageSortKey; 5] = [
        UsageSortKey::Foreground,
        UsageSortKey::Activations,
        UsageSortKey::Memory,
        UsageSortKey::Cpu,
        UsageSortKey::Name,
    ];

    pub fn label(self) -> &'static str {
        match self {
            UsageSortKey::Foreground => "Time",
            UsageSortKey::Activations => "Opens",
            UsageSortKey::Memory => "Memory",
            UsageSortKey::Cpu => "CPU",
            UsageSortKey::Name => "Name",
        }
    }

    pub fn defaults_descending(self) -> bool {
        !matches!(self, UsageSortKey::Name)
    }
}

/// Current Usage history ordering; default is foreground time descending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageSort {
    pub key: UsageSortKey,
    pub descending: bool,
}

impl Default for UsageSort {
    fn default() -> Self {
        Self {
            key: UsageSortKey::Foreground,
            descending: true,
        }
    }
}

/// Selectable rail sizes, in DIP, used by the Settings slider steps.
pub const RAIL_SIZE_STEPS: [u32; 7] = [34, 40, 46, 51, 57, 62, 68];

/// Selectable App UI scale steps, in percent.
pub const APP_UI_SCALE_STEPS: [u32; 15] = [
    80, 85, 90, 95, 100, 105, 110, 115, 120, 125, 130, 135, 140, 145, 150,
];
/// Selectable App text scale steps, in percent.
pub const APP_TEXT_SCALE_STEPS: [u32; 10] = [80, 85, 90, 95, 100, 105, 110, 115, 120, 125];
/// Selectable Rail text scale steps, in percent.
pub const RAIL_TEXT_SCALE_STEPS: [u32; 13] =
    [80, 85, 90, 95, 100, 105, 110, 115, 120, 125, 130, 135, 140];

/// Number of quiet-hour presets offered by Settings.
pub const QUIET_WINDOW_PRESET_COUNT: u8 = 4;
/// Index of the custom quiet-window choice after the four presets.
pub const QUIET_WINDOW_CUSTOM_INDEX: u8 = 4;

/// Labels for the quiet-hour presets and the custom choice.
pub const QUIET_WINDOW_PRESET_LABELS: [&str; 5] =
    ["Off", "22:00-07:00", "23:00-06:00", "00:00-08:00", "Custom"];

/// Commands emitted by the Cleanup, Activity, Overview and Settings pages.
///
/// The host routes these to dialogs and persistence: cleanup and destructive
/// confirms open a dialog first, history clear reaches the host history store,
/// export opens the native Save dialog, and process actions are intercepted by
/// the desktop host before shell dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageCommand {
    ToggleOperation(usize),
    ApplyPreset(usize),
    CyclePreset,
    StartCleanup,
    ClearActivity,
    ClearHistory,
    ClearUsage,
    GoLive,
    ReplayOnboarding,
    ReplayWhatsNew,
    Export {
        range: Range,
        json: bool,
    },
    ExportUsage {
        json: bool,
    },
    PreviousUsageMonth,
    NextUsageMonth,
    UsageToday,
    SelectUsageDate {
        day: i64,
    },
    BeginUsageSearchEdit,
    ClearUsageSearch,
    BeginProcessSearchEdit,
    ClearProcessSearch,
    SetUsageSort(UsageSortKey),
    ToggleUsageSortDirection,
    SetDataChartMode {
        section: DataChartSection,
        mode: DataChartMode,
    },
    CycleDataChartMode(DataChartSection),
    AdjustChartHeight(i32),
    ResetChartHeight,
    SetChartFillDirection(ChartFillDirection),
    SetRetentionMode(RetentionMode),
    ToggleBootRecorder,
    StartRecorderService,
    StopRecorderService,
    RemoveRecorderRegistration,
    DeleteRecorderData,
    RefreshRecorderStatus,
    CheckForUpdates,
    DownloadUpdate,
    InstallUpdateAndRestart,
    OpenLatestReleasePage,
    JumpSettingsSection(SettingsSection),
    SelectSettingsSection(SettingsSection),
    ToggleSettingsSectionMenu,
    ResumeChartView,
    SetTheme(AppTheme),
    SetIconPack(IconPack),
    CycleIconPack,
    SetSystemDarkAmoled(bool),
    CycleSystemDarkAmoled,
    CycleTheme,
    ToggleAutoStart,
    ToggleCloseToTray,
    ToggleRailEnabled,
    SetRailEdge(RailEdge),
    CycleRailEdge,
    SetRailSize(u32),
    CycleRailSize,
    SetAppUiScale(u32),
    CycleAppUiScale,
    SetAppTextScale(u32),
    CycleAppTextScale,
    SetRailTextScale(u32),
    CycleRailTextScale,
    SetRailPosition(u8),
    SetRailVariant(RailVariant),
    CycleRailVariant,
    SetRailTheme(RailTheme),
    CycleRailTheme,
    ToggleRailGradientRings,
    CycleRailAccent {
        slot: RailAccentSlot,
        delta: i8,
    },
    AdjustRailTiming {
        field: RailTimingField,
        delta_ms: i32,
    },
    SetRailVisualStyle(RailVisualStyle),
    CycleRailVisualStyle,
    ToggleRailMusicAutohide,
    ToggleRailItem(RailMetric),
    MoveRailMetric {
        metric: RailMetric,
        delta: i8,
    },
    SetUpdateLatency(u32),
    ToggleUpdateLatencyMenu,
    SelectProcess(u32),
    SortProcesses(ProcessSortKey),
    ToggleProcessSortDirection,
    ToggleAlertsEnabled,
    AdjustAlertThreshold {
        field: AlertField,
        delta_percent: i32,
    },
    AdjustAlertHysteresis {
        field: AlertField,
        delta_percent: i32,
    },
    AdjustAlertCooldown(i32),
    ToggleTrayNotifications,
    ToggleQuietMode,
    SetQuietWindowPreset(u8),
    CycleQuietWindowPreset,
    AdjustQuietWindow {
        start: bool,
        delta_minutes: i32,
    },
    OpenSchedule,
    AddSchedule,
    ToggleSchedule(usize),
    RemoveSchedule(usize),
    CycleScheduleTrigger(usize),
    EditSchedule(usize),
    SelectSchedule(i32),
    PreviousScheduleMonth,
    NextScheduleMonth,
    ScheduleToday,
    SelectScheduleDate {
        year: i32,
        month: u32,
        day: u32,
    },
    BeginScheduleNameEdit,
    SetSelectedScheduleTrigger(u8),
    SetScheduleTriggerKind(bool),
    AdjustScheduleTriggerValue(i32),
    AdjustScheduleCooldown(i32),
    ToggleScheduleOperation(usize),
    ToggleScheduleProtected(usize),
    ToggleSelectedSchedule,
    RemoveSelectedSchedule,
    SaveScheduleDraft,
    DiscardScheduleDraft,
    ToggleProtectedProcess(usize),
    ImportLegacy,
    CopyDiagnostics,
    AcknowledgeAlerts,
    SetActivityFilter(crate::activity_store::ActivityFilter),
    CycleActivityFilter,
    ToggleActivityExpanded,
    ActivityPagePrevious,
    ActivityPageNext,
    ToggleProcessProtection(u32),
    BeginProtectedNameEdit,
    CommitProtectedName,
    RemoveProtectedProcess(usize),
    StartProcess(u32),
    StopProcess(u32),
    RestartProcess(u32),
    RestartExplorer,
}

/// An unsaved Schedule editor draft held by the modal popup.
///
/// Opening Add or Edit only fills this draft; settings and Task Scheduler
/// transitions happen once, when the draft is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleDraft {
    pub schedule: CleanupSchedule,
    /// Index of the saved schedule being edited, or `None` for a new schedule.
    pub original_index: Option<usize>,
    pub error: Option<String>,
}

/// Session-only dashboard state: sidebar, scroll offsets, search and the
/// focus, motion, theme and preview flags the wiring keeps in sync.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSessionState {
    pub sidebar_collapsed: bool,
    pub scroll_offsets: [f32; Page::COUNT],
    pub search_open: bool,
    pub search_query: String,
    pub search_selection: usize,
    pub focused_control: Option<String>,
    pub motion_reduced: bool,
    pub theme: AppTheme,
    pub preview_data: bool,
    pub selected_schedule: usize,
    pub schedule_calendar: Option<CalendarState>,
    pub schedule_draft: Option<ScheduleDraft>,
    pub usage_calendar: Option<UsageCalendarState>,
    pub usage_search_editing: bool,
    pub usage_search_query: String,
    pub process_search_editing: bool,
    pub process_search_queries: [String; Page::COUNT],
    pub usage_sort: UsageSort,
    pub data_chart_modes: [DataChartMode; DataChartSection::COUNT],
    pub schedule_name_editing: bool,
    pub schedule_name_draft: String,
    pub schedule_name_caret: usize,
    pub protected_name_editing: bool,
    pub protected_name_draft: String,
    pub activity_filter: crate::activity_store::ActivityFilter,
    pub activity_expanded: bool,
    pub activity_page: usize,
    pub update_latency_open: bool,
    pub settings_section: SettingsSection,
    pub settings_section_menu_open: bool,
    pub settings_section_scroll: [f32; SettingsSection::COUNT],
    pub chart_menu: Option<ChartMenuState>,
    pub combo_customize: Option<ComboCustomizeDraft>,
    pub selected_process: Option<SelectedProcess>,
    pub process_sort: ProcessSort,
    pub sidebar_scroll: f32,
}

impl Default for UiSessionState {
    fn default() -> Self {
        Self {
            sidebar_collapsed: false,
            scroll_offsets: [0.0; Page::COUNT],
            search_open: false,
            search_query: String::new(),
            search_selection: 0,
            focused_control: None,
            motion_reduced: false,
            theme: AppTheme::System,
            preview_data: false,
            selected_schedule: 0,
            schedule_calendar: None,
            schedule_draft: None,
            usage_calendar: None,
            usage_search_editing: false,
            usage_search_query: String::new(),
            process_search_editing: false,
            process_search_queries: std::array::from_fn(|_| String::new()),
            usage_sort: UsageSort::default(),
            data_chart_modes: std::array::from_fn(|index| {
                DataChartSection::ALL[index].default_mode()
            }),
            schedule_name_editing: false,
            schedule_name_draft: String::new(),
            schedule_name_caret: 0,
            protected_name_editing: false,
            protected_name_draft: String::new(),
            activity_filter: crate::activity_store::ActivityFilter::All,
            activity_expanded: false,
            activity_page: 0,
            update_latency_open: false,
            settings_section: SettingsSection::default(),
            settings_section_menu_open: false,
            settings_section_scroll: [0.0; SettingsSection::COUNT],
            chart_menu: None,
            combo_customize: None,
            selected_process: None,
            process_sort: ProcessSort::default(),
            sidebar_scroll: 0.0,
        }
    }
}

/// The sign-in registration, or the reason one could not be created.
///
/// The registration is a trait object so the shell is built from injected
/// capabilities: the product passes the Windows task registration, and the
/// diagnostic passes an explicit refusal.
pub enum AutoStart {
    Ready(Box<dyn AutoStartRegistration>),
    Unavailable(String),
}

impl AutoStart {
    pub fn get_state(&self) -> Result<AutoStartState, String> {
        match self {
            AutoStart::Ready(registration) => registration.get_state(),
            AutoStart::Unavailable(message) => Err(message.clone()),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        match self {
            AutoStart::Ready(registration) => registration.set_enabled(enabled),
            AutoStart::Unavailable(message) => Err(message.clone()),
        }
    }
}

#[derive(Default)]
pub struct MemoryState {
    pub snapshot: Option<MemorySnapshot>,
    pub error: Option<String>,
}

/// Readback of the optional pre-sign-in boot recorder service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecorderServiceState {
    Unknown,
    Missing,
    Running,
    Stopped,
    Pending,
}

impl RecorderServiceState {
    pub fn label(self) -> &'static str {
        match self {
            RecorderServiceState::Unknown => "State unknown",
            RecorderServiceState::Missing => "Not registered",
            RecorderServiceState::Running => "Running",
            RecorderServiceState::Stopped => "Stopped",
            RecorderServiceState::Pending => "Changing state",
        }
    }
}

/// Bounded summary of the machine-only recorder log for Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecorderSummary {
    pub exists: bool,
    pub sample_count: usize,
    pub boot_count: usize,
    pub oldest_at_unix: Option<u64>,
    pub newest_at_unix: Option<u64>,
    pub size_bytes: u64,
    pub corrupt_lines: usize,
}

/// State displayed in the Settings boot-recorder card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecorderView {
    pub service: RecorderServiceState,
    pub summary: RecorderSummary,
    pub message: Option<String>,
}

impl Default for RecorderView {
    fn default() -> Self {
        Self {
            service: RecorderServiceState::Unknown,
            summary: RecorderSummary::default(),
            message: None,
        }
    }
}

/// State of the manual update check shown on About.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Checked(norlith_core::update::UpdateCheck),
    Blocked(norlith_core::update::ReleaseVersion),
    Downloading(norlith_core::update::ReleaseVersion),
    ReadyToInstall(norlith_core::update::ReleaseVersion),
    DownloadFailed(String),
    Installing(norlith_core::update::ReleaseVersion),
    InstallFailed(String),
    Failed(String),
}

impl Default for UpdateStatus {
    fn default() -> Self {
        UpdateStatus::Idle
    }
}

pub struct Shell {
    pub settings: SettingsSession,
    pub settings_path: std::path::PathBuf,
    pub snapshots: Arc<dyn MemorySnapshotProvider>,
    pub coordinator: Arc<CleanupCoordinator>,
    pub auto_start: AutoStart,
    pub import_preview: Option<LegacyImportPreview>,
    pub cleanup_refusal: Option<String>,
    pub import_refusal: Option<String>,
    pub native_protected_cleanup: bool,
    pub diagnostic: bool,
    page: AtomicU8,
    running: AtomicBool,
    hwnd: AtomicIsize,
    pub memory: Mutex<MemoryState>,
    last_run: Mutex<Option<CleanupReport>>,
    status: Mutex<String>,
    load_warning: Mutex<Option<String>>,
    sign_in_machine: Mutex<Option<AutoStartState>>,
    sign_in_message: Mutex<Option<String>>,
    slider_preview: Mutex<Option<u32>>,
    rail_position_preview: Mutex<Option<u8>>,
    app_ui_scale_preview: Mutex<Option<u32>>,
    app_text_scale_preview: Mutex<Option<u32>>,
    rail_text_scale_preview: Mutex<Option<u32>>,
    tray_present: AtomicBool,
    rail_visible: AtomicBool,
    music_playing: AtomicBool,
    ui: Mutex<UiSessionState>,
    activity: Mutex<ActivityStore>,
    alert_bridge: Mutex<AlertBridge>,
    schedule_runtime: Mutex<ScheduleRuntime>,
    usage_archive: Mutex<norlith_core::usage::UsageStore>,
    recorder: Mutex<RecorderView>,
    update_status: Mutex<UpdateStatus>,
    update_install_blocker: Mutex<Option<String>>,
    process_order_snapshot: Mutex<Option<Vec<u32>>>,
    self_ref: Mutex<Weak<Shell>>,
}

/// The process and profile capabilities a shell is built on.
///
/// The product supplies the real settings file, the native memory executor, the
/// sign-in task registration and the registry import. A diagnostic build passes
/// an in-memory store, an executor that only refuses, an unreadable sign-in entry
/// and explicit refusals instead, so the shell core and the pages are shared while
/// the native capabilities are never in its dependency graph.
pub struct Capabilities {
    pub settings_path: std::path::PathBuf,
    pub store: Box<dyn SettingsStore>,
    pub snapshots: Arc<dyn MemorySnapshotProvider>,
    pub executor: Arc<dyn MemoryOperationExecutor>,
    pub auto_start: AutoStart,
    pub import_preview: Option<LegacyImportPreview>,
    pub cleanup_refusal: Option<String>,
    pub import_refusal: Option<String>,
    /// True when the injected executor is the native Windows executor, so a
    /// manual cleanup can build a fresh one carrying the current protected
    /// process names. Injected test executors keep using the shared coordinator.
    pub native_protected_cleanup: bool,
}

fn export_error_message(error: &norlith_platform::export::ExportError) -> String {
    use norlith_platform::export::ExportError;
    match error {
        ExportError::Cancelled => "Export cancelled.".to_string(),
        other => format!("Export failed: {other}"),
    }
}

fn build_export_rows(
    records: &[ActivityRecord],
    history: &HistoryStore,
    range: Range,
    exported_at_ms: u64,
) -> Vec<ReportRow> {
    let window_ms = match range {
        Range::Live => 3_600_000u64,
        Range::Day => 86_400_000u64,
        Range::Week => 604_800_000u64,
        Range::Month => 2_592_000_000u64,
        Range::Lifetime => u64::MAX,
    };
    let cutoff = if window_ms == u64::MAX {
        0
    } else {
        exported_at_ms.saturating_sub(window_ms)
    };
    let mut rows = Vec::new();
    for record in records {
        if window_ms != u64::MAX && record.finished_at_ms < cutoff {
            continue;
        }
        rows.push(ReportRow {
            timestamp_ms: record.finished_at_ms,
            metric: "cleanup.available_change_bytes".to_string(),
            value: record.available_change_bytes() as f64,
            unit: "bytes".to_string(),
            provenance: "Live".to_string(),
        });
        rows.push(ReportRow {
            timestamp_ms: record.finished_at_ms,
            metric: "cleanup.elapsed_ms".to_string(),
            value: record.elapsed_ms as f64,
            unit: "ms".to_string(),
            provenance: "Live".to_string(),
        });
        for outcome in &record.rows {
            rows.push(ReportRow {
                timestamp_ms: record.finished_at_ms,
                metric: format!("cleanup.operation.{}", outcome.operation),
                value: if outcome.succeeded { 1.0 } else { 0.0 },
                unit: "outcome".to_string(),
                provenance: "Live".to_string(),
            });
        }
    }
    let stored = history.history();
    for metric in stored.metric_names() {
        let Some(series) = stored.series(&metric, range) else {
            continue;
        };
        let provenance = series.provenance.name().to_string();
        for point in &series.points {
            let at_ms = (point.at.max(0) as u64) * 1_000;
            if window_ms != u64::MAX && at_ms < cutoff {
                continue;
            }
            rows.push(ReportRow {
                timestamp_ms: at_ms,
                metric: series.metric.clone(),
                value: point.value,
                unit: series.unit.clone(),
                provenance: provenance.clone(),
            });
        }
    }
    rows
}

impl Shell {
    /// The product shell: the settings file, the native executor, the sign-in task
    /// registration and the legacy import, all unchanged.
    #[cfg(feature = "product")]
    pub fn new(settings_path: std::path::PathBuf) -> Arc<Self> {
        let store: Box<dyn SettingsStore> = Box::new(JsonSettingsStore::new(settings_path.clone()));
        let snapshots: Arc<dyn MemorySnapshotProvider> =
            Arc::new(WindowsMemorySnapshotProvider::new());
        let executor: Arc<dyn MemoryOperationExecutor> =
            Arc::new(WindowsMemoryOperationExecutor::new());

        let auto_start = match WindowsAutoStartRegistration::for_current_process(None) {
            Ok(registration) => AutoStart::Ready(Box::new(registration)),
            Err(message) => AutoStart::Unavailable(message),
        };

        let import_preview = read_legacy(&RegistryLegacySettingsSource::new());

        Self::with_capabilities(Capabilities {
            settings_path,
            store,
            snapshots,
            executor,
            auto_start,
            import_preview,
            cleanup_refusal: None,
            import_refusal: None,
            native_protected_cleanup: true,
        })
    }

    /// Builds the shell from the injected capabilities.
    pub fn with_capabilities(capabilities: Capabilities) -> Arc<Self> {
        let Capabilities {
            settings_path,
            store,
            snapshots,
            executor,
            auto_start,
            import_preview,
            cleanup_refusal,
            import_refusal,
            native_protected_cleanup,
        } = capabilities;

        let settings = SettingsSession::new(store);
        settings.load();
        let load_warning = settings.load_warning();
        let initial_settings = settings.current();
        let mut ui = UiSessionState {
            theme: initial_settings.theme,
            ..UiSessionState::default()
        };
        for (index, stored) in initial_settings.data_chart_modes.iter().enumerate() {
            if let Some(mode) = stored.as_deref().and_then(DataChartMode::parse) {
                if let Some(slot) = ui.data_chart_modes.get_mut(index) {
                    *slot = mode;
                }
            }
        }
        let activity = ActivityStore::open(&settings_path, cfg!(feature = "product"));
        let schedule_runtime = ScheduleRuntime::new(&initial_settings);

        let snapshot_port: Arc<dyn MemorySnapshotProvider> = Arc::clone(&snapshots);
        let coordinator = Arc::new(CleanupCoordinator::new(snapshot_port, executor));

        let shell = Arc::new(Self {
            settings,
            settings_path,
            snapshots,
            coordinator,
            auto_start,
            import_preview,
            cleanup_refusal,
            import_refusal,
            native_protected_cleanup,
            diagnostic: cfg!(feature = "diagnostic"),
            page: AtomicU8::new(Page::Overview as u8),
            running: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
            memory: Mutex::new(MemoryState::default()),
            last_run: Mutex::new(None),
            status: Mutex::new(String::new()),
            load_warning: Mutex::new(load_warning),
            sign_in_machine: Mutex::new(None),
            sign_in_message: Mutex::new(None),
            slider_preview: Mutex::new(None),
            rail_position_preview: Mutex::new(None),
            app_ui_scale_preview: Mutex::new(None),
            app_text_scale_preview: Mutex::new(None),
            rail_text_scale_preview: Mutex::new(None),
            tray_present: AtomicBool::new(false),
            rail_visible: AtomicBool::new(false),
            music_playing: AtomicBool::new(false),
            ui: Mutex::new(ui),
            activity: Mutex::new(activity),
            alert_bridge: Mutex::new(AlertBridge::new()),
            schedule_runtime: Mutex::new(schedule_runtime),
            usage_archive: Mutex::new(norlith_core::usage::UsageStore::new(0)),
            recorder: Mutex::new(RecorderView::default()),
            update_status: Mutex::new(UpdateStatus::default()),
            update_install_blocker: Mutex::new(None),
            process_order_snapshot: Mutex::new(None),
            self_ref: Mutex::new(Weak::new()),
        });
        *shell.self_ref.lock().unwrap() = Arc::downgrade(&shell);

        shell.refresh_memory();
        shell
    }

    pub fn set_hwnd(&self, hwnd: HWND) {
        self.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
    }

    pub fn main_hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::SeqCst);
        if raw == 0 {
            None
        } else {
            Some(HWND(raw as *mut std::ffi::c_void))
        }
    }

    pub fn post(&self, message: u32) {
        if let Some(hwnd) = self.main_hwnd() {
            let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn set_tray_present(&self, present: bool) {
        self.tray_present.store(present, Ordering::SeqCst);
    }

    pub fn tray_present(&self) -> bool {
        self.tray_present.load(Ordering::SeqCst)
    }

    pub fn set_rail_visible(&self, visible: bool) {
        self.rail_visible.store(visible, Ordering::SeqCst);
    }

    pub fn rail_visible(&self) -> bool {
        self.rail_visible.load(Ordering::SeqCst)
    }

    /// Whether the rail's last media sample is actively playing; the Settings
    /// rail preview uses it so its discs match the live rail under auto-hide.
    pub fn set_music_playing(&self, playing: bool) {
        self.music_playing.store(playing, Ordering::SeqCst);
    }

    pub fn music_playing(&self) -> bool {
        self.music_playing.load(Ordering::SeqCst)
    }

    pub fn current_settings(&self) -> CleanerSettings {
        self.settings.current()
    }

    pub fn current_page(&self) -> Page {
        Page::from_u8(self.page.load(Ordering::SeqCst))
    }

    pub fn navigate(&self, page: Page) {
        self.ui.lock().unwrap().chart_menu = None;
        self.page.store(page as u8, Ordering::SeqCst);
        match page {
            Page::Settings => self.capture_sign_in(),
            _ => self.refresh_memory(),
        }
    }

    /// Snapshot of the session-only dashboard state.
    pub fn ui_state(&self) -> UiSessionState {
        self.ui.lock().unwrap().clone()
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.ui.lock().unwrap().sidebar_collapsed
    }

    pub fn set_sidebar_collapsed(&self, collapsed: bool) {
        self.ui.lock().unwrap().sidebar_collapsed = collapsed;
    }

    /// Toggles the sidebar and returns its new collapsed state.
    pub fn sidebar_scroll(&self) -> f32 {
        self.ui.lock().unwrap().sidebar_scroll
    }

    pub fn set_sidebar_scroll(&self, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.ui.lock().unwrap().sidebar_scroll = offset;
    }

    pub fn toggle_sidebar(&self) -> bool {
        let mut ui = self.ui.lock().unwrap();
        ui.sidebar_collapsed = !ui.sidebar_collapsed;
        ui.sidebar_collapsed
    }

    pub fn scroll_offset(&self, page: Page) -> f32 {
        self.ui.lock().unwrap().scroll_offsets[page.index()]
    }

    pub fn set_scroll_offset(&self, page: Page, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.ui.lock().unwrap().scroll_offsets[page.index()] = offset;
    }

    pub fn search_open(&self) -> bool {
        self.ui.lock().unwrap().search_open
    }

    /// Opens the search palette with the previous query cleared.
    pub fn open_search(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.chart_menu = None;
        ui.search_open = true;
        ui.search_query.clear();
        ui.search_selection = 0;
    }

    pub fn close_search(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.search_open = false;
        ui.search_query.clear();
        ui.search_selection = 0;
    }

    pub fn set_search_open(&self, open: bool) {
        if open {
            self.open_search();
        } else {
            self.close_search();
        }
    }

    pub fn search_query(&self) -> String {
        self.ui.lock().unwrap().search_query.clone()
    }

    pub fn set_search_query(&self, query: impl Into<String>) {
        let mut ui = self.ui.lock().unwrap();
        ui.search_query = query.into();
        ui.search_selection = 0;
    }

    pub fn search_selection(&self) -> usize {
        self.ui.lock().unwrap().search_selection
    }

    pub fn set_search_selection(&self, selection: usize) {
        self.ui.lock().unwrap().search_selection = selection;
    }

    pub fn focused_control(&self) -> Option<String> {
        self.ui.lock().unwrap().focused_control.clone()
    }

    pub fn set_focused_control(&self, id: Option<String>) {
        self.ui.lock().unwrap().focused_control = id;
    }

    pub fn motion_reduced(&self) -> bool {
        self.ui.lock().unwrap().motion_reduced
    }

    pub fn set_motion_reduced(&self, reduced: bool) {
        self.ui.lock().unwrap().motion_reduced = reduced;
    }

    /// The theme currently recorded in the UI session state.
    pub fn current_theme(&self) -> AppTheme {
        self.ui.lock().unwrap().theme
    }

    /// Whether any visible metric comes from the preview fixture.
    pub fn preview_data(&self) -> bool {
        self.ui.lock().unwrap().preview_data
    }

    pub fn set_preview_data(&self, active: bool) {
        self.ui.lock().unwrap().preview_data = active;
    }

    /// Replaces the read-only usage archive snapshot pages render from.
    pub fn set_usage_archive(&self, archive: norlith_core::usage::UsageStore) {
        *self.usage_archive.lock().unwrap() = archive;
    }

    /// A snapshot of the local usage archive for page rendering.
    pub fn usage_archive(&self) -> norlith_core::usage::UsageStore {
        self.usage_archive.lock().unwrap().clone()
    }

    /// The schedule row the Settings editor currently shows.
    pub fn schedule_selection(&self) -> usize {
        self.ui.lock().unwrap().selected_schedule
    }

    pub fn set_schedule_selection(&self, index: usize) {
        self.ui.lock().unwrap().selected_schedule = index;
    }

    /// Current Schedule calendar month and selected day, initialized from the
    /// local date and recorded Activity on first use.
    pub fn schedule_calendar(&self) -> Option<CalendarState> {
        if let Some(state) = self.ui.lock().unwrap().schedule_calendar.clone() {
            return Some(state);
        }
        let activity = self.activity_records();
        let state = initial_calendar_state(&activity)?;
        self.ui.lock().unwrap().schedule_calendar = Some(state.clone());
        Some(state)
    }

    fn update_schedule_calendar(&self, update: impl FnOnce(&mut CalendarState)) {
        let Some(mut state) = self.schedule_calendar() else {
            return;
        };
        update(&mut state);
        self.ui.lock().unwrap().schedule_calendar = Some(state);
    }

    /// Current Usage history calendar month and selected day. Defaults to the
    /// latest recorded archive day, or the current UTC day when there is no
    /// history yet, and keeps the selected day inside the visible month.
    pub fn usage_calendar(&self) -> UsageCalendarState {
        if let Some(state) = self.ui.lock().unwrap().usage_calendar.clone() {
            return state;
        }
        let today = norlith_core::usage::utc_day_index_from_ms(
            crate::activity_store::system_time_to_unix_ms(std::time::SystemTime::now()) as i64,
        );
        let latest = self
            .usage_archive
            .lock()
            .unwrap()
            .period_summary(norlith_core::usage::UsageRange::AllTime)
            .last_recorded_day;
        let state = UsageCalendarState::opening(today, latest);
        self.ui.lock().unwrap().usage_calendar = Some(state.clone());
        state
    }

    fn update_usage_calendar(&self, update: impl FnOnce(&mut UsageCalendarState)) {
        let mut state = self.usage_calendar();
        update(&mut state);
        self.ui.lock().unwrap().usage_calendar = Some(state);
    }

    pub fn usage_search_editing(&self) -> bool {
        self.ui.lock().unwrap().usage_search_editing
    }

    pub fn usage_search_query(&self) -> String {
        self.ui.lock().unwrap().usage_search_query.clone()
    }

    pub fn begin_usage_search_edit(&self) -> bool {
        let mut ui = self.ui.lock().unwrap();
        ui.usage_search_editing = true;
        true
    }

    pub fn end_usage_search_edit(&self) {
        self.ui.lock().unwrap().usage_search_editing = false;
    }

    pub fn append_usage_search(&self, text: &str) {
        let mut ui = self.ui.lock().unwrap();
        if !ui.usage_search_editing {
            return;
        }
        let cleaned: String = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        if cleaned.is_empty() {
            return;
        }
        if ui.usage_search_query.chars().count() < 80 {
            ui.usage_search_query.push_str(&cleaned);
            ui.usage_search_query = ui.usage_search_query.chars().take(80).collect();
        }
    }

    pub fn backspace_usage_search(&self) {
        let mut ui = self.ui.lock().unwrap();
        if !ui.usage_search_editing {
            return;
        }
        ui.usage_search_query.pop();
    }

    pub fn clear_usage_search(&self) {
        self.ui.lock().unwrap().usage_search_query.clear();
    }

    pub fn process_search_editing(&self) -> bool {
        self.ui.lock().unwrap().process_search_editing
    }

    /// The per-page process table search query for `page`.
    pub fn process_search_query(&self, page: Page) -> String {
        self.ui
            .lock()
            .unwrap()
            .process_search_queries
            .get(page.index())
            .cloned()
            .unwrap_or_default()
    }

    pub fn begin_process_search_edit(&self) -> bool {
        let mut ui = self.ui.lock().unwrap();
        ui.process_search_editing = true;
        true
    }

    pub fn end_process_search_edit(&self) {
        self.ui.lock().unwrap().process_search_editing = false;
    }

    pub fn append_process_search(&self, text: &str) {
        let page = self.current_page();
        let mut ui = self.ui.lock().unwrap();
        if !ui.process_search_editing {
            return;
        }
        let cleaned: String = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        if cleaned.is_empty() {
            return;
        }
        let Some(query) = ui.process_search_queries.get_mut(page.index()) else {
            return;
        };
        if query.chars().count() < 80 {
            query.push_str(&cleaned);
            *query = query.chars().take(80).collect();
        }
    }

    pub fn backspace_process_search(&self) {
        let page = self.current_page();
        let mut ui = self.ui.lock().unwrap();
        if !ui.process_search_editing {
            return;
        }
        if let Some(query) = ui.process_search_queries.get_mut(page.index()) {
            query.pop();
        }
    }

    pub fn clear_process_search(&self) {
        let page = self.current_page();
        let mut ui = self.ui.lock().unwrap();
        if let Some(query) = ui.process_search_queries.get_mut(page.index()) {
            query.clear();
        }
    }

    pub fn usage_sort(&self) -> UsageSort {
        self.ui.lock().unwrap().usage_sort
    }

    pub fn set_usage_sort(&self, key: UsageSortKey) {
        let mut ui = self.ui.lock().unwrap();
        ui.usage_sort = UsageSort {
            key,
            descending: key.defaults_descending(),
        };
    }

    pub fn toggle_usage_sort_direction(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.usage_sort.descending = !ui.usage_sort.descending;
    }

    /// Presentation chosen for one Usage history or Activity data section.
    /// Every section keeps its own choice independently across navigation and
    /// restarts.
    pub fn data_chart_mode(&self, section: DataChartSection) -> DataChartMode {
        self.ui
            .lock()
            .unwrap()
            .data_chart_modes
            .get(section.index())
            .copied()
            .unwrap_or_else(|| section.default_mode())
    }

    pub fn set_data_chart_mode(&self, section: DataChartSection, mode: DataChartMode) {
        if self.data_chart_mode(section) == mode {
            return;
        }
        let index = section.index();
        let result = self.settings.change(|settings| {
            let mut next = settings.clone();
            if let Some(slot) = next.data_chart_modes.get_mut(index) {
                *slot = Some(mode.name().to_string());
            }
            next
        });
        match result {
            Ok(()) => {
                if let Some(slot) = self.ui.lock().unwrap().data_chart_modes.get_mut(index) {
                    *slot = mode;
                }
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Writes the complete local usage archive as JSON or sectioned CSV to a
    /// file chosen through the native Save dialog; nothing is uploaded.
    pub fn export_usage_archive(&self, json: bool) -> Result<std::path::PathBuf, String> {
        use norlith_platform::export::{save_report, ExportFormat};
        let archive = self.usage_archive();
        let contents = if json {
            archive
                .to_json()
                .map_err(|error| format!("The usage archive could not be written: {error}"))?
        } else {
            archive.archive_csv()
        };
        let format = if json {
            ExportFormat::Json
        } else {
            ExportFormat::Csv
        };
        match save_report("norlith-usage", format, &contents) {
            Ok(path) => {
                self.set_status(format!("Exported usage history to {}.", path.display()));
                Ok(path)
            }
            Err(error) => {
                let message = export_error_message(&error);
                self.set_status(message.clone());
                Err(message)
            }
        }
    }

    /// The in-progress Settings schedule name edit, if one is open.
    pub fn schedule_name_editing(&self) -> bool {
        self.ui.lock().unwrap().schedule_name_editing
    }

    pub fn schedule_name_draft(&self) -> Option<String> {
        let ui = self.ui.lock().unwrap();
        if ui.schedule_name_editing {
            Some(ui.schedule_name_draft.clone())
        } else {
            None
        }
    }

    pub fn schedule_name_caret(&self) -> usize {
        self.ui.lock().unwrap().schedule_name_caret
    }

    /// Starts editing the selected schedule or open draft name from its value.
    pub fn begin_schedule_name_edit(&self) -> bool {
        if self.schedule_name_editing() {
            return self.schedule_draft_open() || self.selected_schedule().is_some();
        }
        let draft_name = self
            .ui
            .lock()
            .unwrap()
            .schedule_draft
            .as_ref()
            .map(|draft| draft.schedule.name.clone());
        let name = match draft_name {
            Some(name) => name,
            None => match self.selected_schedule() {
                Some(schedule) => schedule.name,
                None => return false,
            },
        };
        let mut ui = self.ui.lock().unwrap();
        ui.schedule_name_editing = true;
        ui.schedule_name_caret = name.len();
        ui.schedule_name_draft = name;
        true
    }

    pub fn set_schedule_name_draft(&self, draft: String, caret: usize) {
        let mut ui = self.ui.lock().unwrap();
        if ui.schedule_name_editing {
            ui.schedule_name_draft = draft;
            ui.schedule_name_caret = caret;
        }
    }

    pub fn cancel_schedule_name_edit(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.schedule_name_editing = false;
        ui.schedule_name_draft.clear();
        ui.schedule_name_caret = 0;
    }

    /// Saves the draft as the selected schedule name, or into the open popup
    /// draft; keeps editing on rejection.
    pub fn commit_schedule_name_edit(&self) -> Result<(), String> {
        let draft = {
            let ui = self.ui.lock().unwrap();
            if !ui.schedule_name_editing {
                return Ok(());
            }
            ui.schedule_name_draft.clone()
        };
        if self.schedule_draft_open() {
            let name: String = draft.chars().take(64).collect();
            self.edit_schedule_draft(|schedule| schedule.name = name);
            self.cancel_schedule_name_edit();
            return Ok(());
        }
        self.set_selected_schedule_name(&draft)?;
        self.cancel_schedule_name_edit();
        Ok(())
    }

    /// Whether the Schedule editor popup currently holds an unsaved draft.
    pub fn schedule_draft_open(&self) -> bool {
        self.ui.lock().unwrap().schedule_draft.is_some()
    }

    /// A copy of the open Schedule editor draft, if any.
    pub fn schedule_draft(&self) -> Option<ScheduleDraft> {
        self.ui.lock().unwrap().schedule_draft.clone()
    }

    /// Opens the Add schedule modal draft without touching saved settings.
    pub fn open_schedule_draft_new(&self) -> bool {
        let current = self.settings.current();
        let mut index = current.schedules.len() + 1;
        let mut id = format!("schedule-{index}");
        while current.schedules.iter().any(|schedule| schedule.id == id) {
            index += 1;
            id = format!("schedule-{index}");
        }
        let candidate = CleanupSchedule::new(
            id,
            format!("Cleanup schedule {index}"),
            ScheduleTrigger::Interval { minutes: 60 },
            current.operations.clone(),
        );
        self.cancel_schedule_name_edit();
        let mut ui = self.ui.lock().unwrap();
        ui.schedule_draft = Some(ScheduleDraft {
            schedule: candidate,
            original_index: None,
            error: None,
        });
        true
    }

    /// Opens the Edit schedule modal with a copy of one saved schedule.
    pub fn open_schedule_draft_existing(&self, index: usize) -> bool {
        let Some(schedule) = self.settings.current().schedules.get(index).cloned() else {
            return false;
        };
        self.cancel_schedule_name_edit();
        let mut ui = self.ui.lock().unwrap();
        ui.schedule_draft = Some(ScheduleDraft {
            schedule,
            original_index: Some(index),
            error: None,
        });
        true
    }

    /// Discards the open schedule draft and any in-progress name edit.
    pub fn cancel_schedule_draft(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.schedule_draft = None;
        ui.schedule_name_editing = false;
        ui.schedule_name_draft.clear();
        ui.schedule_name_caret = 0;
    }

    fn edit_schedule_draft(&self, edit: impl FnOnce(&mut CleanupSchedule)) -> bool {
        let mut ui = self.ui.lock().unwrap();
        if let Some(draft) = ui.schedule_draft.as_mut() {
            edit(&mut draft.schedule);
            draft.error = None;
            true
        } else {
            false
        }
    }

    fn set_schedule_draft_error(&self, message: String) {
        let mut ui = self.ui.lock().unwrap();
        if let Some(draft) = ui.schedule_draft.as_mut() {
            draft.error = Some(message);
        }
    }

    /// Validates and applies the open draft once, or keeps the draft open on
    /// validation or persistence failure.
    pub fn save_schedule_draft(&self) -> Result<(), String> {
        let Some(draft) = self.schedule_draft() else {
            return Ok(());
        };
        let mut candidate = draft.schedule;
        if candidate.name.chars().count() > 64 {
            candidate.name = candidate.name.chars().take(64).collect();
        }
        if let Err(error) = candidate.validate() {
            let message = error.to_string();
            self.set_schedule_draft_error(message.clone());
            self.set_status(format!("Schedule not saved: {message}"));
            return Err(message);
        }
        match draft.original_index {
            Some(index) => self.commit_schedule_draft_update(index, candidate),
            None => self.commit_schedule_draft_new(candidate),
        }
    }

    fn commit_schedule_draft_update(
        &self,
        index: usize,
        mut candidate: CleanupSchedule,
    ) -> Result<(), String> {
        let current = self.settings.current();
        let Some(previous) = current.schedules.get(index).cloned() else {
            let message = "That schedule no longer exists.".to_string();
            self.set_schedule_draft_error(message.clone());
            self.set_status(format!("Schedule not saved: {message}"));
            return Err(message);
        };
        candidate.id = previous.id.clone();
        candidate.last_run_ms = previous.last_run_ms;
        if candidate == previous {
            self.cancel_schedule_draft();
            self.set_schedule_selection(index);
            self.set_status("No schedule changes to save.");
            return Ok(());
        }
        let mut schedules = current.schedules.clone();
        schedules[index] = candidate.clone();
        if let Err(message) = self.save_schedule_list(schedules) {
            self.set_schedule_draft_error(message.clone());
            self.set_status(format!("The schedule could not be saved: {message}"));
            return Err(message);
        }
        if let Err(message) = self.apply_schedule_task_transition(Some(&previous), Some(&candidate))
        {
            let restore = self.save_schedule_list(current.schedules.clone());
            let text = match restore {
                Ok(()) => format!("Schedule could not be changed: {message}"),
                Err(error) => format!(
                    "Schedule could not be changed: {message} The previous state could not be restored: {error}"
                ),
            };
            self.set_schedule_draft_error(text.clone());
            self.set_status(text.clone());
            return Err(text);
        }
        self.cancel_schedule_draft();
        self.set_schedule_selection(index);
        self.set_status("Schedule updated.");
        Ok(())
    }

    fn commit_schedule_draft_new(&self, mut candidate: CleanupSchedule) -> Result<(), String> {
        let current = self.settings.current();
        candidate.last_run_ms = None;
        let schedules = match crate::schedules::add_schedule(&current.schedules, candidate.clone())
        {
            Ok(schedules) => schedules,
            Err(error) => {
                let message = error.to_string();
                self.set_schedule_draft_error(message.clone());
                self.set_status(format!("Schedule not added: {message}"));
                return Err(message);
            }
        };
        match self.settings.change(|settings| CleanerSettings {
            schedules,
            ..settings.clone()
        }) {
            Ok(()) => {}
            Err(error) => {
                let message = error.to_string();
                self.set_schedule_draft_error(message.clone());
                self.set_status(format!("The schedule could not be saved: {message}"));
                return Err(message);
            }
        }
        self.rebuild_schedule_runtime();
        if let Err(message) = self.apply_schedule_task_transition(None, Some(&candidate)) {
            let restore = self.save_schedule_list(current.schedules.clone());
            let text = match restore {
                Ok(()) => format!("Schedule could not be added: {message}"),
                Err(error) => format!(
                    "Schedule could not be added: {message} The previous state could not be restored: {error}"
                ),
            };
            self.set_schedule_draft_error(text.clone());
            self.set_status(text.clone());
            return Err(text);
        }
        self.cancel_schedule_draft();
        let count = self.settings.current().schedules.len();
        self.set_schedule_selection(count.saturating_sub(1));
        self.set_status(if candidate.enabled {
            "Schedule added and enabled."
        } else {
            "Schedule added (disabled by default)."
        });
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Capture-only: shows the cleanup page as running without starting work.
    pub fn capture_set_running(&self, running: bool) {
        self.running.store(running, Ordering::SeqCst);
    }

    /// Capture-only: supplies a synthetic last cleanup report for page captures.
    pub fn capture_set_last_run(&self, report: Option<CleanupReport>) {
        *self.last_run.lock().unwrap() = report;
    }

    pub fn status_text(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    pub fn set_status(&self, message: impl Into<String>) {
        *self.status.lock().unwrap() = message.into();
    }

    pub fn load_warning(&self) -> Option<String> {
        self.load_warning.lock().unwrap().clone()
    }

    pub fn last_run(&self) -> Option<CleanupReport> {
        self.last_run.lock().unwrap().clone()
    }

    pub fn latest_receipt(&self) -> Option<CleanupReceipt> {
        self.last_run
            .lock()
            .unwrap()
            .as_ref()
            .map(CleanupReceipt::from_report)
    }

    /// Preview rows for the current selection using the latest memory snapshot.
    pub fn cleanup_preview(&self) -> Vec<CleanupPreviewRow> {
        let operations = self.settings.current().operations;
        self.cleanup_preview_for(&operations)
    }

    /// Preview rows for an explicit operation list, labelled Estimate or Unavailable.
    pub fn cleanup_preview_for(&self, operations: &[MemoryOperation]) -> Vec<CleanupPreviewRow> {
        let mut snapshot = match self.memory.lock().unwrap().snapshot {
            Some(memory) => CleanupPreviewSnapshot::new()
                .with_available_physical_bytes(memory.available_physical_bytes)
                .with_total_physical_bytes(memory.total_physical_bytes),
            None => CleanupPreviewSnapshot::new(),
        };
        #[cfg(feature = "product")]
        if !self.diagnostic {
            for operation in operations {
                let measured = norlith_platform::memory::reclaim_candidate_bytes(*operation);
                if let Some(bytes) = measured {
                    snapshot = snapshot.with_candidate(*operation, bytes);
                }
            }
        }
        norlith_core::cleanup_plan::preview_rows(operations, &snapshot)
    }

    pub fn activity_records(&self) -> Vec<ActivityRecord> {
        self.activity.lock().unwrap().records().to_vec()
    }

    /// Active status filter for the Activity cleanup history browser.
    pub fn activity_filter(&self) -> crate::activity_store::ActivityFilter {
        self.ui.lock().unwrap().activity_filter
    }

    pub fn set_activity_filter(&self, filter: crate::activity_store::ActivityFilter) {
        let mut ui = self.ui.lock().unwrap();
        if ui.activity_filter != filter {
            ui.activity_filter = filter;
            ui.activity_page = 0;
        }
    }

    pub fn activity_expanded(&self) -> bool {
        self.ui.lock().unwrap().activity_expanded
    }

    pub fn toggle_activity_expanded(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.activity_expanded = !ui.activity_expanded;
        ui.activity_page = 0;
    }

    /// Zero-based page index of the expanded Activity history list.
    pub fn activity_page(&self) -> usize {
        self.ui.lock().unwrap().activity_page
    }

    pub fn set_activity_page(&self, page: usize, page_count: usize) {
        let mut ui = self.ui.lock().unwrap();
        ui.activity_page = page.min(page_count.saturating_sub(1));
    }

    pub fn step_activity_page(&self, forward: bool, page_count: usize) {
        let mut ui = self.ui.lock().unwrap();
        let last = page_count.saturating_sub(1);
        ui.activity_page = if forward {
            ui.activity_page.saturating_add(1).min(last)
        } else {
            ui.activity_page.saturating_sub(1)
        };
    }

    pub fn activity_load_warning(&self) -> Option<String> {
        self.activity.lock().unwrap().load_warning()
    }

    pub fn activity_is_persistent(&self) -> bool {
        self.activity.lock().unwrap().is_persistent()
    }

    pub fn clear_activity(&self) -> Result<(), String> {
        let result = self.activity.lock().unwrap().clear();
        match &result {
            Ok(()) => self.set_status("Activity runs cleared."),
            Err(error) => self.set_status(format!("Activity runs could not be cleared: {error}")),
        }
        result
    }

    pub fn alert_status(&self) -> AlertStatus {
        let settings = self.settings.current();
        let mut status = self.alert_bridge.lock().unwrap().status().clone();
        status.enabled = settings.health_alerts.enabled;
        status.quiet = crate::alerts::quiet_state(
            &settings.health_alerts,
            crate::alerts::local_minute_of_day(),
        );
        status
    }

    /// Evaluates live-only alert readings and updates the bridge cache.
    pub fn evaluate_alerts(
        &self,
        bundle: &TelemetryBundle,
        now_ms: u64,
        local_minute: u16,
    ) -> AlertOutput {
        let health = self.settings.current().health_alerts;
        let mut bridge = self.alert_bridge.lock().unwrap();
        bridge.evaluate_bundle(&health, bundle, now_ms, local_minute)
    }

    pub fn acknowledge_alert(&self, kind: AlertKind) -> Option<NotificationRequest> {
        self.alert_bridge.lock().unwrap().acknowledge(kind)
    }

    pub fn acknowledge_all_alerts(&self) -> Vec<NotificationRequest> {
        self.alert_bridge.lock().unwrap().acknowledge_all()
    }

    pub fn reset_alerts(&self) -> Vec<NotificationRequest> {
        self.alert_bridge.lock().unwrap().reset()
    }

    pub fn quiet_state(&self) -> QuietState {
        crate::alerts::quiet_state(
            &self.settings.current().health_alerts,
            crate::alerts::local_minute_of_day(),
        )
    }

    pub fn quiet_for_rail(&self) -> bool {
        self.quiet_state().quiet_for_rail()
    }

    fn change_health_alerts(
        &self,
        change: impl FnOnce(&mut HealthAlertSettings),
        message: impl FnOnce(&HealthAlertSettings) -> String,
    ) {
        let result = self.settings.change(|settings| {
            let mut health = settings.health_alerts.clone();
            change(&mut health);
            CleanerSettings {
                health_alerts: health,
                ..settings.clone()
            }
        });
        match result {
            Ok(()) => {
                let health = self.settings.current().health_alerts;
                self.set_status(message(&health));
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_alerts_enabled(&self) {
        let next = !self.settings.current().health_alerts.enabled;
        self.change_health_alerts(
            |health| health.enabled = next,
            |_| format!("Health alerts are {}.", if next { "on" } else { "off" }),
        );
    }

    pub fn adjust_alert_threshold(&self, field: AlertField, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        let health = self.settings.current().health_alerts;
        let before = match field {
            AlertField::MemoryUsed => health.memory_used_threshold_percent,
            AlertField::DiskFree => health.disk_free_threshold_percent,
            AlertField::BatteryLow => health.battery_low_threshold_percent,
            AlertField::BatteryHealth => health.battery_health_threshold_percent,
        };
        let next = (before + delta).clamp(0.0, 100.0);
        if !next.is_finite() || (next - before).abs() < f32::EPSILON {
            return;
        }
        self.change_health_alerts(
            |health| match field {
                AlertField::MemoryUsed => health.memory_used_threshold_percent = next,
                AlertField::DiskFree => health.disk_free_threshold_percent = next,
                AlertField::BatteryLow => health.battery_low_threshold_percent = next,
                AlertField::BatteryHealth => health.battery_health_threshold_percent = next,
            },
            |_| format!("Alert threshold: {next:.0}%."),
        );
    }

    pub fn adjust_alert_cooldown(&self, delta_minutes: i32) {
        let before = self.settings.current().health_alerts.cooldown_minutes;
        let next = (i64::from(before) + i64::from(delta_minutes)).clamp(0, 1_440) as u32;
        if next == before {
            return;
        }
        self.change_health_alerts(
            |health| health.cooldown_minutes = next,
            |_| format!("Alert cooldown: {next} min."),
        );
    }

    pub fn toggle_tray_notifications(&self) {
        let next = !self.settings.current().health_alerts.tray_notifications;
        self.change_health_alerts(
            |health| health.tray_notifications = next,
            |_| {
                format!(
                    "Tray notifications are {}.",
                    if next { "on" } else { "off" }
                )
            },
        );
    }

    pub fn toggle_quiet_mode(&self) {
        let next = !self.settings.current().health_alerts.quiet_mode_manual;
        self.set_quiet_mode(next);
    }

    pub fn set_quiet_mode(&self, manual: bool) {
        let changed = self.settings.current().health_alerts.quiet_mode_manual != manual;
        if !changed {
            return;
        }
        self.change_health_alerts(
            |health| health.quiet_mode_manual = manual,
            |_| format!("Quiet mode is {}.", if manual { "on" } else { "off" }),
        );
    }

    pub fn set_quiet_window_preset(&self, preset: u8) {
        let current = self.settings.current().health_alerts.quiet_window;
        let window = if preset == QUIET_WINDOW_CUSTOM_INDEX {
            match current {
                Some(window)
                    if quiet_window_preset_index(Some(window)) == QUIET_WINDOW_CUSTOM_INDEX =>
                {
                    Some(window)
                }
                _ => Some(QuietWindow {
                    start_minute: 21 * 60 + 30,
                    end_minute: 6 * 60 + 30,
                }),
            }
        } else {
            quiet_window_preset(preset)
        };
        if current == window {
            return;
        }
        self.change_health_alerts(
            |health| health.quiet_window = window,
            |_| match window {
                Some(window) => format!(
                    "Quiet hours: {}–{}.",
                    format_minute(window.start_minute),
                    format_minute(window.end_minute)
                ),
                None => "Quiet hours: off.".to_string(),
            },
        );
    }

    pub fn schedule_runtime(&self) -> ScheduleRuntime {
        self.schedule_runtime.lock().unwrap().clone()
    }

    fn rebuild_schedule_runtime(&self) {
        let settings = self.settings.current();
        *self.schedule_runtime.lock().unwrap() = ScheduleRuntime::new(&settings);
    }

    pub fn add_default_schedule(&self) -> Result<(), String> {
        let current = self.settings.current();
        let mut index = current.schedules.len() + 1;
        let mut id = format!("schedule-{index}");
        while current.schedules.iter().any(|schedule| schedule.id == id) {
            index += 1;
            id = format!("schedule-{index}");
        }
        let candidate = CleanupSchedule::new(
            id,
            format!("Cleanup schedule {index}"),
            ScheduleTrigger::Interval { minutes: 60 },
            current.operations.clone(),
        );
        self.add_schedule(candidate)
    }

    pub fn add_schedule(&self, candidate: CleanupSchedule) -> Result<(), String> {
        let current = self.settings.current();
        let schedules = match crate::schedules::add_schedule(&current.schedules, candidate) {
            Ok(schedules) => schedules,
            Err(error) => {
                let message = error.to_string();
                self.set_status(format!("Schedule not added: {message}"));
                return Err(message);
            }
        };
        match self.settings.change(|settings| CleanerSettings {
            schedules,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.rebuild_schedule_runtime();
                self.cancel_schedule_name_edit();
                let count = self.settings.current().schedules.len();
                self.set_schedule_selection(count.saturating_sub(1));
                self.set_status("Schedule added (disabled by default).");
                Ok(())
            }
            Err(error) => {
                let message = error.to_string();
                self.set_status(format!("The schedule could not be saved: {message}"));
                Err(message)
            }
        }
    }

    fn save_schedule_list(&self, schedules: Vec<CleanupSchedule>) -> Result<(), String> {
        self.settings
            .change(|settings| CleanerSettings {
                schedules,
                ..settings.clone()
            })
            .map_err(|error| error.to_string())?;
        self.rebuild_schedule_runtime();
        Ok(())
    }

    /// Applies the Task Scheduler side of a schedule transition. The diagnostic build
    /// never touches Task Scheduler.
    #[cfg(feature = "product")]
    fn apply_schedule_task_transition(
        &self,
        previous: Option<&CleanupSchedule>,
        next: Option<&CleanupSchedule>,
    ) -> Result<(), String> {
        if self.diagnostic {
            return Ok(());
        }
        let previous_had_task = previous.is_some_and(|schedule| {
            schedule.enabled && schedule_trigger_uses_task_scheduler(schedule.trigger)
        });
        let next_has_task = next.is_some_and(|schedule| {
            schedule.enabled && schedule_trigger_uses_task_scheduler(schedule.trigger)
        });
        if let Some(next) = next {
            if next_has_task {
                let (executable, user) = current_schedule_task_identity()?;
                crate::schedules::register_schedule_task(&executable, &user, next)
                    .map_err(|error| error.to_string())?;
                return Ok(());
            }
        }
        if previous_had_task {
            if let Some(previous) = previous {
                let (_, user) = current_schedule_task_identity()?;
                crate::schedules::unregister_schedule_task(&user, &previous.id)
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }

    #[cfg(not(feature = "product"))]
    fn apply_schedule_task_transition(
        &self,
        _previous: Option<&CleanupSchedule>,
        _next: Option<&CleanupSchedule>,
    ) -> Result<(), String> {
        Ok(())
    }

    fn restore_schedule_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        let current = self.settings.current();
        let schedules = crate::schedules::set_schedule_enabled(&current.schedules, id, enabled)
            .map_err(|error| error.to_string())?;
        self.save_schedule_list(schedules)
    }

    pub fn toggle_schedule_at(&self, index: usize) -> Result<(), String> {
        let current = self.settings.current();
        let Some(schedule) = current.schedules.get(index).cloned() else {
            let message = "That schedule no longer exists.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        let id = schedule.id.clone();
        let target_enabled = !schedule.enabled;
        let schedules =
            match crate::schedules::set_schedule_enabled(&current.schedules, &id, target_enabled) {
                Ok(schedules) => schedules,
                Err(error) => {
                    let message = error.to_string();
                    self.set_status(format!("Schedule not changed: {message}"));
                    return Err(message);
                }
            };
        let updated = schedules
            .iter()
            .find(|candidate| candidate.id == id)
            .cloned()
            .unwrap_or_else(|| schedule.clone());
        if let Err(message) = self.save_schedule_list(schedules) {
            self.set_status(format!("The schedule could not be saved: {message}"));
            return Err(message);
        }
        if let Err(message) = self.apply_schedule_task_transition(Some(&schedule), Some(&updated)) {
            let restore = self.restore_schedule_enabled(&id, schedule.enabled);
            let text = match restore {
                Ok(()) => format!(
                    "Schedule could not be {}: {message}",
                    if target_enabled { "enabled" } else { "disabled" }
                ),
                Err(error) => format!(
                    "Schedule could not be {}: {message} The previous state could not be restored: {error}",
                    if target_enabled { "enabled" } else { "disabled" }
                ),
            };
            self.set_status(text.clone());
            return Err(text);
        }
        self.set_status(format!(
            "Schedule {}.",
            if target_enabled {
                "enabled"
            } else {
                "disabled"
            }
        ));
        Ok(())
    }

    pub fn remove_schedule_at(&self, index: usize) -> Result<(), String> {
        let current = self.settings.current();
        let Some(schedule) = current.schedules.get(index).cloned() else {
            let message = "That schedule no longer exists.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        let id = schedule.id.clone();
        let schedules = match crate::schedules::remove_schedule(&current.schedules, &id) {
            Ok(schedules) => schedules,
            Err(error) => {
                let message = error.to_string();
                self.set_status(format!("Schedule not removed: {message}"));
                return Err(message);
            }
        };
        if let Err(message) = self.save_schedule_list(schedules) {
            self.set_status(format!("The schedule could not be saved: {message}"));
            return Err(message);
        }
        if let Err(message) = self.apply_schedule_task_transition(Some(&schedule), None) {
            let restore = self.save_schedule_list(current.schedules.clone());
            let text = match restore {
                Ok(()) => format!("Schedule could not be removed: {message}"),
                Err(error) => format!(
                    "Schedule could not be removed: {message} The schedule could not be restored: {error}"
                ),
            };
            self.set_status(text.clone());
            return Err(text);
        }
        self.set_status("Schedule removed.");
        self.cancel_schedule_name_edit();
        let remaining = self.settings.current().schedules.len();
        if remaining == 0 {
            self.set_schedule_selection(0);
        } else if self.schedule_selection() >= remaining {
            self.set_schedule_selection(remaining - 1);
        }
        Ok(())
    }

    pub fn cycle_schedule_trigger(&self, index: usize) -> Result<(), String> {
        let current = self.settings.current();
        let Some(previous) = current.schedules.get(index).cloned() else {
            let message = "That schedule no longer exists.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        let mut schedules = current.schedules.clone();
        let Some(schedule) = schedules.get_mut(index) else {
            let message = "That schedule no longer exists.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        schedule.trigger = match schedule.trigger {
            ScheduleTrigger::SignIn => ScheduleTrigger::Interval { minutes: 60 },
            ScheduleTrigger::Interval { .. } => ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
            ScheduleTrigger::LowMemory { .. } => ScheduleTrigger::SignIn,
        };
        if let Err(error) = schedule.validate() {
            let message = error.to_string();
            self.set_status(format!("Schedule not changed: {message}"));
            return Err(message);
        }
        let updated = schedule.clone();
        if let Err(message) = self.save_schedule_list(schedules) {
            self.set_status(format!("The schedule could not be saved: {message}"));
            return Err(message);
        }
        if let Err(message) = self.apply_schedule_task_transition(Some(&previous), Some(&updated)) {
            let restore = self.save_schedule_list(current.schedules.clone());
            let text = match restore {
                Ok(()) => format!("Schedule could not be changed: {message}"),
                Err(error) => format!(
                    "Schedule could not be changed: {message} The previous state could not be restored: {error}"
                ),
            };
            self.set_status(text.clone());
            return Err(text);
        }
        self.set_status("Schedule trigger changed.");
        Ok(())
    }

    fn edit_schedule_at(
        &self,
        index: usize,
        update_task: bool,
        edit: impl FnOnce(&mut CleanupSchedule),
    ) -> Result<(), String> {
        let current = self.settings.current();
        let Some(previous) = current.schedules.get(index).cloned() else {
            let message = "That schedule no longer exists.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        let mut candidate = previous.clone();
        edit(&mut candidate);
        if candidate.name.chars().count() > 64 {
            candidate.name = candidate.name.chars().take(64).collect();
        }
        if previous.enabled {
            if let Err(error) = candidate.validate() {
                let message = error.to_string();
                self.set_status(format!("Schedule not changed: {message}"));
                return Err(message);
            }
        }
        if candidate == previous {
            return Ok(());
        }
        let mut schedules = current.schedules.clone();
        schedules[index] = candidate.clone();
        if let Err(message) = self.save_schedule_list(schedules) {
            self.set_status(format!("The schedule could not be saved: {message}"));
            return Err(message);
        }
        if update_task {
            if let Err(message) =
                self.apply_schedule_task_transition(Some(&previous), Some(&candidate))
            {
                let restore = self.save_schedule_list(current.schedules.clone());
                let text = match restore {
                    Ok(()) => format!("Schedule could not be changed: {message}"),
                    Err(error) => format!(
                        "Schedule could not be changed: {message} The previous state could not be restored: {error}"
                    ),
                };
                self.set_status(text.clone());
                return Err(text);
            }
        }
        self.set_status("Schedule updated.");
        Ok(())
    }

    /// The schedule row the Settings editor currently shows, clamped to the list.
    pub fn selected_schedule_index(&self) -> Option<usize> {
        let schedules = self.settings.current().schedules;
        if schedules.is_empty() {
            None
        } else {
            Some(self.schedule_selection().min(schedules.len() - 1))
        }
    }

    pub fn select_schedule_relative(&self, delta: i32) {
        let count = self.settings.current().schedules.len();
        if count == 0 {
            return;
        }
        self.cancel_schedule_name_edit();
        let current = self.schedule_selection().min(count - 1) as i64;
        let next = (current + i64::from(delta)).rem_euclid(count as i64) as usize;
        self.set_schedule_selection(next);
    }

    pub fn selected_schedule(&self) -> Option<CleanupSchedule> {
        let index = self.selected_schedule_index()?;
        self.settings.current().schedules.get(index).cloned()
    }

    pub fn set_selected_schedule_trigger(&self, kind: u8) {
        let trigger = match kind {
            1 => ScheduleTrigger::Interval { minutes: 60 },
            2 => ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            },
            _ => ScheduleTrigger::SignIn,
        };
        if self.edit_schedule_draft(|schedule| schedule.trigger = trigger) {
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, true, |schedule| {
            schedule.trigger = trigger;
        });
    }

    /// Switches between the two primary schedule types: memory level and time.
    pub fn set_selected_schedule_kind(&self, memory_level: bool) {
        let apply = |schedule: &mut CleanupSchedule| {
            schedule.trigger = if memory_level {
                match schedule.trigger {
                    ScheduleTrigger::LowMemory { threshold_percent } => {
                        ScheduleTrigger::LowMemory { threshold_percent }
                    }
                    _ => ScheduleTrigger::LowMemory {
                        threshold_percent: 85.0,
                    },
                }
            } else {
                match schedule.trigger {
                    ScheduleTrigger::SignIn => ScheduleTrigger::SignIn,
                    ScheduleTrigger::Interval { minutes } => ScheduleTrigger::Interval { minutes },
                    ScheduleTrigger::LowMemory { .. } => ScheduleTrigger::Interval { minutes: 60 },
                }
            };
        };
        if self.schedule_draft_open() {
            self.edit_schedule_draft(apply);
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, true, apply);
    }

    pub fn adjust_selected_schedule_trigger_value(&self, delta: i32) {
        let apply = |schedule: &mut CleanupSchedule| {
            schedule.trigger = match schedule.trigger {
                ScheduleTrigger::SignIn => ScheduleTrigger::SignIn,
                ScheduleTrigger::Interval { minutes } => {
                    let next = (i64::from(minutes) + i64::from(delta)).clamp(5, 1440);
                    ScheduleTrigger::Interval {
                        minutes: next as u32,
                    }
                }
                ScheduleTrigger::LowMemory { threshold_percent } => {
                    let next = (threshold_percent.round() as i64 + i64::from(delta)).clamp(5, 100);
                    ScheduleTrigger::LowMemory {
                        threshold_percent: next as f32,
                    }
                }
            };
        };
        if self.schedule_draft_open() {
            self.edit_schedule_draft(apply);
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, true, apply);
    }

    pub fn adjust_selected_schedule_cooldown(&self, delta: i32) {
        let apply = |schedule: &mut CleanupSchedule| {
            let next = (i64::from(schedule.cooldown_minutes) + i64::from(delta)).clamp(0, 1440);
            schedule.cooldown_minutes = next as u32;
        };
        if self.schedule_draft_open() {
            self.edit_schedule_draft(apply);
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, false, apply);
    }

    pub fn toggle_selected_schedule_operation(&self, operation_index: usize) {
        let Some(operation) = MemoryOperation::ALL.get(operation_index).copied() else {
            return;
        };
        let apply = |schedule: &mut CleanupSchedule| {
            if let Some(position) = schedule
                .operations
                .iter()
                .position(|item| *item == operation)
            {
                schedule.operations.remove(position);
            } else {
                schedule.operations.push(operation);
                let ordered = MemoryOperationCatalog::in_execution_order(&schedule.operations);
                schedule.operations = ordered;
            }
        };
        if self.schedule_draft_open() {
            self.edit_schedule_draft(apply);
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, false, apply);
    }

    pub fn toggle_selected_schedule_protected(&self, candidate_index: usize) {
        let Some(name) = PROTECTED_PROCESS_CANDIDATES.get(candidate_index) else {
            return;
        };
        let name = name.to_string();
        let apply = |schedule: &mut CleanupSchedule| {
            if let Some(position) = schedule
                .protected_process_names
                .iter()
                .position(|item| item.eq_ignore_ascii_case(&name))
            {
                schedule.protected_process_names.remove(position);
            } else {
                schedule.protected_process_names.push(name.clone());
            }
        };
        if self.schedule_draft_open() {
            self.edit_schedule_draft(apply);
            return;
        }
        let Some(index) = self.selected_schedule_index() else {
            return;
        };
        let _ = self.edit_schedule_at(index, false, apply);
    }

    pub fn set_schedule_name_at(&self, index: usize, name: &str) -> Result<(), String> {
        if self.schedule_draft_open() {
            let name: String = name.chars().take(64).collect();
            self.edit_schedule_draft(|schedule| schedule.name = name);
            return Ok(());
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            let message = "Enter a name for this schedule.".to_string();
            self.set_status(message.clone());
            return Err(message);
        }
        let name: String = name.chars().take(64).collect();
        self.edit_schedule_at(index, false, |schedule| {
            schedule.name = name;
        })
    }

    pub fn set_selected_schedule_name(&self, name: &str) -> Result<(), String> {
        if self.schedule_draft_open() {
            let name: String = name.chars().take(64).collect();
            self.edit_schedule_draft(|schedule| schedule.name = name);
            return Ok(());
        }
        let Some(index) = self.selected_schedule_index() else {
            return Ok(());
        };
        self.set_schedule_name_at(index, name)
    }

    pub fn toggle_selected_schedule(&self) -> Result<(), String> {
        if self.edit_schedule_draft(|schedule| schedule.enabled = !schedule.enabled) {
            return Ok(());
        }
        let Some(index) = self.selected_schedule_index() else {
            let message = "Add a schedule first.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        self.toggle_schedule_at(index)
    }

    pub fn remove_selected_schedule(&self) -> Result<(), String> {
        let Some(index) = self.selected_schedule_index() else {
            let message = "Add a schedule first.".to_string();
            self.set_status(message.clone());
            return Err(message);
        };
        self.remove_schedule_at(index)
    }

    pub fn toggle_protected_process_name(&self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let current = self.settings.current();
        let mut names = current.protected_process_names.clone();
        if let Some(position) = names
            .iter()
            .position(|item| item.eq_ignore_ascii_case(trimmed))
        {
            names.remove(position);
        } else {
            names.push(trimmed.to_string());
        }
        self.set_protected_process_names(&names);
    }

    /// Saved protected names that are not among the three quick candidates.
    pub fn custom_protected_process_names(&self) -> Vec<String> {
        self.settings
            .current()
            .protected_process_names
            .into_iter()
            .filter(|name| {
                !PROTECTED_PROCESS_CANDIDATES
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(name.trim()))
            })
            .collect()
    }

    pub fn protected_name_editing(&self) -> bool {
        self.ui.lock().unwrap().protected_name_editing
    }

    pub fn protected_name_draft(&self) -> String {
        self.ui.lock().unwrap().protected_name_draft.clone()
    }

    pub fn begin_protected_name_edit(&self) -> bool {
        self.ui.lock().unwrap().protected_name_editing = true;
        true
    }

    pub fn end_protected_name_edit(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.protected_name_editing = false;
        ui.protected_name_draft.clear();
    }

    pub fn append_protected_name(&self, text: &str) {
        let mut ui = self.ui.lock().unwrap();
        if !ui.protected_name_editing {
            return;
        }
        let cleaned: String = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        if cleaned.is_empty() {
            return;
        }
        if ui.protected_name_draft.chars().count() < 128 {
            ui.protected_name_draft.push_str(&cleaned);
            ui.protected_name_draft = ui.protected_name_draft.chars().take(128).collect();
        }
    }

    pub fn backspace_protected_name(&self) {
        let mut ui = self.ui.lock().unwrap();
        if ui.protected_name_editing {
            ui.protected_name_draft.pop();
        }
    }

    pub fn clear_protected_name(&self) {
        self.ui.lock().unwrap().protected_name_draft.clear();
    }

    /// Validates the typed name and adds it to the protected list. Clears the
    /// field and ends editing on success; keeps the draft on failure.
    pub fn commit_protected_name(&self) -> Result<String, String> {
        let draft = self.protected_name_draft();
        let name = normalize_protected_process_name(&draft).map_err(str::to_string)?;
        let current = self.settings.current();
        let already = current
            .protected_process_names
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&name));
        if !already {
            let mut names = current.protected_process_names.clone();
            names.push(name.clone());
            self.set_protected_process_names(&names);
        }
        self.end_protected_name_edit();
        Ok(name)
    }

    pub fn remove_custom_protected_process(&self, index: usize) {
        let custom = self.custom_protected_process_names();
        let Some(name) = custom.get(index) else {
            return;
        };
        let current = self.settings.current();
        let names: Vec<String> = current
            .protected_process_names
            .into_iter()
            .filter(|item| !item.eq_ignore_ascii_case(name))
            .collect();
        self.set_protected_process_names(&names);
    }

    pub fn set_protected_process_names(&self, names: &[String]) {
        let mut cleaned: Vec<String> = Vec::new();
        for name in names {
            let trimmed = name.trim();
            if trimmed.is_empty()
                || cleaned
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(trimmed))
            {
                continue;
            }
            cleaned.push(trimmed.to_string());
        }
        match self.settings.change(|settings| CleanerSettings {
            protected_process_names: cleaned,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.rebuild_schedule_runtime();
                self.set_status("Protected process list saved.");
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Registers enabled sign-in and interval schedule tasks. The diagnostic build
    /// always refuses and never touches Task Scheduler.
    pub fn register_schedule_tasks(
        &self,
        executable_path: &str,
        user_id: &str,
    ) -> Result<Vec<String>, String> {
        if self.diagnostic {
            return Err(
                "Task Scheduler registration is unavailable in the diagnostic build.".to_string(),
            );
        }
        let runtime = self.schedule_runtime.lock().unwrap().clone();
        runtime
            .register_enabled(executable_path, user_id)
            .map_err(|error| error.to_string())
    }

    /// Removes one schedule's Task Scheduler task. The diagnostic build refuses.
    pub fn unregister_schedule_task(
        &self,
        user_id: &str,
        schedule_id: &str,
    ) -> Result<String, String> {
        if self.diagnostic {
            return Err(
                "Task Scheduler removal is unavailable in the diagnostic build.".to_string(),
            );
        }
        crate::schedules::unregister_schedule_task(user_id, schedule_id)
            .map_err(|error| error.to_string())
    }

    pub fn evaluate_schedules(
        &self,
        now_ms: u64,
        unix_ms: u64,
        memory_used_percent: Option<f32>,
        sign_in_trigger: bool,
    ) -> Vec<DueSchedule> {
        self.schedule_runtime.lock().unwrap().evaluate(
            now_ms,
            unix_ms,
            memory_used_percent,
            sign_in_trigger,
        )
    }

    /// Records a completed scheduled run in Activity and updates its last-run time.
    pub fn record_scheduled_report(
        &self,
        report: &CleanupReport,
        schedule_id: &str,
        schedule_name: &str,
        finished_unix_ms: u64,
    ) -> Result<(), String> {
        let known = self
            .settings
            .current()
            .schedules
            .iter()
            .any(|schedule| schedule.id == schedule_id);
        if !known {
            let message = format!("Unknown schedule: {schedule_id}");
            self.set_status(message.clone());
            return Err(message);
        }
        let source = ActivitySource::Scheduled {
            schedule_id: schedule_id.to_string(),
            schedule_name: schedule_name.to_string(),
        };
        let record = ActivityRecord::from_report(report, source);
        if let Err(error) = self.activity.lock().unwrap().push(record) {
            let message = format!("Activity could not be saved: {error}");
            self.set_status(message.clone());
            return Err(message);
        }
        let result = self.settings.change(|settings| {
            let mut schedules = settings.schedules.clone();
            if let Some(schedule) = schedules
                .iter_mut()
                .find(|schedule| schedule.id == schedule_id)
            {
                schedule.last_run_ms = Some(finished_unix_ms);
            }
            CleanerSettings {
                schedules,
                ..settings.clone()
            }
        });
        match result {
            Ok(()) => {
                self.rebuild_schedule_runtime();
                Ok(())
            }
            Err(error) => {
                let message = error.to_string();
                self.set_status(format!("The schedule run could not be saved: {message}"));
                Err(message)
            }
        }
    }

    /// Builds a local export document from real recorded cleanup runs and stored history.
    ///
    /// Cleanup rows keep their `Live` provenance and history series keep the
    /// `History` label; nothing here relabels or upgrades a row. Preview and
    /// estimate values are never stored in history, so they cannot be exported
    /// as Live, and no process paths or secrets are read from either source.
    pub fn export_document(
        &self,
        history: &HistoryStore,
        range: Range,
        exported_at_ms: u64,
    ) -> ReportDocument {
        let records = self.activity.lock().unwrap().records().to_vec();
        let rows = build_export_rows(&records, history, range, exported_at_ms);
        ReportDocument::new(exported_at_ms, range.name(), rows)
    }

    /// Exports local activity and history data through the native Save dialog.
    ///
    /// The diagnostic build exports the same in-memory data and writes only the
    /// file the user picks; it never touches its own history or settings files.
    pub fn export_report(
        &self,
        history: &HistoryStore,
        json: bool,
        range: Range,
    ) -> Result<std::path::PathBuf, String> {
        use norlith_platform::export::{save_report, ExportFormat};
        let now = crate::activity_store::system_time_to_unix_ms(std::time::SystemTime::now());
        let document = self.export_document(history, range, now);
        let format = if json {
            ExportFormat::Json
        } else {
            ExportFormat::Csv
        };
        let contents = if json {
            document.to_json()
        } else {
            document.to_csv()
        };
        match save_report("norlith-report", format, &contents) {
            Ok(path) => {
                self.set_status(format!(
                    "Exported {} rows to {}.",
                    document.rows.len(),
                    path.display()
                ));
                Ok(path)
            }
            Err(error) => {
                let message = export_error_message(&error);
                self.set_status(message.clone());
                Err(message)
            }
        }
    }

    pub fn request_cleanup(&self) {
        let shell = self.self_ref.lock().unwrap().upgrade();
        if let Some(shell) = shell {
            shell.start_cleanup();
        } else {
            self.set_status("Cleanup is unavailable.");
        }
    }

    /// Applies a page command directly. The host should intercept cleanup and
    /// destructive commands to open their confirmation dialogs first, and must
    /// clear the stored metric history itself for `ClearHistory`.
    pub fn apply_page_command(&self, command: PageCommand) {
        match command {
            PageCommand::ToggleOperation(index) => {
                if let Some(operation) = MemoryOperation::ALL.get(index).copied() {
                    self.toggle_operation(operation);
                }
            }
            PageCommand::ApplyPreset(index) => {
                let preset = match index {
                    0 => CleanupPreset::Conservative,
                    1 => CleanupPreset::Advanced,
                    _ => CleanupPreset::Custom,
                };
                self.apply_preset(preset);
            }
            PageCommand::CyclePreset => {
                let next = match CleanupPresetCatalog::name_for(&self.settings.current().operations)
                {
                    CleanupPreset::Conservative => CleanupPreset::Advanced,
                    CleanupPreset::Advanced => CleanupPreset::Custom,
                    CleanupPreset::Custom => CleanupPreset::Conservative,
                };
                self.apply_preset(next);
            }
            PageCommand::StartCleanup => self.request_cleanup(),
            PageCommand::ClearActivity => {
                let _ = self.clear_activity();
            }
            PageCommand::ClearHistory => {}
            PageCommand::ClearUsage => {}
            PageCommand::GoLive => {}
            PageCommand::ReplayOnboarding | PageCommand::ReplayWhatsNew => {}
            PageCommand::ExportUsage { json } => {
                let _ = self.export_usage_archive(json);
            }
            PageCommand::PreviousUsageMonth => {
                self.update_usage_calendar(|state| state.navigate_month(-1));
            }
            PageCommand::NextUsageMonth => {
                self.update_usage_calendar(|state| state.navigate_month(1));
            }
            PageCommand::UsageToday => {
                let today = norlith_core::usage::utc_day_index_from_ms(
                    crate::activity_store::system_time_to_unix_ms(std::time::SystemTime::now())
                        as i64,
                );
                self.update_usage_calendar(|state| state.go_to_today(today));
            }
            PageCommand::SelectUsageDate { day } => {
                self.update_usage_calendar(|state| state.select_day(day));
            }
            PageCommand::BeginUsageSearchEdit => {
                self.begin_usage_search_edit();
            }
            PageCommand::ClearUsageSearch => self.clear_usage_search(),
            PageCommand::BeginProcessSearchEdit => {
                self.begin_process_search_edit();
            }
            PageCommand::ClearProcessSearch => self.clear_process_search(),
            PageCommand::SetUsageSort(key) => self.set_usage_sort(key),
            PageCommand::ToggleUsageSortDirection => self.toggle_usage_sort_direction(),
            PageCommand::SetDataChartMode { section, mode } => {
                self.set_data_chart_mode(section, mode)
            }
            PageCommand::CycleDataChartMode(section) => {
                let next = self.data_chart_mode(section).next();
                self.set_data_chart_mode(section, next);
            }
            PageCommand::AdjustChartHeight(delta_dip) => {
                self.adjust_chart_height(delta_dip);
            }
            PageCommand::ResetChartHeight => {
                self.reset_chart_height();
            }
            PageCommand::SetChartFillDirection(direction) => {
                self.set_chart_fill_direction(direction)
            }
            PageCommand::SetRetentionMode(mode) => self.set_retention_mode(mode),
            PageCommand::ToggleBootRecorder
            | PageCommand::StartRecorderService
            | PageCommand::StopRecorderService
            | PageCommand::RemoveRecorderRegistration
            | PageCommand::DeleteRecorderData
            | PageCommand::RefreshRecorderStatus
            | PageCommand::CheckForUpdates
            | PageCommand::DownloadUpdate
            | PageCommand::InstallUpdateAndRestart
            | PageCommand::OpenLatestReleasePage => {}
            PageCommand::JumpSettingsSection(section)
            | PageCommand::SelectSettingsSection(section) => self.select_settings_section(section),
            PageCommand::ToggleSettingsSectionMenu => self.toggle_settings_section_menu(),
            PageCommand::ResumeChartView => {}
            PageCommand::Export { range, json } => {
                let _ = (range, json);
                self.set_status("Open Export from Activity to choose where to save the report.");
            }
            PageCommand::SetTheme(theme) => self.set_theme(theme),
            PageCommand::SetSystemDarkAmoled(amoled) => self.set_system_dark_amoled(amoled),
            PageCommand::CycleSystemDarkAmoled => {
                let next = !self.settings.current().system_dark_amoled;
                self.set_system_dark_amoled(next);
            }
            PageCommand::CycleTheme => {
                let next = match self.settings.current().theme {
                    AppTheme::System => AppTheme::Light,
                    AppTheme::Light => AppTheme::Dark,
                    AppTheme::Dark => AppTheme::Amoled,
                    AppTheme::Amoled => AppTheme::System,
                };
                self.set_theme(next);
            }
            PageCommand::SetIconPack(pack) => self.set_icon_pack(pack),
            PageCommand::CycleIconPack => {
                let current = self.settings.current().icon_pack;
                let index = IconPack::ALL
                    .iter()
                    .position(|pack| *pack == current)
                    .unwrap_or(0);
                self.set_icon_pack(IconPack::ALL[(index + 1) % IconPack::ALL.len()]);
            }
            PageCommand::ToggleAutoStart => self.toggle_auto_start(),
            PageCommand::ToggleCloseToTray => self.toggle_close_to_tray(),
            PageCommand::ToggleRailEnabled => self.toggle_rail_enabled(),
            PageCommand::SetRailEdge(edge) => self.set_rail_edge(edge),
            PageCommand::CycleRailEdge => {
                let next = match self.settings.current().rail_edge {
                    RailEdge::Left => RailEdge::Right,
                    RailEdge::Right => RailEdge::Left,
                };
                self.set_rail_edge(next);
            }
            PageCommand::SetRailSize(dip) => self.set_rail_size(dip),
            PageCommand::CycleRailSize => {
                self.set_rail_size(next_rail_size(self.settings.current().rail_size_dip));
            }
            PageCommand::SetAppUiScale(percent) => self.set_app_ui_scale(percent),
            PageCommand::CycleAppUiScale => {
                self.set_app_ui_scale(next_scale_step(
                    self.settings.current().app_ui_scale_percent,
                    &APP_UI_SCALE_STEPS,
                ));
            }
            PageCommand::SetAppTextScale(percent) => self.set_app_text_scale(percent),
            PageCommand::CycleAppTextScale => {
                self.set_app_text_scale(next_scale_step(
                    self.settings.current().app_text_scale_percent,
                    &APP_TEXT_SCALE_STEPS,
                ));
            }
            PageCommand::SetRailTextScale(percent) => self.set_rail_text_scale(percent),
            PageCommand::CycleRailTextScale => {
                self.set_rail_text_scale(next_scale_step(
                    self.settings.current().rail_text_scale_percent,
                    &RAIL_TEXT_SCALE_STEPS,
                ));
            }
            PageCommand::SetRailPosition(percent) => self.set_rail_position_percent(percent),
            PageCommand::SetRailVariant(variant) => self.set_rail_variant(variant),
            PageCommand::CycleRailVariant => self.cycle_rail_variant(),
            PageCommand::SetRailTheme(theme) => self.set_rail_theme(theme),
            PageCommand::CycleRailTheme => self.cycle_rail_theme(),
            PageCommand::ToggleRailGradientRings => self.toggle_rail_gradient_rings(),
            PageCommand::CycleRailAccent { slot, delta } => self.cycle_rail_accent(slot, delta),
            PageCommand::AdjustRailTiming { field, delta_ms } => {
                self.adjust_rail_timing(field, delta_ms)
            }
            PageCommand::SetRailVisualStyle(style) => self.set_rail_visual_style(style),
            PageCommand::CycleRailVisualStyle => self.cycle_rail_visual_style(),
            PageCommand::ToggleRailMusicAutohide => self.toggle_rail_music_autohide(),
            PageCommand::ToggleRailItem(metric) => self.toggle_rail_item(metric),
            PageCommand::MoveRailMetric { metric, delta } => self.move_rail_metric(metric, delta),
            PageCommand::SetUpdateLatency(ms) => self.set_update_latency_ms(ms),
            PageCommand::ToggleUpdateLatencyMenu => self.toggle_update_latency_open(),
            PageCommand::SelectProcess(pid) => self.select_process(pid),
            PageCommand::SortProcesses(key) => self.sort_processes_by(key),
            PageCommand::ToggleProcessSortDirection => self.toggle_process_sort_direction(),
            PageCommand::ToggleAlertsEnabled => self.toggle_alerts_enabled(),
            PageCommand::AdjustAlertThreshold {
                field,
                delta_percent,
            } => self.adjust_alert_threshold(field, delta_percent as f32),
            PageCommand::AdjustAlertHysteresis {
                field,
                delta_percent,
            } => self.adjust_alert_hysteresis(field, delta_percent as f32),
            PageCommand::AdjustAlertCooldown(delta) => self.adjust_alert_cooldown(delta),
            PageCommand::ToggleTrayNotifications => self.toggle_tray_notifications(),
            PageCommand::ToggleQuietMode => self.toggle_quiet_mode(),
            PageCommand::SetQuietWindowPreset(preset) => self.set_quiet_window_preset(preset),
            PageCommand::CycleQuietWindowPreset => {
                let current =
                    quiet_window_preset_index(self.settings.current().health_alerts.quiet_window);
                self.set_quiet_window_preset((current + 1) % (QUIET_WINDOW_CUSTOM_INDEX + 1));
            }
            PageCommand::AdjustQuietWindow {
                start,
                delta_minutes,
            } => self.adjust_quiet_window(start, delta_minutes),
            PageCommand::OpenSchedule => {}
            PageCommand::AddSchedule => {
                let _ = self.open_schedule_draft_new();
            }
            PageCommand::ToggleSchedule(index) => {
                let _ = self.toggle_schedule_at(index);
            }
            PageCommand::RemoveSchedule(index) => {
                let _ = self.remove_schedule_at(index);
            }
            PageCommand::CycleScheduleTrigger(index) => {
                let _ = self.cycle_schedule_trigger(index);
            }
            PageCommand::EditSchedule(index) => {
                let _ = self.open_schedule_draft_existing(index);
            }
            PageCommand::SelectSchedule(delta) => self.select_schedule_relative(delta),
            PageCommand::PreviousScheduleMonth => {
                self.update_schedule_calendar(|state| state.navigate_month(-1))
            }
            PageCommand::NextScheduleMonth => {
                self.update_schedule_calendar(|state| state.navigate_month(1))
            }
            PageCommand::ScheduleToday => {
                self.update_schedule_calendar(|state| state.go_to_today())
            }
            PageCommand::SelectScheduleDate { year, month, day } => {
                self.update_schedule_calendar(|state| {
                    if let Some(date) = ScheduleDate::new(year, month, day) {
                        state.select_date(date);
                    }
                })
            }
            PageCommand::BeginScheduleNameEdit => {}
            PageCommand::SetSelectedScheduleTrigger(kind) => {
                self.set_selected_schedule_trigger(kind);
            }
            PageCommand::SetScheduleTriggerKind(memory_level) => {
                self.set_selected_schedule_kind(memory_level);
            }
            PageCommand::AdjustScheduleTriggerValue(delta) => {
                self.adjust_selected_schedule_trigger_value(delta);
            }
            PageCommand::AdjustScheduleCooldown(delta) => {
                self.adjust_selected_schedule_cooldown(delta);
            }
            PageCommand::ToggleScheduleOperation(operation_index) => {
                self.toggle_selected_schedule_operation(operation_index);
            }
            PageCommand::ToggleScheduleProtected(candidate_index) => {
                self.toggle_selected_schedule_protected(candidate_index);
            }
            PageCommand::ToggleSelectedSchedule => {
                let _ = self.toggle_selected_schedule();
            }
            PageCommand::RemoveSelectedSchedule => {
                let _ = self.remove_selected_schedule();
            }
            PageCommand::SaveScheduleDraft => {
                let _ = self.save_schedule_draft();
            }
            PageCommand::DiscardScheduleDraft => {
                self.cancel_schedule_draft();
            }
            PageCommand::ToggleProtectedProcess(index) => {
                if let Some(name) = PROTECTED_PROCESS_CANDIDATES.get(index) {
                    self.toggle_protected_process_name(name);
                }
            }
            PageCommand::SetActivityFilter(filter) => self.set_activity_filter(filter),
            PageCommand::CycleActivityFilter => {
                let current = self.activity_filter();
                let index = crate::activity_store::ActivityFilter::ALL
                    .iter()
                    .position(|filter| *filter == current)
                    .unwrap_or(0);
                let next = crate::activity_store::ActivityFilter::ALL
                    [(index + 1) % crate::activity_store::ActivityFilter::ALL.len()];
                self.set_activity_filter(next);
            }
            PageCommand::ToggleActivityExpanded => self.toggle_activity_expanded(),
            PageCommand::ActivityPagePrevious => {
                let records = self.activity_records();
                let filtered = records
                    .iter()
                    .filter(|record| self.activity_filter().matches(record))
                    .count();
                let pages = activity_page_count(filtered);
                self.step_activity_page(false, pages);
            }
            PageCommand::ActivityPageNext => {
                let records = self.activity_records();
                let filtered = records
                    .iter()
                    .filter(|record| self.activity_filter().matches(record))
                    .count();
                let pages = activity_page_count(filtered);
                self.step_activity_page(true, pages);
            }
            PageCommand::ToggleProcessProtection(_) => {
                self.set_status("Process protection is handled by the desktop host.");
            }
            PageCommand::BeginProtectedNameEdit => {
                let _ = self.begin_protected_name_edit();
            }
            PageCommand::CommitProtectedName => {
                let _ = self.commit_protected_name();
            }
            PageCommand::RemoveProtectedProcess(index) => {
                self.remove_custom_protected_process(index);
            }
            PageCommand::ImportLegacy => self.import_legacy(),
            PageCommand::CopyDiagnostics => self.copy_diagnostics(),
            PageCommand::AcknowledgeAlerts => {
                let _ = self.acknowledge_all_alerts();
            }
            PageCommand::StartProcess(_)
            | PageCommand::StopProcess(_)
            | PageCommand::RestartProcess(_)
            | PageCommand::RestartExplorer => {
                self.set_status("Process actions are handled by the desktop host.");
            }
        }
    }

    pub fn memory_snapshot(&self) -> MemoryState {
        let state = self.memory.lock().unwrap();
        MemoryState {
            snapshot: state.snapshot,
            error: state.error.clone(),
        }
    }

    pub fn refresh_memory(&self) {
        match self.snapshots.get_snapshot() {
            Ok(snapshot) => {
                let mut state = self.memory.lock().unwrap();
                state.snapshot = Some(snapshot);
                state.error = None;
            }
            Err(error) => {
                let mut state = self.memory.lock().unwrap();
                state.error = Some(error.message);
            }
        }
    }

    /// A short tooltip for the notification-area icon, from the last reading.
    pub fn tray_tooltip(&self) -> String {
        let memory = self.memory.lock().unwrap();
        let name = if self.diagnostic {
            "Norlith Cleaner Diagnostic"
        } else {
            "Norlith Cleaner"
        };
        if let Some(snapshot) = memory.snapshot {
            format!(
                "{name} — {} in use of {} at {}",
                MemoryDisplay::format_bytes(snapshot.used_physical_bytes()),
                MemoryDisplay::format_bytes(snapshot.total_physical_bytes),
                crate::clock::local_hhmm()
            )
        } else {
            name.to_string()
        }
    }

    pub fn capture_sign_in(&self) {
        let saved = self.settings.current().run_at_logon;
        let session = &self.settings;

        let result = match &self.auto_start {
            AutoStart::Unavailable(message) => {
                *self.sign_in_machine.lock().unwrap() = None;
                *self.sign_in_message.lock().unwrap() = Some(message.clone());
                return;
            }
            AutoStart::Ready(registration) => {
                capture_sign_in(&**registration, saved, |registered| {
                    session
                        .change(|settings| CleanerSettings {
                            run_at_logon: registered,
                            ..settings.clone()
                        })
                        .map_err(|error| error.to_string())
                })
            }
        };

        *self.sign_in_machine.lock().unwrap() = result.machine;
        let message = match result.problem {
            SignInCaptureProblem::None => None,
            SignInCaptureProblem::MachineUnreadable => Some(
                result
                    .detail
                    .unwrap_or_else(|| "The sign-in entry could not be read.".to_string()),
            ),
            SignInCaptureProblem::SaveFailed => Some(format!(
                "The machine says {}, but the settings file could not be brought in line: {}",
                registered_word(result.machine == Some(AutoStartState::Registered)),
                result.detail.unwrap_or_default()
            )),
        };
        *self.sign_in_message.lock().unwrap() = message;
    }

    /// Whether the sign-in switch shows on: the machine's answer when known.
    pub fn sign_in_registered(&self) -> bool {
        match *self.sign_in_machine.lock().unwrap() {
            Some(state) => state == AutoStartState::Registered,
            None => self.settings.current().run_at_logon,
        }
    }

    pub fn sign_in_message(&self) -> Option<String> {
        self.sign_in_message.lock().unwrap().clone()
    }

    pub fn toggle_auto_start(&self) {
        let before = self.settings.current().run_at_logon;
        let effective = self.sign_in_registered();
        let wanted = !effective;

        let registration = match &self.auto_start {
            AutoStart::Ready(registration) => &**registration,
            AutoStart::Unavailable(message) => {
                *self.sign_in_message.lock().unwrap() = Some(message.clone());
                return;
            }
        };

        let outcome = reconcile_sign_in(registration, wanted, before);

        if outcome.run_at_logon != before {
            let _ = self.settings.change(|settings| CleanerSettings {
                run_at_logon: outcome.run_at_logon,
                ..settings.clone()
            });
        }

        *self.sign_in_machine.lock().unwrap() = registration.get_state().ok();

        let message = match outcome.problem {
            SignInProblem::None => None,
            SignInProblem::MachineUnreadable => Some(
                outcome
                    .detail
                    .unwrap_or_else(|| "The sign-in entry could not be read.".to_string()),
            ),
            SignInProblem::ChangeRefused => Some(format!(
                "Windows refused the change: {}",
                outcome.detail.unwrap_or_default()
            )),
            SignInProblem::MachineUnreadableAfterRefusal => Some(format!(
                "Windows refused the change and the entry could not be read afterwards: {}",
                outcome.detail.unwrap_or_default()
            )),
        };
        *self.sign_in_message.lock().unwrap() = message;

        if outcome.problem == SignInProblem::None {
            self.set_status(format!(
                "Start with Windows is {}.",
                if outcome.run_at_logon { "on" } else { "off" }
            ));
        }
    }

    pub fn toggle_operation(&self, operation: MemoryOperation) {
        let result = self.settings.change(|settings| {
            let mut operations = settings.operations.clone();
            if operations.contains(&operation) {
                operations.retain(|item| *item != operation);
            } else {
                operations.push(operation);
            }
            CleanerSettings {
                operations: MemoryOperationCatalog::in_execution_order(&operations),
                ..settings.clone()
            }
        });
        match result {
            Ok(()) => {
                let selection = self.settings.current().operations;
                let name = preset_name(CleanupPresetCatalog::name_for(&selection));
                self.set_status(format!("Selection: {name}."));
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn apply_preset(&self, preset: CleanupPreset) {
        let operations = CleanupPresetCatalog::selection_for(preset);
        match self.settings.change(|settings| CleanerSettings {
            operations: operations.clone(),
            ..settings.clone()
        }) {
            Ok(()) => self.set_status(format!("Selection: {}.", preset_name(preset))),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_theme(&self, theme: AppTheme) {
        match self.settings.change(|settings| CleanerSettings {
            theme,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.ui.lock().unwrap().theme = theme;
                self.set_status(format!("Theme: {}.", theme.name()));
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_icon_pack(&self, pack: IconPack) {
        if self.settings.current().icon_pack == pack {
            return;
        }
        match self.settings.change(|settings| CleanerSettings {
            icon_pack: pack,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("App icons: {}.", pack.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_system_dark_amoled(&self, amoled: bool) {
        match self.settings.change(|settings| CleanerSettings {
            system_dark_amoled: amoled,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "Windows dark mode style: {}.",
                    if amoled { "AMOLED" } else { "Dark" }
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_close_to_tray(&self) {
        let next = !self.settings.current().close_to_tray;
        match self.settings.change(|settings| CleanerSettings {
            close_to_tray: next,
            ..settings.clone()
        }) {
            Ok(()) => self.set_status(format!(
                "Close to tray is {}.",
                if next { "on" } else { "off" }
            )),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_rail_enabled(&self) {
        let next = !self.settings.current().rail_enabled;
        match self.settings.change(|settings| CleanerSettings {
            rail_enabled: next,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "The edge rail is {}.",
                    if next { "on" } else { "off" }
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_edge(&self, edge: RailEdge) {
        match self.settings.change(|settings| CleanerSettings {
            rail_edge: edge,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail edge: {}.", edge.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_size(&self, dip: u32) {
        let dip = dip.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP);
        match self.settings.change(|settings| CleanerSettings {
            rail_size_dip: dip,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "Rail size: {dip} DIP ({:.2}×).",
                    dip as f32 / norlith_core::settings::RAIL_WIDTH_DIP as f32
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Stores a clamped timeline chart height; returns whether it changed.
    pub fn set_chart_height_dip(&self, dip: u32) -> bool {
        let dip = clamp_chart_height_dip(dip);
        if self.settings.current().chart_height_dip == dip {
            return false;
        }
        match self.settings.change(|settings| CleanerSettings {
            chart_height_dip: dip,
            ..settings.clone()
        }) {
            Ok(()) => true,
            Err(error) => {
                self.set_status(format!("The change could not be saved: {error}"));
                false
            }
        }
    }

    /// Steps the saved timeline chart height by a signed DIP delta, clamped.
    pub fn adjust_chart_height(&self, delta_dip: i32) -> bool {
        let current = i64::from(clamp_chart_height_dip(
            self.settings.current().chart_height_dip,
        ));
        let next = (current + i64::from(delta_dip)).clamp(
            i64::from(CHART_HEIGHT_MIN_DIP),
            i64::from(CHART_HEIGHT_MAX_DIP),
        ) as u32;
        self.set_chart_height_dip(next)
    }

    /// Restores the default timeline chart height; returns whether it changed.
    pub fn reset_chart_height(&self) -> bool {
        self.set_chart_height_dip(CHART_HEIGHT_DEFAULT_DIP)
    }

    /// Persists the fixed-scale timeline fill direction shared by every chart.
    pub fn set_chart_fill_direction(&self, direction: ChartFillDirection) {
        if self.settings.current().chart_fill_direction == direction {
            return;
        }
        match self.settings.change(|settings| CleanerSettings {
            chart_fill_direction: direction,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Chart fill: {}.", direction.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Persists the user's chosen reading-history retention policy.
    pub fn set_retention_mode(&self, mode: RetentionMode) {
        if self.settings.current().retention_mode == mode {
            return;
        }
        match self.settings.change(|settings| CleanerSettings {
            retention_mode: mode,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Reading history kept: {}.", mode.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Records that the first-launch onboarding popup was acknowledged and
    /// marks the current what's-new notice as seen for this new install.
    pub fn complete_onboarding(&self) {
        if self.settings.current().onboarding_seen {
            return;
        }
        let notice = crate::ui::dialogs::WHATS_NEW_ID.to_string();
        match self.settings.change(|settings| CleanerSettings {
            onboarding_seen: true,
            whats_new_seen: notice,
            ..settings.clone()
        }) {
            Ok(()) => self.post(WM_APP_SETTINGS_CHANGED),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    /// Readback shown by the Settings boot-recorder card.
    pub fn recorder_view(&self) -> RecorderView {
        self.recorder.lock().unwrap().clone()
    }

    pub fn set_recorder_view(&self, view: RecorderView) {
        *self.recorder.lock().unwrap() = view;
    }

    /// State of the manual update check shown on About.
    pub fn update_status(&self) -> UpdateStatus {
        self.update_status.lock().unwrap().clone()
    }

    pub fn set_update_status(&self, status: UpdateStatus) {
        *self.update_status.lock().unwrap() = status;
    }

    /// Why in-app update Download and Install must not be offered right now,
    /// if the boot recorder is registered (in any state) or cannot be checked.
    pub fn update_install_blocker(&self) -> Option<String> {
        self.update_install_blocker.lock().unwrap().clone()
    }

    pub fn set_update_install_blocker(&self, blocker: Option<String>) {
        *self.update_install_blocker.lock().unwrap() = blocker;
    }

    /// Persists the explicit opt-in flag for the boot recorder.
    pub fn set_boot_recorder_enabled(&self, enabled: bool) -> Result<(), String> {
        if self.settings.current().boot_recorder_enabled == enabled {
            return Ok(());
        }
        match self.settings.change(|settings| CleanerSettings {
            boot_recorder_enabled: enabled,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.post(WM_APP_SETTINGS_CHANGED);
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Records that the current what's-new notice has been acknowledged.
    pub fn mark_whats_new_seen(&self, notice_id: &str) {
        if self.settings.current().whats_new_seen == notice_id {
            return;
        }
        let notice = notice_id.to_string();
        match self.settings.change(|settings| CleanerSettings {
            whats_new_seen: notice,
            ..settings.clone()
        }) {
            Ok(()) => self.post(WM_APP_SETTINGS_CHANGED),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_app_ui_scale(&self, percent: u32) {
        let percent = norlith_core::settings::clamp_app_ui_scale_percent(percent);
        match self.settings.change(|settings| CleanerSettings {
            app_ui_scale_percent: percent,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("App UI scale: {percent}%."));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_app_text_scale(&self, percent: u32) {
        let percent = norlith_core::settings::clamp_app_text_scale_percent(percent);
        match self.settings.change(|settings| CleanerSettings {
            app_text_scale_percent: percent,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("App text scale: {percent}%."));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_text_scale(&self, percent: u32) {
        let percent = norlith_core::settings::clamp_rail_text_scale_percent(percent);
        match self.settings.change(|settings| CleanerSettings {
            rail_text_scale_percent: percent,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail text scale: {percent}%."));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_position_percent(&self, percent: u8) {
        let percent = clamp_rail_position_percent(u32::from(percent));
        match self.settings.change(|settings| CleanerSettings {
            rail_position_percent: percent,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail position: {percent}%."));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn update_latency_open(&self) -> bool {
        self.ui.lock().unwrap().update_latency_open
    }

    /// Section currently shown on Settings; only this section is drawn and hit-tested.
    pub fn settings_section(&self) -> SettingsSection {
        self.ui.lock().unwrap().settings_section
    }

    pub fn select_settings_section(&self, section: SettingsSection) {
        let mut ui = self.ui.lock().unwrap();
        ui.settings_section = section;
        ui.settings_section_menu_open = false;
        ui.update_latency_open = false;
    }

    /// Remembered scroll offset for one Settings section in this session.
    pub fn settings_section_scroll(&self, section: SettingsSection) -> f32 {
        self.ui.lock().unwrap().settings_section_scroll[section.index()]
    }

    pub fn set_settings_section_scroll(&self, section: SettingsSection, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.ui.lock().unwrap().settings_section_scroll[section.index()] = offset;
    }

    pub fn settings_section_menu_open(&self) -> bool {
        self.ui.lock().unwrap().settings_section_menu_open
    }

    pub fn set_settings_section_menu_open(&self, open: bool) {
        self.ui.lock().unwrap().settings_section_menu_open = open;
    }

    pub fn toggle_settings_section_menu(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.settings_section_menu_open = !ui.settings_section_menu_open;
        if ui.settings_section_menu_open {
            ui.update_latency_open = false;
        }
    }

    pub fn chart_menu(&self) -> Option<ChartMenuState> {
        self.ui.lock().unwrap().chart_menu
    }

    pub fn set_chart_menu(&self, menu: Option<ChartMenuState>) {
        self.ui.lock().unwrap().chart_menu = menu;
    }

    pub fn combo_customize(&self) -> Option<ComboCustomizeDraft> {
        self.ui.lock().unwrap().combo_customize.clone()
    }

    pub fn set_combo_customize(&self, draft: Option<ComboCustomizeDraft>) {
        self.ui.lock().unwrap().combo_customize = draft;
    }

    pub fn selected_process(&self) -> Option<u32> {
        self.ui
            .lock()
            .unwrap()
            .selected_process
            .as_ref()
            .map(|selected| selected.pid)
    }

    pub fn selected_process_identity(&self) -> Option<SelectedProcess> {
        self.ui.lock().unwrap().selected_process.clone()
    }

    pub fn clear_selected_process(&self) {
        self.ui.lock().unwrap().selected_process = None;
        self.process_order_snapshot.lock().unwrap().take();
    }

    /// Selects a process row by PID only, used by previews and tests.
    pub fn select_process(&self, pid: u32) {
        self.select_process_identity(pid, None, None);
    }

    /// Selects a process row by its real identity; tapping the same row again
    /// clears it. A different process reusing the same PID is not treated as
    /// the selected row.
    pub fn select_process_identity(
        &self,
        pid: u32,
        creation_time_100ns: Option<u64>,
        executable_path: Option<&str>,
    ) {
        let mut ui = self.ui.lock().unwrap();
        let same = ui
            .selected_process
            .as_ref()
            .is_some_and(|selected| selected.matches(pid, creation_time_100ns, executable_path));
        ui.selected_process = if same {
            None
        } else {
            Some(SelectedProcess {
                pid,
                creation_time_100ns,
                executable_path: executable_path.map(|path| path.to_string()),
            })
        };
        if ui.selected_process.is_none() {
            self.process_order_snapshot.lock().unwrap().take();
        }
    }

    pub fn process_sort(&self) -> ProcessSort {
        self.ui.lock().unwrap().process_sort
    }

    pub fn sort_processes_by(&self, key: ProcessSortKey) {
        let mut ui = self.ui.lock().unwrap();
        let current = ui.process_sort;
        ui.process_sort = if current.key == key {
            ProcessSort {
                key,
                descending: !current.descending,
            }
        } else {
            ProcessSort {
                key,
                descending: key.defaults_descending(),
            }
        };
    }

    pub fn toggle_process_sort_direction(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.process_sort.descending = !ui.process_sort.descending;
    }

    /// Pins process row positions while a row is hovered or selected.
    pub fn set_process_order_snapshot(&self, order: Option<Vec<u32>>) {
        *self.process_order_snapshot.lock().unwrap() = order;
    }

    pub fn process_order_snapshot(&self) -> Option<Vec<u32>> {
        self.process_order_snapshot.lock().unwrap().clone()
    }

    pub fn set_update_latency_open(&self, open: bool) {
        self.ui.lock().unwrap().update_latency_open = open;
    }

    pub fn toggle_update_latency_open(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.update_latency_open = !ui.update_latency_open;
        if ui.update_latency_open {
            ui.settings_section_menu_open = false;
        }
    }

    pub fn set_rail_music_autohide(&self, enabled: bool) {
        match self.settings.change(|settings| CleanerSettings {
            rail_music_autohide: enabled,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "Rail music auto-hide: {}.",
                    if enabled { "on" } else { "off" }
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_rail_music_autohide(&self) {
        let current = self.settings.current().rail_music_autohide;
        self.set_rail_music_autohide(!current);
    }

    pub fn set_rail_visual_style(&self, style: RailVisualStyle) {
        match self.settings.change(|settings| CleanerSettings {
            rail_visual_style: style,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail style: {}.", style.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn cycle_rail_visual_style(&self) {
        let current = self.settings.current().rail_visual_style;
        let index = RailVisualStyle::ALL
            .iter()
            .position(|style| *style == current)
            .unwrap_or(0);
        let next = RailVisualStyle::ALL[(index + 1) % RailVisualStyle::ALL.len()];
        self.set_rail_visual_style(next);
    }

    pub fn set_rail_variant(&self, variant: RailVariant) {
        if self.settings.current().rail_variant == variant {
            return;
        }
        match self.settings.change(|settings| CleanerSettings {
            rail_variant: variant,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail motion: {}.", variant.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn cycle_rail_variant(&self) {
        let current = self.settings.current().rail_variant;
        let index = RailVariant::ALL
            .iter()
            .position(|variant| *variant == current)
            .unwrap_or(0);
        self.set_rail_variant(RailVariant::ALL[(index + 1) % RailVariant::ALL.len()]);
    }

    pub fn set_rail_theme(&self, theme: RailTheme) {
        if self.settings.current().rail_theme == theme {
            return;
        }
        match self.settings.change(|settings| CleanerSettings {
            rail_theme: theme,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail theme: {}.", theme.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn cycle_rail_theme(&self) {
        let current = self.settings.current().rail_theme;
        let index = RailTheme::ALL
            .iter()
            .position(|theme| *theme == current)
            .unwrap_or(0);
        self.set_rail_theme(RailTheme::ALL[(index + 1) % RailTheme::ALL.len()]);
    }

    pub fn toggle_rail_gradient_rings(&self) {
        let next = !self.settings.current().rail_gradient_rings;
        match self.settings.change(|settings| CleanerSettings {
            rail_gradient_rings: next,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "Rail gradient rings: {}.",
                    if next { "on" } else { "off" }
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn cycle_rail_accent(&self, slot: RailAccentSlot, delta: i8) {
        if delta == 0 {
            return;
        }
        let current = self.settings.current();
        let accent = match slot {
            RailAccentSlot::Metric(metric) => current.rail_metric_accents[metric.index()],
            RailAccentSlot::Music => current.rail_music_accent,
            RailAccentSlot::Settings => current.rail_settings_accent,
        };
        let next = if delta > 0 {
            accent.next()
        } else {
            accent.previous()
        };
        let result = self.settings.change(|settings| {
            let mut next_settings = settings.clone();
            match slot {
                RailAccentSlot::Metric(metric) => {
                    next_settings.rail_metric_accents[metric.index()] = next;
                }
                RailAccentSlot::Music => next_settings.rail_music_accent = next,
                RailAccentSlot::Settings => next_settings.rail_settings_accent = next,
            }
            next_settings
        });
        match result {
            Ok(()) => {
                self.set_status(format!("{}: {}.", slot.label(), next.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn adjust_rail_timing(&self, field: RailTimingField, delta_ms: i32) {
        let current = self.settings.current();
        let (before, after) = match field {
            RailTimingField::Dwell => (
                current.rail_dwell_ms,
                clamp_rail_dwell_ms(
                    (i64::from(current.rail_dwell_ms) + i64::from(delta_ms))
                        .clamp(i64::from(RAIL_DWELL_MIN_MS), i64::from(RAIL_DWELL_MAX_MS))
                        as u32,
                ),
            ),
            RailTimingField::CloseGrace => (
                current.rail_close_grace_ms,
                clamp_rail_close_grace_ms(
                    (i64::from(current.rail_close_grace_ms) + i64::from(delta_ms)).clamp(
                        i64::from(RAIL_CLOSE_GRACE_MIN_MS),
                        i64::from(RAIL_CLOSE_GRACE_MAX_MS),
                    ) as u32,
                ),
            ),
            RailTimingField::Retract => (
                current.rail_retract_ms,
                clamp_rail_retract_ms(
                    (i64::from(current.rail_retract_ms) + i64::from(delta_ms)).clamp(
                        i64::from(RAIL_RETRACT_MIN_MS),
                        i64::from(RAIL_RETRACT_MAX_MS),
                    ) as u32,
                ),
            ),
            RailTimingField::Toast => (
                current.toast_duration_ms,
                clamp_toast_duration_ms(
                    (i64::from(current.toast_duration_ms) + i64::from(delta_ms)).clamp(
                        i64::from(TOAST_DURATION_MIN_MS),
                        i64::from(TOAST_DURATION_MAX_MS),
                    ) as u32,
                ),
            ),
        };
        if after == before {
            return;
        }
        let result = self.settings.change(|settings| match field {
            RailTimingField::Dwell => CleanerSettings {
                rail_dwell_ms: after,
                ..settings.clone()
            },
            RailTimingField::CloseGrace => CleanerSettings {
                rail_close_grace_ms: after,
                ..settings.clone()
            },
            RailTimingField::Retract => CleanerSettings {
                rail_retract_ms: after,
                ..settings.clone()
            },
            RailTimingField::Toast => CleanerSettings {
                toast_duration_ms: after,
                ..settings.clone()
            },
        });
        match result {
            Ok(()) => {
                let label = match field {
                    RailTimingField::Dwell => "Rail activation delay",
                    RailTimingField::CloseGrace => "Rail close grace",
                    RailTimingField::Retract => "Rail retract time",
                    RailTimingField::Toast => "Toast duration",
                };
                self.set_status(format!("{label}: {after} ms."));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn adjust_alert_hysteresis(&self, field: AlertField, delta_percent: f32) {
        if !delta_percent.is_finite() {
            return;
        }
        let health = self.settings.current().health_alerts;
        let before = match field {
            AlertField::MemoryUsed => health.memory_used_hysteresis,
            AlertField::DiskFree => health.disk_free_hysteresis,
            AlertField::BatteryLow => health.battery_low_hysteresis,
            AlertField::BatteryHealth => health.battery_health_hysteresis,
        };
        let next = (before + delta_percent).clamp(0.0, 30.0);
        if !next.is_finite() || (next - before).abs() < f32::EPSILON {
            return;
        }
        self.change_health_alerts(
            |health| match field {
                AlertField::MemoryUsed => health.memory_used_hysteresis = next,
                AlertField::DiskFree => health.disk_free_hysteresis = next,
                AlertField::BatteryLow => health.battery_low_hysteresis = next,
                AlertField::BatteryHealth => health.battery_health_hysteresis = next,
            },
            |_| format!("Alert clearance margin: {next:.0}%."),
        );
    }

    pub fn adjust_quiet_window(&self, start: bool, delta_minutes: i32) {
        let current = self.settings.current().health_alerts.quiet_window;
        let base = current.unwrap_or(QuietWindow {
            start_minute: 22 * 60,
            end_minute: 7 * 60,
        });
        let next = if start {
            QuietWindow {
                start_minute: (i64::from(base.start_minute) + i64::from(delta_minutes))
                    .clamp(0, i64::from(QuietWindow::MINUTES_PER_DAY - 1))
                    as u16,
                end_minute: base.end_minute,
            }
        } else {
            QuietWindow {
                start_minute: base.start_minute,
                end_minute: (i64::from(base.end_minute) + i64::from(delta_minutes))
                    .clamp(0, i64::from(QuietWindow::MINUTES_PER_DAY - 1))
                    as u16,
            }
        };
        if next.start_minute == next.end_minute {
            self.set_status("Quiet window needs different start and end times.");
            return;
        }
        if current == Some(next) {
            return;
        }
        self.change_health_alerts(
            |health| health.quiet_window = Some(next),
            |_| {
                format!(
                    "Quiet hours: {} to {}.",
                    format_minute(next.start_minute),
                    format_minute(next.end_minute)
                )
            },
        );
    }

    pub fn toggle_rail_item(&self, metric: RailMetric) {
        let current = self.settings.current().rail_items;
        let mut items = current.clone();
        if let Some(position) = items.iter().position(|item| *item == metric) {
            if items.len() <= 1 {
                self.set_status("Keep at least one rail item visible.".to_string());
                return;
            }
            items.remove(position);
        } else {
            items.push(metric);
        }
        match self.settings.change(|settings| CleanerSettings {
            rail_items: items,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail items: {}.", self.rail_item_names()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn move_rail_metric(&self, metric: RailMetric, delta: i8) {
        let mut items = self.settings.current().rail_items;
        let Some(index) = items.iter().position(|item| *item == metric) else {
            return;
        };
        let target = index as i32 + i32::from(delta);
        if target < 0 || target >= items.len() as i32 {
            return;
        }
        items.swap(index, target as usize);
        match self.settings.change(|settings| CleanerSettings {
            rail_items: items,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail items: {}.", self.rail_item_names()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    fn rail_item_names(&self) -> String {
        self.settings
            .current()
            .rail_items
            .iter()
            .map(|item| item.name())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn set_update_latency_ms(&self, ms: u32) {
        let ms = clamp_update_latency_ms(ms);
        self.set_update_latency_open(false);
        match self.settings.change(|settings| CleanerSettings {
            update_latency_ms: ms,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Update latency: {:.1} s.", ms as f32 / 1000.0));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_slider_preview(&self, dip: Option<u32>) {
        *self.slider_preview.lock().unwrap() =
            dip.map(|value| value.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP));
    }

    pub fn preview_rail_position(&self, percent: u8) {
        *self.rail_position_preview.lock().unwrap() = Some(percent.min(100));
    }

    pub fn set_app_ui_scale_preview(&self, percent: Option<u32>) {
        *self.app_ui_scale_preview.lock().unwrap() =
            percent.map(norlith_core::settings::clamp_app_ui_scale_percent);
    }

    pub fn set_app_text_scale_preview(&self, percent: Option<u32>) {
        *self.app_text_scale_preview.lock().unwrap() =
            percent.map(norlith_core::settings::clamp_app_text_scale_percent);
    }

    pub fn set_rail_text_scale_preview(&self, percent: Option<u32>) {
        *self.rail_text_scale_preview.lock().unwrap() =
            percent.map(norlith_core::settings::clamp_rail_text_scale_percent);
    }

    pub fn rail_slider_active(&self) -> bool {
        self.slider_preview.lock().unwrap().is_some()
    }

    pub fn app_ui_scale_slider_active(&self) -> bool {
        self.app_ui_scale_preview.lock().unwrap().is_some()
    }

    pub fn app_text_scale_slider_active(&self) -> bool {
        self.app_text_scale_preview.lock().unwrap().is_some()
    }

    pub fn rail_text_scale_slider_active(&self) -> bool {
        self.rail_text_scale_preview.lock().unwrap().is_some()
    }

    /// Effective main-window settings, including any live slider previews.
    pub fn window_settings(&self) -> CleanerSettings {
        let mut settings = self.current_settings();
        if let Some(percent) = *self.app_ui_scale_preview.lock().unwrap() {
            settings.app_ui_scale_percent = percent;
        }
        if let Some(percent) = *self.app_text_scale_preview.lock().unwrap() {
            settings.app_text_scale_percent = percent;
        }
        settings
    }

    /// Preview edits never enter unrelated settings saves.
    pub fn rail_settings(&self) -> CleanerSettings {
        let mut settings = self.current_settings();
        if let Some(size) = *self.slider_preview.lock().unwrap() {
            settings.rail_size_dip = size;
        }
        if let Some(position) = *self.rail_position_preview.lock().unwrap() {
            settings.rail_position_percent = position;
        }
        if let Some(percent) = *self.rail_text_scale_preview.lock().unwrap() {
            settings.rail_text_scale_percent = percent;
        }
        settings
    }

    pub fn finish_rail_preview(&self, save: bool) {
        let size = self.slider_preview.lock().unwrap().take();
        let position = self.rail_position_preview.lock().unwrap().take();
        let app_ui = self.app_ui_scale_preview.lock().unwrap().take();
        let app_text = self.app_text_scale_preview.lock().unwrap().take();
        let rail_text = self.rail_text_scale_preview.lock().unwrap().take();
        if save {
            let current = self.current_settings();
            if let Some(size) = size.filter(|size| *size != current.rail_size_dip) {
                self.set_rail_size(size);
            }
            if let Some(position) = position.filter(|p| *p != current.rail_position_percent) {
                self.set_rail_position_percent(position);
            }
            if let Some(percent) = app_ui.filter(|p| *p != current.app_ui_scale_percent) {
                self.set_app_ui_scale(percent);
            }
            if let Some(percent) = app_text.filter(|p| *p != current.app_text_scale_percent) {
                self.set_app_text_scale(percent);
            }
            if let Some(percent) = rail_text.filter(|p| *p != current.rail_text_scale_percent) {
                self.set_rail_text_scale(percent);
            }
        }
    }

    pub fn slider_value(&self) -> u32 {
        self.slider_preview
            .lock()
            .unwrap()
            .unwrap_or_else(|| self.settings.current().rail_size_dip)
    }

    pub fn app_ui_scale_slider_value(&self) -> u32 {
        self.app_ui_scale_preview
            .lock()
            .unwrap()
            .unwrap_or_else(|| self.settings.current().app_ui_scale_percent)
    }

    pub fn app_text_scale_slider_value(&self) -> u32 {
        self.app_text_scale_preview
            .lock()
            .unwrap()
            .unwrap_or_else(|| self.settings.current().app_text_scale_percent)
    }

    pub fn rail_text_scale_slider_value(&self) -> u32 {
        self.rail_text_scale_preview
            .lock()
            .unwrap()
            .unwrap_or_else(|| self.settings.current().rail_text_scale_percent)
    }

    /// Manual cleanup uses a fresh native executor carrying the current
    /// protected-process names; injected test executors keep the shared one.
    fn manual_cleanup_coordinator(&self) -> Arc<CleanupCoordinator> {
        if !self.native_protected_cleanup {
            return Arc::clone(&self.coordinator);
        }
        let executor: Arc<dyn MemoryOperationExecutor> = Arc::new(
            WindowsMemoryOperationExecutor::with_protected_process_names(
                self.settings.current().protected_process_names.clone(),
            ),
        );
        Arc::new(CleanupCoordinator::new(
            Arc::clone(&self.snapshots),
            executor,
        ))
    }

    pub fn start_cleanup(self: &Arc<Self>) {
        if let Some(reason) = self.cleanup_refusal.as_deref() {
            self.set_status(reason);
            return;
        }
        if matches!(self.update_status(), UpdateStatus::Installing(_)) {
            self.set_status(
                "An update is being installed. Cleanup cannot start while Norlith Cleaner restarts.",
            );
            return;
        }

        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }

        let operations = self.settings.current().operations;
        if operations.is_empty() {
            self.running.store(false, Ordering::SeqCst);
            self.set_status("Select at least one operation to run.");
            return;
        }

        self.set_status("Cleaning…");

        let shell = Arc::clone(self);
        let coordinator = self.manual_cleanup_coordinator();
        let started = std::thread::Builder::new()
            .name("Norlith Cleaner cleanup".to_string())
            .spawn(move || {
                let result = coordinator.run(&operations, None, None);
                match result {
                    Ok(report) => {
                        *shell.last_run.lock().unwrap() = Some(report.clone());
                        {
                            let mut memory = shell.memory.lock().unwrap();
                            memory.snapshot = Some(report.after);
                            memory.error = None;
                        }
                        let record = ActivityRecord::from_report(&report, ActivitySource::Manual);
                        match shell.activity.lock().unwrap().push(record) {
                            Ok(()) => shell.set_status(summarize_report(&report)),
                            Err(error) => shell.set_status(format!(
                                "{} Activity could not be saved: {error}",
                                summarize_report(&report)
                            )),
                        }
                    }
                    Err(error) => shell.set_status(error.to_string()),
                }
                shell.running.store(false, Ordering::SeqCst);
                shell.post(WM_APP_CLEAN_DONE);
            });

        if let Err(error) = started {
            self.running.store(false, Ordering::SeqCst);
            self.set_status(format!("The cleanup could not start: {error}"));
        }
    }

    /// Runs one due scheduled cleanup without touching the main window.
    ///
    /// Returns `true` when the run started. A due schedule is skipped without
    /// recording a run when a cleanup is already running, when the capability is
    /// absent, or when the run cannot start. The report is recorded in Activity and
    /// on the schedule only after a real cleanup report exists.
    pub fn start_scheduled_cleanup(self: &Arc<Self>, due: DueSchedule) -> bool {
        if self.diagnostic
            || self.cleanup_refusal.is_some()
            || matches!(self.update_status(), UpdateStatus::Installing(_))
        {
            return false;
        }
        #[cfg(feature = "product")]
        {
            let schedule_id = due.plan.schedule_id.clone();
            let schedule_name = due.plan.schedule_name.clone();
            let operations = due.plan.operations.clone();
            if operations.is_empty() {
                return false;
            }
            if self.running.swap(true, Ordering::SeqCst) {
                return false;
            }
            let executor: Arc<dyn MemoryOperationExecutor> = Arc::new(due.executor());
            let coordinator = Arc::new(CleanupCoordinator::new(
                Arc::clone(&self.snapshots),
                executor,
            ));
            let shell = Arc::clone(self);
            let started = std::thread::Builder::new()
                .name("Norlith Cleaner scheduled cleanup".to_string())
                .spawn(move || {
                    let result = coordinator.run(&operations, None, None);
                    match result {
                        Ok(report) => {
                            *shell.last_run.lock().unwrap() = Some(report.clone());
                            {
                                let mut memory = shell.memory.lock().unwrap();
                                memory.snapshot = Some(report.after);
                                memory.error = None;
                            }
                            let finished_unix_ms = crate::activity_store::system_time_to_unix_ms(
                                std::time::SystemTime::now(),
                            );
                            let _ = shell.record_scheduled_report(
                                &report,
                                &schedule_id,
                                &schedule_name,
                                finished_unix_ms,
                            );
                            shell.set_status(summarize_report(&report));
                        }
                        Err(error) => {
                            shell.set_status(format!("Scheduled cleanup did not run: {error}"));
                        }
                    }
                    shell.running.store(false, Ordering::SeqCst);
                    shell.post(WM_APP_CLEAN_DONE);
                });
            if let Err(error) = started {
                self.running.store(false, Ordering::SeqCst);
                self.set_status(format!("The scheduled cleanup could not start: {error}"));
                return false;
            }
            true
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = due;
            false
        }
    }

    pub fn import_legacy(&self) {
        if let Some(reason) = self.import_refusal.as_deref() {
            self.set_status(reason);
            return;
        }

        let Some(preview) = self.import_preview.clone() else {
            return;
        };

        if let Err(error) = self.settings.change(|settings| CleanerSettings {
            operations: preview.operations.clone(),
            ..settings.clone()
        }) {
            self.set_status(format!("The import could not be saved: {error}"));
            return;
        }

        let before = self.settings.current().run_at_logon;
        let mut note = String::from("Imported the other program's selection.");
        if let AutoStart::Ready(registration) = &self.auto_start {
            let outcome = reconcile_sign_in(&**registration, preview.run_at_logon, before);
            if outcome.run_at_logon != before {
                let _ = self.settings.change(|settings| CleanerSettings {
                    run_at_logon: outcome.run_at_logon,
                    ..settings.clone()
                });
            }
            *self.sign_in_machine.lock().unwrap() = registration.get_state().ok();
            if outcome.problem != SignInProblem::None {
                note = format!(
                    "Imported the selection; the sign-in entry could not be brought in line: {}",
                    outcome.detail.unwrap_or_default()
                );
            }
        }
        self.set_status(note);
        self.post(WM_APP_SETTINGS_CHANGED);
    }

    pub fn diagnostics_text(&self) -> String {
        let state = match self.auto_start.get_state() {
            Ok(AutoStartState::NotRegistered) => "Not registered.".to_string(),
            Ok(AutoStartState::Registered) => "Registered.".to_string(),
            Ok(AutoStartState::RegisteredElsewhere) => {
                "Registered for another copy of the program.".to_string()
            }
            Err(error) => format!("Could not be read: {error}"),
        };

        let input = diagnostics_input(
            self.settings.current(),
            state,
            self.memory.lock().unwrap().snapshot,
            self.last_run(),
        );
        build_report(&input)
    }

    pub fn copy_diagnostics(&self) {
        let text = self.diagnostics_text();
        let hwnd = self.main_hwnd();
        let result = (|| -> Result<(), String> {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            unsafe {
                OpenClipboard(hwnd).map_err(|error| error.to_string())?;
                let _ = EmptyClipboard();
                let handle = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|error| {
                    let _ = CloseClipboard();
                    error.to_string()
                })?;
                let pointer = GlobalLock(handle);
                if pointer.is_null() {
                    let _ = GlobalUnlock(handle);
                    let _ = CloseClipboard();
                    return Err("The clipboard could not be written.".to_string());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer as *mut u16, wide.len());
                let _ = GlobalUnlock(handle);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(handle.0))).is_err() {
                    let _ = CloseClipboard();
                    return Err("The clipboard refused the diagnostics report.".to_string());
                }
                let _ = CloseClipboard();
            }
            Ok(())
        })();

        match result {
            Ok(()) => self.set_status("Diagnostics copied to the clipboard."),
            Err(error) => self.set_status(format!("Diagnostics could not be copied: {error}")),
        }
    }
}

/// Posted to the window when a setting that the rail follows has changed.
pub const WM_APP_SETTINGS_CHANGED: u32 = WM_APP + 2;

pub fn registered_word(registered: bool) -> &'static str {
    if registered {
        "on"
    } else {
        "off"
    }
}

/// Quiet-window preset by index: 0 is off, 1..=3 are daily windows.
pub fn quiet_window_preset(preset: u8) -> Option<QuietWindow> {
    match preset {
        1 => Some(QuietWindow {
            start_minute: 22 * 60,
            end_minute: 7 * 60,
        }),
        2 => Some(QuietWindow {
            start_minute: 23 * 60,
            end_minute: 6 * 60,
        }),
        3 => Some(QuietWindow {
            start_minute: 0,
            end_minute: 8 * 60,
        }),
        _ => None,
    }
}

/// Index of a quiet window among the presets; off is zero and any other
/// window that does not match a preset is the custom choice.
pub fn quiet_window_preset_index(window: Option<QuietWindow>) -> u8 {
    match window {
        None => 0,
        Some(window) => (1..QUIET_WINDOW_PRESET_COUNT)
            .find(|preset| quiet_window_preset(*preset) == Some(window))
            .unwrap_or(QUIET_WINDOW_CUSTOM_INDEX),
    }
}

/// Formats a minute of day as `HH:MM`.
pub fn format_minute(minute: u16) -> String {
    format!("{:02}:{:02}", (minute / 60) % 24, minute % 60)
}

/// Next rail size step after `current`, wrapping to the minimum.
pub fn next_rail_size(current: u32) -> u32 {
    for step in RAIL_SIZE_STEPS {
        if step > current {
            return step;
        }
    }
    RAIL_SIZE_STEPS[0]
}

/// Next value in a scale step table after `current`, wrapping to the first.
pub fn next_scale_step(current: u32, steps: &[u32]) -> u32 {
    for step in steps {
        if *step > current {
            return *step;
        }
    }
    steps.first().copied().unwrap_or(current)
}

pub fn preset_name(preset: CleanupPreset) -> &'static str {
    match preset {
        CleanupPreset::Conservative => "Conservative",
        CleanupPreset::Advanced => "Advanced",
        CleanupPreset::Custom => "Custom",
    }
}

pub fn summarize_report(report: &CleanupReport) -> String {
    let succeeded = report.outcomes.iter().filter(|item| item.succeeded).count();
    let total = report.outcomes.len();
    let change = report.available_bytes_change();
    let signed = if change >= 0 {
        format!("+{}", MemoryDisplay::format_bytes(change as u64))
    } else {
        format!("-{}", MemoryDisplay::format_bytes(change.unsigned_abs()))
    };
    format!(
        "Cleaned: {succeeded} of {total} operations succeeded; available memory changed by {signed} in {:.0} ms.",
        report.duration().as_secs_f64() * 1000.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_process_identity_rejects_reused_pids_and_accepts_same_process() {
        let selected = SelectedProcess {
            pid: 42,
            creation_time_100ns: Some(1000),
            executable_path: Some("C:\\Tools\\sample.exe".to_string()),
        };
        assert!(selected.matches(42, Some(1000), Some("c:\\tools\\SAMPLE.exe")));
        assert!(!selected.matches(42, Some(2000), Some("C:\\Tools\\sample.exe")));
        assert!(!selected.matches(42, Some(1000), Some("C:\\Other\\sample.exe")));
        assert!(!selected.matches(43, Some(1000), Some("C:\\Tools\\sample.exe")));
    }

    #[test]
    fn pages_round_trip_stable_discriminants_and_names() {
        let mut titles = Vec::new();
        for page in Page::ALL {
            assert_eq!(Page::from_u8(page as u8), page);
            assert_eq!(page.index(), page as u8 as usize);
            assert!(!page.title().is_empty());
            assert!(!page.subtitle().is_empty());
            titles.push(page.title());
        }
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), Page::COUNT);
        assert_eq!(Page::from_u8(200), Page::Overview);
    }

    #[test]
    fn ui_session_state_defaults_closed_and_zeroed() {
        let ui = UiSessionState::default();
        assert!(!ui.sidebar_collapsed);
        assert_eq!(ui.scroll_offsets, [0.0; Page::COUNT]);
        assert_eq!(ui.settings_section_scroll, [0.0; SettingsSection::COUNT]);
        assert!(!ui.search_open);
        assert!(ui.search_query.is_empty());
        assert_eq!(ui.search_selection, 0);
        assert_eq!(ui.focused_control, None);
        assert!(!ui.motion_reduced);
        assert_eq!(ui.theme, AppTheme::System);
        assert!(!ui.preview_data);
        assert!(!ui.process_search_editing);
        assert_eq!(ui.process_search_queries.len(), Page::COUNT);
        assert!(ui.process_search_queries.iter().all(String::is_empty));
        assert_eq!(
            ui.data_chart_modes[DataChartSection::UsageTopApps.index()],
            DataChartMode::Bars
        );
        assert_eq!(
            ui.data_chart_modes[DataChartSection::ActivityCleanupRuns.index()],
            DataChartMode::List
        );
        assert_eq!(
            ui.data_chart_modes[DataChartSection::ActivitySchedules.index()],
            DataChartMode::List
        );
    }

    #[test]
    fn usage_calendar_opens_on_the_latest_recorded_day_from_the_archive() {
        let (shell, _) = draft_shell(Vec::new());
        let today = norlith_core::usage::utc_day_index_from_ms(
            crate::activity_store::system_time_to_unix_ms(std::time::SystemTime::now()) as i64,
        );
        assert_eq!(shell.usage_calendar().selected_day, today);

        let (shell, _) = draft_shell(Vec::new());
        let recorded_day = today - 5;
        let mut archive = norlith_core::usage::UsageStore::new(0);
        assert!(archive.record_metric_sample(
            "cpu.total",
            "percent",
            recorded_day * 86_400_000 + 12 * 3_600_000,
            42.0
        ));
        shell.set_usage_archive(archive);
        assert_eq!(shell.usage_calendar().selected_day, recorded_day);
    }

    #[test]
    fn settings_section_scroll_is_per_section_and_sanitized() {
        let (shell, _) = draft_shell(Vec::new());
        let appearance = SettingsSection::Appearance;
        let charts = SettingsSection::Charts;
        assert_eq!(shell.settings_section_scroll(appearance), 0.0);
        shell.set_settings_section_scroll(appearance, 123.5);
        shell.set_settings_section_scroll(charts, 44.0);
        assert_eq!(shell.settings_section_scroll(appearance), 123.5);
        assert_eq!(shell.settings_section_scroll(charts), 44.0);
        shell.set_settings_section_scroll(appearance, -10.0);
        assert_eq!(shell.settings_section_scroll(appearance), 0.0);
        shell.set_settings_section_scroll(appearance, f32::INFINITY);
        assert_eq!(shell.settings_section_scroll(appearance), 0.0);
        shell.set_settings_section_scroll(appearance, f32::NAN);
        assert_eq!(shell.settings_section_scroll(appearance), 0.0);
        assert_eq!(shell.settings_section_scroll(charts), 44.0);
    }

    #[test]
    fn data_chart_presentation_switches_independently_per_section() {
        let (shell, _) = draft_shell(Vec::new());
        let top_apps = DataChartSection::UsageTopApps;
        let sessions = DataChartSection::UsageSessions;
        let activity = DataChartSection::ActivityCleanupRuns;
        assert_eq!(shell.data_chart_mode(top_apps), DataChartMode::Bars);
        assert_eq!(shell.data_chart_mode(activity), DataChartMode::List);
        shell.apply_page_command(PageCommand::SetDataChartMode {
            section: top_apps,
            mode: DataChartMode::Petals,
        });
        assert_eq!(shell.data_chart_mode(top_apps), DataChartMode::Petals);
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Bars);
        shell.apply_page_command(PageCommand::SetDataChartMode {
            section: sessions,
            mode: DataChartMode::Line,
        });
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Line);
        assert_eq!(shell.data_chart_mode(top_apps), DataChartMode::Petals);
        shell.apply_page_command(PageCommand::SetDataChartMode {
            section: activity,
            mode: DataChartMode::Area,
        });
        assert_eq!(shell.data_chart_mode(activity), DataChartMode::Area);
        shell.apply_page_command(PageCommand::CycleDataChartMode(activity));
        assert_eq!(shell.data_chart_mode(activity), DataChartMode::Dotted);
        shell.apply_page_command(PageCommand::SetDataChartMode {
            section: top_apps,
            mode: DataChartMode::List,
        });
        assert_eq!(shell.data_chart_mode(top_apps), DataChartMode::List);
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Line);
    }

    #[test]
    fn cancelled_export_is_reported_as_cancelled_not_failed() {
        use norlith_platform::export::ExportError;
        assert_eq!(
            export_error_message(&ExportError::Cancelled),
            "Export cancelled."
        );
        assert_eq!(
            export_error_message(&ExportError::Dialog("No dialog.".to_string())),
            "Export failed: No dialog."
        );
        assert_eq!(
            export_error_message(&ExportError::UnsupportedExtension("bad".to_string())),
            "Export failed: bad"
        );
        assert_eq!(
            export_error_message(&ExportError::Write("disk full".to_string())),
            "Export failed: disk full"
        );
    }

    #[test]
    fn export_includes_stored_history_with_its_provenance_and_range() {
        let mut history = HistoryStore::new_in_memory();
        assert!(history.record_live(1_700_000_000_000, "memory.used.percent", "%", 42.0));
        assert!(history.record_live(1_700_000_001_000, "memory.used.percent", "%", 55.0));

        let rows = build_export_rows(&[], &history, Range::Live, 1_700_000_002_000);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.provenance == "History"));
        assert_eq!(rows[0].metric, "memory.used.percent");
        assert_eq!(rows[0].unit, "%");
        assert_eq!(rows[0].value, 42.0);
        assert_eq!(rows[0].timestamp_ms, 1_700_000_000_000);

        let later = build_export_rows(&[], &history, Range::Day, 1_700_200_000_000);
        assert!(later.is_empty());

        let lifetime = build_export_rows(&[], &history, Range::Lifetime, 1_700_200_000_000);
        assert!(!lifetime.is_empty());
        assert!(lifetime.iter().all(|row| row.provenance == "History"));
    }

    struct DraftStoreState {
        current: std::sync::Mutex<norlith_core::settings::CleanerSettings>,
        saves: std::sync::atomic::AtomicUsize,
    }

    struct DraftStoreHandle(std::sync::Arc<DraftStoreState>);

    impl norlith_core::settings::SettingsStore for DraftStoreHandle {
        fn load(&self) -> norlith_core::settings::SettingsLoadResult {
            norlith_core::settings::SettingsLoadResult {
                settings: self.0.current.lock().unwrap().clone(),
                warning: None,
            }
        }

        fn save(
            &self,
            settings: &norlith_core::settings::CleanerSettings,
        ) -> Result<(), norlith_core::settings::SettingsStoreError> {
            *self.0.current.lock().unwrap() = settings.clone();
            self.0
                .saves
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    struct DraftSnapshots;

    impl norlith_core::memory::MemorySnapshotProvider for DraftSnapshots {
        fn get_snapshot(
            &self,
        ) -> Result<
            norlith_core::memory::MemorySnapshot,
            norlith_core::memory::MemorySnapshotUnavailable,
        > {
            Err(norlith_core::memory::MemorySnapshotUnavailable::new(
                1,
                "draft test",
            ))
        }
    }

    struct DraftExecutor;

    impl norlith_core::operations::MemoryOperationExecutor for DraftExecutor {
        fn execute(
            &self,
            operation: norlith_core::operations::MemoryOperation,
        ) -> norlith_core::operations::OperationOutcome {
            norlith_core::operations::OperationOutcome::failure(operation, 1, "draft test")
        }
    }

    fn draft_schedule() -> CleanupSchedule {
        CleanupSchedule::new(
            "schedule-1",
            "Nightly",
            ScheduleTrigger::Interval { minutes: 60 },
            vec![MemoryOperation::LowPriorityStandbyList],
        )
    }

    fn draft_shell_with_settings(
        settings: norlith_core::settings::CleanerSettings,
    ) -> (std::sync::Arc<Shell>, std::sync::Arc<DraftStoreState>) {
        let state = std::sync::Arc::new(DraftStoreState {
            current: std::sync::Mutex::new(settings),
            saves: std::sync::atomic::AtomicUsize::new(0),
        });
        let shell = Shell::with_capabilities(Capabilities {
            settings_path: std::env::temp_dir()
                .join("norlith-draft-test")
                .join("settings.json"),
            store: Box::new(DraftStoreHandle(std::sync::Arc::clone(&state))),
            snapshots: std::sync::Arc::new(DraftSnapshots),
            executor: std::sync::Arc::new(DraftExecutor),
            auto_start: AutoStart::Unavailable("draft test".to_string()),
            import_preview: None,
            cleanup_refusal: None,
            import_refusal: Some("draft test".to_string()),
            native_protected_cleanup: false,
        });
        (shell, state)
    }

    fn draft_shell(
        schedules: Vec<CleanupSchedule>,
    ) -> (std::sync::Arc<Shell>, std::sync::Arc<DraftStoreState>) {
        draft_shell_with_settings(norlith_core::settings::CleanerSettings {
            schedules,
            ..norlith_core::settings::CleanerSettings::default_settings()
        })
    }

    #[test]
    fn installing_update_refuses_to_start_cleanup() {
        let (shell, _state) = draft_shell(Vec::new());
        let version = norlith_core::update::ReleaseVersion::parse("9.9.9").unwrap();
        shell.set_update_status(UpdateStatus::Installing(version));
        shell.start_cleanup();
        assert!(!shell.is_running());
        assert!(shell.status_text().contains("An update is being installed"));
    }

    #[test]
    fn data_chart_modes_persist_and_hydrate_from_saved_settings() {
        let mut settings = norlith_core::settings::CleanerSettings::default_settings();
        settings.data_chart_modes[DataChartSection::UsageTopApps.index()] =
            Some("Petals".to_string());
        settings.data_chart_modes[DataChartSection::ActivityCleanupRuns.index()] =
            Some("area".to_string());
        let (shell, state) = draft_shell_with_settings(settings);
        let top_apps = DataChartSection::UsageTopApps;
        let sessions = DataChartSection::UsageSessions;
        let activity = DataChartSection::ActivityCleanupRuns;
        assert_eq!(shell.data_chart_mode(top_apps), DataChartMode::Petals);
        assert_eq!(shell.data_chart_mode(activity), DataChartMode::Area);
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Bars);
        shell.apply_page_command(PageCommand::SetDataChartMode {
            section: sessions,
            mode: DataChartMode::Line,
        });
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Line);
        assert_eq!(
            state.current.lock().unwrap().data_chart_modes[sessions.index()].as_deref(),
            Some("Line")
        );
        shell.apply_page_command(PageCommand::CycleDataChartMode(sessions));
        assert_eq!(shell.data_chart_mode(sessions), DataChartMode::Area);
        assert_eq!(
            state.current.lock().unwrap().data_chart_modes[sessions.index()].as_deref(),
            Some("Area")
        );
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn data_chart_mode_names_round_trip_case_insensitively() {
        assert_eq!(
            DataChartSection::COUNT,
            norlith_core::settings::DATA_CHART_SECTION_COUNT
        );
        for mode in DATA_CHART_MODES {
            assert_eq!(DataChartMode::parse(mode.label()), Some(mode));
            assert_eq!(
                DataChartMode::parse(&mode.label().to_ascii_lowercase()),
                Some(mode)
            );
            assert_eq!(
                normalize_data_chart_mode_name(mode.name()),
                Some(mode.name())
            );
        }
        assert_eq!(DataChartMode::parse("Chart"), None);
    }

    #[test]
    fn icon_pack_defaults_to_lucide_persists_and_cycles() {
        let (shell, state) = draft_shell(Vec::new());
        assert_eq!(shell.current_settings().icon_pack, IconPack::Lucide);
        shell.apply_page_command(PageCommand::SetIconPack(IconPack::Tabler));
        assert_eq!(shell.current_settings().icon_pack, IconPack::Tabler);
        assert_eq!(state.current.lock().unwrap().icon_pack, IconPack::Tabler);
        shell.apply_page_command(PageCommand::CycleIconPack);
        assert_eq!(shell.current_settings().icon_pack, IconPack::Classic);
        assert_eq!(state.current.lock().unwrap().icon_pack, IconPack::Classic);
        shell.apply_page_command(PageCommand::CycleIconPack);
        assert_eq!(shell.current_settings().icon_pack, IconPack::Lucide);
    }

    #[test]
    fn chart_height_commands_step_clamp_persist_and_reset() {
        let (shell, state) = draft_shell(Vec::new());
        assert_eq!(shell.current_settings().chart_height_dip, 320);
        shell.apply_page_command(PageCommand::AdjustChartHeight(20));
        assert_eq!(shell.current_settings().chart_height_dip, 340);
        assert_eq!(state.current.lock().unwrap().chart_height_dip, 340);
        for _ in 0..40 {
            shell.apply_page_command(PageCommand::AdjustChartHeight(20));
        }
        assert_eq!(shell.current_settings().chart_height_dip, 640);
        let saves_at_max = state.saves.load(std::sync::atomic::Ordering::SeqCst);
        shell.apply_page_command(PageCommand::AdjustChartHeight(20));
        assert_eq!(
            state.saves.load(std::sync::atomic::Ordering::SeqCst),
            saves_at_max
        );
        for _ in 0..40 {
            shell.apply_page_command(PageCommand::AdjustChartHeight(-20));
        }
        assert_eq!(shell.current_settings().chart_height_dip, 278);
        shell.apply_page_command(PageCommand::ResetChartHeight);
        assert_eq!(shell.current_settings().chart_height_dip, 320);
        assert_eq!(state.current.lock().unwrap().chart_height_dip, 320);
        assert!(shell.set_chart_height_dip(9999));
        assert_eq!(shell.current_settings().chart_height_dip, 640);
        assert_eq!(state.current.lock().unwrap().chart_height_dip, 640);
    }

    #[test]
    fn rail_drag_only_persists_the_released_value() {
        let (shell, state) = draft_shell(Vec::new());
        let before = shell.current_settings();
        for size in [34, 51, 57, 68] {
            shell.set_slider_preview(Some(size));
            assert_eq!(shell.rail_settings().rail_size_dip, size);
            assert_eq!(shell.current_settings(), before);
        }
        shell.finish_rail_preview(true);
        assert_eq!(shell.current_settings().rail_size_dip, 68);
        shell.preview_rail_position(10);
        shell.finish_rail_preview(false);
        assert_eq!(
            shell.rail_settings().rail_position_percent,
            before.rail_position_percent
        );
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn scale_commands_persist_clamp_and_cycle() {
        let (shell, _state) = draft_shell(Vec::new());
        assert_eq!(shell.current_settings().app_ui_scale_percent, 100);
        assert_eq!(shell.current_settings().app_text_scale_percent, 100);
        assert_eq!(shell.current_settings().rail_text_scale_percent, 100);

        shell.apply_page_command(PageCommand::SetAppUiScale(130));
        assert_eq!(shell.current_settings().app_ui_scale_percent, 130);
        shell.apply_page_command(PageCommand::SetAppUiScale(999));
        assert_eq!(shell.current_settings().app_ui_scale_percent, 150);
        shell.apply_page_command(PageCommand::SetAppUiScale(1));
        assert_eq!(shell.current_settings().app_ui_scale_percent, 80);
        shell.apply_page_command(PageCommand::CycleAppUiScale);
        assert_eq!(shell.current_settings().app_ui_scale_percent, 85);

        shell.apply_page_command(PageCommand::SetAppTextScale(120));
        assert_eq!(shell.current_settings().app_text_scale_percent, 120);
        shell.apply_page_command(PageCommand::CycleAppTextScale);
        assert_eq!(shell.current_settings().app_text_scale_percent, 125);
        shell.apply_page_command(PageCommand::CycleAppTextScale);
        assert_eq!(shell.current_settings().app_text_scale_percent, 80);

        shell.apply_page_command(PageCommand::SetRailTextScale(140));
        assert_eq!(shell.current_settings().rail_text_scale_percent, 140);
        shell.apply_page_command(PageCommand::CycleRailTextScale);
        assert_eq!(shell.current_settings().rail_text_scale_percent, 80);
    }

    #[test]
    fn scale_previews_stay_live_without_persisting_until_release() {
        let (shell, state) = draft_shell(Vec::new());
        let before = shell.current_settings();
        shell.set_app_ui_scale_preview(Some(120));
        shell.set_app_text_scale_preview(Some(110));
        shell.set_rail_text_scale_preview(Some(130));
        assert_eq!(shell.window_settings().app_ui_scale_percent, 120);
        assert_eq!(shell.window_settings().app_text_scale_percent, 110);
        assert_eq!(shell.rail_settings().rail_text_scale_percent, 130);
        assert_eq!(shell.current_settings(), before);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);
        shell.finish_rail_preview(true);
        assert_eq!(shell.current_settings().app_ui_scale_percent, 120);
        assert_eq!(shell.current_settings().app_text_scale_percent, 110);
        assert_eq!(shell.current_settings().rail_text_scale_percent, 130);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn new_schedule_draft_edits_discard_without_touching_settings() {
        let (shell, state) = draft_shell(Vec::new());
        let before = shell.current_settings();
        assert!(shell.open_schedule_draft_new());
        let draft = shell.schedule_draft().expect("new draft");
        assert_eq!(draft.original_index, None);
        assert!(!draft.schedule.enabled);
        assert_eq!(shell.current_settings(), before);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);

        shell.apply_page_command(PageCommand::AdjustScheduleCooldown(5));
        shell.apply_page_command(PageCommand::SetSelectedScheduleTrigger(0));
        shell.apply_page_command(PageCommand::ToggleSelectedSchedule);
        let changed = shell.schedule_draft().expect("draft still open");
        assert_eq!(changed.schedule.cooldown_minutes, 5);
        assert_eq!(changed.schedule.trigger, ScheduleTrigger::SignIn);
        assert!(changed.schedule.enabled);
        assert_eq!(shell.current_settings(), before);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);

        assert!(shell.begin_schedule_name_edit());
        shell.set_schedule_name_draft("Discarded".to_string(), "Discarded".len());
        assert_eq!(shell.commit_schedule_name_edit(), Ok(()));
        assert_eq!(
            shell.schedule_draft().expect("draft open").schedule.name,
            "Discarded"
        );
        assert_eq!(shell.current_settings(), before);

        shell.cancel_schedule_draft();
        assert!(shell.schedule_draft().is_none());
        assert!(!shell.schedule_name_editing());
        assert_eq!(shell.current_settings(), before);
        assert!(shell.current_settings().schedules.is_empty());
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn existing_schedule_draft_discard_and_save_apply_exactly_once() {
        let original = draft_schedule();
        let (shell, state) = draft_shell(vec![original.clone()]);
        assert!(shell.open_schedule_draft_existing(0));
        let draft = shell.schedule_draft().expect("edit draft");
        assert_eq!(draft.original_index, Some(0));
        assert_eq!(draft.schedule, original);

        assert!(shell.begin_schedule_name_edit());
        shell.set_schedule_name_draft("Renamed draft".to_string(), "Renamed draft".len());
        assert_eq!(shell.commit_schedule_name_edit(), Ok(()));
        shell.apply_page_command(PageCommand::AdjustScheduleCooldown(10));
        let changed = shell.schedule_draft().expect("draft open");
        assert_eq!(changed.schedule.name, "Renamed draft");
        assert_eq!(changed.schedule.cooldown_minutes, 10);
        assert_eq!(shell.current_settings().schedules[0], original);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);

        shell.cancel_schedule_draft();
        assert!(shell.schedule_draft().is_none());
        assert_eq!(shell.current_settings().schedules[0], original);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);

        assert!(shell.open_schedule_draft_existing(0));
        shell.apply_page_command(PageCommand::AdjustScheduleCooldown(10));
        shell.save_schedule_draft().expect("draft saves");
        assert!(shell.schedule_draft().is_none());
        let saved = shell.current_settings().schedules[0].clone();
        assert_eq!(saved.id, original.id);
        assert_eq!(saved.name, original.name);
        assert_eq!(saved.cooldown_minutes, original.cooldown_minutes + 10);
        assert!(!saved.enabled);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn schedule_draft_validation_failure_keeps_draft_and_new_save_adds_once() {
        let (shell, state) = draft_shell(Vec::new());
        let before = shell.current_settings();
        assert!(shell.open_schedule_draft_new());
        assert!(shell.begin_schedule_name_edit());
        shell.set_schedule_name_draft(String::new(), 0);
        assert_eq!(shell.commit_schedule_name_edit(), Ok(()));
        let error = shell
            .save_schedule_draft()
            .expect_err("empty name rejected");
        assert!(error.contains("name"));
        let kept = shell.schedule_draft().expect("draft stays open");
        assert!(kept.error.is_some());
        assert_eq!(shell.current_settings(), before);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 0);

        let _ = shell.set_selected_schedule_name("Valid draft");
        let draft = shell.schedule_draft().expect("draft open");
        if draft.schedule.operations.is_empty() {
            let index = MemoryOperation::ALL
                .iter()
                .position(|operation| *operation == MemoryOperation::LowPriorityStandbyList)
                .expect("standby operation");
            shell.apply_page_command(PageCommand::ToggleScheduleOperation(index));
        }
        shell.save_schedule_draft().expect("valid draft saves");
        assert!(shell.schedule_draft().is_none());
        let settings = shell.current_settings();
        assert_eq!(settings.schedules.len(), 1);
        let added = &settings.schedules[0];
        assert_eq!(added.name, "Valid draft");
        assert!(!added.enabled);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 1);

        assert!(shell.open_schedule_draft_new());
        shell.cancel_schedule_draft();
        assert_eq!(shell.current_settings().schedules.len(), 1);
        assert_eq!(state.saves.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn manual_cleanup_keeps_injected_coordinator_when_not_native() {
        let (shell, _) = draft_shell(Vec::new());
        let manual = shell.manual_cleanup_coordinator();
        assert!(Arc::ptr_eq(&manual, &shell.coordinator));
        assert!(!shell.native_protected_cleanup);
    }

    #[test]
    fn protected_process_names_validate_bare_executables() {
        assert_eq!(
            normalize_protected_process_name("  NotePad.EXE "),
            Ok("notepad.exe".to_string())
        );
        assert!(normalize_protected_process_name("").is_err());
        assert!(normalize_protected_process_name("C:\\Tools\\notepad.exe").is_err());
        assert!(normalize_protected_process_name("my app.exe").is_err());
        assert!(normalize_protected_process_name("explorer").is_err());
        assert!(normalize_protected_process_name(".exe").is_err());
        assert!(normalize_protected_process_name(&format!("{}.exe", "a".repeat(130))).is_err());
    }
}
