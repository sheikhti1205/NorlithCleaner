//! Shared page framework for the dashboard.
//!
//! Pages receive one [`PageContext`], paint through the shared widget and chart
//! modules, and return a [`PageOutput`] whose content height and hit regions use
//! the same measured geometry that painting used. The route table in
//! [`super::PAGE_REGISTRY`] still describes the shell; [`PageSurface`] decides
//! which pages have a dedicated rich module and which keep the honest shared
//! placeholder.

pub mod about;
pub mod activity;
pub mod battery;
pub mod cleanup;
pub mod cpu;
pub mod gpu;
pub mod memory;
pub mod network;
pub mod npu;
pub mod overview;
pub mod schedule;
pub mod settings;
pub mod storage;
pub mod usage_history;

use std::fmt::Write as _;

use norlith_core::metrics::{MetricId, MetricUnit, Provenance, Range, Series, SeriesPoint};
use norlith_core::motion::Easing;
use norlith_core::preview::PreviewSpec;
use norlith_core::rail::{RailMetric, RailVisualStyle};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;

use crate::alerts::{AlertSeverity, AlertStatus};
use crate::history_store::HistoryStore;
use crate::sampler::telemetry::{
    CoreReading, MetricEntry, ProcessActionMask, ProcessReading, TelemetryBundle,
};
use crate::state::{Page, PageCommand, ProcessSort, ProcessSortKey, Shell};
use crate::ui::charts::{self, ChartInput, ChartMotion, ChartPresentation, SeriesColor};
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::motion::{self, MotionState};
use crate::ui::tokens::{
    Tokens, RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_6,
    TYPE_HEADING, TYPE_SECTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, clamp01, contains, height, inset, rect, segment_rect, width, ButtonKind,
    ButtonVisual, Canvas, ChipTone,
};
use crate::ui::{self, ShellLayout};

/// Height of the shared page title and subtitle block.
pub const PAGE_HEADER_HEIGHT: f32 = 72.0;
/// Vertical space between major page sections.
pub const SECTION_GAP: f32 = SPACE_4;
/// Padding below the last row of a page.
pub const BOTTOM_PADDING: f32 = SPACE_6;

/// Summary card measurements.
pub const SUMMARY_CARD_HEIGHT: f32 = 104.0;
pub const SUMMARY_CARD_MIN_WIDTH: f32 = 176.0;

/// Chart controls and chart card measurements.
pub const CONTROL_HEIGHT: f32 = 32.0;
pub const CHART_CARD_HEIGHT: f32 = 278.0;

/// Process table measurements.
pub const PROCESS_ROW_HEIGHT: f32 = 34.0;
pub const PROCESS_EMPTY_HEIGHT: f32 = 44.0;
/// Compact process action button height in DIPs.
pub const PROCESS_ACTION_BUTTON_HEIGHT: f32 = 24.0;
/// Trailing action column reserved in wide Overview process tables.
pub const PROCESS_ACTION_COLUMN_WIDTH: f32 = 168.0;
/// Row height used when process actions stack below the row text.
pub const PROCESS_ACTION_STACKED_ROW_HEIGHT: f32 = 58.0;
/// Inner table width below which Overview process actions stack.
pub const PROCESS_ACTION_INLINE_MIN_WIDTH: f32 = 470.0;

/// Per-core card measurements.
pub const CORE_CARD_HEIGHT: f32 = 78.0;
pub const CORE_CARD_MIN_WIDTH: f32 = 144.0;
pub const CORE_MESSAGE_HEIGHT: f32 = 72.0;

/// Memory composition measurements.
pub const COMPOSITION_ROW_HEIGHT: f32 = 34.0;
pub const COMPOSITION_EMPTY_HEIGHT: f32 = 44.0;

/// Chart presentations offered by the dashboard chart selector.
pub const PAGE_PRESENTATIONS: [ChartPresentation; 7] = charts::SELECTABLE_PRESENTATIONS;

/// One page's selected chart range and presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartSelection {
    pub range: Range,
    pub presentation: ChartPresentation,
}

impl Default for ChartSelection {
    fn default() -> Self {
        Self {
            range: Range::Live,
            presentation: ChartPresentation::Combo,
        }
    }
}

/// Session state for page controls, owned by the host but pure enough for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageViewState {
    selections: [ChartSelection; Page::COUNT],
}

/// Pages whose chart has genuine multiple series and therefore opens on Combo.
/// Single-series pages open on Line so the selector shows an honest default.
pub fn page_has_multi_series(page: Page) -> bool {
    matches!(
        page,
        Page::Overview | Page::Cpu | Page::Memory | Page::Gpu | Page::Network
    )
}

const NON_COMPOSITION_PRESENTATIONS: [ChartPresentation; 6] = [
    ChartPresentation::Combo,
    ChartPresentation::Line,
    ChartPresentation::Area,
    ChartPresentation::Bars,
    ChartPresentation::Dotted,
    ChartPresentation::Sparkline,
];

/// Pages whose chart has disjoint parts of a whole; only those offer Petals.
pub fn page_supports_composition(page: Page) -> bool {
    matches!(page, Page::Memory)
}

/// Presentation buttons and keyboard cycling offered on one page. Petals is
/// omitted where the series are not a genuine composition.
pub fn presentations_for_page(page: Page) -> &'static [ChartPresentation] {
    if page_supports_composition(page) {
        &PAGE_PRESENTATIONS
    } else {
        &NON_COMPOSITION_PRESENTATIONS
    }
}

impl PageViewState {
    pub fn default_selection(page: Page) -> ChartSelection {
        ChartSelection {
            range: Range::Live,
            presentation: if page_has_multi_series(page) {
                ChartPresentation::Combo
            } else {
                ChartPresentation::Line
            },
        }
    }
}

impl Default for PageViewState {
    fn default() -> Self {
        Self {
            selections: std::array::from_fn(|index| {
                PageViewState::default_selection(Page::from_u8(index as u8))
            }),
        }
    }
}

impl PageViewState {
    pub fn selection(&self, page: Page) -> ChartSelection {
        self.selections
            .get(page.index())
            .copied()
            .unwrap_or_default()
    }

    pub fn range(&self, page: Page) -> Range {
        self.selection(page).range
    }

    pub fn presentation(&self, page: Page) -> ChartPresentation {
        self.selection(page).presentation
    }

    pub fn set_range(&mut self, page: Page, range: Range) {
        if let Some(selection) = self.selections.get_mut(page.index()) {
            selection.range = range;
        }
    }

    pub fn set_presentation(&mut self, page: Page, presentation: ChartPresentation) {
        if !presentation_is_supported(presentation)
            || !presentations_for_page(page).contains(&presentation)
        {
            return;
        }
        if let Some(selection) = self.selections.get_mut(page.index()) {
            selection.presentation = presentation;
        }
    }
}

/// Chart presentations the page selectors expose.
pub fn presentation_is_supported(presentation: ChartPresentation) -> bool {
    PAGE_PRESENTATIONS.contains(&presentation)
}

/// An action emitted by page hit testing or keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SetRange(Page, Range),
    SetPresentation(Page, ChartPresentation),
    Navigate(Page),
    RefreshTelemetry,
    TogglePreviewData,
    /// Runs a page control command through `Shell::apply_page_command`.
    Command(PageCommand),
}

/// Alias used by callers that name page actions independently of shell actions.
pub type PageAction = Action;

/// One interactive region returned by a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitRegion {
    pub bounds: D2D_RECT_F,
    pub action: Action,
    pub focus: Option<FocusId>,
}

/// Result of painting one page: measured content height and hit regions.
#[derive(Clone, Debug, PartialEq)]
pub struct PageOutput {
    pub content_height: f32,
    pub hits: Vec<HitRegion>,
}

impl PageOutput {
    pub fn action_at(&self, x: f32, y: f32) -> Option<Action> {
        self.hits
            .iter()
            .find(|region| contains(region.bounds, x, y))
            .map(|region| region.action)
    }
}

/// Which dedicated drawing a route has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSurface {
    Rich,
    Placeholder,
}

/// Routes with a dedicated module; the remaining three pages keep the shared
/// placeholder body, routed through this module so the host has one paint seam.
pub fn surface(page: Page) -> PageSurface {
    match page {
        Page::Overview
        | Page::Cpu
        | Page::Memory
        | Page::Gpu
        | Page::Npu
        | Page::Storage
        | Page::Battery
        | Page::Network
        | Page::Usage
        | Page::Cleanup
        | Page::Schedule
        | Page::Activity
        | Page::Settings
        | Page::About => PageSurface::Rich,
    }
}

/// Static page actions exposed for search integration without editing the
/// fixed shell search index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchEntry {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub group: &'static str,
    pub keywords: &'static str,
    pub action: Action,
}

pub const PAGE_SEARCH_ENTRIES: [SearchEntry; 18] = [
    SearchEntry {
        title: "Overview",
        subtitle: "Live system summary",
        group: "Pages",
        keywords: "overview dashboard cpu memory gpu disk battery chart processes",
        action: Action::Navigate(Page::Overview),
    },
    SearchEntry {
        title: "CPU",
        subtitle: "Processor activity",
        group: "Pages",
        keywords: "processor cores kernel user max core processes",
        action: Action::Navigate(Page::Cpu),
    },
    SearchEntry {
        title: "Memory",
        subtitle: "Physical and committed memory",
        group: "Pages",
        keywords: "ram used available installed committed cached composition processes",
        action: Action::Navigate(Page::Memory),
    },
    SearchEntry {
        title: "GPU & devices",
        subtitle: "Graphics adapter, engines and VRAM",
        group: "Pages",
        keywords: "gpu graphics adapter engines vram video memory devices processes",
        action: Action::Navigate(Page::Gpu),
    },
    SearchEntry {
        title: "NPU",
        subtitle: "Neural processing unit activity and memory",
        group: "Pages",
        keywords: "npu neural ai boost accelerator ai processing unit utilization memory history",
        action: Action::Navigate(Page::Npu),
    },
    SearchEntry {
        title: "Storage",
        subtitle: "Disk activity, drives and capacity",
        group: "Pages",
        keywords: "disk storage drives capacity used free read write smart health",
        action: Action::Navigate(Page::Storage),
    },
    SearchEntry {
        title: "Battery",
        subtitle: "Power, charge and remaining time",
        group: "Pages",
        keywords: "battery power charge ac charging rate health remaining estimate",
        action: Action::Navigate(Page::Battery),
    },
    SearchEntry {
        title: "Network",
        subtitle: "Adapters and live transfer rates",
        group: "Pages",
        keywords: "network wifi ethernet adapter send receive upload download bandwidth",
        action: Action::Navigate(Page::Network),
    },
    SearchEntry {
        title: "Usage history",
        subtitle: "Recorded metrics, days and cleanup runs",
        group: "Pages",
        keywords: "usage history archive recorded metrics days data export calendar search sort timeline foreground sessions battery apps",
        action: Action::Navigate(Page::Usage),
    },
    SearchEntry {
        title: "Cleanup",
        subtitle: "Operations, preview and last receipt",
        group: "Pages",
        keywords: "clean cleanup operations preset preview receipt free memory",
        action: Action::Navigate(Page::Cleanup),
    },
    SearchEntry {
        title: "Schedule",
        subtitle: "Schedule calendar, upcoming and actual runs",
        group: "Pages",
        keywords: "schedule calendar routine automation trigger memory time history",
        action: Action::Navigate(Page::Schedule),
    },
    SearchEntry {
        title: "Activity",
        subtitle: "Cleanup history, schedules and export",
        group: "Pages",
        keywords: "activity history runs scheduled cleanup export csv json report",
        action: Action::Navigate(Page::Activity),
    },
    SearchEntry {
        title: "Settings",
        subtitle: "Theme, rail, alerts and maintenance",
        group: "Pages",
        keywords: "settings preferences theme amoled alerts quiet rail style ring bar graph items order scroll auto-hide music update latency schedule link version",
        action: Action::Navigate(Page::Settings),
    },
    SearchEntry {
        title: "About",
        subtitle: "What each page, control and limit does",
        group: "Pages",
        keywords: "about help guide features rail charts cleanup privacy limits version",
        action: Action::Navigate(Page::About),
    },
    SearchEntry {
        title: "Refresh telemetry",
        subtitle: "Action",
        group: "Actions",
        keywords: "refresh reload update live readings snapshot",
        action: Action::RefreshTelemetry,
    },
    SearchEntry {
        title: "Toggle preview data",
        subtitle: "Action",
        group: "Actions",
        keywords: "preview sample data chart demonstration",
        action: Action::TogglePreviewData,
    },
    SearchEntry {
        title: "Start cleanup",
        subtitle: "Action",
        group: "Actions",
        keywords: "clean run start cleanup memory",
        action: Action::Command(PageCommand::StartCleanup),
    },
    SearchEntry {
        title: "Toggle quiet mode",
        subtitle: "Action",
        group: "Actions",
        keywords: "quiet alerts notifications silence",
        action: Action::Command(PageCommand::ToggleQuietMode),
    },
];

/// Static search entries for the page framework.
pub fn search_entries() -> &'static [SearchEntry] {
    &PAGE_SEARCH_ENTRIES
}

/// Focusable chart control kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageControl {
    Range,
    Presentation,
    Command(PageCommand),
    /// Export uses the page's selected range, read when focus activates it.
    Export {
        json: bool,
    },
}

/// Static focus metadata for one page control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusEntry {
    pub focus: FocusId,
    pub page: Page,
    pub control: PageControl,
    pub label: &'static str,
}

pub const OVERVIEW_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-overview-range"),
        page: Page::Overview,
        control: PageControl::Range,
        label: "Overview chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-presentation"),
        page: Page::Overview,
        control: PageControl::Presentation,
        label: "Overview chart presentation",
    },
];

pub const CPU_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-cpu-range"),
        page: Page::Cpu,
        control: PageControl::Range,
        label: "CPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-presentation"),
        page: Page::Cpu,
        control: PageControl::Presentation,
        label: "CPU chart presentation",
    },
];

pub const MEMORY_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-memory-range"),
        page: Page::Memory,
        control: PageControl::Range,
        label: "Memory chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-presentation"),
        page: Page::Memory,
        control: PageControl::Presentation,
        label: "Memory chart presentation",
    },
];

pub const GPU_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-gpu-range"),
        page: Page::Gpu,
        control: PageControl::Range,
        label: "GPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-presentation"),
        page: Page::Gpu,
        control: PageControl::Presentation,
        label: "GPU chart presentation",
    },
];

pub const NPU_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-npu-range"),
        page: Page::Npu,
        control: PageControl::Range,
        label: "NPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-presentation"),
        page: Page::Npu,
        control: PageControl::Presentation,
        label: "NPU chart presentation",
    },
];

pub const STORAGE_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-storage-range"),
        page: Page::Storage,
        control: PageControl::Range,
        label: "Storage chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-presentation"),
        page: Page::Storage,
        control: PageControl::Presentation,
        label: "Storage chart presentation",
    },
];

pub const BATTERY_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-battery-range"),
        page: Page::Battery,
        control: PageControl::Range,
        label: "Battery chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-presentation"),
        page: Page::Battery,
        control: PageControl::Presentation,
        label: "Battery chart presentation",
    },
];

pub const NETWORK_FOCUS: [FocusEntry; 2] = [
    FocusEntry {
        focus: FocusId::new("page-network-range"),
        page: Page::Network,
        control: PageControl::Range,
        label: "Network chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-network-presentation"),
        page: Page::Network,
        control: PageControl::Presentation,
        label: "Network chart presentation",
    },
];

pub const CLEANUP_FOCUS: [FocusEntry; 10] = [
    FocusEntry {
        focus: FocusId::new("cleanup-preset"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::CyclePreset),
        label: "Cleanup preset",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-0"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(0)),
        label: "Standby list, low priority",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-1"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(1)),
        label: "Standby list, all",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-2"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(2)),
        label: "Working sets",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-3"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(3)),
        label: "Modified page list",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-4"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(4)),
        label: "Combined page list",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-5"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(5)),
        label: "Registry cache",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-6"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(6)),
        label: "Modified file cache",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-operation-7"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::ToggleOperation(7)),
        label: "System file cache",
    },
    FocusEntry {
        focus: FocusId::new("cleanup-start"),
        page: Page::Cleanup,
        control: PageControl::Command(PageCommand::StartCleanup),
        label: "Start cleanup",
    },
];

pub const ACTIVITY_FOCUS: [FocusEntry; 5] = [
    FocusEntry {
        focus: FocusId::new("page-activity-range"),
        page: Page::Activity,
        control: PageControl::Range,
        label: "Activity export range",
    },
    FocusEntry {
        focus: FocusId::new("activity-add-schedule"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::AddSchedule),
        label: "Add schedule",
    },
    FocusEntry {
        focus: FocusId::new("activity-export-csv"),
        page: Page::Activity,
        control: PageControl::Export { json: false },
        label: "Export activity CSV",
    },
    FocusEntry {
        focus: FocusId::new("activity-export-json"),
        page: Page::Activity,
        control: PageControl::Export { json: true },
        label: "Export activity JSON",
    },
    FocusEntry {
        focus: FocusId::new("activity-clear"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::ClearActivity),
        label: "Clear activity runs",
    },
];

pub const SETTINGS_FOCUS: [FocusEntry; 82] = [
    FocusEntry {
        focus: FocusId::new("settings-theme"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleTheme),
        label: "Theme",
    },
    FocusEntry {
        focus: FocusId::new("settings-dark-style"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleSystemDarkAmoled),
        label: "Windows dark mode style",
    },
    FocusEntry {
        focus: FocusId::new("settings-start-with-windows"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleAutoStart),
        label: "Start with Windows",
    },
    FocusEntry {
        focus: FocusId::new("settings-close-to-tray"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleCloseToTray),
        label: "Close to tray",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailEnabled),
        label: "Edge rail",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-music-autohide"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailMusicAutohide),
        label: "Auto-hide music disc",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-edge"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailEdge),
        label: "Rail side",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-style"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailVisualStyle),
        label: "Rail usage style",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Cpu,
            delta: -1,
        }),
        label: "Move CPU rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Cpu,
            delta: 1,
        }),
        label: "Move CPU rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Cpu)),
        label: "Show or hide CPU rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Gpu,
            delta: -1,
        }),
        label: "Move GPU rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Gpu,
            delta: 1,
        }),
        label: "Move GPU rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Gpu)),
        label: "Show or hide GPU rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Memory,
            delta: -1,
        }),
        label: "Move Memory rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Memory,
            delta: 1,
        }),
        label: "Move Memory rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Memory)),
        label: "Show or hide Memory rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-3"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Disk,
            delta: -1,
        }),
        label: "Move Disk rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-3"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Disk,
            delta: 1,
        }),
        label: "Move Disk rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-3"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Disk)),
        label: "Show or hide Disk rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-4"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Battery,
            delta: -1,
        }),
        label: "Move Battery rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-4"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Battery,
            delta: 1,
        }),
        label: "Move Battery rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-4"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Battery)),
        label: "Show or hide Battery rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-up-5"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Network,
            delta: -1,
        }),
        label: "Move Network rail item up",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-down-5"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::MoveRailMetric {
            metric: RailMetric::Network,
            delta: 1,
        }),
        label: "Move Network rail item down",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-item-toggle-5"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailItem(RailMetric::Network)),
        label: "Show or hide Network rail item",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-size"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailSize),
        label: "Rail size",
    },
    FocusEntry {
        focus: FocusId::new("settings-update-latency"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleUpdateLatencyMenu),
        label: "Update latency",
    },
    FocusEntry {
        focus: FocusId::new("settings-alerts-enabled"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleAlertsEnabled),
        label: "Health alerts",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-memory-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::MemoryUsed,
            delta_percent: -5,
        }),
        label: "Lower memory alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-memory-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::MemoryUsed,
            delta_percent: 5,
        }),
        label: "Raise memory alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-disk-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::DiskFree,
            delta_percent: -5,
        }),
        label: "Lower disk free alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-disk-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::DiskFree,
            delta_percent: 5,
        }),
        label: "Raise disk free alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-battery-low-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::BatteryLow,
            delta_percent: -5,
        }),
        label: "Lower battery low alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-battery-low-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::BatteryLow,
            delta_percent: 5,
        }),
        label: "Raise battery low alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-battery-health-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::BatteryHealth,
            delta_percent: -5,
        }),
        label: "Lower battery health alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-battery-health-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertThreshold {
            field: crate::state::AlertField::BatteryHealth,
            delta_percent: 5,
        }),
        label: "Raise battery health alert threshold",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-cooldown-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertCooldown(-5)),
        label: "Lower alert cooldown",
    },
    FocusEntry {
        focus: FocusId::new("settings-alert-cooldown-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertCooldown(5)),
        label: "Raise alert cooldown",
    },
    FocusEntry {
        focus: FocusId::new("settings-tray-notifications"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleTrayNotifications),
        label: "Tray notifications",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-mode"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleQuietMode),
        label: "Quiet mode",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-window"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleQuietWindowPreset),
        label: "Quiet hours",
    },
    FocusEntry {
        focus: FocusId::new("settings-open-schedule"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::OpenSchedule),
        label: "Open Schedule page",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleProtectedProcess(0)),
        label: "Protect explorer.exe",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleProtectedProcess(1)),
        label: "Protect csrss.exe",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleProtectedProcess(2)),
        label: "Protect dwm.exe",
    },
    FocusEntry {
        focus: FocusId::new("settings-acknowledge-alerts"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AcknowledgeAlerts),
        label: "Acknowledge all alerts",
    },
    FocusEntry {
        focus: FocusId::new("settings-clear-history"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ClearHistory),
        label: "Clear metric history",
    },
    FocusEntry {
        focus: FocusId::new("settings-clear-usage"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ClearUsage),
        label: "Clear usage history",
    },
    FocusEntry {
        focus: FocusId::new("settings-import-legacy"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ImportLegacy),
        label: "Import legacy selection",
    },
    FocusEntry {
        focus: FocusId::new("settings-copy-diagnostics"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CopyDiagnostics),
        label: "Copy diagnostics",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-variant"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailVariant),
        label: "Rail motion",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-theme"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailTheme),
        label: "Rail theme",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-gradient"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleRailGradientRings),
        label: "Gradient rings",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Cpu,
            ),
            delta: 1,
        }),
        label: "CPU ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Gpu,
            ),
            delta: 1,
        }),
        label: "GPU ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Memory,
            ),
            delta: 1,
        }),
        label: "Memory ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-3"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Disk,
            ),
            delta: 1,
        }),
        label: "Disk ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-4"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Battery,
            ),
            delta: 1,
        }),
        label: "Battery ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-5"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Metric(
                norlith_core::rail::RailMetric::Network,
            ),
            delta: 1,
        }),
        label: "Network ring color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-6"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Music,
            delta: 1,
        }),
        label: "Music disc color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-accent-7"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailAccent {
            slot: norlith_core::settings::RailAccentSlot::Settings,
            delta: 1,
        }),
        label: "Settings disc color",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-dwell-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Dwell,
            delta_ms: -20,
        }),
        label: "Lower rail activation delay",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-dwell-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Dwell,
            delta_ms: 20,
        }),
        label: "Raise rail activation delay",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-grace-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::CloseGrace,
            delta_ms: -50,
        }),
        label: "Lower rail close grace",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-grace-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::CloseGrace,
            delta_ms: 50,
        }),
        label: "Raise rail close grace",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-retract-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Retract,
            delta_ms: -20,
        }),
        label: "Lower rail retract time",
    },
    FocusEntry {
        focus: FocusId::new("settings-rail-retract-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Retract,
            delta_ms: 20,
        }),
        label: "Raise rail retract time",
    },
    FocusEntry {
        focus: FocusId::new("settings-toast-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Toast,
            delta_ms: -250,
        }),
        label: "Lower toast duration",
    },
    FocusEntry {
        focus: FocusId::new("settings-toast-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustRailTiming {
            field: crate::state::RailTimingField::Toast,
            delta_ms: 250,
        }),
        label: "Raise toast duration",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-memory-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::MemoryUsed,
            delta_percent: -1,
        }),
        label: "Lower memory alert clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-memory-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::MemoryUsed,
            delta_percent: 1,
        }),
        label: "Raise memory alert clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-disk-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::DiskFree,
            delta_percent: -1,
        }),
        label: "Lower disk alert clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-disk-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::DiskFree,
            delta_percent: 1,
        }),
        label: "Raise disk alert clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-battery-low-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::BatteryLow,
            delta_percent: -1,
        }),
        label: "Lower battery low clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-battery-low-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::BatteryLow,
            delta_percent: 1,
        }),
        label: "Raise battery low clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-battery-health-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::BatteryHealth,
            delta_percent: -1,
        }),
        label: "Lower battery health clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-hysteresis-battery-health-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustAlertHysteresis {
            field: crate::state::AlertField::BatteryHealth,
            delta_percent: 1,
        }),
        label: "Raise battery health clearance margin",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-start-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustQuietWindow {
            start: true,
            delta_minutes: -30,
        }),
        label: "Move quiet start earlier",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-start-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustQuietWindow {
            start: true,
            delta_minutes: 30,
        }),
        label: "Move quiet start later",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-end-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustQuietWindow {
            start: false,
            delta_minutes: -30,
        }),
        label: "Move quiet end earlier",
    },
    FocusEntry {
        focus: FocusId::new("settings-quiet-end-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustQuietWindow {
            start: false,
            delta_minutes: 30,
        }),
        label: "Move quiet end later",
    },
];

pub const NO_FOCUS: [FocusEntry; 0] = [];

pub const SCHEDULE_FOCUS: [FocusEntry; 28] = [
    FocusEntry {
        focus: FocusId::new("page-schedule-calendar-prev"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::PreviousScheduleMonth),
        label: "Previous calendar month",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-calendar-next"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::NextScheduleMonth),
        label: "Next calendar month",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-calendar-today"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ScheduleToday),
        label: "Today in schedule calendar",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-prev"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SelectSchedule(-1)),
        label: "Previous schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-next"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SelectSchedule(1)),
        label: "Next schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-add"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AddSchedule),
        label: "Add schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-remove"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::RemoveSelectedSchedule),
        label: "Remove schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-enabled"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleSelectedSchedule),
        label: "Schedule enabled",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-name"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::BeginScheduleNameEdit),
        label: "Schedule name",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-kind-memory"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SetScheduleTriggerKind(true)),
        label: "Memory-level trigger",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-kind-time"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SetScheduleTriggerKind(false)),
        label: "Time-based trigger",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-time-sign-in"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SetSelectedScheduleTrigger(0)),
        label: "At sign-in trigger",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-time-interval"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::SetSelectedScheduleTrigger(1)),
        label: "Every interval trigger",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-value-minus"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
        label: "Lower schedule trigger value",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-value-plus"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AdjustScheduleTriggerValue(5)),
        label: "Raise schedule trigger value",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-cooldown-minus"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AdjustScheduleCooldown(-5)),
        label: "Lower schedule cooldown",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-cooldown-plus"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AdjustScheduleCooldown(5)),
        label: "Raise schedule cooldown",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-0"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(0)),
        label: "Schedule operation 1",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-1"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(1)),
        label: "Schedule operation 2",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-2"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(2)),
        label: "Schedule operation 3",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-3"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(3)),
        label: "Schedule operation 4",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-4"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(4)),
        label: "Schedule operation 5",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-5"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(5)),
        label: "Schedule operation 6",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-6"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(6)),
        label: "Schedule operation 7",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-operation-7"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleOperation(7)),
        label: "Schedule operation 8",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-protected-0"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleProtected(0)),
        label: "Protect explorer.exe in this schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-protected-1"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleProtected(1)),
        label: "Protect csrss.exe in this schedule",
    },
    FocusEntry {
        focus: FocusId::new("page-schedule-protected-2"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::ToggleScheduleProtected(2)),
        label: "Protect dwm.exe in this schedule",
    },
];

pub const USAGE_FOCUS: [FocusEntry; 13] = [
    FocusEntry {
        focus: FocusId::new("page-usage-prev-month"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::PreviousUsageMonth),
        label: "Previous usage month",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-next-month"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::NextUsageMonth),
        label: "Next usage month",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-today"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::UsageToday),
        label: "Today in usage calendar",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-search"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::BeginUsageSearchEdit),
        label: "Search usage history",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-search-clear"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::ClearUsageSearch),
        label: "Clear usage search",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-0"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::SetUsageSort(
            crate::state::UsageSortKey::Foreground,
        )),
        label: "Sort usage by foreground time",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-1"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::SetUsageSort(
            crate::state::UsageSortKey::Activations,
        )),
        label: "Sort usage by observed opens",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-2"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::SetUsageSort(
            crate::state::UsageSortKey::Memory,
        )),
        label: "Sort usage by peak memory",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-3"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::SetUsageSort(crate::state::UsageSortKey::Cpu)),
        label: "Sort usage by CPU time",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-4"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::SetUsageSort(crate::state::UsageSortKey::Name)),
        label: "Sort usage by app name",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-sort-direction"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::ToggleUsageSortDirection),
        label: "Reverse usage sort direction",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-export-csv"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::ExportUsage { json: false }),
        label: "Export usage archive as CSV",
    },
    FocusEntry {
        focus: FocusId::new("page-usage-export-json"),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::ExportUsage { json: true }),
        label: "Export usage archive as JSON",
    },
];

/// Focus entries available on one route.
pub fn focus_entries(page: Page) -> &'static [FocusEntry] {
    match page {
        Page::Overview => &OVERVIEW_FOCUS[..],
        Page::Cpu => &CPU_FOCUS[..],
        Page::Memory => &MEMORY_FOCUS[..],
        Page::Gpu => &GPU_FOCUS[..],
        Page::Npu => &NPU_FOCUS[..],
        Page::Storage => &STORAGE_FOCUS[..],
        Page::Battery => &BATTERY_FOCUS[..],
        Page::Network => &NETWORK_FOCUS[..],
        Page::Usage => &USAGE_FOCUS[..],
        Page::Cleanup => &CLEANUP_FOCUS[..],
        Page::Schedule => &SCHEDULE_FOCUS[..],
        Page::Activity => &ACTIVITY_FOCUS[..],
        Page::Settings => &SETTINGS_FOCUS[..],
        Page::About => &[],
    }
}

/// Focus order for one route's controls.
pub fn focus_order(page: Page) -> Vec<FocusId> {
    focus_entries(page)
        .iter()
        .map(|entry| entry.focus)
        .collect()
}

/// Looks up one page focus entry.
pub fn focus_entry(page: Page, focus: FocusId) -> Option<&'static FocusEntry> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.focus == focus)
}

/// Focus id of a page's range control, when present.
pub fn range_focus_id(page: Page) -> Option<FocusId> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.control == PageControl::Range)
        .map(|entry| entry.focus)
}

/// Focus id of a page's presentation control, when present.
pub fn presentation_focus_id(page: Page) -> Option<FocusId> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.control == PageControl::Presentation)
        .map(|entry| entry.focus)
}

/// Action produced by activating a focused page control with the keyboard.
pub fn focus_action(page: Page, focus: FocusId, state: &PageViewState) -> Option<Action> {
    let entry = focus_entry(page, focus)?;
    match entry.control {
        PageControl::Range => {
            let current = state.range(page);
            let index = Range::ALL
                .iter()
                .position(|range| *range == current)
                .unwrap_or(0);
            let next = Range::ALL[(index + 1) % Range::ALL.len()];
            Some(Action::SetRange(page, next))
        }
        PageControl::Presentation => {
            let current = state.presentation(page);
            let options = presentations_for_page(page);
            let index = options
                .iter()
                .position(|presentation| *presentation == current)
                .unwrap_or(0);
            let next = options[(index + 1) % options.len()];
            Some(Action::SetPresentation(page, next))
        }
        PageControl::Command(command) => Some(Action::Command(command)),
        PageControl::Export { json } => Some(Action::Command(PageCommand::Export {
            range: state.range(page),
            json,
        })),
    }
}

/// Everything one page paint or measurement pass reads.
#[derive(Clone, Copy)]
pub struct PageContext<'a> {
    pub page: Page,
    pub shell: &'a Shell,
    pub telemetry: &'a TelemetryBundle,
    pub previous_telemetry: Option<&'a TelemetryBundle>,
    pub value_tween: f32,
    pub history: &'a HistoryStore,
    pub tokens: &'a Tokens,
    pub layout: &'a ShellLayout,
    pub viewport: D2D_RECT_F,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub content_width: f32,
    pub scroll_offset: f32,
    pub motion: &'a MotionState,
    pub now_ms: u64,
    pub hover: Option<Action>,
    pub mouse: Option<(f32, f32)>,
    pub pressed_action: Option<Action>,
    pub focused: Option<FocusId>,
    pub view: &'a PageViewState,
}

impl PageContext<'_> {
    pub fn selection(&self) -> ChartSelection {
        self.view.selection(self.page)
    }

    pub fn range(&self) -> Range {
        self.view.range(self.page)
    }

    pub fn presentation(&self) -> ChartPresentation {
        self.view.presentation(self.page)
    }

    pub fn hovered_range(&self) -> Option<Range> {
        match self.hover {
            Some(Action::SetRange(page, range)) if page == self.page => Some(range),
            _ => None,
        }
    }

    pub fn hovered_presentation(&self) -> Option<ChartPresentation> {
        match self.hover {
            Some(Action::SetPresentation(page, presentation)) if page == self.page => {
                Some(presentation)
            }
            _ => None,
        }
    }

    pub fn range_focused(&self) -> bool {
        range_focus_id(self.page).map_or(false, |id| Some(id) == self.focused)
    }

    pub fn presentation_focused(&self) -> bool {
        presentation_focus_id(self.page).map_or(false, |id| Some(id) == self.focused)
    }
}

/// Converts content-space bounds into client DIPs for the current scroll.
pub fn screen_rect(viewport: D2D_RECT_F, world: D2D_RECT_F, scroll_offset: f32) -> D2D_RECT_F {
    rect(
        viewport.left + world.left,
        viewport.top + world.top - scroll_offset,
        viewport.left + world.right,
        viewport.top + world.bottom - scroll_offset,
    )
}

/// Clips hit bounds to the visible content viewport.
pub fn clip_rect(bounds: D2D_RECT_F, viewport: D2D_RECT_F) -> Option<D2D_RECT_F> {
    let left = bounds.left.max(viewport.left);
    let top = bounds.top.max(viewport.top);
    let right = bounds.right.min(viewport.right);
    let bottom = bounds.bottom.min(viewport.bottom);
    if right <= left || bottom <= top {
        None
    } else {
        Some(rect(left, top, right, bottom))
    }
}

/// Width available to page content after reserving the scrollbar gutter.
pub fn page_content_width(viewport: D2D_RECT_F) -> f32 {
    (width(viewport) - SPACE_4).max(0.0)
}

/// World bounds of the title and subtitle block.
pub fn page_header_layout(width: f32) -> D2D_RECT_F {
    rect(0.0, 0.0, width.max(0.0), PAGE_HEADER_HEIGHT)
}

/// Paints a page's shared title and subtitle.
pub fn draw_page_heading(canvas: &Canvas<'_>, context: &PageContext<'_>) {
    let width = context.content_width;
    if width <= 0.0 {
        return;
    }
    let title = screen_rect(
        context.viewport,
        rect(0.0, 0.0, width, 40.0),
        context.scroll_offset,
    );
    let icon_size = 26.0_f32.min(height(title)).max(0.0);
    let icon_bounds = rect(
        title.left,
        title.top + (height(title) - icon_size) / 2.0,
        title.left + icon_size,
        title.top + (height(title) + icon_size) / 2.0,
    );
    icons::draw(
        canvas,
        icons::for_page(context.page),
        icon_bounds,
        brush_ref(&canvas.brushes.accent),
        2.2,
    );
    let title_bounds = rect(
        icon_bounds.right + SPACE_2,
        title.top,
        title.right,
        title.bottom,
    );
    canvas.text_display(
        context.page.title(),
        title_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let subtitle = screen_rect(
        context.viewport,
        rect(0.0, 42.0, width, 70.0),
        context.scroll_offset,
    );
    canvas.text_small(
        context.page.subtitle(),
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
}

/// Draws a card section title with a leading vector icon.
pub fn draw_card_title(canvas: &Canvas<'_>, icon: Icon, bounds: D2D_RECT_F, title: &str) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let size = 18.0_f32.min(height(bounds));
    let icon_bounds = rect(
        bounds.left,
        bounds.top + (height(bounds) - size) / 2.0,
        bounds.left + size,
        bounds.top + (height(bounds) + size) / 2.0,
    );
    icons::draw(
        canvas,
        icon,
        icon_bounds,
        brush_ref(&canvas.brushes.accent),
        1.8,
    );
    let text_bounds = rect(
        icon_bounds.right + SPACE_2,
        bounds.top,
        bounds.right,
        bounds.bottom,
    );
    canvas.text_section(title, text_bounds, brush_ref(&canvas.brushes.ink));
}

/// Shared grid layout for summary and per-core cards.
#[derive(Clone, Debug, PartialEq)]
pub struct GridLayout {
    pub cards: Vec<D2D_RECT_F>,
    pub height: f32,
}

/// Picks how many equal columns fit in `width` for `count` cards.
pub fn grid_columns(
    width: f32,
    count: usize,
    min_width: f32,
    gap: f32,
    max_columns: usize,
) -> usize {
    if count <= 1 || width <= 0.0 {
        return 1;
    }
    let upper = max_columns.max(1).min(count);
    for candidate in (1..=upper).rev() {
        let needed = candidate as f32 * min_width + (candidate - 1) as f32 * gap;
        if width >= needed {
            return candidate;
        }
    }
    1
}

/// Lays out cards in a responsive grid and returns their bounds and total height.
pub fn grid_layout(
    width: f32,
    y: f32,
    count: usize,
    card_height: f32,
    min_width: f32,
    gap: f32,
    max_columns: usize,
) -> GridLayout {
    if count == 0 {
        return GridLayout {
            cards: Vec::new(),
            height: 0.0,
        };
    }
    let columns = grid_columns(width, count, min_width, gap, max_columns);
    let rows = (count + columns - 1) / columns;
    let card_height = card_height.max(0.0);
    let gap = gap.max(0.0);
    let height = rows as f32 * card_height + rows.saturating_sub(1) as f32 * gap;
    let width = width.max(0.0);
    if width <= 0.0 {
        return GridLayout {
            cards: vec![rect(0.0, y, 0.0, y); count],
            height,
        };
    }
    let card_width = ((width - gap * (columns.saturating_sub(1)) as f32) / columns as f32).max(0.0);
    let mut cards = Vec::with_capacity(count);
    for index in 0..count {
        let column = index % columns;
        let row = index / columns;
        let left = column as f32 * (card_width + gap);
        let top = y + row as f32 * (card_height + gap);
        cards.push(rect(left, top, left + card_width, top + card_height));
    }
    GridLayout { cards, height }
}

/// Bounds and height of the chart range and presentation controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartControlsLayout {
    pub range: D2D_RECT_F,
    pub presentation: D2D_RECT_F,
    pub height: f32,
}

/// Lays out range chips and the presentation selector above a chart.
pub fn chart_controls_layout(width: f32, y: f32) -> ChartControlsLayout {
    let width = width.max(0.0);
    if width >= 560.0 {
        let range_width = (width * 0.38).clamp(220.0, 300.0).min(width);
        let presentation_left = range_width + SPACE_3;
        ChartControlsLayout {
            range: rect(0.0, y, range_width, y + CONTROL_HEIGHT),
            presentation: rect(
                presentation_left,
                y,
                width.max(presentation_left),
                y + CONTROL_HEIGHT,
            ),
            height: CONTROL_HEIGHT,
        }
    } else {
        let presentation_top = y + CONTROL_HEIGHT + SPACE_2;
        ChartControlsLayout {
            range: rect(0.0, y, width, y + CONTROL_HEIGHT),
            presentation: rect(
                0.0,
                presentation_top,
                width,
                presentation_top + CONTROL_HEIGHT,
            ),
            height: CONTROL_HEIGHT * 2.0 + SPACE_2,
        }
    }
}

/// Segment hit regions for the chart controls, clipped to the viewport.
pub fn control_hits(
    page: Page,
    viewport: D2D_RECT_F,
    scroll_offset: f32,
    controls: &ChartControlsLayout,
) -> Vec<HitRegion> {
    let mut hits = Vec::new();
    let range_screen = screen_rect(viewport, controls.range, scroll_offset);
    for (index, range) in Range::ALL.iter().copied().enumerate() {
        if let Some(segment) = segment_rect(range_screen, index, Range::ALL.len()) {
            if let Some(bounds) = clip_rect(segment, viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: Action::SetRange(page, range),
                    focus: range_focus_id(page),
                });
            }
        }
    }
    let presentation_screen = screen_rect(viewport, controls.presentation, scroll_offset);
    let presentations = presentations_for_page(page);
    for (index, presentation) in presentations.iter().copied().enumerate() {
        if let Some(segment) = segment_rect(presentation_screen, index, presentations.len()) {
            if let Some(bounds) = clip_rect(segment, viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: Action::SetPresentation(page, presentation),
                    focus: presentation_focus_id(page),
                });
            }
        }
    }
    hits
}

/// Paints the range chips and presentation selector.
pub fn draw_chart_controls(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    controls: &ChartControlsLayout,
) {
    let range_bounds = screen_rect(context.viewport, controls.range, context.scroll_offset);
    let range_pill = range_focus_id(context.page).map(|id| {
        let key = id.as_str();
        let target = charts::range_chip_index(context.range()) as f32;
        context.motion.control_spring(key, target, context.now_ms)
    });
    charts::draw_range_chips_at(
        canvas,
        range_bounds,
        context.range(),
        context.hovered_range(),
        range_pill,
    );
    if context.range_focused() {
        canvas.focus_ring(range_bounds, RADIUS_CONTROL);
    }
    let presentation_bounds = screen_rect(
        context.viewport,
        controls.presentation,
        context.scroll_offset,
    );
    let presentations = presentations_for_page(context.page);
    let presentation_index = presentations
        .iter()
        .position(|&item| item == context.presentation())
        .unwrap_or(0);
    let presentation_pill = presentation_focus_id(context.page).map(|id| {
        let key = id.as_str();
        context
            .motion
            .control_spring(key, presentation_index as f32, context.now_ms)
    });
    charts::draw_presentation_selector_at(
        canvas,
        presentation_bounds,
        presentations,
        context.presentation(),
        context.hovered_presentation(),
        presentation_pill,
    );
    if context.presentation_focused() {
        canvas.focus_ring(presentation_bounds, RADIUS_CONTROL);
    }
}

/// Paints controls and the shared chart card for one page.
pub fn draw_chart_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_index: usize,
    controls: &ChartControlsLayout,
    chart_world: D2D_RECT_F,
    input: &ChartInput<'_>,
) {
    draw_chart_controls(canvas, context, controls);
    let progress = card_entrance(context, card_index);
    if progress <= 0.001 {
        return;
    }
    let rise = (1.0 - progress) * 4.0;
    let raw_bounds = screen_rect(context.viewport, chart_world, context.scroll_offset);
    let chart_bounds = rect(
        raw_bounds.left,
        raw_bounds.top + rise,
        raw_bounds.right,
        raw_bounds.bottom + rise,
    );
    let motion = ChartMotion::from_state(context.motion, context.now_ms, input.presentation);
    let hover = context.mouse.and_then(|(x, y)| {
        let show_legend = input.series.len() > 1 && input.presentation.uses_legend();
        let show_axes = input.presentation.uses_axes();
        let layout = charts::chart_layout(chart_bounds, show_legend, show_axes);
        charts::hit_test(input, layout.plot, x, y)
    });
    let key = presentation_focus_id(context.page)
        .map(FocusId::as_str)
        .unwrap_or("chart-hover");
    let target = if hover.is_some() { 1.0 } else { 0.0 };
    let hover_alpha = context.motion.control_fade(
        key,
        target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let donut_hover =
        (input.presentation == ChartPresentation::Donut).then_some(charts::DonutHover {
            motion: context.motion,
            now_ms: context.now_ms,
            key,
        });
    let _ = crate::host::paint_with_alpha(canvas.target, chart_bounds, progress, || {
        charts::draw_chart_with_hover_at(
            canvas,
            chart_bounds,
            input,
            motion,
            hover.as_ref(),
            hover_alpha,
            context.mouse,
            donut_hover,
        );
        Ok(())
    });
}

/// Compact label and tone for the alert status card.
pub fn alert_summary(status: &AlertStatus) -> (String, ChipTone) {
    let count = status.active.len();
    if !status.enabled {
        return ("Alerts off".to_string(), ChipTone::Neutral);
    }
    if status.quiet.active && count == 0 {
        return ("Quiet mode".to_string(), ChipTone::Neutral);
    }
    if count == 0 {
        return ("No active alerts".to_string(), ChipTone::Success);
    }
    let label = if count == 1 {
        "1 active alert".to_string()
    } else {
        format!("{count} active alerts")
    };
    let critical = status
        .active
        .iter()
        .any(|alert| alert.severity == AlertSeverity::Critical);
    let tone = if critical {
        ChipTone::Danger
    } else {
        ChipTone::Warning
    };
    (label, tone)
}

/// One-line detail for the alert status card.
pub fn alert_detail(status: &AlertStatus) -> String {
    if !status.enabled {
        return "Health alerts are off.".to_string();
    }
    if let Some(first) = status.active.first() {
        if status.active.len() > 1 {
            return format!("{} (+{} more)", first.message, status.active.len() - 1);
        }
        return first.message.clone();
    }
    if status.quiet.active {
        return match (status.quiet.manual, status.quiet.window_active) {
            (true, true) => "Manual quiet and quiet hours are active.".to_string(),
            (true, false) => "Manual quiet mode is on.".to_string(),
            _ => "Quiet hours are active.".to_string(),
        };
    }
    "Health alerts are on.".to_string()
}

/// Adds a clipped hit region in content space when the control is enabled.
pub fn add_hit(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    action: Action,
    focus: Option<FocusId>,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    if let Some(clipped) = clip_rect(bounds, context.viewport) {
        hits.push(HitRegion {
            bounds: clipped,
            action,
            focus,
        });
    }
}

/// Adds a hit region only when a control is enabled.
pub fn command_hit(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    if enabled {
        add_hit(hits, context, world, action, focus);
    }
}

/// Visual state for a command button: disabled, focused, hovered or at rest.
pub fn button_visual(
    context: &PageContext<'_>,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) -> ButtonVisual {
    if !enabled {
        ButtonVisual::Disabled
    } else if context.pressed_action == Some(action) {
        ButtonVisual::Pressed
    } else if focus.map_or(false, |id| Some(id) == context.focused) {
        ButtonVisual::Focused
    } else if context.hover == Some(action) {
        ButtonVisual::Hover
    } else {
        ButtonVisual::Rest
    }
}

fn action_fade_key(prefix: &str, action: &Action) -> motion::FadeKey {
    let mut key = motion::FadeKey::new();
    let _ = key.write_str(prefix);
    let _ = write!(key, "{action:?}");
    key
}

/// Paints a button at screen bounds with Fast hover and press feedback.
pub fn paint_button_feedback(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    bounds: D2D_RECT_F,
    label: &str,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    let visual = button_visual(context, action, focus, enabled);
    let hover_target = if matches!(
        visual,
        ButtonVisual::Hover | ButtonVisual::Focused | ButtonVisual::Pressed
    ) {
        1.0
    } else {
        0.0
    };
    let press_target = if visual == ButtonVisual::Pressed {
        1.0
    } else {
        0.0
    };
    let hover_weight = context.motion.control_fade_key(
        action_fade_key("hover:", &action),
        hover_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let press_weight = context.motion.control_fade_key(
        action_fade_key("press:", &action),
        press_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    if visual == ButtonVisual::Disabled {
        canvas.button(bounds, label, kind, visual);
        return;
    }
    let blend_to = if visual == ButtonVisual::Focused {
        ButtonVisual::Focused
    } else {
        ButtonVisual::Hover
    };
    let focus_ring = focus.map_or(false, |id| Some(id) == context.focused);
    canvas.button_feedback(
        bounds,
        label,
        kind,
        blend_to,
        hover_weight,
        press_weight,
        focus_ring,
    );
}

/// Paints a labelled button with a leading icon and Fast feedback.
pub fn paint_button_feedback_icon(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    bounds: D2D_RECT_F,
    icon: Icon,
    label: &str,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    let visual = button_visual(context, action, focus, enabled);
    let hover_target = if matches!(
        visual,
        ButtonVisual::Hover | ButtonVisual::Focused | ButtonVisual::Pressed
    ) {
        1.0
    } else {
        0.0
    };
    let press_target = if visual == ButtonVisual::Pressed {
        1.0
    } else {
        0.0
    };
    let hover_weight = context.motion.control_fade_key(
        action_fade_key("hover:", &action),
        hover_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let press_weight = context.motion.control_fade_key(
        action_fade_key("press:", &action),
        press_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    if visual == ButtonVisual::Disabled {
        canvas.button(bounds, label, kind, visual);
        return;
    }
    let blend_to = if visual == ButtonVisual::Focused {
        ButtonVisual::Focused
    } else {
        ButtonVisual::Hover
    };
    let focus_ring = focus.map_or(false, |id| Some(id) == context.focused);
    canvas.button_feedback_icon(
        bounds,
        icon,
        label,
        kind,
        blend_to,
        hover_weight,
        press_weight,
        focus_ring,
    );
}

/// Paints an icon-only button at screen bounds with the same Fast feedback.
pub fn paint_icon_button_feedback(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    bounds: D2D_RECT_F,
    icon: Icon,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    let visual = button_visual(context, action, focus, enabled);
    let hover_target = if matches!(
        visual,
        ButtonVisual::Hover | ButtonVisual::Focused | ButtonVisual::Pressed
    ) {
        1.0
    } else {
        0.0
    };
    let press_target = if visual == ButtonVisual::Pressed {
        1.0
    } else {
        0.0
    };
    let hover_weight = context.motion.control_fade_key(
        action_fade_key("hover:", &action),
        hover_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    let press_weight = context.motion.control_fade_key(
        action_fade_key("press:", &action),
        press_target,
        context.now_ms,
        motion::DURATION_FAST,
        Easing::Decelerate,
    );
    if visual == ButtonVisual::Disabled {
        canvas.icon_button(bounds, icon, kind, visual);
        return;
    }
    let blend_to = if visual == ButtonVisual::Focused {
        ButtonVisual::Focused
    } else {
        ButtonVisual::Hover
    };
    let focus_ring = focus.map_or(false, |id| Some(id) == context.focused);
    canvas.icon_button_feedback(
        bounds,
        icon,
        kind,
        blend_to,
        hover_weight,
        press_weight,
        focus_ring,
    );
}

/// Paints a shared command button in content-space bounds.
pub fn draw_command_button(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    label: &str,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    paint_button_feedback(canvas, context, bounds, label, kind, action, focus, enabled);
}

/// Paints a shared command button with a leading vector icon.
pub fn draw_command_button_icon(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    icon: Icon,
    label: &str,
    kind: ButtonKind,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    paint_button_feedback_icon(
        canvas, context, bounds, icon, label, kind, action, focus, enabled,
    );
}

/// Paints one page card through the shared stagger entrance, fading and rising
/// the card and its contents together while hits stay at the settled layout.
pub fn with_card_entrance(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    index: usize,
    world: D2D_RECT_F,
    draw: impl FnOnce(&Canvas<'_>, &PageContext<'_>),
) {
    let progress = card_entrance(context, index);
    if progress <= 0.001 {
        return;
    }
    let rise = (1.0 - progress) * 4.0;
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    let bounds = rect(bounds.left, bounds.top, bounds.right, bounds.bottom + rise);
    let shifted = PageContext {
        scroll_offset: context.scroll_offset - rise,
        ..*context
    };
    let _ = crate::host::paint_with_alpha(canvas.target, bounds, progress, || {
        draw(canvas, &shifted);
        Ok(())
    });
}

/// Summary card content: a metric entry plus an optional caller note.
pub struct MetricCardData<'a> {
    pub title: &'static str,
    pub entry: &'a MetricEntry,
    pub detail: Option<String>,
}

/// Visible provenance badge for one metric reading: live, stale, preview,
/// estimate, history or unavailable. Every non-live value carries a badge.
fn metric_badge(entry: &MetricEntry) -> (&'static str, ChipTone) {
    let provenance = entry.provenance();
    if provenance == Provenance::Live && !entry.is_live() {
        ("Stale", ChipTone::Warning)
    } else if provenance == Provenance::Unavailable {
        ("Unavailable", ChipTone::Danger)
    } else {
        charts::provenance_badge(provenance).unwrap_or(("Unavailable", ChipTone::Danger))
    }
}

/// Interpolates a summary metric value between the previous telemetry snapshot
/// and the latest authoritative reading; a settled tween shows the latest text.
fn tweened_metric_text(context: &PageContext<'_>, entry: &MetricEntry) -> String {
    let previous = context.previous_telemetry.and_then(|bundle| {
        bundle
            .pages
            .iter()
            .find_map(|page| page.metric(entry.value.id))
    });
    tweened_metric_value_text(entry, previous, context.value_tween)
}

fn tweened_metric_value_text(
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
    factor: f32,
) -> String {
    let factor = if factor.is_finite() {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if factor >= 0.999
        || entry.value.unit == MetricUnit::Text
        || entry.value.provenance == Provenance::Unavailable
        || !entry.value.value.is_finite()
    {
        return entry.value.display_value();
    }
    let Some(previous) = previous else {
        return entry.value.display_value();
    };
    if previous.value.unit != entry.value.unit
        || previous.value.provenance != entry.value.provenance
        || previous.value.provenance == Provenance::Unavailable
        || !previous.value.value.is_finite()
    {
        return entry.value.display_value();
    }
    let mut shown = entry.value.clone();
    shown.value =
        previous.value.value + (entry.value.value - previous.value.value) * f64::from(factor);
    shown.display_value()
}

/// Short, honest card notes so the summary row never ends in an ellipsis; the
/// full reason text stays on the detail page when the summary omits it.
fn compact_metric_note(note: &str) -> &str {
    let trimmed = note.trim();
    if trimmed.starts_with("No neural") || trimmed.starts_with("No NPU") {
        "No NPU detected"
    } else if trimmed.starts_with("No battery") {
        "No battery"
    } else if trimmed.starts_with("No CPU time") {
        "No sample yet"
    } else if trimmed.starts_with("No GPU engine") {
        "No GPU engine"
    } else if trimmed.starts_with("The disk activity") {
        "No disk sample"
    } else if trimmed.starts_with("No network adapter") {
        "No adapter"
    } else {
        trimmed
    }
}

/// Draws one shared summary metric card with an exact value string.
fn draw_metric_card_text(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    title: &str,
    value_text: &str,
    entry: &MetricEntry,
    detail: Option<&str>,
    hovered: bool,
    sparkline: Option<&Series>,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    canvas.card_state(bounds, hovered);
    let inner = inset(bounds, SPACE_4, SPACE_3);
    if width(inner) <= 0.0 || height(inner) <= 0.0 {
        return;
    }
    let has_trend = sparkline.is_some_and(|series| series.points.len() >= 2);
    let trend_width = if has_trend && width(inner) >= 190.0 {
        (width(inner) * 0.32).clamp(58.0, 88.0)
    } else {
        0.0
    };
    let text_right = if trend_width > 0.0 {
        (inner.right - trend_width - SPACE_2).max(inner.left)
    } else {
        inner.right
    };
    let title_bounds = rect(inner.left, inner.top, text_right, inner.top + 16.0);
    canvas.text_small(
        &charts::fit_text(title, width(title_bounds), TYPE_SMALL),
        title_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let value_bounds = rect(inner.left, inner.top + 18.0, text_right, inner.top + 48.0);
    canvas.text_heading(
        &charts::fit_text(value_text, width(value_bounds), TYPE_HEADING),
        value_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    if let Some(series) = sparkline.filter(|_| has_trend && trend_width > 0.0) {
        let spark_bounds = rect(
            inner.right - trend_width,
            inner.top + 20.0,
            inner.right,
            inner.top + 48.0,
        );
        charts::draw_sparkline(canvas, spark_bounds, series, SeriesColor::Blue, 1.0);
    }
    let bottom_top = (inner.bottom - 18.0).max(inner.top + 48.0);
    let bottom_bounds = rect(inner.left, bottom_top, inner.right, inner.bottom);
    let (badge_label, badge_tone) = metric_badge(entry);
    let chip_width = charts::badge_width(badge_label).min(width(bottom_bounds));
    let chip_height = 18.0_f32.min(height(bottom_bounds));
    let chip_bounds = rect(
        bottom_bounds.left,
        bottom_bounds.top,
        bottom_bounds.left + chip_width,
        bottom_bounds.top + chip_height,
    );
    if chip_width > 0.0 && chip_height > 0.0 {
        canvas.chip(chip_bounds, badge_label, badge_tone);
    }
    let note = compact_metric_note(entry.reason().or(detail).unwrap_or(""));
    let note_left = (chip_bounds.right + SPACE_2).min(bottom_bounds.right);
    if !note.is_empty() && bottom_bounds.right > note_left {
        let note_bounds = rect(
            note_left,
            bottom_bounds.top,
            bottom_bounds.right,
            bottom_bounds.bottom,
        );
        if charts::fit_text(note, width(note_bounds), TYPE_SMALL) == note {
            canvas.text_small(note, note_bounds, brush_ref(&canvas.brushes.muted));
        } else if charts::fit_text("See page", width(note_bounds), TYPE_SMALL) == "See page" {
            canvas.text_small("See page", note_bounds, brush_ref(&canvas.brushes.muted));
        }
    }
}

/// Draws one shared summary metric card from its authoritative reading.
pub fn draw_metric_card(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    title: &str,
    entry: &MetricEntry,
    detail: Option<&str>,
) {
    let value_text = entry.value.display_value();
    draw_metric_card_text(
        canvas,
        bounds,
        title,
        &value_text,
        entry,
        detail,
        false,
        None,
    );
}

/// Per-card entrance progress with a capped 26 ms stagger over 320 ms.
pub fn card_entrance(context: &PageContext<'_>, index: usize) -> f32 {
    let raw = crate::host::clamp_alpha(
        context
            .motion
            .sample(crate::ui::motion::CARDS, context.now_ms)
            .unwrap_or(1.0),
    );
    if raw >= 1.0 {
        return 1.0;
    }
    let total = crate::ui::motion::DURATION_EMPHASIZED;
    let total_ms = total as f32;
    let delay = norlith_core::motion::stagger_delay_ms(index, 26, total) as f32;
    let span = (total_ms - delay).max(1.0);
    let local = ((raw * total_ms - delay) / span).clamp(0.0, 1.0);
    norlith_core::motion::Easing::Decelerate.sample(local)
}

/// Draws one staggered entrance card by offsetting and fading the shared card.
pub fn draw_metric_card_entrance(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    index: usize,
    bounds: D2D_RECT_F,
    title: &str,
    entry: &MetricEntry,
    detail: Option<&str>,
) {
    let progress = card_entrance(context, index);
    if progress <= 0.001 || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let rise = (1.0 - progress) * 4.0;
    let shifted = rect(
        bounds.left,
        bounds.top + rise,
        bounds.right,
        bounds.bottom + rise,
    );
    let value_text = tweened_metric_text(context, entry);
    let _ = crate::host::paint_with_alpha(canvas.target, shifted, progress, || {
        draw_metric_card_text(
            canvas,
            shifted,
            title,
            &value_text,
            entry,
            detail,
            false,
            None,
        );
        Ok(())
    });
}

/// Draws one staggered summary card that navigates when activated, including
/// the shared hover surface while the pointer is over it.
pub fn draw_nav_metric_card_entrance(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    index: usize,
    bounds: D2D_RECT_F,
    title: &str,
    entry: &MetricEntry,
    detail: Option<&str>,
    action: Action,
    sparkline: Option<&Series>,
) {
    let progress = card_entrance(context, index);
    if progress <= 0.001 || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let rise = (1.0 - progress) * 4.0;
    let shifted = rect(
        bounds.left,
        bounds.top + rise,
        bounds.right,
        bounds.bottom + rise,
    );
    let value_text = tweened_metric_text(context, entry);
    let hovered = context.hover == Some(action);
    let _ = crate::host::paint_with_alpha(canvas.target, shifted, progress, || {
        draw_metric_card_text(
            canvas,
            shifted,
            title,
            &value_text,
            entry,
            detail,
            hovered,
            sparkline,
        );
        Ok(())
    });
}

/// Draws one summary card from its shared content struct.
pub fn draw_metric_card_data(canvas: &Canvas<'_>, bounds: D2D_RECT_F, data: &MetricCardData<'_>) {
    draw_metric_card(
        canvas,
        bounds,
        data.title,
        data.entry,
        data.detail.as_deref(),
    );
}

/// Paints wrapped small text inside a message region.
pub fn draw_message(canvas: &Canvas<'_>, bounds: D2D_RECT_F, message: &str, unavailable: bool) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let max_chars = ((width(bounds) / (TYPE_SMALL * 0.55)).floor() as usize).max(8);
    let lines = charts::wrap_lines(message, max_chars, 2);
    let line_height = 16.0_f32;
    for (index, line) in lines.iter().enumerate() {
        let top = bounds.top + index as f32 * line_height;
        if top >= bounds.bottom {
            break;
        }
        let line_bounds = rect(
            bounds.left,
            top,
            bounds.right,
            (top + line_height).min(bounds.bottom),
        );
        canvas.text_small(
            line,
            line_bounds,
            if unavailable {
                brush_ref(&canvas.brushes.amber)
            } else {
                brush_ref(&canvas.brushes.muted)
            },
        );
    }
}

/// Paints a label, formatted value and horizontal bar row.
pub fn draw_bar_row(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    label: &str,
    value: &str,
    fraction: f32,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let label_width = (width(bounds) * 0.30).clamp(72.0, 170.0).min(width(bounds));
    let value_width = (width(bounds) * 0.22)
        .clamp(56.0, 110.0)
        .min((width(bounds) - label_width).max(0.0));
    let label_bounds = rect(
        bounds.left,
        bounds.top,
        bounds.left + label_width,
        bounds.bottom,
    );
    let value_bounds = rect(
        bounds.right - value_width,
        bounds.top,
        bounds.right,
        bounds.bottom,
    );
    let text_top = bounds.top + ((height(bounds) - 16.0) * 0.5).max(0.0);
    let line_bounds =
        |left: f32, right: f32| rect(left, text_top, right, (text_top + 16.0).min(bounds.bottom));
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        line_bounds(label_bounds.left, label_bounds.right),
        brush_ref(&canvas.brushes.ink),
    );
    canvas.text_small(
        &charts::fit_text(value, width(value_bounds), TYPE_SMALL),
        line_bounds(value_bounds.left, value_bounds.right),
        brush_ref(&canvas.brushes.muted),
    );
    let track_left = (label_bounds.right + SPACE_2)
        .min((value_bounds.left - SPACE_2).max(label_bounds.right))
        .max(bounds.left);
    let track_right = (value_bounds.left - SPACE_2).max(track_left);
    let center_y = bounds.top + height(bounds) * 0.5;
    let track_height = 8.0_f32.min(height(bounds)).max(2.0);
    let track = rect(
        track_left,
        center_y - track_height * 0.5,
        track_right,
        center_y + track_height * 0.5,
    );
    canvas.fill_round(track, RADIUS_SMALL, brush_ref(&canvas.brushes.track));
    let fraction = clamp01(fraction);
    let fill_right = track.left + width(track) * fraction;
    if fill_right > track.left && width(track) > 0.0 {
        let fill = rect(track.left, track.top, fill_right, track.bottom);
        canvas.fill_round(fill, RADIUS_SMALL, brush_ref(&canvas.brushes.accent));
    }
}

/// A row of the composition card.
pub struct BarRowData {
    pub label: &'static str,
    pub value: String,
    pub fraction: f32,
}

/// A row of a generic bar card with a runtime label.
pub struct BarListRow {
    pub label: String,
    pub value: String,
    pub fraction: f32,
}

/// Process table geometry in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessTableLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub column_header: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
    pub action_mode: ProcessActionMode,
}

/// How process row actions are laid out beside or below the row text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessActionMode {
    DisplayOnly,
    Inline,
    Stacked,
}

/// One process row action button in content-space bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessActionButton {
    pub bounds: D2D_RECT_F,
    pub command: PageCommand,
    pub label: &'static str,
}

/// Measures a display-only process table card for `rows` entries.
pub fn process_table_layout(width: f32, y: f32, rows: usize) -> ProcessTableLayout {
    process_table_layout_for(width, y, rows, false)
}

/// Measures an Overview process table that offers compact row actions.
pub fn process_table_layout_with_actions(width: f32, y: f32, rows: usize) -> ProcessTableLayout {
    process_table_layout_for(width, y, rows, true)
}

fn process_table_layout_for(width: f32, y: f32, rows: usize, actions: bool) -> ProcessTableLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4;
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let action_mode = if !actions {
        ProcessActionMode::DisplayOnly
    } else if inner_width < PROCESS_ACTION_INLINE_MIN_WIDTH {
        ProcessActionMode::Stacked
    } else {
        ProcessActionMode::Inline
    };
    let row_height = if action_mode == ProcessActionMode::Stacked {
        PROCESS_ACTION_STACKED_ROW_HEIGHT
    } else {
        PROCESS_ROW_HEIGHT
    };
    let title_top = y + SPACE_4;
    let title = rect(inner_left, title_top, inner_right, title_top + 22.0);
    let column_top = title.bottom + SPACE_1;
    let column_header = rect(inner_left, column_top, inner_right, column_top + 20.0);
    let body_top = column_header.bottom + SPACE_1;
    let mut row_rects = Vec::with_capacity(rows);
    for index in 0..rows {
        let top = body_top + index as f32 * row_height;
        row_rects.push(rect(inner_left, top, inner_right, top + row_height));
    }
    let message = if rows == 0 {
        Some(rect(
            inner_left,
            body_top,
            inner_right,
            body_top + PROCESS_EMPTY_HEIGHT,
        ))
    } else {
        None
    };
    let body_bottom = message
        .map(|bounds| bounds.bottom)
        .or_else(|| row_rects.last().map(|bounds| bounds.bottom))
        .unwrap_or(body_top);
    let card = rect(0.0, y, width, body_bottom + SPACE_4);
    ProcessTableLayout {
        card,
        title,
        column_header,
        rows: row_rects,
        message,
        height: card.bottom - y,
        action_mode,
    }
}

/// Content-space text columns for a process row after action space is reserved.
pub fn process_row_text_bounds(
    action_mode: ProcessActionMode,
    row_bounds: D2D_RECT_F,
) -> D2D_RECT_F {
    if action_mode != ProcessActionMode::Inline {
        return row_bounds;
    }
    let text_right =
        (row_bounds.right - PROCESS_ACTION_COLUMN_WIDTH - SPACE_2).max(row_bounds.left);
    rect(
        row_bounds.left,
        row_bounds.top,
        text_right,
        row_bounds.bottom,
    )
}

fn action_button_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 8.6 + 24.0).clamp(56.0, PROCESS_ACTION_COLUMN_WIDTH)
}

/// Whether a process row is on the user's protected list. The host enforces
/// this again before every action; the UI hides its controls for that row.
pub fn process_entry_is_user_protected(context: &PageContext<'_>, entry: &ProcessReading) -> bool {
    let settings = context.shell.current_settings();
    let file_name = entry.identity.as_ref().and_then(|identity| {
        std::path::Path::new(&identity.executable_path)
            .file_name()
            .and_then(|name| name.to_str())
    });
    settings.protected_process_names.iter().any(|protected| {
        let trimmed = protected.trim();
        !trimmed.is_empty()
            && (trimmed.eq_ignore_ascii_case(entry.name.trim())
                || file_name.is_some_and(|file| trimmed.eq_ignore_ascii_case(file)))
    })
}

/// Compact action buttons for a unique-PID process row; grouped rows get none.
pub fn process_action_buttons(
    action_mode: ProcessActionMode,
    row_bounds: D2D_RECT_F,
    entry: &ProcessReading,
) -> Vec<ProcessActionButton> {
    if action_mode == ProcessActionMode::DisplayOnly {
        return Vec::new();
    }
    let Some(pid) = entry.pid else {
        return Vec::new();
    };
    let specs: Vec<(&'static str, PageCommand)> = if entry.actions.restart_explorer {
        vec![("Restart Explorer", PageCommand::RestartExplorer)]
    } else {
        let mut specs = Vec::with_capacity(2);
        if entry.actions.stop {
            specs.push(("Stop", PageCommand::StopProcess(pid)));
        }
        if entry.actions.restart {
            specs.push(("Restart", PageCommand::RestartProcess(pid)));
        }
        specs
    };
    if specs.is_empty() {
        return Vec::new();
    }
    let gap = SPACE_1;
    let mut widths = [0.0_f32; 2];
    let mut natural_total = 0.0_f32;
    for (index, (label, _)) in specs.iter().enumerate() {
        let button_width = action_button_width(label);
        widths[index] = button_width;
        natural_total += button_width;
    }
    natural_total += gap * specs.len().saturating_sub(1) as f32;
    let available = width(row_bounds).max(0.0);
    let scale = if natural_total > available && natural_total > 0.0 {
        (available / natural_total).max(0.0)
    } else {
        1.0
    };
    let total_width = natural_total * scale;
    let left = (row_bounds.right - total_width).max(row_bounds.left);
    let desired_top = match action_mode {
        ProcessActionMode::Stacked => row_bounds.bottom - SPACE_1 - PROCESS_ACTION_BUTTON_HEIGHT,
        _ => row_bounds.top + (height(row_bounds) - PROCESS_ACTION_BUTTON_HEIGHT) * 0.5,
    };
    let top = desired_top.clamp(row_bounds.top, row_bounds.bottom);
    let bottom = (top + PROCESS_ACTION_BUTTON_HEIGHT).min(row_bounds.bottom);
    let mut buttons = Vec::with_capacity(specs.len());
    let mut cursor = left;
    for (index, (label, command)) in specs.iter().enumerate() {
        let button_width = widths[index] * scale;
        buttons.push(ProcessActionButton {
            bounds: rect(cursor, top, cursor + button_width, bottom),
            command: *command,
            label: *label,
        });
        cursor += button_width + gap * scale;
    }
    buttons
}

/// Sorts process readings by a real column with a stable name/PID tie-break.
pub fn sorted_processes<'a>(
    entries: &'a [ProcessReading],
    sort: ProcessSort,
) -> Vec<&'a ProcessReading> {
    let mut list: Vec<&ProcessReading> = entries.iter().collect();
    list.sort_by(|left, right| {
        let ordering = match sort.key {
            ProcessSortKey::Cpu => numeric_order(left.cpu.value.value, right.cpu.value.value),
            ProcessSortKey::Memory => {
                numeric_order(left.working_set.value.value, right.working_set.value.value)
            }
            ProcessSortKey::Gpu => numeric_order(left.gpu.value.value, right.gpu.value.value),
            ProcessSortKey::Pid => match (left.pid, right.pid) {
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
            ProcessSortKey::Name => left
                .name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase()),
        };
        let ordering = if sort.descending {
            ordering.reverse()
        } else {
            ordering
        };
        ordering
            .then_with(|| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            })
            .then_with(|| left.pid.cmp(&right.pid))
    });
    list
}

fn numeric_order(left: f64, right: f64) -> std::cmp::Ordering {
    let left_ok = left.is_finite();
    let right_ok = right.is_finite();
    match (left_ok, right_ok) {
        (true, true) => left
            .partial_cmp(&right)
            .unwrap_or(std::cmp::Ordering::Equal),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => std::cmp::Ordering::Equal,
    }
}

/// Applies the chosen sort while keeping hovered/selected row positions pinned
/// by the shell's snapshot order until the interaction ends.
pub fn ordered_processes<'a>(
    context: &PageContext<'_>,
    entries: &'a [ProcessReading],
) -> Vec<&'a ProcessReading> {
    let sorted = sorted_processes(entries, context.shell.process_sort());
    let Some(order) = context.shell.process_order_snapshot() else {
        return sorted;
    };
    let mut placed: Vec<Option<&ProcessReading>> = vec![None; sorted.len()];
    let mut used = vec![false; sorted.len()];
    for (index, pid) in order.iter().enumerate().take(sorted.len()) {
        if placed[index].is_some() {
            continue;
        }
        if let Some((position, entry)) = sorted
            .iter()
            .enumerate()
            .find(|(position, entry)| !used[*position] && entry.pid == Some(*pid))
        {
            placed[index] = Some(entry);
            used[position] = true;
        }
    }
    let mut remaining = sorted
        .into_iter()
        .enumerate()
        .filter(|(position, _)| !used[*position])
        .map(|(_, entry)| entry);
    placed
        .into_iter()
        .map(|slot| slot.or_else(|| remaining.next()))
        .flatten()
        .collect()
}

/// Which metric each process row emphasises in the primary value column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessEmphasis {
    Cpu,
    Memory,
    Gpu,
}

/// Splits a process row into name, PID, primary value and secondary value
/// bounds.
pub fn process_columns(bounds: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F, D2D_RECT_F, D2D_RECT_F) {
    let available = width(bounds);
    let gap = SPACE_3;
    let pid_width = (available * 0.10).clamp(32.0, 56.0);
    let primary_width = (available * 0.18).clamp(56.0, 110.0);
    let secondary_width = (available * 0.22).clamp(64.0, 130.0);
    let name_width = (available - pid_width - primary_width - secondary_width - gap * 3.0).max(0.0);
    let name = rect(
        bounds.left,
        bounds.top,
        bounds.left + name_width,
        bounds.bottom,
    );
    let pid = rect(
        name.right + gap,
        bounds.top,
        name.right + gap + pid_width,
        bounds.bottom,
    );
    let primary = rect(
        pid.right + gap,
        bounds.top,
        pid.right + gap + primary_width,
        bounds.bottom,
    );
    let secondary = rect(
        primary.right + gap,
        bounds.top,
        bounds.right.max(primary.right + gap),
        bounds.bottom,
    );
    (name, pid, primary, secondary)
}

fn draw_staggered_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    index: usize,
    world_bounds: D2D_RECT_F,
    draw: impl FnOnce(&Canvas<'_>, &PageContext<'_>) -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    let screen = screen_rect(context.viewport, world_bounds, context.scroll_offset);
    if width(screen) <= 0.0 || height(screen) <= 0.0 {
        return Ok(());
    }
    let progress = card_entrance(context, index);
    if progress <= 0.001 {
        return Ok(());
    }
    let rise = (1.0 - progress) * 4.0;
    let shifted = PageContext {
        viewport: rect(
            context.viewport.left,
            context.viewport.top + rise,
            context.viewport.right,
            context.viewport.bottom + rise,
        ),
        ..*context
    };
    let layer_bounds = rect(
        screen.left - 8.0,
        screen.top - 8.0,
        screen.right + 8.0,
        screen.bottom + 8.0,
    );
    crate::host::paint_with_alpha(canvas.target, layer_bounds, progress, || {
        draw(canvas, &shifted)
    })
}

/// Paints one shared process table card with the card entrance stagger.
pub fn draw_process_table(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_index: usize,
    layout: &ProcessTableLayout,
    title: &str,
    entries: &[ProcessReading],
    emphasis: ProcessEmphasis,
    unavailable_reason: Option<&str>,
) {
    let ordered: Vec<ProcessReading> = ordered_processes(context, entries)
        .into_iter()
        .cloned()
        .collect();
    let _ = draw_staggered_card(
        canvas,
        context,
        card_index,
        layout.card,
        |canvas, context| {
            draw_process_table_body(
                canvas,
                context,
                layout,
                title,
                &ordered,
                emphasis,
                unavailable_reason,
            );
            Ok(())
        },
    );
}

fn draw_process_table_body(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &ProcessTableLayout,
    title: &str,
    entries: &[ProcessReading],
    emphasis: ProcessEmphasis,
    unavailable_reason: Option<&str>,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(
        canvas,
        Icon::Activity,
        title_bounds,
        &charts::fit_text(title, (width(title_bounds) - 26.0).max(0.0), TYPE_SECTION),
    );
    let header_bounds = screen_rect(
        context.viewport,
        layout.column_header,
        context.scroll_offset,
    );
    let header_text = process_row_text_bounds(layout.action_mode, header_bounds);
    let (header_name, header_pid, header_primary, header_secondary) = process_columns(header_text);
    let primary_label = match emphasis {
        ProcessEmphasis::Cpu => "CPU",
        ProcessEmphasis::Memory => "Memory",
        ProcessEmphasis::Gpu => "GPU",
    };
    let secondary_label = match emphasis {
        ProcessEmphasis::Cpu => "Memory",
        ProcessEmphasis::Memory => "CPU",
        ProcessEmphasis::Gpu => "CPU",
    };
    let sort = context.shell.process_sort();
    let primary_key = match emphasis {
        ProcessEmphasis::Cpu => ProcessSortKey::Cpu,
        ProcessEmphasis::Memory => ProcessSortKey::Memory,
        ProcessEmphasis::Gpu => ProcessSortKey::Gpu,
    };
    let secondary_key = match emphasis {
        ProcessEmphasis::Cpu => ProcessSortKey::Memory,
        ProcessEmphasis::Memory => ProcessSortKey::Cpu,
        ProcessEmphasis::Gpu => ProcessSortKey::Cpu,
    };
    let header = |label: &str, key: ProcessSortKey| {
        let arrow = if sort.key == key {
            if sort.descending {
                " v"
            } else {
                " ^"
            }
        } else {
            ""
        };
        format!("{label}{arrow}")
    };
    canvas.text_caption("Process", header_name, brush_ref(&canvas.brushes.muted));
    canvas.text_caption(
        &header("PID", ProcessSortKey::Pid),
        header_pid,
        brush_ref(&canvas.brushes.muted),
    );
    canvas.text_caption(
        &header(primary_label, primary_key),
        header_primary,
        brush_ref(&canvas.brushes.muted),
    );
    canvas.text_caption(
        &header(secondary_label, secondary_key),
        header_secondary,
        brush_ref(&canvas.brushes.muted),
    );
    if layout.action_mode == ProcessActionMode::Inline {
        let action_left =
            (header_bounds.right - PROCESS_ACTION_COLUMN_WIDTH).max(header_bounds.left);
        let action_header = rect(
            action_left,
            header_bounds.top,
            header_bounds.right,
            header_bounds.bottom,
        );
        canvas.text_caption("Actions", action_header, brush_ref(&canvas.brushes.muted));
    }
    if entries.is_empty() {
        let message_bounds = layout
            .message
            .map(|bounds| screen_rect(context.viewport, bounds, context.scroll_offset))
            .unwrap_or(header_bounds);
        let message = match unavailable_reason {
            Some(reason) if !reason.trim().is_empty() => format!("Unavailable: {reason}"),
            _ => "No process readings.".to_string(),
        };
        let inner = inset(message_bounds, SPACE_3, SPACE_2);
        draw_message(canvas, inner, &message, unavailable_reason.is_some());
        return;
    }
    for (entry, row) in entries.iter().zip(layout.rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        if let Some(pid) = entry.pid {
            let selected = context
                .shell
                .selected_process_identity()
                .is_some_and(|selected| {
                    selected.matches(
                        pid,
                        entry
                            .identity
                            .as_ref()
                            .map(|identity| identity.creation_time_100ns),
                        entry
                            .identity
                            .as_ref()
                            .map(|identity| identity.executable_path.as_str()),
                    )
                });
            if selected {
                canvas.fill_round(
                    row_bounds,
                    RADIUS_CONTROL,
                    brush_ref(&canvas.brushes.card_hover),
                );
                canvas.stroke_round(
                    row_bounds,
                    RADIUS_CONTROL,
                    brush_ref(&canvas.brushes.accent),
                    1.0,
                );
            }
        }
        let text_row = process_row_text_bounds(layout.action_mode, *row);
        let text_bounds = screen_rect(context.viewport, text_row, context.scroll_offset);
        let (name_bounds, pid_bounds, primary_bounds, secondary_bounds) =
            process_columns(text_bounds);
        let (line_top, line_bottom) = match layout.action_mode {
            ProcessActionMode::Stacked => (
                row_bounds.top + 7.0,
                (row_bounds.top + 27.0).min(row_bounds.bottom),
            ),
            _ => (
                row_bounds.top + 9.0_f32.min(height(row_bounds) * 0.3),
                row_bounds.bottom,
            ),
        };
        let line = |bounds: D2D_RECT_F| {
            rect(
                bounds.left,
                line_top,
                bounds.right,
                line_bottom.max(line_top),
            )
        };
        let display_name = entry.name.clone();
        let pid_text = entry
            .pid
            .map(|pid| pid.to_string())
            .unwrap_or_else(|| "-".to_string());
        let (primary_value, secondary_value) = match emphasis {
            ProcessEmphasis::Cpu => (
                entry.cpu.value.display_value(),
                entry.working_set.value.display_value(),
            ),
            ProcessEmphasis::Memory => (
                entry.working_set.value.display_value(),
                entry.cpu.value.display_value(),
            ),
            ProcessEmphasis::Gpu => (
                entry.gpu.value.display_value(),
                entry.cpu.value.display_value(),
            ),
        };
        canvas.text_small(
            &charts::fit_text(&display_name, width(name_bounds), TYPE_SMALL),
            line(name_bounds),
            brush_ref(&canvas.brushes.ink),
        );
        canvas.text_small(
            &charts::fit_text(&pid_text, width(pid_bounds), TYPE_SMALL),
            line(pid_bounds),
            brush_ref(&canvas.brushes.muted),
        );
        canvas.text_small(
            &charts::fit_text(&primary_value, width(primary_bounds), TYPE_SMALL),
            line(primary_bounds),
            brush_ref(&canvas.brushes.muted),
        );
        canvas.text_small(
            &charts::fit_text(&secondary_value, width(secondary_bounds), TYPE_SMALL),
            line(secondary_bounds),
            brush_ref(&canvas.brushes.muted),
        );
        let protected = process_entry_is_user_protected(context, entry);
        for button in process_action_buttons(layout.action_mode, *row, entry)
            .into_iter()
            .filter(|_| !protected)
        {
            let bounds = screen_rect(context.viewport, button.bounds, context.scroll_offset);
            let action = Action::Command(button.command);
            let kind = match button.command {
                PageCommand::StopProcess(_) => ButtonKind::Danger,
                _ => ButtonKind::Secondary,
            };
            paint_button_feedback(
                canvas,
                context,
                bounds,
                button.label,
                kind,
                action,
                None,
                true,
            );
        }
        let separator_y = row_bounds.bottom.max(row_bounds.top);
        canvas.line(
            row_bounds.left,
            separator_y,
            row_bounds.right,
            separator_y,
            1.0,
            brush_ref(&canvas.brushes.border),
        );
    }
}

/// Memory composition card geometry in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositionLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measures a composition card for `rows` bar rows.
pub fn composition_layout(width: f32, y: f32, rows: usize) -> CompositionLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4;
    let inner_right = (width - SPACE_4).max(inner_left);
    let title_top = y + SPACE_4;
    let title = rect(inner_left, title_top, inner_right, title_top + 22.0);
    let body_top = title.bottom + SPACE_2;
    let mut row_rects = Vec::with_capacity(rows);
    for index in 0..rows {
        let top = body_top + index as f32 * COMPOSITION_ROW_HEIGHT;
        row_rects.push(rect(
            inner_left,
            top,
            inner_right,
            top + COMPOSITION_ROW_HEIGHT,
        ));
    }
    let message = if rows == 0 {
        Some(rect(
            inner_left,
            body_top,
            inner_right,
            body_top + COMPOSITION_EMPTY_HEIGHT,
        ))
    } else {
        None
    };
    let body_bottom = message
        .map(|bounds| bounds.bottom)
        .or_else(|| row_rects.last().map(|bounds| bounds.bottom))
        .unwrap_or(body_top);
    let card = rect(0.0, y, width, body_bottom + SPACE_4);
    CompositionLayout {
        card,
        title,
        rows: row_rects,
        message,
        height: card.bottom - y,
    }
}

/// Paints the memory composition card with the card entrance stagger.
pub fn draw_composition_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_index: usize,
    layout: &CompositionLayout,
    rows: &[BarRowData],
    unavailable_reason: Option<&str>,
) {
    let _ = draw_staggered_card(
        canvas,
        context,
        card_index,
        layout.card,
        |canvas, context| {
            draw_composition_card_body(canvas, context, layout, rows, unavailable_reason);
            Ok(())
        },
    );
}

fn draw_composition_card_body(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CompositionLayout,
    rows: &[BarRowData],
    unavailable_reason: Option<&str>,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(canvas, Icon::Memory, title_bounds, "Memory composition");
    if rows.is_empty() {
        let message_bounds = layout
            .message
            .map(|bounds| screen_rect(context.viewport, bounds, context.scroll_offset))
            .unwrap_or(title_bounds);
        let message = match unavailable_reason {
            Some(reason) if !reason.trim().is_empty() => format!("Unavailable: {reason}"),
            _ => "No composition readings.".to_string(),
        };
        draw_message(
            canvas,
            inset(message_bounds, SPACE_3, SPACE_2),
            &message,
            unavailable_reason.is_some(),
        );
        return;
    }
    for (row, bounds) in rows.iter().zip(layout.rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        draw_bar_row(canvas, row_bounds, row.label, &row.value, row.fraction);
    }
}

/// Paints a titled bar-row card using shared composition geometry.
pub fn draw_bar_list_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_index: usize,
    layout: &CompositionLayout,
    title: &str,
    rows: &[BarListRow],
    empty_message: &str,
    unavailable: bool,
) {
    let _ = draw_staggered_card(
        canvas,
        context,
        card_index,
        layout.card,
        |canvas, context| {
            draw_bar_list_card_body(
                canvas,
                context,
                layout,
                title,
                rows,
                empty_message,
                unavailable,
            );
            Ok(())
        },
    );
}

fn draw_bar_list_card_body(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CompositionLayout,
    title: &str,
    rows: &[BarListRow],
    empty_message: &str,
    unavailable: bool,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(
        canvas,
        Icon::Sliders,
        title_bounds,
        &charts::fit_text(title, (width(title_bounds) - 26.0).max(0.0), TYPE_SECTION),
    );
    if rows.is_empty() {
        let message_bounds = layout
            .message
            .map(|bounds| screen_rect(context.viewport, bounds, context.scroll_offset))
            .unwrap_or(title_bounds);
        draw_message(
            canvas,
            inset(message_bounds, SPACE_3, SPACE_2),
            empty_message,
            unavailable,
        );
        return;
    }
    for (row, bounds) in rows.iter().zip(layout.rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        draw_bar_row(canvas, row_bounds, &row.label, &row.value, row.fraction);
    }
}

/// Per-core section geometry in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct CoreSectionLayout {
    pub title: D2D_RECT_F,
    pub cards: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measures the per-core section for `count` logical cores.
pub fn core_section_layout(width: f32, y: f32, count: usize) -> CoreSectionLayout {
    let width = width.max(0.0);
    let title = rect(0.0, y, width, y + 24.0);
    let body_top = title.bottom + SPACE_2;
    if count == 0 {
        let message = rect(0.0, body_top, width, body_top + CORE_MESSAGE_HEIGHT);
        return CoreSectionLayout {
            title,
            cards: Vec::new(),
            message: Some(message),
            height: message.bottom - y,
        };
    }
    let grid = grid_layout(
        width,
        body_top,
        count,
        CORE_CARD_HEIGHT,
        CORE_CARD_MIN_WIDTH,
        SPACE_3,
        6,
    );
    CoreSectionLayout {
        title,
        cards: grid.cards,
        message: None,
        height: body_top - y + grid.height,
    }
}

/// Paints the per-core section.
pub fn draw_core_section(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &CoreSectionLayout,
    cores: &[CoreReading],
    unavailable_reason: Option<&str>,
) {
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    if width(title_bounds) > 0.0 {
        draw_card_title(canvas, Icon::Cpu, title_bounds, "Per-core activity");
    }
    if cores.is_empty() {
        let message_bounds = layout
            .message
            .map(|bounds| screen_rect(context.viewport, bounds, context.scroll_offset))
            .unwrap_or(title_bounds);
        if width(message_bounds) > 0.0 && height(message_bounds) > 0.0 {
            canvas.card(message_bounds);
        }
        let message = match unavailable_reason {
            Some(reason) if !reason.trim().is_empty() => format!("Unavailable: {reason}"),
            _ => "No per-core readings.".to_string(),
        };
        draw_message(
            canvas,
            inset(message_bounds, SPACE_4, SPACE_3),
            &message,
            unavailable_reason.is_some(),
        );
        return;
    }
    for (core, bounds) in cores.iter().zip(layout.cards.iter()) {
        let card = screen_rect(context.viewport, *bounds, context.scroll_offset);
        if width(card) <= 0.0 || height(card) <= 0.0 {
            continue;
        }
        canvas.card(card);
        let inner = inset(card, SPACE_3, SPACE_2);
        if width(inner) <= 0.0 || height(inner) <= 0.0 {
            continue;
        }
        let title = rect(inner.left, inner.top, inner.right, inner.top + 16.0);
        canvas.text_small(
            &charts::fit_text(&format!("Core {}", core.index), width(title), TYPE_SMALL),
            title,
            brush_ref(&canvas.brushes.muted),
        );
        let value_bounds = rect(
            inner.left,
            inner.top + 16.0,
            inner.right,
            (inner.top + 42.0).min(inner.bottom),
        );
        canvas.text_heading(
            &core.utilization.value.display_value(),
            value_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        let track_top = (inner.bottom - 8.0).max(value_bounds.bottom);
        let track = rect(inner.left, track_top, inner.right, inner.bottom);
        canvas.fill_round(track, RADIUS_SMALL, brush_ref(&canvas.brushes.track));
        let fraction = if core.utilization.is_available() {
            clamp01((core.utilization.value.value / 100.0) as f32)
        } else {
            0.0
        };
        let fill_right = track.left + width(track) * fraction;
        if fill_right > track.left && width(track) > 0.0 {
            let fill = rect(track.left, track.top, fill_right, track.bottom);
            canvas.fill_round(fill, RADIUS_SMALL, brush_ref(&canvas.brushes.accent));
        }
    }
}

/// Looks up one metric entry across the assembled page metric maps.
pub fn metric_entry<'a>(bundle: &'a TelemetryBundle, metric: MetricId) -> Option<&'a MetricEntry> {
    bundle.pages.iter().find_map(|page| page.metric(metric))
}

/// Builds a deterministic preview series through `norlith_core::preview`.
pub fn preview_series(
    metric: MetricId,
    unit: MetricUnit,
    range: Range,
    seed: u64,
    now_unix: i64,
) -> Series {
    let (min, max) = match unit {
        MetricUnit::Percent => (0.0, 100.0),
        MetricUnit::Bytes => (0.0, 16_000_000_000.0),
        MetricUnit::BytesPerSecond => (0.0, 100_000_000.0),
        MetricUnit::Hertz => (0.0, 4_000_000_000.0),
        MetricUnit::Celsius => (20.0, 90.0),
        MetricUnit::Watts => (0.0, 150.0),
        MetricUnit::Seconds | MetricUnit::Minutes => (0.0, 60.0),
        _ => (0.0, 100.0),
    };
    let points = 48usize;
    let step = match range {
        Range::Live => 5i64,
        Range::Day => 1_800,
        Range::Week => 12_600,
        Range::Month => 54_000,
        Range::Lifetime => 86_400,
    };
    let range_offset = Range::ALL
        .iter()
        .position(|item| *item == range)
        .unwrap_or(0) as u64;
    let start = now_unix.saturating_sub(step.saturating_mul(points as i64 - 1));
    PreviewSpec::new(metric, unit, min, max, points)
        .with_seed(seed.wrapping_add(range_offset + 1))
        .with_start_at(start)
        .with_step_seconds(step)
        .series()
}

/// Builds one chart series from stored history, the live reading, or preview,
/// then tweens its newest live value over the 180 ms refresh window.
///
/// Preview data is only consulted when `Shell::preview_data` is on, and every
/// preview series comes from `norlith_core::preview` with Preview provenance.
pub fn series_for_metric(
    context: &PageContext<'_>,
    metric: MetricId,
    unit: MetricUnit,
    preview_seed: u64,
) -> Series {
    let mut series = series_for_metric_raw(context, metric, unit, preview_seed);
    tween_series_value(context, &mut series);
    series
}

fn tween_series_value(context: &PageContext<'_>, series: &mut Series) {
    let factor = if context.value_tween.is_finite() {
        context.value_tween.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if factor >= 0.999 || context.shell.preview_data() {
        return;
    }
    let previous = context
        .previous_telemetry
        .and_then(|bundle| {
            bundle
                .pages
                .iter()
                .find_map(|page| page.metric(series.metric))
        })
        .and_then(|entry| {
            if entry.value.provenance == Provenance::Live
                && entry.value.value.is_finite()
                && entry.value.unit == series.unit
            {
                Some(entry.value.value)
            } else {
                None
            }
        });
    tween_series_with_previous(series, context.range(), previous, factor);
}

/// Blends the newest live-range point (including history-recorded live points)
/// from the previous telemetry sample; non-live ranges stay authoritative.
fn tween_series_with_previous(
    series: &mut Series,
    range: Range,
    previous: Option<f64>,
    factor: f32,
) -> bool {
    let factor = if factor.is_finite() {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if factor >= 0.999 || range != Range::Live {
        return false;
    }
    let Some(previous) = previous.filter(|value| value.is_finite()) else {
        return false;
    };
    tween_series_point(series, previous, factor);
    true
}

fn tween_series_point(series: &mut Series, previous: f64, factor: f32) {
    let Some(last) = series
        .points
        .iter_mut()
        .rev()
        .find(|point| point.value.is_finite())
    else {
        return;
    };
    last.value = previous + (last.value - previous) * f64::from(factor);
}

fn series_for_metric_raw(
    context: &PageContext<'_>,
    metric: MetricId,
    unit: MetricUnit,
    preview_seed: u64,
) -> Series {
    let range = context.range();
    if context.shell.preview_data() {
        return preview_series(
            metric,
            unit,
            range,
            preview_seed,
            context.telemetry.captured_at,
        );
    }
    if let Some(history) = context.history.series(metric.as_str(), range) {
        if !history.is_empty() {
            let points = history
                .points
                .into_iter()
                .map(|point| SeriesPoint {
                    at: point.at,
                    value: point.value,
                })
                .collect();
            return Series::new(metric, unit, history.provenance, points);
        }
    }
    if range == Range::Live {
        if let Some(entry) = metric_entry(context.telemetry, metric) {
            if entry.is_live() && entry.value.value.is_finite() {
                return Series::new(
                    metric,
                    unit,
                    Provenance::Live,
                    vec![SeriesPoint {
                        at: entry.captured_at,
                        value: entry.value.value,
                    }],
                );
            }
            return Series::new(metric, unit, Provenance::Unavailable, Vec::new());
        }
    }
    Series::new(metric, unit, Provenance::History, Vec::new())
}

/// Formats a row's value, naming an unavailable reading explicitly.
pub fn row_value(entry: &MetricEntry) -> String {
    if entry.is_available() {
        entry.value.display_value()
    } else {
        "Unavailable".to_string()
    }
}

fn tween_factor(context: &PageContext<'_>) -> f32 {
    if context.value_tween.is_finite() {
        context.value_tween.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn tween_entry_value(entry: &MetricEntry, previous: Option<&MetricEntry>, factor: f32) -> f64 {
    if factor >= 0.999
        || entry.value.unit == MetricUnit::Text
        || !entry.is_available()
        || !entry.value.value.is_finite()
    {
        return entry.value.value;
    }
    let Some(previous) = previous else {
        return entry.value.value;
    };
    if !previous.is_available()
        || !previous.value.value.is_finite()
        || previous.value.provenance != entry.value.provenance
        || previous.value.unit != entry.value.unit
    {
        return entry.value.value;
    }
    previous.value.value + (entry.value.value - previous.value.value) * f64::from(factor)
}

/// Blends a metric value between the previous telemetry entry and the current
/// authoritative one; settled or incompatible entries return the latest value.
pub fn tweened_entry_value(
    context: &PageContext<'_>,
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
) -> f64 {
    tween_entry_value(entry, previous, tween_factor(context))
}

/// Formats a tweened metric value, keeping Unavailable explicit.
pub fn tweened_entry_text(
    context: &PageContext<'_>,
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
) -> String {
    if !entry.is_available() {
        return "Unavailable".to_string();
    }
    let mut shown = entry.value.clone();
    shown.value = tweened_entry_value(context, entry, previous);
    shown.display_value()
}

/// Tweened ratio of `part` inside `whole`, or zero when unavailable.
pub fn tweened_ratio_fraction(
    context: &PageContext<'_>,
    part: &MetricEntry,
    whole: &MetricEntry,
    previous_part: Option<&MetricEntry>,
    previous_whole: Option<&MetricEntry>,
) -> f32 {
    if !part.is_available() || !whole.is_available() {
        return 0.0;
    }
    let value = tweened_entry_value(context, part, previous_part);
    let total = tweened_entry_value(context, whole, previous_whole);
    if !value.is_finite() || !total.is_finite() || total <= 0.0 || value <= 0.0 {
        return 0.0;
    }
    clamp01((value / total) as f32)
}

/// Tweened 0..=1 percent fraction for a 0..100 metric.
pub fn tweened_percent_fraction(
    context: &PageContext<'_>,
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
) -> f32 {
    if !entry.is_available() {
        return 0.0;
    }
    clamp01((tweened_entry_value(context, entry, previous) / 100.0) as f32)
}

/// Formats an empty card message, naming the unavailable reason when present.
pub fn unavailable_message(reason: Option<&str>, fallback: &str) -> String {
    match reason {
        Some(reason) if !reason.trim().is_empty() => format!("Unavailable: {reason}"),
        _ => fallback.to_string(),
    }
}

/// Fraction of `part` inside `whole`, or zero when either side is unavailable.
pub fn ratio_fraction(part: &MetricEntry, whole: &MetricEntry) -> f32 {
    if !part.is_available() || !whole.is_available() {
        return 0.0;
    }
    let value = part.value.value;
    let total = whole.value.value;
    if !value.is_finite() || !total.is_finite() || total <= 0.0 || value <= 0.0 {
        return 0.0;
    }
    clamp01((value / total) as f32)
}

/// Paints one page and returns its measured content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, layout: &ShellLayout, context: &PageContext<'_>) -> PageOutput {
    let viewport = context.viewport;
    if width(viewport) <= 0.0 || height(viewport) <= 0.0 {
        return PageOutput {
            content_height: content_height(context),
            hits: Vec::new(),
        };
    }
    if surface(context.page) == PageSurface::Placeholder {
        ui::paint_placeholder_page_scrolled(canvas, layout, context.page, context.scroll_offset);
        return PageOutput {
            content_height: ui::placeholder_content_height(layout),
            hits: Vec::new(),
        };
    }
    unsafe {
        canvas
            .target
            .PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let output = match context.page {
        Page::Overview => overview::draw(canvas, context),
        Page::Cpu => cpu::draw(canvas, context),
        Page::Memory => memory::draw(canvas, context),
        Page::Gpu => gpu::draw(canvas, context),
        Page::Npu => npu::draw(canvas, context),
        Page::Storage => storage::draw(canvas, context),
        Page::Battery => battery::draw(canvas, context),
        Page::Network => network::draw(canvas, context),
        Page::Usage => usage_history::draw(canvas, context),
        Page::Cleanup => cleanup::draw(canvas, context),
        Page::Schedule => schedule::draw(canvas, context),
        Page::Activity => activity::draw(canvas, context),
        Page::Settings => settings::draw(canvas, context),
        Page::About => about::draw(canvas, context),
    };
    unsafe {
        canvas.target.PopAxisAlignedClip();
    }
    output
}

/// Measured content height of one page without painting.
pub fn content_height(context: &PageContext<'_>) -> f32 {
    match context.page {
        Page::Overview => overview::layout(context).content_height,
        Page::Cpu => cpu::layout(context).content_height,
        Page::Memory => memory::layout(context).content_height,
        Page::Gpu => gpu::layout(context).content_height,
        Page::Npu => npu::layout(context).content_height,
        Page::Storage => storage::layout(context).content_height,
        Page::Battery => battery::layout(context).content_height,
        Page::Network => network::layout(context).content_height,
        Page::Usage => usage_history::content_height(context),
        Page::Cleanup => cleanup::layout(context).content_height,
        Page::Schedule => schedule::content_height(context),
        Page::Activity => activity::layout(context).content_height,
        Page::Settings => settings::layout(context).content_height,
        Page::About => about::content_height(context),
    }
}

/// Hit regions of one page without painting.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    match context.page {
        Page::Overview => overview::hit_regions(context),
        Page::Cpu => cpu::hit_regions(context),
        Page::Memory => memory::hit_regions(context),
        Page::Gpu => gpu::hit_regions(context),
        Page::Npu => npu::hit_regions(context),
        Page::Storage => storage::hit_regions(context),
        Page::Battery => battery::hit_regions(context),
        Page::Network => network::hit_regions(context),
        Page::Usage => usage_history::hit_regions(context),
        Page::Cleanup => cleanup::hit_regions(context),
        Page::Schedule => schedule::hit_regions(context),
        Page::Activity => activity::hit_regions(context),
        Page::Settings => settings::hit_regions(context),
        Page::About => about::hit_regions(context),
    }
}

/// Page hit region under a client DIP point, if any.
pub fn hit_region(context: &PageContext<'_>, x: f32, y: f32) -> Option<HitRegion> {
    hit_regions(context)
        .into_iter()
        .find(|region| contains(region.bounds, x, y))
}

/// Page action under a client DIP point, if any.
pub fn hit_test(context: &PageContext<'_>, x: f32, y: f32) -> Option<Action> {
    hit_region(context, x, y).map(|region| region.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct LayoutSettingsStore {
        current: std::sync::Mutex<norlith_core::settings::CleanerSettings>,
    }

    impl norlith_core::settings::SettingsStore for LayoutSettingsStore {
        fn load(&self) -> norlith_core::settings::SettingsLoadResult {
            norlith_core::settings::SettingsLoadResult {
                settings: self.current.lock().unwrap().clone(),
                warning: None,
            }
        }

        fn save(
            &self,
            settings: &norlith_core::settings::CleanerSettings,
        ) -> Result<(), norlith_core::settings::SettingsStoreError> {
            *self.current.lock().unwrap() = settings.clone();
            Ok(())
        }
    }

    struct LayoutSnapshots;

    impl norlith_core::memory::MemorySnapshotProvider for LayoutSnapshots {
        fn get_snapshot(
            &self,
        ) -> Result<
            norlith_core::memory::MemorySnapshot,
            norlith_core::memory::MemorySnapshotUnavailable,
        > {
            Err(norlith_core::memory::MemorySnapshotUnavailable::new(
                1,
                "layout audit fixture",
            ))
        }
    }

    struct LayoutExecutor;

    impl norlith_core::operations::MemoryOperationExecutor for LayoutExecutor {
        fn execute(
            &self,
            operation: norlith_core::operations::MemoryOperation,
        ) -> norlith_core::operations::OperationOutcome {
            norlith_core::operations::OperationOutcome::failure(
                operation,
                1,
                "layout audit fixture",
            )
        }
    }

    fn layout_shell() -> std::sync::Arc<crate::state::Shell> {
        crate::state::Shell::with_capabilities(crate::state::Capabilities {
            settings_path: std::env::temp_dir()
                .join("norlith-layout-audit-missing")
                .join("state.json"),
            store: Box::new(LayoutSettingsStore {
                current: std::sync::Mutex::new(
                    norlith_core::settings::CleanerSettings::default_settings(),
                ),
            }),
            snapshots: std::sync::Arc::new(LayoutSnapshots),
            executor: std::sync::Arc::new(LayoutExecutor),
            auto_start: crate::state::AutoStart::Unavailable("layout audit fixture".to_string()),
            import_preview: None,
            cleanup_refusal: None,
            import_refusal: Some("layout audit fixture".to_string()),
        })
    }

    fn layout_telemetry() -> crate::sampler::telemetry::TelemetryBundle {
        use crate::sampler::telemetry::{
            DriveKind, DriveSample, MachineSnapshot, MemorySnapshot as TelemetryMemorySnapshot,
            StorageSnapshot, TelemetryCollector,
        };
        use norlith_platform::power::PowerSnapshot;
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
                ..Default::default()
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
                cycle_count: None,
                error: None,
            },
            ..Default::default()
        };
        TelemetryCollector::new().update(snapshot, 100)
    }

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    fn process_reading(pid: Option<u32>, name: &str) -> ProcessReading {
        let entry = |id: &'static str, unit: MetricUnit| MetricEntry {
            value: norlith_core::metrics::MetricValue::new(
                MetricId(id),
                1.0,
                unit,
                Provenance::Live,
            ),
            captured_at: 100,
            stale: false,
            error: None,
        };
        let actions = if name.eq_ignore_ascii_case("explorer.exe") {
            ProcessActionMask {
                restart_explorer: true,
                ..Default::default()
            }
        } else {
            ProcessActionMask {
                stop: true,
                restart: true,
                ..Default::default()
            }
        };
        ProcessReading {
            pid,
            name: name.to_string(),
            cpu: entry("cpu.total", MetricUnit::Percent),
            working_set: entry("memory.used", MetricUnit::Bytes),
            gpu: entry("gpu.engine", MetricUnit::Percent),
            identity: None,
            actions,
        }
    }

    #[test]
    fn grid_layout_wraps_cards_without_overlap_and_reports_height() {
        let grid = grid_layout(
            720.0,
            10.0,
            5,
            SUMMARY_CARD_HEIGHT,
            SUMMARY_CARD_MIN_WIDTH,
            SPACE_3,
            6,
        );
        assert_eq!(grid.cards.len(), 5);
        let columns = grid_columns(720.0, 5, SUMMARY_CARD_MIN_WIDTH, SPACE_3, 6);
        assert_eq!(columns, 3);
        let rows = 2;
        let expected_height = rows as f32 * SUMMARY_CARD_HEIGHT + SPACE_3;
        close(grid.height, expected_height);
        for (index, card) in grid.cards.iter().enumerate() {
            assert!(card.left >= 0.0);
            assert!(card.right <= 720.0 + 1e-3);
            assert!(card.bottom <= 10.0 + grid.height + 1e-3);
            for other in grid.cards.iter().skip(index + 1) {
                let overlaps_x = card.left < other.right && other.left < card.right;
                let overlaps_y = card.top < other.bottom && other.top < card.bottom;
                assert!(!(overlaps_x && overlaps_y));
            }
        }
    }

    #[test]
    fn grid_layout_handles_empty_and_narrow_bounds() {
        let empty = grid_layout(500.0, 0.0, 0, 100.0, 120.0, 8.0, 4);
        assert!(empty.cards.is_empty());
        close(empty.height, 0.0);
        let narrow = grid_layout(90.0, 20.0, 3, 50.0, 120.0, 8.0, 4);
        assert_eq!(narrow.cards.len(), 3);
        for card in &narrow.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 90.0 + 1e-3);
        }
        close(narrow.height, 3.0 * 50.0 + 2.0 * 8.0);
    }

    #[test]
    fn petals_are_only_offered_on_composition_pages() {
        assert!(presentations_for_page(Page::Memory).contains(&ChartPresentation::Donut));
        assert!(!presentations_for_page(Page::Cpu).contains(&ChartPresentation::Donut));
        assert!(!presentations_for_page(Page::Overview).contains(&ChartPresentation::Donut));
        let mut state = PageViewState::default();
        state.set_presentation(Page::Cpu, ChartPresentation::Donut);
        assert_ne!(state.presentation(Page::Cpu), ChartPresentation::Donut);
        state.set_presentation(Page::Memory, ChartPresentation::Donut);
        assert_eq!(state.presentation(Page::Memory), ChartPresentation::Donut);
    }

    #[test]
    fn chart_controls_stack_on_narrow_pages_and_hit_every_segment() {
        let wide = chart_controls_layout(800.0, 100.0);
        close(wide.height, CONTROL_HEIGHT);
        assert!(wide.range.right <= wide.presentation.left);
        let compact = chart_controls_layout(320.0, 100.0);
        close(compact.height, CONTROL_HEIGHT * 2.0 + SPACE_2);
        assert!(compact.range.bottom < compact.presentation.top);
        let viewport = rect(20.0, 40.0, 340.0, 600.0);
        let hits = control_hits(Page::Overview, viewport, 0.0, &compact);
        assert_eq!(
            hits.len(),
            Range::ALL.len() + presentations_for_page(Page::Overview).len()
        );
        for range in Range::ALL {
            assert!(hits
                .iter()
                .any(|hit| hit.action == Action::SetRange(Page::Overview, range)));
        }
        for presentation in presentations_for_page(Page::Overview) {
            assert!(hits.iter().any(|hit| {
                hit.action == Action::SetPresentation(Page::Overview, *presentation)
            }));
        }
        for hit in &hits {
            assert!(contains(viewport, hit.bounds.left, hit.bounds.top));
            assert!(hit.bounds.right <= viewport.right + 1e-3);
            assert!(hit.bounds.bottom <= viewport.bottom + 1e-3);
        }
    }

    #[test]
    fn control_hits_clip_scrolled_controls_to_the_viewport() {
        let controls = chart_controls_layout(600.0, 100.0);
        let viewport = rect(0.0, 0.0, 600.0, 150.0);
        let hits = control_hits(Page::Cpu, viewport, 100.0, &controls);
        assert!(!hits.is_empty());
        for hit in &hits {
            assert!(hit.bounds.top >= viewport.top - 1e-3);
            assert!(hit.bounds.bottom <= viewport.bottom + 1e-3);
            assert!(height(hit.bounds) > 0.0);
        }
        let hidden = control_hits(Page::Cpu, viewport, 1000.0, &controls);
        assert!(hidden.is_empty());
    }

    #[test]
    fn focus_order_cycles_ranges_and_supported_presentations() {
        let mut state = PageViewState::default();
        assert_eq!(state.range(Page::Cpu), Range::Live);
        assert_eq!(state.presentation(Page::Cpu), ChartPresentation::Combo);
        let range_focus = range_focus_id(Page::Cpu).expect("range focus");
        let action = focus_action(Page::Cpu, range_focus, &state).expect("range action");
        match action {
            Action::SetRange(page, range) => {
                state.set_range(page, range);
                assert_eq!(state.range(Page::Cpu), Range::Day);
            }
            _ => panic!("expected range action"),
        }
        let presentation_focus = presentation_focus_id(Page::Cpu).expect("presentation focus");
        let action =
            focus_action(Page::Cpu, presentation_focus, &state).expect("presentation action");
        match action {
            Action::SetPresentation(page, presentation) => {
                state.set_presentation(page, presentation);
                assert_eq!(state.presentation(Page::Cpu), ChartPresentation::Line);
            }
            _ => panic!("expected presentation action"),
        }
        state.set_presentation(Page::Cpu, ChartPresentation::Ring);
        assert_ne!(state.presentation(Page::Cpu), ChartPresentation::Ring);
    }

    #[test]
    fn focus_metadata_lists_controls_for_every_rich_page() {
        for page in [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
            Page::Npu,
            Page::Storage,
            Page::Battery,
        ] {
            assert_eq!(focus_order(page).len(), 2);
            assert!(range_focus_id(page).is_some());
            assert!(presentation_focus_id(page).is_some());
            assert_eq!(surface(page), PageSurface::Rich);
        }
        for (page, len) in [
            (Page::Network, 2),
            (Page::Usage, 13),
            (Page::Cleanup, 10),
            (Page::Schedule, 28),
            (Page::Activity, 5),
            (Page::Settings, 82),
            (Page::About, 0),
        ] {
            assert_eq!(focus_order(page).len(), len);
            assert_eq!(surface(page), PageSurface::Rich);
        }
        assert!(!search_entries().is_empty());
        for page in [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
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
        ] {
            assert!(search_entries()
                .iter()
                .any(|entry| entry.action == Action::Navigate(page)));
        }
        assert!(search_entries()
            .iter()
            .any(|entry| entry.action == Action::Command(PageCommand::StartCleanup)));
        assert!(search_entries()
            .iter()
            .any(|entry| entry.action == Action::Command(PageCommand::ToggleQuietMode)));
    }

    #[test]
    fn preview_series_uses_core_preview_and_stays_preview() {
        let series = preview_series(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            Range::Day,
            7,
            1_700_000_000,
        );
        assert_eq!(series.provenance, Provenance::Preview);
        assert_eq!(series.len(), 48);
        assert_eq!(series.metric, MetricId("cpu.total"));
        assert!(series
            .points
            .iter()
            .all(|point| point.value >= 0.0 && point.value <= 100.0));
        let other = preview_series(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            Range::Day,
            7,
            1_700_000_000,
        );
        assert_eq!(series, other);
    }

    #[test]
    fn history_range_series_show_enough_data_and_report_insufficient_short_data() {
        let shell = layout_shell();
        shell.set_preview_data(false);
        let telemetry = layout_telemetry();
        let theme = norlith_core::settings::AppTheme::Light;
        let tokens = crate::ui::tokens::for_theme(theme, true);
        let layout = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&layout);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let base: i64 = 1_800_000_000;

        let mut short_history = crate::history_store::HistoryStore::new_in_memory();
        for step in 0..7 {
            assert!(short_history.record_live(
                (base + step * 1_800) * 1000,
                "cpu.total",
                "percent",
                20.0 + step as f64
            ));
        }
        let mut long_history = crate::history_store::HistoryStore::new_in_memory();
        for day in 0..=45 {
            assert!(long_history.record_live(
                (base + day * 86_400) * 1000,
                "cpu.total",
                "percent",
                20.0 + day as f64
            ));
        }

        let series_for = |history: &crate::history_store::HistoryStore, range: Range| {
            let mut view = PageViewState::default();
            view.set_range(Page::Overview, range);
            let context = PageContext {
                page: Page::Overview,
                shell: &shell,
                telemetry: &telemetry,
                previous_telemetry: None,
                value_tween: 1.0,
                history,
                tokens: &tokens,
                layout: &layout,
                viewport,
                viewport_width: width(viewport),
                viewport_height: height(viewport),
                content_width: page_content_width(viewport),
                scroll_offset: 0.0,
                motion: &motion,
                now_ms: 0,
                hover: None,
                mouse: None,
                pressed_action: None,
                focused: None,
                view: &view,
            };
            series_for_metric(&context, MetricId("cpu.total"), MetricUnit::Percent, 11)
        };
        let state_for = |series: &Series, range: Range| {
            let input = ChartInput {
                title: "CPU",
                unit: MetricUnit::Percent,
                range,
                series: std::slice::from_ref(series),
                labels: &[],
                colors: &[],
                presentation: ChartPresentation::Line,
                baseline: 0.0,
                full_scale: Some(100.0),
                unavailable_reason: None,
                composition: false,
            };
            crate::ui::charts::chart_state(&input)
        };

        let short_day = series_for(&short_history, Range::Day);
        assert_eq!(short_day.provenance, Provenance::History);
        assert_eq!(
            state_for(&short_day, Range::Day),
            norlith_core::chart::ChartState::Ready
        );
        assert!(short_day.len() >= 2);
        let short_week = series_for(&short_history, Range::Week);
        assert_eq!(
            state_for(&short_week, Range::Week),
            norlith_core::chart::ChartState::Ready
        );
        assert!(short_week.len() >= 2);
        let short_month = series_for(&short_history, Range::Month);
        assert!(short_month.len() < 2);
        assert_eq!(
            state_for(&short_month, Range::Month),
            norlith_core::chart::ChartState::Empty
        );
        let short_all = series_for(&short_history, Range::Lifetime);
        assert!(short_all.len() < 2);
        assert_eq!(
            state_for(&short_all, Range::Lifetime),
            norlith_core::chart::ChartState::Empty
        );

        for range in [Range::Day, Range::Week, Range::Month, Range::Lifetime] {
            let series = series_for(&long_history, range);
            assert_eq!(
                state_for(&series, range),
                norlith_core::chart::ChartState::Ready,
                "long history should be ready for {range:?}"
            );
            assert!(series.len() >= 2, "long history points for {range:?}");
        }

        shell.set_preview_data(true);
        for range in Range::ALL {
            let series = series_for(&short_history, range);
            assert_eq!(series.provenance, Provenance::Preview);
            assert_eq!(series.len(), 48);
            assert_eq!(
                state_for(&series, range),
                norlith_core::chart::ChartState::Ready,
                "demo preview should be ready for {range:?}"
            );
        }
        shell.set_preview_data(false);
    }

    #[test]
    fn overview_summary_cards_navigate_to_monitor_pages() {
        let shell = layout_shell();
        shell.set_preview_data(false);
        let telemetry = layout_telemetry();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let layout = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&layout);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let history = crate::history_store::HistoryStore::new_in_memory();
        let view = PageViewState::default();
        let context = PageContext {
            page: Page::Overview,
            shell: &shell,
            telemetry: &telemetry,
            previous_telemetry: None,
            value_tween: 1.0,
            history: &history,
            tokens: &tokens,
            layout: &layout,
            viewport,
            viewport_width: width(viewport),
            viewport_height: height(viewport),
            content_width: page_content_width(viewport),
            scroll_offset: 0.0,
            motion: &motion,
            now_ms: 0,
            hover: None,
            mouse: None,
            pressed_action: None,
            focused: None,
            view: &view,
        };
        let measured = overview::layout(&context);
        let targets = [
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
            Page::Npu,
            Page::Storage,
            Page::Battery,
            Page::Network,
        ];
        for (target, bounds) in targets.into_iter().zip(measured.summary.cards.iter()) {
            let screen = screen_rect(viewport, *bounds, 0.0);
            let x = (screen.left + screen.right) * 0.5;
            let y = (screen.top + screen.bottom) * 0.5;
            assert_eq!(hit_test(&context, x, y), Some(Action::Navigate(target)));
        }
    }

    #[test]
    fn process_and_composition_layouts_keep_rows_inside_cards() {
        let processes = process_table_layout(640.0, 50.0, 3);
        assert_eq!(processes.rows.len(), 3);
        assert!(processes.message.is_none());
        for row in &processes.rows {
            assert!(row.top >= processes.card.top);
            assert!(row.bottom <= processes.card.bottom);
        }
        let empty = process_table_layout(640.0, 50.0, 0);
        let message = empty.message.expect("empty message bounds");
        assert!(message.bottom <= empty.card.bottom);
        close(empty.height, empty.card.bottom - 50.0);

        let composition = composition_layout(640.0, 80.0, 6);
        assert_eq!(composition.rows.len(), 6);
        assert!(composition.rows.last().unwrap().bottom < composition.card.bottom);
        assert!(composition.title.bottom < composition.rows[0].top);
    }

    #[test]
    fn process_action_buttons_cover_unique_rows_only_and_keep_bounds() {
        let wide = process_table_layout_with_actions(640.0, 50.0, 2);
        assert_eq!(wide.action_mode, ProcessActionMode::Inline);
        assert!(wide.rows[0].bottom <= wide.card.bottom);
        let row = wide.rows[0];
        let grouped = process_reading(None, "explorer.exe");
        assert!(process_action_buttons(wide.action_mode, row, &grouped).is_empty());
        let grouped_normal = process_reading(None, "sample.exe");
        assert!(process_action_buttons(wide.action_mode, row, &grouped_normal).is_empty());

        let normal = process_reading(Some(101), "sample.exe");
        let buttons = process_action_buttons(wide.action_mode, row, &normal);
        assert_eq!(buttons.len(), 2);
        assert_eq!(buttons[0].label, "Stop");
        assert_eq!(buttons[0].command, PageCommand::StopProcess(101));
        assert_eq!(buttons[1].label, "Restart");
        assert_eq!(buttons[1].command, PageCommand::RestartProcess(101));
        assert!(buttons[0].bounds.right <= buttons[1].bounds.left);
        let text = process_row_text_bounds(wide.action_mode, row);
        assert!(text.right <= buttons[0].bounds.left + 1e-3);
        for button in &buttons {
            assert!(button.bounds.left >= row.left - 1e-3);
            assert!(button.bounds.right <= row.right + 1e-3);
            assert!(button.bounds.top >= row.top - 1e-3);
            assert!(button.bounds.bottom <= row.bottom + 1e-3);
        }

        let explorer = process_reading(Some(202), "EXPLORER.EXE");
        let explorer_buttons = process_action_buttons(wide.action_mode, row, &explorer);
        assert_eq!(explorer_buttons.len(), 1);
        assert_eq!(explorer_buttons[0].label, "Restart Explorer");
        assert_eq!(explorer_buttons[0].command, PageCommand::RestartExplorer);
        assert!(explorer_buttons[0].bounds.right <= row.right + 1e-3);
    }

    #[test]
    fn narrow_action_rows_stack_actions_inside_the_table() {
        let narrow = process_table_layout_with_actions(220.3125, 50.0, 2);
        assert_eq!(narrow.action_mode, ProcessActionMode::Stacked);
        let display = process_table_layout(220.3125, 50.0, 2);
        assert_eq!(display.action_mode, ProcessActionMode::DisplayOnly);
        assert_eq!(narrow.rows.len(), 2);
        assert_eq!(display.rows.len(), 2);
        assert!(height(narrow.rows[0]) > height(display.rows[0]));
        for row in &narrow.rows {
            assert!(row.bottom <= narrow.card.bottom + 1e-3);
        }
        for entry in [
            process_reading(Some(303), "sample.exe"),
            process_reading(Some(404), "explorer.exe"),
        ] {
            for button in process_action_buttons(narrow.action_mode, narrow.rows[0], &entry) {
                assert!(button.bounds.left >= narrow.rows[0].left - 1e-3);
                assert!(button.bounds.right <= narrow.rows[0].right + 1e-3);
                assert!(button.bounds.top >= narrow.rows[0].top - 1e-3);
                assert!(button.bounds.bottom <= narrow.rows[0].bottom + 1e-3);
            }
        }
        let sample = process_reading(Some(303), "sample.exe");
        assert!(process_action_buttons(display.action_mode, display.rows[0], &sample).is_empty());
    }

    #[test]
    fn overview_process_actions_hit_unique_rows_and_ignore_grouped_rows() {
        let shell = layout_shell();
        let mut telemetry = layout_telemetry();
        telemetry.cpu.top_processes = vec![
            process_reading(Some(101), "sample.exe"),
            process_reading(None, "explorer.exe"),
            process_reading(Some(202), "explorer.exe"),
        ];
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let view = PageViewState::default();
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let layout = crate::ui::shell_layout(1280.0, 900.0, false);
        let viewport = crate::ui::content_viewport(&layout);
        let content_width = page_content_width(viewport);
        let context = PageContext {
            page: Page::Overview,
            shell: &shell,
            telemetry: &telemetry,
            previous_telemetry: None,
            value_tween: 1.0,
            history: &history,
            tokens: &tokens,
            layout: &layout,
            viewport,
            viewport_width: width(viewport),
            viewport_height: height(viewport),
            content_width,
            scroll_offset: 0.0,
            motion: &motion,
            now_ms: 0,
            hover: None,
            mouse: None,
            pressed_action: None,
            focused: None,
            view: &view,
        };
        let hits = overview::hit_regions(&context);
        let commands: Vec<PageCommand> = hits
            .iter()
            .filter_map(|hit| match hit.action {
                Action::Command(command) => Some(command),
                _ => None,
            })
            .collect();
        assert!(commands.contains(&PageCommand::StopProcess(101)));
        assert!(commands.contains(&PageCommand::RestartProcess(101)));
        assert!(commands.contains(&PageCommand::RestartExplorer));
        assert!(!commands.contains(&PageCommand::StopProcess(202)));
        assert!(!commands.contains(&PageCommand::RestartProcess(202)));
        assert_eq!(
            commands
                .iter()
                .filter(|command| matches!(command, PageCommand::RestartExplorer))
                .count(),
            1
        );
        for hit in hits.iter().filter(|hit| {
            matches!(
                hit.action,
                Action::Command(
                    PageCommand::StopProcess(_)
                        | PageCommand::RestartProcess(_)
                        | PageCommand::RestartExplorer
                )
            )
        }) {
            let center_x = (hit.bounds.left + hit.bounds.right) * 0.5;
            let center_y = (hit.bounds.top + hit.bounds.bottom) * 0.5;
            assert_eq!(hit_test(&context, center_x, center_y), Some(hit.action));
        }
    }

    #[test]
    fn live_value_tween_blends_mid_and_settles_to_the_exact_latest_text() {
        let make = |value: f64| MetricEntry {
            value: norlith_core::metrics::MetricValue::new(
                MetricId("cpu.total"),
                value,
                MetricUnit::Percent,
                Provenance::Live,
            ),
            captured_at: 200,
            stale: false,
            error: None,
        };
        let previous = make(40.0);
        let current = make(60.0);
        let mid = tweened_metric_value_text(&current, Some(&previous), 0.5);
        let expected_mid = make(50.0).value.display_value();
        assert_eq!(mid, expected_mid);
        let settled = tweened_metric_value_text(&current, Some(&previous), 1.0);
        assert_eq!(settled, current.value.display_value());
    }

    #[test]
    fn row_meter_tween_blends_midpoint_and_keeps_unavailable_exact() {
        let make =
            |id: &'static str, value: f64, unit: MetricUnit, provenance: Provenance| MetricEntry {
                value: norlith_core::metrics::MetricValue::new(
                    MetricId(id),
                    value,
                    unit,
                    provenance,
                ),
                captured_at: 200,
                stale: false,
                error: None,
            };
        let previous = make("gpu.engine.0", 20.0, MetricUnit::Percent, Provenance::Live);
        let current = make("gpu.engine.0", 60.0, MetricUnit::Percent, Provenance::Live);
        assert!((tween_entry_value(&current, Some(&previous), 0.5) - 40.0).abs() < 1e-9);
        assert_eq!(tween_entry_value(&current, Some(&previous), 1.0), 60.0);
        let missing = make(
            "gpu.engine.0",
            0.0,
            MetricUnit::Percent,
            Provenance::Unavailable,
        );
        assert_eq!(tween_entry_value(&current, Some(&missing), 0.5), 60.0);
        let text_previous = make("label", 10.0, MetricUnit::Text, Provenance::Live);
        let text_current = make("label", 50.0, MetricUnit::Text, Provenance::Live);
        assert_eq!(
            tween_entry_value(&text_current, Some(&text_previous), 0.0),
            50.0
        );
    }

    #[test]
    fn live_series_tween_blends_newest_point_and_settles_exact() {
        let mut series = Series::new(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            Provenance::Live,
            vec![SeriesPoint {
                at: 10,
                value: 60.0,
            }],
        );
        tween_series_point(&mut series, 40.0, 0.5);
        assert!((series.points[0].value - 50.0).abs() < 1e-9);
        series.points[0].value = 60.0;
        tween_series_point(&mut series, 40.0, 1.0);
        assert!((series.points[0].value - 60.0).abs() < 1e-9);

        let mut recorded_live = Series::new(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            Provenance::History,
            vec![SeriesPoint { at: 2, value: 60.0 }],
        );
        assert!(tween_series_with_previous(
            &mut recorded_live,
            Range::Live,
            Some(40.0),
            0.5
        ));
        assert!((recorded_live.points[0].value - 50.0).abs() < 1e-9);
        assert!(!tween_series_with_previous(
            &mut recorded_live,
            Range::Day,
            Some(40.0),
            1.0
        ));
        assert!((recorded_live.points[0].value - 50.0).abs() < 1e-9);
    }

    #[test]
    fn non_live_metric_values_always_show_a_provenance_badge() {
        let make = |provenance: Provenance, stale: bool| {
            let value = if provenance == Provenance::Unavailable {
                norlith_core::metrics::MetricValue::unavailable(
                    MetricId("cpu.total"),
                    MetricUnit::Percent,
                    "no sensor",
                )
            } else {
                norlith_core::metrics::MetricValue::new(
                    MetricId("cpu.total"),
                    42.0,
                    MetricUnit::Percent,
                    provenance,
                )
            };
            MetricEntry {
                value,
                captured_at: 100,
                stale,
                error: None,
            }
        };
        let expected = [
            (Provenance::Live, false, "Live", ChipTone::Success),
            (Provenance::Live, true, "Stale", ChipTone::Warning),
            (Provenance::Preview, false, "Preview", ChipTone::Warning),
            (Provenance::Estimate, false, "Estimate", ChipTone::Accent),
            (Provenance::History, false, "History", ChipTone::Neutral),
            (
                Provenance::Unavailable,
                false,
                "Unavailable",
                ChipTone::Danger,
            ),
        ];
        for (provenance, stale, label, tone) in expected {
            assert_eq!(metric_badge(&make(provenance, stale)), (label, tone));
            if provenance != Provenance::Live || stale {
                assert!(!label.is_empty() && label != "Live");
            }
        }
    }

    #[test]
    fn page_hit_regions_stay_inside_the_viewport_and_cover_visible_controls() {
        let shell = layout_shell();
        let telemetry = layout_telemetry();
        let mut history = crate::history_store::HistoryStore::new_in_memory();
        assert!(history.record_live(1_000, "cpu.total", "percent", 12.5));
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let view = PageViewState::default();
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        for (window_width, window_height) in [(760.0, 620.0), (1280.0, 900.0)] {
            let layout = crate::ui::shell_layout(window_width, window_height, false);
            let viewport = crate::ui::content_viewport(&layout);
            let content_width = page_content_width(viewport);
            for page in Page::ALL {
                let context_for = |scroll_offset: f32| PageContext {
                    page,
                    shell: &shell,
                    telemetry: &telemetry,
                    previous_telemetry: None,
                    value_tween: 1.0,
                    history: &history,
                    tokens: &tokens,
                    layout: &layout,
                    viewport,
                    viewport_width: width(viewport),
                    viewport_height: height(viewport),
                    content_width,
                    scroll_offset,
                    motion: &motion,
                    now_ms: 0,
                    hover: None,
                    mouse: None,
                    pressed_action: None,
                    focused: None,
                    view: &view,
                };
                let measured = content_height(&context_for(0.0));
                assert!(
                    measured.is_finite() && measured > 0.0,
                    "{page:?} reports an invalid content height {measured}"
                );
                let max_scroll = (measured - height(viewport)).max(0.0);
                let focus_order = focus_order(page);
                let mut seen_focus = Vec::new();
                for offset in [0.0, max_scroll * 0.5, max_scroll] {
                    let context = context_for(offset);
                    let hits = hit_regions(&context);
                    for (index, hit) in hits.iter().enumerate() {
                        let b = hit.bounds;
                        assert!(
                            b.left.is_finite()
                                && b.top.is_finite()
                                && b.right.is_finite()
                                && b.bottom.is_finite(),
                            "{page:?} hit {:?} at offset {offset} has non-finite bounds",
                            hit.action
                        );
                        assert!(
                            b.right - b.left > 0.5 && b.bottom - b.top > 0.5,
                            "{page:?} hit {:?} at offset {offset} has no usable area: {b:?}",
                            hit.action
                        );
                        assert!(
                            b.left >= viewport.left - 0.01
                                && b.top >= viewport.top - 0.01
                                && b.right <= viewport.right + 0.01
                                && b.bottom <= viewport.bottom + 0.01,
                            "{page:?} hit {:?} at {offset} leaves viewport {viewport:?}: {b:?}",
                            hit.action
                        );
                        assert!(
                            b.left >= viewport.left - 0.01
                                && b.right <= viewport.left + content_width + 0.01,
                            "{page:?} hit {:?} at {offset} leaves content: {b:?}",
                            hit.action
                        );
                        if let Some(focus) = hit.focus {
                            assert!(
                                focus_order.contains(&focus),
                                "{page:?} hit {:?} names focus {focus:?} outside its focus order",
                                hit.action
                            );
                            if !seen_focus.contains(&focus) {
                                seen_focus.push(focus);
                            }
                        }
                        for other in &hits[index + 1..] {
                            let overlap_right = b.right.min(other.bounds.right);
                            let overlap_left = b.left.max(other.bounds.left);
                            let overlap_bottom = b.bottom.min(other.bounds.bottom);
                            let overlap_top = b.top.max(other.bounds.top);
                            let overlap_x = overlap_right - overlap_left;
                            let overlap_y = overlap_bottom - overlap_top;
                            assert!(
                                !(overlap_x > 0.5 && overlap_y > 0.5),
                                "{page:?} hits {:?} and {:?} overlap at offset {offset}",
                                hit.action,
                                other.action
                            );
                        }
                        let center_x = (b.left + b.right) * 0.5;
                        let center_y = (b.top + b.bottom) * 0.5;
                        assert_eq!(
                            hit_test(&context, center_x, center_y),
                            Some(hit.action),
                            "{page:?} center of hit {:?} resolves to another action",
                            hit.action
                        );
                    }
                }
                if !matches!(page, Page::About | Page::Usage) {
                    assert!(
                        !seen_focus.is_empty(),
                        "{page:?} exposes no visible focusable hit regions across its scroll range"
                    );
                }
                let beyond = context_for(measured + height(viewport));
                assert!(
                    hit_regions(&beyond).is_empty(),
                    "{page:?} still exposes hit regions past its content height"
                );
            }
        }
    }
}
