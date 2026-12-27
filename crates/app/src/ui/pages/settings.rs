//! Settings page: appearance/display, charts, rail style/items/preview,
//! alerts and quiet hours, a link to the Schedule page, protected processes
//! and data actions, with a compact section jump bar.

use norlith_core::operations::{MemoryOperation, MemoryOperationCatalog};
use norlith_core::rail::{
    RailLayout, RailMetric, RailVariant, RailVisualStyle, RectF, GRIP_SPACE_DIP,
};
use norlith_core::settings::{
    clamp_chart_height_dip, clamp_rail_position_percent, AppTheme, ChartFillDirection,
    CleanerSettings, IconPack, RailAccent, RailAccentSlot, RailEdge, RailTheme, RetentionMode,
    APP_TEXT_SCALE_MAX_PERCENT, APP_TEXT_SCALE_MIN_PERCENT, APP_UI_SCALE_MAX_PERCENT,
    APP_UI_SCALE_MIN_PERCENT, CHART_HEIGHT_DEFAULT_DIP, CHART_HEIGHT_MAX_DIP, CHART_HEIGHT_MIN_DIP,
    CHART_HEIGHT_STEP_DIP, RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP, RAIL_TEXT_SCALE_MAX_PERCENT,
    RAIL_TEXT_SCALE_MIN_PERCENT, UPDATE_LATENCY_OPTIONS_MS,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::rail_paint;
use crate::state::{
    next_rail_size, next_scale_step, quiet_window_preset_index, AlertField, AutoStart, PageCommand,
    RailTimingField, APP_TEXT_SCALE_STEPS, APP_UI_SCALE_STEPS, PROTECTED_PROCESS_CANDIDATES,
    QUIET_WINDOW_PRESET_LABELS, RAIL_SIZE_STEPS, RAIL_TEXT_SCALE_STEPS,
};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5, TYPE_CAPTION,
    TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, clamp_scroll_offset, dropdown_layout, height, rect, segment_rect, solid, width,
    ButtonKind, Canvas, ChipTone, TextAlign,
};

use super::{
    add_hit, alert_detail, alert_summary, clip_rect, command_hit, draw_card_title,
    draw_command_button_icon, draw_page_heading, page_header_layout, paint_button_feedback,
    paint_icon_button_feedback, screen_rect, with_card_entrance, Action, HitRegion, PageContext,
    PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const THEMES: [AppTheme; 4] = [
    AppTheme::Light,
    AppTheme::Dark,
    AppTheme::Amoled,
    AppTheme::System,
];

const THEME_LABELS: [&str; 4] = ["Light", "Dark", "AMOLED", "System"];
const ICON_PACK_LABELS: [&str; 3] = ["Lucide", "Tabler", "Classic"];
const ICON_PACK_CAPTION: &str =
    "Lucide and Tabler are open-source line sets; Classic is the original hand-drawn set.";
const ICON_PACK_CAPTION_HEIGHT: f32 = 30.0;
const ICON_PACK_CAPTION_LINE_HEIGHT: f32 = 14.0;
const ICON_PACK_PREVIEWS: [(Icon, IconPack); 3] = [
    (Icon::Palette, IconPack::Lucide),
    (Icon::Palette, IconPack::Tabler),
    (Icon::Palette, IconPack::Classic),
];
const EDGE_LABELS: [&str; 2] = ["Left", "Right"];
const RETENTION_LABELS: [&str; 4] = ["All", "1 year", "6 months", "3 months"];
const PROTECTED_LABELS: [&str; 3] = [
    "Protect explorer.exe",
    "Protect csrss.exe",
    "Protect dwm.exe",
];

const THEME_FOCUS: FocusId = FocusId::new("settings-theme");
const ICON_PACK_FOCUS: FocusId = FocusId::new("settings-icon-pack");
const DARK_STYLE_FOCUS: FocusId = FocusId::new("settings-dark-style");
const START_FOCUS: FocusId = FocusId::new("settings-start-with-windows");
const TRAY_FOCUS: FocusId = FocusId::new("settings-close-to-tray");
const RAIL_FOCUS: FocusId = FocusId::new("settings-rail");
const RAIL_MUSIC_AUTOHIDE_FOCUS: FocusId = FocusId::new("settings-rail-music-autohide");
const RAIL_VARIANT_FOCUS: FocusId = FocusId::new("settings-rail-variant");
const RAIL_THEME_FOCUS: FocusId = FocusId::new("settings-rail-theme");
const RAIL_GRADIENT_FOCUS: FocusId = FocusId::new("settings-rail-gradient");
const RAIL_ACCENT_FOCUS: [FocusId; 8] = [
    FocusId::new("settings-rail-accent-0"),
    FocusId::new("settings-rail-accent-1"),
    FocusId::new("settings-rail-accent-2"),
    FocusId::new("settings-rail-accent-3"),
    FocusId::new("settings-rail-accent-4"),
    FocusId::new("settings-rail-accent-5"),
    FocusId::new("settings-rail-accent-6"),
    FocusId::new("settings-rail-accent-7"),
];
const RAIL_TIMING_MINUS_FOCUS: [FocusId; 4] = [
    FocusId::new("settings-rail-dwell-minus"),
    FocusId::new("settings-rail-grace-minus"),
    FocusId::new("settings-rail-retract-minus"),
    FocusId::new("settings-toast-minus"),
];
const RAIL_TIMING_PLUS_FOCUS: [FocusId; 4] = [
    FocusId::new("settings-rail-dwell-plus"),
    FocusId::new("settings-rail-grace-plus"),
    FocusId::new("settings-rail-retract-plus"),
    FocusId::new("settings-toast-plus"),
];
const RAIL_EDGE_FOCUS: FocusId = FocusId::new("settings-rail-edge");
const RAIL_SIZE_FOCUS: FocusId = FocusId::new("settings-rail-size");
const RAIL_TEXT_SCALE_FOCUS: FocusId = FocusId::new("settings-rail-text-scale");
const APP_UI_SCALE_FOCUS: FocusId = FocusId::new("settings-app-ui-scale");
const APP_TEXT_SCALE_FOCUS: FocusId = FocusId::new("settings-app-text-scale");
const RAIL_STYLE_FOCUS: FocusId = FocusId::new("settings-rail-style");
const RAIL_ITEM_UP_FOCUS: [FocusId; 6] = [
    FocusId::new("settings-rail-item-up-0"),
    FocusId::new("settings-rail-item-up-1"),
    FocusId::new("settings-rail-item-up-2"),
    FocusId::new("settings-rail-item-up-3"),
    FocusId::new("settings-rail-item-up-4"),
    FocusId::new("settings-rail-item-up-5"),
];
const RAIL_ITEM_DOWN_FOCUS: [FocusId; 6] = [
    FocusId::new("settings-rail-item-down-0"),
    FocusId::new("settings-rail-item-down-1"),
    FocusId::new("settings-rail-item-down-2"),
    FocusId::new("settings-rail-item-down-3"),
    FocusId::new("settings-rail-item-down-4"),
    FocusId::new("settings-rail-item-down-5"),
];
const RAIL_ITEM_TOGGLE_FOCUS: [FocusId; 6] = [
    FocusId::new("settings-rail-item-toggle-0"),
    FocusId::new("settings-rail-item-toggle-1"),
    FocusId::new("settings-rail-item-toggle-2"),
    FocusId::new("settings-rail-item-toggle-3"),
    FocusId::new("settings-rail-item-toggle-4"),
    FocusId::new("settings-rail-item-toggle-5"),
];
const UPDATE_LATENCY_FOCUS: FocusId = FocusId::new("settings-update-latency");
const ALERTS_FOCUS: FocusId = FocusId::new("settings-alerts-enabled");
const MEMORY_MINUS_FOCUS: FocusId = FocusId::new("settings-alert-memory-minus");
const MEMORY_PLUS_FOCUS: FocusId = FocusId::new("settings-alert-memory-plus");
const DISK_MINUS_FOCUS: FocusId = FocusId::new("settings-alert-disk-minus");
const DISK_PLUS_FOCUS: FocusId = FocusId::new("settings-alert-disk-plus");
const BATTERY_LOW_MINUS_FOCUS: FocusId = FocusId::new("settings-alert-battery-low-minus");
const BATTERY_LOW_PLUS_FOCUS: FocusId = FocusId::new("settings-alert-battery-low-plus");
const BATTERY_HEALTH_MINUS_FOCUS: FocusId = FocusId::new("settings-alert-battery-health-minus");
const BATTERY_HEALTH_PLUS_FOCUS: FocusId = FocusId::new("settings-alert-battery-health-plus");
const COOLDOWN_MINUS_FOCUS: FocusId = FocusId::new("settings-alert-cooldown-minus");
const COOLDOWN_PLUS_FOCUS: FocusId = FocusId::new("settings-alert-cooldown-plus");
const HYSTERESIS_MINUS_FOCUS: [FocusId; 4] = [
    FocusId::new("settings-hysteresis-memory-minus"),
    FocusId::new("settings-hysteresis-disk-minus"),
    FocusId::new("settings-hysteresis-battery-low-minus"),
    FocusId::new("settings-hysteresis-battery-health-minus"),
];
const HYSTERESIS_PLUS_FOCUS: [FocusId; 4] = [
    FocusId::new("settings-hysteresis-memory-plus"),
    FocusId::new("settings-hysteresis-disk-plus"),
    FocusId::new("settings-hysteresis-battery-low-plus"),
    FocusId::new("settings-hysteresis-battery-health-plus"),
];
const QUIET_START_MINUS_FOCUS: FocusId = FocusId::new("settings-quiet-start-minus");
const QUIET_START_PLUS_FOCUS: FocusId = FocusId::new("settings-quiet-start-plus");
const QUIET_END_MINUS_FOCUS: FocusId = FocusId::new("settings-quiet-end-minus");
const QUIET_END_PLUS_FOCUS: FocusId = FocusId::new("settings-quiet-end-plus");
const TRAY_NOTIFY_FOCUS: FocusId = FocusId::new("settings-tray-notifications");
const QUIET_MODE_FOCUS: FocusId = FocusId::new("settings-quiet-mode");
const QUIET_WINDOW_FOCUS: FocusId = FocusId::new("settings-quiet-window");
const PROTECTED_FOCUS: [FocusId; 3] = [
    FocusId::new("settings-protected-0"),
    FocusId::new("settings-protected-1"),
    FocusId::new("settings-protected-2"),
];
pub const PROTECTED_NAME_FOCUS: FocusId = FocusId::new("settings-protected-name");
pub const PROTECTED_NAME_ADD_FOCUS: FocusId = FocusId::new("settings-protected-name-add");
/// Focus id of the pinned Settings section picker field.
pub const SETTINGS_SECTION_PICKER_FOCUS: FocusId = FocusId::new("settings-section-picker");
const CUSTOM_PROTECTED_FOCUS: [FocusId; 3] = [
    FocusId::new("settings-protected-custom-0"),
    FocusId::new("settings-protected-custom-1"),
    FocusId::new("settings-protected-custom-2"),
];
const ACK_FOCUS: FocusId = FocusId::new("settings-acknowledge-alerts");
const CLEAR_HISTORY_FOCUS: FocusId = FocusId::new("settings-clear-history");
const RETENTION_FOCUS: FocusId = FocusId::new("settings-retention");
const REPLAY_WELCOME_FOCUS: FocusId = FocusId::new("settings-replay-welcome");
const REPLAY_WHATS_NEW_FOCUS: FocusId = FocusId::new("settings-replay-whats-new");
const CLEAR_USAGE_FOCUS: FocusId = FocusId::new("settings-clear-usage");
const IMPORT_FOCUS: FocusId = FocusId::new("settings-import-legacy");
const COPY_FOCUS: FocusId = FocusId::new("settings-copy-diagnostics");
const SCHEDULE_LINK_FOCUS: FocusId = FocusId::new("settings-open-schedule");
const RECORDER_TOGGLE_FOCUS: FocusId = FocusId::new("settings-recorder-toggle");
const RECORDER_BUTTON_FOCUS: [FocusId; 4] = [
    FocusId::new("settings-recorder-start"),
    FocusId::new("settings-recorder-stop"),
    FocusId::new("settings-recorder-remove"),
    FocusId::new("settings-recorder-delete-data"),
];
pub(crate) const CHART_FILL_FOCUS: [FocusId; 3] = [
    FocusId::new("settings-chart-fill-from-left"),
    FocusId::new("settings-chart-fill-center"),
    FocusId::new("settings-chart-fill-from-right"),
];
pub(crate) const CHART_HEIGHT_MINUS_FOCUS: FocusId = FocusId::new("settings-chart-height-minus");
pub(crate) const CHART_HEIGHT_PLUS_FOCUS: FocusId = FocusId::new("settings-chart-height-plus");
pub(crate) const CHART_HEIGHT_RESET_FOCUS: FocusId = FocusId::new("settings-chart-height-reset");

/// One of the six Settings sections, in visual order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Charts,
    Rail,
    Alerts,
    Schedule,
    Data,
}

impl Default for SettingsSection {
    fn default() -> Self {
        Self::Appearance
    }
}

impl SettingsSection {
    pub const COUNT: usize = 6;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Appearance,
        Self::Charts,
        Self::Rail,
        Self::Alerts,
        Self::Schedule,
        Self::Data,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Charts => 1,
            Self::Rail => 2,
            Self::Alerts => 3,
            Self::Schedule => 4,
            Self::Data => 5,
        }
    }

    /// Full section name used for headings and accessible names.
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance & display",
            Self::Charts => "Charts",
            Self::Rail => "Edge rail",
            Self::Alerts => "Alerts & quiet hours",
            Self::Schedule => "Schedule",
            Self::Data => "Data & maintenance",
        }
    }

    /// Short label that fits a compact jump-bar chip.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Charts => "Charts",
            Self::Rail => "Edge rail",
            Self::Alerts => "Alerts",
            Self::Schedule => "Schedule",
            Self::Data => "Data",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Charts => "charts",
            Self::Rail => "rail",
            Self::Alerts => "alerts",
            Self::Schedule => "schedule",
            Self::Data => "data",
        }
    }

    pub const fn focus_id(self) -> FocusId {
        match self {
            Self::Appearance => FocusId::new("settings-jump-appearance"),
            Self::Charts => FocusId::new("settings-jump-charts"),
            Self::Rail => FocusId::new("settings-jump-rail"),
            Self::Alerts => FocusId::new("settings-jump-alerts"),
            Self::Schedule => FocusId::new("settings-jump-schedule"),
            Self::Data => FocusId::new("settings-jump-data"),
        }
    }
}

/// Settings uses one readable column even when the window is wider.
pub const SETTINGS_COLUMN_MAX_WIDTH: f32 = 880.0;

const TOGGLE_ROW_HEIGHT: f32 = 56.0;
const SEGMENT_ROW_HEIGHT: f32 = 64.0;
const ADJUST_ROW_HEIGHT: f32 = 48.0;
const ACCENT_ROW_HEIGHT: f32 = 44.0;
const SECTION_LABEL_HEIGHT: f32 = 28.0;
const RAIL_SIZE_ROW_HEIGHT: f32 = 78.0;
const RAIL_ITEM_ROW_HEIGHT: f32 = 42.0;
const UPDATE_LATENCY_ROW_HEIGHT: f32 = 78.0;
const BUTTON_HEIGHT: f32 = 36.0;
const RAIL_PREVIEW_HEIGHT: f32 = 260.0;
/// Number of rail theme chips in the picker; one per preset.
const RAIL_THEME_CHIP_COUNT: usize = RailTheme::ALL.len();
const RAIL_THEME_CHIP_HEIGHT: f32 = 40.0;
const RAIL_THEME_CHIP_GAP: f32 = 8.0;
const RAIL_THEME_CHIP_TOP: f32 = 28.0;
const JUMP_CHIP_HEIGHT: f32 = 30.0;
const JUMP_CHIP_GAP: f32 = SPACE_2;
const CHART_TILE_MIN_WIDTH: f32 = 150.0;
const CHART_TILE_DIAGRAM_HEIGHT: f32 = 52.0;

pub(crate) fn rail_preview_geometry_at(
    frame: D2D_RECT_F,
    rail_size_dip: u32,
    edge: RailEdge,
    position_percent: u8,
    music_visible: bool,
) -> RailLayout {
    let scale = (height(frame) / 600.0).max(0.001);
    let work = RectF::new(0.0, 0.0, (width(frame) / scale).max(1.0), 600.0);
    let mut layout = RailLayout::compute_at_with_music(
        work,
        96.0,
        rail_size_dip,
        edge,
        position_percent,
        music_visible,
    );
    layout.scale *= scale;
    layout.window.left = -frame.left;
    layout.window.top = -frame.top;
    layout
}

/// Maps a pointer's vertical position over the Settings rail preview to the
/// persisted rail position percentage.
pub fn rail_preview_percent_for_y(
    frame: D2D_RECT_F,
    rail_size_dip: u32,
    y: f32,
    music_visible: bool,
) -> u8 {
    let layout = rail_preview_geometry_at(frame, rail_size_dip, RailEdge::Left, 0, music_visible);
    let travel = layout.travel();
    if !travel.is_finite() || travel <= 0.0 {
        return 50;
    }
    let desired_top =
        ((y - frame.top) / layout.scale - GRIP_SPACE_DIP - 1.0 - layout.slab.height * 0.5)
            .clamp(0.0, travel);
    clamp_rail_position_percent((desired_top / travel * 100.0).round() as u32)
}

fn rail_preview_heading_text(edge: RailEdge, rail_size_dip: u32) -> String {
    let edge_label = match edge {
        RailEdge::Left => "left",
        RailEdge::Right => "right",
    };
    format!("Rail preview — {edge_label} edge, {rail_size_dip} DIP")
}

fn rail_preview_note_text(rail_enabled: bool, suppressed: bool) -> String {
    if suppressed {
        "Preview only - suppressed while quiet mode or fullscreen is active.".to_string()
    } else if rail_enabled {
        "Preview reflects saved style; rail changes apply immediately.".to_string()
    } else {
        "Edge rail is currently off. Preview only; changes apply immediately.".to_string()
    }
}

/// One label, detail line and switch row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub detail: D2D_RECT_F,
    pub toggle: D2D_RECT_F,
}

/// One label above a segmented control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentRowLayout {
    pub label: D2D_RECT_F,
    pub control: D2D_RECT_F,
}

/// One label, value and minus/plus button row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdjustRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub value: D2D_RECT_F,
    pub minus: D2D_RECT_F,
    pub plus: D2D_RECT_F,
    pub slider: D2D_RECT_F,
}

/// One label, value and minus/plus/reset row for the shared chart height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartHeightRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub value: D2D_RECT_F,
    pub minus: D2D_RECT_F,
    pub plus: D2D_RECT_F,
    pub reset: D2D_RECT_F,
}

/// One label and value field clicked to cycle a color accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailAccentRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub value: D2D_RECT_F,
}

/// Measured content-space geometry of the Settings page.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsLayout {
    pub header: D2D_RECT_F,
    pub alert_card: D2D_RECT_F,
    pub alert_chip: D2D_RECT_F,
    pub alert_detail: D2D_RECT_F,
    pub alert_ack: D2D_RECT_F,
    pub selected_section: SettingsSection,
    pub section_picker_caption: D2D_RECT_F,
    pub section_picker: D2D_RECT_F,
    /// Active alert count chip beside the picker; empty when alerts are clear.
    pub section_alert_badge: D2D_RECT_F,
    /// Content-space top of the scrolling section body; everything above it
    /// (heading, alert card and section picker) stays fixed while scrolling.
    pub body_top: f32,
    pub appearance_card: D2D_RECT_F,
    pub appearance_title: D2D_RECT_F,
    pub appearance_subtitle: D2D_RECT_F,
    pub theme_row: SegmentRowLayout,
    pub icon_pack_row: SegmentRowLayout,
    pub icon_pack_caption: D2D_RECT_F,
    pub dark_style_row: SegmentRowLayout,
    pub start_row: ToggleRowLayout,
    pub tray_row: ToggleRowLayout,
    pub app_ui_scale_row: AdjustRowLayout,
    pub app_text_scale_row: AdjustRowLayout,
    pub chart_card: D2D_RECT_F,
    pub chart_title: D2D_RECT_F,
    pub chart_subtitle: D2D_RECT_F,
    pub chart_fill_label: D2D_RECT_F,
    pub chart_fill_tiles: [D2D_RECT_F; 3],
    pub chart_height_row: ChartHeightRowLayout,
    pub rail_card: D2D_RECT_F,
    pub rail_title: D2D_RECT_F,
    pub rail_subtitle: D2D_RECT_F,
    pub rail_enabled_row: ToggleRowLayout,
    pub rail_music_autohide_row: ToggleRowLayout,
    pub rail_edge_row: SegmentRowLayout,
    pub rail_style_row: SegmentRowLayout,
    pub rail_variant_row: SegmentRowLayout,
    pub rail_theme_row: SegmentRowLayout,
    pub rail_theme_chips: [D2D_RECT_F; RAIL_THEME_CHIP_COUNT],
    pub rail_gradient_row: ToggleRowLayout,
    pub rail_items_title: D2D_RECT_F,
    pub rail_item_rows: [RailItemRowLayout; 6],
    pub rail_size_row: AdjustRowLayout,
    pub rail_text_scale_row: AdjustRowLayout,
    pub update_latency_row: UpdateLatencyRowLayout,
    pub rail_accents_title: D2D_RECT_F,
    pub rail_accent_rows: [RailAccentRowLayout; 8],
    pub rail_timing_title: D2D_RECT_F,
    pub rail_timing_rows: [AdjustRowLayout; 4],
    pub rail_preview_heading: D2D_RECT_F,
    pub rail_preview: D2D_RECT_F,
    pub rail_preview_note: D2D_RECT_F,
    pub alerts_card: D2D_RECT_F,
    pub alerts_title: D2D_RECT_F,
    pub alerts_subtitle: D2D_RECT_F,
    pub alerts_enabled_row: ToggleRowLayout,
    pub threshold_rows: [AdjustRowLayout; 4],
    pub cooldown_row: AdjustRowLayout,
    pub hysteresis_title: D2D_RECT_F,
    pub hysteresis_rows: [AdjustRowLayout; 4],
    pub tray_notify_row: ToggleRowLayout,
    pub quiet_mode_row: ToggleRowLayout,
    pub quiet_hours_row: SegmentRowLayout,
    pub quiet_start_row: AdjustRowLayout,
    pub quiet_end_row: AdjustRowLayout,
    pub schedule_card: D2D_RECT_F,
    pub schedule_title: D2D_RECT_F,
    pub schedule_subtitle: D2D_RECT_F,
    pub schedule_link: D2D_RECT_F,
    pub data_card: D2D_RECT_F,
    pub data_title: D2D_RECT_F,
    pub data_subtitle: D2D_RECT_F,
    pub retention_row: SegmentRowLayout,
    pub protected_rows: [ToggleRowLayout; 3],
    pub protected_name_label: D2D_RECT_F,
    pub protected_name_hint: D2D_RECT_F,
    pub protected_name_field: D2D_RECT_F,
    pub protected_name_add: D2D_RECT_F,
    pub custom_protected_rows: Vec<ProtectedNameRowLayout>,
    pub custom_protected_empty: Option<D2D_RECT_F>,
    pub data_buttons: [D2D_RECT_F; 4],
    pub replay_buttons: [D2D_RECT_F; 2],
    pub history_note: D2D_RECT_F,
    pub import_note: D2D_RECT_F,
    pub recorder_card: D2D_RECT_F,
    pub recorder_title: D2D_RECT_F,
    pub recorder_subtitle: D2D_RECT_F,
    pub recorder_toggle: ToggleRowLayout,
    pub recorder_status: D2D_RECT_F,
    pub recorder_summary: D2D_RECT_F,
    pub recorder_message: D2D_RECT_F,
    pub recorder_buttons: [D2D_RECT_F; 4],
    pub content_height: f32,
}

/// One custom protected executable row: name label and its Remove button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProtectedNameRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub remove: D2D_RECT_F,
}

/// One row in the rail item visibility and order editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailItemRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub up: D2D_RECT_F,
    pub down: D2D_RECT_F,
    pub toggle: D2D_RECT_F,
}

fn rail_item_row(y: f32, left: f32, right: f32) -> RailItemRowLayout {
    let row = rect(left, y, right, y + RAIL_ITEM_ROW_HEIGHT);
    let toggle = rect((right - 66.0).max(left), y + 5.0, right, y + 35.0);
    let down = rect(
        (toggle.left - SPACE_2 - 32.0).max(left),
        y + 5.0,
        (toggle.left - SPACE_2).max(left),
        y + 35.0,
    );
    let up = rect(
        (down.left - SPACE_1 - 32.0).max(left),
        y + 5.0,
        (down.left - SPACE_1).max(left),
        y + 35.0,
    );
    let label = rect(left, y + 8.0, (up.left - SPACE_2).max(left), y + 32.0);
    RailItemRowLayout {
        row,
        label,
        up,
        down,
        toggle,
    }
}

/// Enabled rail items in their order followed by hidden items in catalog
/// order, so every reading is reachable from the same six-row editor.
fn rail_item_display(enabled: &[RailMetric]) -> Vec<(RailMetric, bool)> {
    let mut rows: Vec<(RailMetric, bool)> = enabled.iter().map(|metric| (*metric, true)).collect();
    for metric in RailMetric::ALL {
        if !enabled.contains(&metric) {
            rows.push((metric, false));
        }
    }
    rows.truncate(6);
    rows
}

/// Layout of the update-latency dropdown row and its open option list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpdateLatencyRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub field: D2D_RECT_F,
}

fn update_latency_row(y: f32, left: f32, right: f32) -> UpdateLatencyRowLayout {
    let row = rect(left, y, right, y + UPDATE_LATENCY_ROW_HEIGHT);
    let label = rect(left, y + 2.0, right, y + 26.0);
    let field = rect(left, y + 30.0, (left + 200.0).min(right), y + 64.0);
    UpdateLatencyRowLayout { row, label, field }
}

fn latency_label(ms: u32) -> String {
    if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", ms as f32 / 1000.0)
    }
}

fn latency_index(ms: u32) -> usize {
    UPDATE_LATENCY_OPTIONS_MS
        .iter()
        .position(|option| *option == ms)
        .unwrap_or(1)
}

fn toggle_row(y: f32, left: f32, right: f32) -> ToggleRowLayout {
    let row = rect(left, y, right, y + TOGGLE_ROW_HEIGHT);
    let toggle = rect(right - 44.0, y + 16.0, right, y + 40.0);
    let text_right = (toggle.left - SPACE_3).max(left);
    let label = rect(left, y + 8.0, text_right, y + 26.0);
    let detail = rect(left, y + 30.0, text_right, y + 46.0);
    ToggleRowLayout {
        row,
        label,
        detail,
        toggle,
    }
}

fn segment_row(y: f32, left: f32, right: f32) -> SegmentRowLayout {
    SegmentRowLayout {
        label: rect(left, y + 4.0, right, y + 22.0),
        control: rect(left, y + 28.0, right, y + 60.0),
    }
}

/// Columns the rail theme chip grid uses at a given inner width, so every
/// preset label fits without clipping at 760 px and narrower widths.
fn rail_theme_columns(inner_width: f32) -> usize {
    if inner_width >= 640.0 {
        4
    } else if inner_width >= 460.0 {
        3
    } else if inner_width >= 240.0 {
        2
    } else {
        1
    }
}

/// Lays out the rail theme picker as a wrapping chip grid. The row's control
/// bounds span the whole grid; chips follow `RailTheme::ALL` order.
fn rail_theme_picker(y: f32, left: f32, right: f32) -> RailThemePickerLayout {
    let count = RailTheme::ALL.len().min(RAIL_THEME_CHIP_COUNT);
    let inner_width = (right - left).max(0.0);
    let columns = rail_theme_columns(inner_width).clamp(1, count.max(1));
    let gap = RAIL_THEME_CHIP_GAP;
    let chip_width = ((inner_width - gap * (columns as f32 - 1.0)) / columns as f32).max(0.0);
    let rows = count.div_ceil(columns);
    let top = y + RAIL_THEME_CHIP_TOP;
    let mut chips = [rect(0.0, 0.0, 0.0, 0.0); RAIL_THEME_CHIP_COUNT];
    for (index, chip) in chips.iter_mut().enumerate() {
        let row = index / columns;
        let column = index % columns;
        let chip_left = left + column as f32 * (chip_width + gap);
        let chip_top = top + row as f32 * (RAIL_THEME_CHIP_HEIGHT + gap);
        *chip = rect(
            chip_left,
            chip_top,
            chip_left + chip_width,
            chip_top + RAIL_THEME_CHIP_HEIGHT,
        );
    }
    let gap_total = rows.saturating_sub(1) as f32 * gap;
    let grid_height = rows as f32 * RAIL_THEME_CHIP_HEIGHT + gap_total;
    RailThemePickerLayout {
        row: SegmentRowLayout {
            label: rect(left, y + 4.0, right, y + 22.0),
            control: rect(left, top, right, top + grid_height),
        },
        chips,
        height: RAIL_THEME_CHIP_TOP + grid_height,
    }
}

/// Measured rail theme picker: label row, chip bounds and total height.
struct RailThemePickerLayout {
    row: SegmentRowLayout,
    chips: [D2D_RECT_F; RAIL_THEME_CHIP_COUNT],
    height: f32,
}

fn adjust_row(y: f32, left: f32, right: f32) -> AdjustRowLayout {
    let row = rect(left, y, right, y + ADJUST_ROW_HEIGHT);
    let plus = rect((right - 32.0).max(left), y + 8.0, right, y + 40.0);
    let value = rect(
        (plus.left - SPACE_1 - 64.0).max(left),
        y + 8.0,
        plus.left - SPACE_1,
        y + 40.0,
    );
    let minus = rect(
        (value.left - SPACE_1 - 32.0).max(left),
        y + 8.0,
        value.left - SPACE_1,
        y + 40.0,
    );
    let label = rect(left, y + 8.0, (minus.left - SPACE_2).max(left), y + 40.0);
    AdjustRowLayout {
        row,
        label,
        value,
        minus,
        plus,
        slider: rect(0.0, 0.0, 0.0, 0.0),
    }
}

fn rail_size_row(y: f32, left: f32, right: f32) -> AdjustRowLayout {
    let row = rect(left, y, right, y + RAIL_SIZE_ROW_HEIGHT);
    let label = rect(left, y + 2.0, right, y + 28.0);
    let value = rect((right - 96.0).max(left), y + 2.0, right, y + 28.0);
    let minus = rect(left, y + 36.0, left + 34.0, y + 70.0);
    let plus = rect((right - 34.0).max(left), y + 36.0, right, y + 70.0);
    let slider = rect(
        (minus.right + SPACE_2).min(right),
        y + 36.0,
        (plus.left - SPACE_2).max(minus.right + SPACE_2),
        y + 70.0,
    );
    AdjustRowLayout {
        row,
        label,
        value,
        minus,
        plus,
        slider,
    }
}

fn scale_slider_row(y: f32, left: f32, right: f32) -> AdjustRowLayout {
    rail_size_row(y, left, right)
}

fn rail_accent_row(y: f32, left: f32, right: f32) -> RailAccentRowLayout {
    let row = rect(left, y, right, y + ACCENT_ROW_HEIGHT - 4.0);
    let value = rect((right - 176.0).max(left), y + 4.0, right, y + 36.0);
    let label = rect(left, y + 4.0, (value.left - SPACE_2).max(left), y + 36.0);
    RailAccentRowLayout { row, label, value }
}

fn format_timing_ms(ms: u32) -> String {
    format!("{ms} ms")
}

fn format_quiet_minute(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn timing_specs() -> [(RailTimingField, &'static str, i32); 4] {
    [
        (RailTimingField::Dwell, "Activation delay", 20),
        (RailTimingField::CloseGrace, "Close grace", 50),
        (RailTimingField::Retract, "Retract time", 20),
        (RailTimingField::Toast, "Toast duration", 250),
    ]
}

fn timing_value(settings: &norlith_core::settings::CleanerSettings, field: RailTimingField) -> u32 {
    match field {
        RailTimingField::Dwell => settings.rail_dwell_ms,
        RailTimingField::CloseGrace => settings.rail_close_grace_ms,
        RailTimingField::Retract => settings.rail_retract_ms,
        RailTimingField::Toast => settings.toast_duration_ms,
    }
}

fn sanitize_text_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.8, 2.0)
    } else {
        1.0
    }
}

/// Approximate rendered width of a short label at a known text scale.
fn estimate_text_width(value: &str, font_size: f32, scale: f32) -> f32 {
    value.chars().count() as f32 * font_size * 0.62 * sanitize_text_scale(scale)
}

/// Lays out the pinned section picker caption and dropdown field. The field
/// sizes to a readable maximum width so labels stay whole at large text.
fn section_picker_layout(
    y: f32,
    left: f32,
    right: f32,
    text_scale: f32,
) -> (D2D_RECT_F, D2D_RECT_F) {
    let scale = sanitize_text_scale(text_scale);
    let inner_width = (right - left).max(0.0);
    let caption_height = (16.0 * scale).clamp(16.0, 22.0);
    let caption = rect(left, y, right, y + caption_height);
    let field_height = (40.0 * scale).clamp(40.0, 52.0);
    let field_width = inner_width.min(360.0_f32.max(180.0 * scale));
    let field = rect(
        left,
        caption.bottom + SPACE_1,
        left + field_width,
        caption.bottom + SPACE_1 + field_height,
    );
    (caption, field)
}

fn chart_tile_height(scale: f32) -> f32 {
    10.0 + 24.0 * scale + SPACE_2 + CHART_TILE_DIAGRAM_HEIGHT + 10.0
}

/// Places the three fill-direction preview tiles side by side when the card is
/// wide enough, otherwise stacked at full card width.
fn chart_fill_tiles(y: f32, left: f32, right: f32, text_scale: f32) -> ([D2D_RECT_F; 3], f32) {
    let scale = sanitize_text_scale(text_scale);
    let inner_width = (right - left).max(0.0);
    let tile_height = chart_tile_height(scale);
    let min_tile = CHART_TILE_MIN_WIDTH * scale;
    if inner_width >= min_tile * 3.0 + SPACE_2 * 2.0 {
        let tile_width = ((inner_width - SPACE_2 * 2.0) / 3.0).max(0.0);
        (
            [
                rect(left, y, left + tile_width, y + tile_height),
                rect(
                    left + tile_width + SPACE_2,
                    y,
                    left + 2.0 * tile_width + SPACE_2,
                    y + tile_height,
                ),
                rect(right - tile_width, y, right, y + tile_height),
            ],
            tile_height,
        )
    } else {
        (
            [
                rect(left, y, right, y + tile_height),
                rect(
                    left,
                    y + tile_height + SPACE_2,
                    right,
                    y + 2.0 * tile_height + SPACE_2,
                ),
                rect(
                    left,
                    y + 2.0 * (tile_height + SPACE_2),
                    right,
                    y + 2.0 * (tile_height + SPACE_2) + tile_height,
                ),
            ],
            3.0 * tile_height + 2.0 * SPACE_2,
        )
    }
}

/// Right-aligned minus, plus and Reset controls for the shared chart height.
fn chart_height_buttons(
    left: f32,
    right: f32,
    y: f32,
    control_height: f32,
    desired_reset_width: f32,
) -> (D2D_RECT_F, D2D_RECT_F, D2D_RECT_F) {
    let inner_width = (right - left).max(0.0);
    let gap = JUMP_CHIP_GAP.min(inner_width * 0.1);
    let icon_budget = ((inner_width - 2.0 * gap) * 0.5).max(0.0);
    let icon = control_height.min(icon_budget);
    let reset_width = desired_reset_width
        .min((inner_width - 2.0 * icon - 2.0 * gap).max(0.0))
        .max(0.0);
    let total = icon * 2.0 + gap * 2.0 + reset_width;
    let mut x = (right - total).max(left);
    let minus = rect(x, y, x + icon, y + control_height);
    x += icon + gap;
    let plus = rect(x, y, x + icon, y + control_height);
    x += icon + gap;
    let reset = rect(x, y, (x + reset_width).min(right), y + control_height);
    (minus, plus, reset)
}

/// Lays out the shared chart-height label, value and controls, stacking when
/// a single row would not fit at the active text scale.
fn chart_height_row(y: f32, left: f32, right: f32, text_scale: f32) -> (ChartHeightRowLayout, f32) {
    let scale = sanitize_text_scale(text_scale);
    let inner_width = (right - left).max(0.0);
    let gap = SPACE_2;
    let control_height = (36.0 + 10.0 * (scale - 1.0).min(1.0)).clamp(36.0, 48.0);
    let label_width = estimate_text_width("Chart height", TYPE_SMALL, scale);
    let value_width = (estimate_text_width("320 DIP", TYPE_SMALL, scale) + SPACE_2 * 2.0 + 4.0)
        .min(inner_width)
        .max(0.0);
    let reset_width = (estimate_text_width("Reset", TYPE_SMALL, scale) + SPACE_3 * 2.0)
        .max(56.0)
        .min(inner_width);
    let buttons_width = control_height * 2.0 + gap * 2.0 + reset_width;
    let single_row_width = label_width + gap + value_width + SPACE_3 + buttons_width;
    if inner_width >= single_row_width {
        let label = rect(left, y, (left + label_width).min(right), y + control_height);
        let value_left = (label.right + gap).min(right);
        let value = rect(
            value_left,
            y,
            (value_left + value_width).min(right),
            y + control_height,
        );
        let (minus, plus, reset) =
            chart_height_buttons(left, right, y, control_height, reset_width);
        return (
            ChartHeightRowLayout {
                row: rect(left, y, right, y + control_height),
                label,
                value,
                minus,
                plus,
                reset,
            },
            control_height,
        );
    }

    let mut cursor_y = y;
    let value_beside_label = label_width + gap + value_width <= inner_width;
    let label = if value_beside_label {
        let value_left = (right - value_width).max(left);
        rect(
            left,
            cursor_y,
            (value_left - gap).max(left),
            cursor_y + control_height,
        )
    } else {
        rect(left, cursor_y, right, cursor_y + control_height)
    };
    let value = if value_beside_label {
        rect(
            (right - value_width).max(left),
            cursor_y,
            right,
            cursor_y + control_height,
        )
    } else {
        cursor_y += control_height + gap;
        rect(
            left,
            cursor_y,
            (left + value_width).min(right),
            cursor_y + control_height,
        )
    };
    cursor_y += control_height + gap;
    let (minus, plus, reset) =
        chart_height_buttons(left, right, cursor_y, control_height, reset_width);
    let bottom = cursor_y + control_height;
    (
        ChartHeightRowLayout {
            row: rect(left, y, right, bottom),
            label,
            value,
            minus,
            plus,
            reset,
        },
        bottom - y,
    )
}

/// Content-space top of one Settings section card in the full stacked layout.
pub fn section_top(layout: &SettingsLayout, section: SettingsSection) -> f32 {
    match section {
        SettingsSection::Appearance => layout.appearance_card.top,
        SettingsSection::Charts => layout.chart_card.top,
        SettingsSection::Rail => layout.rail_card.top,
        SettingsSection::Alerts => layout.alerts_card.top,
        SettingsSection::Schedule => layout.schedule_card.top,
        SettingsSection::Data => layout.data_card.top,
    }
}

/// Settings section that owns a command emitted by this page. Picker
/// commands are visible in every section and return `None`.
pub fn command_section(command: PageCommand) -> Option<SettingsSection> {
    match command {
        PageCommand::JumpSettingsSection(_)
        | PageCommand::SelectSettingsSection(_)
        | PageCommand::ToggleSettingsSectionMenu => None,
        PageCommand::SetTheme(_)
        | PageCommand::CycleTheme
        | PageCommand::SetIconPack(_)
        | PageCommand::CycleIconPack
        | PageCommand::SetSystemDarkAmoled(_)
        | PageCommand::CycleSystemDarkAmoled
        | PageCommand::ToggleAutoStart
        | PageCommand::ToggleCloseToTray
        | PageCommand::SetAppUiScale(_)
        | PageCommand::CycleAppUiScale
        | PageCommand::SetAppTextScale(_)
        | PageCommand::CycleAppTextScale => Some(SettingsSection::Appearance),
        PageCommand::SetChartFillDirection(_)
        | PageCommand::AdjustChartHeight(_)
        | PageCommand::ResetChartHeight => Some(SettingsSection::Charts),
        PageCommand::ToggleRailEnabled
        | PageCommand::SetRailEdge(_)
        | PageCommand::CycleRailEdge
        | PageCommand::SetRailSize(_)
        | PageCommand::CycleRailSize
        | PageCommand::SetRailTextScale(_)
        | PageCommand::CycleRailTextScale
        | PageCommand::SetRailPosition(_)
        | PageCommand::SetRailVariant(_)
        | PageCommand::CycleRailVariant
        | PageCommand::SetRailTheme(_)
        | PageCommand::CycleRailTheme
        | PageCommand::ToggleRailGradientRings
        | PageCommand::CycleRailAccent { .. }
        | PageCommand::AdjustRailTiming { .. }
        | PageCommand::SetRailVisualStyle(_)
        | PageCommand::CycleRailVisualStyle
        | PageCommand::ToggleRailMusicAutohide
        | PageCommand::ToggleRailItem(_)
        | PageCommand::MoveRailMetric { .. }
        | PageCommand::SetUpdateLatency(_)
        | PageCommand::ToggleUpdateLatencyMenu => Some(SettingsSection::Rail),
        PageCommand::ToggleAlertsEnabled
        | PageCommand::AdjustAlertThreshold { .. }
        | PageCommand::AdjustAlertHysteresis { .. }
        | PageCommand::AdjustAlertCooldown(_)
        | PageCommand::ToggleTrayNotifications
        | PageCommand::ToggleQuietMode
        | PageCommand::SetQuietWindowPreset(_)
        | PageCommand::CycleQuietWindowPreset
        | PageCommand::AdjustQuietWindow { .. }
        | PageCommand::AcknowledgeAlerts => Some(SettingsSection::Alerts),
        PageCommand::OpenSchedule => Some(SettingsSection::Schedule),
        PageCommand::SetRetentionMode(_)
        | PageCommand::ToggleProtectedProcess(_)
        | PageCommand::ToggleBootRecorder
        | PageCommand::StartRecorderService
        | PageCommand::StopRecorderService
        | PageCommand::RemoveRecorderRegistration
        | PageCommand::DeleteRecorderData
        | PageCommand::RefreshRecorderStatus
        | PageCommand::BeginProtectedNameEdit
        | PageCommand::CommitProtectedName
        | PageCommand::RemoveProtectedProcess(_)
        | PageCommand::ClearHistory
        | PageCommand::ImportLegacy
        | PageCommand::CopyDiagnostics
        | PageCommand::ClearUsage
        | PageCommand::ReplayOnboarding
        | PageCommand::ReplayWhatsNew => Some(SettingsSection::Data),
        _ => None,
    }
}

fn lift_rect(bounds: D2D_RECT_F, dy: f32) -> D2D_RECT_F {
    rect(
        bounds.left,
        bounds.top - dy,
        bounds.right,
        bounds.bottom - dy,
    )
}

fn lift_toggle(row: &mut ToggleRowLayout, dy: f32) {
    row.row = lift_rect(row.row, dy);
    row.label = lift_rect(row.label, dy);
    row.detail = lift_rect(row.detail, dy);
    row.toggle = lift_rect(row.toggle, dy);
}

fn lift_segment(row: &mut SegmentRowLayout, dy: f32) {
    row.label = lift_rect(row.label, dy);
    row.control = lift_rect(row.control, dy);
}

fn lift_adjust(row: &mut AdjustRowLayout, dy: f32) {
    row.row = lift_rect(row.row, dy);
    row.label = lift_rect(row.label, dy);
    row.value = lift_rect(row.value, dy);
    row.minus = lift_rect(row.minus, dy);
    row.plus = lift_rect(row.plus, dy);
    row.slider = lift_rect(row.slider, dy);
}

fn lift_chart_height(row: &mut ChartHeightRowLayout, dy: f32) {
    row.row = lift_rect(row.row, dy);
    row.label = lift_rect(row.label, dy);
    row.value = lift_rect(row.value, dy);
    row.minus = lift_rect(row.minus, dy);
    row.plus = lift_rect(row.plus, dy);
    row.reset = lift_rect(row.reset, dy);
}

fn lift_rail_accent(row: &mut RailAccentRowLayout, dy: f32) {
    row.row = lift_rect(row.row, dy);
    row.label = lift_rect(row.label, dy);
    row.value = lift_rect(row.value, dy);
}

fn lift_update_latency(row: &mut UpdateLatencyRowLayout, dy: f32) {
    row.row = lift_rect(row.row, dy);
    row.label = lift_rect(row.label, dy);
    row.field = lift_rect(row.field, dy);
}

/// Moves only the selected section up under the pinned picker and sizes the
/// scrollable content to that section; other section fields stay untouched
/// and are never drawn or hit-tested.
fn focus_selected_section(layout: &mut SettingsLayout, section: SettingsSection, target_top: f32) {
    let (top, bottom) = match section {
        SettingsSection::Appearance => (layout.appearance_card.top, layout.appearance_card.bottom),
        SettingsSection::Charts => (layout.chart_card.top, layout.chart_card.bottom),
        SettingsSection::Rail => (layout.rail_card.top, layout.rail_card.bottom),
        SettingsSection::Alerts => (layout.alerts_card.top, layout.alerts_card.bottom),
        SettingsSection::Schedule => (layout.schedule_card.top, layout.schedule_card.bottom),
        SettingsSection::Data => (layout.data_card.top, layout.recorder_card.bottom),
    };
    let dy = top - target_top;
    match section {
        SettingsSection::Appearance => {
            layout.appearance_card = lift_rect(layout.appearance_card, dy);
            layout.appearance_title = lift_rect(layout.appearance_title, dy);
            layout.appearance_subtitle = lift_rect(layout.appearance_subtitle, dy);
            lift_segment(&mut layout.theme_row, dy);
            lift_segment(&mut layout.icon_pack_row, dy);
            layout.icon_pack_caption = lift_rect(layout.icon_pack_caption, dy);
            lift_segment(&mut layout.dark_style_row, dy);
            lift_toggle(&mut layout.start_row, dy);
            lift_toggle(&mut layout.tray_row, dy);
            lift_adjust(&mut layout.app_ui_scale_row, dy);
            lift_adjust(&mut layout.app_text_scale_row, dy);
        }
        SettingsSection::Charts => {
            layout.chart_card = lift_rect(layout.chart_card, dy);
            layout.chart_title = lift_rect(layout.chart_title, dy);
            layout.chart_subtitle = lift_rect(layout.chart_subtitle, dy);
            layout.chart_fill_label = lift_rect(layout.chart_fill_label, dy);
            for tile in &mut layout.chart_fill_tiles {
                *tile = lift_rect(*tile, dy);
            }
            lift_chart_height(&mut layout.chart_height_row, dy);
        }
        SettingsSection::Rail => {
            layout.rail_card = lift_rect(layout.rail_card, dy);
            layout.rail_title = lift_rect(layout.rail_title, dy);
            layout.rail_subtitle = lift_rect(layout.rail_subtitle, dy);
            lift_toggle(&mut layout.rail_enabled_row, dy);
            lift_toggle(&mut layout.rail_music_autohide_row, dy);
            lift_segment(&mut layout.rail_edge_row, dy);
            lift_segment(&mut layout.rail_style_row, dy);
            lift_segment(&mut layout.rail_variant_row, dy);
            lift_segment(&mut layout.rail_theme_row, dy);
            for chip in &mut layout.rail_theme_chips {
                *chip = lift_rect(*chip, dy);
            }
            lift_toggle(&mut layout.rail_gradient_row, dy);
            layout.rail_items_title = lift_rect(layout.rail_items_title, dy);
            for row in &mut layout.rail_item_rows {
                row.row = lift_rect(row.row, dy);
                row.label = lift_rect(row.label, dy);
                row.up = lift_rect(row.up, dy);
                row.down = lift_rect(row.down, dy);
                row.toggle = lift_rect(row.toggle, dy);
            }
            lift_adjust(&mut layout.rail_size_row, dy);
            lift_adjust(&mut layout.rail_text_scale_row, dy);
            lift_update_latency(&mut layout.update_latency_row, dy);
            layout.rail_accents_title = lift_rect(layout.rail_accents_title, dy);
            for row in &mut layout.rail_accent_rows {
                lift_rail_accent(row, dy);
            }
            layout.rail_timing_title = lift_rect(layout.rail_timing_title, dy);
            for row in &mut layout.rail_timing_rows {
                lift_adjust(row, dy);
            }
            layout.rail_preview_heading = lift_rect(layout.rail_preview_heading, dy);
            layout.rail_preview = lift_rect(layout.rail_preview, dy);
            layout.rail_preview_note = lift_rect(layout.rail_preview_note, dy);
        }
        SettingsSection::Alerts => {
            layout.alerts_card = lift_rect(layout.alerts_card, dy);
            layout.alerts_title = lift_rect(layout.alerts_title, dy);
            layout.alerts_subtitle = lift_rect(layout.alerts_subtitle, dy);
            lift_toggle(&mut layout.alerts_enabled_row, dy);
            for row in &mut layout.threshold_rows {
                lift_adjust(row, dy);
            }
            lift_adjust(&mut layout.cooldown_row, dy);
            layout.hysteresis_title = lift_rect(layout.hysteresis_title, dy);
            for row in &mut layout.hysteresis_rows {
                lift_adjust(row, dy);
            }
            lift_toggle(&mut layout.tray_notify_row, dy);
            lift_toggle(&mut layout.quiet_mode_row, dy);
            lift_segment(&mut layout.quiet_hours_row, dy);
            lift_adjust(&mut layout.quiet_start_row, dy);
            lift_adjust(&mut layout.quiet_end_row, dy);
        }
        SettingsSection::Schedule => {
            layout.schedule_card = lift_rect(layout.schedule_card, dy);
            layout.schedule_title = lift_rect(layout.schedule_title, dy);
            layout.schedule_subtitle = lift_rect(layout.schedule_subtitle, dy);
            layout.schedule_link = lift_rect(layout.schedule_link, dy);
        }
        SettingsSection::Data => {
            layout.data_card = lift_rect(layout.data_card, dy);
            layout.data_title = lift_rect(layout.data_title, dy);
            layout.data_subtitle = lift_rect(layout.data_subtitle, dy);
            lift_segment(&mut layout.retention_row, dy);
            for row in &mut layout.protected_rows {
                lift_toggle(row, dy);
            }
            layout.protected_name_label = lift_rect(layout.protected_name_label, dy);
            layout.protected_name_hint = lift_rect(layout.protected_name_hint, dy);
            layout.protected_name_field = lift_rect(layout.protected_name_field, dy);
            layout.protected_name_add = lift_rect(layout.protected_name_add, dy);
            for row in &mut layout.custom_protected_rows {
                row.row = lift_rect(row.row, dy);
                row.label = lift_rect(row.label, dy);
                row.remove = lift_rect(row.remove, dy);
            }
            if let Some(empty) = layout.custom_protected_empty.as_mut() {
                *empty = lift_rect(*empty, dy);
            }
            for button in &mut layout.data_buttons {
                *button = lift_rect(*button, dy);
            }
            for button in &mut layout.replay_buttons {
                *button = lift_rect(*button, dy);
            }
            layout.history_note = lift_rect(layout.history_note, dy);
            layout.import_note = lift_rect(layout.import_note, dy);
            layout.recorder_card = lift_rect(layout.recorder_card, dy);
            layout.recorder_title = lift_rect(layout.recorder_title, dy);
            layout.recorder_subtitle = lift_rect(layout.recorder_subtitle, dy);
            lift_toggle(&mut layout.recorder_toggle, dy);
            layout.recorder_status = lift_rect(layout.recorder_status, dy);
            layout.recorder_summary = lift_rect(layout.recorder_summary, dy);
            layout.recorder_message = lift_rect(layout.recorder_message, dy);
            for button in &mut layout.recorder_buttons {
                *button = lift_rect(*button, dy);
            }
        }
    }
    layout.content_height = bottom - dy + BOTTOM_PADDING;
}

fn layout_with(width: f32) -> SettingsLayout {
    layout_with_scale(width, charts::text_scale_factor(), 0, true, None)
}

fn layout_with_scale(
    width: f32,
    text_scale: f32,
    custom_protected: usize,
    alert_visible: bool,
    selected_section: Option<SettingsSection>,
) -> SettingsLayout {
    let width = width.max(0.0).min(SETTINGS_COLUMN_MAX_WIDTH);
    let scale = sanitize_text_scale(text_scale);
    let header = page_header_layout(width);
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let mut y = header.bottom + SECTION_GAP;

    let wide_alert = width >= 480.0;
    let alert_height = if wide_alert { 72.0 } else { 112.0 };
    let (alert_card, alert_chip, alert_ack, alert_detail) = if alert_visible {
        let alert_card = rect(0.0, y, width, y + alert_height);
        let alert_chip = rect(
            inner_left,
            y + 10.0,
            (inner_left + 220.0).min(inner_right),
            y + 30.0,
        );
        let alert_ack = if wide_alert {
            rect(
                (inner_right - 196.0).max(inner_left),
                y + 18.0,
                inner_right,
                y + 54.0,
            )
        } else {
            rect(inner_left, y + 68.0, inner_right, y + 104.0)
        };
        let alert_detail = if wide_alert {
            rect(
                inner_left,
                y + 38.0,
                (alert_ack.left - SPACE_3).max(inner_left),
                y + 58.0,
            )
        } else {
            rect(inner_left, y + 38.0, inner_right, y + 58.0)
        };
        y = alert_card.bottom + SPACE_3;
        (alert_card, alert_chip, alert_ack, alert_detail)
    } else {
        let empty = rect(inner_left, y, inner_left, y);
        (rect(0.0, y, width, y), empty, empty, empty)
    };

    let (section_picker_caption, section_picker) =
        section_picker_layout(y, inner_left, inner_right, scale);
    let section_alert_badge = if alert_visible && inner_width >= 220.0 {
        let badge_width = (72.0 * scale)
            .clamp(60.0, 160.0)
            .min((inner_width * 0.42).max(0.0));
        rect(
            inner_right - badge_width,
            section_picker_caption.top,
            inner_right,
            section_picker_caption.bottom,
        )
    } else {
        let empty = rect(inner_left, y, inner_left, y);
        empty
    };
    let section_target_top = section_picker.bottom + SPACE_4;
    y = section_target_top;

    let appearance_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let appearance_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let theme_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let icon_pack_row = segment_row(row_y, inner_left, inner_right);
    let icon_pack_caption = rect(
        inner_left,
        row_y + SEGMENT_ROW_HEIGHT,
        inner_right,
        row_y + SEGMENT_ROW_HEIGHT + ICON_PACK_CAPTION_HEIGHT,
    );
    row_y += SEGMENT_ROW_HEIGHT + ICON_PACK_CAPTION_HEIGHT + SPACE_1;
    let dark_style_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let start_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let tray_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let app_ui_scale_row = scale_slider_row(row_y, inner_left, inner_right);
    row_y += RAIL_SIZE_ROW_HEIGHT;
    let app_text_scale_row = scale_slider_row(row_y, inner_left, inner_right);
    row_y += RAIL_SIZE_ROW_HEIGHT;
    let appearance_card = rect(0.0, y, width, row_y + SPACE_3);
    y = appearance_card.bottom + SECTION_GAP;

    let chart_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let chart_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let chart_fill_label = rect(inner_left, row_y, inner_right, row_y + 20.0);
    row_y += 26.0;
    let (chart_fill_tiles, tiles_height) = chart_fill_tiles(row_y, inner_left, inner_right, scale);
    row_y += tiles_height + SPACE_3;
    let (chart_height_row, height_row_height) =
        chart_height_row(row_y, inner_left, inner_right, scale);
    row_y += height_row_height;
    let chart_card = rect(0.0, y, width, row_y + SPACE_3);
    y = chart_card.bottom + SECTION_GAP;

    let rail_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let rail_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let rail_enabled_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let rail_music_autohide_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let rail_edge_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let rail_style_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let rail_variant_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let theme_picker = rail_theme_picker(row_y, inner_left, inner_right);
    let rail_theme_row = theme_picker.row;
    let rail_theme_chips = theme_picker.chips;
    row_y += theme_picker.height;
    let rail_gradient_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let rail_items_title = rect(
        inner_left,
        row_y + SPACE_1,
        inner_right,
        row_y + SPACE_1 + 20.0,
    );
    row_y += 28.0;
    let rail_item_rows = std::array::from_fn(|index| {
        rail_item_row(
            row_y + index as f32 * RAIL_ITEM_ROW_HEIGHT,
            inner_left,
            inner_right,
        )
    });
    row_y += RAIL_ITEM_ROW_HEIGHT * 6.0 + SPACE_2;
    let rail_size_row = rail_size_row(row_y, inner_left, inner_right);
    row_y += RAIL_SIZE_ROW_HEIGHT;
    let rail_text_scale_row = scale_slider_row(row_y, inner_left, inner_right);
    row_y += RAIL_SIZE_ROW_HEIGHT;
    let update_latency_row = update_latency_row(row_y, inner_left, inner_right);
    row_y += UPDATE_LATENCY_ROW_HEIGHT;
    let rail_accents_title = rect(
        inner_left,
        row_y + SPACE_1,
        inner_right,
        row_y + SPACE_1 + 20.0,
    );
    row_y += SECTION_LABEL_HEIGHT;
    let rail_accent_rows = std::array::from_fn(|index| {
        rail_accent_row(
            row_y + index as f32 * ACCENT_ROW_HEIGHT,
            inner_left,
            inner_right,
        )
    });
    row_y += ACCENT_ROW_HEIGHT * 8.0 + SPACE_1;
    let rail_timing_title = rect(
        inner_left,
        row_y + SPACE_1,
        inner_right,
        row_y + SPACE_1 + 20.0,
    );
    row_y += SECTION_LABEL_HEIGHT;
    let rail_timing_rows = std::array::from_fn(|index| {
        adjust_row(
            row_y + index as f32 * ADJUST_ROW_HEIGHT,
            inner_left,
            inner_right,
        )
    });
    row_y += ADJUST_ROW_HEIGHT * 4.0 + SPACE_2;
    let rail_preview_heading = rect(
        inner_left,
        row_y + SPACE_2,
        inner_right,
        row_y + SPACE_2 + 18.0,
    );
    row_y = rail_preview_heading.bottom + SPACE_1;
    let rail_preview = rect(inner_left, row_y, inner_right, row_y + RAIL_PREVIEW_HEIGHT);
    row_y = rail_preview.bottom + SPACE_1;
    let rail_preview_note = rect(inner_left, row_y, inner_right, row_y + 16.0);
    row_y = rail_preview_note.bottom;
    let rail_card = rect(0.0, y, width, row_y + SPACE_3);
    y = rail_card.bottom + SECTION_GAP;

    let alerts_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let alerts_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let alerts_enabled_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let threshold_rows = [
        adjust_row(row_y, inner_left, inner_right),
        adjust_row(row_y + ADJUST_ROW_HEIGHT, inner_left, inner_right),
        adjust_row(row_y + ADJUST_ROW_HEIGHT * 2.0, inner_left, inner_right),
        adjust_row(row_y + ADJUST_ROW_HEIGHT * 3.0, inner_left, inner_right),
    ];
    row_y += ADJUST_ROW_HEIGHT * 4.0;
    let cooldown_row = adjust_row(row_y, inner_left, inner_right);
    row_y += ADJUST_ROW_HEIGHT;
    let hysteresis_title = rect(
        inner_left,
        row_y + SPACE_1,
        inner_right,
        row_y + SPACE_1 + 20.0,
    );
    row_y += SECTION_LABEL_HEIGHT;
    let hysteresis_rows = std::array::from_fn(|index| {
        adjust_row(
            row_y + index as f32 * ADJUST_ROW_HEIGHT,
            inner_left,
            inner_right,
        )
    });
    row_y += ADJUST_ROW_HEIGHT * 4.0 + SPACE_2;
    let tray_notify_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let quiet_mode_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let quiet_hours_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let quiet_start_row = adjust_row(row_y, inner_left, inner_right);
    row_y += ADJUST_ROW_HEIGHT;
    let quiet_end_row = adjust_row(row_y, inner_left, inner_right);
    row_y += ADJUST_ROW_HEIGHT;
    let alerts_card = rect(0.0, y, width, row_y + SPACE_3);
    y = alerts_card.bottom + SECTION_GAP;

    let schedule_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let schedule_subtitle = rect(inner_left, y + 38.0, inner_right, y + 56.0);
    let schedule_link = rect(inner_left, y + 64.0, inner_right, y + 64.0 + BUTTON_HEIGHT);
    let schedule_card = rect(0.0, y, width, schedule_link.bottom + SPACE_4);
    y = schedule_card.bottom + SECTION_GAP;

    let data_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let data_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let retention_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let protected_rows = [
        toggle_row(row_y, inner_left, inner_right),
        toggle_row(row_y + TOGGLE_ROW_HEIGHT, inner_left, inner_right),
        toggle_row(row_y + TOGGLE_ROW_HEIGHT * 2.0, inner_left, inner_right),
    ];
    row_y += TOGGLE_ROW_HEIGHT * 3.0;
    let protected_name_label = rect(inner_left, row_y, inner_right, row_y + 20.0);
    let protected_name_hint = rect(inner_left, row_y + 20.0, inner_right, row_y + 36.0);
    row_y += 42.0;
    let add_width = 96.0_f32.min((inner_width * 0.32).max(64.0));
    let protected_name_add = rect(
        (inner_right - add_width).max(inner_left),
        row_y,
        inner_right,
        row_y + BUTTON_HEIGHT,
    );
    let protected_name_field = rect(
        inner_left,
        row_y,
        (protected_name_add.left - SPACE_2).max(inner_left),
        row_y + BUTTON_HEIGHT,
    );
    row_y += BUTTON_HEIGHT + SPACE_2;
    let custom_protected_rows: Vec<ProtectedNameRowLayout> = (0..custom_protected)
        .map(|index| {
            let top = row_y + index as f32 * 40.0;
            let row = rect(inner_left, top, inner_right, top + 40.0);
            let remove = rect(
                (inner_right - 96.0).max(inner_left),
                top + 6.0,
                inner_right,
                top + 34.0,
            );
            let label = rect(
                inner_left,
                top + 8.0,
                (remove.left - SPACE_2).max(inner_left),
                top + 32.0,
            );
            ProtectedNameRowLayout { row, label, remove }
        })
        .collect();
    if custom_protected == 0 {
        row_y += 24.0;
    } else {
        row_y += 40.0 * custom_protected as f32;
    }
    let custom_protected_empty =
        (custom_protected == 0).then(|| rect(inner_left, row_y - 24.0, inner_right, row_y - 6.0));
    row_y += SPACE_2;
    let button_gap = SPACE_2;
    let data_buttons = if inner_width >= 560.0 {
        let button_width = ((inner_width - button_gap * 3.0) / 4.0).max(0.0);
        let first = rect(
            inner_left,
            row_y + SPACE_1,
            inner_left + button_width,
            row_y + SPACE_1 + BUTTON_HEIGHT,
        );
        let second = rect(
            first.right + button_gap,
            first.top,
            first.right + button_gap + button_width,
            first.bottom,
        );
        let third = rect(
            second.right + button_gap,
            first.top,
            second.right + button_gap + button_width,
            first.bottom,
        );
        let fourth = rect(
            third.right + button_gap,
            first.top,
            inner_right,
            first.bottom,
        );
        row_y = first.bottom;
        [first, second, third, fourth]
    } else {
        let first = rect(
            inner_left,
            row_y + SPACE_1,
            inner_right,
            row_y + SPACE_1 + BUTTON_HEIGHT,
        );
        let second = rect(
            inner_left,
            first.bottom + button_gap,
            inner_right,
            first.bottom + button_gap + BUTTON_HEIGHT,
        );
        let third = rect(
            inner_left,
            second.bottom + button_gap,
            inner_right,
            second.bottom + button_gap + BUTTON_HEIGHT,
        );
        let fourth = rect(
            inner_left,
            third.bottom + button_gap,
            inner_right,
            third.bottom + button_gap + BUTTON_HEIGHT,
        );
        row_y = fourth.bottom;
        [first, second, third, fourth]
    };
    row_y += SPACE_2;
    let replay_buttons = if inner_width >= 360.0 {
        let button_width = ((inner_width - button_gap) * 0.5).max(0.0);
        let first = rect(
            inner_left,
            row_y,
            inner_left + button_width,
            row_y + BUTTON_HEIGHT,
        );
        let second = rect(
            first.right + button_gap,
            row_y,
            inner_right,
            row_y + BUTTON_HEIGHT,
        );
        row_y = first.bottom;
        [first, second]
    } else {
        let first = rect(inner_left, row_y, inner_right, row_y + BUTTON_HEIGHT);
        let second = rect(
            inner_left,
            first.bottom + button_gap,
            inner_right,
            first.bottom + button_gap + BUTTON_HEIGHT,
        );
        row_y = second.bottom;
        [first, second]
    };
    row_y += SPACE_2;
    let history_note = rect(inner_left, row_y, inner_right, row_y + 18.0);
    row_y += 22.0;
    let import_note = rect(inner_left, row_y, inner_right, row_y + 18.0);
    row_y += 18.0;
    let data_card = rect(0.0, y, width, row_y + SPACE_3);
    y = data_card.bottom + SECTION_GAP;

    let recorder_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let recorder_subtitle = rect(inner_left, y + 38.0, inner_right, y + 56.0);
    let mut recorder_y = y + 64.0;
    let recorder_toggle = toggle_row(recorder_y, inner_left, inner_right);
    recorder_y += TOGGLE_ROW_HEIGHT;
    let recorder_status = rect(inner_left, recorder_y, inner_right, recorder_y + 18.0);
    recorder_y += 22.0;
    let recorder_summary = rect(inner_left, recorder_y, inner_right, recorder_y + 18.0);
    recorder_y += 22.0;
    let recorder_message = rect(inner_left, recorder_y, inner_right, recorder_y + 18.0);
    recorder_y += 24.0;
    let recorder_buttons = if inner_width >= 560.0 {
        let gap = SPACE_2;
        let button_width = ((inner_width - gap * 3.0) / 4.0).max(0.0);
        let first = rect(
            inner_left,
            recorder_y,
            inner_left + button_width,
            recorder_y + BUTTON_HEIGHT,
        );
        let second = rect(
            first.right + gap,
            first.top,
            first.right + gap + button_width,
            first.bottom,
        );
        let third = rect(
            second.right + gap,
            first.top,
            second.right + gap + button_width,
            first.bottom,
        );
        let fourth = rect(third.right + gap, first.top, inner_right, first.bottom);
        recorder_y = first.bottom;
        [first, second, third, fourth]
    } else {
        let gap = SPACE_2;
        let first = rect(
            inner_left,
            recorder_y,
            inner_right,
            recorder_y + BUTTON_HEIGHT,
        );
        let second = rect(
            inner_left,
            first.bottom + gap,
            inner_right,
            first.bottom + gap + BUTTON_HEIGHT,
        );
        let third = rect(
            inner_left,
            second.bottom + gap,
            inner_right,
            second.bottom + gap + BUTTON_HEIGHT,
        );
        let fourth = rect(
            inner_left,
            third.bottom + gap,
            inner_right,
            third.bottom + gap + BUTTON_HEIGHT,
        );
        recorder_y = fourth.bottom;
        [first, second, third, fourth]
    };
    let recorder_card = rect(0.0, y, width, recorder_y + SPACE_4);

    let mut layout = SettingsLayout {
        header,
        alert_card,
        alert_chip,
        alert_detail,
        alert_ack,
        selected_section: selected_section.unwrap_or(SettingsSection::Appearance),
        section_picker_caption,
        section_picker,
        section_alert_badge,
        body_top: section_target_top,
        appearance_card,
        appearance_title,
        appearance_subtitle,
        theme_row,
        icon_pack_row,
        icon_pack_caption,
        dark_style_row,
        start_row,
        tray_row,
        app_ui_scale_row,
        app_text_scale_row,
        chart_card,
        chart_title,
        chart_subtitle,
        chart_fill_label,
        chart_fill_tiles,
        chart_height_row,
        rail_card,
        rail_title,
        rail_subtitle,
        rail_enabled_row,
        rail_music_autohide_row,
        rail_edge_row,
        rail_style_row,
        rail_variant_row,
        rail_theme_row,
        rail_theme_chips,
        rail_gradient_row,
        rail_items_title,
        rail_item_rows,
        rail_size_row,
        rail_text_scale_row,
        update_latency_row,
        rail_accents_title,
        rail_accent_rows,
        rail_timing_title,
        rail_timing_rows,
        rail_preview_heading,
        rail_preview,
        rail_preview_note,
        alerts_card,
        alerts_title,
        alerts_subtitle,
        alerts_enabled_row,
        threshold_rows,
        cooldown_row,
        hysteresis_title,
        hysteresis_rows,
        tray_notify_row,
        quiet_mode_row,
        quiet_hours_row,
        quiet_start_row,
        quiet_end_row,
        schedule_card,
        schedule_title,
        schedule_subtitle,
        schedule_link,
        data_card,
        data_title,
        data_subtitle,
        retention_row,
        protected_rows,
        protected_name_label,
        protected_name_hint,
        protected_name_field,
        protected_name_add,
        custom_protected_rows,
        custom_protected_empty,
        data_buttons,
        replay_buttons,
        history_note,
        import_note,
        recorder_card,
        recorder_title,
        recorder_subtitle,
        recorder_toggle,
        recorder_status,
        recorder_summary,
        recorder_message,
        recorder_buttons,
        content_height: recorder_card.bottom + BOTTOM_PADDING,
    };
    if let Some(section) = selected_section {
        focus_selected_section(&mut layout, section, section_target_top);
    }
    layout
}

/// Lays out the Settings page for a content width. Schedules live on their
/// dedicated Schedule page; Settings only links to it.
pub fn layout_for(width: f32) -> SettingsLayout {
    layout_with(width)
}

/// Lays out Settings with a known number of saved custom protected names.
pub fn layout_for_custom(width: f32, custom_protected: usize) -> SettingsLayout {
    layout_with_scale(
        width,
        charts::text_scale_factor(),
        custom_protected,
        true,
        None,
    )
}

/// Lays out the full Settings page for the real page state: custom protected
/// names and whether any active alert banner is shown.
pub fn layout_for_state(
    width: f32,
    custom_protected: usize,
    alert_visible: bool,
) -> SettingsLayout {
    layout_with_scale(
        width,
        charts::text_scale_factor(),
        custom_protected,
        alert_visible,
        None,
    )
}

/// Lays out Settings with one selected section shown directly below the
/// pinned section picker.
pub fn layout_for_state_selected(
    width: f32,
    custom_protected: usize,
    alert_visible: bool,
    selected_section: SettingsSection,
) -> SettingsLayout {
    layout_with_scale(
        width,
        charts::text_scale_factor(),
        custom_protected,
        alert_visible,
        Some(selected_section),
    )
}

/// Measures the Settings page.
pub fn layout(context: &PageContext<'_>) -> SettingsLayout {
    let custom = context.shell.custom_protected_process_names().len();
    let alert_visible = !context.shell.alert_status().active.is_empty();
    layout_with_scale(
        context.content_width,
        charts::text_scale_factor(),
        custom,
        alert_visible,
        Some(context.shell.settings_section()),
    )
}

fn theme_index(theme: AppTheme) -> usize {
    THEMES.iter().position(|item| *item == theme).unwrap_or(3)
}

fn icon_pack_index(pack: IconPack) -> usize {
    IconPack::ALL
        .iter()
        .position(|item| *item == pack)
        .unwrap_or(0)
}

fn edge_index(edge: RailEdge) -> usize {
    match edge {
        RailEdge::Left => 0,
        RailEdge::Right => 1,
    }
}

fn quiet_window_index(window: Option<norlith_core::alerts::QuietWindow>) -> usize {
    usize::from(quiet_window_preset_index(window))
}

fn rail_variant_index(variant: RailVariant) -> usize {
    RailVariant::ALL
        .iter()
        .position(|item| *item == variant)
        .unwrap_or(0)
}

fn accent_for_slot(settings: &CleanerSettings, slot: RailAccentSlot) -> RailAccent {
    match slot {
        RailAccentSlot::Metric(metric) => settings.rail_metric_accents[metric.index()],
        RailAccentSlot::Music => settings.rail_music_accent,
        RailAccentSlot::Settings => settings.rail_settings_accent,
    }
}

fn accent_color(accent: RailAccent, fallback: D2D1_COLOR_F) -> D2D1_COLOR_F {
    match accent.rgb() {
        Some((r, g, b)) => D2D1_COLOR_F {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        },
        None => fallback,
    }
}

fn quiet_window_values(health: &norlith_core::settings::HealthAlertSettings) -> (u16, u16) {
    match health.quiet_window {
        Some(window) => (window.start_minute, window.end_minute),
        None => (22 * 60, 7 * 60),
    }
}

fn previous_rail_size(current: u32) -> u32 {
    for step in RAIL_SIZE_STEPS.iter().rev().copied() {
        if step < current {
            return step;
        }
    }
    RAIL_SIZE_STEPS[RAIL_SIZE_STEPS.len() - 1]
}

fn previous_scale(current: u32, steps: &[u32]) -> u32 {
    for step in steps.iter().rev().copied() {
        if step < current {
            return step;
        }
    }
    steps.last().copied().unwrap_or(current)
}

fn add_scale_slider_hits(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    row: &AdjustRowLayout,
    steps: &[u32],
    minus_action: Action,
    plus_action: Action,
    segment_action: impl Fn(u32) -> Action,
    focus: FocusId,
) {
    add_hit(hits, context, row.minus, minus_action, Some(focus));
    add_hit(hits, context, row.plus, plus_action, Some(focus));
    let slider_bounds = screen_rect(context.viewport, row.slider, context.scroll_offset);
    for (index, value) in steps.iter().copied().enumerate() {
        if let Some(segment) = segment_rect(slider_bounds, index, steps.len()) {
            if let Some(bounds) = clip_rect(segment, context.viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: segment_action(value),
                    focus: Some(focus),
                });
            }
        }
    }
}

fn recorder_button_enabled(view: &crate::state::RecorderView) -> [bool; 4] {
    use crate::state::RecorderServiceState as State;
    [
        view.service == State::Stopped,
        view.service == State::Running,
        matches!(
            view.service,
            State::Stopped | State::Running | State::Pending
        ),
        view.summary.exists,
    ]
}

fn start_with_windows_enabled(context: &PageContext<'_>) -> bool {
    !matches!(&context.shell.auto_start, AutoStart::Unavailable(_))
}

fn import_enabled(context: &PageContext<'_>) -> bool {
    context.shell.import_preview.is_some() && context.shell.import_refusal.is_none()
}

fn add_segment_hits(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    control: D2D_RECT_F,
    count: usize,
    actions: impl Fn(usize) -> Action,
    focus: FocusId,
    enabled: bool,
) {
    if !enabled {
        return;
    }
    let control_screen = screen_rect(context.viewport, control, context.scroll_offset);
    for index in 0..count {
        if let Some(segment) = segment_rect(control_screen, index, count) {
            if let Some(bounds) = clip_rect(segment, context.viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: actions(index),
                    focus: Some(focus),
                });
            }
        }
    }
}

/// Adds a hit region for a pinned control drawn without the body scroll offset.
fn fixed_hit(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    action: Action,
    focus: Option<FocusId>,
    enabled: bool,
) {
    if !enabled {
        return;
    }
    let bounds = screen_rect(context.viewport, world, 0.0);
    if let Some(clipped) = clip_rect(bounds, context.viewport) {
        hits.push(HitRegion {
            bounds: clipped,
            action,
            focus,
        });
    }
}

/// Interactive regions returned by the Settings page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let max_scroll = (measured.content_height - height(context.viewport)).max(0.0);
    if context.scroll_offset.is_finite() && context.scroll_offset > max_scroll + 0.5 {
        return Vec::new();
    }
    let settings = context.shell.current_settings();
    let status = context.shell.alert_status();
    let mut hits = Vec::new();
    let selected_section = context.shell.settings_section();
    fixed_hit(
        &mut hits,
        context,
        measured.section_picker,
        Action::Command(PageCommand::ToggleSettingsSectionMenu),
        Some(SETTINGS_SECTION_PICKER_FOCUS),
        true,
    );
    if height(measured.section_alert_badge) > 0.0 {
        fixed_hit(
            &mut hits,
            context,
            measured.section_alert_badge,
            Action::Command(PageCommand::SelectSettingsSection(SettingsSection::Alerts)),
            None,
            true,
        );
    }
    if context.shell.settings_section_menu_open() {
        let field = screen_rect(context.viewport, measured.section_picker, 0.0);
        let layout = dropdown_layout(field, SettingsSection::ALL.len(), context.viewport, 0.0);
        for (index, section) in SettingsSection::ALL.iter().copied().enumerate() {
            if let Some(bounds) = layout.options.get(index).copied() {
                if let Some(clipped) = clip_rect(bounds, context.viewport) {
                    hits.push(HitRegion {
                        bounds: clipped,
                        action: Action::Command(PageCommand::SelectSettingsSection(section)),
                        focus: Some(SETTINGS_SECTION_PICKER_FOCUS),
                    });
                }
            }
        }
    }
    for (index, direction) in ChartFillDirection::ALL.iter().copied().enumerate() {
        if let Some(tile) = measured.chart_fill_tiles.get(index).copied() {
            add_hit(
                &mut hits,
                context,
                tile,
                Action::Command(PageCommand::SetChartFillDirection(direction)),
                Some(CHART_FILL_FOCUS[index]),
            );
        }
    }
    let chart_height = clamp_chart_height_dip(settings.chart_height_dip);
    command_hit(
        &mut hits,
        context,
        measured.chart_height_row.minus,
        Action::Command(PageCommand::AdjustChartHeight(
            -(CHART_HEIGHT_STEP_DIP as i32),
        )),
        Some(CHART_HEIGHT_MINUS_FOCUS),
        chart_height > CHART_HEIGHT_MIN_DIP,
    );
    command_hit(
        &mut hits,
        context,
        measured.chart_height_row.plus,
        Action::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32)),
        Some(CHART_HEIGHT_PLUS_FOCUS),
        chart_height < CHART_HEIGHT_MAX_DIP,
    );
    command_hit(
        &mut hits,
        context,
        measured.chart_height_row.reset,
        Action::Command(PageCommand::ResetChartHeight),
        Some(CHART_HEIGHT_RESET_FOCUS),
        chart_height != CHART_HEIGHT_DEFAULT_DIP,
    );
    add_hit(
        &mut hits,
        context,
        measured.rail_preview,
        Action::Command(PageCommand::SetRailPosition(
            context.shell.current_settings().rail_position_percent,
        )),
        None,
    );

    if measured.alert_ack.bottom > measured.alert_ack.top {
        fixed_hit(
            &mut hits,
            context,
            measured.alert_ack,
            Action::Command(PageCommand::AcknowledgeAlerts),
            Some(ACK_FOCUS),
            !status.active.is_empty(),
        );
    }

    add_segment_hits(
        &mut hits,
        context,
        measured.theme_row.control,
        THEMES.len(),
        |index| Action::Command(PageCommand::SetTheme(THEMES[index])),
        THEME_FOCUS,
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.icon_pack_row.control,
        IconPack::ALL.len(),
        |index| Action::Command(PageCommand::SetIconPack(IconPack::ALL[index])),
        ICON_PACK_FOCUS,
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.dark_style_row.control,
        2,
        |index| Action::Command(PageCommand::SetSystemDarkAmoled(index == 1)),
        DARK_STYLE_FOCUS,
        true,
    );
    let start_enabled = start_with_windows_enabled(context);
    command_hit(
        &mut hits,
        context,
        measured.start_row.row,
        Action::Command(PageCommand::ToggleAutoStart),
        Some(START_FOCUS),
        start_enabled,
    );
    command_hit(
        &mut hits,
        context,
        measured.tray_row.row,
        Action::Command(PageCommand::ToggleCloseToTray),
        Some(TRAY_FOCUS),
        true,
    );
    {
        let ui_current = settings.app_ui_scale_percent;
        let ui_steps = crate::state::APP_UI_SCALE_STEPS;
        add_scale_slider_hits(
            &mut hits,
            context,
            &measured.app_ui_scale_row,
            &ui_steps,
            Action::Command(PageCommand::SetAppUiScale(previous_scale(
                ui_current, &ui_steps,
            ))),
            Action::Command(PageCommand::SetAppUiScale(crate::state::next_scale_step(
                ui_current, &ui_steps,
            ))),
            |value| Action::Command(PageCommand::SetAppUiScale(value)),
            APP_UI_SCALE_FOCUS,
        );
        let text_current = settings.app_text_scale_percent;
        let text_steps = crate::state::APP_TEXT_SCALE_STEPS;
        add_scale_slider_hits(
            &mut hits,
            context,
            &measured.app_text_scale_row,
            &text_steps,
            Action::Command(PageCommand::SetAppTextScale(previous_scale(
                text_current,
                &text_steps,
            ))),
            Action::Command(PageCommand::SetAppTextScale(crate::state::next_scale_step(
                text_current,
                &text_steps,
            ))),
            |value| Action::Command(PageCommand::SetAppTextScale(value)),
            APP_TEXT_SCALE_FOCUS,
        );
    }

    command_hit(
        &mut hits,
        context,
        measured.rail_enabled_row.row,
        Action::Command(PageCommand::ToggleRailEnabled),
        Some(RAIL_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.rail_music_autohide_row.row,
        Action::Command(PageCommand::ToggleRailMusicAutohide),
        Some(RAIL_MUSIC_AUTOHIDE_FOCUS),
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.rail_edge_row.control,
        2,
        |index| {
            Action::Command(PageCommand::SetRailEdge(if index == 0 {
                RailEdge::Left
            } else {
                RailEdge::Right
            }))
        },
        RAIL_EDGE_FOCUS,
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.rail_style_row.control,
        RailVisualStyle::ALL.len(),
        |index| Action::Command(PageCommand::SetRailVisualStyle(RailVisualStyle::ALL[index])),
        RAIL_STYLE_FOCUS,
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.rail_variant_row.control,
        RailVariant::ALL.len(),
        |index| Action::Command(PageCommand::SetRailVariant(RailVariant::ALL[index])),
        RAIL_VARIANT_FOCUS,
        true,
    );
    for (index, theme) in RailTheme::ALL.iter().copied().enumerate() {
        if let Some(chip) = measured.rail_theme_chips.get(index).copied() {
            command_hit(
                &mut hits,
                context,
                chip,
                Action::Command(PageCommand::SetRailTheme(theme)),
                Some(RAIL_THEME_FOCUS),
                true,
            );
        }
    }
    command_hit(
        &mut hits,
        context,
        measured.rail_gradient_row.row,
        Action::Command(PageCommand::ToggleRailGradientRings),
        Some(RAIL_GRADIENT_FOCUS),
        true,
    );
    let display = rail_item_display(&settings.rail_items);
    let enabled_count = settings.rail_items.len();
    for (row, (metric, visible)) in measured.rail_item_rows.iter().zip(display.into_iter()) {
        let position = settings.rail_items.iter().position(|item| *item == metric);
        let up_action = Action::Command(PageCommand::MoveRailMetric { metric, delta: -1 });
        let down_action = Action::Command(PageCommand::MoveRailMetric { metric, delta: 1 });
        command_hit(
            &mut hits,
            context,
            row.up,
            up_action,
            Some(RAIL_ITEM_UP_FOCUS[metric.index()]),
            visible && position.unwrap_or(0) > 0,
        );
        command_hit(
            &mut hits,
            context,
            row.down,
            down_action,
            Some(RAIL_ITEM_DOWN_FOCUS[metric.index()]),
            visible && position.map_or(false, |position| position + 1 < enabled_count),
        );
        command_hit(
            &mut hits,
            context,
            row.toggle,
            Action::Command(PageCommand::ToggleRailItem(metric)),
            Some(RAIL_ITEM_TOGGLE_FOCUS[metric.index()]),
            true,
        );
    }
    let current_size = settings.rail_size_dip;
    add_hit(
        &mut hits,
        context,
        measured.rail_size_row.minus,
        Action::Command(PageCommand::SetRailSize(previous_rail_size(current_size))),
        Some(RAIL_SIZE_FOCUS),
    );
    add_hit(
        &mut hits,
        context,
        measured.rail_size_row.plus,
        Action::Command(PageCommand::SetRailSize(next_rail_size(current_size))),
        Some(RAIL_SIZE_FOCUS),
    );
    let slider_bounds = screen_rect(
        context.viewport,
        measured.rail_size_row.slider,
        context.scroll_offset,
    );
    for (index, size) in crate::state::RAIL_SIZE_STEPS.iter().copied().enumerate() {
        if let Some(segment) =
            segment_rect(slider_bounds, index, crate::state::RAIL_SIZE_STEPS.len())
        {
            if let Some(bounds) = clip_rect(segment, context.viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: Action::Command(PageCommand::SetRailSize(size)),
                    focus: Some(RAIL_SIZE_FOCUS),
                });
            }
        }
    }

    {
        let rail_text_current = settings.rail_text_scale_percent;
        let rail_text_steps = crate::state::RAIL_TEXT_SCALE_STEPS;
        add_scale_slider_hits(
            &mut hits,
            context,
            &measured.rail_text_scale_row,
            &rail_text_steps,
            Action::Command(PageCommand::SetRailTextScale(previous_scale(
                rail_text_current,
                &rail_text_steps,
            ))),
            Action::Command(PageCommand::SetRailTextScale(
                crate::state::next_scale_step(rail_text_current, &rail_text_steps),
            )),
            |value| Action::Command(PageCommand::SetRailTextScale(value)),
            RAIL_TEXT_SCALE_FOCUS,
        );
    }

    add_hit(
        &mut hits,
        context,
        measured.update_latency_row.field,
        Action::Command(PageCommand::ToggleUpdateLatencyMenu),
        Some(UPDATE_LATENCY_FOCUS),
    );
    if context.shell.update_latency_open() {
        let field = screen_rect(
            context.viewport,
            measured.update_latency_row.field,
            context.scroll_offset,
        );
        let layout = dropdown_layout(
            field,
            UPDATE_LATENCY_OPTIONS_MS.len(),
            context.viewport,
            0.0,
        );
        for (index, option) in UPDATE_LATENCY_OPTIONS_MS.iter().copied().enumerate() {
            if let Some(bounds) = layout.options.get(index).copied() {
                if let Some(clipped) = clip_rect(bounds, context.viewport) {
                    hits.push(HitRegion {
                        bounds: clipped,
                        action: Action::Command(PageCommand::SetUpdateLatency(option)),
                        focus: Some(UPDATE_LATENCY_FOCUS),
                    });
                }
            }
        }
    }
    for (index, slot) in RailAccentSlot::ALL.iter().copied().enumerate() {
        if let Some(row) = measured.rail_accent_rows.get(index) {
            add_hit(
                &mut hits,
                context,
                row.row,
                Action::Command(PageCommand::CycleRailAccent { slot, delta: 1 }),
                RAIL_ACCENT_FOCUS.get(index).copied(),
            );
        }
    }
    for (index, (field, _, step)) in timing_specs().iter().copied().enumerate() {
        if let Some(row) = measured.rail_timing_rows.get(index) {
            add_hit(
                &mut hits,
                context,
                row.minus,
                Action::Command(PageCommand::AdjustRailTiming {
                    field,
                    delta_ms: -step,
                }),
                RAIL_TIMING_MINUS_FOCUS.get(index).copied(),
            );
            add_hit(
                &mut hits,
                context,
                row.plus,
                Action::Command(PageCommand::AdjustRailTiming {
                    field,
                    delta_ms: step,
                }),
                RAIL_TIMING_PLUS_FOCUS.get(index).copied(),
            );
        }
    }
    command_hit(
        &mut hits,
        context,
        measured.alerts_enabled_row.row,
        Action::Command(PageCommand::ToggleAlertsEnabled),
        Some(ALERTS_FOCUS),
        true,
    );
    let threshold_specs: [(AlertField, FocusId, FocusId); 4] = [
        (
            AlertField::MemoryUsed,
            MEMORY_MINUS_FOCUS,
            MEMORY_PLUS_FOCUS,
        ),
        (AlertField::DiskFree, DISK_MINUS_FOCUS, DISK_PLUS_FOCUS),
        (
            AlertField::BatteryLow,
            BATTERY_LOW_MINUS_FOCUS,
            BATTERY_LOW_PLUS_FOCUS,
        ),
        (
            AlertField::BatteryHealth,
            BATTERY_HEALTH_MINUS_FOCUS,
            BATTERY_HEALTH_PLUS_FOCUS,
        ),
    ];
    for (row, (field, minus_focus, plus_focus)) in measured
        .threshold_rows
        .iter()
        .zip(threshold_specs.into_iter())
    {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustAlertThreshold {
                field,
                delta_percent: -5,
            }),
            Some(minus_focus),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustAlertThreshold {
                field,
                delta_percent: 5,
            }),
            Some(plus_focus),
        );
    }
    add_hit(
        &mut hits,
        context,
        measured.cooldown_row.minus,
        Action::Command(PageCommand::AdjustAlertCooldown(-5)),
        Some(COOLDOWN_MINUS_FOCUS),
    );
    add_hit(
        &mut hits,
        context,
        measured.cooldown_row.plus,
        Action::Command(PageCommand::AdjustAlertCooldown(5)),
        Some(COOLDOWN_PLUS_FOCUS),
    );
    let hysteresis_fields: [AlertField; 4] = [
        AlertField::MemoryUsed,
        AlertField::DiskFree,
        AlertField::BatteryLow,
        AlertField::BatteryHealth,
    ];
    for (index, (row, field)) in measured
        .hysteresis_rows
        .iter()
        .zip(hysteresis_fields.into_iter())
        .enumerate()
    {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustAlertHysteresis {
                field,
                delta_percent: -1,
            }),
            HYSTERESIS_MINUS_FOCUS.get(index).copied(),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustAlertHysteresis {
                field,
                delta_percent: 1,
            }),
            HYSTERESIS_PLUS_FOCUS.get(index).copied(),
        );
    }
    command_hit(
        &mut hits,
        context,
        measured.tray_notify_row.row,
        Action::Command(PageCommand::ToggleTrayNotifications),
        Some(TRAY_NOTIFY_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.quiet_mode_row.row,
        Action::Command(PageCommand::ToggleQuietMode),
        Some(QUIET_MODE_FOCUS),
        true,
    );
    add_segment_hits(
        &mut hits,
        context,
        measured.quiet_hours_row.control,
        QUIET_WINDOW_PRESET_LABELS.len(),
        |index| Action::Command(PageCommand::SetQuietWindowPreset(index as u8)),
        QUIET_WINDOW_FOCUS,
        true,
    );
    for (row, start, minus_focus, plus_focus) in [
        (
            &measured.quiet_start_row,
            true,
            QUIET_START_MINUS_FOCUS,
            QUIET_START_PLUS_FOCUS,
        ),
        (
            &measured.quiet_end_row,
            false,
            QUIET_END_MINUS_FOCUS,
            QUIET_END_PLUS_FOCUS,
        ),
    ] {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustQuietWindow {
                start,
                delta_minutes: -30,
            }),
            Some(minus_focus),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustQuietWindow {
                start,
                delta_minutes: 30,
            }),
            Some(plus_focus),
        );
    }

    add_hit(
        &mut hits,
        context,
        measured.schedule_link,
        Action::Command(PageCommand::OpenSchedule),
        Some(SCHEDULE_LINK_FOCUS),
    );

    add_segment_hits(
        &mut hits,
        context,
        measured.retention_row.control,
        RetentionMode::ALL.len(),
        |index| {
            Action::Command(PageCommand::SetRetentionMode(
                RetentionMode::ALL[index.min(RetentionMode::ALL.len() - 1)],
            ))
        },
        RETENTION_FOCUS,
        true,
    );
    for (index, row) in measured.protected_rows.iter().enumerate() {
        if let Some(focus) = PROTECTED_FOCUS.get(index).copied() {
            add_hit(
                &mut hits,
                context,
                row.row,
                Action::Command(PageCommand::ToggleProtectedProcess(index)),
                Some(focus),
            );
        }
    }
    add_hit(
        &mut hits,
        context,
        measured.protected_name_field,
        Action::Command(PageCommand::BeginProtectedNameEdit),
        Some(PROTECTED_NAME_FOCUS),
    );
    command_hit(
        &mut hits,
        context,
        measured.protected_name_add,
        Action::Command(PageCommand::CommitProtectedName),
        Some(PROTECTED_NAME_ADD_FOCUS),
        true,
    );
    let custom_count = context.shell.custom_protected_process_names().len();
    for (index, row) in measured.custom_protected_rows.iter().enumerate() {
        if index < custom_count {
            command_hit(
                &mut hits,
                context,
                row.remove,
                Action::Command(PageCommand::RemoveProtectedProcess(index)),
                CUSTOM_PROTECTED_FOCUS.get(index).copied(),
                true,
            );
        }
    }
    command_hit(
        &mut hits,
        context,
        measured.data_buttons[0],
        Action::Command(PageCommand::ClearHistory),
        Some(CLEAR_HISTORY_FOCUS),
        !context.history.is_empty(),
    );
    command_hit(
        &mut hits,
        context,
        measured.data_buttons[1],
        Action::Command(PageCommand::ImportLegacy),
        Some(IMPORT_FOCUS),
        import_enabled(context),
    );
    command_hit(
        &mut hits,
        context,
        measured.data_buttons[2],
        Action::Command(PageCommand::CopyDiagnostics),
        Some(COPY_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.data_buttons[3],
        Action::Command(PageCommand::ClearUsage),
        Some(CLEAR_USAGE_FOCUS),
        !context.shell.usage_archive().is_empty(),
    );
    command_hit(
        &mut hits,
        context,
        measured.replay_buttons[0],
        Action::Command(PageCommand::ReplayOnboarding),
        Some(REPLAY_WELCOME_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.replay_buttons[1],
        Action::Command(PageCommand::ReplayWhatsNew),
        Some(REPLAY_WHATS_NEW_FOCUS),
        true,
    );
    {
        let recorder = context.shell.recorder_view();
        let enabled = recorder_button_enabled(&recorder);
        command_hit(
            &mut hits,
            context,
            measured.recorder_toggle.row,
            Action::Command(PageCommand::ToggleBootRecorder),
            Some(RECORDER_TOGGLE_FOCUS),
            true,
        );
        let commands = [
            PageCommand::StartRecorderService,
            PageCommand::StopRecorderService,
            PageCommand::RemoveRecorderRegistration,
            PageCommand::DeleteRecorderData,
        ];
        for (index, command) in commands.into_iter().enumerate() {
            command_hit(
                &mut hits,
                context,
                measured.recorder_buttons[index],
                Action::Command(command),
                Some(RECORDER_BUTTON_FOCUS[index]),
                enabled[index],
            );
        }
    }
    let body_viewport = rect(
        context.viewport.left,
        context.viewport.top + measured.body_top,
        context.viewport.right,
        context.viewport.bottom,
    );
    hits.retain_mut(|hit| {
        let pinned = matches!(
            hit.action,
            Action::Command(
                PageCommand::ToggleSettingsSectionMenu
                    | PageCommand::SelectSettingsSection(_)
                    | PageCommand::AcknowledgeAlerts
            )
        );
        if pinned {
            return true;
        }
        match hit.action {
            Action::Command(command) => {
                if let Some(section) = command_section(command) {
                    if section != selected_section {
                        return false;
                    }
                }
            }
            _ => {}
        }
        match clip_rect(hit.bounds, body_viewport) {
            Some(clipped) => {
                hit.bounds = clipped;
                true
            }
            None => false,
        }
    });
    hits
}

fn draw_segmented_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &SegmentRowLayout,
    label: &str,
    labels: &[&str],
    selected: usize,
    hovered: Option<usize>,
    focus: FocusId,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(label, label_bounds, brush_ref(&canvas.brushes.muted));
    let control_bounds = screen_rect(context.viewport, row.control, context.scroll_offset);
    let key = focus.as_str();
    let pill = context
        .motion
        .control_spring(key, selected as f32, context.now_ms);
    canvas.segmented(control_bounds, labels, selected, Some(pill), hovered);
    if context.focused == Some(focus) {
        canvas.focus_ring(control_bounds, RADIUS_CONTROL);
    }
}

fn draw_icon_pack_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &SegmentRowLayout,
    caption: D2D_RECT_F,
    labels: &[&str],
    previews: &[(Icon, IconPack)],
    selected: usize,
    hovered: Option<usize>,
    focus: FocusId,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small("App icons", label_bounds, brush_ref(&canvas.brushes.muted));
    let control_bounds = screen_rect(context.viewport, row.control, context.scroll_offset);
    let key = focus.as_str();
    let pill = context
        .motion
        .control_spring(key, selected as f32, context.now_ms);
    canvas.segmented_with_icon_previews(
        control_bounds,
        labels,
        previews,
        selected,
        Some(pill),
        hovered,
    );
    if context.focused == Some(focus) {
        canvas.focus_ring(control_bounds, RADIUS_CONTROL);
    }
    let caption_bounds = screen_rect(context.viewport, caption, context.scroll_offset);
    if width(caption_bounds) <= 0.0 || height(caption_bounds) <= 0.0 {
        return;
    }
    let max_chars = charts::chars_for_width(width(caption_bounds), TYPE_CAPTION * 0.55).max(1);
    for (index, line) in charts::wrap_lines(ICON_PACK_CAPTION, max_chars, 2)
        .iter()
        .enumerate()
    {
        let top = caption_bounds.top + index as f32 * ICON_PACK_CAPTION_LINE_HEIGHT;
        let line_bounds = rect(
            caption_bounds.left,
            top,
            caption_bounds.right,
            (top + ICON_PACK_CAPTION_LINE_HEIGHT).min(caption_bounds.bottom),
        );
        if height(line_bounds) <= 0.0 {
            break;
        }
        canvas.text_caption(
            &charts::fit_text(line, width(line_bounds), TYPE_CAPTION),
            line_bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

fn draw_rail_theme_picker(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &SegmentRowLayout,
    chips: &[D2D_RECT_F; RAIL_THEME_CHIP_COUNT],
    selected: RailTheme,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small("Rail theme", label_bounds, brush_ref(&canvas.brushes.muted));
    let settings = context.shell.current_settings();
    let preview_theme = crate::theme::resolved_theme(&settings, crate::theme::system_is_light());
    for (index, theme) in RailTheme::ALL.iter().copied().enumerate() {
        let Some(chip) = chips.get(index).copied() else {
            continue;
        };
        let bounds = screen_rect(context.viewport, chip, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        let action = Action::Command(PageCommand::SetRailTheme(theme));
        let hovered = context.hover == Some(action);
        let active = theme == selected;
        canvas.choice_tile(
            bounds,
            active,
            hovered,
            context.focused == Some(RAIL_THEME_FOCUS) && active,
            RADIUS_CONTROL,
            1.5,
        );
        // Three stop dots preview the theme's gradient colours.
        let dot_radius = 3.5_f32;
        let dot_step = dot_radius * 2.0 + 2.0;
        let dots_left = bounds.left + SPACE_3;
        let mid_y = bounds.top + height(bounds) * 0.5;
        let stops = rail_paint::preview_theme_stops(theme, preview_theme);
        for (dot, stop) in stops.iter().enumerate() {
            if let Ok(swatch) = solid(canvas.target, *stop) {
                canvas.fill_circle(
                    dots_left + dot as f32 * dot_step + dot_radius,
                    mid_y,
                    dot_radius,
                    brush_ref(&swatch),
                );
            }
        }
        let text_bounds = rect(
            dots_left + 3.0 * dot_step + SPACE_1,
            bounds.top,
            bounds.right - SPACE_2,
            bounds.bottom,
        );
        let _ = canvas.text(
            &charts::fit_text(theme.name(), width(text_bounds), TYPE_SMALL),
            text_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            true,
            brush_ref(if active {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.muted
            }),
        );
    }
}

fn draw_toggle_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &ToggleRowLayout,
    label: &str,
    detail: &str,
    on: bool,
    action: Action,
    focus: FocusId,
    enabled: bool,
) {
    let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
    canvas.nested_row(row_bounds, enabled && context.hover == Some(action), false);
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(if enabled {
            &canvas.brushes.ink
        } else {
            &canvas.brushes.faint
        }),
    );
    if detail.is_empty() {
        return;
    }
    let detail_bounds = screen_rect(context.viewport, row.detail, context.scroll_offset);
    canvas.text_caption(
        &charts::fit_text(detail, width(detail_bounds), TYPE_CAPTION),
        detail_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let toggle_bounds = screen_rect(context.viewport, row.toggle, context.scroll_offset);
    let focused = enabled && context.focused == Some(focus);
    let key = focus.as_str();
    let target = if on { 1.0 } else { 0.0 };
    let thumb = context.motion.control_spring(key, target, context.now_ms);
    canvas.toggle(toggle_bounds, on, thumb, focused);
}

fn draw_adjust_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &AdjustRowLayout,
    label: &str,
    value: &str,
    minus_action: Action,
    plus_action: Action,
    minus_focus: FocusId,
    plus_focus: FocusId,
) {
    let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
    canvas.nested_row(row_bounds, false, false);
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(value, width(value_bounds), TYPE_SMALL),
        value_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let minus_bounds = screen_rect(context.viewport, row.minus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        minus_bounds,
        Icon::Minus,
        ButtonKind::Secondary,
        minus_action,
        Some(minus_focus),
        true,
    );
    let plus_bounds = screen_rect(context.viewport, row.plus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        plus_bounds,
        Icon::Plus,
        ButtonKind::Secondary,
        plus_action,
        Some(plus_focus),
        true,
    );
}

fn draw_update_latency_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &UpdateLatencyRowLayout,
    selected_ms: u32,
) {
    let label = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small("Update latency", label, brush_ref(&canvas.brushes.ink));
    let field = screen_rect(context.viewport, row.field, context.scroll_offset);
    if width(field) <= 0.0 || height(field) <= 0.0 {
        return;
    }
    let open = context.shell.update_latency_open();
    let hovered = context.hover == Some(Action::Command(PageCommand::ToggleUpdateLatencyMenu));
    let focused = context.focused == Some(UPDATE_LATENCY_FOCUS);
    canvas.dropdown_field(field, &latency_label(selected_ms), open, hovered, focused);
}

fn draw_update_latency_menu(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &UpdateLatencyRowLayout,
    selected_ms: u32,
) {
    if !context.shell.update_latency_open() {
        return;
    }
    let field = screen_rect(context.viewport, row.field, context.scroll_offset);
    let layout = dropdown_layout(
        field,
        UPDATE_LATENCY_OPTIONS_MS.len(),
        context.viewport,
        0.0,
    );
    let labels: Vec<String> = UPDATE_LATENCY_OPTIONS_MS
        .iter()
        .copied()
        .map(latency_label)
        .collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let hovered = UPDATE_LATENCY_OPTIONS_MS
        .iter()
        .position(|ms| context.hover == Some(Action::Command(PageCommand::SetUpdateLatency(*ms))));
    let selected = latency_index(selected_ms);
    canvas.dropdown_options(&layout, &label_refs, Some(selected), None, hovered, &[]);
}

fn draw_rail_size_slider(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &AdjustRowLayout,
    rail_size_dip: u32,
    focus: FocusId,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small("Rail size", label_bounds, brush_ref(&canvas.brushes.ink));
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    let value_text = format!("{rail_size_dip} DIP");
    let chip_width = charts::badge_width(&value_text).min(width(value_bounds));
    let value_chip = rect(
        value_bounds.right - chip_width,
        value_bounds.top + 2.0,
        value_bounds.right,
        value_bounds.bottom - 2.0,
    );
    canvas.chip(value_chip, &value_text, ChipTone::Accent);
    let slider = screen_rect(context.viewport, row.slider, context.scroll_offset);
    let span = (RAIL_SIZE_MAX_DIP - RAIL_SIZE_MIN_DIP).max(1) as f32;
    let fraction = (rail_size_dip.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP) - RAIL_SIZE_MIN_DIP)
        as f32
        / span;
    canvas.slider(slider, fraction, context.focused == Some(focus));
    let minus = screen_rect(context.viewport, row.minus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        minus,
        Icon::Minus,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SetRailSize(previous_rail_size(rail_size_dip))),
        Some(focus),
        true,
    );
    let plus = screen_rect(context.viewport, row.plus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        plus,
        Icon::Plus,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SetRailSize(next_rail_size(rail_size_dip))),
        Some(focus),
        true,
    );
}

fn draw_scale_slider(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &AdjustRowLayout,
    label: &str,
    percent: u32,
    min: u32,
    max: u32,
    minus_action: Action,
    plus_action: Action,
    focus: FocusId,
) {
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    let value_text = format!("{percent}%");
    let chip_width = charts::badge_width(&value_text).min(width(value_bounds));
    let value_chip = rect(
        value_bounds.right - chip_width,
        value_bounds.top + 2.0,
        value_bounds.right,
        value_bounds.bottom - 2.0,
    );
    canvas.chip(value_chip, &value_text, ChipTone::Accent);
    let slider = screen_rect(context.viewport, row.slider, context.scroll_offset);
    let span = (max - min).max(1) as f32;
    let fraction = (percent.clamp(min, max) - min) as f32 / span;
    canvas.slider(slider, fraction, context.focused == Some(focus));
    let minus = screen_rect(context.viewport, row.minus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        minus,
        Icon::Minus,
        ButtonKind::Secondary,
        minus_action,
        Some(focus),
        true,
    );
    let plus = screen_rect(context.viewport, row.plus, context.scroll_offset);
    paint_icon_button_feedback(
        canvas,
        context,
        plus,
        Icon::Plus,
        ButtonKind::Secondary,
        plus_action,
        Some(focus),
        true,
    );
}

fn rail_style_index(style: RailVisualStyle) -> usize {
    RailVisualStyle::ALL
        .iter()
        .position(|item| *item == style)
        .unwrap_or(0)
}

fn draw_rail_items(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &SettingsLayout,
    enabled: &[RailMetric],
) {
    let title = screen_rect(
        context.viewport,
        measured.rail_items_title,
        context.scroll_offset,
    );
    canvas.text_small(
        &charts::fit_text(
            "Rail items (first four visible, scroll for more)",
            width(title),
            TYPE_SMALL,
        ),
        title,
        brush_ref(&canvas.brushes.muted),
    );
    let rows = rail_item_display(enabled);
    let enabled_count = enabled.len();
    for (row, (metric, visible)) in measured.rail_item_rows.iter().zip(rows.into_iter()) {
        let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
        canvas.nested_row(row_bounds, false, false);
        let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
        if width(label_bounds) <= 0.0 || height(label_bounds) <= 0.0 {
            continue;
        }
        let text = if visible {
            match enabled.iter().position(|item| *item == metric) {
                Some(position) => format!("{}. {}", position + 1, metric.name()),
                None => metric.name().to_string(),
            }
        } else {
            format!("{} (hidden)", metric.name())
        };
        canvas.text_small(
            &charts::fit_text(&text, width(label_bounds), TYPE_SMALL),
            label_bounds,
            brush_ref(if visible {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.faint
            }),
        );
        let up = screen_rect(context.viewport, row.up, context.scroll_offset);
        let down = screen_rect(context.viewport, row.down, context.scroll_offset);
        let toggle = screen_rect(context.viewport, row.toggle, context.scroll_offset);
        let position = enabled.iter().position(|item| *item == metric);
        let up_enabled = visible && position.unwrap_or(0) > 0;
        let down_enabled =
            visible && position.map_or(false, |position| position + 1 < enabled_count);
        let up_action = Action::Command(PageCommand::MoveRailMetric { metric, delta: -1 });
        let down_action = Action::Command(PageCommand::MoveRailMetric { metric, delta: 1 });
        paint_icon_button_feedback(
            canvas,
            context,
            up,
            Icon::ArrowUp,
            ButtonKind::Secondary,
            up_action,
            Some(RAIL_ITEM_UP_FOCUS[metric.index()]),
            up_enabled,
        );
        paint_icon_button_feedback(
            canvas,
            context,
            down,
            Icon::ArrowDown,
            ButtonKind::Secondary,
            down_action,
            Some(RAIL_ITEM_DOWN_FOCUS[metric.index()]),
            down_enabled,
        );
        paint_button_feedback(
            canvas,
            context,
            toggle,
            if visible { "Hide" } else { "Show" },
            ButtonKind::Secondary,
            Action::Command(PageCommand::ToggleRailItem(metric)),
            Some(RAIL_ITEM_TOGGLE_FOCUS[metric.index()]),
            true,
        );
    }
}

fn draw_rail_accent_row(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    row: &RailAccentRowLayout,
    slot: RailAccentSlot,
    accent: RailAccent,
    focus: FocusId,
) {
    let action = Action::Command(PageCommand::CycleRailAccent { slot, delta: 1 });
    let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
    canvas.nested_row(row_bounds, context.hover == Some(action), false);
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    canvas.text_small(
        &charts::fit_text(slot.label(), width(label_bounds), TYPE_SMALL),
        label_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
        canvas.field_surface(
            value_bounds,
            context.focused == Some(focus),
            false,
            RADIUS_CONTROL,
            1.0,
        );
        let color = accent_color(accent, canvas.tokens.accent);
        if let Ok(swatch) = solid(canvas.target, color) {
            canvas.fill_circle(
                value_bounds.left + 14.0,
                value_bounds.top + height(value_bounds) * 0.5,
                5.5,
                brush_ref(&swatch),
            );
        }
        let text_bounds = rect(
            value_bounds.left + 26.0,
            value_bounds.top,
            value_bounds.right - 8.0,
            value_bounds.bottom,
        );
        canvas.text_small(
            &charts::fit_text(accent.name(), width(text_bounds), TYPE_SMALL),
            text_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        if context.focused == Some(focus) {
            canvas.focus_ring(value_bounds, RADIUS_CONTROL);
        }
    }
}

fn draw_rail_preview(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &SettingsLayout,
    rail_enabled: bool,
    edge: RailEdge,
    rail_size_dip: u32,
    music_visible: bool,
) {
    let heading_bounds = screen_rect(
        context.viewport,
        layout.rail_preview_heading,
        context.scroll_offset,
    );
    let heading = rail_preview_heading_text(edge, rail_size_dip);
    canvas.text_small(
        &charts::fit_text(&heading, width(heading_bounds), TYPE_SMALL),
        heading_bounds,
        brush_ref(&canvas.brushes.ink),
    );

    let frame = screen_rect(context.viewport, layout.rail_preview, context.scroll_offset);
    let suppressed = context.shell.quiet_for_rail() || crate::rail::fullscreen_suppressed();
    if width(frame) > 0.0 && height(frame) > 0.0 {
        canvas.field_surface(frame, false, false, RADIUS_SMALL, 1.0);
        let settings = context.shell.rail_settings();
        let geometry = rail_preview_geometry_at(
            frame,
            rail_size_dip,
            edge,
            settings.rail_position_percent,
            music_visible,
        );
        let theme = crate::theme::resolved_theme(&settings, crate::theme::system_is_light());
        let reveal = context
            .motion
            .sample(crate::ui::motion::RAIL_PREVIEW, context.now_ms)
            .unwrap_or(1.0);
        let readings = crate::rail::preview_readings().unwrap_or_else(|| {
            // With the rail disabled (and in render captures) use the page's
            // available percentages. Network throughput is not a percentage.
            let bundle = context.telemetry;
            let values = [
                Some(&bundle.cpu.total),
                Some(&bundle.gpu.max_engine),
                Some(&bundle.memory.utilization),
                Some(&bundle.storage.activity),
                Some(&bundle.battery.percent),
                None,
            ]
            .map(|entry| {
                entry
                    .filter(|entry| {
                        !entry.stale && entry.is_available() && entry.value.value.is_finite()
                    })
                    .map(|entry| (entry.value.value / 100.0) as f32)
            });
            crate::rail::PreviewReadings {
                values,
                trends: [[f32::NAN; rail_paint::TREND_POINTS]; RailMetric::COUNT],
                media: Default::default(),
                offset: 0,
            }
        });
        let _ = rail_paint::draw_preview(
            canvas.target,
            canvas.write,
            &geometry,
            &settings,
            theme,
            reveal,
            &readings,
        );
    }

    let note_bounds = screen_rect(
        context.viewport,
        layout.rail_preview_note,
        context.scroll_offset,
    );
    let note = rail_preview_note_text(rail_enabled, suppressed);
    canvas.text_caption(
        &charts::fit_text(&note, width(note_bounds), TYPE_CAPTION),
        note_bounds,
        brush_ref(if rail_enabled && !suppressed {
            &canvas.brushes.muted
        } else {
            &canvas.brushes.amber
        }),
    );
}

fn draw_section_picker(canvas: &Canvas<'_>, context: &PageContext<'_>, measured: &SettingsLayout) {
    let badge_bounds = screen_rect(
        context.viewport,
        measured.section_alert_badge,
        context.scroll_offset,
    );
    let caption_bounds = screen_rect(
        context.viewport,
        measured.section_picker_caption,
        context.scroll_offset,
    );
    let reserved = if height(badge_bounds) > 0.0 {
        width(badge_bounds) + SPACE_2
    } else {
        0.0
    };
    if width(caption_bounds) > reserved {
        let caption_right = caption_bounds.right - reserved;
        let caption_rect = rect(
            caption_bounds.left,
            caption_bounds.top,
            caption_right,
            caption_bounds.bottom,
        );
        canvas.text_caption(
            &charts::fit_text("Settings section", width(caption_rect), TYPE_CAPTION),
            caption_rect,
            brush_ref(&canvas.brushes.muted),
        );
    }
    if height(badge_bounds) > 0.0 && width(badge_bounds) > 0.0 {
        let status = context.shell.alert_status();
        let (label, tone) = alert_summary(&status);
        let chip_width = charts::badge_width(&label).min(width(badge_bounds));
        let chip = rect(
            badge_bounds.right - chip_width,
            badge_bounds.top,
            badge_bounds.right,
            badge_bounds.bottom,
        );
        canvas.chip(chip, &label, tone);
    }
    let field_bounds = screen_rect(
        context.viewport,
        measured.section_picker,
        context.scroll_offset,
    );
    if width(field_bounds) <= 0.0 || height(field_bounds) <= 0.0 {
        return;
    }
    let open = context.shell.settings_section_menu_open();
    let hovered = context.hover == Some(Action::Command(PageCommand::ToggleSettingsSectionMenu));
    let focused = context.focused == Some(SETTINGS_SECTION_PICKER_FOCUS);
    canvas.dropdown_field(
        field_bounds,
        context.shell.settings_section().label(),
        open,
        hovered,
        focused,
    );
}

fn draw_section_picker_menu(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &SettingsLayout,
) {
    if !context.shell.settings_section_menu_open() {
        return;
    }
    let field = screen_rect(
        context.viewport,
        measured.section_picker,
        context.scroll_offset,
    );
    if width(field) <= 0.0 || height(field) <= 0.0 {
        return;
    }
    let layout = dropdown_layout(field, SettingsSection::ALL.len(), context.viewport, 0.0);
    let labels: Vec<&str> = SettingsSection::ALL
        .iter()
        .copied()
        .map(SettingsSection::label)
        .collect();
    let selected = SettingsSection::ALL
        .iter()
        .position(|section| *section == context.shell.settings_section());
    let hovered = SettingsSection::ALL.iter().position(|section| {
        context.hover
            == Some(Action::Command(PageCommand::SelectSettingsSection(
                *section,
            )))
    });
    canvas.dropdown_options(&layout, &labels, selected, None, hovered, &[]);
}

/// Draws the honest fill diagram for one preview tile: a trace confined to
/// the recording side of the fixed-scale plot and blank space on the other.
fn draw_fill_preview(canvas: &Canvas<'_>, diagram: D2D_RECT_F, direction: ChartFillDirection) {
    let plot_left = diagram.left + SPACE_2;
    let plot_right = diagram.right - SPACE_2;
    let plot_top = diagram.top + 8.0;
    let plot_bottom = diagram.bottom - 8.0;
    let plot_width = (plot_right - plot_left).max(0.0);
    let plot_height = (plot_bottom - plot_top).max(0.0);
    if plot_width <= 4.0 || plot_height <= 4.0 {
        return;
    }
    canvas.line(
        plot_left,
        plot_bottom,
        plot_right,
        plot_bottom,
        1.0,
        brush_ref(&canvas.brushes.border),
    );
    let values = [0.28_f32, 0.55, 0.40, 0.78, 0.62];
    let trace_width = plot_width * 0.42;
    let start_x = match direction {
        ChartFillDirection::FromLeft => plot_left,
        ChartFillDirection::Center => plot_left + (plot_width - trace_width) * 0.5,
        ChartFillDirection::FromRight => plot_right - trace_width,
    };
    let points: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let t = index as f32 / (values.len() - 1) as f32;
            (
                start_x + trace_width * t,
                plot_bottom - plot_height * *value,
            )
        })
        .collect();
    for pair in points.windows(2) {
        canvas.line(
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1,
            2.0,
            brush_ref(&canvas.brushes.accent),
        );
    }
    if let Some(&(x, y)) = points.first() {
        canvas.fill_circle(x, y, 2.5, brush_ref(&canvas.brushes.accent));
    }
    let boundary_x = match direction {
        ChartFillDirection::FromLeft => start_x + trace_width,
        ChartFillDirection::Center => start_x,
        ChartFillDirection::FromRight => start_x,
    };
    canvas.line(
        boundary_x,
        plot_top,
        boundary_x,
        plot_bottom,
        1.0,
        brush_ref(&canvas.brushes.track),
    );
    if direction == ChartFillDirection::Center {
        canvas.line(
            start_x + trace_width,
            plot_top,
            start_x + trace_width,
            plot_bottom,
            1.0,
            brush_ref(&canvas.brushes.track),
        );
    }
}

fn draw_chart_card(canvas: &Canvas<'_>, context: &PageContext<'_>, measured: &SettingsLayout) {
    let settings = context.shell.current_settings();
    let card = screen_rect(context.viewport, measured.chart_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.chart_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Sliders, title, "Charts");
    let subtitle = screen_rect(
        context.viewport,
        measured.chart_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        &charts::fit_text(
            "Shared timeline fill and chart height. The tiles are labelled diagrams, not readings.",
            width(subtitle),
            TYPE_CAPTION,
        ),
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    let fill_label = screen_rect(
        context.viewport,
        measured.chart_fill_label,
        context.scroll_offset,
    );
    canvas.text_small(
        &charts::fit_text("Timeline fill direction", width(fill_label), TYPE_SMALL),
        fill_label,
        brush_ref(&canvas.brushes.muted),
    );
    let scale = sanitize_text_scale(charts::text_scale_factor());
    for (index, direction) in ChartFillDirection::ALL.iter().copied().enumerate() {
        let Some(tile) = measured.chart_fill_tiles.get(index).copied() else {
            continue;
        };
        let bounds = screen_rect(context.viewport, tile, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        let action = Action::Command(PageCommand::SetChartFillDirection(direction));
        let selected = settings.chart_fill_direction == direction;
        let hovered = context.hover == Some(action);
        let focused = context.focused == Some(CHART_FILL_FOCUS[index]);
        canvas.choice_tile(bounds, selected, hovered, focused, RADIUS_CONTROL, 1.5);
        let label_top = bounds.top + 10.0;
        let label_bottom = (label_top + 24.0 * scale).min(bounds.bottom);
        let label_bounds = rect(
            bounds.left + SPACE_3,
            label_top,
            bounds.right - SPACE_3,
            label_bottom,
        );
        let label = charts::fit_text(direction.name(), width(label_bounds), TYPE_SMALL);
        let _ = canvas.text(
            &label,
            label_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            true,
            brush_ref(if selected {
                &canvas.brushes.accent
            } else {
                &canvas.brushes.ink
            }),
        );
        let diagram = rect(
            bounds.left + SPACE_3,
            label_bottom + SPACE_2,
            bounds.right - SPACE_3,
            bounds.bottom - 10.0,
        );
        if width(diagram) > 0.0 && height(diagram) > 0.0 {
            canvas.inset_panel(diagram, RADIUS_SMALL);
            draw_fill_preview(canvas, diagram, direction);
        }
    }

    let row = &measured.chart_height_row;
    let chart_height_row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
    canvas.nested_row(chart_height_row_bounds, false, false);
    let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
    if width(label_bounds) > 0.0 && height(label_bounds) > 0.0 {
        let label = charts::fit_text("Chart height", width(label_bounds), TYPE_SMALL);
        let _ = canvas.text(
            &label,
            label_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.ink),
        );
    }
    let value_bounds = screen_rect(context.viewport, row.value, context.scroll_offset);
    if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
        let current = clamp_chart_height_dip(settings.chart_height_dip);
        let value_text = format!("{current} DIP");
        let chip_bounds = rect(
            value_bounds.left,
            value_bounds.top + 2.0,
            value_bounds.right,
            value_bounds.bottom - 2.0,
        );
        let fitted = charts::fit_text(
            &value_text,
            (width(chip_bounds) - SPACE_2 * 2.0).max(0.0),
            TYPE_CAPTION,
        );
        canvas.chip(chip_bounds, &fitted, ChipTone::Accent);
    }
    let current = clamp_chart_height_dip(settings.chart_height_dip);
    let minus_enabled = current > CHART_HEIGHT_MIN_DIP;
    let plus_enabled = current < CHART_HEIGHT_MAX_DIP;
    let reset_enabled = current != CHART_HEIGHT_DEFAULT_DIP;
    let minus_action = Action::Command(PageCommand::AdjustChartHeight(
        -(CHART_HEIGHT_STEP_DIP as i32),
    ));
    let plus_action = Action::Command(PageCommand::AdjustChartHeight(CHART_HEIGHT_STEP_DIP as i32));
    let reset_action = Action::Command(PageCommand::ResetChartHeight);
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(context.viewport, row.minus, context.scroll_offset),
        Icon::Minus,
        ButtonKind::Secondary,
        minus_action,
        Some(CHART_HEIGHT_MINUS_FOCUS),
        minus_enabled,
    );
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(context.viewport, row.plus, context.scroll_offset),
        Icon::Plus,
        ButtonKind::Secondary,
        plus_action,
        Some(CHART_HEIGHT_PLUS_FOCUS),
        plus_enabled,
    );
    paint_button_feedback(
        canvas,
        context,
        screen_rect(context.viewport, row.reset, context.scroll_offset),
        "Reset",
        ButtonKind::Secondary,
        reset_action,
        Some(CHART_HEIGHT_RESET_FOCUS),
        reset_enabled,
    );
}

fn draw_schedule_card(canvas: &Canvas<'_>, context: &PageContext<'_>, measured: &SettingsLayout) {
    let card = screen_rect(
        context.viewport,
        measured.schedule_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.schedule_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Calendar, title, "Schedule");
    let subtitle = screen_rect(
        context.viewport,
        measured.schedule_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Schedules, the calendar and run history live on the Schedule page.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.schedule_link,
        Icon::Calendar,
        "Open Schedule",
        ButtonKind::Primary,
        Action::Command(PageCommand::OpenSchedule),
        Some(SCHEDULE_LINK_FOCUS),
        true,
    );
}

fn draw_alert_card(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &SettingsLayout) {
    let card = screen_rect(context.viewport, layout.alert_card, context.scroll_offset);
    if height(card) <= 0.0 {
        return;
    }
    let progress = crate::host::clamp_alpha(
        context
            .motion
            .sample(crate::ui::motion::ALERT, context.now_ms)
            .unwrap_or(1.0),
    );
    let badge_alpha = context
        .motion
        .existing_fade("alert-badge", context.now_ms)
        .unwrap_or(1.0);
    let _ = crate::host::paint_with_alpha(canvas.target, card, progress, || {
        canvas.card(card);
        let status = context.shell.alert_status();
        let (label, tone) = alert_summary(&status);
        let chip_area = screen_rect(context.viewport, layout.alert_chip, context.scroll_offset);
        let chip_width = charts::badge_width(&label).min(width(chip_area));
        if chip_width > 0.0 {
            let chip_bounds = rect(
                chip_area.left,
                chip_area.top,
                chip_area.left + chip_width,
                chip_area.bottom,
            );
            let _ = crate::host::paint_with_alpha(canvas.target, chip_bounds, badge_alpha, || {
                canvas.chip(chip_bounds, &label, tone);
                Ok(())
            });
        }
        let detail_bounds =
            screen_rect(context.viewport, layout.alert_detail, context.scroll_offset);
        let detail = alert_detail(&status);
        canvas.text_caption(
            &charts::fit_text(&detail, width(detail_bounds), TYPE_CAPTION),
            detail_bounds,
            brush_ref(&canvas.brushes.muted),
        );
        draw_command_button_icon(
            canvas,
            context,
            layout.alert_ack,
            Icon::Check,
            "Acknowledge alerts",
            ButtonKind::Secondary,
            Action::Command(PageCommand::AcknowledgeAlerts),
            Some(ACK_FOCUS),
            !status.active.is_empty(),
        );
        Ok(())
    });
}

/// Paints the Settings page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    let settings = context.shell.current_settings();
    let health = &settings.health_alerts;
    let pinned = PageContext {
        scroll_offset: 0.0,
        ..*context
    };
    draw_page_heading(canvas, &pinned);

    draw_alert_card(canvas, &pinned, &measured);
    draw_section_picker(canvas, &pinned, &measured);
    let selected = measured.selected_section;
    let body_viewport = rect(
        context.viewport.left,
        context.viewport.top + measured.body_top,
        context.viewport.right,
        context.viewport.bottom,
    );
    unsafe {
        canvas.target.PushAxisAlignedClip(
            &body_viewport,
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
    }

    if selected == SettingsSection::Appearance {
        with_card_entrance(
            canvas,
            context,
            0,
            measured.appearance_card,
            |canvas, context| {
                let card = screen_rect(
                    context.viewport,
                    measured.appearance_card,
                    context.scroll_offset,
                );
                canvas.card(card);
                let title = screen_rect(
                    context.viewport,
                    measured.appearance_title,
                    context.scroll_offset,
                );
                draw_card_title(canvas, Icon::Palette, title, "Appearance & display");
                let subtitle = screen_rect(
                    context.viewport,
                    measured.appearance_subtitle,
                    context.scroll_offset,
                );
                canvas.text_caption(
                    "Theme, icons, scaling and startup apply to the whole app.",
                    subtitle,
                    brush_ref(&canvas.brushes.muted),
                );
                let hovered_theme = THEMES.iter().position(|theme| {
                    context.hover == Some(Action::Command(PageCommand::SetTheme(*theme)))
                });
                draw_segmented_row(
                    canvas,
                    context,
                    &measured.theme_row,
                    "Theme",
                    &THEME_LABELS,
                    theme_index(settings.theme),
                    hovered_theme,
                    THEME_FOCUS,
                );
                let hovered_icon_pack = IconPack::ALL.iter().position(|pack| {
                    context.hover == Some(Action::Command(PageCommand::SetIconPack(*pack)))
                });
                draw_icon_pack_row(
                    canvas,
                    context,
                    &measured.icon_pack_row,
                    measured.icon_pack_caption,
                    &ICON_PACK_LABELS,
                    &ICON_PACK_PREVIEWS,
                    icon_pack_index(settings.icon_pack),
                    hovered_icon_pack,
                    ICON_PACK_FOCUS,
                );
                let hovered_dark_style = (0..2).find(|index| {
                    context.hover
                        == Some(Action::Command(PageCommand::SetSystemDarkAmoled(
                            *index == 1,
                        )))
                });
                draw_segmented_row(
                    canvas,
                    context,
                    &measured.dark_style_row,
                    "Windows dark style",
                    &["Dark", "AMOLED"],
                    usize::from(settings.system_dark_amoled),
                    hovered_dark_style,
                    DARK_STYLE_FOCUS,
                );
                let start_enabled = start_with_windows_enabled(context);
                let start_detail = if let Some(message) = context.shell.sign_in_message() {
                    message
                } else if context.shell.sign_in_registered() {
                    "Registered to start when you sign in.".to_string()
                } else {
                    "Not registered to start when you sign in.".to_string()
                };
                draw_toggle_row(
                    canvas,
                    context,
                    &measured.start_row,
                    "Start with Windows",
                    &start_detail,
                    context.shell.sign_in_registered(),
                    Action::Command(PageCommand::ToggleAutoStart),
                    START_FOCUS,
                    start_enabled,
                );
                draw_toggle_row(
                    canvas,
                    context,
                    &measured.tray_row,
                    "Close to tray",
                    "Closing the main window keeps the rail and tray running.",
                    settings.close_to_tray,
                    Action::Command(PageCommand::ToggleCloseToTray),
                    TRAY_FOCUS,
                    true,
                );
                let ui_percent = context.shell.app_ui_scale_slider_value();
                draw_scale_slider(
                    canvas,
                    context,
                    &measured.app_ui_scale_row,
                    "App UI scale",
                    ui_percent,
                    APP_UI_SCALE_MIN_PERCENT,
                    APP_UI_SCALE_MAX_PERCENT,
                    Action::Command(PageCommand::SetAppUiScale(previous_scale(
                        ui_percent,
                        &APP_UI_SCALE_STEPS,
                    ))),
                    Action::Command(PageCommand::SetAppUiScale(next_scale_step(
                        ui_percent,
                        &APP_UI_SCALE_STEPS,
                    ))),
                    APP_UI_SCALE_FOCUS,
                );
                let text_percent = context.shell.app_text_scale_slider_value();
                draw_scale_slider(
                    canvas,
                    context,
                    &measured.app_text_scale_row,
                    "App text scale",
                    text_percent,
                    APP_TEXT_SCALE_MIN_PERCENT,
                    APP_TEXT_SCALE_MAX_PERCENT,
                    Action::Command(PageCommand::SetAppTextScale(previous_scale(
                        text_percent,
                        &APP_TEXT_SCALE_STEPS,
                    ))),
                    Action::Command(PageCommand::SetAppTextScale(next_scale_step(
                        text_percent,
                        &APP_TEXT_SCALE_STEPS,
                    ))),
                    APP_TEXT_SCALE_FOCUS,
                );
            },
        );
    }

    if selected == SettingsSection::Charts {
        with_card_entrance(
            canvas,
            context,
            0,
            measured.chart_card,
            |canvas, context| {
                draw_chart_card(canvas, context, &measured);
            },
        );
    }

    if selected == SettingsSection::Rail {
        with_card_entrance(canvas, context, 0, measured.rail_card, |canvas, context| {
            let card = screen_rect(context.viewport, measured.rail_card, context.scroll_offset);
            canvas.card(card);
            let title = screen_rect(context.viewport, measured.rail_title, context.scroll_offset);
            draw_card_title(canvas, Icon::Rail, title, "Edge rail");
            let subtitle = screen_rect(
                context.viewport,
                measured.rail_subtitle,
                context.scroll_offset,
            );
            canvas.text_caption(
                "Placement and size for the floating rail.",
                subtitle,
                brush_ref(&canvas.brushes.muted),
            );
            draw_toggle_row(
                canvas,
                context,
                &measured.rail_enabled_row,
                "Edge rail",
                "Show the floating rail at the selected screen edge.",
                settings.rail_enabled,
                Action::Command(PageCommand::ToggleRailEnabled),
                RAIL_FOCUS,
                true,
            );
            draw_toggle_row(
                canvas,
                context,
                &measured.rail_music_autohide_row,
                "Auto-hide music",
                "Hide the music disc until a media session is playing.",
                settings.rail_music_autohide,
                Action::Command(PageCommand::ToggleRailMusicAutohide),
                RAIL_MUSIC_AUTOHIDE_FOCUS,
                true,
            );
            let hovered_edge = (0..2).find(|index| {
                let edge = if *index == 0 {
                    RailEdge::Left
                } else {
                    RailEdge::Right
                };
                context.hover == Some(Action::Command(PageCommand::SetRailEdge(edge)))
            });
            draw_segmented_row(
                canvas,
                context,
                &measured.rail_edge_row,
                "Rail side",
                &EDGE_LABELS,
                edge_index(settings.rail_edge),
                hovered_edge,
                RAIL_EDGE_FOCUS,
            );
            let hovered_style = RailVisualStyle::ALL.iter().position(|style| {
                context.hover == Some(Action::Command(PageCommand::SetRailVisualStyle(*style)))
            });
            draw_segmented_row(
                canvas,
                context,
                &measured.rail_style_row,
                "Usage style",
                &["Ring", "Bar", "Graph"],
                rail_style_index(settings.rail_visual_style),
                hovered_style,
                RAIL_STYLE_FOCUS,
            );
            let hovered_variant = RailVariant::ALL.iter().position(|variant| {
                context.hover == Some(Action::Command(PageCommand::SetRailVariant(*variant)))
            });
            draw_segmented_row(
                canvas,
                context,
                &measured.rail_variant_row,
                "Rail motion",
                &["Balloon", "Slide", "Fade", "Glow only"],
                rail_variant_index(settings.rail_variant),
                hovered_variant,
                RAIL_VARIANT_FOCUS,
            );
            draw_rail_theme_picker(
                canvas,
                context,
                &measured.rail_theme_row,
                &measured.rail_theme_chips,
                settings.rail_theme,
            );
            draw_toggle_row(
                canvas,
                context,
                &measured.rail_gradient_row,
                "Gradient rings",
                "Paint rail ring arcs and progress with the theme gradient.",
                settings.rail_gradient_rings,
                Action::Command(PageCommand::ToggleRailGradientRings),
                RAIL_GRADIENT_FOCUS,
                true,
            );
            draw_rail_items(canvas, context, &measured, &settings.rail_items);
            draw_rail_size_slider(
                canvas,
                context,
                &measured.rail_size_row,
                context.shell.slider_value(),
                RAIL_SIZE_FOCUS,
            );
            let rail_text_percent = context.shell.rail_text_scale_slider_value();
            draw_scale_slider(
                canvas,
                context,
                &measured.rail_text_scale_row,
                "Rail text scale",
                rail_text_percent,
                RAIL_TEXT_SCALE_MIN_PERCENT,
                RAIL_TEXT_SCALE_MAX_PERCENT,
                Action::Command(PageCommand::SetRailTextScale(previous_scale(
                    rail_text_percent,
                    &RAIL_TEXT_SCALE_STEPS,
                ))),
                Action::Command(PageCommand::SetRailTextScale(next_scale_step(
                    rail_text_percent,
                    &RAIL_TEXT_SCALE_STEPS,
                ))),
                RAIL_TEXT_SCALE_FOCUS,
            );
            draw_update_latency_row(
                canvas,
                context,
                &measured.update_latency_row,
                settings.update_latency_ms,
            );
            let accents_title = screen_rect(
                context.viewport,
                measured.rail_accents_title,
                context.scroll_offset,
            );
            canvas.text_small(
                &charts::fit_text(
                    "Ring and disc colors (click a row to cycle)",
                    width(accents_title),
                    TYPE_SMALL,
                ),
                accents_title,
                brush_ref(&canvas.brushes.muted),
            );
            for (index, slot) in RailAccentSlot::ALL.iter().copied().enumerate() {
                if let (Some(row), Some(focus)) = (
                    measured.rail_accent_rows.get(index),
                    RAIL_ACCENT_FOCUS.get(index).copied(),
                ) {
                    let accent = accent_for_slot(&settings, slot);
                    draw_rail_accent_row(canvas, context, row, slot, accent, focus);
                }
            }
            let timing_title = screen_rect(
                context.viewport,
                measured.rail_timing_title,
                context.scroll_offset,
            );
            canvas.text_small(
                &charts::fit_text("Rail and toast timing", width(timing_title), TYPE_SMALL),
                timing_title,
                brush_ref(&canvas.brushes.muted),
            );
            for (index, (field, label, step)) in timing_specs().into_iter().enumerate() {
                if let (Some(row), Some(minus_focus), Some(plus_focus)) = (
                    measured.rail_timing_rows.get(index),
                    RAIL_TIMING_MINUS_FOCUS.get(index).copied(),
                    RAIL_TIMING_PLUS_FOCUS.get(index).copied(),
                ) {
                    draw_adjust_row(
                        canvas,
                        context,
                        row,
                        label,
                        &format_timing_ms(timing_value(&settings, field)),
                        Action::Command(PageCommand::AdjustRailTiming {
                            field,
                            delta_ms: -step,
                        }),
                        Action::Command(PageCommand::AdjustRailTiming {
                            field,
                            delta_ms: step,
                        }),
                        minus_focus,
                        plus_focus,
                    );
                }
            }
            let music_visible = !settings.rail_music_autohide || context.shell.music_playing();
            draw_rail_preview(
                canvas,
                context,
                &measured,
                settings.rail_enabled,
                settings.rail_edge,
                context.shell.slider_value(),
                music_visible,
            );
            draw_update_latency_menu(
                canvas,
                context,
                &measured.update_latency_row,
                settings.update_latency_ms,
            );
        });
    }

    if selected == SettingsSection::Alerts {
        with_card_entrance(
            canvas,
            context,
            0,
            measured.alerts_card,
            |canvas, context| {
                let card = screen_rect(
                    context.viewport,
                    measured.alerts_card,
                    context.scroll_offset,
                );
                canvas.card(card);
                let title = screen_rect(
                    context.viewport,
                    measured.alerts_title,
                    context.scroll_offset,
                );
                draw_card_title(canvas, Icon::Bell, title, "Alerts & quiet hours");
                let subtitle = screen_rect(
                    context.viewport,
                    measured.alerts_subtitle,
                    context.scroll_offset,
                );
                canvas.text_caption(
                    "Only real live readings trigger alerts; settings save immediately.",
                    subtitle,
                    brush_ref(&canvas.brushes.muted),
                );
                draw_toggle_row(
                    canvas,
                    context,
                    &measured.alerts_enabled_row,
                    "Health alerts",
                    "Evaluate live readings against the thresholds below.",
                    health.enabled,
                    Action::Command(PageCommand::ToggleAlertsEnabled),
                    ALERTS_FOCUS,
                    true,
                );
                let threshold_specs: [(&str, f32, AlertField, FocusId, FocusId); 4] = [
                    (
                        "Memory used alert at",
                        health.memory_used_threshold_percent,
                        AlertField::MemoryUsed,
                        MEMORY_MINUS_FOCUS,
                        MEMORY_PLUS_FOCUS,
                    ),
                    (
                        "Disk free alert below",
                        health.disk_free_threshold_percent,
                        AlertField::DiskFree,
                        DISK_MINUS_FOCUS,
                        DISK_PLUS_FOCUS,
                    ),
                    (
                        "Battery low alert at",
                        health.battery_low_threshold_percent,
                        AlertField::BatteryLow,
                        BATTERY_LOW_MINUS_FOCUS,
                        BATTERY_LOW_PLUS_FOCUS,
                    ),
                    (
                        "Battery health alert below",
                        health.battery_health_threshold_percent,
                        AlertField::BatteryHealth,
                        BATTERY_HEALTH_MINUS_FOCUS,
                        BATTERY_HEALTH_PLUS_FOCUS,
                    ),
                ];
                for (row, (label, value, field, minus_focus, plus_focus)) in measured
                    .threshold_rows
                    .iter()
                    .zip(threshold_specs.into_iter())
                {
                    draw_adjust_row(
                        canvas,
                        context,
                        row,
                        label,
                        &format!("{value:.0}%"),
                        Action::Command(PageCommand::AdjustAlertThreshold {
                            field,
                            delta_percent: -5,
                        }),
                        Action::Command(PageCommand::AdjustAlertThreshold {
                            field,
                            delta_percent: 5,
                        }),
                        minus_focus,
                        plus_focus,
                    );
                }
                let hysteresis_title = screen_rect(
                    context.viewport,
                    measured.hysteresis_title,
                    context.scroll_offset,
                );
                canvas.text_small(
                    &charts::fit_text(
                        "Alert clearance margins (hysteresis)",
                        width(hysteresis_title),
                        TYPE_SMALL,
                    ),
                    hysteresis_title,
                    brush_ref(&canvas.brushes.muted),
                );
                let hysteresis_specs: [(&str, f32, AlertField); 4] = [
                    (
                        "Memory clearance",
                        health.memory_used_hysteresis,
                        AlertField::MemoryUsed,
                    ),
                    (
                        "Disk clearance",
                        health.disk_free_hysteresis,
                        AlertField::DiskFree,
                    ),
                    (
                        "Battery low clearance",
                        health.battery_low_hysteresis,
                        AlertField::BatteryLow,
                    ),
                    (
                        "Battery health clearance",
                        health.battery_health_hysteresis,
                        AlertField::BatteryHealth,
                    ),
                ];
                for (index, (row, (label, value, field))) in measured
                    .hysteresis_rows
                    .iter()
                    .zip(hysteresis_specs.into_iter())
                    .enumerate()
                {
                    if let (Some(minus_focus), Some(plus_focus)) = (
                        HYSTERESIS_MINUS_FOCUS.get(index).copied(),
                        HYSTERESIS_PLUS_FOCUS.get(index).copied(),
                    ) {
                        draw_adjust_row(
                            canvas,
                            context,
                            row,
                            label,
                            &format!("{value:.0}%"),
                            Action::Command(PageCommand::AdjustAlertHysteresis {
                                field,
                                delta_percent: -1,
                            }),
                            Action::Command(PageCommand::AdjustAlertHysteresis {
                                field,
                                delta_percent: 1,
                            }),
                            minus_focus,
                            plus_focus,
                        );
                    }
                }
                draw_adjust_row(
                    canvas,
                    context,
                    &measured.cooldown_row,
                    "Alert cooldown",
                    &format!("{} min", health.cooldown_minutes),
                    Action::Command(PageCommand::AdjustAlertCooldown(-5)),
                    Action::Command(PageCommand::AdjustAlertCooldown(5)),
                    COOLDOWN_MINUS_FOCUS,
                    COOLDOWN_PLUS_FOCUS,
                );
                draw_toggle_row(
                    canvas,
                    context,
                    &measured.tray_notify_row,
                    "Tray notifications",
                    "Show a tray balloon when a live alert fires.",
                    health.tray_notifications,
                    Action::Command(PageCommand::ToggleTrayNotifications),
                    TRAY_NOTIFY_FOCUS,
                    true,
                );
                draw_toggle_row(
                    canvas,
                    context,
                    &measured.quiet_mode_row,
                    "Quiet mode",
                    "Suppress tray notifications while quiet.",
                    health.quiet_mode_manual,
                    Action::Command(PageCommand::ToggleQuietMode),
                    QUIET_MODE_FOCUS,
                    true,
                );
                let hovered_quiet = (0..QUIET_WINDOW_PRESET_LABELS.len()).find(|index| {
                    context.hover
                        == Some(Action::Command(PageCommand::SetQuietWindowPreset(
                            *index as u8,
                        )))
                });
                draw_segmented_row(
                    canvas,
                    context,
                    &measured.quiet_hours_row,
                    "Quiet hours",
                    &QUIET_WINDOW_PRESET_LABELS,
                    quiet_window_index(health.quiet_window),
                    hovered_quiet,
                    QUIET_WINDOW_FOCUS,
                );
                let (quiet_start, quiet_end) = quiet_window_values(health);
                draw_adjust_row(
                    canvas,
                    context,
                    &measured.quiet_start_row,
                    "Quiet starts",
                    &format_quiet_minute(quiet_start),
                    Action::Command(PageCommand::AdjustQuietWindow {
                        start: true,
                        delta_minutes: -30,
                    }),
                    Action::Command(PageCommand::AdjustQuietWindow {
                        start: true,
                        delta_minutes: 30,
                    }),
                    QUIET_START_MINUS_FOCUS,
                    QUIET_START_PLUS_FOCUS,
                );
                draw_adjust_row(
                    canvas,
                    context,
                    &measured.quiet_end_row,
                    "Quiet ends",
                    &format_quiet_minute(quiet_end),
                    Action::Command(PageCommand::AdjustQuietWindow {
                        start: false,
                        delta_minutes: -30,
                    }),
                    Action::Command(PageCommand::AdjustQuietWindow {
                        start: false,
                        delta_minutes: 30,
                    }),
                    QUIET_END_MINUS_FOCUS,
                    QUIET_END_PLUS_FOCUS,
                );
            },
        );
    }

    if selected == SettingsSection::Schedule {
        with_card_entrance(
            canvas,
            context,
            0,
            measured.schedule_card,
            |canvas, context| {
                draw_schedule_card(canvas, context, &measured);
            },
        );
    }

    if selected == SettingsSection::Data {
        with_card_entrance(canvas, context, 0, measured.data_card, |canvas, context| {
            let card = screen_rect(context.viewport, measured.data_card, context.scroll_offset);
            canvas.card(card);
            let title = screen_rect(context.viewport, measured.data_title, context.scroll_offset);
            draw_card_title(canvas, Icon::Shield, title, "Data & maintenance");
            let subtitle = screen_rect(
                context.viewport,
                measured.data_subtitle,
                context.scroll_offset,
            );
            canvas.text_caption(
                "Protect processes from scheduled cleanup and manage local data.",
                subtitle,
                brush_ref(&canvas.brushes.muted),
            );
            let hovered_retention = RetentionMode::ALL.iter().position(|mode| {
                context.hover == Some(Action::Command(PageCommand::SetRetentionMode(*mode)))
            });
            let selected_retention = RetentionMode::ALL
                .iter()
                .position(|mode| *mode == settings.retention_mode)
                .unwrap_or(0);
            draw_segmented_row(
                canvas,
                context,
                &measured.retention_row,
                "Keep reading history",
                &RETENTION_LABELS,
                selected_retention,
                hovered_retention,
                RETENTION_FOCUS,
            );
            for (index, row) in measured.protected_rows.iter().enumerate() {
                let candidate = PROTECTED_PROCESS_CANDIDATES[index];
                let protected = settings
                    .protected_process_names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(candidate));
                let focus = PROTECTED_FOCUS[index];
                draw_toggle_row(
                    canvas,
                    context,
                    row,
                    PROTECTED_LABELS[index],
                    "Never trimmed by scheduled runs.",
                    protected,
                    Action::Command(PageCommand::ToggleProtectedProcess(index)),
                    focus,
                    true,
                );
            }
            let name_label_bounds = screen_rect(
                context.viewport,
                measured.protected_name_label,
                context.scroll_offset,
            );
            if width(name_label_bounds) > 0.0 {
                let _ = canvas.text(
                    &charts::fit_text(
                        "Protect a process by name",
                        width(name_label_bounds),
                        TYPE_SMALL,
                    ),
                    name_label_bounds,
                    TYPE_SMALL,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Leading,
                    true,
                    brush_ref(&canvas.brushes.ink),
                );
            }
            let hint_bounds = screen_rect(
                context.viewport,
                measured.protected_name_hint,
                context.scroll_offset,
            );
            if width(hint_bounds) > 0.0 {
                canvas.text_caption(
                    &charts::fit_text(
                        "Type an executable name such as notepad.exe.",
                        width(hint_bounds),
                        TYPE_CAPTION,
                    ),
                    hint_bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
            let field_bounds = screen_rect(
                context.viewport,
                measured.protected_name_field,
                context.scroll_offset,
            );
            if width(field_bounds) > 0.0 && height(field_bounds) > 0.0 {
                let editing = context.shell.protected_name_editing();
                let draft = context.shell.protected_name_draft();
                canvas.field_surface(field_bounds, editing, false, RADIUS_CONTROL, 1.0);
                if editing || Some(PROTECTED_NAME_FOCUS) == context.focused {
                    canvas.focus_ring(field_bounds, RADIUS_CONTROL);
                }
                let text_bounds = rect(
                    field_bounds.left + SPACE_2,
                    field_bounds.top,
                    (field_bounds.right - SPACE_2).max(field_bounds.left + SPACE_2),
                    field_bounds.bottom,
                );
                let (text, brush) = if draft.is_empty() && !editing {
                    (
                        charts::fit_text("e.g. notepad.exe", width(text_bounds), TYPE_SMALL),
                        brush_ref(&canvas.brushes.muted),
                    )
                } else {
                    (
                        charts::fit_text(&draft, width(text_bounds), TYPE_SMALL),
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
            draw_command_button_icon(
                canvas,
                context,
                measured.protected_name_add,
                Icon::Shield,
                "Protect",
                ButtonKind::Secondary,
                Action::Command(PageCommand::CommitProtectedName),
                Some(PROTECTED_NAME_ADD_FOCUS),
                true,
            );
            let custom_names = context.shell.custom_protected_process_names();
            if let Some(empty_bounds) = measured.custom_protected_empty {
                let bounds = screen_rect(context.viewport, empty_bounds, context.scroll_offset);
                if width(bounds) > 0.0 {
                    canvas.text_caption(
                        &charts::fit_text(
                            "No custom protected processes.",
                            width(bounds),
                            TYPE_CAPTION,
                        ),
                        bounds,
                        brush_ref(&canvas.brushes.muted),
                    );
                }
            }
            for (index, row) in measured.custom_protected_rows.iter().enumerate() {
                let Some(name) = custom_names.get(index) else {
                    break;
                };
                let row_bounds = screen_rect(context.viewport, row.row, context.scroll_offset);
                canvas.nested_row(row_bounds, false, false);
                let label_bounds = screen_rect(context.viewport, row.label, context.scroll_offset);
                if width(label_bounds) > 0.0 {
                    let _ = canvas.text(
                        &charts::fit_text(name, width(label_bounds), TYPE_SMALL),
                        label_bounds,
                        TYPE_SMALL,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        TextAlign::Leading,
                        true,
                        brush_ref(&canvas.brushes.ink),
                    );
                }
                draw_command_button_icon(
                    canvas,
                    context,
                    row.remove,
                    Icon::Trash,
                    "Remove",
                    ButtonKind::Ghost,
                    Action::Command(PageCommand::RemoveProtectedProcess(index)),
                    CUSTOM_PROTECTED_FOCUS.get(index).copied(),
                    true,
                );
            }
            let clear_history_enabled = !context.history.is_empty();
            draw_command_button_icon(
                canvas,
                context,
                measured.data_buttons[0],
                Icon::Trash,
                "Clear metric history",
                ButtonKind::Danger,
                Action::Command(PageCommand::ClearHistory),
                Some(CLEAR_HISTORY_FOCUS),
                clear_history_enabled,
            );
            let import_ready = import_enabled(context);
            draw_command_button_icon(
                canvas,
                context,
                measured.data_buttons[1],
                Icon::Upload,
                "Import previous cleanup choices",
                ButtonKind::Secondary,
                Action::Command(PageCommand::ImportLegacy),
                Some(IMPORT_FOCUS),
                import_ready,
            );
            draw_command_button_icon(
                canvas,
                context,
                measured.data_buttons[2],
                Icon::Copy,
                "Copy diagnostic details",
                ButtonKind::Secondary,
                Action::Command(PageCommand::CopyDiagnostics),
                Some(COPY_FOCUS),
                true,
            );
            let clear_usage_enabled = !context.shell.usage_archive().is_empty();
            draw_command_button_icon(
                canvas,
                context,
                measured.data_buttons[3],
                Icon::Trash,
                "Clear usage history",
                ButtonKind::Danger,
                Action::Command(PageCommand::ClearUsage),
                Some(CLEAR_USAGE_FOCUS),
                clear_usage_enabled,
            );
            draw_command_button_icon(
                canvas,
                context,
                measured.replay_buttons[0],
                Icon::Info,
                "Show welcome again",
                ButtonKind::Secondary,
                Action::Command(PageCommand::ReplayOnboarding),
                Some(REPLAY_WELCOME_FOCUS),
                true,
            );
            draw_command_button_icon(
                canvas,
                context,
                measured.replay_buttons[1],
                Icon::Bell,
                "Show what's new",
                ButtonKind::Secondary,
                Action::Command(PageCommand::ReplayWhatsNew),
                Some(REPLAY_WHATS_NEW_FOCUS),
                true,
            );
            let history_bounds = screen_rect(
                context.viewport,
                measured.history_note,
                context.scroll_offset,
            );
            let metric_count = context.history.metric_names().len();
            let kept = settings.retention_mode.label();
            let oldest_date = context.history.tracking_started_at().map(|started| {
                let millis = (started.max(0) as u64).saturating_mul(1_000);
                crate::clock::local_timestamp_ms(millis)
                    .chars()
                    .take(10)
                    .collect::<String>()
            });
            let bytes = context.history.storage_bytes();
            let stored = crate::history_store::format_storage_size(bytes);
            let pressure = if bytes >= crate::history_store::HISTORY_STORAGE_WARNING_BYTES {
                " Above warning size."
            } else {
                ""
            };
            let history_text = if metric_count == 0 {
                format!("Metric history is empty. Keep reading history: {kept}.")
            } else if context.history.is_persistent() {
                match oldest_date {
                Some(date) => format!(
                    "Metric history: {metric_count} metrics since {date}, {stored}. Kept: {kept}.{pressure}"
                ),
                None => format!(
                    "Metric history: {metric_count} metrics stored locally, {stored}. Kept: {kept}.{pressure}"
                ),
            }
            } else {
                format!(
                "Metric history: {metric_count} metrics in memory only ({stored}, not saved to disk)."
            )
            };
            canvas.text_caption(
                &charts::fit_text(&history_text, width(history_bounds), TYPE_CAPTION),
                history_bounds,
                brush_ref(&canvas.brushes.muted),
            );
            let import_bounds = screen_rect(
                context.viewport,
                measured.import_note,
                context.scroll_offset,
            );
            let (import_text, import_warning) =
                if let Some(reason) = context.shell.import_refusal.as_deref() {
                    (format!("Import unavailable: {reason}"), true)
                } else if context.shell.import_preview.is_some() {
                    ("Legacy selection is ready to import.".to_string(), false)
                } else {
                    ("No legacy selection was found.".to_string(), false)
                };
            canvas.text_caption(
                &charts::fit_text(&import_text, width(import_bounds), TYPE_CAPTION),
                import_bounds,
                brush_ref(if import_warning {
                    &canvas.brushes.amber
                } else {
                    &canvas.brushes.muted
                }),
            );
        });

        with_card_entrance(
            canvas,
            context,
            1,
            measured.recorder_card,
            |canvas, context| {
                draw_recorder_card(canvas, context, &measured);
            },
        );
    }

    unsafe {
        canvas.target.PopAxisAlignedClip();
    }
    draw_section_picker_menu(canvas, &pinned, &measured);

    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

fn draw_recorder_card(canvas: &Canvas<'_>, context: &PageContext<'_>, measured: &SettingsLayout) {
    let card = screen_rect(
        context.viewport,
        measured.recorder_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.recorder_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title, "Boot recorder");
    let subtitle = screen_rect(
        context.viewport,
        measured.recorder_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        &charts::fit_text(
            "Records machine totals from boot, before sign-in, only when you turn it on.",
            width(subtitle),
            TYPE_CAPTION,
        ),
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    let recorder = context.shell.recorder_view();
    let enabled = context.shell.current_settings().boot_recorder_enabled;
    let detail = if enabled {
        "On, with administrator approval. Personal app usage stays per-account."
    } else {
        "Off. Nothing is registered or recorded."
    };
    draw_toggle_row(
        canvas,
        context,
        &measured.recorder_toggle,
        "Turn on boot recorder",
        detail,
        enabled,
        Action::Command(PageCommand::ToggleBootRecorder),
        RECORDER_TOGGLE_FOCUS,
        true,
    );
    let status = screen_rect(
        context.viewport,
        measured.recorder_status,
        context.scroll_offset,
    );
    let status_text = format!(
        "Service: {}.{}",
        recorder.service.label(),
        if recorder.summary.exists {
            " Machine log saved under ProgramData."
        } else {
            ""
        }
    );
    canvas.text_caption(
        &charts::fit_text(&status_text, width(status), TYPE_CAPTION),
        status,
        brush_ref(&canvas.brushes.muted),
    );
    let summary_bounds = screen_rect(
        context.viewport,
        measured.recorder_summary,
        context.scroll_offset,
    );
    let summary = recorder.summary;
    let summary_text = if !summary.exists || summary.sample_count == 0 {
        "Machine log: no samples yet.".to_string()
    } else {
        let stored = crate::history_store::format_storage_size(summary.size_bytes);
        let newest = summary
            .newest_at_unix
            .map(|unix| {
                crate::clock::local_timestamp_ms(unix.saturating_mul(1_000))
                    .chars()
                    .take(16)
                    .collect::<String>()
            })
            .unwrap_or_else(|| "unknown".to_string());
        let damaged = if summary.corrupt_lines > 0 {
            format!(" {} damaged lines skipped.", summary.corrupt_lines)
        } else {
            String::new()
        };
        format!(
            "Machine log: {} samples across {} boots, {stored}, newest {newest}.{damaged}",
            summary.sample_count, summary.boot_count
        )
    };
    canvas.text_caption(
        &charts::fit_text(&summary_text, width(summary_bounds), TYPE_CAPTION),
        summary_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    let message_bounds = screen_rect(
        context.viewport,
        measured.recorder_message,
        context.scroll_offset,
    );
    if let Some(message) = recorder.message.as_deref() {
        canvas.text_caption(
            &charts::fit_text(message, width(message_bounds), TYPE_CAPTION),
            message_bounds,
            brush_ref(&canvas.brushes.ink),
        );
    }
    let button_enabled = recorder_button_enabled(&recorder);
    let buttons = [
        (
            Icon::Play,
            "Start service",
            ButtonKind::Secondary,
            PageCommand::StartRecorderService,
        ),
        (
            Icon::Stop,
            "Stop service",
            ButtonKind::Secondary,
            PageCommand::StopRecorderService,
        ),
        (
            Icon::Cross,
            "Remove registration",
            ButtonKind::Secondary,
            PageCommand::RemoveRecorderRegistration,
        ),
        (
            Icon::Trash,
            "Delete recorder data",
            ButtonKind::Danger,
            PageCommand::DeleteRecorderData,
        ),
    ];
    for (index, (icon, label, kind, command)) in buttons.into_iter().enumerate() {
        draw_command_button_icon(
            canvas,
            context,
            measured.recorder_buttons[index],
            icon,
            label,
            kind,
            Action::Command(command),
            Some(RECORDER_BUTTON_FOCUS[index]),
            button_enabled[index],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_layout_stacks_cards_and_keeps_rows_inside() {
        let layout = layout_for(720.0);
        assert!(layout.header.bottom <= layout.alert_card.top);
        assert!(layout.alert_card.bottom <= layout.section_picker_caption.top);
        assert!(layout.section_picker_caption.bottom <= layout.section_picker.top);
        assert!(layout.section_picker.bottom <= layout.appearance_card.top);
        assert!(layout.appearance_card.bottom <= layout.chart_card.top);
        assert!(layout.chart_card.bottom <= layout.rail_card.top);
        assert!(layout.rail_card.bottom <= layout.alerts_card.top);
        assert!(layout.alerts_card.bottom <= layout.schedule_card.top);
        assert!(layout.schedule_card.bottom <= layout.data_card.top);
        assert!(layout.data_card.bottom <= layout.recorder_card.top);
        assert!(layout.recorder_card.bottom <= layout.content_height);
        assert!(layout.recorder_title.bottom <= layout.recorder_toggle.row.top);
        assert!(layout.recorder_toggle.row.bottom <= layout.recorder_status.top);
        assert!(layout.recorder_summary.bottom <= layout.recorder_message.top);
        for button in &layout.recorder_buttons {
            assert!(button.right <= layout.recorder_card.right + 1e-3);
            assert!(button.bottom <= layout.recorder_card.bottom + 1e-3);
        }
        assert_eq!(layout.threshold_rows.len(), 4);
        assert_eq!(layout.rail_accent_rows.len(), 8);
        assert_eq!(layout.rail_timing_rows.len(), 4);
        assert_eq!(layout.hysteresis_rows.len(), 4);
        assert!(layout.rail_timing_rows[3].row.bottom <= layout.rail_preview_heading.top);
        assert!(layout.cooldown_row.row.bottom <= layout.hysteresis_title.top);
        assert!(layout.hysteresis_rows[3].row.bottom <= layout.tray_notify_row.row.top);
        assert!(layout.quiet_end_row.row.bottom <= layout.alerts_card.bottom);
        assert_eq!(layout.protected_rows.len(), 3);
        assert_eq!(layout.data_buttons.len(), 4);
        for row in &layout.protected_rows {
            assert!(row.row.bottom <= layout.data_card.bottom);
            assert!(row.toggle.right <= row.row.right + 1e-3);
        }
        assert!(layout.alert_ack.right <= 720.0 + 1e-3);
        assert!(layout.rail_preview.bottom <= layout.rail_card.bottom);
        assert!(layout.rail_preview_note.bottom <= layout.rail_card.bottom);
        assert!(layout.schedule_link.top >= layout.schedule_subtitle.bottom);
        assert!(layout.schedule_link.bottom <= layout.schedule_card.bottom);
        assert!(layout.schedule_link.right <= layout.schedule_card.right + 1e-3);
    }

    #[test]
    fn settings_schedule_card_only_links_to_the_schedule_page() {
        let layout = layout_for(720.0);
        assert!(layout.schedule_card.bottom <= layout.data_card.top);
        assert!(layout.schedule_link.top > layout.schedule_title.top);
        assert!(layout.schedule_link.bottom <= layout.schedule_card.bottom);
        assert!(layout.content_height > layout.schedule_card.bottom);
    }

    #[test]
    fn settings_layout_stacks_ack_and_buttons_when_narrow() {
        let layout = layout_for(300.0);
        assert!(layout.alert_ack.top > layout.alert_detail.bottom);
        assert!(layout.data_buttons[0].bottom < layout.data_buttons[1].top);
        assert!(layout.data_buttons[1].bottom < layout.data_buttons[2].top);
        assert!(layout.data_buttons[2].bottom < layout.data_buttons[3].top);
        for row in &layout.threshold_rows {
            assert!(row.minus.left >= 0.0);
            assert!(row.plus.right <= 300.0 + 1e-3);
        }
        assert!(layout.import_note.bottom <= layout.data_card.bottom);
        for bounds in [
            layout.rail_preview_heading,
            layout.rail_preview,
            layout.rail_preview_note,
        ] {
            assert!(bounds.left >= 0.0);
            assert!(bounds.right <= 300.0 + 1e-3);
            assert!(bounds.bottom <= layout.rail_card.bottom);
        }
        assert!(layout.schedule_card.bottom <= layout.data_card.top);
        assert!(layout.schedule_link.left >= 0.0);
        assert!(layout.schedule_link.right <= 300.0 + 1e-3);
        assert!(layout.schedule_link.bottom <= layout.schedule_card.bottom);
    }

    #[test]
    fn rail_preview_fits_card_width_and_stays_compact() {
        for page_width in [760.0_f32, 480.0, 300.0, 200.0] {
            let layout = layout_for(page_width);
            let preview = layout.rail_preview;
            assert!(preview.left >= 0.0);
            assert!(preview.right <= page_width + 1e-3);
            assert!(height(preview) >= 220.0);
            assert!(height(preview) <= 280.0);
            assert!(layout.rail_preview_heading.bottom <= preview.top);
            assert!(preview.bottom <= layout.rail_preview_note.top);
            assert!(layout.rail_preview_note.bottom <= layout.rail_card.bottom);
            assert!(layout.rail_card.bottom <= layout.alerts_card.top);
            assert!(layout.content_height > layout.data_card.bottom);
        }
    }

    #[test]
    fn rail_preview_geometry_matches_approved_proportions_and_saved_edge() {
        let frame = rect(16.0, 100.0, 776.0, 400.0);
        for size in RAIL_SIZE_STEPS {
            let left = rail_preview_geometry_at(frame, size, RailEdge::Left, 50, true);
            let right = rail_preview_geometry_at(frame, size, RailEdge::Right, 50, true);
            assert_eq!(left.slab.left, 0.0);
            assert!((right.slab.right() * right.scale - width(frame)).abs() < 0.001);
            assert_eq!(left.slab.top, right.slab.top);
            assert!((left.slab.width * left.scale - size as f32 / 2.0).abs() < 0.001);
            assert!(left.grip_rect().top > 0.0);
            assert!(left.music_disc.top > left.settings_disc.bottom());
            assert!(left.music_disc.bottom() * left.scale <= height(frame));
        }
    }

    #[test]
    fn rail_preview_auto_hide_keeps_settings_in_place() {
        let frame = rect(16.0, 100.0, 776.0, 400.0);
        let hidden = rail_preview_geometry_at(frame, 51, RailEdge::Right, 50, false);
        assert_eq!(hidden.music_disc, hidden.settings_disc);
        let full = rail_preview_geometry_at(frame, 51, RailEdge::Right, 50, true);
        assert_eq!(hidden.settings_disc, full.settings_disc);
        assert_eq!(hidden.slab, full.slab);
    }

    #[test]
    fn rail_preview_texts_are_labelled_preview() {
        let left = rail_preview_heading_text(RailEdge::Left, 51);
        assert!(left.contains("Rail preview"));
        assert!(left.contains("left edge"));
        assert!(left.contains("51 DIP"));
        let right = rail_preview_heading_text(RailEdge::Right, 68);
        assert!(right.contains("Rail preview"));
        assert!(right.contains("right edge"));
        assert!(right.contains("68 DIP"));
        let enabled = rail_preview_note_text(true, false);
        assert!(enabled.contains("Preview"));
        assert!(enabled.contains("immediately"));
        let disabled = rail_preview_note_text(false, false);
        assert!(disabled.contains("Preview"));
        assert!(disabled.contains("immediately"));
        assert!(disabled.to_ascii_lowercase().contains("off"));
        let suppressed = rail_preview_note_text(true, true);
        assert!(suppressed.contains("Preview"));
        assert!(suppressed.to_ascii_lowercase().contains("suppressed"));
        assert!(suppressed.contains("fullscreen"));
        assert!(suppressed.contains("quiet"));
        for text in [left, right, enabled, disabled, suppressed] {
            assert!(!text.contains("Live"));
        }
    }

    #[test]
    fn rail_preview_drag_round_trips_at_every_size() {
        let frame = rect(0.0, 0.0, 360.0, 140.0);
        for edge in [RailEdge::Left, RailEdge::Right] {
            for size in RAIL_SIZE_STEPS {
                for percent in [0, 50, 100] {
                    let layout = rail_preview_geometry_at(frame, size, edge, percent, true);
                    let y = frame.top + layout.slab.centre_y() * layout.scale;
                    assert_eq!(rail_preview_percent_for_y(frame, size, y, true), percent);
                }
            }
        }
    }

    #[test]
    fn rail_theme_picker_wraps_cleanly_at_wide_and_narrow_widths() {
        for page_width in [760.0_f32, 720.0, 480.0, 300.0, 200.0] {
            let layout = layout_for(page_width);
            let inner_left = SPACE_4.min(page_width);
            let inner_right = (page_width - SPACE_4).max(inner_left);
            let chips = &layout.rail_theme_chips;
            assert_eq!(chips.len(), RailTheme::ALL.len());
            assert!(layout.rail_theme_row.control.top <= chips[0].top + 1e-3);
            assert!(layout.rail_theme_row.control.bottom >= chips[chips.len() - 1].bottom - 1e-3);
            assert!(
                layout.rail_theme_row.control.bottom <= layout.rail_gradient_row.row.top + 1e-3
            );
            for (index, chip) in chips.iter().enumerate() {
                assert!(chip.left >= inner_left - 1e-3);
                assert!(chip.right <= inner_right + 1e-3);
                // Every preset chip leaves room for the label after its swatch dots.
                assert!(width(*chip) >= 120.0, "width {page_width} chip {index}");
                assert!(height(*chip) >= 38.0);
                for other in chips.iter().skip(index + 1) {
                    let overlap_x =
                        chip.left < other.right - 1e-3 && other.left < chip.right - 1e-3;
                    let overlap_y =
                        chip.top < other.bottom - 1e-3 && other.top < chip.bottom - 1e-3;
                    assert!(!(overlap_x && overlap_y), "width {page_width} chip {index}");
                }
            }
            assert!(layout.rail_theme_row.label.bottom <= chips[0].top);
        }
    }

    #[test]
    fn icon_pack_row_previews_and_caption_fit_at_min_and_review_widths() {
        for page_width in [680.0_f32, 760.0, 480.0, 474.0, 460.0, 300.0] {
            let layout = layout_for(page_width);
            let inner_left = SPACE_4.min(page_width);
            let inner_right = (page_width - SPACE_4).max(inner_left);
            let control = layout.icon_pack_row.control;
            let caption = layout.icon_pack_caption;
            assert!(layout.icon_pack_row.label.bottom <= control.top);
            assert!(control.left >= inner_left - 1e-3);
            assert!(control.right <= inner_right + 1e-3);
            assert!(caption.top >= control.bottom + 1.0);
            assert!(caption.bottom <= layout.dark_style_row.label.top - 1.0);
            assert!(caption.bottom <= layout.appearance_card.bottom);
            assert!(layout.appearance_card.bottom <= layout.rail_card.top);
            assert!(caption.left >= inner_left - 1e-3);
            assert!(caption.right <= inner_right + 1e-3);
            for index in 0..IconPack::ALL.len() {
                let slot = segment_rect(control, index, IconPack::ALL.len()).unwrap();
                assert!(
                    width(slot) >= 72.0,
                    "width {page_width} icon pack slot {index} is too narrow for preview + label"
                );
                assert!(height(slot) >= 24.0);
            }
        }
        assert_eq!(ICON_PACK_PREVIEWS.len(), IconPack::ALL.len());
        for (index, pack) in IconPack::ALL.iter().copied().enumerate() {
            assert_eq!(ICON_PACK_PREVIEWS[index].1, pack);
        }
        assert!(ICON_PACK_CAPTION.contains("Lucide"));
        assert!(ICON_PACK_CAPTION.contains("Tabler"));
        assert!(ICON_PACK_CAPTION.contains("Classic"));
        assert!(ICON_PACK_CAPTION.contains("original"));
        assert!(ICON_PACK_CAPTION.contains("hand-drawn"));
    }

    #[test]
    fn theme_order_and_edge_order_are_stable() {
        assert_eq!(theme_index(AppTheme::Light), 0);
        assert_eq!(theme_index(AppTheme::Dark), 1);
        assert_eq!(theme_index(AppTheme::Amoled), 2);
        assert_eq!(theme_index(AppTheme::System), 3);
        assert_eq!(THEME_LABELS[2], "AMOLED");
        assert_eq!(ICON_PACK_LABELS, ["Lucide", "Tabler", "Classic"]);
        for (index, pack) in IconPack::ALL.iter().copied().enumerate() {
            assert_eq!(icon_pack_index(pack), index);
        }
        assert_eq!(edge_index(RailEdge::Left), 0);
        assert_eq!(edge_index(RailEdge::Right), 1);
    }

    #[test]
    fn rail_size_steps_wrap_at_both_ends() {
        assert_eq!(previous_rail_size(34), 68);
        assert_eq!(previous_rail_size(51), 46);
        assert_eq!(next_rail_size(51), 57);
        assert_eq!(next_rail_size(68), 34);
    }

    #[test]
    fn quiet_window_preset_index_maps_off_and_windows() {
        assert_eq!(quiet_window_index(None), 0);
        assert_eq!(
            quiet_window_index(Some(norlith_core::alerts::QuietWindow {
                start_minute: 22 * 60,
                end_minute: 7 * 60,
            })),
            1
        );
        assert_eq!(
            quiet_window_index(Some(norlith_core::alerts::QuietWindow {
                start_minute: 21 * 60 + 30,
                end_minute: 6 * 60 + 30,
            })),
            4
        );
    }

    #[test]
    fn scale_slider_steps_wrap_at_both_ends() {
        assert_eq!(previous_scale(80, &APP_UI_SCALE_STEPS), 150);
        assert_eq!(previous_scale(100, &APP_UI_SCALE_STEPS), 95);
        assert_eq!(next_scale_step(100, &APP_UI_SCALE_STEPS), 105);
        assert_eq!(next_scale_step(150, &APP_UI_SCALE_STEPS), 80);
        assert_eq!(previous_scale(80, &APP_TEXT_SCALE_STEPS), 125);
        assert_eq!(next_scale_step(125, &APP_TEXT_SCALE_STEPS), 80);
        assert_eq!(previous_scale(80, &RAIL_TEXT_SCALE_STEPS), 140);
        assert_eq!(next_scale_step(140, &RAIL_TEXT_SCALE_STEPS), 80);
    }

    #[test]
    fn scale_rows_fit_cards_at_min_and_review_widths() {
        for page_width in [680.0_f32, 760.0] {
            let layout = layout_for(page_width);
            let inner_left = SPACE_4.min(page_width);
            let inner_right = (page_width - SPACE_4).max(inner_left);
            let appearance_rows = [
                ("app ui", &layout.app_ui_scale_row),
                ("app text", &layout.app_text_scale_row),
            ];
            let mut previous_bottom = layout.tray_row.row.top;
            for (name, row) in appearance_rows {
                assert!(
                    row.row.top >= previous_bottom - 1e-3,
                    "{name} overlaps the row above at {page_width}"
                );
                assert!(
                    row.row.bottom <= layout.appearance_card.bottom + 1e-3,
                    "{name} leaves the appearance card at {page_width}"
                );
                assert!(row.minus.left >= inner_left - 1e-3);
                assert!(row.plus.right <= inner_right + 1e-3);
                assert!(row.minus.right <= row.slider.left + 1e-3);
                assert!(row.slider.right <= row.plus.left + 1e-3);
                assert!(
                    width(row.slider) >= 120.0,
                    "{name} slider is too narrow at {page_width}"
                );
                assert!(row.minus.bottom <= row.row.bottom + 1e-3);
                assert!(row.plus.bottom <= row.row.bottom + 1e-3);
                previous_bottom = row.row.bottom;
            }
            let rail_text = &layout.rail_text_scale_row;
            assert!(
                rail_text.row.top >= layout.rail_size_row.row.bottom - 1e-3,
                "rail text scale overlaps rail size at {page_width}"
            );
            assert!(rail_text.row.bottom <= layout.rail_card.bottom + 1e-3);
            assert!(rail_text.minus.left >= inner_left - 1e-3);
            assert!(rail_text.plus.right <= inner_right + 1e-3);
            assert!(rail_text.minus.right <= rail_text.slider.left + 1e-3);
            assert!(rail_text.slider.right <= rail_text.plus.left + 1e-3);
            assert!(width(rail_text.slider) >= 120.0);
            assert!(layout.appearance_card.bottom <= layout.rail_card.top);
            assert!(layout.rail_card.bottom <= layout.alerts_card.top);
        }
    }

    #[test]
    fn scale_rows_are_in_settings_focus_order_with_labels() {
        let entries = crate::ui::pages::focus_entries(crate::state::Page::Settings);
        let position = |id: &str| {
            entries
                .iter()
                .position(|entry| entry.focus.as_str() == id)
                .unwrap_or_else(|| panic!("missing focus entry {id}"))
        };
        let tray = position("settings-close-to-tray");
        let app_ui = position("settings-app-ui-scale");
        let app_text = position("settings-app-text-scale");
        let rail = position("settings-rail");
        let rail_size = position("settings-rail-size");
        let rail_text = position("settings-rail-text-scale");
        assert!(tray < app_ui && app_ui < app_text && app_text < rail);
        assert!(rail_size < rail_text);

        assert_eq!(entries[app_ui].label, "App UI scale");
        assert_eq!(entries[app_text].label, "App text scale");
        assert_eq!(entries[rail_text].label, "Rail text scale");
        assert!(matches!(
            entries[app_ui].control,
            crate::ui::pages::PageControl::Command(crate::state::PageCommand::CycleAppUiScale)
        ));
        assert!(matches!(
            entries[app_text].control,
            crate::ui::pages::PageControl::Command(crate::state::PageCommand::CycleAppTextScale)
        ));
        assert!(matches!(
            entries[rail_text].control,
            crate::ui::pages::PageControl::Command(crate::state::PageCommand::CycleRailTextScale)
        ));

        let fill_left = position("settings-chart-fill-from-left");
        let fill_right = position("settings-chart-fill-from-right");
        let height_minus = position("settings-chart-height-minus");
        let height_plus = position("settings-chart-height-plus");
        let height_reset = position("settings-chart-height-reset");
        assert_eq!(entries[0].focus.as_str(), "settings-theme");
        assert!(
            app_text < fill_left
                && fill_left < fill_right
                && fill_right < height_minus
                && height_minus < height_plus
                && height_plus < height_reset
                && height_reset < rail
        );
        assert_eq!(entries[fill_left].label, "Chart fill from left");
        assert_eq!(entries[fill_right].label, "Chart fill from right");
        assert_eq!(entries[height_minus].label, "Decrease chart height");
        assert_eq!(entries[height_plus].label, "Increase chart height");
        assert_eq!(entries[height_reset].label, "Reset chart height");
        assert!(matches!(
            entries[fill_left].control,
            crate::ui::pages::PageControl::Command(
                crate::state::PageCommand::SetChartFillDirection(
                    norlith_core::settings::ChartFillDirection::FromLeft
                )
            )
        ));
        assert!(matches!(
            entries[fill_right].control,
            crate::ui::pages::PageControl::Command(
                crate::state::PageCommand::SetChartFillDirection(
                    norlith_core::settings::ChartFillDirection::FromRight
                )
            )
        ));
        let picker = position(SETTINGS_SECTION_PICKER_FOCUS.as_str());
        assert_eq!(entries[picker].label, "Settings section picker");
        assert!(matches!(
            entries[picker].control,
            crate::ui::pages::PageControl::Command(
                crate::state::PageCommand::ToggleSettingsSectionMenu
            )
        ));
    }

    #[test]
    fn settings_sections_follow_the_approved_six_section_order() {
        let layout = layout_for(720.0);
        assert_eq!(
            SettingsSection::ALL.map(|section| section.label()),
            [
                "Appearance & display",
                "Charts",
                "Edge rail",
                "Alerts & quiet hours",
                "Schedule",
                "Data & maintenance",
            ]
        );
        assert_eq!(
            SettingsSection::ALL.map(|section| section.key()),
            ["appearance", "charts", "rail", "alerts", "schedule", "data"]
        );
        let tops = SettingsSection::ALL.map(|section| section_top(&layout, section));
        for pair in tops.windows(2) {
            assert!(pair[0] < pair[1], "sections are ordered top to bottom");
        }
        assert_eq!(tops[0], layout.appearance_card.top);
        assert_eq!(tops[1], layout.chart_card.top);
        assert_eq!(tops[2], layout.rail_card.top);
        assert_eq!(tops[3], layout.alerts_card.top);
        assert_eq!(tops[4], layout.schedule_card.top);
        assert_eq!(tops[5], layout.data_card.top);
    }

    #[test]
    fn selected_section_starts_below_picker_and_sizes_to_its_card() {
        let full = layout_for(720.0);
        for section in SettingsSection::ALL {
            let layout = layout_for_state_selected(720.0, 0, true, section);
            assert_eq!(layout.selected_section, section);
            let top = section_top(&layout, section);
            assert!(
                (top - (layout.section_picker.bottom + SPACE_4)).abs() < 1e-3,
                "{section:?} starts directly below the picker"
            );
            let bottom = match section {
                SettingsSection::Appearance => layout.appearance_card.bottom,
                SettingsSection::Charts => layout.chart_card.bottom,
                SettingsSection::Rail => layout.rail_card.bottom,
                SettingsSection::Alerts => layout.alerts_card.bottom,
                SettingsSection::Schedule => layout.schedule_card.bottom,
                SettingsSection::Data => layout.recorder_card.bottom,
            };
            assert!((layout.content_height - (bottom + BOTTOM_PADDING)).abs() < 1e-3);
            assert!(layout.content_height <= full.content_height + 1e-3);
        }
        let data = layout_for_state_selected(720.0, 0, true, SettingsSection::Data);
        assert!(data.content_height < full.content_height);
        assert!((data.data_card.top - (data.section_picker.bottom + SPACE_4)).abs() < 1e-3);
    }

    #[test]
    fn clear_alerts_omit_the_settings_banner_and_move_content_up() {
        let visible = layout_for_state(720.0, 0, true);
        let hidden = layout_for_state(720.0, 0, false);
        assert!(height(visible.alert_card) > 0.0);
        assert_eq!(height(hidden.alert_card), 0.0);
        assert!(height(visible.section_alert_badge) > 0.0);
        assert_eq!(height(hidden.section_alert_badge), 0.0);
        assert!(visible.section_alert_badge.right <= visible.section_picker_caption.right + 1e-3);
        assert!(visible.section_alert_badge.bottom <= visible.section_picker.top + 1e-3);
        assert!(visible.section_alert_badge.left >= visible.section_picker_caption.left - 1e-3);
        let very_narrow = layout_with_scale(200.0, 2.0, 0, true, None);
        assert_eq!(height(very_narrow.section_alert_badge), 0.0);
        assert!(hidden.section_picker_caption.top < visible.section_picker_caption.top);
        assert!(hidden.section_picker_caption.top >= hidden.header.bottom);
        assert!(hidden.section_picker.bottom <= hidden.appearance_card.top);
        assert!(hidden.alert_ack.bottom <= hidden.alert_ack.top);
    }

    #[test]
    fn custom_protected_rows_extend_settings_layout_without_overflow() {
        let base = layout_for(720.0);
        assert_eq!(base.custom_protected_rows.len(), 0);
        assert!(base.custom_protected_empty.is_some());
        let custom = layout_for_custom(720.0, 4);
        assert_eq!(custom.custom_protected_rows.len(), 4);
        assert!(custom.custom_protected_empty.is_none());
        assert!(custom.content_height > base.content_height);
        for row in &custom.custom_protected_rows {
            assert!(row.remove.right <= 720.0 + 1e-3);
            assert!(row.label.right <= row.remove.left - SPACE_2 + 1e-3);
            assert!(row.row.bottom <= custom.data_card.bottom + 1e-3);
        }
        assert!(
            custom.protected_name_field.right <= custom.protected_name_add.left - SPACE_2 + 1e-3
        );
    }

    #[test]
    fn settings_charts_card_controls_stay_inside_and_tiles_stack_when_narrow() {
        for page_width in [720.0_f32, 480.0, 300.0, 200.0] {
            let layout = layout_for(page_width);
            let card = layout.chart_card;
            assert!(layout.appearance_card.bottom <= card.top);
            assert!(card.bottom <= layout.rail_card.top);
            for bounds in [
                layout.chart_title,
                layout.chart_subtitle,
                layout.chart_fill_label,
                layout.chart_height_row.row,
            ] {
                assert!(bounds.left >= card.left - 1e-3);
                assert!(bounds.right <= card.right + 1e-3);
                assert!(bounds.top >= card.top - 1e-3);
                assert!(bounds.bottom <= card.bottom + 1e-3);
            }
            for tile in layout.chart_fill_tiles {
                assert!(tile.left >= card.left - 1e-3);
                assert!(tile.right <= card.right + 1e-3);
                assert!(tile.top >= layout.chart_fill_label.bottom - 1e-3);
                assert!(tile.bottom <= layout.chart_height_row.row.top + 1e-3);
            }
            let overlap = layout.chart_fill_tiles[0].right > layout.chart_fill_tiles[1].left + 1e-3
                && layout.chart_fill_tiles[1].top < layout.chart_fill_tiles[0].bottom - 1e-3;
            assert!(!overlap, "tiles overlap at {page_width}");
            let row = layout.chart_height_row;
            for bounds in [row.minus, row.plus, row.reset] {
                assert!(bounds.left >= row.row.left - 1e-3);
                assert!(bounds.right <= row.row.right + 1e-3);
                assert!(bounds.top >= row.row.top - 1e-3);
                assert!(bounds.bottom <= row.row.bottom + 1e-3);
                assert!(bounds.right - bounds.left > 10.0);
            }
            assert!(row.minus.right <= row.plus.left + 1e-3);
            assert!(row.plus.right <= row.reset.left + 1e-3);
            assert!(width(row.label) > 10.0);
            assert!(width(row.value) > 10.0);
        }
        let wide = layout_for(720.0);
        assert!(wide.chart_fill_tiles[0].right < wide.chart_fill_tiles[1].left);
        assert!((wide.chart_fill_tiles[0].top - wide.chart_fill_tiles[1].top).abs() < 1e-3);
        let narrow = layout_for(300.0);
        assert!(narrow.chart_fill_tiles[0].bottom < narrow.chart_fill_tiles[1].top);
        let large_text_narrow = layout_with_scale(480.0, 2.0, 0, true, None);
        assert!(
            large_text_narrow.chart_fill_tiles[0].bottom
                < large_text_narrow.chart_fill_tiles[1].top
        );
        assert!(large_text_narrow.chart_card.bottom <= large_text_narrow.rail_card.top);
    }

    #[test]
    fn settings_column_caps_at_880_dip_on_wide_windows() {
        for width in [720.0_f32, 880.0, 1024.0, 1600.0] {
            let layout = layout_for(width);
            let expected = width.min(SETTINGS_COLUMN_MAX_WIDTH);
            assert!(layout.appearance_card.right <= expected + 1e-3);
            assert!(layout.header.right <= expected + 1e-3);
            assert!(layout.section_picker.right <= expected + 1e-3);
            assert!(layout.content_height.is_finite() && layout.content_height > 0.0);
        }
        let wide = layout_for(1600.0);
        let capped = layout_for(SETTINGS_COLUMN_MAX_WIDTH);
        assert!((wide.appearance_card.right - capped.appearance_card.right).abs() < 1e-3);
        assert!((wide.content_height - capped.content_height).abs() < 1e-3);
    }

    #[test]
    fn section_picker_fits_without_clipping_at_large_text() {
        for (page_width, scale) in [
            (720.0_f32, 1.0_f32),
            (720.0, 2.0),
            (300.0, 2.0),
            (200.0, 2.0),
        ] {
            let layout = layout_with_scale(page_width, scale, 0, true, None);
            let caption = layout.section_picker_caption;
            let field = layout.section_picker;
            assert!(caption.top < caption.bottom);
            assert!(field.top < field.bottom);
            assert!(caption.left >= 0.0 && caption.right <= page_width + 1e-3);
            assert!(field.left >= 0.0 && field.right <= page_width + 1e-3);
            assert!(caption.bottom <= field.top);
            assert!(field.bottom <= layout.appearance_card.top);
            assert!(height(field) >= 40.0);
            assert!(width(field) >= 40.0);
        }
    }
}
