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
pub mod data_chart;
pub mod discrete_gpu;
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

use norlith_core::history::{
    ChartBucketPlan, ChartRangeSpec, HistoryBucket, HistoryResolution, HistoryWindow,
    HOURLY_RETENTION_SECONDS, MINUTE_RETENTION_SECONDS, RAW_RETENTION_SECONDS,
};
use norlith_core::metrics::{MetricId, MetricUnit, Provenance, Range, Series, SeriesPoint};
use norlith_core::motion::Easing;
use norlith_core::preview::PreviewSpec;
use norlith_core::rail::{RailMetric, RailVisualStyle};
use norlith_core::settings::{
    clamp_chart_height_dip, clamp_chart_live_window_seconds, ChartComboStyleSetting,
    ChartFillDirection, ChartSelectionSetting, ChartWindowSetting, CleanerSettings,
    ComboLayerStyle, RetentionMode, CHART_HEIGHT_DEFAULT_DIP, CHART_HEIGHT_MAX_DIP,
    CHART_HEIGHT_MIN_DIP, CHART_HEIGHT_STEP_DIP, CHART_LIVE_WINDOW_DEFAULT_SECONDS,
    CHART_LIVE_WINDOW_MAX_SECONDS, CHART_LIVE_WINDOW_MIN_SECONDS, CHART_PAGE_COUNT,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::alerts::{AlertSeverity, AlertStatus};
use crate::history_store::HistoryStore;
use crate::sampler::telemetry::{
    ids, CoreReading, MetricEntry, ProcessActionMask, ProcessReading, TelemetryBundle,
};
use crate::state::{Page, PageCommand, ProcessSort, ProcessSortKey, Shell};
use crate::ui::charts::{
    self, ChartBucketMeta, ChartInput, ChartMotion, ChartPresentation, ChartWindow,
    ComboSeriesStyle, SeriesColor,
};
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::motion::{self, MotionState};
use crate::ui::tokens::{
    Tokens, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3,
    SPACE_4, SPACE_6, TYPE_HEADING, TYPE_SECTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, clamp01, clamp_scroll_offset, contains, dropdown_hit, dropdown_layout, height,
    inset, rect, scrollbar_geometry, scrollbar_offset_at, width, ButtonKind, ButtonVisual, Canvas,
    ChipTone, DropdownLayout, ScrollbarGeometry, TextAlign, DROPDOWN_OPTION_HEIGHT,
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
/// Minimum, default and maximum height of a timeline chart card, in DIPs.
pub const CHART_CARD_MIN_HEIGHT: f32 = CHART_HEIGHT_MIN_DIP as f32;
pub const CHART_CARD_DEFAULT_HEIGHT: f32 = CHART_HEIGHT_DEFAULT_DIP as f32;
pub const CHART_CARD_MAX_HEIGHT: f32 = CHART_HEIGHT_MAX_DIP as f32;
/// Timeline chart resize strip measurements.
pub const CHART_RESIZE_BAR_HEIGHT: f32 = 26.0;
pub const CHART_RESIZE_GAP: f32 = SPACE_1;
pub const CHART_RESIZE_BUTTON_SIZE: f32 = 24.0;
pub const CHART_RESIZE_HANDLE_MIN_WIDTH: f32 = 48.0;
pub const CHART_RESIZE_HANDLE_MAX_WIDTH: f32 = 140.0;
pub const CHART_RESIZE_CONTROL_GAP: f32 = SPACE_2;

/// Clamps a requested timeline chart height to the supported range.
pub fn clamped_chart_height(height: f32) -> f32 {
    if height.is_finite() {
        height.clamp(CHART_CARD_MIN_HEIGHT, CHART_CARD_MAX_HEIGHT)
    } else {
        CHART_CARD_DEFAULT_HEIGHT
    }
}

/// Height after dragging a chart resize handle by `delta_y` client DIPs.
pub fn chart_height_for_drag(start_height_dip: u32, delta_y: f32) -> u32 {
    let start = clamp_chart_height_dip(start_height_dip);
    let delta = if delta_y.is_finite() { delta_y } else { 0.0 };
    let raw = start as f32 + delta;
    if !raw.is_finite() {
        return start;
    }
    clamp_chart_height_dip(raw.round().clamp(0.0, f32::MAX) as u32)
}

/// Process table measurements.
pub const PROCESS_ROW_HEIGHT: f32 = 34.0;
pub const PROCESS_EMPTY_HEIGHT: f32 = 44.0;
/// Compact square process action icon button size in DIPs.
pub const PROCESS_ACTION_BUTTON_SIZE: f32 = 26.0;
/// Gap between process action icon buttons in DIPs.
pub const PROCESS_ACTION_BUTTON_GAP: f32 = 4.0;
/// Every process row shows Protect, Start, Stop, Restart and Restart Explorer.
pub const PROCESS_ACTION_COUNT: usize = 5;
/// Trailing action column reserved in inline process tables.
pub const PROCESS_ACTION_COLUMN_WIDTH: f32 = PROCESS_ACTION_BUTTON_SIZE
    * PROCESS_ACTION_COUNT as f32
    + PROCESS_ACTION_BUTTON_GAP * (PROCESS_ACTION_COUNT as f32 - 1.0);
/// Row height used when process actions stack below the row text.
pub const PROCESS_ACTION_STACKED_ROW_HEIGHT: f32 = 62.0;
/// Inner table width below which process actions stack.
pub const PROCESS_ACTION_INLINE_MIN_WIDTH: f32 = 470.0;
/// Height of the inline process table search field.
pub const PROCESS_SEARCH_HEIGHT: f32 = 26.0;
/// Inner table width at or above which the search field sits beside the title.
pub const PROCESS_SEARCH_INLINE_MIN_WIDTH: f32 = 360.0;
/// Bounds for the process search field width.
pub const PROCESS_SEARCH_FIELD_MIN_WIDTH: f32 = 110.0;
pub const PROCESS_SEARCH_FIELD_MAX_WIDTH: f32 = 200.0;
/// Width of the compact Clear action beside the process search field.
pub const PROCESS_SEARCH_CLEAR_WIDTH: f32 = 60.0;
/// Width kept free for the card title beside the inline search field.
pub const PROCESS_SEARCH_TITLE_MIN_WIDTH: f32 = 110.0;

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

/// Absolute time viewport of one dashboard timeline chart.
///
/// `Following` keeps the selected range's rolling window ending at the newest
/// reading. `Inspecting` freezes an absolute Unix-second window until the user
/// resumes, resets, changes range or clears history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartViewport {
    Following,
    Inspecting { start: i64, end: i64 },
}

impl ChartViewport {
    pub fn is_inspecting(self) -> bool {
        matches!(self, ChartViewport::Inspecting { .. })
    }
}

/// Which chart selector field currently owns the transient option list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartMenuKind {
    Range,
    Presentation,
}

/// Transient state of one open chart selector option list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartMenuState {
    pub page: Page,
    pub kind: ChartMenuKind,
    pub highlighted: usize,
    pub scroll_start: usize,
}

/// What a pointer click did while a chart option list was open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartMenuClick {
    Option(usize),
    Field,
    Dismiss,
}

/// One editable row of the Customize Combo popup draft.
#[derive(Clone, Debug, PartialEq)]
pub struct ComboDraftRow {
    pub metric: String,
    pub label: String,
    pub color: SeriesColor,
    pub overlay: bool,
    pub style: Option<ComboLayerStyle>,
}

/// Draft edits held by the Customize Combo popup until Apply or Cancel.
#[derive(Clone, Debug, PartialEq)]
pub struct ComboCustomizeDraft {
    pub page: Page,
    pub rows: Vec<ComboDraftRow>,
    pub previous_presentation: ChartPresentation,
    pub active_row: Option<usize>,
    pub layer_highlight: usize,
    pub scroll_offset: f32,
}

/// Pointer hover target inside the Customize Combo popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComboPopupHover {
    Row(usize),
    StyleOption(usize),
    Reset,
    Cancel,
    Apply,
}

/// One series' stable metadata for the Combo customizer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComboSeriesSpec {
    pub metric: MetricId,
    pub label: &'static str,
    pub color: SeriesColor,
}

const OVERVIEW_COMBO_SERIES: [ComboSeriesSpec; 4] = [
    ComboSeriesSpec {
        metric: ids::CPU_TOTAL,
        label: "CPU",
        color: SeriesColor::Blue,
    },
    ComboSeriesSpec {
        metric: ids::DISK_ACTIVITY,
        label: "Disk",
        color: SeriesColor::Teal,
    },
    ComboSeriesSpec {
        metric: ids::NETWORK_RECEIVE_RATE,
        label: "Download",
        color: SeriesColor::Blue,
    },
    ComboSeriesSpec {
        metric: ids::NETWORK_SEND_RATE,
        label: "Upload",
        color: SeriesColor::Teal,
    },
];
const CPU_COMBO_SERIES: [ComboSeriesSpec; 3] = [
    ComboSeriesSpec {
        metric: ids::CPU_TOTAL,
        label: "Total",
        color: SeriesColor::Blue,
    },
    ComboSeriesSpec {
        metric: ids::CPU_KERNEL,
        label: "Kernel",
        color: SeriesColor::Mauve,
    },
    ComboSeriesSpec {
        metric: ids::CPU_USER,
        label: "User",
        color: SeriesColor::Teal,
    },
];
const MEMORY_COMBO_SERIES: [ComboSeriesSpec; 2] = [
    ComboSeriesSpec {
        metric: ids::MEMORY_USED,
        label: "Used",
        color: SeriesColor::Blue,
    },
    ComboSeriesSpec {
        metric: ids::MEMORY_AVAILABLE,
        label: "Available",
        color: SeriesColor::Teal,
    },
];
const GPU_COMBO_SERIES: [ComboSeriesSpec; 2] = [
    ComboSeriesSpec {
        metric: ids::GPU_ENGINE_MAX,
        label: "Max engine",
        color: SeriesColor::Mauve,
    },
    ComboSeriesSpec {
        metric: ids::GPU_VRAM_SHARE,
        label: "VRAM share",
        color: SeriesColor::Blue,
    },
];
const NPU_COMBO_SERIES: [ComboSeriesSpec; 1] = [ComboSeriesSpec {
    metric: ids::NPU_UTILIZATION,
    label: "NPU utilization",
    color: SeriesColor::Teal,
}];
const STORAGE_COMBO_SERIES: [ComboSeriesSpec; 1] = [ComboSeriesSpec {
    metric: ids::DISK_ACTIVITY,
    label: "Disk",
    color: SeriesColor::Teal,
}];
const BATTERY_COMBO_SERIES: [ComboSeriesSpec; 1] = [ComboSeriesSpec {
    metric: ids::BATTERY_PERCENT,
    label: "Charge",
    color: SeriesColor::Mint,
}];
const NETWORK_COMBO_SERIES: [ComboSeriesSpec; 2] = [
    ComboSeriesSpec {
        metric: ids::NETWORK_RECEIVE_RATE,
        label: "Receive",
        color: SeriesColor::Blue,
    },
    ComboSeriesSpec {
        metric: ids::NETWORK_SEND_RATE,
        label: "Send",
        color: SeriesColor::Teal,
    },
];

/// Stable series metadata for one timeline page's Combo presentation.
pub fn combo_series_for_page(page: Page) -> &'static [ComboSeriesSpec] {
    match page {
        Page::Overview => &OVERVIEW_COMBO_SERIES,
        Page::Cpu => &CPU_COMBO_SERIES,
        Page::Memory => &MEMORY_COMBO_SERIES,
        Page::Gpu => &GPU_COMBO_SERIES,
        Page::Npu => &NPU_COMBO_SERIES,
        Page::Storage => &STORAGE_COMBO_SERIES,
        Page::Battery => &BATTERY_COMBO_SERIES,
        Page::Network => &NETWORK_COMBO_SERIES,
        _ => &[],
    }
}

/// Default Combo layer styles for one page, in series order.
pub fn default_combo_styles_for_page(page: Page) -> Vec<ChartComboStyleSetting> {
    let specs = combo_series_for_page(page);
    specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            // Overview carries two plots in one page style list: each plot
            // leads with bars and overlays the second series as a line.
            let style = if page == Page::Overview {
                ComboSeriesStyle {
                    style: if index % 2 == 0 {
                        ComboLayerStyle::Bars
                    } else {
                        ComboLayerStyle::Line
                    },
                    overlay: None,
                }
            } else {
                ComboSeriesStyle::default_for(index, specs.len())
            };
            ChartComboStyleSetting {
                metric: spec.metric.as_str().to_string(),
                style: style.style,
                overlay: style.overlay,
            }
        })
        .collect()
}

fn resolve_combo_styles(
    page: Page,
    styles: &[ChartComboStyleSetting],
) -> Vec<ChartComboStyleSetting> {
    let specs = combo_series_for_page(page);
    let single = specs.len() == 1;
    let mut resolved = default_combo_styles_for_page(page);
    for (index, spec) in specs.iter().enumerate() {
        let Some(saved) = styles
            .iter()
            .find(|item| item.metric.eq_ignore_ascii_case(spec.metric.as_str()))
        else {
            continue;
        };
        if single && saved.overlay == Some(saved.style) {
            continue;
        }
        let overlay = if single { saved.overlay } else { None };
        resolved[index] = ChartComboStyleSetting {
            metric: spec.metric.as_str().to_string(),
            style: saved.style,
            overlay,
        };
    }
    resolved
}

/// Formatted remembered Live duration for the range selector label.
pub fn live_window_label(seconds: u32) -> String {
    let seconds = clamp_chart_live_window_seconds(seconds);
    if seconds % 3600 == 0 {
        let hours = seconds / 3600;
        if hours == 1 {
            "1 hour".to_string()
        } else {
            format!("{hours} hours")
        }
    } else if seconds % 60 == 0 {
        let minutes = seconds / 60;
        if minutes == 1 {
            "1 min".to_string()
        } else {
            format!("{minutes} min")
        }
    } else {
        format!("{seconds} s")
    }
}

/// Selector label for one range, including the saved Live duration.
/// Ranges offered by the range menu. Live is chosen with its own button, not
/// as a dropdown option.
pub const CHART_RANGE_CHOICES: [Range; 4] =
    [Range::Day, Range::Week, Range::Month, Range::Lifetime];

pub fn range_selector_label(range: Range, live_seconds: u32) -> String {
    match range {
        Range::Live => format!("Live · {}", live_window_label(live_seconds)),
        Range::Day => "1D · 24 hours".to_string(),
        Range::Week => "1W · 7 days".to_string(),
        Range::Month => "1M · Month".to_string(),
        Range::Lifetime => "All · 365 days".to_string(),
    }
}

/// Label shown in the presentation selector; Combo advertises its editor.
pub fn presentation_selector_label(presentation: ChartPresentation) -> &'static str {
    if presentation == ChartPresentation::Combo {
        "Combo · Edit"
    } else {
        presentation.label()
    }
}

/// Toggles or opens the chart option list state.
pub fn open_chart_menu_state(
    current: Option<ChartMenuState>,
    page: Page,
    kind: ChartMenuKind,
    highlighted: usize,
) -> Option<ChartMenuState> {
    if current.is_some_and(|menu| menu.page == page && menu.kind == kind) {
        None
    } else {
        Some(ChartMenuState {
            page,
            kind,
            highlighted,
            scroll_start: 0,
        })
    }
}

/// Option count of one chart menu.
pub fn chart_menu_len(page: Page, kind: ChartMenuKind) -> usize {
    match kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES.len(),
        ChartMenuKind::Presentation => presentations_for_page(page).len(),
    }
}

/// Initial highlighted option index for a newly opened menu.
pub fn chart_menu_selected_index(view: &PageViewState, page: Page, kind: ChartMenuKind) -> usize {
    match kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES
            .iter()
            .position(|range| *range == view.range(page))
            .unwrap_or(0),
        ChartMenuKind::Presentation => presentations_for_page(page)
            .iter()
            .position(|presentation| *presentation == view.presentation(page))
            .unwrap_or(0),
    }
}

/// Moves a chart menu highlight with wrap-around.
pub fn move_chart_menu_highlight(mut menu: ChartMenuState, delta: i32) -> ChartMenuState {
    let len = chart_menu_len(menu.page, menu.kind);
    if len > 0 {
        let index = menu.highlighted.min(len - 1) as i32;
        menu.highlighted = (index + delta).rem_euclid(len as i32) as usize;
    }
    menu
}

/// Clamps a chart menu highlight into its option list.
pub fn set_chart_menu_highlight(mut menu: ChartMenuState, index: usize) -> ChartMenuState {
    let len = chart_menu_len(menu.page, menu.kind);
    if len > 0 {
        menu.highlighted = index.min(len - 1);
    }
    menu
}

/// Pointer click routing while one chart option list is open.
pub fn chart_menu_click(option: Option<usize>, field: bool) -> ChartMenuClick {
    if let Some(index) = option {
        ChartMenuClick::Option(index)
    } else if field {
        ChartMenuClick::Field
    } else {
        ChartMenuClick::Dismiss
    }
}

/// Focus ids of the Customize Combo popup's footer buttons.
pub const COMBO_RESET_FOCUS: FocusId = FocusId::new("page-combo-reset");
pub const COMBO_CANCEL_FOCUS: FocusId = FocusId::new("page-combo-cancel");
pub const COMBO_APPLY_FOCUS: FocusId = FocusId::new("page-combo-apply");
const COMBO_ROW_FOCUS: [FocusId; 6] = [
    FocusId::new("page-combo-row-0"),
    FocusId::new("page-combo-row-1"),
    FocusId::new("page-combo-row-2"),
    FocusId::new("page-combo-row-3"),
    FocusId::new("page-combo-row-4"),
    FocusId::new("page-combo-row-5"),
];

pub fn combo_row_focus_id(index: usize) -> Option<FocusId> {
    COMBO_ROW_FOCUS.get(index).copied()
}

pub fn combo_row_index_for_focus(id: &str) -> Option<usize> {
    COMBO_ROW_FOCUS
        .iter()
        .position(|focus| focus.as_str() == id)
}

pub fn combo_popup_focus_order(row_count: usize) -> Vec<FocusId> {
    let mut order: Vec<FocusId> = (0..row_count.min(COMBO_ROW_FOCUS.len()))
        .map(|index| COMBO_ROW_FOCUS[index])
        .collect();
    order.push(COMBO_RESET_FOCUS);
    order.push(COMBO_CANCEL_FOCUS);
    order.push(COMBO_APPLY_FOCUS);
    order
}

pub fn combo_style_option_id(row: usize, option: usize) -> String {
    format!("page-combo-row-{row}-style-{option}")
}

pub fn parse_combo_style_option_id(id: &str) -> Option<(usize, usize)> {
    let rest = id.strip_prefix("page-combo-row-")?;
    let (row, option) = rest.split_once("-style-")?;
    Some((row.parse().ok()?, option.parse().ok()?))
}

pub fn combo_style_choice_label(choice: Option<ComboLayerStyle>) -> &'static str {
    match choice {
        Some(style) => style.label(),
        None => "None",
    }
}

pub fn page_route_slug(page: Page) -> &'static str {
    match page {
        Page::Overview => "overview",
        Page::Cpu => "cpu",
        Page::Memory => "memory",
        Page::Gpu => "gpu",
        Page::DiscreteGpu => "discrete-gpu",
        Page::Npu => "npu",
        Page::Storage => "storage",
        Page::Battery => "battery",
        Page::Network => "network",
        Page::Usage => "usage",
        Page::Cleanup => "cleanup",
        Page::Schedule => "schedule",
        Page::Activity => "activity",
        Page::Settings => "settings",
        Page::About => "about",
    }
}

fn range_option_key(range: Range) -> &'static str {
    match range {
        Range::Live => "live",
        Range::Day => "day",
        Range::Week => "week",
        Range::Month => "month",
        Range::Lifetime => "lifetime",
    }
}

fn presentation_option_key(presentation: ChartPresentation) -> &'static str {
    match presentation {
        ChartPresentation::Combo => "combo",
        ChartPresentation::Line => "line",
        ChartPresentation::Area => "area",
        ChartPresentation::Bars => "bars",
        ChartPresentation::Dotted => "dotted",
        ChartPresentation::Sparkline => "spark",
        ChartPresentation::Donut => "petals",
        ChartPresentation::GroupedBars => "grouped",
        ChartPresentation::StackedBars => "stacked",
        ChartPresentation::Ring => "ring",
    }
}

pub fn range_option_id(page: Page, range: Range) -> String {
    format!(
        "page-{}-range-{}",
        page_route_slug(page),
        range_option_key(range)
    )
}

pub fn presentation_option_id(page: Page, presentation: ChartPresentation) -> String {
    format!(
        "page-{}-presentation-{}",
        page_route_slug(page),
        presentation_option_key(presentation)
    )
}

pub fn chart_menu_option_index_for_id(page: Page, kind: ChartMenuKind, id: &str) -> Option<usize> {
    match kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES
            .iter()
            .position(|range| range_option_id(page, *range) == id),
        ChartMenuKind::Presentation => presentations_for_page(page)
            .iter()
            .position(|presentation| presentation_option_id(page, *presentation) == id),
    }
}

pub fn chart_menu_action_for_id(page: Page, kind: ChartMenuKind, id: &str) -> Option<Action> {
    match kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES
            .iter()
            .copied()
            .find(|range| range_option_id(page, *range) == id)
            .map(|range| Action::SetRange(page, range)),
        ChartMenuKind::Presentation => presentations_for_page(page)
            .iter()
            .copied()
            .find(|presentation| presentation_option_id(page, *presentation) == id)
            .map(|presentation| Action::SetPresentation(page, presentation)),
    }
}

/// Session state for page controls, owned by the host but pure enough for tests.
#[derive(Clone, Debug, PartialEq)]
pub struct PageViewState {
    selections: [ChartSelection; Page::COUNT],
    /// Legacy fractional chart zoom windows, kept so saved `chartZooms` load
    /// and save without breaking. Timeline charts use the absolute `viewport`.
    zoom: [Option<ChartWindow>; Page::COUNT],
    /// Per-page absolute time viewport; `Following` uses the rolling range window.
    viewport: [ChartViewport; Page::COUNT],
    /// Source resolution frozen when an inspection window starts, so timestamps
    /// do not drift as raw retention expires while telemetry advances.
    inspection_resolution: [Option<HistoryResolution>; Page::COUNT],
    /// Per-page remembered Live window length in seconds.
    live_window_seconds: [u32; Page::COUNT],
    /// Per-page Combo layer styles in series order, keyed by metric id.
    combo_styles: [Vec<ChartComboStyleSetting>; Page::COUNT],
    /// Saved height of the main timeline chart card, in DIPs.
    chart_height_dip: u32,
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
    matches!(page, Page::Memory | Page::Cpu)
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
            zoom: [None; Page::COUNT],
            viewport: [ChartViewport::Following; Page::COUNT],
            inspection_resolution: [None; Page::COUNT],
            live_window_seconds: [CHART_LIVE_WINDOW_DEFAULT_SECONDS; Page::COUNT],
            combo_styles: std::array::from_fn(|index| {
                default_combo_styles_for_page(Page::from_u8(index as u8))
            }),
            chart_height_dip: CHART_HEIGHT_DEFAULT_DIP,
        }
    }
}

impl PageViewState {
    /// Builds the saved per-page chart range, presentation and zoom windows.
    pub fn from_settings(settings: &CleanerSettings) -> Self {
        let mut state = Self::default();
        state.chart_height_dip = clamp_chart_height_dip(settings.chart_height_dip);
        for page in Page::ALL {
            let index = page.index();
            if let Some(seconds) = settings.chart_live_window_seconds.get(index) {
                state.set_live_window_seconds(page, *seconds);
            }
            if let Some(styles) = settings.chart_combo_styles.get(index) {
                state.set_combo_styles(page, styles);
            }
            if let Some(setting) = settings.chart_selections.get(index) {
                state.set_range(page, setting.range);
                if let Some(presentation) = setting
                    .presentation
                    .as_deref()
                    .and_then(ChartPresentation::from_label)
                {
                    let presentation = match presentation {
                        ChartPresentation::GroupedBars | ChartPresentation::StackedBars => {
                            ChartPresentation::Bars
                        }
                        other => other,
                    };
                    state.set_presentation(page, presentation);
                }
            }
            if let Some(window) = settings
                .chart_zooms
                .get(index)
                .and_then(|window| *window)
                .and_then(ChartWindowSetting::normalized)
            {
                state.set_zoom(
                    page,
                    ChartWindow {
                        start: window.start,
                        end: window.end,
                    },
                );
            }
        }
        state
    }

    /// Per-page chart selections ready to store, in page order. A page's
    /// presentation is `None` while it still uses that page's default.
    pub fn chart_selections(&self) -> [ChartSelectionSetting; CHART_PAGE_COUNT] {
        std::array::from_fn(|index| {
            let page = Page::from_u8(index as u8);
            let selection = self.selection(page);
            let default = PageViewState::default_selection(page);
            ChartSelectionSetting {
                range: selection.range,
                presentation: (selection.presentation != default.presentation)
                    .then(|| selection.presentation.label().to_string()),
            }
        })
    }

    /// Per-page zoom windows ready to store, in page order.
    pub fn chart_zooms(&self) -> [Option<ChartWindowSetting>; CHART_PAGE_COUNT] {
        std::array::from_fn(|index| {
            self.zoom
                .get(index)
                .and_then(|window| *window)
                .and_then(|window| {
                    let window = window.normalized();
                    ChartWindowSetting {
                        start: window.start,
                        end: window.end,
                    }
                    .normalized()
                })
        })
    }

    /// Per-page remembered Live window lengths ready to store, in page order.
    pub fn chart_live_windows(&self) -> [u32; CHART_PAGE_COUNT] {
        std::array::from_fn(|index| {
            self.live_window_seconds
                .get(index)
                .copied()
                .map(clamp_chart_live_window_seconds)
                .unwrap_or(CHART_LIVE_WINDOW_DEFAULT_SECONDS)
        })
    }

    /// Per-page Combo layer styles ready to store, in page order.
    pub fn chart_combo_styles(&self) -> [Vec<ChartComboStyleSetting>; CHART_PAGE_COUNT] {
        std::array::from_fn(|index| {
            let page = Page::from_u8(index as u8);
            self.combo_styles
                .get(index)
                .map(|styles| resolve_combo_styles(page, styles))
                .unwrap_or_else(|| default_combo_styles_for_page(page))
        })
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

    /// Saved timeline chart height after clamping, in DIPs.
    pub fn chart_height(&self) -> f32 {
        clamp_chart_height_dip(self.chart_height_dip) as f32
    }

    /// Saved timeline chart height after clamping, in integer DIPs.
    pub fn chart_height_dip(&self) -> u32 {
        clamp_chart_height_dip(self.chart_height_dip)
    }

    /// Sets the timeline chart height after clamping; returns whether it changed.
    pub fn set_chart_height_dip(&mut self, dip: u32) -> bool {
        let dip = clamp_chart_height_dip(dip);
        if self.chart_height_dip == dip {
            return false;
        }
        self.chart_height_dip = dip;
        true
    }

    /// Steps the chart height by a signed DIP delta, clamped to its range.
    pub fn adjust_chart_height(&mut self, delta_dip: i32) -> bool {
        let current = i64::from(self.chart_height_dip());
        let next = (current + i64::from(delta_dip)).clamp(
            i64::from(CHART_HEIGHT_MIN_DIP),
            i64::from(CHART_HEIGHT_MAX_DIP),
        ) as u32;
        self.set_chart_height_dip(next)
    }

    /// Restores the default chart height; returns whether it changed.
    pub fn reset_chart_height(&mut self) -> bool {
        self.set_chart_height_dip(CHART_HEIGHT_DEFAULT_DIP)
    }

    pub fn set_range(&mut self, page: Page, range: Range) {
        if let Some(selection) = self.selections.get_mut(page.index()) {
            if selection.range != range {
                selection.range = range;
                if let Some(window) = self.zoom.get_mut(page.index()) {
                    *window = None;
                }
                if let Some(viewport) = self.viewport.get_mut(page.index()) {
                    *viewport = ChartViewport::Following;
                }
                if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                    *resolution = None;
                }
            }
        }
    }

    pub fn set_presentation(&mut self, page: Page, presentation: ChartPresentation) {
        if !presentation_is_supported(presentation)
            || !presentations_for_page(page).contains(&presentation)
        {
            return;
        }
        if let Some(selection) = self.selections.get_mut(page.index()) {
            if selection.presentation != presentation {
                selection.presentation = presentation;
            }
        }
    }

    /// Current per-series Combo layer styles for one page, in series order.
    pub fn combo_styles(&self, page: Page) -> &[ChartComboStyleSetting] {
        self.combo_styles
            .get(page.index())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Replaces one page's Combo layer styles after validation by metric id.
    pub fn set_combo_styles(&mut self, page: Page, styles: &[ChartComboStyleSetting]) -> bool {
        let resolved = resolve_combo_styles(page, styles);
        if let Some(slot) = self.combo_styles.get_mut(page.index()) {
            if *slot != resolved {
                *slot = resolved;
                return true;
            }
        }
        false
    }

    /// Restores one page's default Combo layer styles.
    pub fn reset_combo_styles(&mut self, page: Page) -> bool {
        let defaults = default_combo_styles_for_page(page);
        if let Some(slot) = self.combo_styles.get_mut(page.index()) {
            if *slot != defaults {
                *slot = defaults;
                return true;
            }
        }
        false
    }

    /// Combo layer styles as the chart renderer reads them for one page.
    pub fn combo_layer_styles(&self, page: Page) -> Vec<ComboSeriesStyle> {
        self.combo_styles(page)
            .iter()
            .map(|entry| ComboSeriesStyle {
                style: entry.style,
                overlay: entry.overlay,
            })
            .collect()
    }

    /// Absolute time viewport of one page's timeline chart.
    pub fn viewport(&self, page: Page) -> ChartViewport {
        self.viewport
            .get(page.index())
            .copied()
            .unwrap_or(ChartViewport::Following)
    }

    /// Whether one page's chart is frozen at an inspected time window.
    pub fn is_inspecting(&self, page: Page) -> bool {
        self.viewport(page).is_inspecting()
    }

    /// Source resolution frozen for one page's inspected window.
    pub fn inspection_resolution(&self, page: Page) -> Option<HistoryResolution> {
        self.inspection_resolution
            .get(page.index())
            .copied()
            .flatten()
    }

    /// Remembered Live window length after clamping, in seconds.
    pub fn live_window_seconds(&self, page: Page) -> u32 {
        self.live_window_seconds
            .get(page.index())
            .copied()
            .map(clamp_chart_live_window_seconds)
            .unwrap_or(CHART_LIVE_WINDOW_DEFAULT_SECONDS)
    }

    /// Replaces one page's remembered Live duration; returns whether it changed.
    pub fn set_live_window_seconds(&mut self, page: Page, seconds: u32) -> bool {
        let seconds = clamp_chart_live_window_seconds(seconds);
        if let Some(slot) = self.live_window_seconds.get_mut(page.index()) {
            if *slot != seconds {
                *slot = seconds;
                return true;
            }
        }
        false
    }

    /// The selected range's rolling window ending at `newest_at`.
    pub fn range_window(&self, page: Page, newest_at: i64) -> HistoryWindow {
        let range = self.range(page);
        if range == Range::Live {
            HistoryWindow::ending_at(newest_at, i64::from(self.live_window_seconds(page)))
        } else if range == Range::Month {
            HistoryWindow::calendar_month_ending_at(newest_at)
        } else {
            ChartRangeSpec::for_range(range).window_ending_at(newest_at)
        }
    }

    /// The visible absolute window for one page's chart.
    pub fn chart_window(&self, page: Page, newest_at: i64) -> HistoryWindow {
        match self.viewport(page) {
            ChartViewport::Inspecting { start, end } if end > start => {
                HistoryWindow::new(start, end)
            }
            _ => self.range_window(page, newest_at),
        }
    }

    /// Zooms a Following Live chart by changing its remembered window duration
    /// while keeping the newest reading at the right edge.
    pub fn zoom_live_window(&mut self, page: Page, zoom_in: bool) -> bool {
        if self.range(page) != Range::Live || self.is_inspecting(page) {
            return false;
        }
        let current = f64::from(self.live_window_seconds(page));
        let factor = if zoom_in {
            ChartWindow::ZOOM_FACTOR
        } else {
            1.0 / ChartWindow::ZOOM_FACTOR
        };
        let next = (current * factor).round().clamp(
            f64::from(CHART_LIVE_WINDOW_MIN_SECONDS),
            f64::from(CHART_LIVE_WINDOW_MAX_SECONDS),
        ) as u32;
        self.set_live_window_seconds(page, next)
    }

    /// Zooms around `fraction_x` in absolute time. Following Live changes the
    /// remembered Live duration; other cases enter or stay in `Inspecting`.
    pub fn zoom_chart_time(
        &mut self,
        page: Page,
        newest_at: i64,
        fraction_x: f64,
        zoom_in: bool,
    ) -> bool {
        if self.range(page) == Range::Live && !self.is_inspecting(page) {
            return self.zoom_live_window(page, zoom_in);
        }
        let bounds = self.range_window(page, newest_at);
        let max_duration = bounds.duration_seconds();
        if max_duration <= 0 {
            return false;
        }
        let min_duration = i64::from(CHART_LIVE_WINDOW_MIN_SECONDS).min(max_duration);
        let base = self.chart_window(page, newest_at);
        let duration = base.duration_seconds().clamp(min_duration, max_duration);
        let factor = if zoom_in {
            ChartWindow::ZOOM_FACTOR
        } else {
            1.0 / ChartWindow::ZOOM_FACTOR
        };
        let next_duration =
            ((duration as f64 * factor).round() as i64).clamp(min_duration, max_duration);
        if next_duration == duration && !self.is_inspecting(page) {
            return false;
        }
        let fraction = if fraction_x.is_finite() {
            fraction_x.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let anchor = base.start as f64 + fraction * duration as f64;
        let start = (anchor - fraction * next_duration as f64).round() as i64;
        let start = clamp_inspection_start(start, next_duration, bounds);
        let next = ChartViewport::Inspecting {
            start,
            end: start + next_duration,
        };
        if next == self.viewport(page) {
            return false;
        }
        let needs_resolution = self.inspection_resolution(page).is_none();
        if let Some(slot) = self.viewport.get_mut(page.index()) {
            *slot = next;
            if needs_resolution {
                if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                    *resolution = Some(inspection_resolution_for(
                        HistoryWindow::new(start, start + next_duration),
                        newest_at,
                    ));
                }
            }
            true
        } else {
            false
        }
    }

    /// Pans by wheel notches in absolute time, keeping the visible duration.
    /// Panning can move back through every retained reading (`earliest_at`)
    /// even when no zoom was applied first. Reaching the newest edge on Live
    /// resumes Following; otherwise the page enters or stays in `Inspecting`.
    pub fn pan_chart_time(
        &mut self,
        page: Page,
        newest_at: i64,
        earliest_at: Option<i64>,
        notches: f64,
    ) -> bool {
        if !notches.is_finite() || notches == 0.0 {
            return false;
        }
        let mut bounds = self.range_window(page, newest_at);
        if let Some(earliest) = earliest_at {
            bounds.start = bounds.start.min(earliest);
        }
        let max_duration = bounds.duration_seconds();
        if max_duration <= 0 {
            return false;
        }
        let base = self.chart_window(page, newest_at);
        let duration = base.duration_seconds().clamp(1, max_duration);
        let delta = (notches * duration as f64 * 0.12).round() as i64;
        if delta == 0 {
            return false;
        }
        let start = clamp_inspection_start(base.start.saturating_add(delta), duration, bounds);
        if self.range(page) == Range::Live && start + duration >= newest_at {
            // Reaching the right edge on the Live range returns to following.
            return self.resume_chart_view(page);
        }
        if start == base.start && !self.is_inspecting(page) {
            // No earlier history exists to pan into.
            return false;
        }
        let next = ChartViewport::Inspecting {
            start,
            end: start + duration,
        };
        if next == self.viewport(page) {
            return false;
        }
        let needs_resolution = self.inspection_resolution(page).is_none();
        if let Some(slot) = self.viewport.get_mut(page.index()) {
            *slot = next;
            if needs_resolution {
                if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                    *resolution = Some(inspection_resolution_for(
                        HistoryWindow::new(start, start + duration),
                        newest_at,
                    ));
                }
            }
            true
        } else {
            false
        }
    }

    /// Returns one page to `Following`; Live keeps its remembered duration and
    /// other ranges use their standard range window ending at the newest time.
    pub fn resume_chart_view(&mut self, page: Page) -> bool {
        if !self.is_inspecting(page) {
            return false;
        }
        if let Some(slot) = self.viewport.get_mut(page.index()) {
            *slot = ChartViewport::Following;
            if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                *resolution = None;
            }
            true
        } else {
            false
        }
    }

    /// Drills one page's timeline chart into an exact bucket interval,
    /// clamped to the selected range window and available history.
    pub fn inspect_chart_bucket(
        &mut self,
        page: Page,
        start: i64,
        end: i64,
        newest_at: i64,
        earliest_at: Option<i64>,
    ) -> bool {
        let mut bounds = self.range_window(page, newest_at);
        if let Some(earliest) = earliest_at {
            bounds.start = bounds.start.max(earliest);
        }
        let start = start.max(bounds.start);
        let end = end.min(bounds.end);
        if end <= start {
            return false;
        }
        let next = ChartViewport::Inspecting { start, end };
        if self.viewport(page) == next {
            return false;
        }
        let needs_resolution = self.inspection_resolution(page).is_none();
        if let Some(slot) = self.viewport.get_mut(page.index()) {
            *slot = next;
            if needs_resolution {
                if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                    *resolution = Some(inspection_resolution_for(
                        HistoryWindow::new(start, end),
                        newest_at,
                    ));
                }
            }
            true
        } else {
            false
        }
    }

    /// Resets one page to Following, the selected range's default duration and
    /// the default Live window (6 hours).
    pub fn reset_chart_view(&mut self, page: Page) -> bool {
        let mut changed = false;
        if self.is_inspecting(page) {
            if let Some(slot) = self.viewport.get_mut(page.index()) {
                *slot = ChartViewport::Following;
                changed = true;
            }
            if let Some(resolution) = self.inspection_resolution.get_mut(page.index()) {
                *resolution = None;
            }
        }
        if self.range(page) == Range::Live
            && self.live_window_seconds(page) != CHART_LIVE_WINDOW_DEFAULT_SECONDS
        {
            changed = self.set_live_window_seconds(page, CHART_LIVE_WINDOW_DEFAULT_SECONDS);
        }
        if let Some(slot) = self.zoom.get_mut(page.index()) {
            if slot.is_some() {
                *slot = None;
                changed = true;
            }
        }
        changed
    }

    /// Clears inspected viewports and legacy zoom windows after clearing
    /// history, keeping the remembered Live duration and chart height.
    pub fn clear_chart_viewports(&mut self) {
        self.viewport = [ChartViewport::Following; Page::COUNT];
        self.inspection_resolution = [None; Page::COUNT];
        self.zoom = [None; Page::COUNT];
    }

    /// Active zoom window for one page; the unzoomed range when none is set.
    pub fn zoom(&self, page: Page) -> ChartWindow {
        self.zoom
            .get(page.index())
            .and_then(|window| *window)
            .unwrap_or(ChartWindow::FULL)
            .normalized()
    }

    /// Replaces one page's zoom window; the full range clears it.
    pub fn set_zoom(&mut self, page: Page, window: ChartWindow) {
        if let Some(slot) = self.zoom.get_mut(page.index()) {
            let window = window.normalized();
            *slot = if window.is_full() { None } else { Some(window) };
        }
    }

    /// Clears one page's zoom window; returns whether anything changed.
    pub fn reset_zoom(&mut self, page: Page) -> bool {
        match self.zoom.get_mut(page.index()) {
            Some(slot) if slot.is_some() => {
                *slot = None;
                true
            }
            _ => false,
        }
    }

    /// Clears every page's zoom window.
    pub fn reset_all_zooms(&mut self) {
        self.zoom = [None; Page::COUNT];
    }

    /// Zooms one page around `fraction_x`; returns whether the window changed.
    pub fn zoom_chart(&mut self, page: Page, fraction_x: f64, zoom_in: bool) -> bool {
        let current = self.zoom(page);
        let next = current.zoom_step(fraction_x, zoom_in);
        if next == current {
            return false;
        }
        self.set_zoom(page, next);
        true
    }

    /// Pans one page by wheel notches; returns whether the window changed.
    pub fn pan_chart(&mut self, page: Page, notches: f64) -> bool {
        let current = self.zoom(page);
        let next = current.pan_notches(notches);
        if next == current {
            return false;
        }
        self.set_zoom(page, next);
        true
    }
}

fn clamp_inspection_start(start: i64, duration: i64, bounds: HistoryWindow) -> i64 {
    if bounds.duration_seconds() <= duration {
        return bounds.start;
    }
    start.clamp(bounds.start, bounds.end.saturating_sub(duration))
}

/// Chooses and freezes the finest source resolution still retained for an
/// inspected window at the moment the inspection starts.
fn inspection_resolution_for(window: HistoryWindow, newest_at: i64) -> HistoryResolution {
    // `newest_at` is the exclusive right edge, one second past the newest
    // retained sample; compare against that sample time so the raw-retention
    // boundary keeps raw data.
    let age = newest_at
        .saturating_sub(1)
        .saturating_sub(window.start)
        .max(0);
    let retained = if age <= RAW_RETENTION_SECONDS {
        HistoryResolution::Raw
    } else if age <= MINUTE_RETENTION_SECONDS {
        HistoryResolution::Minute
    } else if age <= HOURLY_RETENTION_SECONDS {
        HistoryResolution::Hour
    } else {
        HistoryResolution::Day
    };
    retained.fit_to_window(window)
}

fn combo_draft_rows(page: Page, styles: &[ChartComboStyleSetting]) -> Vec<ComboDraftRow> {
    let specs = combo_series_for_page(page);
    let single = specs.len() == 1;
    let defaults = default_combo_styles_for_page(page);
    let mut rows = Vec::new();
    for (index, spec) in specs.iter().enumerate() {
        let saved = styles
            .iter()
            .find(|item| item.metric.eq_ignore_ascii_case(spec.metric.as_str()));
        let fallback = defaults.get(index);
        let primary = saved
            .map(|entry| entry.style)
            .or_else(|| fallback.map(|entry| entry.style))
            .unwrap_or(ComboLayerStyle::Bars);
        let default_overlay = fallback.and_then(|entry| entry.overlay);
        let overlay = saved
            .map(|entry| {
                if entry.overlay == Some(entry.style) {
                    default_overlay
                } else {
                    entry.overlay
                }
            })
            .unwrap_or(default_overlay)
            .filter(|style| *style != primary);
        if single {
            rows.push(ComboDraftRow {
                metric: spec.metric.as_str().to_string(),
                label: format!("{} Primary", spec.label),
                color: spec.color,
                overlay: false,
                style: Some(primary),
            });
            rows.push(ComboDraftRow {
                metric: spec.metric.as_str().to_string(),
                label: format!("{} Overlay", spec.label),
                color: spec.color,
                overlay: true,
                style: overlay,
            });
        } else {
            rows.push(ComboDraftRow {
                metric: spec.metric.as_str().to_string(),
                label: spec.label.to_string(),
                color: spec.color,
                overlay: false,
                style: Some(primary),
            });
        }
    }
    rows
}

impl ComboCustomizeDraft {
    pub fn new(
        page: Page,
        styles: &[ChartComboStyleSetting],
        previous_presentation: ChartPresentation,
    ) -> Option<Self> {
        let rows = combo_draft_rows(page, styles);
        if rows.is_empty() {
            return None;
        }
        Some(Self {
            page,
            rows,
            previous_presentation,
            active_row: None,
            layer_highlight: 0,
            scroll_offset: 0.0,
        })
    }

    pub fn is_single_series(&self) -> bool {
        self.rows.len() == 2
            && self.rows[0]
                .metric
                .eq_ignore_ascii_case(&self.rows[1].metric)
            && !self.rows[0].overlay
            && self.rows[1].overlay
    }

    pub fn row_choices(&self, row: usize) -> Vec<Option<ComboLayerStyle>> {
        let Some(item) = self.rows.get(row) else {
            return Vec::new();
        };
        if item.overlay {
            let mut choices = vec![None];
            choices.extend(ComboLayerStyle::ALL.iter().copied().map(Some));
            choices
        } else {
            ComboLayerStyle::ALL.iter().copied().map(Some).collect()
        }
    }

    pub fn choice_disabled(&self, row: usize, index: usize) -> bool {
        let choices = self.row_choices(row);
        let Some(choice) = choices.get(index).copied() else {
            return true;
        };
        if !self.is_single_series() {
            return false;
        }
        match row {
            0 => self
                .rows
                .get(1)
                .and_then(|item| item.style)
                .is_some_and(|other| choice == Some(other)),
            1 => self
                .rows
                .get(0)
                .and_then(|item| item.style)
                .is_some_and(|other| choice == Some(other)),
            _ => false,
        }
    }

    pub fn current_choice_index(&self, row: usize) -> usize {
        let choices = self.row_choices(row);
        let current = self.rows.get(row).and_then(|item| item.style);
        choices
            .iter()
            .position(|choice| *choice == current)
            .unwrap_or(0)
    }

    pub fn open_row(&mut self, row: usize) {
        if row >= self.rows.len() {
            return;
        }
        self.active_row = Some(row);
        let choices = self.row_choices(row);
        let mut index = self
            .current_choice_index(row)
            .min(choices.len().saturating_sub(1));
        if self.choice_disabled(row, index) {
            if let Some(enabled) =
                (0..choices.len()).find(|candidate| !self.choice_disabled(row, *candidate))
            {
                index = enabled;
            }
        }
        self.layer_highlight = index;
    }

    pub fn close_row_list(&mut self) {
        self.active_row = None;
        self.layer_highlight = 0;
    }

    pub fn move_layer_highlight(&mut self, delta: i32) {
        let Some(row) = self.active_row else {
            return;
        };
        let choices = self.row_choices(row);
        if choices.is_empty() {
            return;
        }
        let len = choices.len() as i32;
        let mut index = self.layer_highlight.min(choices.len() - 1) as i32;
        for _ in 0..choices.len() {
            index = (index + delta).rem_euclid(len);
            if !self.choice_disabled(row, index as usize) {
                self.layer_highlight = index as usize;
                return;
            }
        }
    }

    pub fn commit_choice(&mut self, row: usize, index: usize) -> bool {
        let choices = self.row_choices(row);
        let Some(choice) = choices.get(index).copied() else {
            return false;
        };
        if self.choice_disabled(row, index) {
            return false;
        }
        let Some(item) = self.rows.get_mut(row) else {
            return false;
        };
        if item.overlay {
            item.style = choice;
        } else {
            let Some(style) = choice else {
                return false;
            };
            item.style = Some(style);
        }
        self.active_row = None;
        self.layer_highlight = 0;
        true
    }

    pub fn commit_layer_highlight(&mut self) -> bool {
        let Some(row) = self.active_row else {
            return false;
        };
        let index = self.layer_highlight;
        self.commit_choice(row, index)
    }

    /// Closes the nested layer list first; false means the popup itself should cancel.
    pub fn escape(&mut self) -> bool {
        if self.active_row.is_some() {
            self.close_row_list();
            true
        } else {
            false
        }
    }

    pub fn reset_to_default(&mut self) {
        self.rows = combo_draft_rows(self.page, &default_combo_styles_for_page(self.page));
        self.active_row = None;
        self.layer_highlight = 0;
        self.scroll_offset = 0.0;
    }

    pub fn apply_styles(&self) -> Option<Vec<ChartComboStyleSetting>> {
        if self.rows.is_empty() {
            return None;
        }
        if self.is_single_series() {
            let primary = self.rows[0].style?;
            let overlay = self.rows[1].style;
            if overlay == Some(primary) {
                return None;
            }
            Some(vec![ChartComboStyleSetting {
                metric: self.rows[0].metric.clone(),
                style: primary,
                overlay,
            }])
        } else {
            let mut output = Vec::with_capacity(self.rows.len());
            for row in &self.rows {
                let style = row.style?;
                output.push(ChartComboStyleSetting {
                    metric: row.metric.clone(),
                    style,
                    overlay: None,
                });
            }
            Some(output)
        }
    }
}

/// Applies a draft's styles and Combo presentation atomically to the view state.
pub fn apply_combo_customize(view: &mut PageViewState, draft: &ComboCustomizeDraft) -> bool {
    let Some(styles) = draft.apply_styles() else {
        return false;
    };
    view.set_combo_styles(draft.page, &styles);
    view.set_presentation(draft.page, ChartPresentation::Combo);
    true
}

/// Restores the presentation remembered before the Customize Combo popup opened.
pub fn cancel_combo_customize(view: &mut PageViewState, draft: &ComboCustomizeDraft) {
    view.set_presentation(draft.page, draft.previous_presentation);
}

/// One row of the Customize Combo popup in screen DIPs.
#[derive(Clone, Debug, PartialEq)]
pub struct ComboPopupRow {
    pub bounds: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub swatch: D2D_RECT_F,
    pub field: D2D_RECT_F,
}

/// Measured geometry of the Customize Combo popup and its open layer list.
#[derive(Clone, Debug, PartialEq)]
pub struct ComboPopupLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub subtitle: D2D_RECT_F,
    pub rows: Vec<ComboPopupRow>,
    pub row_viewport: D2D_RECT_F,
    pub row_content_height: f32,
    pub row_scroll_offset: f32,
    pub layer_list: Option<DropdownLayout>,
    pub reset: D2D_RECT_F,
    pub cancel: D2D_RECT_F,
    pub apply: D2D_RECT_F,
}

/// What a pointer hit inside or around the Customize Combo popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComboPopupHit {
    Outside,
    Card,
    Row(usize),
    StyleOption(usize),
    Reset,
    Cancel,
    Apply,
}

fn zero_rect_at(left: f32, top: f32) -> D2D_RECT_F {
    rect(left, top, left, top)
}

/// Constrains the Customize Combo popup and its scrollable row list to the window.
pub fn combo_popup_layout(window: D2D_RECT_F, draft: &ComboCustomizeDraft) -> ComboPopupLayout {
    let scale = charts::text_scale_factor().clamp(0.8, 2.0);
    let margin = 16.0;
    let window_w = width(window);
    let window_h = height(window);
    let available_w = (window_w - margin * 2.0).max(0.0);
    let card_w = (440.0 * scale).min(available_w).max(0.0);
    let max_card_h = (window_h - margin * 2.0).max(0.0);
    let pad = (16.0 * scale).max(12.0);
    let title_h = (22.0 * scale).max(20.0);
    let subtitle_h = (16.0 * scale).max(14.0);
    let footer_h = (34.0 * scale).max(32.0);
    let row_h = (40.0 * scale).max(36.0);
    let row_gap = (4.0 * scale).max(2.0);
    let row_step = row_h + row_gap;
    let rows_content = if draft.rows.is_empty() {
        0.0
    } else {
        draft.rows.len() as f32 * row_step - row_gap
    };
    let header_h = pad + title_h + 4.0 + subtitle_h + 8.0;
    let footer_gap = (8.0 * scale).max(6.0);
    let max_rows_h = (max_card_h - header_h - footer_gap - footer_h - pad).max(0.0);
    let row_viewport_h = rows_content.min(max_rows_h).max(0.0);
    let card_h = (header_h + row_viewport_h + footer_gap + footer_h + pad)
        .min(max_card_h)
        .max(0.0);
    if card_w <= 0.0 || card_h <= 0.0 {
        let empty = zero_rect_at(window.left + margin, window.top + margin);
        return ComboPopupLayout {
            card: empty,
            title: empty,
            subtitle: empty,
            rows: vec![
                ComboPopupRow {
                    bounds: empty,
                    label: empty,
                    swatch: empty,
                    field: empty,
                };
                draft.rows.len()
            ],
            row_viewport: empty,
            row_content_height: rows_content,
            row_scroll_offset: 0.0,
            layer_list: None,
            reset: empty,
            cancel: empty,
            apply: empty,
        };
    }
    let card_left = window.left + ((window_w - card_w) * 0.5).max(0.0);
    let card_top = window.top + ((window_h - card_h) * 0.5).max(0.0);
    let card = rect(card_left, card_top, card_left + card_w, card_top + card_h);
    let inner_left = card.left + pad;
    let inner_right = (card.right - pad).max(inner_left);
    let title = rect(
        inner_left,
        card.top + pad,
        inner_right,
        card.top + pad + title_h,
    );
    let subtitle_top = title.bottom + 4.0;
    let subtitle = rect(
        inner_left,
        subtitle_top,
        inner_right,
        subtitle_top + subtitle_h,
    );
    let rows_top = card.top + header_h;
    let rows_bottom = (rows_top + row_viewport_h).min(card.bottom);
    let row_viewport = rect(inner_left, rows_top, inner_right, rows_bottom);
    let overflow = rows_content > height(row_viewport) + 0.001;
    let content_right =
        (row_viewport.right - (if overflow { 6.0 } else { 0.0 })).max(row_viewport.left);
    let scroll = clamp_scroll_offset(draft.scroll_offset, rows_content, height(row_viewport));
    let field_h = (32.0 * scale).min(row_h);
    let field_w = (150.0 * scale)
        .max(104.0)
        .min((width(row_viewport) * 0.55).max(0.0));
    let mut rows = Vec::with_capacity(draft.rows.len());
    for index in 0..draft.rows.len() {
        let top = rows_top + index as f32 * row_step - scroll;
        let bounds = rect(row_viewport.left, top, content_right, top + row_h);
        let swatch_size = (16.0 * scale).max(12.0).min(row_h * 0.5);
        let swatch_left = bounds.left + 4.0;
        let swatch = rect(
            swatch_left,
            top + (row_h - swatch_size) * 0.5,
            swatch_left + swatch_size,
            top + (row_h + swatch_size) * 0.5,
        );
        let field_left = (content_right - field_w).max(swatch.right + 8.0);
        let field = rect(
            field_left,
            top + (row_h - field_h) * 0.5,
            content_right,
            top + (row_h + field_h) * 0.5,
        );
        let label = rect(
            swatch.right + SPACE_2,
            top,
            (field.left - SPACE_2).max(swatch.right + SPACE_2),
            top + row_h,
        );
        rows.push(ComboPopupRow {
            bounds,
            label,
            swatch,
            field,
        });
    }
    let footer_top = (rows_bottom + footer_gap).min((card.bottom - pad - footer_h).max(card.top));
    let footer_bottom = (footer_top + footer_h)
        .min(card.bottom - pad)
        .max(footer_top);
    let gap = (8.0 * scale).max(4.0);
    let button_w = ((inner_right - inner_left - gap * 2.0) / 3.0).max(0.0);
    let reset = rect(inner_left, footer_top, inner_left + button_w, footer_bottom);
    let cancel = rect(
        reset.right + gap,
        footer_top,
        (reset.right + gap + button_w).min(inner_right),
        footer_bottom,
    );
    let apply = rect(
        (cancel.right + gap).min(inner_right),
        footer_top,
        inner_right,
        footer_bottom,
    );
    let layer_list = draft.active_row.and_then(|row_index| {
        let row = rows.get(row_index)?;
        let choices = draft.row_choices(row_index).len();
        if choices == 0 {
            return None;
        }
        Some(dropdown_layout(row.field, choices, window, 0.0))
    });
    ComboPopupLayout {
        card,
        title,
        subtitle,
        rows,
        row_viewport,
        row_content_height: rows_content,
        row_scroll_offset: scroll,
        layer_list,
        reset,
        cancel,
        apply,
    }
}

/// Pointer hit inside the Customize Combo popup, including its nested layer list.
pub fn combo_popup_hit(layout: &ComboPopupLayout, x: f32, y: f32) -> ComboPopupHit {
    if let Some(list) = &layout.layer_list {
        if let Some(option) = dropdown_hit(list, x, y) {
            return ComboPopupHit::StyleOption(option);
        }
    }
    if contains(layout.reset, x, y) {
        return ComboPopupHit::Reset;
    }
    if contains(layout.cancel, x, y) {
        return ComboPopupHit::Cancel;
    }
    if contains(layout.apply, x, y) {
        return ComboPopupHit::Apply;
    }
    for (index, row) in layout.rows.iter().enumerate() {
        if let Some(visible) = clip_rect(row.bounds, layout.row_viewport) {
            if contains(visible, x, y) {
                return ComboPopupHit::Row(index);
            }
        }
    }
    if contains(layout.card, x, y) {
        ComboPopupHit::Card
    } else {
        ComboPopupHit::Outside
    }
}

pub fn combo_popup_hover(layout: &ComboPopupLayout, x: f32, y: f32) -> Option<ComboPopupHover> {
    match combo_popup_hit(layout, x, y) {
        ComboPopupHit::Row(index) => Some(ComboPopupHover::Row(index)),
        ComboPopupHit::StyleOption(option) => Some(ComboPopupHover::StyleOption(option)),
        ComboPopupHit::Reset => Some(ComboPopupHover::Reset),
        ComboPopupHit::Cancel => Some(ComboPopupHover::Cancel),
        ComboPopupHit::Apply => Some(ComboPopupHover::Apply),
        ComboPopupHit::Outside | ComboPopupHit::Card => None,
    }
}

/// Scrolls the popup row list just enough to keep one row fully visible.
pub fn combo_popup_ensure_row_visible(
    window: D2D_RECT_F,
    draft: &mut ComboCustomizeDraft,
    row_index: usize,
) {
    let layout = combo_popup_layout(window, draft);
    let Some(row) = layout.rows.get(row_index) else {
        return;
    };
    let viewport = layout.row_viewport;
    if row.bounds.top < viewport.top {
        draft.scroll_offset = (draft.scroll_offset - (viewport.top - row.bounds.top)).max(0.0);
    } else if row.bounds.bottom > viewport.bottom {
        draft.scroll_offset += row.bounds.bottom - viewport.bottom;
    }
    draft.scroll_offset = clamp_scroll_offset(
        draft.scroll_offset,
        layout.row_content_height,
        height(viewport),
    );
}

/// Paints the Customize Combo popup above the page.
pub fn paint_combo_popup(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    window: D2D_RECT_F,
    draft: &ComboCustomizeDraft,
    hover: Option<ComboPopupHover>,
) {
    let layout = combo_popup_layout(window, draft);
    canvas.fill_rect(window, brush_ref(&canvas.brushes.veil));
    if width(layout.card) <= 0.0 || height(layout.card) <= 0.0 {
        return;
    }
    canvas.fill_round(layout.card, RADIUS_CARD, brush_ref(&canvas.brushes.card));
    canvas.stroke_round(
        layout.card,
        RADIUS_CARD,
        brush_ref(&canvas.brushes.border),
        1.0,
    );
    let _ = canvas.text(
        "Customize Combo",
        layout.title,
        TYPE_SECTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.ink),
    );
    let _ = canvas.text(
        "Choose how each series is drawn in this Combo chart.",
        layout.subtitle,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.muted),
    );
    if width(layout.row_viewport) > 0.0 && height(layout.row_viewport) > 0.0 {
        unsafe {
            canvas
                .target
                .PushAxisAlignedClip(&layout.row_viewport, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for (index, row) in layout.rows.iter().enumerate() {
            let Some(item) = draft.rows.get(index) else {
                continue;
            };
            let focused = combo_row_focus_id(index).is_some_and(|id| context.focused == Some(id));
            let active = draft.active_row == Some(index);
            if let Ok(brush) = canvas.brush(charts::token_color(canvas.tokens, item.color)) {
                canvas.fill_round(row.swatch, RADIUS_CHIP, brush_ref(&brush));
            }
            let label = charts::fit_text(&item.label, width(row.label), TYPE_SMALL);
            let _ = canvas.text(
                &label,
                row.label,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.ink),
            );
            let style_label = combo_style_choice_label(item.style);
            canvas.dropdown_field(
                row.field,
                style_label,
                active,
                hover == Some(ComboPopupHover::Row(index)),
                focused,
            );
        }
        unsafe {
            canvas.target.PopAxisAlignedClip();
        }
    }
    if width(layout.row_viewport) > 0.0
        && layout.row_content_height > height(layout.row_viewport) + 0.001
    {
        let track = rect(
            (layout.card.right - 10.0).max(layout.row_viewport.left),
            layout.row_viewport.top,
            (layout.card.right - 4.0).max(layout.row_viewport.left),
            layout.row_viewport.bottom,
        );
        let _ = canvas.scrollbar(
            track,
            layout.row_content_height,
            height(layout.row_viewport),
            layout.row_scroll_offset,
            false,
        );
    }
    if let (Some(row_index), Some(list)) = (draft.active_row, layout.layer_list.as_ref()) {
        let choices = draft.row_choices(row_index);
        let names: Vec<String> = choices
            .iter()
            .map(|choice| combo_style_choice_label(*choice).to_string())
            .collect();
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let disabled: Vec<bool> = (0..choices.len())
            .map(|index| draft.choice_disabled(row_index, index))
            .collect();
        let selected = Some(draft.current_choice_index(row_index));
        let highlighted = Some(draft.layer_highlight.min(choices.len().saturating_sub(1)));
        let hovered_option = match hover {
            Some(ComboPopupHover::StyleOption(index)) => Some(index),
            _ => None,
        };
        canvas.dropdown_options(
            list,
            &labels,
            selected,
            highlighted,
            hovered_option,
            &disabled,
        );
    }
    let reset_visual = if context.focused == Some(COMBO_RESET_FOCUS) {
        ButtonVisual::Focused
    } else if hover == Some(ComboPopupHover::Reset) {
        ButtonVisual::Hover
    } else {
        ButtonVisual::Rest
    };
    let cancel_visual = if context.focused == Some(COMBO_CANCEL_FOCUS) {
        ButtonVisual::Focused
    } else if hover == Some(ComboPopupHover::Cancel) {
        ButtonVisual::Hover
    } else {
        ButtonVisual::Rest
    };
    let apply_visual = if context.focused == Some(COMBO_APPLY_FOCUS) {
        ButtonVisual::Focused
    } else if hover == Some(ComboPopupHover::Apply) {
        ButtonVisual::Hover
    } else {
        ButtonVisual::Rest
    };
    canvas.button(
        layout.reset,
        "Reset to default",
        ButtonKind::Secondary,
        reset_visual,
    );
    canvas.button(
        layout.cancel,
        "Cancel",
        ButtonKind::Secondary,
        cancel_visual,
    );
    canvas.button(layout.apply, "Apply", ButtonKind::Primary, apply_visual);
}

/// Returns the chart controls layout for a timeline page context.
pub fn chart_controls_for_context(context: &PageContext<'_>) -> Option<ChartControlsLayout> {
    match context.page {
        Page::Overview => Some(overview::layout(context).controls),
        Page::Cpu => Some(cpu::layout(context).controls),
        Page::Memory => Some(memory::layout(context).controls),
        Page::Gpu => Some(gpu::layout(context).controls),
        Page::Npu => Some(npu::layout(context).controls),
        Page::Storage => Some(storage::layout(context).controls),
        Page::Battery => Some(battery::layout(context).controls),
        Page::Network => Some(network::layout(context).controls),
        _ => None,
    }
}

/// Options of one chart selector menu as actions with their visible labels.
pub fn chart_menu_entries(context: &PageContext<'_>, kind: ChartMenuKind) -> Vec<(Action, String)> {
    match kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES
            .iter()
            .copied()
            .map(|range| {
                (
                    Action::SetRange(context.page, range),
                    range_selector_label(range, context.live_window_seconds()),
                )
            })
            .collect(),
        ChartMenuKind::Presentation => presentations_for_page(context.page)
            .iter()
            .copied()
            .map(|presentation| {
                (
                    Action::SetPresentation(context.page, presentation),
                    presentation.label().to_string(),
                )
            })
            .collect(),
    }
}

/// Screen bounds of one chart selector field.
pub fn chart_menu_field_bounds(
    context: &PageContext<'_>,
    controls: &ChartControlsLayout,
    kind: ChartMenuKind,
) -> D2D_RECT_F {
    let world = match kind {
        ChartMenuKind::Range => controls.range,
        ChartMenuKind::Presentation => controls.presentation,
    };
    screen_rect(context.viewport, world, context.scroll_offset)
}

/// Measured dropdown layout for an open chart selector menu.
pub fn chart_menu_layout_for(
    context: &PageContext<'_>,
    controls: &ChartControlsLayout,
    menu: &ChartMenuState,
) -> DropdownLayout {
    let field = chart_menu_field_bounds(context, controls, menu.kind);
    let count = chart_menu_len(menu.page, menu.kind);
    let scroll = menu.scroll_start as f32 * DROPDOWN_OPTION_HEIGHT;
    dropdown_layout(field, count, context.viewport, scroll)
}

/// Paints an open chart selector option list above page content.
pub fn paint_chart_menu(canvas: &Canvas<'_>, context: &PageContext<'_>, menu: &ChartMenuState) {
    if menu.page != context.page || !has_timeline_chart(menu.page) {
        return;
    }
    let Some(controls) = chart_controls_for_context(context) else {
        return;
    };
    let layout = chart_menu_layout_for(context, &controls, menu);
    let entries = chart_menu_entries(context, menu.kind);
    let labels: Vec<&str> = entries.iter().map(|(_, label)| label.as_str()).collect();
    let selected = match menu.kind {
        ChartMenuKind::Range => CHART_RANGE_CHOICES
            .iter()
            .position(|range| *range == context.range()),
        ChartMenuKind::Presentation => presentations_for_page(context.page)
            .iter()
            .position(|presentation| *presentation == context.presentation()),
    };
    let hovered = entries
        .iter()
        .position(|(action, _)| context.hover == Some(*action));
    let highlighted = Some(menu.highlighted.min(entries.len().saturating_sub(1)));
    canvas.dropdown_options(&layout, &labels, selected, highlighted, hovered, &[]);
    if let Some(geometry) = chart_menu_scrollbar(&layout) {
        let _ = canvas.scrollbar(
            geometry.track,
            layout.content_height,
            height(layout.list),
            layout.scroll_offset,
            false,
        );
    }
}

/// Scrollbar thumb and track of an open chart selector list when its options
/// overflow the available list height.
pub fn chart_menu_scrollbar(layout: &DropdownLayout) -> Option<ScrollbarGeometry> {
    if layout.content_height <= height(layout.list) + 0.001 || layout.max_scroll <= 0.0 {
        return None;
    }
    let track = rect(
        (layout.list.right - 10.0).max(layout.list.left),
        layout.list.top,
        (layout.list.right - 4.0).max(layout.list.left),
        layout.list.bottom,
    );
    scrollbar_geometry(
        track,
        layout.content_height,
        height(layout.list),
        layout.scroll_offset,
    )
}

/// First visible option index after dragging the open menu's scrollbar to `y`.
pub fn chart_menu_scroll_start_at(layout: &DropdownLayout, y: f32) -> usize {
    let Some(geometry) = chart_menu_scrollbar(layout) else {
        return 0;
    };
    let offset = scrollbar_offset_at(
        geometry.track,
        layout.content_height,
        height(layout.list),
        y,
    );
    let max_start = ((layout.max_scroll / DROPDOWN_OPTION_HEIGHT).ceil().max(0.0) as usize)
        .min(layout.options.len().saturating_sub(1));
    ((offset / DROPDOWN_OPTION_HEIGHT).round().max(0.0) as usize).min(max_start)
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
    OpenChartMenu(Page, ChartMenuKind),
    CloseChartMenu,
    HighlightChartMenu {
        page: Page,
        kind: ChartMenuKind,
        index: usize,
    },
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
        | Page::DiscreteGpu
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

pub const PAGE_SEARCH_ENTRIES: [SearchEntry; 19] = [
    SearchEntry {
        title: "Overview",
        subtitle: "Live system summary",
        group: "Pages",
        keywords: "overview dashboard cpu memory gpu disk battery chart processes range presentation live day week month all combo line area bars dotted spark",
        action: Action::Navigate(Page::Overview),
    },
    SearchEntry {
        title: "CPU",
        subtitle: "Processor activity",
        group: "Pages",
        keywords: "processor cores kernel user max core processes chart range presentation live day week month all combo line area bars dotted spark petals",
        action: Action::Navigate(Page::Cpu),
    },
    SearchEntry {
        title: "Memory",
        subtitle: "Memory in use, available and cached",
        group: "Pages",
        keywords: "ram used available installed committed cached composition processes chart range presentation live day week month all combo line area bars dotted spark petals",
        action: Action::Navigate(Page::Memory),
    },
    SearchEntry {
        title: "GPU & devices",
        subtitle: "Graphics adapter, engines and VRAM",
        group: "Pages",
        keywords: "gpu graphics adapter engines vram video memory devices processes chart range presentation live day week month all combo line area bars dotted spark",
        action: Action::Navigate(Page::Gpu),
    },
    SearchEntry {
        title: "Discrete GPU",
        subtitle: "Dedicated graphics adapter and live memory",
        group: "Pages",
        keywords: "discrete gpu dedicated graphics adapter video memory vram",
        action: Action::Navigate(Page::DiscreteGpu),
    },
    SearchEntry {
        title: "NPU",
        subtitle: "Neural processor activity and memory",
        group: "Pages",
        keywords: "npu neural ai boost accelerator ai processing unit utilization memory history chart range presentation live day week month all combo line area bars dotted spark",
        action: Action::Navigate(Page::Npu),
    },
    SearchEntry {
        title: "Storage",
        subtitle: "Disk activity, drives and capacity",
        group: "Pages",
        keywords: "disk storage drives capacity used free read write smart health chart range presentation live day week month all combo line area bars dotted spark",
        action: Action::Navigate(Page::Storage),
    },
    SearchEntry {
        title: "Battery",
        subtitle: "Power, charge and remaining time",
        group: "Pages",
        keywords: "battery power charge ac charging rate health remaining estimate chart range presentation live day week month all combo line area bars dotted spark",
        action: Action::Navigate(Page::Battery),
    },
    SearchEntry {
        title: "Network",
        subtitle: "Adapters and live transfer rates",
        group: "Pages",
        keywords: "network wifi ethernet adapter send receive upload download bandwidth chart range presentation live day week month all combo line area bars dotted spark",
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
        subtitle: "Review and run memory cleanup",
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

pub const OVERVIEW_FOCUS: [FocusEntry; 9] = [
    FocusEntry {
        focus: FocusId::new("page-overview-range"),
        page: Page::Overview,
        control: PageControl::Range,
        label: "Overview chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-live"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live Overview chart",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-presentation"),
        page: Page::Overview,
        control: PageControl::Presentation,
        label: "Overview chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-chart-height-decrease"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease Overview chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-chart-height-handle"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset Overview chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-chart-height-increase"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase Overview chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-process-search"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::BeginProcessSearchEdit),
        label: "Search top processes",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-process-search-clear"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::ClearProcessSearch),
        label: "Clear process search",
    },
    FocusEntry {
        focus: FocusId::new("page-overview-chart-resume"),
        page: Page::Overview,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const CPU_FOCUS: [FocusEntry; 9] = [
    FocusEntry {
        focus: FocusId::new("page-cpu-range"),
        page: Page::Cpu,
        control: PageControl::Range,
        label: "CPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-live"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live CPU chart",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-presentation"),
        page: Page::Cpu,
        control: PageControl::Presentation,
        label: "CPU chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-chart-height-decrease"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease CPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-chart-height-handle"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset CPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-chart-height-increase"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase CPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-process-search"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::BeginProcessSearchEdit),
        label: "Search top processes",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-process-search-clear"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::ClearProcessSearch),
        label: "Clear process search",
    },
    FocusEntry {
        focus: FocusId::new("page-cpu-chart-resume"),
        page: Page::Cpu,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const MEMORY_FOCUS: [FocusEntry; 9] = [
    FocusEntry {
        focus: FocusId::new("page-memory-range"),
        page: Page::Memory,
        control: PageControl::Range,
        label: "Memory chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-live"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live Memory chart",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-presentation"),
        page: Page::Memory,
        control: PageControl::Presentation,
        label: "Memory chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-chart-height-decrease"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease Memory chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-chart-height-handle"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset Memory chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-chart-height-increase"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase Memory chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-process-search"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::BeginProcessSearchEdit),
        label: "Search top processes",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-process-search-clear"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::ClearProcessSearch),
        label: "Clear process search",
    },
    FocusEntry {
        focus: FocusId::new("page-memory-chart-resume"),
        page: Page::Memory,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const GPU_FOCUS: [FocusEntry; 9] = [
    FocusEntry {
        focus: FocusId::new("page-gpu-range"),
        page: Page::Gpu,
        control: PageControl::Range,
        label: "GPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-live"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live GPU chart",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-presentation"),
        page: Page::Gpu,
        control: PageControl::Presentation,
        label: "GPU chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-chart-height-decrease"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease GPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-chart-height-handle"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset GPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-chart-height-increase"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase GPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-process-search"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::BeginProcessSearchEdit),
        label: "Search top processes",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-process-search-clear"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::ClearProcessSearch),
        label: "Clear process search",
    },
    FocusEntry {
        focus: FocusId::new("page-gpu-chart-resume"),
        page: Page::Gpu,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const NPU_FOCUS: [FocusEntry; 7] = [
    FocusEntry {
        focus: FocusId::new("page-npu-range"),
        page: Page::Npu,
        control: PageControl::Range,
        label: "NPU chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-live"),
        page: Page::Npu,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live NPU chart",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-presentation"),
        page: Page::Npu,
        control: PageControl::Presentation,
        label: "NPU chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-chart-height-decrease"),
        page: Page::Npu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease NPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-chart-height-handle"),
        page: Page::Npu,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset NPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-chart-height-increase"),
        page: Page::Npu,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase NPU chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-npu-chart-resume"),
        page: Page::Npu,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const STORAGE_FOCUS: [FocusEntry; 7] = [
    FocusEntry {
        focus: FocusId::new("page-storage-range"),
        page: Page::Storage,
        control: PageControl::Range,
        label: "Storage chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-live"),
        page: Page::Storage,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live Storage chart",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-presentation"),
        page: Page::Storage,
        control: PageControl::Presentation,
        label: "Storage chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-chart-height-decrease"),
        page: Page::Storage,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease Storage chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-chart-height-handle"),
        page: Page::Storage,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset Storage chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-chart-height-increase"),
        page: Page::Storage,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase Storage chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-storage-chart-resume"),
        page: Page::Storage,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const BATTERY_FOCUS: [FocusEntry; 7] = [
    FocusEntry {
        focus: FocusId::new("page-battery-range"),
        page: Page::Battery,
        control: PageControl::Range,
        label: "Battery chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-live"),
        page: Page::Battery,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live Battery chart",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-presentation"),
        page: Page::Battery,
        control: PageControl::Presentation,
        label: "Battery chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-chart-height-decrease"),
        page: Page::Battery,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease Battery chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-chart-height-handle"),
        page: Page::Battery,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset Battery chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-chart-height-increase"),
        page: Page::Battery,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase Battery chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-battery-chart-resume"),
        page: Page::Battery,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
    },
];

pub const NETWORK_FOCUS: [FocusEntry; 7] = [
    FocusEntry {
        focus: FocusId::new("page-network-range"),
        page: Page::Network,
        control: PageControl::Range,
        label: "Network chart range",
    },
    FocusEntry {
        focus: FocusId::new("page-network-live"),
        page: Page::Network,
        control: PageControl::Command(PageCommand::GoLive),
        label: "Show live Network chart",
    },
    FocusEntry {
        focus: FocusId::new("page-network-presentation"),
        page: Page::Network,
        control: PageControl::Presentation,
        label: "Network chart presentation",
    },
    FocusEntry {
        focus: FocusId::new("page-network-chart-height-decrease"),
        page: Page::Network,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease Network chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-network-chart-height-handle"),
        page: Page::Network,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset Network chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-network-chart-height-increase"),
        page: Page::Network,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase Network chart height",
    },
    FocusEntry {
        focus: FocusId::new("page-network-chart-resume"),
        page: Page::Network,
        control: PageControl::Command(PageCommand::ResumeChartView),
        label: "Resume chart view",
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

pub const ACTIVITY_FOCUS: [FocusEntry; 11] = [
    FocusEntry {
        focus: FocusId::new("page-activity-filter"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::CycleActivityFilter),
        label: "Cleanup run filter",
    },
    FocusEntry {
        focus: FocusId::new("activity-toggle-expanded"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::ToggleActivityExpanded),
        label: "Show or hide all cleanup runs",
    },
    FocusEntry {
        focus: FocusId::new("activity-page-previous"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::ActivityPagePrevious),
        label: "Previous cleanup run page",
    },
    FocusEntry {
        focus: FocusId::new("activity-page-next"),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::ActivityPageNext),
        label: "Next cleanup run page",
    },
    FocusEntry {
        focus: FocusId::new("page-activity-range"),
        page: Page::Activity,
        control: PageControl::Range,
        label: "Activity export range",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::ActivityCleanupRuns.focus_id(),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::ActivityCleanupRuns,
        )),
        label: "Cleanup runs chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::ActivitySchedules.focus_id(),
        page: Page::Activity,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::ActivitySchedules,
        )),
        label: "Scheduled cleanup chart presentation",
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

pub const SETTINGS_FOCUS: [FocusEntry; 106] = [
    FocusEntry {
        focus: FocusId::new("settings-theme"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleTheme),
        label: "Theme",
    },
    FocusEntry {
        focus: FocusId::new("settings-icon-pack"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleIconPack),
        label: "App icons",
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
        focus: FocusId::new("settings-app-ui-scale"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleAppUiScale),
        label: "App UI scale",
    },
    FocusEntry {
        focus: FocusId::new("settings-app-text-scale"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleAppTextScale),
        label: "App text scale",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-fill-from-left"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::SetChartFillDirection(
            ChartFillDirection::FromLeft,
        )),
        label: "Chart fill from left",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-fill-center"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::SetChartFillDirection(
            ChartFillDirection::Center,
        )),
        label: "Chart fill centered",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-fill-from-right"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::SetChartFillDirection(
            ChartFillDirection::FromRight,
        )),
        label: "Chart fill from right",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-height-minus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        label: "Decrease chart height",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-height-plus"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        label: "Increase chart height",
    },
    FocusEntry {
        focus: FocusId::new("settings-chart-height-reset"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ResetChartHeight),
        label: "Reset chart height",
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
        focus: FocusId::new("settings-rail-text-scale"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CycleRailTextScale),
        label: "Rail text scale",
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
        focus: FocusId::new("settings-retention"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::SetRetentionMode(RetentionMode::KeepAll)),
        label: "Keep reading history",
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
        focus: FocusId::new("settings-protected-name"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::BeginProtectedNameEdit),
        label: "Protected process name",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-name-add"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CommitProtectedName),
        label: "Add protected process",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-custom-0"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::RemoveProtectedProcess(0)),
        label: "Remove protected process 1",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-custom-1"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::RemoveProtectedProcess(1)),
        label: "Remove protected process 2",
    },
    FocusEntry {
        focus: FocusId::new("settings-protected-custom-2"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::RemoveProtectedProcess(2)),
        label: "Remove protected process 3",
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
        label: "Import previous cleanup choices",
    },
    FocusEntry {
        focus: FocusId::new("settings-copy-diagnostics"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::CopyDiagnostics),
        label: "Copy diagnostic details",
    },
    FocusEntry {
        focus: FocusId::new("settings-replay-welcome"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ReplayOnboarding),
        label: "Show welcome again",
    },
    FocusEntry {
        focus: FocusId::new("settings-replay-whats-new"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ReplayWhatsNew),
        label: "Show what's new",
    },
    FocusEntry {
        focus: FocusId::new("settings-recorder-toggle"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleBootRecorder),
        label: "Turn on boot recorder",
    },
    FocusEntry {
        focus: FocusId::new("settings-recorder-start"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::StartRecorderService),
        label: "Start recorder service",
    },
    FocusEntry {
        focus: FocusId::new("settings-recorder-stop"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::StopRecorderService),
        label: "Stop recorder service",
    },
    FocusEntry {
        focus: FocusId::new("settings-recorder-remove"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::RemoveRecorderRegistration),
        label: "Remove recorder registration",
    },
    FocusEntry {
        focus: FocusId::new("settings-recorder-delete-data"),
        page: Page::Settings,
        control: PageControl::Command(PageCommand::DeleteRecorderData),
        label: "Delete recorder data",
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
    FocusEntry {
        focus: settings::SETTINGS_SECTION_PICKER_FOCUS,
        page: Page::Settings,
        control: PageControl::Command(PageCommand::ToggleSettingsSectionMenu),
        label: "Settings section picker",
    },
];

/// Focus entries visible for one Settings section: picker and shared alert
/// acknowledgement always, plus only controls owned by the selected section.
pub fn settings_focus_entries_for(section: settings::SettingsSection) -> Vec<&'static FocusEntry> {
    SETTINGS_FOCUS
        .iter()
        .filter(|entry| match entry.control {
            PageControl::Command(PageCommand::AcknowledgeAlerts) => true,
            PageControl::Command(command) => {
                settings::command_section(command).map_or(true, |owner| owner == section)
            }
            _ => true,
        })
        .collect()
}

pub const ABOUT_FOCUS: [FocusEntry; 5] = [
    FocusEntry {
        focus: about::CHECK_UPDATES_FOCUS,
        page: Page::About,
        control: PageControl::Command(PageCommand::CheckForUpdates),
        label: "Check for updates",
    },
    FocusEntry {
        focus: about::DOWNLOAD_UPDATE_FOCUS,
        page: Page::About,
        control: PageControl::Command(PageCommand::DownloadUpdate),
        label: "Download update",
    },
    FocusEntry {
        focus: about::INSTALL_UPDATE_FOCUS,
        page: Page::About,
        control: PageControl::Command(PageCommand::InstallUpdateAndRestart),
        label: "Install and restart",
    },
    FocusEntry {
        focus: about::RECORDER_MAINTENANCE_FOCUS,
        page: Page::About,
        control: PageControl::Command(PageCommand::JumpSettingsSection(
            settings::SettingsSection::Data,
        )),
        label: "Recorder maintenance",
    },
    FocusEntry {
        focus: about::OPEN_RELEASE_FOCUS,
        page: Page::About,
        control: PageControl::Command(PageCommand::OpenLatestReleasePage),
        label: "View releases",
    },
];

pub const NO_FOCUS: [FocusEntry; 0] = [];

pub const SCHEDULE_FOCUS: [FocusEntry; 4] = [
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
        focus: FocusId::new("page-schedule-add"),
        page: Page::Schedule,
        control: PageControl::Command(PageCommand::AddSchedule),
        label: "Add schedule",
    },
];
pub const USAGE_FOCUS: [FocusEntry; 22] = [
    FocusEntry {
        focus: data_chart::DataChartSection::UsageTimelineApps.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageTimelineApps,
        )),
        label: "Selected day apps chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageTimelineSessions.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageTimelineSessions,
        )),
        label: "Selected day sessions chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageTopApps.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageTopApps,
        )),
        label: "Top apps chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageSessions.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageSessions,
        )),
        label: "Foreground sessions chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageBattery.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageBattery,
        )),
        label: "Battery sessions chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageComparison.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageComparison,
        )),
        label: "Recent comparison chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageDays.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageDays,
        )),
        label: "Recorded days chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageMetrics.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageMetrics,
        )),
        label: "Metric archive chart presentation",
    },
    FocusEntry {
        focus: data_chart::DataChartSection::UsageActivity.focus_id(),
        page: Page::Usage,
        control: PageControl::Command(PageCommand::CycleDataChartMode(
            data_chart::DataChartSection::UsageActivity,
        )),
        label: "Cleanup run log chart presentation",
    },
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
        Page::DiscreteGpu => &[],
        Page::Npu => &NPU_FOCUS[..],
        Page::Storage => &STORAGE_FOCUS[..],
        Page::Battery => &BATTERY_FOCUS[..],
        Page::Network => &NETWORK_FOCUS[..],
        Page::Usage => &USAGE_FOCUS[..],
        Page::Cleanup => &CLEANUP_FOCUS[..],
        Page::Schedule => &SCHEDULE_FOCUS[..],
        Page::Activity => &ACTIVITY_FOCUS[..],
        Page::Settings => &SETTINGS_FOCUS[..],
        Page::About => &ABOUT_FOCUS[..],
    }
}

/// Focus order for one Settings section's visible controls.
pub fn settings_focus_order_for(section: settings::SettingsSection) -> Vec<FocusId> {
    settings_focus_entries_for(section)
        .into_iter()
        .map(|entry| entry.focus)
        .collect()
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

/// Focus id of a page's process search field, when the page has one.
pub fn process_search_focus_id(page: Page) -> Option<FocusId> {
    match page {
        Page::Overview => Some(FocusId::new("page-overview-process-search")),
        Page::Cpu => Some(FocusId::new("page-cpu-process-search")),
        Page::Memory => Some(FocusId::new("page-memory-process-search")),
        Page::Gpu => Some(FocusId::new("page-gpu-process-search")),
        _ => None,
    }
}

/// Focus id of a page's process search Clear action, when the page has one.
pub fn process_search_clear_focus_id(page: Page) -> Option<FocusId> {
    match page {
        Page::Overview => Some(FocusId::new("page-overview-process-search-clear")),
        Page::Cpu => Some(FocusId::new("page-cpu-process-search-clear")),
        Page::Memory => Some(FocusId::new("page-memory-process-search-clear")),
        Page::Gpu => Some(FocusId::new("page-gpu-process-search-clear")),
        _ => None,
    }
}

/// Focus id of a page's range control, when present.
pub fn range_focus_id(page: Page) -> Option<FocusId> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.control == PageControl::Range)
        .map(|entry| entry.focus)
}

/// Focus id of a page's standalone Live button, when present.
pub fn live_focus_id(page: Page) -> Option<FocusId> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.control == PageControl::Command(PageCommand::GoLive))
        .map(|entry| entry.focus)
}

/// Focus id of a page's presentation control, when present.
pub fn presentation_focus_id(page: Page) -> Option<FocusId> {
    focus_entries(page)
        .iter()
        .find(|entry| entry.control == PageControl::Presentation)
        .map(|entry| entry.focus)
}

/// Focus id of a timeline page's chart height decrease button.
pub fn chart_height_decrease_focus_id(page: Page) -> Option<FocusId> {
    let focus = match page {
        Page::Overview => FocusId::new("page-overview-chart-height-decrease"),
        Page::Cpu => FocusId::new("page-cpu-chart-height-decrease"),
        Page::Memory => FocusId::new("page-memory-chart-height-decrease"),
        Page::Gpu => FocusId::new("page-gpu-chart-height-decrease"),
        Page::Npu => FocusId::new("page-npu-chart-height-decrease"),
        Page::Storage => FocusId::new("page-storage-chart-height-decrease"),
        Page::Battery => FocusId::new("page-battery-chart-height-decrease"),
        Page::Network => FocusId::new("page-network-chart-height-decrease"),
        _ => return None,
    };
    Some(focus)
}

/// Focus id of a timeline page's chart height drag handle.
pub fn chart_height_handle_focus_id(page: Page) -> Option<FocusId> {
    let focus = match page {
        Page::Overview => FocusId::new("page-overview-chart-height-handle"),
        Page::Cpu => FocusId::new("page-cpu-chart-height-handle"),
        Page::Memory => FocusId::new("page-memory-chart-height-handle"),
        Page::Gpu => FocusId::new("page-gpu-chart-height-handle"),
        Page::Npu => FocusId::new("page-npu-chart-height-handle"),
        Page::Storage => FocusId::new("page-storage-chart-height-handle"),
        Page::Battery => FocusId::new("page-battery-chart-height-handle"),
        Page::Network => FocusId::new("page-network-chart-height-handle"),
        _ => return None,
    };
    Some(focus)
}

/// Focus id of a timeline page's chart height increase button.
pub fn chart_height_increase_focus_id(page: Page) -> Option<FocusId> {
    let focus = match page {
        Page::Overview => FocusId::new("page-overview-chart-height-increase"),
        Page::Cpu => FocusId::new("page-cpu-chart-height-increase"),
        Page::Memory => FocusId::new("page-memory-chart-height-increase"),
        Page::Gpu => FocusId::new("page-gpu-chart-height-increase"),
        Page::Npu => FocusId::new("page-npu-chart-height-increase"),
        Page::Storage => FocusId::new("page-storage-chart-height-increase"),
        Page::Battery => FocusId::new("page-battery-chart-height-increase"),
        Page::Network => FocusId::new("page-network-chart-height-increase"),
        _ => return None,
    };
    Some(focus)
}

/// Whether a focus id belongs to a timeline page's chart height controls.
pub fn is_chart_height_focus(page: Page, focus: FocusId) -> bool {
    chart_height_decrease_focus_id(page) == Some(focus)
        || chart_height_handle_focus_id(page) == Some(focus)
        || chart_height_increase_focus_id(page) == Some(focus)
}

/// Focus id of a timeline page's Resume chart view control.
pub fn chart_resume_focus_id(page: Page) -> Option<FocusId> {
    let focus = match page {
        Page::Overview => FocusId::new("page-overview-chart-resume"),
        Page::Cpu => FocusId::new("page-cpu-chart-resume"),
        Page::Memory => FocusId::new("page-memory-chart-resume"),
        Page::Gpu => FocusId::new("page-gpu-chart-resume"),
        Page::Npu => FocusId::new("page-npu-chart-resume"),
        Page::Storage => FocusId::new("page-storage-chart-resume"),
        Page::Battery => FocusId::new("page-battery-chart-resume"),
        Page::Network => FocusId::new("page-network-chart-resume"),
        _ => return None,
    };
    Some(focus)
}

/// Whether a focus id belongs to a timeline page's Resume chart view control.
pub fn is_chart_resume_focus(page: Page, focus: FocusId) -> bool {
    chart_resume_focus_id(page) == Some(focus)
}

/// Action produced by activating a focused page control with the keyboard.
pub fn focus_action(page: Page, focus: FocusId, state: &PageViewState) -> Option<Action> {
    let entry = focus_entry(page, focus)?;
    match entry.control {
        PageControl::Range => Some(Action::OpenChartMenu(page, ChartMenuKind::Range)),
        PageControl::Presentation => Some(Action::OpenChartMenu(page, ChartMenuKind::Presentation)),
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

/// Exclusive end of a rolling chart window: one second past the later of the
/// live capture time and the newest stored observation, so the newest sample
/// falls inside the half-open window.
pub fn newest_chart_time(telemetry_captured_at: i64, history: &HistoryStore) -> i64 {
    let newest = history.latest_at().map_or(telemetry_captured_at, |latest| {
        latest.max(telemetry_captured_at)
    });
    newest.saturating_add(1)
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

    /// Active zoom window for this page's chart.
    pub fn zoom(&self) -> ChartWindow {
        self.view.zoom(self.page)
    }

    /// Newest reading time the chart's rolling window ends at.
    pub fn newest_chart_time(&self) -> i64 {
        newest_chart_time(self.telemetry.captured_at, self.history)
    }

    /// Absolute visible window of this page's timeline chart.
    pub fn chart_window(&self) -> HistoryWindow {
        self.view.chart_window(self.page, self.newest_chart_time())
    }

    /// The persisted timeline fill direction under the current settings.
    pub fn chart_fill_direction(&self) -> ChartFillDirection {
        self.shell.settings.chart_fill_direction()
    }

    /// Actual recorded span `[recording start, newest]` when measured history
    /// is showing; `None` for preview data or before tracking started.
    pub fn chart_recorded_span(&self) -> Option<HistoryWindow> {
        if self.shell.preview_data() {
            return None;
        }
        let start = self.history.tracking_started_at()?;
        let newest = self.newest_chart_time();
        if newest > start {
            Some(HistoryWindow::new(start, newest))
        } else {
            None
        }
    }

    /// Chart time window for rendering; preview data keeps its generated span
    /// instead of being placed in a measured window. A partial From-left
    /// recording pins its start at the left edge and leaves unfilled future
    /// blank; From-right keeps the rolling window with the newest sample at the
    /// right edge; inspected windows ignore the fill mode.
    pub fn chart_time_window(&self) -> Option<HistoryWindow> {
        if self.shell.preview_data() {
            Some(self.chart_window())
        } else {
            Some(charts::resolve_fill_window(
                self.chart_window(),
                self.chart_fill_direction(),
                self.is_inspecting(),
                self.chart_recorded_span(),
            ))
        }
    }

    /// Whether this page's chart is frozen at an inspected window.
    pub fn is_inspecting(&self) -> bool {
        self.view.is_inspecting(self.page)
    }

    /// Remembered Live chart window length in seconds.
    pub fn live_window_seconds(&self) -> u32 {
        self.view.live_window_seconds(self.page)
    }

    /// Saved timeline chart height after clamping, in DIPs.
    pub fn chart_height(&self) -> f32 {
        self.view.chart_height()
    }

    pub fn chart_height_handle_focused(&self) -> bool {
        chart_height_handle_focus_id(self.page).map_or(false, |id| Some(id) == self.focused)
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
    let title_text = if context.page == Page::DiscreteGpu {
        context
            .telemetry
            .discrete_gpu
            .primary_name()
            .unwrap_or_else(|| Page::DiscreteGpu.title())
    } else {
        context.page.title()
    };
    canvas.text_display(title_text, title_bounds, brush_ref(&canvas.brushes.ink));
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

/// Bounds and height of the chart range and presentation dropdowns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartControlsLayout {
    pub range: D2D_RECT_F,
    pub live: D2D_RECT_F,
    pub presentation: D2D_RECT_F,
    pub range_label: D2D_RECT_F,
    pub presentation_label: D2D_RECT_F,
    pub height: f32,
}

/// Lays out the time-range dropdown, standalone Live button and presentation
/// dropdown above a chart, stacking them when the width cannot fit them.
pub fn chart_controls_layout(width: f32, y: f32) -> ChartControlsLayout {
    let width = width.max(0.0);
    let scale = charts::text_scale_factor().clamp(0.8, 2.0);
    let range_label_w = (64.0 * scale).max(48.0);
    let presentation_label_w = (74.0 * scale).max(58.0);
    let range_field_w = (130.0 * scale).max(104.0);
    let live_w = (88.0 * scale).max(92.0);
    let presentation_field_w = (112.0 * scale).max(92.0);
    let label_gap = SPACE_1;
    let group_gap = SPACE_3;
    let total = range_label_w
        + label_gap
        + range_field_w
        + label_gap
        + live_w
        + group_gap
        + presentation_label_w
        + label_gap
        + presentation_field_w;
    if width >= total {
        let mut x = 0.0;
        let range_label = rect(x, y, x + range_label_w, y + CONTROL_HEIGHT);
        x += range_label_w + label_gap;
        let range = rect(x, y, x + range_field_w, y + CONTROL_HEIGHT);
        x += range_field_w + label_gap;
        let live = rect(x, y, x + live_w, y + CONTROL_HEIGHT);
        x += live_w + group_gap;
        let presentation_label = rect(x, y, x + presentation_label_w, y + CONTROL_HEIGHT);
        x += presentation_label_w + label_gap;
        let presentation = rect(
            x,
            y,
            (x + presentation_field_w).min(width),
            y + CONTROL_HEIGHT,
        );
        ChartControlsLayout {
            range,
            live,
            presentation,
            range_label,
            presentation_label,
            height: CONTROL_HEIGHT,
        }
    } else {
        let label_cap = (width * 0.38).max(0.0);
        let range_label_w = range_label_w.min(label_cap);
        let presentation_label_w = presentation_label_w.min(label_cap);
        let range_label = rect(0.0, y, range_label_w, y + CONTROL_HEIGHT);
        let range_left = (range_label.right + label_gap).min(width);
        let live_left = (width - live_w).max(range_left);
        let range = rect(
            range_left,
            y,
            (live_left - SPACE_2).max(range_left),
            y + CONTROL_HEIGHT,
        );
        let live = rect(live_left, y, width, y + CONTROL_HEIGHT);
        let presentation_top = y + CONTROL_HEIGHT + SPACE_2;
        let presentation_label = rect(
            0.0,
            presentation_top,
            presentation_label_w,
            presentation_top + CONTROL_HEIGHT,
        );
        let presentation_left = (presentation_label.right + label_gap).min(width);
        let presentation = rect(
            presentation_left,
            presentation_top,
            width,
            presentation_top + CONTROL_HEIGHT,
        );
        ChartControlsLayout {
            range,
            live,
            presentation,
            range_label,
            presentation_label,
            height: CONTROL_HEIGHT * 2.0 + SPACE_2,
        }
    }
}

/// Bounds of one timeline chart's resize strip in content space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartResizeLayout {
    pub bounds: D2D_RECT_F,
    pub resume: D2D_RECT_F,
    pub decrease: D2D_RECT_F,
    pub handle: D2D_RECT_F,
    pub increase: D2D_RECT_F,
}

/// Lays out the compact decrease/handle/increase controls below a chart card.
pub fn chart_resize_layout(width: f32, chart_bottom: f32) -> ChartResizeLayout {
    let width = width.max(0.0);
    let top = chart_bottom + CHART_RESIZE_GAP;
    let bottom = top + CHART_RESIZE_BAR_HEIGHT;
    let bounds = rect(0.0, top, width, bottom);
    let gap = if width
        >= CHART_RESIZE_BUTTON_SIZE * 2.0
            + CHART_RESIZE_CONTROL_GAP * 2.0
            + CHART_RESIZE_HANDLE_MIN_WIDTH
    {
        CHART_RESIZE_CONTROL_GAP
    } else {
        0.0
    };
    let button = if width >= CHART_RESIZE_BUTTON_SIZE * 2.0 + gap * 2.0 {
        CHART_RESIZE_BUTTON_SIZE
    } else {
        ((width - gap * 2.0) / 2.0).clamp(0.0, CHART_RESIZE_BUTTON_SIZE)
    };
    let fixed = button * 2.0 + gap * 2.0;
    let handle_width = (width - fixed).clamp(0.0, CHART_RESIZE_HANDLE_MAX_WIDTH);
    let total = fixed + handle_width;
    let left = ((width - total) * 0.5).max(0.0);
    let button_top = top + (CHART_RESIZE_BAR_HEIGHT - button) * 0.5;
    let decrease = rect(left, button_top, left + button, button_top + button);
    let handle_left = decrease.right + gap;
    let handle = rect(handle_left, top, handle_left + handle_width, bottom);
    let increase_left = handle.right + gap;
    let increase = rect(
        increase_left,
        button_top,
        increase_left + button,
        button_top + button,
    );
    let left_space = (left - gap - SPACE_1).max(0.0);
    let resume_width = left_space.min(96.0);
    let resume = if resume_width >= 24.0 {
        rect(
            SPACE_1,
            button_top,
            SPACE_1 + resume_width,
            button_top + button,
        )
    } else {
        rect(left, top, left, top)
    };
    ChartResizeLayout {
        bounds,
        resume,
        decrease,
        handle,
        increase,
    }
}

/// Hit regions for one timeline chart's resize controls, clipped to the viewport.
pub fn chart_resize_hits(
    page: Page,
    context: &PageContext<'_>,
    resize: &ChartResizeLayout,
) -> Vec<HitRegion> {
    let height = context.chart_height();
    let mut hits = Vec::new();
    let decrease_enabled = height > CHART_CARD_MIN_HEIGHT;
    let increase_enabled = height < CHART_CARD_MAX_HEIGHT;
    command_hit(
        &mut hits,
        context,
        resize.decrease,
        Action::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        chart_height_decrease_focus_id(page),
        decrease_enabled,
    );
    add_hit(
        &mut hits,
        context,
        resize.handle,
        Action::Command(PageCommand::ResetChartHeight),
        chart_height_handle_focus_id(page),
    );
    command_hit(
        &mut hits,
        context,
        resize.increase,
        Action::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        chart_height_increase_focus_id(page),
        increase_enabled,
    );
    if context.is_inspecting() && width(resize.resume) > 0.0 {
        add_hit(
            &mut hits,
            context,
            resize.resume,
            Action::Command(PageCommand::ResumeChartView),
            chart_resume_focus_id(page),
        );
    }
    hits
}

/// Paints one timeline chart's compact resize controls.
pub fn draw_chart_resize_controls(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    resize: &ChartResizeLayout,
) {
    let chart_height = context.chart_height();
    let decrease_enabled = chart_height > CHART_CARD_MIN_HEIGHT;
    let increase_enabled = chart_height < CHART_CARD_MAX_HEIGHT;
    let decrease_action = Action::Command(PageCommand::AdjustChartHeight(
        -(CHART_HEIGHT_STEP_DIP as i32),
    ));
    let increase_action =
        Action::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32));
    let handle_action = Action::Command(PageCommand::ResetChartHeight);
    let decrease_bounds = screen_rect(context.viewport, resize.decrease, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        decrease_bounds,
        Icon::Minus,
        ButtonKind::Ghost,
        decrease_action,
        chart_height_decrease_focus_id(context.page),
        decrease_enabled,
    );
    let increase_bounds = screen_rect(context.viewport, resize.increase, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        increase_bounds,
        Icon::Plus,
        ButtonKind::Ghost,
        increase_action,
        chart_height_increase_focus_id(context.page),
        increase_enabled,
    );
    if context.is_inspecting() && width(resize.resume) > 0.0 {
        let resume_bounds = screen_rect(context.viewport, resize.resume, context.scroll_offset);
        paint_button_feedback(
            canvas,
            context,
            resume_bounds,
            "Resume",
            ButtonKind::Secondary,
            Action::Command(PageCommand::ResumeChartView),
            chart_resume_focus_id(context.page),
            true,
        );
    }
    let handle_bounds = screen_rect(context.viewport, resize.handle, context.scroll_offset);
    if width(handle_bounds) <= 0.0 || height(handle_bounds) <= 0.0 {
        return;
    }
    let center_x = (handle_bounds.left + handle_bounds.right) * 0.5;
    let center_y = (handle_bounds.top + handle_bounds.bottom) * 0.5;
    let pill_half = (width(handle_bounds) * 0.22).clamp(14.0, 28.0);
    let pill = rect(
        center_x - pill_half,
        center_y - 2.0,
        center_x + pill_half,
        center_y + 2.0,
    );
    let pill_brush = if context.hover == Some(handle_action) {
        brush_ref(&canvas.brushes.muted)
    } else {
        brush_ref(&canvas.brushes.border_strong)
    };
    canvas.fill_round(pill, 2.0, pill_brush);
    if context.chart_height_handle_focused() {
        canvas.focus_ring(handle_bounds, RADIUS_SMALL);
    }
}

/// Field hit regions for the chart selector dropdowns, clipped to the viewport.
pub fn control_hits(
    page: Page,
    viewport: D2D_RECT_F,
    scroll_offset: f32,
    controls: &ChartControlsLayout,
) -> Vec<HitRegion> {
    let mut hits = Vec::new();
    let range_screen = screen_rect(viewport, controls.range, scroll_offset);
    if let Some(bounds) = clip_rect(range_screen, viewport) {
        hits.push(HitRegion {
            bounds,
            action: Action::OpenChartMenu(page, ChartMenuKind::Range),
            focus: range_focus_id(page),
        });
    }
    let live_screen = screen_rect(viewport, controls.live, scroll_offset);
    if let Some(bounds) = clip_rect(live_screen, viewport) {
        if let Some(focus) = live_focus_id(page) {
            hits.push(HitRegion {
                bounds,
                action: Action::Command(PageCommand::GoLive),
                focus: Some(focus),
            });
        }
    }
    let presentation_screen = screen_rect(viewport, controls.presentation, scroll_offset);
    if let Some(bounds) = clip_rect(presentation_screen, viewport) {
        hits.push(HitRegion {
            bounds,
            action: Action::OpenChartMenu(page, ChartMenuKind::Presentation),
            focus: presentation_focus_id(page),
        });
    }
    hits
}

/// Paints the time-range and presentation dropdown fields.
pub fn draw_chart_controls(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    controls: &ChartControlsLayout,
) {
    let range_label = screen_rect(
        context.viewport,
        controls.range_label,
        context.scroll_offset,
    );
    let range_label_text = charts::fit_text("Time range", width(range_label), TYPE_SMALL);
    let _ = canvas.text(
        &range_label_text,
        range_label,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.muted),
    );
    let range_bounds = screen_rect(context.viewport, controls.range, context.scroll_offset);
    let menu = context.shell.chart_menu();
    let range_open =
        menu.is_some_and(|menu| menu.page == context.page && menu.kind == ChartMenuKind::Range);
    let range_hover =
        context.hover == Some(Action::OpenChartMenu(context.page, ChartMenuKind::Range));
    let range_text = range_selector_label(context.range(), context.live_window_seconds());
    canvas.dropdown_field(
        range_bounds,
        &range_text,
        range_open,
        range_hover,
        context.focused == range_focus_id(context.page),
    );
    let live_active = context.range() == Range::Live && !context.is_inspecting();
    draw_command_button_icon(
        canvas,
        context,
        controls.live,
        Icon::Play,
        if live_active { "Live" } else { "Go live" },
        if live_active {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        },
        Action::Command(PageCommand::GoLive),
        live_focus_id(context.page),
        true,
    );
    let presentation_label = screen_rect(
        context.viewport,
        controls.presentation_label,
        context.scroll_offset,
    );
    let presentation_label_text =
        charts::fit_text("Presentation", width(presentation_label), TYPE_SMALL);
    let _ = canvas.text(
        &presentation_label_text,
        presentation_label,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.muted),
    );
    let presentation_bounds = screen_rect(
        context.viewport,
        controls.presentation,
        context.scroll_offset,
    );
    let presentation_open = menu
        .is_some_and(|menu| menu.page == context.page && menu.kind == ChartMenuKind::Presentation);
    let presentation_hover = context.hover
        == Some(Action::OpenChartMenu(
            context.page,
            ChartMenuKind::Presentation,
        ));
    let presentation_text = presentation_selector_label(context.presentation());
    canvas.dropdown_field(
        presentation_bounds,
        presentation_text,
        presentation_open,
        presentation_hover,
        context.focused == presentation_focus_id(context.page),
    );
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
    let combo_styles = context.view.combo_layer_styles(context.page);
    let mut styled_input = *input;
    styled_input.combo_styles = &combo_styles;
    draw_chart_controls(canvas, context, controls);
    let resize = chart_resize_layout(
        (chart_world.right - chart_world.left).max(0.0),
        chart_world.bottom,
    );
    draw_chart_resize_controls(canvas, context, &resize);
    draw_chart_plot(canvas, context, card_index, chart_world, &styled_input);
}

/// Paints one chart card with its own series, unit and Combo styles. Callers
/// paint the shared controls and resize strip once for the page.
pub fn draw_chart_plot(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_index: usize,
    chart_world: D2D_RECT_F,
    input: &ChartInput<'_>,
) {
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
    let window = ChartWindow::FULL;
    let hover = context.mouse.and_then(|(x, y)| {
        let show_legend = input.series.len() > 1 && input.presentation.uses_legend();
        let show_axes = input.presentation.uses_axes();
        let layout = charts::chart_layout(chart_bounds, show_legend, show_axes);
        charts::hit_test_windowed(input, layout.plot, x, y, window)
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
        charts::draw_chart_with_hover_at_window(
            canvas,
            chart_bounds,
            input,
            motion,
            hover.as_ref(),
            hover_alpha,
            context.mouse,
            donut_hover,
            window,
        );
        Ok(())
    });
}

/// Whether a route has one of the eight shared timeline charts.
pub fn has_timeline_chart(page: Page) -> bool {
    matches!(
        page,
        Page::Overview
            | Page::Cpu
            | Page::Memory
            | Page::Gpu
            | Page::Npu
            | Page::Storage
            | Page::Battery
            | Page::Network
    )
}

/// Content-space bounds of every timeline chart card on the active page.
/// Overview stacks two plots; every other timeline page has one.
pub fn timeline_chart_bounds(context: &PageContext<'_>) -> Vec<D2D_RECT_F> {
    match context.page {
        Page::Overview => {
            let measured = overview::layout(context);
            vec![measured.chart, measured.network_chart]
        }
        Page::Cpu => vec![cpu::layout(context).chart],
        Page::Memory => vec![memory::layout(context).chart],
        Page::Gpu => vec![gpu::layout(context).chart],
        Page::Npu => vec![npu::layout(context).chart],
        Page::Storage => vec![storage::layout(context).chart],
        Page::Battery => vec![battery::layout(context).chart],
        Page::Network => vec![network::layout(context).chart],
        _ => Vec::new(),
    }
}

/// Content-space bounds of the active page's main chart card, for host wheel,
/// keyboard and double-click zoom gestures. Pages without a chart return `None`.
pub fn main_chart_bounds(context: &PageContext<'_>) -> Option<D2D_RECT_F> {
    timeline_chart_bounds(context).into_iter().next()
}

/// Content-space bounds of one timeline chart control, used to scroll a
/// keyboard-focused control into view. Non-chart controls return `None`.
pub fn chart_control_bounds(context: &PageContext<'_>, focus: FocusId) -> Option<D2D_RECT_F> {
    let page = context.page;
    if !has_timeline_chart(page) {
        return None;
    }
    let chart = main_chart_bounds(context)?;
    let card_width = (chart.right - chart.left).max(0.0);
    if range_focus_id(page) == Some(focus)
        || live_focus_id(page) == Some(focus)
        || presentation_focus_id(page) == Some(focus)
    {
        let height = chart_controls_layout(card_width, 0.0).height;
        let controls = chart_controls_layout(card_width, (chart.top - SPACE_2 - height).max(0.0));
        return Some(if range_focus_id(page) == Some(focus) {
            controls.range
        } else if live_focus_id(page) == Some(focus) {
            controls.live
        } else {
            controls.presentation
        });
    }
    let resize = if page == Page::Overview {
        overview::layout(context).resize
    } else {
        chart_resize_layout(card_width, chart.bottom)
    };
    if chart_height_decrease_focus_id(page) == Some(focus) {
        Some(resize.decrease)
    } else if chart_height_handle_focus_id(page) == Some(focus) {
        Some(resize.handle)
    } else if chart_height_increase_focus_id(page) == Some(focus) {
        Some(resize.increase)
    } else if chart_resume_focus_id(page) == Some(focus) {
        Some(resize.resume)
    } else {
        None
    }
}

/// Painted bar bucket under a timeline chart point, using the page's shared
/// series plan and presentation styles. Non-bar presentations return None.
pub fn chart_bar_bucket_at(context: &PageContext<'_>, x: f32, y: f32) -> Option<ChartBucketMeta> {
    if !has_timeline_chart(context.page) || context.shell.preview_data() {
        return None;
    }
    let presentation = context.presentation();
    if !presentation.uses_axes() {
        return None;
    }
    let combo_styles = context.view.combo_layer_styles(context.page);
    if context.page == Page::Overview {
        let measured = overview::layout(context);
        let card_of =
            |world: D2D_RECT_F| screen_rect(context.viewport, world, context.scroll_offset);
        let inside = |card: D2D_RECT_F| {
            x >= card.left && x <= card.right && y >= card.top && y <= card.bottom
        };
        let system_card = card_of(measured.chart);
        let network_card = card_of(measured.network_chart);
        let (card, unit, series_range, style_range) = if inside(system_card) {
            (
                system_card,
                MetricUnit::Percent,
                0..2,
                &combo_styles[..2.min(combo_styles.len())],
            )
        } else if inside(network_card) {
            let split = 2.min(combo_styles.len());
            (
                network_card,
                MetricUnit::BytesPerSecond,
                2..4,
                &combo_styles[split..],
            )
        } else {
            return None;
        };
        let timeline = timeline_chart_for_metrics(context, &OVERVIEW_TIMELINE_METRICS);
        let series_start = series_range.start.min(timeline.series.len());
        let series_end = series_range.end.min(timeline.series.len());
        let bucket_start = series_range.start.min(timeline.buckets.len());
        let bucket_end = series_range.end.min(timeline.buckets.len());
        let series = &timeline.series[series_start..series_end];
        let buckets = &timeline.buckets[bucket_start..bucket_end];
        let input = ChartInput {
            title: "",
            unit,
            range: context.range(),
            series,
            labels: &[],
            colors: &[],
            presentation,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: context.chart_time_window(),
            combo_styles: style_range,
            buckets,
            inspecting: context.is_inspecting(),
            recorded_span: context.chart_recorded_span(),
        };
        let show_legend = series.len() > 1 && presentation.uses_legend();
        let layout = charts::chart_layout(card, show_legend, presentation.uses_axes());
        return charts::bar_bucket_at(&input, layout.plot, x, y);
    }
    let metrics = timeline_metrics_for_page(context.page)?;
    let timeline = timeline_chart_for_metrics(context, metrics);
    let unit = metrics
        .first()
        .map(|entry| entry.1)
        .unwrap_or(MetricUnit::Percent);
    let input = ChartInput {
        title: "",
        unit,
        range: context.range(),
        series: &timeline.series,
        labels: &[],
        colors: &[],
        presentation,
        baseline: 0.0,
        full_scale: None,
        unavailable_reason: None,
        composition: false,
        time_window: context.chart_time_window(),
        combo_styles: &combo_styles,
        buckets: &timeline.buckets,
        inspecting: context.is_inspecting(),
        recorded_span: context.chart_recorded_span(),
    };
    let world = main_chart_bounds(context)?;
    let card = screen_rect(context.viewport, world, context.scroll_offset);
    let show_legend = timeline.series.len() > 1 && presentation.uses_legend();
    let layout = charts::chart_layout(card, show_legend, presentation.uses_axes());
    charts::bar_bucket_at(&input, layout.plot, x, y)
}

/// Accessibility description of a frozen inspected timeline window.
pub fn chart_inspection_text(page: Page, view: &PageViewState, newest_at: i64) -> Option<String> {
    if !view.is_inspecting(page) {
        return None;
    }
    let window = view.chart_window(page, newest_at);
    let interval = charts::format_bucket_interval_label(
        window.start,
        window.end,
        Some(window.duration_seconds()),
    );
    Some(format!("Inspecting {interval}"))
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
        canvas.button_icon(bounds, icon, label, kind, visual);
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
    let max_chars = charts::chars_for_width(width(bounds), TYPE_SMALL * 0.55).max(8);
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
    let surface = rect(
        bounds.left,
        bounds.top + 2.0,
        bounds.right,
        bounds.bottom - 2.0,
    );
    canvas.nested_row(surface, false, false);
    let content = rect(
        surface.left + SPACE_3,
        bounds.top + 2.0,
        (surface.right - SPACE_3).max(surface.left + SPACE_3),
        bounds.bottom - 2.0,
    );
    let label_width = (width(content) * 0.30)
        .clamp(72.0, 170.0)
        .min(width(content));
    let value_width = (width(content) * 0.22)
        .clamp(56.0, 110.0)
        .min((width(content) - label_width).max(0.0));
    let label_bounds = rect(
        content.left,
        content.top,
        content.left + label_width,
        content.bottom,
    );
    let value_bounds = rect(
        content.right - value_width,
        content.top,
        content.right,
        content.bottom,
    );
    let text_top = content.top + ((height(content) - 16.0) * 0.5).max(0.0);
    let line_bounds =
        |left: f32, right: f32| rect(left, text_top, right, (text_top + 16.0).min(content.bottom));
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
        .max(content.left);
    let track_right = (value_bounds.left - SPACE_2).max(track_left);
    let center_y = content.top + height(content) * 0.5;
    let track_height = 8.0_f32.min(height(content)).max(2.0);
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
    pub search_field: D2D_RECT_F,
    pub clear_search: D2D_RECT_F,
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

/// One process row action icon button in content-space bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessActionButton {
    pub bounds: D2D_RECT_F,
    /// The command the button requests; `None` when no PID exists (grouped rows).
    pub command: Option<PageCommand>,
    pub label: &'static str,
    pub icon: Icon,
    pub enabled: bool,
}

/// Measures a display-only process table card for `rows` entries.
pub fn process_table_layout(width: f32, y: f32, rows: usize) -> ProcessTableLayout {
    process_table_layout_for(width, y, rows, false)
}

/// Measures a process table that offers compact row actions and search.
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
    let search_inline = inner_width >= PROCESS_SEARCH_INLINE_MIN_WIDTH;
    let (title, search_field, clear_search, header_top) = if search_inline {
        let clear_width = PROCESS_SEARCH_CLEAR_WIDTH.min(inner_width).max(0.0);
        let gap = SPACE_1;
        let max_field =
            (inner_width - PROCESS_SEARCH_TITLE_MIN_WIDTH - SPACE_2 - gap - clear_width).max(0.0);
        let field_width = (inner_width * 0.34)
            .clamp(
                PROCESS_SEARCH_FIELD_MIN_WIDTH,
                PROCESS_SEARCH_FIELD_MAX_WIDTH,
            )
            .min(max_field);
        let group_width = field_width + gap + clear_width;
        let group_left = (inner_right - group_width).max(inner_left);
        let search_field = rect(
            group_left,
            title_top,
            group_left + field_width,
            title_top + PROCESS_SEARCH_HEIGHT,
        );
        let clear_search = rect(
            (search_field.right + gap).min(inner_right),
            title_top,
            inner_right,
            title_top + PROCESS_SEARCH_HEIGHT,
        );
        let title = rect(
            inner_left,
            title_top,
            (search_field.left - SPACE_2).max(inner_left),
            title_top + 22.0,
        );
        (
            title,
            search_field,
            clear_search,
            title_top + PROCESS_SEARCH_HEIGHT,
        )
    } else {
        let title_bottom = title_top + 22.0;
        let title = rect(inner_left, title_top, inner_right, title_bottom);
        let search_top = title_bottom + SPACE_2;
        let gap = SPACE_1;
        let clear_width = PROCESS_SEARCH_CLEAR_WIDTH.min(inner_width).max(0.0);
        let field_width = (inner_width - gap - clear_width).max(0.0);
        let search_field = rect(
            inner_left,
            search_top,
            inner_left + field_width,
            search_top + PROCESS_SEARCH_HEIGHT,
        );
        let clear_search = rect(
            (search_field.right + gap).min(inner_right),
            search_top,
            inner_right,
            search_top + PROCESS_SEARCH_HEIGHT,
        );
        (
            title,
            search_field,
            clear_search,
            search_top + PROCESS_SEARCH_HEIGHT,
        )
    };
    let column_top = header_top + SPACE_2;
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
        search_field,
        clear_search,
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

/// Whether a process row is on the user's protected list. The host enforces
/// this again before every action; the UI mutes and disables that row's actions.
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

/// The three compact action icon buttons for one process row. Every row,
/// including grouped and user-protected rows, shows all three; only actions
/// the fail-closed mask allows (and a unique PID) are enabled. Disabled
/// buttons stay visible but muted and carry no hit region.
pub fn process_action_buttons(
    action_mode: ProcessActionMode,
    row_bounds: D2D_RECT_F,
    entry: &ProcessReading,
    user_protected: bool,
) -> Vec<ProcessActionButton> {
    if action_mode == ProcessActionMode::DisplayOnly {
        return Vec::new();
    }
    let pid = entry.pid;
    let row_allowed = pid.is_some() && !user_protected;
    let protect_label = if user_protected {
        "Unprotect"
    } else {
        "Protect"
    };
    let specs: [(&'static str, Icon, Option<PageCommand>, bool); PROCESS_ACTION_COUNT] = [
        (
            protect_label,
            Icon::Shield,
            pid.map(PageCommand::ToggleProcessProtection),
            pid.is_some(),
        ),
        (
            "Start",
            Icon::Play,
            pid.map(PageCommand::StartProcess),
            entry.actions.start,
        ),
        (
            "Stop",
            Icon::Stop,
            pid.map(PageCommand::StopProcess),
            entry.actions.stop,
        ),
        (
            "Restart",
            Icon::Restart,
            pid.map(PageCommand::RestartProcess),
            entry.actions.restart,
        ),
        (
            "Restart Explorer",
            Icon::RestartExplorer,
            Some(PageCommand::RestartExplorer),
            entry.actions.restart_explorer,
        ),
    ];
    let gap = PROCESS_ACTION_BUTTON_GAP;
    let available = width(row_bounds).max(0.0);
    let max_size = ((available - gap * (specs.len() as f32 - 1.0)) / specs.len() as f32).max(0.0);
    let size = PROCESS_ACTION_BUTTON_SIZE
        .min(max_size)
        .min(height(row_bounds).max(0.0));
    let total = size * specs.len() as f32 + gap * (specs.len() as f32 - 1.0);
    let left = (row_bounds.right - total).max(row_bounds.left);
    let desired_top = match action_mode {
        ProcessActionMode::Stacked => row_bounds.bottom - SPACE_1 - size,
        _ => row_bounds.top + (height(row_bounds) - size) * 0.5,
    };
    let top = desired_top
        .clamp(
            row_bounds.top,
            (row_bounds.bottom - size).max(row_bounds.top),
        )
        .min(row_bounds.bottom);
    let bottom = (top + size).min(row_bounds.bottom);
    let mut buttons = Vec::with_capacity(specs.len());
    let mut cursor = left;
    for (index, (label, icon, command, allowed)) in specs.into_iter().enumerate() {
        let button_left = cursor.min(row_bounds.right);
        let button_right = (cursor + size).min(row_bounds.right);
        buttons.push(ProcessActionButton {
            bounds: rect(button_left, top, button_right, bottom),
            command,
            label,
            icon,
            enabled: command.is_some() && allowed && (index == 0 || row_allowed),
        });
        cursor += size
            + if index + 1 < PROCESS_ACTION_COUNT {
                gap
            } else {
                0.0
            };
    }
    buttons
}

/// Whether a process row matches a process-table search query. Blank queries
/// match everything; otherwise the trimmed query is compared case-insensitively
/// against the process name, its PID text and the executable path when present.
pub fn process_matches_search(entry: &ProcessReading, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    if entry.name.to_lowercase().contains(&needle) {
        return true;
    }
    if entry
        .pid
        .is_some_and(|pid| pid.to_string().contains(&needle))
    {
        return true;
    }
    if entry
        .identity
        .as_ref()
        .is_some_and(|identity| identity.executable_path.to_lowercase().contains(&needle))
    {
        return true;
    }
    false
}

/// Rows left after applying the current page's process search query.
pub fn visible_process_count(context: &PageContext<'_>, entries: &[ProcessReading]) -> usize {
    let query = context.shell.process_search_query(context.page);
    entries
        .iter()
        .filter(|entry| process_matches_search(entry, &query))
        .count()
}

/// Row bounds that select a process without overlapping its action icons.
pub fn process_row_select_bounds(
    action_mode: ProcessActionMode,
    row_bounds: D2D_RECT_F,
    buttons: &[ProcessActionButton],
) -> D2D_RECT_F {
    let text = process_row_text_bounds(action_mode, row_bounds);
    if action_mode == ProcessActionMode::Stacked {
        if let Some(button_top) = buttons
            .iter()
            .map(|button| button.bounds.top)
            .fold(None, |lowest: Option<f32>, top| {
                Some(lowest.map_or(top, |current| current.min(top)))
            })
        {
            let bottom = (button_top - SPACE_1).clamp(text.top, text.bottom);
            return rect(text.left, text.top, text.right, bottom);
        }
    }
    text
}

/// Whether the pointer is over a row and not over one of its enabled action
/// icon buttons. Hovering an enabled button leaves it to the button feedback.
pub fn process_row_hovered(
    row_screen: D2D_RECT_F,
    viewport: D2D_RECT_F,
    mouse: Option<(f32, f32)>,
    enabled_action_screens: &[D2D_RECT_F],
) -> bool {
    mouse.is_some_and(|(x, y)| {
        contains(viewport, x, y)
            && contains(row_screen, x, y)
            && !enabled_action_screens
                .iter()
                .any(|bounds| contains(*bounds, x, y))
    })
}

/// Primary and secondary process sort keys for one page emphasis.
pub fn process_sort_keys(emphasis: ProcessEmphasis) -> (ProcessSortKey, ProcessSortKey) {
    match emphasis {
        ProcessEmphasis::Cpu => (ProcessSortKey::Cpu, ProcessSortKey::Memory),
        ProcessEmphasis::Memory => (ProcessSortKey::Memory, ProcessSortKey::Cpu),
        ProcessEmphasis::Gpu => (ProcessSortKey::Gpu, ProcessSortKey::Cpu),
    }
}

/// Adds the shared process table search, sort header, row selection and
/// enabled action hit regions for the current page.
pub fn process_table_hits(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    layout: &ProcessTableLayout,
    entries: &[ProcessReading],
    emphasis: ProcessEmphasis,
) {
    add_hit(
        hits,
        context,
        layout.search_field,
        Action::Command(PageCommand::BeginProcessSearchEdit),
        process_search_focus_id(context.page),
    );
    add_hit(
        hits,
        context,
        layout.clear_search,
        Action::Command(PageCommand::ClearProcessSearch),
        process_search_clear_focus_id(context.page),
    );
    let ordered = ordered_processes(context, entries);
    for (entry, row) in ordered.iter().zip(layout.rows.iter()) {
        let protected = process_entry_is_user_protected(context, entry);
        let buttons = process_action_buttons(layout.action_mode, *row, entry, protected);
        for button in buttons.iter().filter(|button| button.enabled) {
            if let Some(command) = button.command {
                add_hit(hits, context, button.bounds, Action::Command(command), None);
            }
        }
        if let Some(pid) = entry.pid {
            add_hit(
                hits,
                context,
                process_row_select_bounds(layout.action_mode, *row, &buttons),
                Action::Command(PageCommand::SelectProcess(pid)),
                None,
            );
        }
    }
    let header_text = process_row_text_bounds(layout.action_mode, layout.column_header);
    let (header_name, header_pid, header_primary, header_secondary) = process_columns(header_text);
    let (primary_key, secondary_key) = process_sort_keys(emphasis);
    for (bounds, key) in [
        (header_name, ProcessSortKey::Name),
        (header_pid, ProcessSortKey::Pid),
        (header_primary, primary_key),
        (header_secondary, secondary_key),
    ] {
        add_hit(
            hits,
            context,
            bounds,
            Action::Command(PageCommand::SortProcesses(key)),
            None,
        );
    }
}

/// Unclipped process-search control bounds for the accessibility tree are not
/// needed: process search stays reachable by pointer, and keyboard tabbing
/// visits only controls that the current page can show.
fn compare_processes(
    left: &ProcessReading,
    right: &ProcessReading,
    sort: ProcessSort,
) -> std::cmp::Ordering {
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
}

/// Sorts process readings by a real column with a stable name/PID tie-break.
pub fn sorted_processes<'a>(
    entries: &'a [ProcessReading],
    sort: ProcessSort,
) -> Vec<&'a ProcessReading> {
    let mut list: Vec<&ProcessReading> = entries.iter().collect();
    list.sort_by(|left, right| compare_processes(left, right, sort));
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

/// Applies the page's process search filter and chosen sort while keeping
/// hovered/selected row positions pinned by the shell's snapshot order until
/// the interaction ends.
pub fn ordered_processes<'a>(
    context: &PageContext<'_>,
    entries: &'a [ProcessReading],
) -> Vec<&'a ProcessReading> {
    let query = context.shell.process_search_query(context.page);
    let sort = context.shell.process_sort();
    let mut sorted: Vec<&ProcessReading> = entries
        .iter()
        .filter(|entry| process_matches_search(entry, &query))
        .collect();
    sorted.sort_by(|left, right| compare_processes(left, right, sort));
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
            placed[index] = Some(*entry);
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
    let query = context.shell.process_search_query(context.page);
    let editing = context.shell.process_search_editing();
    let search_bounds = screen_rect(context.viewport, layout.search_field, context.scroll_offset);
    if width(search_bounds) > 0.0 && height(search_bounds) > 0.0 {
        canvas.field_surface(search_bounds, editing, false, RADIUS_CONTROL, 1.0);
        if editing
            || process_search_focus_id(context.page).map_or(false, |id| Some(id) == context.focused)
        {
            canvas.focus_ring(search_bounds, RADIUS_CONTROL);
        }
        let text_bounds = rect(
            search_bounds.left + SPACE_2,
            search_bounds.top,
            (search_bounds.right - SPACE_2).max(search_bounds.left + SPACE_2),
            search_bounds.bottom,
        );
        let (text, brush) = if query.is_empty() && !editing {
            (
                charts::fit_text("Search by name or PID", width(text_bounds), TYPE_SMALL),
                brush_ref(&canvas.brushes.muted),
            )
        } else {
            (
                charts::fit_text(&query, width(text_bounds), TYPE_SMALL),
                brush_ref(&canvas.brushes.ink),
            )
        };
        let _ = canvas.text(
            &text,
            text_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush,
        );
    }
    let clear_bounds = screen_rect(context.viewport, layout.clear_search, context.scroll_offset);
    if width(clear_bounds) > 0.0 && height(clear_bounds) > 0.0 {
        paint_button_feedback(
            canvas,
            context,
            clear_bounds,
            "Clear",
            ButtonKind::Secondary,
            Action::Command(PageCommand::ClearProcessSearch),
            process_search_clear_focus_id(context.page),
            true,
        );
    }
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
    let (primary_key, secondary_key) = process_sort_keys(emphasis);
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
        let search_active = !query.trim().is_empty();
        let message = match unavailable_reason {
            Some(reason) if !reason.trim().is_empty() => format!("Unavailable: {reason}"),
            _ if search_active => "No matching processes.".to_string(),
            _ => "No process readings.".to_string(),
        };
        let inner = inset(message_bounds, SPACE_3, SPACE_2);
        draw_message(canvas, inner, &message, unavailable_reason.is_some());
        return;
    }
    for (entry, row) in entries.iter().zip(layout.rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        let protected = process_entry_is_user_protected(context, entry);
        let buttons = process_action_buttons(layout.action_mode, *row, entry, protected);
        let enabled_action_screens: Vec<D2D_RECT_F> = buttons
            .iter()
            .filter(|button| button.enabled)
            .map(|button| screen_rect(context.viewport, button.bounds, context.scroll_offset))
            .collect();
        let hovered = process_row_hovered(
            row_bounds,
            context.viewport,
            context.mouse,
            &enabled_action_screens,
        );
        let selected = entry.pid.is_some_and(|pid| {
            context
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
                })
        });
        if hovered || selected {
            canvas.choice_tile(
                row_bounds,
                selected,
                hovered && !selected,
                false,
                RADIUS_CONTROL,
                1.0,
            );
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
        for button in buttons {
            let bounds = screen_rect(context.viewport, button.bounds, context.scroll_offset);
            if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
                continue;
            }
            let command = button.command.unwrap_or(PageCommand::RestartExplorer);
            let kind = match button.command {
                Some(PageCommand::StopProcess(_)) => ButtonKind::Danger,
                _ => ButtonKind::Secondary,
            };
            paint_icon_button_feedback(
                canvas,
                context,
                bounds,
                button.icon,
                kind,
                Action::Command(command),
                None,
                button.enabled,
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

/// Builds a deterministic preview series through `norlith_core::preview` for
/// an explicit chart window, so preview samples sit on the same selected
/// timeline window and timestamps as recorded data.
pub fn preview_series_in_window(
    metric: MetricId,
    unit: MetricUnit,
    range: Range,
    window: HistoryWindow,
    seed: u64,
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
    let span = window.duration_seconds().max(1);
    let step = (span / (points as i64 - 1)).max(1);
    let start = window
        .end
        .saturating_sub(step.saturating_mul(points as i64 - 1));
    let range_offset = Range::ALL
        .iter()
        .position(|item| *item == range)
        .unwrap_or(0) as u64;
    PreviewSpec::new(metric, unit, min, max, points)
        .with_seed(seed.wrapping_add(range_offset + 1))
        .with_start_at(start)
        .with_step_seconds(step)
        .series()
}

/// Builds a deterministic preview series ending at `now_unix` over the default
/// window of `range`.
pub fn preview_series(
    metric: MetricId,
    unit: MetricUnit,
    range: Range,
    seed: u64,
    now_unix: i64,
) -> Series {
    let window = match range {
        Range::Live => {
            HistoryWindow::ending_at(now_unix, i64::from(CHART_LIVE_WINDOW_DEFAULT_SECONDS))
        }
        Range::Month => HistoryWindow::calendar_month_ending_at(now_unix),
        other => ChartRangeSpec::for_range(other).window_ending_at(now_unix),
    };
    preview_series_in_window(metric, unit, range, window, seed)
}

const OVERVIEW_SYSTEM_METRICS: [(MetricId, MetricUnit, u64); 2] = [
    (ids::CPU_TOTAL, MetricUnit::Percent, 11),
    (ids::DISK_ACTIVITY, MetricUnit::Percent, 14),
];
const OVERVIEW_NETWORK_METRICS: [(MetricId, MetricUnit, u64); 2] = [
    (ids::NETWORK_RECEIVE_RATE, MetricUnit::BytesPerSecond, 41),
    (ids::NETWORK_SEND_RATE, MetricUnit::BytesPerSecond, 42),
];
const OVERVIEW_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 4] = [
    (ids::CPU_TOTAL, MetricUnit::Percent, 11),
    (ids::DISK_ACTIVITY, MetricUnit::Percent, 14),
    (ids::NETWORK_RECEIVE_RATE, MetricUnit::BytesPerSecond, 41),
    (ids::NETWORK_SEND_RATE, MetricUnit::BytesPerSecond, 42),
];
const CPU_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 3] = [
    (ids::CPU_TOTAL, MetricUnit::Percent, 17),
    (ids::CPU_KERNEL, MetricUnit::Percent, 18),
    (ids::CPU_USER, MetricUnit::Percent, 19),
];
const MEMORY_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 2] = [
    (ids::MEMORY_USED, MetricUnit::Bytes, 23),
    (ids::MEMORY_AVAILABLE, MetricUnit::Bytes, 24),
];
const GPU_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 2] = [
    (ids::GPU_ENGINE_MAX, MetricUnit::Percent, 29),
    (ids::GPU_VRAM_SHARE, MetricUnit::Percent, 30),
];
const NPU_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 1] =
    [(ids::NPU_UTILIZATION, MetricUnit::Percent, 31)];
const STORAGE_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 1] =
    [(ids::DISK_ACTIVITY, MetricUnit::Percent, 31)];
const BATTERY_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 1] =
    [(ids::BATTERY_PERCENT, MetricUnit::Percent, 37)];
const NETWORK_TIMELINE_METRICS: [(MetricId, MetricUnit, u64); 2] = [
    (ids::NETWORK_RECEIVE_RATE, MetricUnit::BytesPerSecond, 41),
    (ids::NETWORK_SEND_RATE, MetricUnit::BytesPerSecond, 42),
];

/// Stored metric ids, units and preview seeds of one timeline page's chart.
pub fn timeline_metrics_for_page(page: Page) -> Option<&'static [(MetricId, MetricUnit, u64)]> {
    match page {
        Page::Overview => Some(&OVERVIEW_TIMELINE_METRICS),
        Page::Cpu => Some(&CPU_TIMELINE_METRICS),
        Page::Memory => Some(&MEMORY_TIMELINE_METRICS),
        Page::Gpu => Some(&GPU_TIMELINE_METRICS),
        Page::Npu => Some(&NPU_TIMELINE_METRICS),
        Page::Storage => Some(&STORAGE_TIMELINE_METRICS),
        Page::Battery => Some(&BATTERY_TIMELINE_METRICS),
        Page::Network => Some(&NETWORK_TIMELINE_METRICS),
        _ => None,
    }
}

/// Timeline chart series plus their explicit bucket metadata, from one plan.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineChartData {
    pub series: Vec<Series>,
    pub buckets: Vec<Vec<ChartBucketMeta>>,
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
    let mut series = if context.shell.preview_data() {
        preview_series_in_window(
            metric,
            unit,
            context.range(),
            context.chart_window(),
            preview_seed,
        )
    } else {
        let plan = timeline_chart_plan_for_metrics(context, &[(metric, unit, preview_seed)]);
        series_for_metric_on_plan(context, &plan, metric, unit)
    };
    tween_series_value(context, &mut series);
    series
}

/// Builds every series of one timeline chart from one shared bucket plan, so
/// all presentations share identical bucket timestamps and stay within 180
/// buckets. Missing buckets are kept as non-finite gap markers rather than
/// zeroes, and narrowed only by the shared plan; renderers split at the gaps.
pub fn timeline_chart_for_metrics(
    context: &PageContext<'_>,
    metrics: &[(MetricId, MetricUnit, u64)],
) -> TimelineChartData {
    if context.shell.preview_data() {
        let mut series: Vec<Series> = metrics
            .iter()
            .map(|&(metric, unit, seed)| {
                preview_series_in_window(
                    metric,
                    unit,
                    context.range(),
                    context.chart_window(),
                    seed,
                )
            })
            .collect();
        for item in &mut series {
            tween_series_value(context, item);
        }
        return TimelineChartData {
            series,
            buckets: vec![Vec::new(); metrics.len()],
        };
    }
    let plan = timeline_chart_plan_for_metrics(context, metrics);
    let raw_buckets: Vec<Option<Vec<HistoryBucket>>> = metrics
        .iter()
        .map(|&(metric, _, _)| {
            context
                .history
                .aggregate_chart_buckets_on_plan(metric.as_str(), &plan)
        })
        .collect();
    let any_observations = raw_buckets.iter().any(|buckets| {
        buckets
            .as_ref()
            .is_some_and(|buckets| buckets.iter().any(|bucket| !bucket.is_empty()))
    });
    if any_observations {
        let following = !context.is_inspecting();
        let mut series = Vec::with_capacity(metrics.len());
        let mut buckets = Vec::with_capacity(metrics.len());
        for (index, &(metric, unit, _)) in metrics.iter().enumerate() {
            let observed = raw_buckets.get(index).cloned().flatten();
            let (item, meta) = series_and_meta_from_plan(
                &plan,
                metric,
                unit,
                Provenance::History,
                observed,
                following,
            );
            series.push(item);
            buckets.push(meta);
        }
        for item in &mut series {
            tween_series_value(context, item);
        }
        return TimelineChartData { series, buckets };
    }
    let mut series: Vec<Series> = metrics
        .iter()
        .map(|&(metric, unit, _)| series_for_metric_on_plan(context, &plan, metric, unit))
        .collect();
    for item in &mut series {
        tween_series_value(context, item);
    }
    TimelineChartData {
        series,
        buckets: vec![Vec::new(); metrics.len()],
    }
}

/// Backwards-compatible series-only view of the same shared bucket plan.
pub fn timeline_series_for_metrics(
    context: &PageContext<'_>,
    metrics: &[(MetricId, MetricUnit, u64)],
) -> Vec<Series> {
    timeline_chart_for_metrics(context, metrics).series
}

/// Picks the finest retained resolution that actually returns observations
/// for this window, starting from the duration-based choice and coarsening by
/// stored retention without ever coarsening past day rollups.
fn timeline_chart_plan_for_metrics(
    context: &PageContext<'_>,
    metrics: &[(MetricId, MetricUnit, u64)],
) -> ChartBucketPlan {
    let spec = ChartRangeSpec::for_range(context.range());
    let window = context.chart_window();
    if let Some(resolution) = context.view.inspection_resolution(context.page) {
        let mut resolution = resolution;
        loop {
            let plan = ChartBucketPlan::with_resolution(spec, window, resolution);
            let effective = plan.resolution;
            let has_observations = metrics.iter().any(|&(metric, _, _)| {
                context
                    .history
                    .aggregate_chart_buckets_on_plan(metric.as_str(), &plan)
                    .is_some_and(|buckets| buckets.iter().any(|bucket| !bucket.is_empty()))
            });
            if has_observations || effective == HistoryResolution::Day {
                return plan;
            }
            match effective.coarser() {
                Some(next) => resolution = next,
                None => return plan,
            }
        }
    }
    let mut resolution = HistoryResolution::for_window(window);
    loop {
        let plan = ChartBucketPlan::with_resolution(spec, window, resolution);
        let effective = plan.resolution;
        let has_observations = metrics.iter().any(|&(metric, _, _)| {
            context
                .history
                .aggregate_chart_buckets_on_plan(metric.as_str(), &plan)
                .is_some_and(|buckets| buckets.iter().any(|bucket| !bucket.is_empty()))
        });
        if has_observations || effective == HistoryResolution::Day {
            return plan;
        }
        match effective.coarser() {
            Some(next) => resolution = next,
            None => return plan,
        }
    }
}

fn bucket_metadata_from_plan(
    plan: &ChartBucketPlan,
    buckets: &[HistoryBucket],
    following: bool,
) -> Vec<ChartBucketMeta> {
    let intervals = &plan.intervals;
    let mut metas = Vec::with_capacity(intervals.len());
    for (index, interval) in intervals.iter().enumerate() {
        let width = interval.end.saturating_sub(interval.start);
        let previous_width = index
            .checked_sub(1)
            .and_then(|previous| intervals.get(previous))
            .map(|previous| previous.end.saturating_sub(previous.start))
            .unwrap_or(width);
        let partial = index + 1 == intervals.len() && width < previous_width;
        let current = following && index + 1 == intervals.len() && interval.end == plan.window.end;
        let observed = buckets.get(index).filter(|bucket| !bucket.is_empty());
        let (average, min, max, observations) = match observed {
            Some(bucket) => (bucket.average, bucket.min, bucket.max, bucket.observations),
            None => (None, None, None, 0),
        };
        metas.push(ChartBucketMeta {
            start: interval.start,
            end: interval.end,
            average,
            min,
            max,
            observations,
            resolution: plan.resolution,
            partial,
            current,
        });
    }
    metas
}

fn series_and_meta_from_plan(
    plan: &ChartBucketPlan,
    metric: MetricId,
    unit: MetricUnit,
    provenance: Provenance,
    buckets: Option<Vec<HistoryBucket>>,
    following: bool,
) -> (Series, Vec<ChartBucketMeta>) {
    let buckets = buckets.unwrap_or_default();
    let metas = bucket_metadata_from_plan(plan, &buckets, following);
    let points = metas
        .iter()
        .map(|meta| SeriesPoint {
            at: meta.start + (meta.end - meta.start) / 2,
            value: meta.average.unwrap_or(f64::NAN),
        })
        .collect();
    (
        Series {
            metric,
            unit,
            provenance,
            points,
        },
        metas,
    )
}

fn series_for_metric_on_plan(
    context: &PageContext<'_>,
    plan: &ChartBucketPlan,
    metric: MetricId,
    unit: MetricUnit,
) -> Series {
    if let Some(buckets) = context
        .history
        .aggregate_chart_buckets_on_plan(metric.as_str(), plan)
    {
        if buckets.iter().any(|bucket| bucket.average.is_some()) {
            return series_and_meta_from_plan(
                plan,
                metric,
                unit,
                Provenance::History,
                Some(buckets),
                !context.is_inspecting(),
            )
            .0;
        }
    }
    if context.range() == Range::Live && !context.is_inspecting() {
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
    tween_series_with_previous(
        series,
        context.range(),
        context.is_inspecting(),
        previous,
        factor,
    );
}

/// Blends the newest live-range point (including history-recorded live points)
/// from the previous telemetry sample; non-live ranges and inspected windows
/// stay authoritative and never mix in a live reading.
fn tween_series_with_previous(
    series: &mut Series,
    range: Range,
    inspecting: bool,
    previous: Option<f64>,
    factor: f32,
) -> bool {
    let factor = if factor.is_finite() {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if inspecting || factor >= 0.999 || range != Range::Live {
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
        Page::DiscreteGpu => discrete_gpu::draw(canvas, context),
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
        Page::DiscreteGpu => discrete_gpu::layout(context).content_height,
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
        Page::DiscreteGpu => discrete_gpu::hit_regions(context),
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
            native_protected_cleanup: false,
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
                start: true,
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

    fn process_reading_masked(
        pid: Option<u32>,
        name: &str,
        stop: bool,
        restart: bool,
        restart_explorer: bool,
        executable_path: Option<&str>,
    ) -> ProcessReading {
        let mut entry = process_reading(pid, name);
        entry.actions = ProcessActionMask {
            stop,
            restart,
            restart_explorer,
            start: stop,
        };
        entry.identity = executable_path.map(|path| crate::sampler::telemetry::ProcessIdentity {
            pid: pid.unwrap_or(0),
            creation_time_100ns: 1000,
            executable_path: path.to_string(),
        });
        entry
    }

    struct ProcessFixture {
        shell: std::sync::Arc<crate::state::Shell>,
        telemetry: crate::sampler::telemetry::TelemetryBundle,
        history: HistoryStore,
        tokens: Tokens,
        layout: ShellLayout,
        view: PageViewState,
        motion: MotionState,
    }

    impl ProcessFixture {
        fn new(processes: Vec<ProcessReading>, page: Page) -> Self {
            let shell = layout_shell();
            shell.navigate(page);
            let mut telemetry = layout_telemetry();
            match page {
                Page::Overview | Page::Memory => telemetry.memory.top_processes = processes,
                Page::Cpu => telemetry.cpu.top_processes = processes,
                Page::Gpu => telemetry.gpu.top_processes = processes,
                _ => {}
            }
            let tokens =
                crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
            let view = PageViewState::default();
            let mut motion = MotionState::new(true);
            motion.snap_all(0);
            let layout = crate::ui::shell_layout(1280.0, 1600.0, false);
            Self {
                shell,
                telemetry,
                history: HistoryStore::new_in_memory(),
                tokens,
                layout,
                view,
                motion,
            }
        }

        fn entries(&self, page: Page) -> &[ProcessReading] {
            match page {
                Page::Overview | Page::Memory => &self.telemetry.memory.top_processes,
                Page::Cpu => &self.telemetry.cpu.top_processes,
                Page::Gpu => &self.telemetry.gpu.top_processes,
                _ => &[],
            }
        }

        fn context(&self, page: Page, scroll_offset: f32) -> PageContext<'_> {
            let viewport = crate::ui::content_viewport(&self.layout);
            PageContext {
                page,
                shell: &self.shell,
                telemetry: &self.telemetry,
                previous_telemetry: None,
                value_tween: 1.0,
                history: &self.history,
                tokens: &self.tokens,
                layout: &self.layout,
                viewport,
                viewport_width: width(viewport),
                viewport_height: height(viewport),
                content_width: page_content_width(viewport),
                scroll_offset,
                motion: &self.motion,
                now_ms: 0,
                hover: None,
                mouse: None,
                pressed_action: None,
                focused: None,
                view: &self.view,
            }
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
        assert!(presentations_for_page(Page::Cpu).contains(&ChartPresentation::Donut));
        assert!(!presentations_for_page(Page::Overview).contains(&ChartPresentation::Donut));
        let mut state = PageViewState::default();
        state.set_presentation(Page::Overview, ChartPresentation::Donut);
        assert_ne!(state.presentation(Page::Overview), ChartPresentation::Donut);
        state.set_presentation(Page::Cpu, ChartPresentation::Donut);
        assert_eq!(state.presentation(Page::Cpu), ChartPresentation::Donut);
        state.set_presentation(Page::Memory, ChartPresentation::Donut);
        assert_eq!(state.presentation(Page::Memory), ChartPresentation::Donut);
    }

    #[test]
    fn zoom_state_clamps_pans_and_resets_on_selection_changes() {
        let mut state = PageViewState::default();
        assert!(state.zoom(Page::Overview).is_full());
        assert!(state.zoom_chart(Page::Overview, 0.5, true));
        let zoomed = state.zoom(Page::Overview);
        assert!(zoomed.start < zoomed.end);
        assert!(zoomed.end - zoomed.start < 1.0);
        // Panning stays inside the full range and keeps the visible span.
        assert!(state.pan_chart(Page::Overview, 100.0));
        let panned = state.zoom(Page::Overview);
        assert!(panned.end <= 1.0 + 1e-9);
        assert!(panned.start >= -1e-9);
        assert!((panned.end - panned.start - (zoomed.end - zoomed.start)).abs() < 1e-9);
        assert!(state.pan_chart(Page::Overview, -100.0));
        // Other pages keep their own zoom.
        assert!(state.zoom(Page::Cpu).is_full());
        // Range changes reset the affected page; presentation changes keep the
        // current time window.
        state.set_range(Page::Overview, Range::Day);
        assert!(state.zoom(Page::Overview).is_full());
        assert!(state.zoom_chart(Page::Overview, 0.5, true));
        let before_presentation = state.zoom(Page::Overview);
        state.set_presentation(Page::Overview, ChartPresentation::Area);
        assert_eq!(state.zoom(Page::Overview), before_presentation);
        assert!(state.zoom_chart(Page::Overview, 0.5, true));
        assert!(state.reset_zoom(Page::Overview));
        assert!(state.zoom(Page::Overview).is_full());
        assert!(!state.reset_zoom(Page::Overview));
        // Maximum zoom keeps the minimum readable span.
        for _ in 0..64 {
            state.zoom_chart(Page::Cpu, 0.5, true);
        }
        let deepest = state.zoom(Page::Cpu);
        assert!(
            (deepest.end - deepest.start - ChartWindow::MIN_SPAN).abs() < 1e-9,
            "span {} should stop at {}",
            deepest.end - deepest.start,
            ChartWindow::MIN_SPAN
        );
        state.reset_all_zooms();
        assert!(state.zoom(Page::Cpu).is_full());
    }

    #[test]
    fn page_view_state_hydrates_from_saved_chart_settings() {
        let mut settings = CleanerSettings::default_settings();
        settings.chart_selections[Page::Cpu.index()] = ChartSelectionSetting {
            range: Range::Day,
            presentation: Some("bars".to_string()),
        };
        settings.chart_selections[Page::Overview.index()] = ChartSelectionSetting {
            range: Range::Month,
            presentation: Some("nonsense".to_string()),
        };
        settings.chart_zooms[Page::Cpu.index()] = Some(ChartWindowSetting {
            start: 0.25,
            end: 0.75,
        });
        settings.chart_zooms[Page::Memory.index()] = Some(ChartWindowSetting {
            start: 1.5,
            end: 2.0,
        });
        let state = PageViewState::from_settings(&settings);
        assert_eq!(state.range(Page::Cpu), Range::Day);
        assert_eq!(state.presentation(Page::Cpu), ChartPresentation::Bars);
        assert!((state.zoom(Page::Cpu).start - 0.25).abs() < 1e-9);
        assert!((state.zoom(Page::Cpu).end - 0.75).abs() < 1e-9);
        assert_eq!(state.range(Page::Overview), Range::Month);
        assert_eq!(state.presentation(Page::Overview), ChartPresentation::Combo);
        assert!(state.zoom(Page::Memory).is_full());
    }

    #[test]
    fn page_view_state_saves_and_clears_persisted_zoom_windows() {
        let mut state = PageViewState::default();
        let defaults = state.chart_selections();
        for (index, page) in Page::ALL.into_iter().enumerate() {
            assert_eq!(defaults[index].range, Range::Live);
            assert_eq!(
                defaults[index].presentation, None,
                "default presentation for {page:?} should be omitted"
            );
        }
        state.set_presentation(Page::Cpu, ChartPresentation::Donut);
        state.set_range(Page::Cpu, Range::Day);
        assert!(state.zoom_chart(Page::Cpu, 0.5, true));
        let selections = state.chart_selections();
        assert_eq!(selections[Page::Cpu.index()].range, Range::Day);
        assert_eq!(
            selections[Page::Cpu.index()].presentation.as_deref(),
            Some("Petals")
        );
        let zooms = state.chart_zooms();
        assert!(zooms[Page::Cpu.index()].is_some());
        state.set_range(Page::Cpu, Range::Week);
        assert!(state.chart_zooms()[Page::Cpu.index()].is_none());
        assert!(state.zoom_chart(Page::Memory, 0.5, true));
        state.reset_all_zooms();
        assert!(state.chart_zooms().iter().all(Option::is_none));
    }

    #[test]
    fn page_view_state_hydrates_and_manages_chart_height() {
        let mut settings = CleanerSettings::default_settings();
        assert_eq!(settings.chart_height_dip, 320);
        settings.chart_height_dip = 9999;
        let mut state = PageViewState::from_settings(&settings);
        assert_eq!(state.chart_height_dip(), 640);
        assert_eq!(state.chart_height(), 640.0);
        assert!(state.reset_chart_height());
        assert_eq!(state.chart_height_dip(), 320);
        assert!(!state.reset_chart_height());
        assert!(state.adjust_chart_height(20));
        assert_eq!(state.chart_height_dip(), 340);
        for _ in 0..30 {
            state.adjust_chart_height(20);
        }
        assert_eq!(state.chart_height_dip(), 640);
        assert!(!state.adjust_chart_height(20));
        for _ in 0..30 {
            state.adjust_chart_height(-20);
        }
        assert_eq!(state.chart_height_dip(), 278);
        assert!(!state.adjust_chart_height(-1));
        assert!(state.set_chart_height_dip(500));
        assert_eq!(state.chart_height(), 500.0);
        assert_eq!(state.chart_height_dip(), 500);
        assert!(!state.set_chart_height_dip(500));
        settings.chart_height_dip = 10;
        assert_eq!(
            PageViewState::from_settings(&settings).chart_height_dip(),
            278
        );
        settings.chart_height_dip = 0;
        assert_eq!(
            PageViewState::from_settings(&settings).chart_height_dip(),
            CHART_CARD_MIN_HEIGHT as u32
        );
    }

    #[test]
    fn chart_height_for_drag_clamps_and_ignores_non_finite_deltas() {
        assert_eq!(chart_height_for_drag(340, 0.0), 340);
        assert_eq!(chart_height_for_drag(340, 120.4), 460);
        assert_eq!(chart_height_for_drag(340, -500.0), 278);
        assert_eq!(chart_height_for_drag(340, 500.0), 640);
        assert_eq!(chart_height_for_drag(340, f32::NAN), 340);
        assert_eq!(chart_height_for_drag(340, f32::INFINITY), 340);
        assert_eq!(chart_height_for_drag(9999, 0.0), 640);
    }

    #[test]
    fn timeline_chart_layouts_respect_saved_height_and_keep_following_cards_below() {
        let timeline_layout = |page: Page, content_width: f32, chart_height: f32| match page {
            Page::Overview => {
                let l = overview::layout_for(content_width, 3, chart_height);
                (l.chart, l.resize, l.processes.card.top, l.content_height)
            }
            Page::Cpu => {
                let l = cpu::layout_for(content_width, 8, 4, chart_height);
                (l.chart, l.resize, l.processes.card.top, l.content_height)
            }
            Page::Memory => {
                let l = memory::layout_for(content_width, 3, chart_height, true);
                (l.chart, l.resize, l.processes.card.top, l.content_height)
            }
            Page::Gpu => {
                let l = gpu::layout_for(content_width, 2, 1, 3, chart_height);
                (l.chart, l.resize, l.engines.card.top, l.content_height)
            }
            Page::Npu => {
                let l = npu::layout_for(content_width, 2, chart_height);
                (l.chart, l.resize, l.memory.card.top, l.content_height)
            }
            Page::Storage => {
                let l = storage::layout_for(content_width, 2, chart_height);
                (l.chart, l.resize, l.content_height, l.content_height)
            }
            Page::Battery => {
                let l = battery::layout_for(content_width, 8, chart_height);
                (l.chart, l.resize, l.details.card.top, l.content_height)
            }
            Page::Network => {
                let l = network::layout_for(content_width, 2, chart_height);
                (l.chart, l.resize, l.adapters.card.top, l.content_height)
            }
            _ => unreachable!("not a timeline page"),
        };
        for saved_height in [
            CHART_CARD_MIN_HEIGHT,
            CHART_CARD_DEFAULT_HEIGHT,
            CHART_CARD_MAX_HEIGHT,
        ] {
            for content_width in [680.0_f32, 720.0] {
                for page in [
                    Page::Overview,
                    Page::Cpu,
                    Page::Memory,
                    Page::Gpu,
                    Page::Npu,
                    Page::Storage,
                    Page::Battery,
                    Page::Network,
                ] {
                    let (chart, resize, next_top, content_height) =
                        timeline_layout(page, content_width, saved_height);
                    assert!(
                        (height(chart) - saved_height).abs() < 1e-3,
                        "{page:?} chart height at {content_width}"
                    );
                    assert!(width(chart) <= content_width + 1e-3);
                    assert!(resize.bounds.top >= chart.bottom - 1e-3);
                    for part in [resize.decrease, resize.handle, resize.increase] {
                        assert!(part.left >= -1e-3);
                        assert!(part.right <= content_width + 1e-3);
                        assert!(part.top >= resize.bounds.top - 1e-3);
                        assert!(part.bottom <= resize.bounds.bottom + 1e-3);
                    }
                    assert!(resize.decrease.right <= resize.handle.left + 1e-3);
                    assert!(resize.handle.right <= resize.increase.left + 1e-3);
                    assert!(
                        next_top >= resize.bounds.bottom - 1e-3,
                        "{page:?} following section overlaps resize controls"
                    );
                    assert!(content_height >= next_top);
                    let chart_layout = charts::chart_layout(chart, true, true);
                    assert!(chart_layout.plot.top >= chart.top - 1e-3);
                    assert!(chart_layout.plot.bottom <= chart.bottom + 1e-3);
                    assert!(chart_layout.plot.left >= chart.left - 1e-3);
                    assert!(chart_layout.plot.right <= chart.right + 1e-3);
                    assert!(chart_layout.plot.bottom > chart_layout.plot.top);
                }
            }
        }
        let small = charts::chart_layout(
            overview::layout_for(720.0, 3, CHART_CARD_MIN_HEIGHT).chart,
            true,
            true,
        );
        let large = charts::chart_layout(
            overview::layout_for(720.0, 3, CHART_CARD_MAX_HEIGHT).chart,
            true,
            true,
        );
        assert!(
            (large.plot.bottom - large.plot.top) > (small.plot.bottom - small.plot.top),
            "chart plot must grow with the saved height"
        );
        assert_eq!(clamped_chart_height(f32::NAN), CHART_CARD_DEFAULT_HEIGHT);
    }

    #[test]
    fn timeline_chart_resize_controls_hit_and_disable_at_bounds() {
        let shell = layout_shell();
        let telemetry = layout_telemetry();
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let shell_layout = crate::ui::shell_layout(1280.0, 900.0, false);
        let viewport = rect(0.0, 0.0, 680.0, 4000.0);
        for page in [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
            Page::Npu,
            Page::Storage,
            Page::Battery,
            Page::Network,
        ] {
            let decrease_focus = chart_height_decrease_focus_id(page).expect("decrease focus");
            let handle_focus = chart_height_handle_focus_id(page).expect("handle focus");
            let increase_focus = chart_height_increase_focus_id(page).expect("increase focus");
            let focus_order = focus_order(page);
            for focus in [decrease_focus, handle_focus, increase_focus] {
                assert!(focus_order.contains(&focus));
            }
            for saved_height in [
                CHART_CARD_MIN_HEIGHT as u32,
                CHART_CARD_DEFAULT_HEIGHT as u32,
                CHART_CARD_MAX_HEIGHT as u32,
            ] {
                let mut view = PageViewState::default();
                view.set_chart_height_dip(saved_height);
                let context = PageContext {
                    page,
                    shell: &shell,
                    telemetry: &telemetry,
                    previous_telemetry: None,
                    value_tween: 1.0,
                    history: &history,
                    tokens: &tokens,
                    layout: &shell_layout,
                    viewport,
                    viewport_width: width(viewport),
                    viewport_height: height(viewport),
                    content_width: 680.0,
                    scroll_offset: 0.0,
                    motion: &motion,
                    now_ms: 0,
                    hover: None,
                    mouse: None,
                    pressed_action: None,
                    focused: None,
                    view: &view,
                };
                let hits = hit_regions(&context);
                let decrease: Vec<&HitRegion> = hits
                    .iter()
                    .filter(|hit| hit.focus == Some(decrease_focus))
                    .collect();
                let increase: Vec<&HitRegion> = hits
                    .iter()
                    .filter(|hit| hit.focus == Some(increase_focus))
                    .collect();
                let handle: Vec<&HitRegion> = hits
                    .iter()
                    .filter(|hit| hit.focus == Some(handle_focus))
                    .collect();
                if saved_height > CHART_CARD_MIN_HEIGHT as u32 {
                    assert_eq!(decrease.len(), 1, "{page:?} decrease at {saved_height}");
                    assert_eq!(
                        decrease[0].action,
                        Action::Command(PageCommand::AdjustChartHeight(-20))
                    );
                } else {
                    assert!(decrease.is_empty(), "{page:?} decrease disabled at min");
                }
                if saved_height < CHART_CARD_MAX_HEIGHT as u32 {
                    assert_eq!(increase.len(), 1, "{page:?} increase at {saved_height}");
                    assert_eq!(
                        increase[0].action,
                        Action::Command(PageCommand::AdjustChartHeight(20))
                    );
                } else {
                    assert!(increase.is_empty(), "{page:?} increase disabled at max");
                }
                assert_eq!(handle.len(), 1, "{page:?} handle at {saved_height}");
                assert_eq!(
                    handle[0].action,
                    Action::Command(PageCommand::ResetChartHeight)
                );
                let chart = main_chart_bounds(&context).expect("main chart");
                let chart_screen = screen_rect(context.viewport, chart, context.scroll_offset);
                assert!(
                    handle[0].bounds.top >= chart_screen.bottom - 1e-3,
                    "{page:?} handle overlaps the chart plot"
                );
            }
        }
    }

    #[test]
    fn saved_chart_presentation_names_match_selector_labels() {
        assert_eq!(Page::COUNT, CHART_PAGE_COUNT);
        for presentation in ChartPresentation::ALL {
            let name = presentation.label();
            assert_eq!(
                norlith_core::settings::normalize_chart_presentation_name(name),
                Some(name)
            );
        }
        assert_eq!(
            presentation_selector_label(ChartPresentation::Combo),
            "Combo · Edit"
        );
        assert_eq!(
            presentation_selector_label(ChartPresentation::Bars),
            ChartPresentation::Bars.label()
        );
    }

    #[test]
    fn chart_controls_stack_on_narrow_pages_and_hit_both_fields() {
        let wide = chart_controls_layout(800.0, 100.0);
        close(wide.height, CONTROL_HEIGHT);
        assert!(wide.range.right <= wide.presentation.left);
        let combo_label = presentation_selector_label(ChartPresentation::Combo);
        let presentation_text_width = width(wide.presentation) - SPACE_2 - 24.0;
        assert_eq!(
            charts::fit_text(&combo_label, presentation_text_width, TYPE_SMALL),
            combo_label
        );
        let compact = chart_controls_layout(320.0, 100.0);
        close(compact.height, CONTROL_HEIGHT * 2.0 + SPACE_2);
        assert!(compact.range.bottom < compact.presentation.top);
        let viewport = rect(20.0, 40.0, 340.0, 600.0);
        let hits = control_hits(Page::Overview, viewport, 0.0, &compact);
        assert_eq!(hits.len(), 3);
        assert!(hits
            .iter()
            .any(|hit| hit.action == Action::OpenChartMenu(Page::Overview, ChartMenuKind::Range)));
        assert!(hits
            .iter()
            .any(|hit| hit.action == Action::Command(PageCommand::GoLive)));
        assert!(hits.iter().any(|hit| {
            hit.action == Action::OpenChartMenu(Page::Overview, ChartMenuKind::Presentation)
        }));
        assert!(wide.range.right <= wide.live.left);
        assert!(wide.live.right <= wide.presentation.left);
        for hit in &hits {
            assert!(contains(viewport, hit.bounds.left, hit.bounds.top));
            assert!(hit.bounds.right <= viewport.right + 1e-3);
            assert!(hit.bounds.bottom <= viewport.bottom + 1e-3);
        }
        let scaled = chart_controls_layout(520.0, 100.0);
        assert!(scaled.height >= CONTROL_HEIGHT);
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
    fn chart_menu_scrollbar_geometry_maps_drag_positions() {
        let field = rect(10.0, 200.0, 210.0, 234.0);
        let viewport = rect(0.0, 0.0, 400.0, 300.0);
        let short = dropdown_layout(field, 3, viewport, 0.0);
        assert!(chart_menu_scrollbar(&short).is_none());
        let tall = dropdown_layout(field, 14, viewport, 0.0);
        let geometry = chart_menu_scrollbar(&tall).expect("overflowing menu scrollbar");
        assert!(geometry.track.top >= viewport.top);
        assert!(geometry.track.bottom <= viewport.bottom);
        assert_eq!(chart_menu_scroll_start_at(&tall, tall.list.top), 0);
        let bottom = chart_menu_scroll_start_at(&tall, tall.list.bottom);
        let max_start = ((tall.max_scroll / DROPDOWN_OPTION_HEIGHT).ceil().max(0.0) as usize)
            .min(tall.options.len().saturating_sub(1));
        assert!(max_start > 1);
        assert_eq!(bottom, max_start);
        let middle = chart_menu_scroll_start_at(&tall, (tall.list.top + tall.list.bottom) * 0.5);
        assert!(middle > 0 && middle < bottom);
    }

    #[test]
    fn focus_order_opens_menus_instead_of_cycling_and_keeps_supported_presentations() {
        let mut state = PageViewState::default();
        assert_eq!(state.range(Page::Cpu), Range::Live);
        assert_eq!(state.presentation(Page::Cpu), ChartPresentation::Combo);
        let range_focus = range_focus_id(Page::Cpu).expect("range focus");
        assert_eq!(
            focus_action(Page::Cpu, range_focus, &state),
            Some(Action::OpenChartMenu(Page::Cpu, ChartMenuKind::Range))
        );
        let presentation_focus = presentation_focus_id(Page::Cpu).expect("presentation focus");
        assert_eq!(
            focus_action(Page::Cpu, presentation_focus, &state),
            Some(Action::OpenChartMenu(
                Page::Cpu,
                ChartMenuKind::Presentation
            ))
        );
        state.set_presentation(Page::Cpu, ChartPresentation::Ring);
        assert_ne!(state.presentation(Page::Cpu), ChartPresentation::Ring);
        assert_ne!(state.range(Page::Cpu), Range::Day);
    }

    #[test]
    fn range_labels_reflect_live_duration_and_fixed_ranges() {
        assert_eq!(range_selector_label(Range::Live, 21_600), "Live · 6 hours");
        assert_eq!(range_selector_label(Range::Live, 5_400), "Live · 90 min");
        assert_eq!(range_selector_label(Range::Live, 60), "Live · 1 min");
        assert_eq!(range_selector_label(Range::Live, 3_600), "Live · 1 hour");
        assert_eq!(range_selector_label(Range::Day, 21_600), "1D · 24 hours");
        assert_eq!(range_selector_label(Range::Week, 21_600), "1W · 7 days");
        assert_eq!(range_selector_label(Range::Month, 21_600), "1M · Month");
        assert_eq!(
            range_selector_label(Range::Lifetime, 21_600),
            "All · 365 days"
        );
        assert_eq!(live_window_label(90), "90 s");
        assert_eq!(live_window_label(45), "1 min");
    }

    #[test]
    fn chart_menu_state_toggles_highlights_and_routes_clicks() {
        let opened =
            open_chart_menu_state(None, Page::Cpu, ChartMenuKind::Range, 0).expect("menu opens");
        assert_eq!(opened.highlighted, 0);
        assert_eq!(
            open_chart_menu_state(Some(opened), Page::Cpu, ChartMenuKind::Range, 0),
            None
        );
        let other = open_chart_menu_state(Some(opened), Page::Cpu, ChartMenuKind::Presentation, 0)
            .expect("other field replaces menu");
        assert_eq!(other.kind, ChartMenuKind::Presentation);
        assert_eq!(move_chart_menu_highlight(opened, -1).highlighted, 3);
        assert_eq!(move_chart_menu_highlight(opened, 1).highlighted, 1);
        assert_eq!(set_chart_menu_highlight(opened, 99).highlighted, 3);
        assert_eq!(chart_menu_len(Page::Cpu, ChartMenuKind::Range), 4);
        assert_eq!(
            chart_menu_action_for_id(
                Page::Cpu,
                ChartMenuKind::Range,
                &range_option_id(Page::Cpu, Range::Live)
            ),
            None
        );
        assert_eq!(chart_menu_click(Some(2), false), ChartMenuClick::Option(2));
        assert_eq!(chart_menu_click(None, true), ChartMenuClick::Field);
        assert_eq!(chart_menu_click(None, false), ChartMenuClick::Dismiss);
        assert_eq!(
            chart_menu_action_for_id(
                Page::Cpu,
                ChartMenuKind::Range,
                &range_option_id(Page::Cpu, Range::Week)
            ),
            Some(Action::SetRange(Page::Cpu, Range::Week))
        );
        assert_eq!(
            chart_menu_action_for_id(
                Page::Cpu,
                ChartMenuKind::Presentation,
                &presentation_option_id(Page::Cpu, ChartPresentation::Bars)
            ),
            Some(Action::SetPresentation(Page::Cpu, ChartPresentation::Bars))
        );
        assert_eq!(
            range_option_id(Page::Cpu, Range::Week),
            "page-cpu-range-week"
        );
        assert_eq!(
            presentation_option_id(Page::Cpu, ChartPresentation::Bars),
            "page-cpu-presentation-bars"
        );
        assert!(!presentations_for_page(Page::Storage).contains(&ChartPresentation::Donut));
        assert!(presentations_for_page(Page::Cpu).contains(&ChartPresentation::Donut));
    }

    #[test]
    fn combo_styles_default_validate_and_stay_independent_per_page_metric() {
        let defaults = PageViewState::default();
        let overview = defaults.combo_styles(Page::Overview);
        assert_eq!(overview.len(), 4);
        assert_eq!(overview[0].metric, "cpu.total");
        assert_eq!(overview[0].style, ComboLayerStyle::Bars);
        assert_eq!(overview[1].metric, "disk.activity");
        assert_eq!(overview[1].style, ComboLayerStyle::Line);
        assert_eq!(overview[2].metric, "network.receive_rate");
        assert_eq!(overview[2].style, ComboLayerStyle::Bars);
        assert_eq!(overview[3].metric, "network.send_rate");
        assert_eq!(overview[3].style, ComboLayerStyle::Line);
        let npu = defaults.combo_styles(Page::Npu);
        assert_eq!(npu.len(), 1);
        assert_eq!(npu[0].style, ComboLayerStyle::Bars);
        assert_eq!(npu[0].overlay, Some(ComboLayerStyle::Line));

        let mut view = PageViewState::default();
        let mut styles = view.combo_styles(Page::Memory).to_vec();
        styles[0].style = ComboLayerStyle::Line;
        assert!(view.set_combo_styles(Page::Memory, &styles));
        assert_eq!(
            view.combo_styles(Page::Memory)[0].style,
            ComboLayerStyle::Line
        );
        assert_eq!(
            view.combo_styles(Page::Memory)[1].style,
            ComboLayerStyle::Area
        );
        assert_eq!(view.combo_styles(Page::Gpu)[0].style, ComboLayerStyle::Bars);
        let mut single = view.combo_styles(Page::Npu).to_vec();
        single[0].style = ComboLayerStyle::Dots;
        single[0].overlay = Some(ComboLayerStyle::Dots);
        view.set_combo_styles(Page::Npu, &single);
        assert_eq!(
            view.combo_styles(Page::Npu)[0].style,
            ComboLayerStyle::Bars,
            "duplicate primary/overlay is rejected as invalid"
        );
        let mut no_overlay = view.combo_styles(Page::Npu).to_vec();
        no_overlay[0].style = ComboLayerStyle::Area;
        no_overlay[0].overlay = None;
        assert!(view.set_combo_styles(Page::Npu, &no_overlay));
        assert_eq!(view.combo_styles(Page::Npu)[0].overlay, None);
        assert!(!view.set_combo_styles(Page::Npu, &no_overlay));
    }

    #[test]
    fn saved_combo_styles_load_by_metric_and_fall_back_for_invalid_entries() {
        let mut settings = CleanerSettings::default_settings();
        settings.chart_combo_styles[Page::Memory.index()] = vec![
            ChartComboStyleSetting {
                metric: "memory.available".to_string(),
                style: ComboLayerStyle::Dots,
                overlay: None,
            },
            ChartComboStyleSetting {
                metric: "memory.used".to_string(),
                style: ComboLayerStyle::Line,
                overlay: None,
            },
            ChartComboStyleSetting {
                metric: "memory.unknown".to_string(),
                style: ComboLayerStyle::Area,
                overlay: None,
            },
        ];
        settings.chart_combo_styles[Page::Npu.index()] = vec![ChartComboStyleSetting {
            metric: "npu.utilization".to_string(),
            style: ComboLayerStyle::Area,
            overlay: Some(ComboLayerStyle::Area),
        }];
        settings.chart_selections[Page::Overview.index()].presentation =
            Some("Grouped".to_string());
        let view = PageViewState::from_settings(&settings);
        let memory = view.combo_styles(Page::Memory);
        assert_eq!(memory.len(), 2);
        assert_eq!(memory[0].metric, "memory.used");
        assert_eq!(memory[0].style, ComboLayerStyle::Line);
        assert_eq!(memory[1].metric, "memory.available");
        assert_eq!(memory[1].style, ComboLayerStyle::Dots);
        let npu = view.combo_styles(Page::Npu);
        assert_eq!(npu[0].style, ComboLayerStyle::Bars);
        assert_eq!(npu[0].overlay, Some(ComboLayerStyle::Line));
        assert_eq!(view.presentation(Page::Overview), ChartPresentation::Bars);
    }

    #[test]
    fn combo_draft_apply_cancel_reset_and_nested_escape_preserve_view_state() {
        let mut view = PageViewState::default();
        view.set_live_window_seconds(Page::Cpu, 5_400);
        view.set_chart_height_dip(480);
        view.set_range(Page::Cpu, Range::Day);
        assert!(!view.pan_chart_time(Page::Cpu, 100_000, None, 1.0));
        assert!(view.zoom_chart_time(Page::Cpu, 100_000, 0.5, true));
        assert!(view.is_inspecting(Page::Cpu));
        let selection = view.selection(Page::Cpu);
        let window = view.chart_window(Page::Cpu, 100_001);
        let styles = view.combo_styles(Page::Cpu).to_vec();
        let mut draft = ComboCustomizeDraft::new(Page::Cpu, &styles, ChartPresentation::Line)
            .expect("cpu draft");
        assert_eq!(draft.rows.len(), 3);
        draft.open_row(0);
        assert!(draft.active_row.is_some());
        assert!(draft.escape(), "nested escape closes layer list first");
        assert!(draft.active_row.is_none());
        assert!(!draft.escape(), "second escape cancels popup");
        draft.open_row(0);
        assert!(draft.commit_choice(0, 2));
        assert_eq!(draft.rows[0].style, Some(ComboLayerStyle::Area));
        draft.reset_to_default();
        assert_eq!(draft.rows[0].style, Some(ComboLayerStyle::Bars));
        assert!(draft.commit_choice(0, 1));
        assert_eq!(draft.rows[0].style, Some(ComboLayerStyle::Line));

        let mut cancel_draft = draft.clone();
        cancel_draft.previous_presentation = ChartPresentation::Line;
        view.set_presentation(Page::Cpu, ChartPresentation::Combo);
        cancel_combo_customize(&mut view, &cancel_draft);
        assert_eq!(view.presentation(Page::Cpu), ChartPresentation::Line);

        let mut draft = ComboCustomizeDraft::new(Page::Cpu, &styles, ChartPresentation::Line)
            .expect("cpu draft");
        draft.open_row(1);
        draft.move_layer_highlight(1);
        assert!(draft.commit_layer_highlight());
        assert!(apply_combo_customize(&mut view, &draft));
        assert_eq!(view.presentation(Page::Cpu), ChartPresentation::Combo);
        assert_eq!(view.selection(Page::Cpu).range, selection.range);
        assert_eq!(view.live_window_seconds(Page::Cpu), 5_400);
        assert_eq!(view.chart_height_dip(), 480);
        assert!(view.is_inspecting(Page::Cpu));
        assert_eq!(view.chart_window(Page::Cpu, 100_001), window);

        let mut single = ComboCustomizeDraft::new(
            Page::Npu,
            view.combo_styles(Page::Npu),
            ChartPresentation::Line,
        )
        .expect("single draft");
        assert_eq!(single.rows.len(), 2);
        single.open_row(1);
        let choices = single.row_choices(1);
        let duplicate = choices
            .iter()
            .position(|choice| *choice == Some(ComboLayerStyle::Bars))
            .expect("bars option");
        assert!(single.choice_disabled(1, duplicate));
        assert!(!single.commit_choice(1, duplicate));
        let none_index = choices
            .iter()
            .position(|choice| choice.is_none())
            .expect("none option");
        assert!(single.commit_choice(1, none_index));
        assert_eq!(single.rows[1].style, None);
        let styles = single.apply_styles().expect("overlay None allowed");
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].overlay, None);
    }

    #[test]
    fn chart_menu_option_ids_cover_every_page_and_combo_popup_clamps_to_window() {
        for page in [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
            Page::Npu,
            Page::Storage,
            Page::Battery,
            Page::Network,
        ] {
            for range in CHART_RANGE_CHOICES {
                let id = range_option_id(page, range);
                assert!(id.starts_with(&format!("page-{}-range-", page_route_slug(page))));
                assert_eq!(
                    chart_menu_action_for_id(page, ChartMenuKind::Range, &id),
                    Some(Action::SetRange(page, range))
                );
            }
            assert_eq!(
                chart_menu_action_for_id(
                    page,
                    ChartMenuKind::Range,
                    &range_option_id(page, Range::Live)
                ),
                None
            );
            for &presentation in presentations_for_page(page) {
                let id = presentation_option_id(page, presentation);
                assert_eq!(
                    chart_menu_action_for_id(page, ChartMenuKind::Presentation, &id),
                    Some(Action::SetPresentation(page, presentation))
                );
            }
        }
        let styles = default_combo_styles_for_page(Page::Overview);
        let mut draft = ComboCustomizeDraft::new(Page::Overview, &styles, ChartPresentation::Combo)
            .expect("draft");
        draft.open_row(1);
        let window = rect(0.0, 0.0, 360.0, 280.0);
        let layout = combo_popup_layout(window, &draft);
        assert!(layout.card.left >= window.left + 15.0);
        assert!(layout.card.right <= window.right - 15.0 + 1e-3);
        assert!(layout.card.top >= window.top + 15.0);
        assert!(layout.card.bottom <= window.bottom - 15.0 + 1e-3);
        assert!(layout.layer_list.is_some());
        let reset_hit = (
            (layout.reset.left + layout.reset.right) * 0.5,
            (layout.reset.top + layout.reset.bottom) * 0.5,
        );
        assert_eq!(
            combo_popup_hit(&layout, reset_hit.0, reset_hit.1),
            ComboPopupHit::Reset
        );
        assert_eq!(
            combo_popup_hit(&layout, layout.card.left - 5.0, layout.card.top - 5.0),
            ComboPopupHit::Outside
        );
    }

    #[test]
    fn focus_metadata_lists_controls_for_every_rich_page() {
        let state = PageViewState::default();
        assert_eq!(state.chart_height(), CHART_CARD_DEFAULT_HEIGHT);
        for page in [Page::Overview, Page::Cpu, Page::Memory, Page::Gpu] {
            assert_eq!(focus_order(page).len(), 9);
            assert!(range_focus_id(page).is_some());
            assert!(presentation_focus_id(page).is_some());
            let live = live_focus_id(page).expect("live focus");
            assert_eq!(
                focus_action(page, live, &state),
                Some(Action::Command(PageCommand::GoLive))
            );
            let decrease = chart_height_decrease_focus_id(page).expect("chart height decrease");
            assert_eq!(
                focus_action(page, decrease, &state),
                Some(Action::Command(PageCommand::AdjustChartHeight(-20)))
            );
            let handle = chart_height_handle_focus_id(page).expect("chart height handle");
            assert_eq!(
                focus_action(page, handle, &state),
                Some(Action::Command(PageCommand::ResetChartHeight))
            );
            let increase = chart_height_increase_focus_id(page).expect("chart height increase");
            assert_eq!(
                focus_action(page, increase, &state),
                Some(Action::Command(PageCommand::AdjustChartHeight(20)))
            );
            for focus in [decrease, handle, increase] {
                let entry = focus_entry(page, focus).expect("chart height entry");
                assert!(!entry.label.is_empty());
            }
            let resume = chart_resume_focus_id(page).expect("chart resume focus");
            let resume_entry = focus_entry(page, resume).expect("chart resume entry");
            assert_eq!(resume_entry.label, "Resume chart view");
            assert_eq!(
                focus_action(page, resume, &state),
                Some(Action::Command(PageCommand::ResumeChartView))
            );
            let search = process_search_focus_id(page).expect("process search focus");
            assert_eq!(
                focus_action(page, search, &state),
                Some(Action::Command(PageCommand::BeginProcessSearchEdit))
            );
            let clear = process_search_clear_focus_id(page).expect("process clear focus");
            assert_eq!(
                focus_action(page, clear, &state),
                Some(Action::Command(PageCommand::ClearProcessSearch))
            );
            assert_eq!(surface(page), PageSurface::Rich);
        }
        for page in [Page::Npu, Page::Storage, Page::Battery] {
            assert_eq!(focus_order(page).len(), 7);
            assert!(range_focus_id(page).is_some());
            assert!(presentation_focus_id(page).is_some());
            assert!(live_focus_id(page).is_some());
            assert!(chart_height_decrease_focus_id(page).is_some());
            assert!(chart_height_handle_focus_id(page).is_some());
            assert!(chart_height_increase_focus_id(page).is_some());
            assert_eq!(surface(page), PageSurface::Rich);
        }
        for (page, len) in [
            (Page::Network, 7),
            (Page::Usage, 22),
            (Page::Cleanup, 10),
            (Page::Schedule, 4),
            (Page::Activity, 11),
            (Page::Settings, SETTINGS_FOCUS.len()),
            (Page::About, ABOUT_FOCUS.len()),
            (Page::DiscreteGpu, 0),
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
    fn preview_series_sit_on_the_selected_timeline_window() {
        let window = HistoryWindow::new(1_000, 1_600);
        let series = preview_series_in_window(
            MetricId("cpu.total"),
            MetricUnit::Percent,
            Range::Live,
            window,
            3,
        );
        assert_eq!(series.provenance, Provenance::Preview);
        assert_eq!(series.len(), 48);
        assert!(series
            .points
            .iter()
            .all(|point| point.at >= window.start && point.at <= window.end));
        assert!(series.points.last().expect("last point").at > window.start);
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
        for step in 0..=90 {
            assert!(long_history.record_live(
                (base + step * 43_200) * 1000,
                "cpu.total",
                "percent",
                20.0 + step as f64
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
                time_window: None,
                combo_styles: &[],
                buckets: &[],
                inspecting: false,
                recorded_span: None,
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
        let finite_count = |series: &Series| {
            series
                .points
                .iter()
                .filter(|point| point.value.is_finite())
                .count()
        };
        let short_month = series_for(&short_history, Range::Month);
        assert_eq!(finite_count(&short_month), 1);
        assert_eq!(
            state_for(&short_month, Range::Month),
            norlith_core::chart::ChartState::Ready
        );
        let short_all = series_for(&short_history, Range::Lifetime);
        assert_eq!(finite_count(&short_all), 1);
        assert_eq!(
            state_for(&short_all, Range::Lifetime),
            norlith_core::chart::ChartState::Ready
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
    fn chart_fill_window_follows_setting_and_ignores_fill_when_inspecting_or_preview() {
        let shell = layout_shell();
        shell.set_preview_data(false);
        let telemetry = layout_telemetry();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let layout = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&layout);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let base: i64 = 1_800_000_000;
        let mut history = crate::history_store::HistoryStore::new_in_memory();
        for step in 0..7 {
            assert!(history.record_live(
                (base + step * 1_800) * 1000,
                "cpu.total",
                "percent",
                20.0 + step as f64
            ));
        }
        let newest = newest_chart_time(telemetry.captured_at, &history);
        let recorded = HistoryWindow::new(base, newest);
        let mut view = PageViewState::default();
        view.set_range(Page::Overview, Range::Day);
        let window_for = |shell: &Shell, view: &PageViewState, history: &HistoryStore| {
            let context = PageContext {
                page: Page::Overview,
                shell,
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
                view,
            };
            (
                context.chart_recorded_span(),
                context.chart_time_window(),
                context.chart_window(),
            )
        };

        let (span, time_window, base_window) = window_for(&shell, &view, &history);
        assert_eq!(span, Some(recorded));
        let day = 86_400;
        assert_eq!(base_window, HistoryWindow::ending_at(newest, day));
        assert_eq!(time_window, Some(HistoryWindow::new(base, base + day)));

        shell
            .settings
            .change(|settings| CleanerSettings {
                chart_fill_direction: ChartFillDirection::FromRight,
                ..settings.clone()
            })
            .unwrap();
        let (_, right_window, right_base) = window_for(&shell, &view, &history);
        assert_eq!(right_window, Some(right_base));
        assert_eq!(right_base, HistoryWindow::ending_at(newest, 86_400));

        shell
            .settings
            .change(|settings| CleanerSettings {
                chart_fill_direction: ChartFillDirection::FromLeft,
                ..settings.clone()
            })
            .unwrap();
        let inspected = view.inspect_chart_bucket(
            Page::Overview,
            base + 1_800,
            base + 3_600,
            newest,
            history.tracking_started_at(),
        );
        assert!(inspected);
        let (_, inspected_window, inspected_base) = window_for(&shell, &view, &history);
        assert_eq!(
            inspected_base,
            HistoryWindow::new(base + 1_800, base + 3_600)
        );
        assert_eq!(inspected_window, Some(inspected_base));

        let preview_shell = layout_shell();
        preview_shell.set_preview_data(true);
        let fresh = PageViewState::default();
        let (preview_span, preview_window, preview_base) =
            window_for(&preview_shell, &fresh, &history);
        assert_eq!(preview_span, None);
        assert_eq!(preview_window, Some(preview_base));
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
            Page::Memory,
            Page::Cpu,
            Page::Storage,
            Page::Network,
            Page::Gpu,
            Page::Npu,
            Page::Battery,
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
    fn process_action_icons_show_three_buttons_for_every_row_and_keep_bounds() {
        let wide = process_table_layout_with_actions(640.0, 50.0, 2);
        assert_eq!(wide.action_mode, ProcessActionMode::Inline);
        assert!(wide.rows[0].bottom <= wide.card.bottom);
        let row = wide.rows[0];
        let labels = ["Protect", "Start", "Stop", "Restart", "Restart Explorer"];
        let icons = [
            Icon::Shield,
            Icon::Play,
            Icon::Stop,
            Icon::Restart,
            Icon::RestartExplorer,
        ];

        let grouped = process_reading(None, "explorer.exe");
        let grouped_buttons = process_action_buttons(wide.action_mode, row, &grouped, false);
        assert_eq!(grouped_buttons.len(), 5);
        for (index, button) in grouped_buttons.iter().enumerate() {
            assert_eq!(button.label, labels[index]);
            assert_eq!(button.icon, icons[index]);
            assert!(!button.enabled);
        }

        let normal = process_reading(Some(101), "sample.exe");
        let buttons = process_action_buttons(wide.action_mode, row, &normal, false);
        assert_eq!(buttons.len(), 5);
        assert_eq!(buttons[0].label, "Protect");
        assert_eq!(
            buttons[0].command,
            Some(PageCommand::ToggleProcessProtection(101))
        );
        assert_eq!(buttons[1].label, "Start");
        assert_eq!(buttons[1].command, Some(PageCommand::StartProcess(101)));
        assert_eq!(buttons[2].label, "Stop");
        assert_eq!(buttons[2].command, Some(PageCommand::StopProcess(101)));
        assert_eq!(buttons[3].label, "Restart");
        assert_eq!(buttons[3].command, Some(PageCommand::RestartProcess(101)));
        assert_eq!(buttons[4].label, "Restart Explorer");
        assert_eq!(buttons[4].command, Some(PageCommand::RestartExplorer));
        assert!(buttons[0].enabled);
        assert!(buttons[1].enabled);
        assert!(buttons[2].enabled);
        assert!(buttons[3].enabled);
        assert!(!buttons[4].enabled);
        let text = process_row_text_bounds(wide.action_mode, row);
        assert!(text.right <= buttons[0].bounds.left + 1e-3);
        let select = process_row_select_bounds(wide.action_mode, row, &buttons);
        assert!(select.right <= buttons[0].bounds.left + 1e-3);
        for (button, icon) in buttons.iter().zip(icons) {
            assert_eq!(button.icon, icon);
            assert!(button.bounds.left >= row.left - 1e-3);
            assert!(button.bounds.right <= row.right + 1e-3);
            assert!(button.bounds.top >= row.top - 1e-3);
            assert!(button.bounds.bottom <= row.bottom + 1e-3);
            close(width(button.bounds), height(button.bounds));
            assert!(width(button.bounds) >= PROCESS_ACTION_BUTTON_SIZE - 1e-3);
        }
        for pair in buttons.windows(2) {
            assert!(pair[0].bounds.right <= pair[1].bounds.left + 1e-3);
        }

        let explorer = process_reading(Some(202), "EXPLORER.EXE");
        let explorer_buttons = process_action_buttons(wide.action_mode, row, &explorer, false);
        assert_eq!(explorer_buttons.len(), 5);
        assert!(explorer_buttons[0].enabled);
        assert!(!explorer_buttons[1].enabled);
        assert!(!explorer_buttons[2].enabled);
        assert!(!explorer_buttons[3].enabled);
        assert!(explorer_buttons[4].enabled);
        assert_eq!(
            explorer_buttons[4].command,
            Some(PageCommand::RestartExplorer)
        );
        assert!(explorer_buttons[4].bounds.right <= row.right + 1e-3);

        let allowed = process_reading_masked(Some(303), "game.exe", true, true, true, None);
        let protected_buttons = process_action_buttons(wide.action_mode, row, &allowed, true);
        assert_eq!(protected_buttons.len(), 5);
        assert_eq!(protected_buttons[0].label, "Unprotect");
        assert!(protected_buttons[0].enabled);
        assert!(protected_buttons[1..].iter().all(|button| !button.enabled));
        let open_buttons = process_action_buttons(wide.action_mode, row, &allowed, false);
        assert_eq!(open_buttons.len(), 5);
        assert!(open_buttons.iter().all(|button| button.enabled));
        assert_eq!(
            open_buttons[0].command,
            Some(PageCommand::ToggleProcessProtection(303))
        );
        assert_eq!(
            open_buttons[1].command,
            Some(PageCommand::StartProcess(303))
        );
        assert_eq!(open_buttons[2].command, Some(PageCommand::StopProcess(303)));
        assert_eq!(
            open_buttons[3].command,
            Some(PageCommand::RestartProcess(303))
        );
        assert_eq!(open_buttons[4].command, Some(PageCommand::RestartExplorer));
        for pair in open_buttons.windows(2) {
            assert!(pair[0].bounds.right <= pair[1].bounds.left + 1e-3);
        }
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
            let buttons = process_action_buttons(narrow.action_mode, narrow.rows[0], &entry, false);
            assert_eq!(buttons.len(), 5);
            for pair in buttons.windows(2) {
                assert!(pair[0].bounds.right <= pair[1].bounds.left + 1e-3);
            }
            let select = process_row_select_bounds(narrow.action_mode, narrow.rows[0], &buttons);
            assert!(select.bottom <= buttons[0].bounds.top + 1e-3);
            for button in &buttons {
                assert!(button.bounds.left >= narrow.rows[0].left - 1e-3);
                assert!(button.bounds.right <= narrow.rows[0].right + 1e-3);
                assert!(button.bounds.top >= narrow.rows[0].top - 1e-3);
                assert!(button.bounds.bottom <= narrow.rows[0].bottom + 1e-3);
                assert!(button.bounds.top >= narrow.rows[0].top + 27.0 - 1e-3);
                assert!(width(button.bounds) >= 24.0);
            }
        }
        let sample = process_reading(Some(303), "sample.exe");
        assert!(
            process_action_buttons(display.action_mode, display.rows[0], &sample, false).is_empty()
        );
    }

    #[test]
    fn process_search_filters_name_pid_and_identity_case_insensitively() {
        let sample = process_reading_masked(
            Some(101),
            "Sample.EXE",
            true,
            true,
            false,
            Some("C:\\Tools\\Sample.exe"),
        );
        let explorer = process_reading(Some(202), "explorer.exe");
        let grouped = process_reading(None, "svchost.exe");
        let notes = process_reading_masked(Some(303), "notes.exe", true, true, false, None);
        assert!(process_matches_search(&sample, "sample"));
        assert!(process_matches_search(&sample, "101"));
        assert!(process_matches_search(&sample, "tools"));
        assert!(process_matches_search(&sample, "  "));
        assert!(process_matches_search(&grouped, "SVCHOST"));
        assert!(!process_matches_search(&explorer, "svchost"));

        let entries = vec![sample, explorer, grouped, notes];
        let fixture = ProcessFixture::new(entries, Page::Overview);
        fixture.shell.clear_selected_process();
        let tile = fixture.context(Page::Overview, 0.0);
        let entries = fixture.entries(Page::Overview);
        assert_eq!(visible_process_count(&tile, entries), 4);

        fixture
            .shell
            .apply_page_command(PageCommand::BeginProcessSearchEdit);
        fixture.shell.append_process_search("EXPLORER");
        assert_eq!(
            fixture.shell.process_search_query(Page::Overview),
            "EXPLORER"
        );
        assert_eq!(visible_process_count(&tile, entries), 1);
        let ordered = ordered_processes(&tile, entries);
        assert_eq!(ordered.len(), 1);
        assert_eq!(ordered[0].pid, Some(202));
        fixture.shell.backspace_process_search();
        assert_eq!(
            fixture.shell.process_search_query(Page::Overview),
            "EXPLORE"
        );

        fixture.shell.clear_process_search();
        fixture.shell.append_process_search("303");
        assert_eq!(visible_process_count(&tile, entries), 1);
        assert_eq!(ordered_processes(&tile, entries)[0].pid, Some(303));
        fixture.shell.clear_process_search();
        fixture.shell.append_process_search("tools");
        assert_eq!(visible_process_count(&tile, entries), 1);
        assert_eq!(ordered_processes(&tile, entries)[0].pid, Some(101));

        fixture.shell.clear_process_search();
        fixture.shell.end_process_search_edit();
        fixture.shell.append_process_search("ignored");
        assert!(fixture
            .shell
            .process_search_query(Page::Overview)
            .is_empty());
        assert_eq!(visible_process_count(&tile, entries), 4);

        fixture.shell.navigate(Page::Cpu);
        fixture.shell.begin_process_search_edit();
        fixture.shell.append_process_search("101");
        assert_eq!(fixture.shell.process_search_query(Page::Cpu), "101");
        assert!(fixture
            .shell
            .process_search_query(Page::Overview)
            .is_empty());
        fixture
            .shell
            .apply_page_command(PageCommand::ClearProcessSearch);
        assert!(fixture.shell.process_search_query(Page::Cpu).is_empty());
    }

    #[test]
    fn process_search_field_fits_at_760_window_and_narrow_widths() {
        let window_layout = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&window_layout);
        let content_760 = page_content_width(viewport);
        for (layout_width, inline) in [
            (content_760, true),
            (392.0, true),
            (220.3125, false),
            (140.0, false),
        ] {
            let layout = process_table_layout_with_actions(layout_width, 50.0, 2);
            let card = layout.card;
            for bounds in [layout.search_field, layout.clear_search] {
                assert!(bounds.left >= card.left - 1e-3);
                assert!(bounds.right <= card.right + 1e-3);
                assert!(bounds.top >= card.top - 1e-3);
                assert!(bounds.bottom <= layout.column_header.top + 1e-3);
                assert!(width(bounds) > 0.0 && height(bounds) > 0.0);
            }
            assert!(layout.search_field.right <= layout.clear_search.left + 1e-3);
            assert!(layout.search_field.bottom <= layout.column_header.top + 1e-3);
            assert!(layout.column_header.bottom <= layout.rows[0].top + 1e-3);
            if inline {
                assert!(layout.title.right <= layout.search_field.left + 1e-3);
                assert!(width(layout.search_field) >= PROCESS_SEARCH_FIELD_MIN_WIDTH - 1e-3);
            } else {
                assert!(layout.title.bottom <= layout.search_field.top + 1e-3);
            }
            assert!(
                layout.title.right <= layout.search_field.left + 1e-3
                    || layout.title.bottom <= layout.search_field.top + 1e-3
            );
        }
        let layout = process_table_layout_with_actions(content_760, 50.0, 2);
        assert!(width(layout.title) >= PROCESS_SEARCH_TITLE_MIN_WIDTH - 1e-3);
        assert!(layout.search_field.right < layout.card.right);
    }

    #[test]
    fn process_search_filters_rows_hits_and_page_height_across_process_pages() {
        let processes = vec![
            process_reading_masked(Some(101), "sample.exe", true, true, false, None),
            process_reading(Some(202), "explorer.exe"),
            process_reading(None, "svchost.exe"),
        ];
        for page in [Page::Overview, Page::Cpu, Page::Memory, Page::Gpu] {
            let fixture = ProcessFixture::new(processes.clone(), page);
            fixture.shell.clear_selected_process();
            let tile = fixture.context(page, 0.0);
            let entries = fixture.entries(page);
            let rows_for = |context: &PageContext<'_>| match page {
                Page::Overview => overview::layout(context).processes.rows.len(),
                Page::Cpu => cpu::layout(context).processes.rows.len(),
                Page::Memory => memory::layout(context).processes.rows.len(),
                Page::Gpu => gpu::layout(context).processes.rows.len(),
                _ => 0,
            };
            assert_eq!(rows_for(&tile), 3, "{page:?}");
            let full_height = content_height(&tile);
            let full_hits = hit_regions(&tile);
            assert!(
                full_hits.iter().any(|hit| matches!(
                    hit.action,
                    Action::Command(PageCommand::BeginProcessSearchEdit)
                )),
                "{page:?}"
            );
            assert_eq!(
                full_hits
                    .iter()
                    .filter(|hit| hit.focus == process_search_focus_id(page))
                    .count(),
                1,
                "{page:?}"
            );
            assert!(full_hits
                .iter()
                .any(|hit| matches!(hit.action, Action::Command(PageCommand::StopProcess(101)))));

            fixture
                .shell
                .apply_page_command(PageCommand::BeginProcessSearchEdit);
            fixture.shell.append_process_search("explorer");
            assert_eq!(rows_for(&tile), 1, "{page:?}");
            let filtered_height = content_height(&tile);
            assert!(filtered_height < full_height, "{page:?}");
            let ordered = ordered_processes(&tile, entries);
            assert_eq!(ordered.len(), 1, "{page:?}");
            assert_eq!(ordered[0].pid, Some(202));
            let filtered_hits = hit_regions(&tile);
            assert!(
                filtered_hits.iter().any(|hit| matches!(
                    hit.action,
                    Action::Command(PageCommand::ClearProcessSearch)
                )),
                "{page:?}"
            );
            assert!(!filtered_hits.iter().any(|hit| matches!(
                hit.action,
                Action::Command(PageCommand::StopProcess(101))
                    | Action::Command(PageCommand::RestartProcess(101))
                    | Action::Command(PageCommand::SelectProcess(101))
            )));
            assert!(filtered_hits
                .iter()
                .any(|hit| matches!(hit.action, Action::Command(PageCommand::RestartExplorer))));

            fixture.shell.clear_process_search();
            fixture.shell.append_process_search("zzz");
            assert_eq!(rows_for(&tile), 0, "{page:?}");
            let empty_hits = hit_regions(&tile);
            assert!(!empty_hits.iter().any(|hit| matches!(
                hit.action,
                Action::Command(
                    PageCommand::StopProcess(_)
                        | PageCommand::RestartProcess(_)
                        | PageCommand::RestartExplorer
                        | PageCommand::SelectProcess(_)
                )
            )));

            fixture
                .shell
                .apply_page_command(PageCommand::ClearProcessSearch);
            assert_eq!(rows_for(&tile), 3, "{page:?}");
            assert_eq!(content_height(&tile), full_height, "{page:?}");
        }
    }

    #[test]
    fn process_action_hits_skip_disabled_and_protected_actions() {
        let fixture = ProcessFixture::new(
            vec![
                process_reading(Some(101), "sample.exe"),
                process_reading(Some(202), "explorer.exe"),
            ],
            Page::Cpu,
        );
        fixture.shell.clear_selected_process();
        let tile = fixture.context(Page::Cpu, 0.0);
        let commands: Vec<PageCommand> = hit_regions(&tile)
            .into_iter()
            .filter_map(|hit| match hit.action {
                Action::Command(command) => Some(command),
                _ => None,
            })
            .collect();
        assert!(commands.contains(&PageCommand::StopProcess(101)));
        assert!(commands.contains(&PageCommand::RestartProcess(101)));
        assert!(!commands.contains(&PageCommand::StopProcess(202)));
        assert!(!commands.contains(&PageCommand::RestartProcess(202)));
        assert!(commands.contains(&PageCommand::RestartExplorer));
        assert_eq!(
            commands
                .iter()
                .filter(|command| matches!(command, PageCommand::RestartExplorer))
                .count(),
            1
        );

        let measured = cpu::layout(&tile);
        let ordered = ordered_processes(&tile, fixture.entries(Page::Cpu));
        let (explorer_entry, explorer_row) = ordered
            .iter()
            .zip(measured.processes.rows.iter())
            .find_map(|(entry, row)| (entry.pid == Some(202)).then(|| (*entry, *row)))
            .expect("explorer row");
        let buttons = process_action_buttons(
            measured.processes.action_mode,
            explorer_row,
            explorer_entry,
            false,
        );
        let disabled_stop = screen_rect(tile.viewport, buttons[2].bounds, tile.scroll_offset);
        let center = (
            (disabled_stop.left + disabled_stop.right) * 0.5,
            (disabled_stop.top + disabled_stop.bottom) * 0.5,
        );
        assert!(!matches!(
            hit_test(&tile, center.0, center.1),
            Some(Action::Command(
                PageCommand::ToggleProcessProtection(_)
                    | PageCommand::StartProcess(_)
                    | PageCommand::StopProcess(_)
                    | PageCommand::RestartProcess(_)
                    | PageCommand::RestartExplorer
            ))
        ));

        fixture.shell.toggle_protected_process_name("sample.exe");
        let protected_commands: Vec<PageCommand> = hit_regions(&tile)
            .into_iter()
            .filter_map(|hit| match hit.action {
                Action::Command(command) => Some(command),
                _ => None,
            })
            .collect();
        assert!(!protected_commands.contains(&PageCommand::StopProcess(101)));
        assert!(!protected_commands.contains(&PageCommand::RestartProcess(101)));
        assert!(protected_commands.contains(&PageCommand::RestartExplorer));
        assert!(protected_commands.contains(&PageCommand::SelectProcess(101)));
    }

    #[test]
    fn process_row_hover_flags_row_and_yields_to_enabled_action_buttons() {
        let row = rect(10.0, 20.0, 210.0, 54.0);
        let viewport = rect(0.0, 0.0, 400.0, 300.0);
        let action = rect(160.0, 24.0, 186.0, 50.0);
        assert!(!process_row_hovered(row, viewport, None, &[action]));
        assert!(!process_row_hovered(
            row,
            viewport,
            Some((5.0, 5.0)),
            &[action]
        ));
        assert!(process_row_hovered(
            row,
            viewport,
            Some((40.0, 30.0)),
            &[action]
        ));
        assert!(!process_row_hovered(
            row,
            viewport,
            Some((170.0, 30.0)),
            &[action]
        ));
        assert!(process_row_hovered(row, viewport, Some((170.0, 30.0)), &[]));
        let clipped = rect(0.0, 0.0, 100.0, 40.0);
        assert!(!process_row_hovered(row, clipped, Some((150.0, 30.0)), &[]));
    }

    #[test]
    fn overview_process_actions_hit_unique_rows_and_ignore_grouped_rows() {
        let shell = layout_shell();
        let mut telemetry = layout_telemetry();
        telemetry.memory.top_processes = vec![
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
        let scroll_offset = overview::layout_for(
            content_width,
            3,
            crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT,
        )
        .processes
        .card
        .top
        .max(0.0);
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
            scroll_offset,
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
            false,
            Some(40.0),
            0.5
        ));
        assert!((recorded_live.points[0].value - 50.0).abs() < 1e-9);
        assert!(!tween_series_with_previous(
            &mut recorded_live,
            Range::Day,
            false,
            Some(40.0),
            1.0
        ));
        assert!((recorded_live.points[0].value - 50.0).abs() < 1e-9);
        recorded_live.points[0].value = 60.0;
        assert!(!tween_series_with_previous(
            &mut recorded_live,
            Range::Live,
            true,
            Some(40.0),
            0.5
        ));
        assert!((recorded_live.points[0].value - 60.0).abs() < 1e-9);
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
                if !matches!(page, Page::About | Page::Usage | Page::DiscreteGpu) {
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

    #[test]
    fn settings_scale_rows_expose_hits_for_every_step_at_min_and_review_widths() {
        let shell = layout_shell();
        let telemetry = layout_telemetry();
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let view = PageViewState::default();
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let layout = crate::ui::shell_layout(1024.0, 900.0, false);
        for content_width in [680.0_f32, 760.0] {
            let viewport = rect(0.0, 0.0, content_width, 4000.0);
            let context = PageContext {
                page: Page::Settings,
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
            shell.select_settings_section(settings::SettingsSection::Appearance);
            let appearance_hits = settings::hit_regions(&context);
            shell.select_settings_section(settings::SettingsSection::Rail);
            let rail_hits = settings::hit_regions(&context);
            let check = |hits: &[HitRegion],
                         focus_id: &'static str,
                         steps: &[u32],
                         make: fn(u32) -> PageCommand| {
                let focus = FocusId::new(focus_id);
                let regions: Vec<&HitRegion> =
                    hits.iter().filter(|hit| hit.focus == Some(focus)).collect();
                assert_eq!(
                    regions.len(),
                    steps.len() + 2,
                    "{focus_id} hit count at width {content_width}"
                );
                for region in &regions {
                    let b = region.bounds;
                    assert!(b.left >= viewport.left - 0.01);
                    assert!(b.top >= viewport.top - 0.01);
                    assert!(b.right <= viewport.right + 0.01);
                    assert!(b.bottom <= viewport.bottom + 0.01);
                    assert!(b.right - b.left > 0.5 && b.bottom - b.top > 0.5);
                }
                for step in steps {
                    assert!(
                        regions
                            .iter()
                            .any(|hit| hit.action == Action::Command(make(*step))),
                        "{focus_id} missing action for step {step}"
                    );
                }
                let actions: Vec<PageCommand> = regions
                    .iter()
                    .filter_map(|hit| match hit.action {
                        Action::Command(command) => Some(command),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    actions
                        .iter()
                        .filter(|command| **command == make(95))
                        .count(),
                    2,
                    "{focus_id} minus and slider step at 95"
                );
                assert_eq!(
                    actions
                        .iter()
                        .filter(|command| **command == make(105))
                        .count(),
                    2,
                    "{focus_id} plus and slider step at 105"
                );
            };
            check(
                &appearance_hits,
                "settings-app-ui-scale",
                &crate::state::APP_UI_SCALE_STEPS,
                PageCommand::SetAppUiScale,
            );
            check(
                &appearance_hits,
                "settings-app-text-scale",
                &crate::state::APP_TEXT_SCALE_STEPS,
                PageCommand::SetAppTextScale,
            );
            check(
                &rail_hits,
                "settings-rail-text-scale",
                &crate::state::RAIL_TEXT_SCALE_STEPS,
                PageCommand::SetRailTextScale,
            );
        }
    }

    #[test]
    fn settings_section_picker_and_chart_controls_expose_actions_at_bounds() {
        let shell = layout_shell();
        shell.select_settings_section(settings::SettingsSection::Charts);
        let telemetry = layout_telemetry();
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let view = PageViewState::default();
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let shell_layout = crate::ui::shell_layout(1024.0, 900.0, false);
        let content_width = 720.0_f32;
        let viewport = rect(0.0, 0.0, content_width, 6000.0);
        let context = PageContext {
            page: Page::Settings,
            shell: &shell,
            telemetry: &telemetry,
            previous_telemetry: None,
            value_tween: 1.0,
            history: &history,
            tokens: &tokens,
            layout: &shell_layout,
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
        let layout = settings::layout(&context);
        assert_eq!(layout.selected_section, settings::SettingsSection::Charts);
        let hits = settings::hit_regions(&context);
        let picker_hit = hits
            .iter()
            .find(|hit| hit.focus == Some(settings::SETTINGS_SECTION_PICKER_FOCUS))
            .expect("picker hit");
        assert_eq!(
            picker_hit.action,
            Action::Command(PageCommand::ToggleSettingsSectionMenu)
        );
        assert_eq!(picker_hit.bounds, layout.section_picker);
        assert!(
            !hits.iter().any(|hit| {
                hit.action
                    == Action::Command(PageCommand::SetTheme(
                        norlith_core::settings::AppTheme::Dark,
                    ))
            }),
            "controls from a hidden section are not hit-tested"
        );
        assert!(
            (layout.chart_card.top - (layout.section_picker.bottom + 16.0)).abs() < 1e-3,
            "the selected Charts card starts below the pinned picker"
        );
        shell.toggle_settings_section_menu();
        let menu_hits = settings::hit_regions(&context);
        for section in settings::SettingsSection::ALL {
            assert!(
                menu_hits.iter().any(|hit| {
                    hit.action == Action::Command(PageCommand::SelectSettingsSection(section))
                        && hit.focus == Some(settings::SETTINGS_SECTION_PICKER_FOCUS)
                }),
                "open picker menu exposes {section:?}"
            );
        }
        shell.set_settings_section_menu_open(false);
        let hits = settings::hit_regions(&context);
        for (index, direction) in ChartFillDirection::ALL.iter().copied().enumerate() {
            let focus = settings::CHART_FILL_FOCUS[index];
            let hit = hits
                .iter()
                .find(|hit| hit.focus == Some(focus))
                .unwrap_or_else(|| panic!("missing fill tile hit for {direction:?}"));
            assert_eq!(
                hit.action,
                Action::Command(PageCommand::SetChartFillDirection(direction))
            );
            assert_eq!(hit.bounds, layout.chart_fill_tiles[index]);
        }
        let minus_action = Action::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        ));
        let plus_action =
            Action::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32));
        let reset_action = Action::Command(PageCommand::ResetChartHeight);
        assert!(hits.iter().any(|hit| hit.action == minus_action
            && hit.focus == Some(settings::CHART_HEIGHT_MINUS_FOCUS)
            && hit.bounds == layout.chart_height_row.minus));
        assert!(hits.iter().any(|hit| hit.action == plus_action
            && hit.focus == Some(settings::CHART_HEIGHT_PLUS_FOCUS)
            && hit.bounds == layout.chart_height_row.plus));
        assert!(
            !hits.iter().any(|hit| hit.action == reset_action),
            "Reset is disabled while the chart height is at its default"
        );

        assert!(shell.set_chart_height_dip(CHART_HEIGHT_MIN_DIP));
        let min_hits = settings::hit_regions(&context);
        assert!(!min_hits.iter().any(|hit| hit.action == minus_action));
        assert!(min_hits
            .iter()
            .any(|hit| hit.action == plus_action
                && hit.focus == Some(settings::CHART_HEIGHT_PLUS_FOCUS)));
        assert!(min_hits.iter().any(|hit| hit.action == reset_action
            && hit.focus == Some(settings::CHART_HEIGHT_RESET_FOCUS)
            && hit.bounds == layout.chart_height_row.reset));

        assert!(shell.set_chart_height_dip(CHART_HEIGHT_MAX_DIP));
        let max_hits = settings::hit_regions(&context);
        assert!(max_hits.iter().any(|hit| hit.action == minus_action
            && hit.focus == Some(settings::CHART_HEIGHT_MINUS_FOCUS)));
        assert!(!max_hits.iter().any(|hit| hit.action == plus_action));
        assert!(max_hits.iter().any(|hit| hit.action == reset_action));

        assert!(shell.reset_chart_height());
        let reset_hits = settings::hit_regions(&context);
        assert!(reset_hits.iter().any(|hit| hit.action == minus_action));
        assert!(reset_hits.iter().any(|hit| hit.action == plus_action));
        assert!(!reset_hits.iter().any(|hit| hit.action == reset_action));

        // Scrolling moves only the section body; the section picker hit and
        // drawn bounds stay fixed, and body hits are clipped below the pin.
        let body_view_height = 400.0_f32;
        let scroll = 50.0_f32.min((layout.content_height - body_view_height).max(0.0));
        assert!(
            scroll > 0.0,
            "the Charts section must scroll in this viewport"
        );
        let scrolled_viewport = rect(0.0, 0.0, content_width, body_view_height);
        let scrolled = PageContext {
            viewport: scrolled_viewport,
            viewport_height: body_view_height,
            scroll_offset: scroll,
            ..context
        };
        let scrolled_hits = settings::hit_regions(&scrolled);
        let scrolled_picker = scrolled_hits
            .iter()
            .find(|hit| hit.focus == Some(settings::SETTINGS_SECTION_PICKER_FOCUS))
            .expect("sticky picker hit");
        assert_eq!(scrolled_picker.bounds, picker_hit.bounds);
        let scrolled_tile = scrolled_hits
            .iter()
            .find(|hit| hit.focus == Some(settings::CHART_FILL_FOCUS[0]))
            .expect("scrolled fill tile hit");
        assert!(
            (scrolled_tile.bounds.top
                - (layout.chart_fill_tiles[0].top - scroll).max(layout.body_top))
            .abs()
                < 1e-3
        );
        for hit in &scrolled_hits {
            let pinned = matches!(
                hit.action,
                Action::Command(
                    PageCommand::ToggleSettingsSectionMenu
                        | PageCommand::SelectSettingsSection(_)
                        | PageCommand::AcknowledgeAlerts
                )
            );
            if !pinned {
                assert!(
                    hit.bounds.top >= layout.body_top - 1e-3,
                    "body hit {:?} must stay below the pinned region",
                    hit.action
                );
            }
        }
    }

    #[test]
    fn chart_viewport_defaults_zoom_live_duration_pan_resume_and_reset() {
        let now = 1_000_000_i64;
        let mut state = PageViewState::default();
        assert_eq!(state.live_window_seconds(Page::Overview), 60);
        assert_eq!(state.viewport(Page::Overview), ChartViewport::Following);
        assert_eq!(
            state.chart_window(Page::Overview, now),
            HistoryWindow::new(now - 60, now)
        );
        for (range, duration) in [
            (Range::Day, 24 * 3_600_i64),
            (Range::Week, 7 * 24 * 3_600),
            (Range::Lifetime, 365 * 24 * 3_600),
        ] {
            state.set_range(Page::Cpu, range);
            assert_eq!(
                state.chart_window(Page::Cpu, now),
                HistoryWindow::new(now - duration, now)
            );
        }
        state.set_range(Page::Cpu, Range::Month);
        assert_eq!(
            state.chart_window(Page::Cpu, now),
            HistoryWindow::calendar_month_ending_at(now)
        );

        // Following Live zoom changes and remembers the window duration,
        // keeping the newest time at the right edge.
        state.set_range(Page::Overview, Range::Live);
        assert!(state.set_live_window_seconds(Page::Overview, 21_600));
        assert!(state.zoom_chart_time(Page::Overview, now, 0.5, true));
        assert_eq!(state.live_window_seconds(Page::Overview), 17_280);
        assert!(!state.is_inspecting(Page::Overview));
        assert_eq!(state.chart_window(Page::Overview, now).end, now);
        for _ in 0..64 {
            state.zoom_live_window(Page::Overview, true);
        }
        assert_eq!(state.live_window_seconds(Page::Overview), 60);
        for _ in 0..128 {
            state.zoom_live_window(Page::Overview, false);
        }
        assert_eq!(state.live_window_seconds(Page::Overview), 86_400);

        // Pan enters Inspecting; Resume returns to Following with the
        // remembered Live duration; reset restores the 1-minute default.
        state.set_live_window_seconds(Page::Overview, 3_600);
        assert!(!state.pan_chart_time(Page::Overview, now, None, -1.0));
        assert!(!state.is_inspecting(Page::Overview));
        assert!(state.inspect_chart_bucket(Page::Overview, now - 1_800, now - 1_200, now, None));
        assert!(state.is_inspecting(Page::Overview));
        assert!(state.resume_chart_view(Page::Overview));
        assert!(!state.is_inspecting(Page::Overview));
        assert_eq!(
            state.chart_window(Page::Overview, now),
            HistoryWindow::new(now - 3_600, now)
        );
        assert!(!state.resume_chart_view(Page::Overview));
        assert!(state.inspect_chart_bucket(Page::Overview, now - 1_800, now - 1_200, now, None));
        assert!(state.is_inspecting(Page::Overview));
        assert!(state.reset_chart_view(Page::Overview));
        assert!(!state.is_inspecting(Page::Overview));
        assert_eq!(state.live_window_seconds(Page::Overview), 60);
        assert_eq!(
            state.chart_window(Page::Overview, now),
            HistoryWindow::new(now - 60, now)
        );
    }

    #[test]
    fn inspecting_viewport_zooms_pans_clamps_preserves_on_presentation_and_clears() {
        let now = 2_000_000_i64;
        let mut state = PageViewState::default();
        state.set_range(Page::Cpu, Range::Day);
        let range = state.chart_window(Page::Cpu, now);
        assert!(!state.pan_chart_time(Page::Cpu, now, None, 1.0));
        assert!(!state.is_inspecting(Page::Cpu));
        assert_eq!(state.chart_window(Page::Cpu, now), range);

        assert!(state.zoom_chart_time(Page::Cpu, now, 0.25, true));
        let zoomed = state.chart_window(Page::Cpu, now);
        assert!(state.is_inspecting(Page::Cpu));
        assert!(zoomed.duration_seconds() < range.duration_seconds());
        assert!(zoomed.start >= range.start && zoomed.end <= range.end);
        assert_eq!(zoomed.duration_seconds(), 69_120);
        assert!(state.pan_chart_time(Page::Cpu, now, None, -100.0));
        let panned = state.chart_window(Page::Cpu, now);
        assert_eq!(panned.start, range.start);
        assert_eq!(panned.end, range.start + zoomed.duration_seconds());
        assert!(state.pan_chart_time(Page::Cpu, now, None, 100.0));
        let right = state.chart_window(Page::Cpu, now);
        assert_eq!(right.end, range.end);
        assert_eq!(right.start, range.end - zoomed.duration_seconds());

        state.set_presentation(Page::Cpu, ChartPresentation::Area);
        assert_eq!(state.chart_window(Page::Cpu, now), right);
        assert!(state.is_inspecting(Page::Cpu));

        assert!(state.resume_chart_view(Page::Cpu));
        assert_eq!(state.chart_window(Page::Cpu, now), range);

        assert!(state.zoom_chart_time(Page::Cpu, now, 0.5, true));
        assert!(state.is_inspecting(Page::Cpu));
        state.set_range(Page::Cpu, Range::Week);
        assert!(!state.is_inspecting(Page::Cpu));
        assert_eq!(
            state.chart_window(Page::Cpu, now).duration_seconds(),
            7 * 24 * 3_600
        );

        state.set_live_window_seconds(Page::Overview, 3_600);
        state.set_chart_height_dip(420);
        assert!(state.inspect_chart_bucket(Page::Overview, now - 1_800, now - 1_200, now, None));
        assert!(state.is_inspecting(Page::Overview));
        state.clear_chart_viewports();
        assert!(!state.is_inspecting(Page::Overview));
        assert_eq!(state.live_window_seconds(Page::Overview), 3_600);
        assert_eq!(state.chart_height_dip(), 420);
    }

    #[test]
    fn page_view_hydrates_live_duration_without_reinterpreting_legacy_zoom() {
        let mut settings = CleanerSettings::default_settings();
        settings.chart_live_window_seconds[Page::Cpu.index()] = 10;
        settings.chart_zooms[Page::Cpu.index()] = Some(ChartWindowSetting {
            start: 0.25,
            end: 0.75,
        });
        let state = PageViewState::from_settings(&settings);
        assert_eq!(state.live_window_seconds(Page::Cpu), 60);
        assert_eq!(
            state.chart_window(Page::Cpu, 1_000_000).duration_seconds(),
            60
        );
        assert_eq!(state.live_window_seconds(Page::Memory), 60);
        assert!((state.zoom(Page::Cpu).start - 0.25).abs() < 1e-9);
        assert!((state.zoom(Page::Cpu).end - 0.75).abs() < 1e-9);

        let mut state = PageViewState::default();
        state.set_live_window_seconds(Page::Gpu, 7_200);
        let saved = state.chart_live_windows();
        assert_eq!(saved[Page::Gpu.index()], 7_200);
        assert_eq!(saved[Page::Cpu.index()], 60);
        let mut settings = CleanerSettings::default_settings();
        settings.chart_live_window_seconds = saved;
        let hydrated = PageViewState::from_settings(&settings);
        assert_eq!(hydrated.live_window_seconds(Page::Gpu), 7_200);
    }

    #[test]
    fn timeline_series_share_buckets_keep_gaps_and_cover_full_window() {
        use crate::sampler::telemetry::ids;
        let shell = layout_shell();
        shell.set_preview_data(false);
        let telemetry = layout_telemetry();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let layout = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&layout);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let base: i64 = 1_800_000_000;
        let mut history = crate::history_store::HistoryStore::new_in_memory();
        assert!(history.record_metric((base + 60) * 1_000, ids::CPU_TOTAL, "percent", 10.0));
        assert!(history.record_metric((base + 86_400) * 1_000, ids::CPU_TOTAL, "percent", 30.0));
        assert!(history.record_metric((base + 60) * 1_000, ids::CPU_KERNEL, "percent", 5.0));
        assert!(history.record_metric((base + 86_400) * 1_000, ids::CPU_KERNEL, "percent", 15.0));
        assert!(history.record_metric((base + 60) * 1_000, ids::CPU_USER, "percent", 5.0));

        let mut view = PageViewState::default();
        view.set_range(Page::Overview, Range::Day);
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
        let series = timeline_series_for_metrics(
            &context,
            &[
                (ids::CPU_TOTAL, MetricUnit::Percent, 11),
                (ids::CPU_KERNEL, MetricUnit::Percent, 12),
                (ids::CPU_USER, MetricUnit::Percent, 13),
            ],
        );
        assert_eq!(series.len(), 3);
        let timestamps: Vec<i64> = series[0].points.iter().map(|point| point.at).collect();
        assert!(!timestamps.is_empty());
        assert!(timestamps.len() <= norlith_core::history::CHART_MAX_BUCKETS);
        for item in &series {
            assert_eq!(item.provenance, Provenance::History);
            assert_eq!(item.points.len(), timestamps.len());
            assert_eq!(
                item.points.iter().map(|point| point.at).collect::<Vec<_>>(),
                timestamps
            );
        }
        let window = context.chart_window();
        assert_eq!(window, HistoryWindow::new(base + 1, base + 86_401));
        let domains = charts::line_domains_with_time(&series, Some(window));
        assert_eq!(domains.x.min, window.start as f64);
        assert_eq!(domains.x.max, window.end as f64);
        assert!(series[0]
            .points
            .first()
            .is_some_and(|point| point.value.is_finite()));
        assert!(series[0]
            .points
            .last()
            .is_some_and(|point| point.value.is_finite()));
        assert!(series[0]
            .points
            .get(series[0].points.len() / 2)
            .is_some_and(|point| !point.value.is_finite()));
        assert_eq!(charts::bar_categories(&series).len(), timestamps.len());

        let finite_total = series[0]
            .points
            .iter()
            .filter(|point| point.value.is_finite())
            .count();
        let finite_user = series[2]
            .points
            .iter()
            .filter(|point| point.value.is_finite())
            .count();
        assert_eq!(finite_total, 2);
        assert_eq!(finite_user, 1);
        for presentation in PAGE_PRESENTATIONS {
            let input = ChartInput {
                title: "CPU",
                unit: MetricUnit::Percent,
                range: Range::Day,
                series: &series,
                labels: &["Total", "Kernel", "User"],
                colors: &[SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal],
                presentation,
                baseline: 0.0,
                full_scale: Some(100.0),
                unavailable_reason: None,
                composition: false,
                time_window: Some(window),
                combo_styles: &[],
                buckets: &[],
                inspecting: false,
                recorded_span: None,
            };
            assert_eq!(
                charts::chart_state(&input),
                norlith_core::chart::ChartState::Ready
            );
            if presentation.is_bar() {
                let bounds = rect(0.0, 0.0, 640.0, 300.0);
                let geometry = charts::bar_geometry(&input, bounds);
                assert!(geometry.categories.len() <= norlith_core::history::CHART_MAX_BUCKETS);
            }
        }
    }

    #[test]
    fn resume_chart_view_hit_is_only_present_while_inspecting() {
        let shell = layout_shell();
        let telemetry = layout_telemetry();
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let shell_layout = crate::ui::shell_layout(1280.0, 900.0, false);
        let viewport = rect(0.0, 0.0, 680.0, 4000.0);
        let pages = [
            Page::Overview,
            Page::Cpu,
            Page::Memory,
            Page::Gpu,
            Page::Npu,
            Page::Storage,
            Page::Battery,
            Page::Network,
        ];
        for page in pages {
            let resume_focus = chart_resume_focus_id(page).expect("resume focus");
            let mut view = PageViewState::default();
            view.set_range(page, Range::Day);
            macro_rules! context_for {
                ($view:expr) => {
                    PageContext {
                        page,
                        shell: &shell,
                        telemetry: &telemetry,
                        previous_telemetry: None,
                        value_tween: 1.0,
                        history: &history,
                        tokens: &tokens,
                        layout: &shell_layout,
                        viewport,
                        viewport_width: width(viewport),
                        viewport_height: height(viewport),
                        content_width: 680.0,
                        scroll_offset: 0.0,
                        motion: &motion,
                        now_ms: 0,
                        hover: None,
                        mouse: None,
                        pressed_action: None,
                        focused: None,
                        view: $view,
                    }
                };
            }
            let following = context_for!(&view);
            assert!(!hit_regions(&following)
                .iter()
                .any(|hit| hit.focus == Some(resume_focus)));

            assert!(view.zoom_chart_time(page, 1_000_000, 0.5, true));
            let inspecting = context_for!(&view);
            let hits = hit_regions(&inspecting);
            let resume: Vec<&HitRegion> = hits
                .iter()
                .filter(|hit| hit.focus == Some(resume_focus))
                .collect();
            assert_eq!(resume.len(), 1, "{page:?} resume hit");
            assert_eq!(
                resume[0].action,
                Action::Command(PageCommand::ResumeChartView)
            );
            let chart = main_chart_bounds(&inspecting).expect("main chart");
            let chart_screen = screen_rect(inspecting.viewport, chart, inspecting.scroll_offset);
            assert!(resume[0].bounds.top >= chart_screen.bottom - 1e-3);
        }
    }

    #[test]
    fn timeline_bucket_metadata_and_inspection_drill_use_finer_retained_resolution() {
        let shell = layout_shell();
        shell.set_preview_data(false);
        let mut telemetry = layout_telemetry();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let shell_layout = crate::ui::shell_layout(1280.0, 900.0, false);
        let viewport = crate::ui::content_viewport(&shell_layout);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let base: i64 = 1_800_000_000 - (1_800_000_000 % 86_400);
        let mut history = crate::history_store::HistoryStore::new_in_memory();
        for minute in 0..60_i64 {
            let at = base + 601_200 + minute * 60;
            assert!(history.record_metric(
                at * 1_000,
                ids::CPU_TOTAL,
                "percent",
                10.0 + minute as f64
            ));
        }
        assert!(history.record_metric((base + 604_799) * 1_000, ids::CPU_TOTAL, "percent", 99.0));
        let mut view = PageViewState::default();
        view.set_range(Page::Overview, Range::Week);
        macro_rules! context_for {
            ($history:expr, $telemetry:expr, $view:expr) => {
                PageContext {
                    page: Page::Overview,
                    shell: &shell,
                    telemetry: $telemetry,
                    previous_telemetry: None,
                    value_tween: 1.0,
                    history: $history,
                    tokens: &tokens,
                    layout: &shell_layout,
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
                    view: $view,
                }
            };
        }
        let metrics = timeline_metrics_for_page(Page::Overview).expect("overview metrics");
        let timeline = {
            let context = context_for!(&history, &telemetry, &view);
            timeline_chart_for_metrics(&context, metrics)
        };
        assert_eq!(timeline.series.len(), 4);
        for item in &timeline.series {
            assert_eq!(item.points.len(), timeline.buckets[0].len());
        }
        let metas = &timeline.buckets[0];
        assert!(!metas.is_empty());
        assert!(metas.len() <= norlith_core::history::CHART_MAX_BUCKETS);
        assert_eq!(metas.first().expect("first bucket").start, base);
        assert_eq!(metas.last().expect("last bucket").end, base + 604_800);
        for pair in metas.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
        }
        assert_eq!(metas[0].resolution, HistoryResolution::Hour);
        assert!(metas.last().expect("last bucket").current);
        let hour = metas
            .iter()
            .find(|meta| meta.start <= base + 601_200 && base + 601_200 < meta.end)
            .copied()
            .expect("last-hour bucket");
        assert_eq!(hour.start, base + 601_200);
        assert!(hour.observations >= 60);
        assert!(metas.iter().any(|meta| meta.observations == 0));
        assert_eq!(timeline.series[0].points.len(), metas.len());
        assert!(timeline.series[0].points[0].value.is_nan());

        let newest = newest_chart_time(telemetry.captured_at, &history);
        assert_eq!(newest, base + 604_800);
        assert!(view.inspect_chart_bucket(
            Page::Overview,
            hour.start,
            hour.end,
            newest,
            history.tracking_started_at()
        ));
        assert_eq!(
            view.viewport(Page::Overview),
            ChartViewport::Inspecting {
                start: hour.start,
                end: hour.end,
            }
        );
        let inspected = {
            let context = context_for!(&history, &telemetry, &view);
            timeline_chart_for_metrics(&context, metrics)
        };
        let minute_metas = &inspected.buckets[0];
        assert_eq!(minute_metas.len(), 60);
        assert_eq!(minute_metas[0].resolution, HistoryResolution::Minute);
        assert_eq!(minute_metas[0].start, hour.start);
        assert_eq!(minute_metas[59].end, hour.end);
        let stamps_before: Vec<i64> = inspected.series[0]
            .points
            .iter()
            .map(|point| point.at)
            .collect();

        assert!(history.record_metric((base + 605_000) * 1_000, ids::CPU_TOTAL, "percent", 55.0));
        telemetry.captured_at = base + 605_000;
        let after_telemetry = {
            let context = context_for!(&history, &telemetry, &view);
            timeline_chart_for_metrics(&context, metrics)
        };
        let stamps_after: Vec<i64> = after_telemetry.series[0]
            .points
            .iter()
            .map(|point| point.at)
            .collect();
        assert_eq!(stamps_before, stamps_after);
        assert_eq!(
            view.viewport(Page::Overview),
            ChartViewport::Inspecting {
                start: hour.start,
                end: hour.end,
            }
        );

        let first_minute = minute_metas[0];
        let newest_now = newest_chart_time(telemetry.captured_at, &history);
        assert!(view.inspect_chart_bucket(
            Page::Overview,
            first_minute.start,
            first_minute.end,
            newest_now,
            history.tracking_started_at()
        ));
        let floor = {
            let context = context_for!(&history, &telemetry, &view);
            timeline_chart_for_metrics(&context, metrics)
        };
        let floor_meta = &floor.buckets[0];
        assert_eq!(floor_meta.len(), 1);
        assert_eq!(floor_meta[0].resolution, HistoryResolution::Minute);
        assert_eq!(floor_meta[0].start, first_minute.start);
        assert_eq!(floor_meta[0].end, first_minute.end);
        assert!(floor_meta[0].observations > 0);
        assert_eq!(floor_meta[0].average, Some(10.0));
        assert_eq!(floor.series[0].points.len(), 1);
        assert_eq!(floor.series[0].points[0].value, 10.0);
        let input = ChartInput {
            title: "CPU",
            unit: MetricUnit::Percent,
            range: view.range(Page::Overview),
            series: &floor.series,
            labels: &[],
            colors: &[],
            presentation: ChartPresentation::Bars,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: Some(HistoryWindow::new(first_minute.start, first_minute.end)),
            combo_styles: &[],
            buckets: &floor.buckets,
            inspecting: true,
            recorded_span: None,
        };
        let status = charts::inspection_status_text(&input).expect("inspection status");
        assert!(status.contains("Only minute averages are available for this period."));
    }

    #[test]
    fn inspection_clamps_to_bounds_and_preserves_transient_chart_state() {
        let now = 1_000_000_i64;
        let mut state = PageViewState::default();
        state.set_range(Page::Cpu, Range::Day);
        state.set_live_window_seconds(Page::Cpu, 5_400);
        state.set_chart_height_dip(480);
        let mut styles = state.combo_styles(Page::Cpu).to_vec();
        styles[0].style = ComboLayerStyle::Line;
        styles[0].overlay = None;
        assert!(state.set_combo_styles(Page::Cpu, &styles));
        state.set_presentation(Page::Cpu, ChartPresentation::Bars);
        let bounds = state.range_window(Page::Cpu, now);
        assert!(state.inspect_chart_bucket(
            Page::Cpu,
            bounds.start + 1_000,
            bounds.end + 5_000,
            now,
            None
        ));
        let window = state.chart_window(Page::Cpu, now);
        assert_eq!(window.start, bounds.start + 1_000);
        assert_eq!(window.end, bounds.end);
        let live = state.live_window_seconds(Page::Cpu);
        let height = state.chart_height_dip();
        let presentation = state.presentation(Page::Cpu);
        let saved_styles = state.combo_styles(Page::Cpu).to_vec();
        assert_eq!(live, 5_400);
        assert_eq!(height, 480);

        assert!(state.resume_chart_view(Page::Cpu));
        assert_eq!(state.viewport(Page::Cpu), ChartViewport::Following);
        assert_eq!(state.chart_window(Page::Cpu, now), bounds);
        let earliest = bounds.start + 500;
        assert!(state.inspect_chart_bucket(
            Page::Cpu,
            bounds.start - 100,
            bounds.start + 1_000,
            now,
            Some(earliest)
        ));
        let clamped = state.chart_window(Page::Cpu, now);
        assert_eq!(clamped.start, earliest);
        assert_eq!(clamped.end, bounds.start + 1_000);
        assert!(!state.inspect_chart_bucket(
            Page::Cpu,
            bounds.start + 2_000,
            bounds.start + 2_000,
            now,
            None
        ));
        assert_eq!(state.live_window_seconds(Page::Cpu), live);
        assert_eq!(state.chart_height_dip(), height);
        assert_eq!(state.presentation(Page::Cpu), presentation);
        assert_eq!(state.combo_styles(Page::Cpu), saved_styles.as_slice());
        assert!(state.resume_chart_view(Page::Cpu));
        assert!(state.inspect_chart_bucket(
            Page::Cpu,
            bounds.start + 1_000,
            bounds.start + 2_000,
            now,
            None
        ));
        assert!(state.is_inspecting(Page::Cpu));
        state.set_range(Page::Cpu, Range::Week);
        assert!(!state.is_inspecting(Page::Cpu));
    }

    #[test]
    fn full_width_range_pans_into_retained_history_and_live_resumes_at_newest() {
        let now = 10 * 86_400_i64;
        let earliest = now - 3 * 86_400;
        let mut state = PageViewState::default();
        state.set_range(Page::Cpu, Range::Day);
        // Without earlier history there is nowhere to pan.
        assert!(!state.pan_chart_time(Page::Cpu, now, None, -1.0));
        assert!(!state.is_inspecting(Page::Cpu));
        // With retained history a full-width Day window pans back without zooming.
        assert!(state.pan_chart_time(Page::Cpu, now, Some(earliest), -1.0));
        let panned = state.chart_window(Page::Cpu, now);
        assert_eq!(panned.duration_seconds(), 86_400);
        assert!(panned.start < now - 86_400);
        assert!(panned.start >= earliest);

        // On Live, panning back leaves following; panning forward to the newest
        // edge resumes following again with the remembered window.
        state.set_range(Page::Cpu, Range::Live);
        state.set_live_window_seconds(Page::Cpu, 3_600);
        assert!(state.pan_chart_time(Page::Cpu, now, Some(earliest), -5.0));
        assert!(state.is_inspecting(Page::Cpu));
        assert!(state.pan_chart_time(Page::Cpu, now, Some(earliest), 100.0));
        assert!(!state.is_inspecting(Page::Cpu));
        assert_eq!(
            state.chart_window(Page::Cpu, now),
            HistoryWindow::new(now - 3_600, now)
        );
    }

    #[test]
    fn full_scroll_pages_keep_hits_inside_viewport_and_layout_height_stable() {
        let shell = layout_shell();
        let telemetry = layout_telemetry();
        let history = crate::history_store::HistoryStore::new_in_memory();
        let tokens = crate::ui::tokens::for_theme(norlith_core::settings::AppTheme::Light, true);
        let window = crate::ui::shell_layout(760.0, 620.0, false);
        let viewport = crate::ui::content_viewport(&window);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let mut motion = MotionState::new(true);
        motion.snap_all(0);
        let view = PageViewState::default();
        for page in Page::ALL {
            shell.navigate(page);
            let measure = |offset: f32| PageContext {
                page,
                shell: &shell,
                telemetry: &telemetry,
                previous_telemetry: None,
                value_tween: 1.0,
                history: &history,
                tokens: &tokens,
                layout: &window,
                viewport,
                viewport_width: (viewport.right - viewport.left).max(0.0),
                viewport_height,
                content_width: page_content_width(viewport),
                scroll_offset: offset,
                motion: &motion,
                now_ms: 0,
                hover: None,
                mouse: None,
                pressed_action: None,
                focused: None,
                view: &view,
            };
            let content = content_height(&measure(0.0));
            assert!(content.is_finite() && content >= 0.0, "{page:?}");
            let max_scroll = (content - viewport_height).max(0.0);
            let steps = if max_scroll > 0.0 { 4 } else { 1 };
            for step in 0..=steps {
                let offset = max_scroll * step as f32 / steps as f32;
                let context = measure(offset);
                assert!(
                    (content_height(&context) - content).abs() < 0.01,
                    "{page:?} layout height changed while scrolling"
                );
                for hit in hit_regions(&context) {
                    assert!(hit.bounds.left.is_finite() && hit.bounds.top.is_finite());
                    assert!(hit.bounds.right > hit.bounds.left, "{page:?}");
                    assert!(hit.bounds.bottom > hit.bounds.top, "{page:?}");
                    assert!(hit.bounds.left >= viewport.left - 1.0, "{page:?}");
                    assert!(hit.bounds.right <= viewport.right + 1.0, "{page:?}");
                    assert!(hit.bounds.top >= viewport.top - 1.0, "{page:?}");
                    assert!(hit.bounds.bottom <= viewport.bottom + 1.0, "{page:?}");
                }
            }
        }
    }
}
