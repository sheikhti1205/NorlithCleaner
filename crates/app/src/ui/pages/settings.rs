//! Settings page: theme, startup, rail, health alerts, protected processes,
//! maintenance actions and an honest About section.

use norlith_core::operations::{MemoryOperation, MemoryOperationCatalog};
use norlith_core::rail::{
    DISC_DIAMETER_DIP, DISC_GAP_DIP, DISC_GAP_SLAB_DIP, EDGE_GAP_DIP, FIRST_RING_DIP, RING_COUNT,
    RING_PITCH_DIP, RING_RADIUS_DIP, RING_STROKE_DIP, SLAB_CORNER_DIP, SLAB_HEIGHT_DIP,
    SLAB_WIDTH_DIP,
};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use norlith_core::settings::{
    AppTheme, RailEdge, RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP, UPDATE_LATENCY_OPTIONS_MS,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::state::{
    next_rail_size, quiet_window_preset_index, AlertField, AutoStart, PageCommand,
    PROTECTED_PROCESS_CANDIDATES, QUIET_WINDOW_PRESET_LABELS, RAIL_SIZE_STEPS,
};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::motion;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, height, rect, segment_rect, width, ButtonKind, Canvas, ChipTone,
};

use super::{
    add_hit, alert_detail, alert_summary, clip_rect, command_hit, draw_card_title,
    draw_command_button_icon, draw_page_heading, page_header_layout, paint_icon_button_feedback,
    screen_rect, with_card_entrance, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING,
    SECTION_GAP,
};

const THEMES: [AppTheme; 4] = [
    AppTheme::Light,
    AppTheme::Dark,
    AppTheme::Amoled,
    AppTheme::System,
];

/// Plain-language guide shown in the About card, including the search shortcut.
pub const ABOUT_GUIDE_LINES: [&str; 15] = [
    "Monitor CPU, memory, GPU, storage, battery and network.",
    "Search: click the magnifier or press Ctrl+K.",
    "Search finds pages, settings and actions.",
    "Cleanup: choose operations and presets.",
    "Manual and scheduled runs appear in Activity.",
    "Schedules: memory-level or time-based triggers.",
    "A schedule is saved only while it exists.",
    "Processes: Overview Stop/Restart blocks Windows",
    "and protected processes; Explorer can restart.",
    "Every process action is logged locally.",
    "Rail: Settings controls edge, size and theme.",
    "The preview matches the open rail.",
    "Local only: settings, history, activity, usage",
    "and process logs stay on this PC.",
    "Nothing is uploaded; cloud sync/updates are not built.",
];
const THEME_LABELS: [&str; 4] = ["Light", "Dark", "AMOLED", "System"];
const EDGE_LABELS: [&str; 2] = ["Left", "Right"];
const PROTECTED_LABELS: [&str; 3] = [
    "Protect explorer.exe",
    "Protect csrss.exe",
    "Protect dwm.exe",
];

const THEME_FOCUS: FocusId = FocusId::new("settings-theme");
const DARK_STYLE_FOCUS: FocusId = FocusId::new("settings-dark-style");
const START_FOCUS: FocusId = FocusId::new("settings-start-with-windows");
const TRAY_FOCUS: FocusId = FocusId::new("settings-close-to-tray");
const RAIL_FOCUS: FocusId = FocusId::new("settings-rail");
const RAIL_EDGE_FOCUS: FocusId = FocusId::new("settings-rail-edge");
const RAIL_SIZE_FOCUS: FocusId = FocusId::new("settings-rail-size");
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
const TRAY_NOTIFY_FOCUS: FocusId = FocusId::new("settings-tray-notifications");
const QUIET_MODE_FOCUS: FocusId = FocusId::new("settings-quiet-mode");
const QUIET_WINDOW_FOCUS: FocusId = FocusId::new("settings-quiet-window");
const PROTECTED_FOCUS: [FocusId; 3] = [
    FocusId::new("settings-protected-0"),
    FocusId::new("settings-protected-1"),
    FocusId::new("settings-protected-2"),
];
const ACK_FOCUS: FocusId = FocusId::new("settings-acknowledge-alerts");
const CLEAR_HISTORY_FOCUS: FocusId = FocusId::new("settings-clear-history");
const IMPORT_FOCUS: FocusId = FocusId::new("settings-import-legacy");
const COPY_FOCUS: FocusId = FocusId::new("settings-copy-diagnostics");
const SCHEDULE_PREV_FOCUS: FocusId = FocusId::new("settings-schedule-prev");
const SCHEDULE_NEXT_FOCUS: FocusId = FocusId::new("settings-schedule-next");
const SCHEDULE_ADD_FOCUS: FocusId = FocusId::new("settings-schedule-add");
const SCHEDULE_REMOVE_FOCUS: FocusId = FocusId::new("settings-schedule-remove");
const SCHEDULE_ENABLED_FOCUS: FocusId = FocusId::new("settings-schedule-enabled");
const SCHEDULE_NAME_FOCUS: FocusId = FocusId::new("settings-schedule-name");
const SCHEDULE_TRIGGER_FOCUS: [FocusId; 2] = [
    FocusId::new("settings-schedule-kind-memory"),
    FocusId::new("settings-schedule-kind-time"),
];
const SCHEDULE_TIME_FOCUS: [FocusId; 2] = [
    FocusId::new("settings-schedule-time-sign-in"),
    FocusId::new("settings-schedule-time-interval"),
];
const SCHEDULE_VALUE_MINUS_FOCUS: FocusId = FocusId::new("settings-schedule-value-minus");
const SCHEDULE_VALUE_PLUS_FOCUS: FocusId = FocusId::new("settings-schedule-value-plus");
const SCHEDULE_COOLDOWN_MINUS_FOCUS: FocusId = FocusId::new("settings-schedule-cooldown-minus");
const SCHEDULE_COOLDOWN_PLUS_FOCUS: FocusId = FocusId::new("settings-schedule-cooldown-plus");
const SCHEDULE_OP_FOCUS: [FocusId; 8] = [
    FocusId::new("settings-schedule-op-0"),
    FocusId::new("settings-schedule-op-1"),
    FocusId::new("settings-schedule-op-2"),
    FocusId::new("settings-schedule-op-3"),
    FocusId::new("settings-schedule-op-4"),
    FocusId::new("settings-schedule-op-5"),
    FocusId::new("settings-schedule-op-6"),
    FocusId::new("settings-schedule-op-7"),
];
const SCHEDULE_PROTECTED_FOCUS: [FocusId; 3] = [
    FocusId::new("settings-schedule-protected-0"),
    FocusId::new("settings-schedule-protected-1"),
    FocusId::new("settings-schedule-protected-2"),
];
const SCHEDULE_TRIGGER_LABELS: [&str; 2] = ["Memory level", "Time-based"];
const SCHEDULE_TIME_LABELS: [&str; 2] = ["At sign-in", "Every interval"];
const SCHEDULE_DISCLOSURE: &str =
    "In-app interval and low-memory monitoring runs only while the cleaner is running.";

const TOGGLE_ROW_HEIGHT: f32 = 56.0;
const SEGMENT_ROW_HEIGHT: f32 = 64.0;
const ADJUST_ROW_HEIGHT: f32 = 48.0;
const RAIL_SIZE_ROW_HEIGHT: f32 = 78.0;
const UPDATE_LATENCY_ROW_HEIGHT: f32 = 78.0;
const UPDATE_LATENCY_OPTION_HEIGHT: f32 = 30.0;
const BUTTON_HEIGHT: f32 = 36.0;
const RAIL_PREVIEW_HEIGHT: f32 = 260.0;

/// Content-space shape preview of the edge rail at one size and side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RailPreviewGeometry {
    slab: D2D_RECT_F,
    music_disc: D2D_RECT_F,
    settings_disc: D2D_RECT_F,
    corner_radius: f32,
    ring_centres: [(f32, f32); RING_COUNT],
    ring_radius: f32,
    ring_stroke: f32,
    disc_radius: f32,
}

fn rail_preview_geometry(
    frame: D2D_RECT_F,
    rail_size_dip: u32,
    edge: RailEdge,
) -> RailPreviewGeometry {
    let size = rail_size_dip.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP);
    let rail_scale = size as f32 / SLAB_WIDTH_DIP;
    let frame_height = height(frame).max(0.0);
    let frame_width = width(frame).max(0.0);
    let stack_dip = SLAB_HEIGHT_DIP + DISC_GAP_SLAB_DIP + DISC_GAP_DIP + DISC_DIAMETER_DIP * 2.0;
    let base_scale = ((frame_height - 16.0).max(40.0)) / stack_dip;
    let scale = base_scale * rail_scale;
    let slab_width = SLAB_WIDTH_DIP * scale;
    let slab_height = SLAB_HEIGHT_DIP * scale;
    let gap = (EDGE_GAP_DIP * scale)
        .clamp(6.0, 18.0)
        .min(frame_width * 0.2);
    let stack_height = stack_dip * scale;
    let top = frame.top + ((frame_height - stack_height) * 0.5).max(0.0);
    let left = match edge {
        RailEdge::Left => frame.left + gap,
        RailEdge::Right => frame.right - gap - slab_width,
    };
    let slab = rect(left, top, left + slab_width, top + slab_height);
    let center_x = slab.left + slab_width * 0.5;
    let ring_radius = RING_RADIUS_DIP * scale;
    let ring_stroke = (RING_STROKE_DIP * scale).max(1.1);
    let ring_centres = std::array::from_fn(|index| {
        (
            center_x,
            slab.top + (FIRST_RING_DIP + RING_PITCH_DIP * index as f32) * scale,
        )
    });
    let disc_radius = DISC_DIAMETER_DIP * 0.5 * scale;
    let music_top = slab.bottom + DISC_GAP_SLAB_DIP * scale;
    let music_disc = rect(
        center_x - disc_radius,
        music_top,
        center_x + disc_radius,
        music_top + disc_radius * 2.0,
    );
    let settings_top = music_top + DISC_DIAMETER_DIP * scale + DISC_GAP_DIP * scale;
    let settings_disc = rect(
        center_x - disc_radius,
        settings_top,
        center_x + disc_radius,
        settings_top + disc_radius * 2.0,
    );
    RailPreviewGeometry {
        slab,
        music_disc,
        settings_disc,
        corner_radius: SLAB_CORNER_DIP * scale,
        ring_centres,
        ring_radius,
        ring_stroke,
        disc_radius,
    }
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
        "Preview only. Rail changes apply immediately to the live rail.".to_string()
    } else {
        "Edge rail is currently off. Preview only; changes apply immediately.".to_string()
    }
}

/// Shifts the preview slab and rings toward its frame edge while the reveal
/// channel runs from 0 to 1. At 0 the slab sits at the frame edge, at 1 it is
/// fully settled in its real gap, so reduced motion lands directly on settled.
fn rail_preview_reveal_shift(
    frame: D2D_RECT_F,
    edge: RailEdge,
    geometry: &RailPreviewGeometry,
    reveal: f32,
) -> f32 {
    let reveal = reveal.clamp(0.0, 1.0);
    let gap = match edge {
        RailEdge::Left => geometry.slab.left - frame.left,
        RailEdge::Right => frame.right - geometry.slab.right,
    };
    gap.max(0.0) * (1.0 - reveal)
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

/// Measured content-space geometry of the Settings page.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsLayout {
    pub header: D2D_RECT_F,
    pub alert_card: D2D_RECT_F,
    pub alert_chip: D2D_RECT_F,
    pub alert_detail: D2D_RECT_F,
    pub alert_ack: D2D_RECT_F,
    pub appearance_card: D2D_RECT_F,
    pub appearance_title: D2D_RECT_F,
    pub appearance_subtitle: D2D_RECT_F,
    pub theme_row: SegmentRowLayout,
    pub dark_style_row: SegmentRowLayout,
    pub start_row: ToggleRowLayout,
    pub tray_row: ToggleRowLayout,
    pub rail_card: D2D_RECT_F,
    pub rail_title: D2D_RECT_F,
    pub rail_subtitle: D2D_RECT_F,
    pub rail_enabled_row: ToggleRowLayout,
    pub rail_edge_row: SegmentRowLayout,
    pub rail_size_row: AdjustRowLayout,
    pub update_latency_row: UpdateLatencyRowLayout,
    pub rail_preview_heading: D2D_RECT_F,
    pub rail_preview: D2D_RECT_F,
    pub rail_preview_note: D2D_RECT_F,
    pub alerts_card: D2D_RECT_F,
    pub alerts_title: D2D_RECT_F,
    pub alerts_subtitle: D2D_RECT_F,
    pub alerts_enabled_row: ToggleRowLayout,
    pub threshold_rows: [AdjustRowLayout; 4],
    pub cooldown_row: AdjustRowLayout,
    pub tray_notify_row: ToggleRowLayout,
    pub quiet_mode_row: ToggleRowLayout,
    pub quiet_hours_row: SegmentRowLayout,
    pub schedule_card: D2D_RECT_F,
    pub schedule_title: D2D_RECT_F,
    pub schedule_subtitle: D2D_RECT_F,
    pub schedule_disclosure: D2D_RECT_F,
    pub schedule_prev: D2D_RECT_F,
    pub schedule_next: D2D_RECT_F,
    pub schedule_position: D2D_RECT_F,
    pub schedule_add: D2D_RECT_F,
    pub schedule_remove: D2D_RECT_F,
    pub schedule_message: Option<D2D_RECT_F>,
    pub schedule_enabled_row: Option<ToggleRowLayout>,
    pub schedule_name_label: Option<D2D_RECT_F>,
    pub schedule_name_field: Option<D2D_RECT_F>,
    pub schedule_validation: Option<D2D_RECT_F>,
    pub schedule_trigger_row: Option<SegmentRowLayout>,
    pub schedule_time_row: Option<SegmentRowLayout>,
    pub schedule_value_row: Option<AdjustRowLayout>,
    pub schedule_help: Option<D2D_RECT_F>,
    pub schedule_cooldown_row: Option<AdjustRowLayout>,
    pub schedule_operations_label: Option<D2D_RECT_F>,
    pub schedule_operation_rows: [ToggleRowLayout; 8],
    pub schedule_protected_label: Option<D2D_RECT_F>,
    pub schedule_protected_rows: [ToggleRowLayout; 3],
    pub data_card: D2D_RECT_F,
    pub data_title: D2D_RECT_F,
    pub data_subtitle: D2D_RECT_F,
    pub protected_rows: [ToggleRowLayout; 3],
    pub data_buttons: [D2D_RECT_F; 3],
    pub history_note: D2D_RECT_F,
    pub import_note: D2D_RECT_F,
    pub about_card: D2D_RECT_F,
    pub about_title: D2D_RECT_F,
    pub about_version: D2D_RECT_F,
    pub about_note: D2D_RECT_F,
    pub about_lines: Vec<D2D_RECT_F>,
    pub content_height: f32,
}

/// Layout of the update-latency dropdown row and its open option list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpdateLatencyRowLayout {
    pub row: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub field: D2D_RECT_F,
    pub options: [D2D_RECT_F; 5],
}

fn update_latency_row(y: f32, left: f32, right: f32) -> UpdateLatencyRowLayout {
    let row = rect(left, y, right, y + UPDATE_LATENCY_ROW_HEIGHT);
    let label = rect(left, y + 2.0, right, y + 26.0);
    let field = rect(left, y + 30.0, (left + 200.0).min(right), y + 64.0);
    let mut options = [rect(0.0, 0.0, 0.0, 0.0); 5];
    for (index, option) in options.iter_mut().enumerate() {
        let top = y + 66.0 + index as f32 * UPDATE_LATENCY_OPTION_HEIGHT;
        *option = rect(
            field.left,
            top,
            field.right,
            top + UPDATE_LATENCY_OPTION_HEIGHT,
        );
    }
    UpdateLatencyRowLayout {
        row,
        label,
        field,
        options,
    }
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

fn layout_with(width: f32, has_schedule: bool, trigger: Option<ScheduleTrigger>) -> SettingsLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let mut y = header.bottom + SECTION_GAP;

    let wide_alert = width >= 480.0;
    let alert_height = if wide_alert { 72.0 } else { 112.0 };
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
    y = alert_card.bottom + SECTION_GAP;

    let appearance_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let appearance_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let theme_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let dark_style_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let start_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let tray_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let appearance_card = rect(0.0, y, width, row_y + SPACE_3);
    y = appearance_card.bottom + SECTION_GAP;

    let rail_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let rail_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let rail_enabled_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let rail_edge_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let rail_size_row = rail_size_row(row_y, inner_left, inner_right);
    row_y += RAIL_SIZE_ROW_HEIGHT;
    let update_latency_row = update_latency_row(row_y, inner_left, inner_right);
    row_y += UPDATE_LATENCY_ROW_HEIGHT;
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
    let tray_notify_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let quiet_mode_row = toggle_row(row_y, inner_left, inner_right);
    row_y += TOGGLE_ROW_HEIGHT;
    let quiet_hours_row = segment_row(row_y, inner_left, inner_right);
    row_y += SEGMENT_ROW_HEIGHT;
    let alerts_card = rect(0.0, y, width, row_y + SPACE_3);
    y = alerts_card.bottom + SECTION_GAP;

    let schedule_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let schedule_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut schedule_y = y + 64.0;
    let schedule_disclosure = rect(inner_left, schedule_y, inner_right, schedule_y + 50.0);
    schedule_y = schedule_disclosure.bottom + SPACE_2;
    let schedule_prev = rect(
        inner_left,
        schedule_y,
        (inner_left + 36.0).min(inner_right),
        schedule_y + BUTTON_HEIGHT,
    );
    let schedule_next = rect(
        (inner_right - 36.0).max(inner_left),
        schedule_y,
        inner_right,
        schedule_y + BUTTON_HEIGHT,
    );
    let schedule_position = rect(
        (schedule_prev.right + SPACE_2).min(schedule_next.left),
        schedule_y,
        (schedule_next.left - SPACE_2).max(schedule_prev.right),
        schedule_y + BUTTON_HEIGHT,
    );
    schedule_y += BUTTON_HEIGHT + SPACE_2;
    let half = ((inner_width - SPACE_2) / 2.0).max(0.0);
    let schedule_add = rect(
        inner_left,
        schedule_y,
        inner_left + half,
        schedule_y + BUTTON_HEIGHT,
    );
    let schedule_remove = rect(
        inner_left + half + SPACE_2,
        schedule_y,
        inner_right,
        schedule_y + BUTTON_HEIGHT,
    );
    schedule_y += BUTTON_HEIGHT;
    let columns = if inner_width >= 560.0 { 2 } else { 1 };
    let col_gap = SPACE_3;
    let col_width = ((inner_width - col_gap * (columns as f32 - 1.0)) / columns as f32).max(0.0);
    let schedule_message;
    let schedule_enabled_row;
    let schedule_name_label;
    let schedule_name_field;
    let schedule_validation;
    let schedule_trigger_row;
    let schedule_time_row;
    let schedule_value_row;
    let schedule_help;
    let schedule_cooldown_row;
    let schedule_operations_label;
    let schedule_operation_rows;
    let schedule_protected_label;
    let schedule_protected_rows;
    if has_schedule {
        schedule_message = None;
        schedule_y += SPACE_2;
        schedule_enabled_row = Some(toggle_row(schedule_y, inner_left, inner_right));
        schedule_y += TOGGLE_ROW_HEIGHT;
        schedule_name_label = Some(rect(inner_left, schedule_y, inner_right, schedule_y + 18.0));
        schedule_y += 20.0;
        schedule_name_field = Some(rect(inner_left, schedule_y, inner_right, schedule_y + 34.0));
        schedule_y += 38.0;
        schedule_validation = Some(rect(inner_left, schedule_y, inner_right, schedule_y + 16.0));
        schedule_y += 22.0;
        schedule_trigger_row = Some(segment_row(schedule_y, inner_left, inner_right));
        schedule_y += SEGMENT_ROW_HEIGHT;
        let active_trigger = trigger.unwrap_or(ScheduleTrigger::SignIn);
        schedule_time_row = match active_trigger {
            ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. } => {
                let row = segment_row(schedule_y, inner_left, inner_right);
                schedule_y += SEGMENT_ROW_HEIGHT;
                Some(row)
            }
            ScheduleTrigger::LowMemory { .. } => None,
        };
        schedule_value_row = match active_trigger {
            ScheduleTrigger::SignIn => None,
            ScheduleTrigger::Interval { .. } | ScheduleTrigger::LowMemory { .. } => {
                let row = adjust_row(schedule_y, inner_left, inner_right);
                schedule_y += ADJUST_ROW_HEIGHT;
                Some(row)
            }
        };
        let help = rect(inner_left, schedule_y + 2.0, inner_right, schedule_y + 20.0);
        schedule_help = Some(help);
        schedule_y += 24.0;
        let cooldown_row = adjust_row(schedule_y, inner_left, inner_right);
        schedule_y += ADJUST_ROW_HEIGHT;
        schedule_cooldown_row = Some(cooldown_row);
        schedule_operations_label = Some(rect(
            inner_left,
            schedule_y + SPACE_1,
            inner_right,
            schedule_y + SPACE_1 + 18.0,
        ));
        schedule_y += 18.0 + SPACE_1 * 2.0;
        let operations_top = schedule_y;
        schedule_operation_rows = std::array::from_fn(|index| {
            let column = index % columns;
            let line = index / columns;
            let left = inner_left + (col_width + col_gap) * column as f32;
            toggle_row(
                operations_top + TOGGLE_ROW_HEIGHT * line as f32,
                left,
                (left + col_width).min(inner_right),
            )
        });
        let operation_lines = 8usize.div_ceil(columns);
        schedule_y = operations_top + TOGGLE_ROW_HEIGHT * operation_lines as f32;
        schedule_protected_label = Some(rect(
            inner_left,
            schedule_y + SPACE_1,
            inner_right,
            schedule_y + SPACE_1 + 18.0,
        ));
        schedule_y += 18.0 + SPACE_1 * 2.0;
        let protected_top = schedule_y;
        schedule_protected_rows = std::array::from_fn(|index| {
            let column = index % columns;
            let line = index / columns;
            let left = inner_left + (col_width + col_gap) * column as f32;
            toggle_row(
                protected_top + TOGGLE_ROW_HEIGHT * line as f32,
                left,
                (left + col_width).min(inner_right),
            )
        });
        let protected_lines = 3usize.div_ceil(columns);
        schedule_y = protected_top + TOGGLE_ROW_HEIGHT * protected_lines as f32 + SPACE_2;
    } else {
        let message = rect(
            inner_left,
            schedule_y + SPACE_2,
            inner_right,
            schedule_y + SPACE_2 + 18.0,
        );
        schedule_message = Some(message);
        schedule_y = message.bottom;
        schedule_enabled_row = None;
        schedule_name_label = None;
        schedule_name_field = None;
        schedule_validation = None;
        schedule_trigger_row = None;
        schedule_time_row = None;
        schedule_value_row = None;
        schedule_help = None;
        schedule_cooldown_row = None;
        schedule_operations_label = None;
        schedule_protected_label = None;
        let placeholder = toggle_row(schedule_y, inner_left, inner_right);
        schedule_operation_rows = [placeholder; 8];
        schedule_protected_rows = [placeholder; 3];
    }
    schedule_y += SPACE_3;
    let schedule_card = rect(0.0, y, width, schedule_y);
    y = schedule_card.bottom + SECTION_GAP;

    let data_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let data_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut row_y = y + 64.0;
    let protected_rows = [
        toggle_row(row_y, inner_left, inner_right),
        toggle_row(row_y + TOGGLE_ROW_HEIGHT, inner_left, inner_right),
        toggle_row(row_y + TOGGLE_ROW_HEIGHT * 2.0, inner_left, inner_right),
    ];
    row_y += TOGGLE_ROW_HEIGHT * 3.0;
    let button_gap = SPACE_2;
    let data_buttons = if inner_width >= 560.0 {
        let button_width = ((inner_width - button_gap * 2.0) / 3.0).max(0.0);
        let first = rect(
            inner_left,
            row_y + SPACE_1,
            inner_left + button_width,
            row_y + SPACE_1 + BUTTON_HEIGHT,
        );
        let second = rect(
            first.right + button_gap,
            first.top,
            (first.right + button_gap + button_width).min(inner_right),
            first.bottom,
        );
        let third = rect(
            second.right + button_gap,
            first.top,
            inner_right,
            first.bottom,
        );
        row_y = first.bottom;
        [first, second, third]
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
        row_y = third.bottom;
        [first, second, third]
    };
    row_y += SPACE_2;
    let history_note = rect(inner_left, row_y, inner_right, row_y + 18.0);
    row_y += 22.0;
    let import_note = rect(inner_left, row_y, inner_right, row_y + 18.0);
    row_y += 18.0;
    let data_card = rect(0.0, y, width, row_y + SPACE_3);
    y = data_card.bottom + SECTION_GAP;

    let about_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let about_version = rect(inner_left, y + 44.0, inner_right, y + 62.0);
    let about_note = rect(inner_left, y + 66.0, inner_right, y + 82.0);
    let mut line_y = y + 88.0;
    let mut about_lines = Vec::with_capacity(ABOUT_GUIDE_LINES.len());
    for _ in ABOUT_GUIDE_LINES {
        about_lines.push(rect(inner_left, line_y, inner_right, line_y + 16.0));
        line_y += 18.0;
    }
    let about_card = rect(0.0, y, width, line_y + 10.0);
    let content_height = about_card.bottom + BOTTOM_PADDING;

    SettingsLayout {
        header,
        alert_card,
        alert_chip,
        alert_detail,
        alert_ack,
        appearance_card,
        appearance_title,
        appearance_subtitle,
        theme_row,
        dark_style_row,
        start_row,
        tray_row,
        rail_card,
        rail_title,
        rail_subtitle,
        rail_enabled_row,
        rail_edge_row,
        rail_size_row,
        update_latency_row,
        rail_preview_heading,
        rail_preview,
        rail_preview_note,
        alerts_card,
        alerts_title,
        alerts_subtitle,
        alerts_enabled_row,
        threshold_rows,
        cooldown_row,
        tray_notify_row,
        quiet_mode_row,
        quiet_hours_row,
        schedule_card,
        schedule_title,
        schedule_subtitle,
        schedule_disclosure,
        schedule_prev,
        schedule_next,
        schedule_position,
        schedule_add,
        schedule_remove,
        schedule_message,
        schedule_enabled_row,
        schedule_name_label,
        schedule_name_field,
        schedule_validation,
        schedule_trigger_row,
        schedule_time_row,
        schedule_value_row,
        schedule_help,
        schedule_cooldown_row,
        schedule_operations_label,
        schedule_operation_rows,
        schedule_protected_label,
        schedule_protected_rows,
        data_card,
        data_title,
        data_subtitle,
        protected_rows,
        data_buttons,
        history_note,
        import_note,
        about_card,
        about_title,
        about_version,
        about_note,
        about_lines,
        content_height,
    }
}

/// Lays out the Settings page for a content width with the full schedule editor.
pub fn layout_for(width: f32) -> SettingsLayout {
    layout_with(width, true, Some(ScheduleTrigger::Interval { minutes: 60 }))
}

/// Lays out the Settings page for the current schedule selection.
pub fn layout_with_schedule(
    width: f32,
    has_schedule: bool,
    trigger: Option<ScheduleTrigger>,
) -> SettingsLayout {
    layout_with(width, has_schedule, trigger)
}

/// Measures the Settings page.
pub fn layout(context: &PageContext<'_>) -> SettingsLayout {
    let selected = context.shell.selected_schedule();
    layout_with(
        context.content_width,
        selected.is_some(),
        selected.map(|schedule| schedule.trigger),
    )
}

fn schedule_trigger_index(trigger: ScheduleTrigger) -> usize {
    match trigger {
        ScheduleTrigger::LowMemory { .. } => 0,
        ScheduleTrigger::SignIn | ScheduleTrigger::Interval { .. } => 1,
    }
}

fn schedule_time_index(trigger: ScheduleTrigger) -> usize {
    match trigger {
        ScheduleTrigger::Interval { .. } => 1,
        _ => 0,
    }
}

fn schedule_trigger_help(trigger: ScheduleTrigger) -> String {
    match trigger {
        ScheduleTrigger::LowMemory { threshold_percent } => {
            format!("Runs when memory use reaches {threshold_percent:.0}% or more.")
        }
        ScheduleTrigger::Interval { minutes } => {
            format!("Runs every {minutes} minutes while the app is running.")
        }
        ScheduleTrigger::SignIn => "Runs at sign-in while the app is running.".to_string(),
    }
}

fn schedule_position_text(selected: Option<usize>, total: usize) -> String {
    match selected {
        Some(index) if total > 0 => format!("Schedule {} of {total}", index + 1),
        _ => "No schedules yet".to_string(),
    }
}

fn schedule_trigger_summary(trigger: ScheduleTrigger, cooldown_minutes: u32) -> String {
    let trigger_text = match trigger {
        ScheduleTrigger::SignIn => "Runs at sign-in".to_string(),
        ScheduleTrigger::Interval { minutes } => format!("Every {minutes} min"),
        ScheduleTrigger::LowMemory { threshold_percent } => {
            format!("Memory at or above {threshold_percent:.0}%")
        }
    };
    if cooldown_minutes == 0 {
        trigger_text
    } else {
        format!("{trigger_text}, {cooldown_minutes} min cooldown")
    }
}

fn schedule_validation_message(schedule: &CleanupSchedule, draft: Option<&str>) -> Option<String> {
    let mut candidate = schedule.clone();
    if let Some(draft) = draft {
        candidate.name = draft.to_string();
    }
    candidate.validate().err().map(|error| error.to_string())
}

fn theme_index(theme: AppTheme) -> usize {
    THEMES.iter().position(|item| *item == theme).unwrap_or(3)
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

fn previous_rail_size(current: u32) -> u32 {
    for step in RAIL_SIZE_STEPS.iter().rev().copied() {
        if step < current {
            return step;
        }
    }
    RAIL_SIZE_STEPS[RAIL_SIZE_STEPS.len() - 1]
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

fn schedule_hit_regions(
    context: &PageContext<'_>,
    measured: &SettingsLayout,
    settings: &norlith_core::settings::CleanerSettings,
) -> Vec<HitRegion> {
    let mut hits = Vec::new();
    let total = settings.schedules.len();
    let selected = context.shell.selected_schedule();
    let can_switch = total > 1;
    command_hit(
        &mut hits,
        context,
        measured.schedule_prev,
        Action::Command(PageCommand::SelectSchedule(-1)),
        Some(SCHEDULE_PREV_FOCUS),
        can_switch,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_next,
        Action::Command(PageCommand::SelectSchedule(1)),
        Some(SCHEDULE_NEXT_FOCUS),
        can_switch,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_add,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    command_hit(
        &mut hits,
        context,
        measured.schedule_remove,
        Action::Command(PageCommand::RemoveSelectedSchedule),
        Some(SCHEDULE_REMOVE_FOCUS),
        selected.is_some(),
    );
    if selected.is_none() {
        return hits;
    }
    if let Some(row) = &measured.schedule_enabled_row {
        command_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleSelectedSchedule),
            Some(SCHEDULE_ENABLED_FOCUS),
            true,
        );
    }
    if let Some(field) = measured.schedule_name_field {
        add_hit(
            &mut hits,
            context,
            field,
            Action::Command(PageCommand::BeginScheduleNameEdit),
            Some(SCHEDULE_NAME_FOCUS),
        );
    }
    if let Some(row) = &measured.schedule_trigger_row {
        let control_screen = screen_rect(context.viewport, row.control, context.scroll_offset);
        for (index, focus) in SCHEDULE_TRIGGER_FOCUS.iter().enumerate() {
            if let Some(segment) = segment_rect(control_screen, index, SCHEDULE_TRIGGER_FOCUS.len())
            {
                if let Some(bounds) = clip_rect(segment, context.viewport) {
                    hits.push(HitRegion {
                        bounds,
                        action: Action::Command(PageCommand::SetScheduleTriggerKind(index == 0)),
                        focus: Some(*focus),
                    });
                }
            }
        }
    }
    if let Some(row) = &measured.schedule_time_row {
        let control_screen = screen_rect(context.viewport, row.control, context.scroll_offset);
        for (index, focus) in SCHEDULE_TIME_FOCUS.iter().enumerate() {
            if let Some(segment) = segment_rect(control_screen, index, SCHEDULE_TIME_FOCUS.len()) {
                if let Some(bounds) = clip_rect(segment, context.viewport) {
                    hits.push(HitRegion {
                        bounds,
                        action: Action::Command(PageCommand::SetSelectedScheduleTrigger(
                            index as u8,
                        )),
                        focus: Some(*focus),
                    });
                }
            }
        }
    }
    if let Some(row) = &measured.schedule_value_row {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            Some(SCHEDULE_VALUE_MINUS_FOCUS),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            Some(SCHEDULE_VALUE_PLUS_FOCUS),
        );
    }
    if let Some(row) = &measured.schedule_cooldown_row {
        add_hit(
            &mut hits,
            context,
            row.minus,
            Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
            Some(SCHEDULE_COOLDOWN_MINUS_FOCUS),
        );
        add_hit(
            &mut hits,
            context,
            row.plus,
            Action::Command(PageCommand::AdjustScheduleCooldown(5)),
            Some(SCHEDULE_COOLDOWN_PLUS_FOCUS),
        );
    }
    for (index, row) in measured.schedule_operation_rows.iter().enumerate() {
        add_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleScheduleOperation(index)),
            Some(SCHEDULE_OP_FOCUS[index]),
        );
    }
    for (index, row) in measured.schedule_protected_rows.iter().enumerate() {
        add_hit(
            &mut hits,
            context,
            row.row,
            Action::Command(PageCommand::ToggleScheduleProtected(index)),
            Some(SCHEDULE_PROTECTED_FOCUS[index]),
        );
    }
    hits
}

/// Interactive regions returned by the Settings page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let settings = context.shell.current_settings();
    let status = context.shell.alert_status();
    let mut hits = Vec::new();

    command_hit(
        &mut hits,
        context,
        measured.alert_ack,
        Action::Command(PageCommand::AcknowledgeAlerts),
        Some(ACK_FOCUS),
        !status.active.is_empty(),
    );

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

    command_hit(
        &mut hits,
        context,
        measured.rail_enabled_row.row,
        Action::Command(PageCommand::ToggleRailEnabled),
        Some(RAIL_FOCUS),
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

    add_hit(
        &mut hits,
        context,
        measured.update_latency_row.field,
        Action::Command(PageCommand::ToggleUpdateLatencyMenu),
        Some(UPDATE_LATENCY_FOCUS),
    );
    if context.shell.update_latency_open() {
        for (index, option) in UPDATE_LATENCY_OPTIONS_MS.iter().copied().enumerate() {
            if let Some(bounds) = measured.update_latency_row.options.get(index).copied() {
                add_hit(
                    &mut hits,
                    context,
                    bounds,
                    Action::Command(PageCommand::SetUpdateLatency(option)),
                    Some(UPDATE_LATENCY_FOCUS),
                );
            }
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

    hits.extend(schedule_hit_regions(context, &measured, &settings));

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
    if enabled && context.hover == Some(action) {
        canvas.fill_round(
            row_bounds,
            RADIUS_SMALL,
            brush_ref(&canvas.brushes.card_hover),
        );
    }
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
    let fill = if open || hovered {
        &canvas.brushes.card_hover
    } else {
        &canvas.brushes.card_alt
    };
    canvas.fill_round(field, RADIUS_CONTROL, brush_ref(fill));
    canvas.stroke_round(
        field,
        RADIUS_CONTROL,
        brush_ref(if open {
            &canvas.brushes.accent
        } else {
            &canvas.brushes.border
        }),
        1.0,
    );
    let text_bounds = rect(
        field.left + SPACE_2,
        field.top,
        (field.right - 24.0).max(field.left),
        field.bottom,
    );
    canvas.text_small(
        &latency_label(selected_ms),
        text_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let cx = (field.right - 14.0).max(field.left + 8.0);
    let cy = field.top + height(field) * 0.5;
    let chevron = if open { -1.0 } else { 1.0 };
    let muted = brush_ref(&canvas.brushes.muted);
    canvas.line(
        cx - 4.0,
        cy - 2.0 * chevron,
        cx,
        cy + 2.0 * chevron,
        1.5,
        muted,
    );
    canvas.line(
        cx,
        cy + 2.0 * chevron,
        cx + 4.0,
        cy - 2.0 * chevron,
        1.5,
        muted,
    );
    if context.focused == Some(UPDATE_LATENCY_FOCUS) {
        canvas.focus_ring(field, RADIUS_CONTROL);
    }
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
    for (index, ms) in UPDATE_LATENCY_OPTIONS_MS.iter().copied().enumerate() {
        let Some(bounds) = row.options.get(index).copied() else {
            continue;
        };
        let bounds = screen_rect(context.viewport, bounds, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        let hovered = context.hover == Some(Action::Command(PageCommand::SetUpdateLatency(ms)));
        let fill = if hovered {
            &canvas.brushes.card_hover
        } else if ms == selected_ms {
            &canvas.brushes.accent_soft
        } else {
            &canvas.brushes.card
        };
        canvas.fill_round(bounds, RADIUS_SMALL, brush_ref(fill));
        canvas.stroke_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.border), 1.0);
        let text_bounds = rect(
            bounds.left + SPACE_2,
            bounds.top,
            bounds.right - SPACE_2,
            bounds.bottom,
        );
        canvas.text_small(
            &latency_label(ms),
            text_bounds,
            brush_ref(if ms == selected_ms {
                &canvas.brushes.accent
            } else {
                &canvas.brushes.ink
            }),
        );
    }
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

fn draw_rail_preview(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &SettingsLayout,
    rail_enabled: bool,
    edge: RailEdge,
    rail_size_dip: u32,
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
        canvas.fill_round(frame, RADIUS_SMALL, brush_ref(&canvas.brushes.card_alt));
        canvas.stroke_round(frame, RADIUS_SMALL, brush_ref(&canvas.brushes.border), 1.0);
        let edge_inset = 8.0_f32.min(width(frame) * 0.06);
        let edge_x = match edge {
            RailEdge::Left => frame.left + edge_inset,
            RailEdge::Right => frame.right - edge_inset,
        };
        canvas.line(
            edge_x,
            frame.top + SPACE_3,
            edge_x,
            frame.bottom - SPACE_3,
            1.0,
            brush_ref(&canvas.brushes.border),
        );
        let reveal = context
            .motion
            .sample(motion::RAIL_PREVIEW, context.now_ms)
            .unwrap_or(1.0);
        let mut geometry = rail_preview_geometry(frame, rail_size_dip, edge);
        let shift = rail_preview_reveal_shift(frame, edge, &geometry, reveal);
        let direction = match edge {
            RailEdge::Left => -1.0,
            RailEdge::Right => 1.0,
        };
        let dx = direction * shift;
        let shift_rect = |bounds: D2D_RECT_F| {
            rect(
                bounds.left + dx,
                bounds.top,
                bounds.right + dx,
                bounds.bottom,
            )
        };
        geometry.slab = shift_rect(geometry.slab);
        geometry.music_disc = shift_rect(geometry.music_disc);
        geometry.settings_disc = shift_rect(geometry.settings_disc);
        for centre in &mut geometry.ring_centres {
            centre.0 += dx;
        }
        if width(geometry.slab) > 0.0 && height(geometry.slab) > 0.0 {
            let slab_brush = if suppressed {
                brush_ref(&canvas.brushes.border)
            } else {
                brush_ref(&canvas.brushes.accent_soft)
            };
            canvas.fill_round(geometry.slab, geometry.corner_radius, slab_brush);
            canvas.stroke_round(
                geometry.slab,
                geometry.corner_radius,
                brush_ref(&canvas.brushes.border_strong),
                1.0,
            );
            let ring_brushes = if suppressed {
                [
                    brush_ref(&canvas.brushes.muted),
                    brush_ref(&canvas.brushes.muted),
                    brush_ref(&canvas.brushes.muted),
                    brush_ref(&canvas.brushes.muted),
                ]
            } else {
                [
                    brush_ref(&canvas.brushes.mint),
                    brush_ref(&canvas.brushes.accent),
                    brush_ref(&canvas.brushes.amber),
                    brush_ref(&canvas.brushes.rose),
                ]
            };
            for (index, (cx, cy)) in geometry.ring_centres.iter().copied().enumerate() {
                canvas.stroke_circle(
                    cx,
                    cy,
                    geometry.ring_radius,
                    ring_brushes[index % ring_brushes.len()],
                    geometry.ring_stroke,
                );
            }
            let disc_brush = if suppressed {
                brush_ref(&canvas.brushes.border)
            } else {
                brush_ref(&canvas.brushes.card)
            };
            let icon_size = (geometry.disc_radius * 1.15).max(6.0);
            let disc_icon = |center: D2D_RECT_F, icon: Icon| {
                let cx = center.left + width(center) * 0.5;
                let cy = center.top + height(center) * 0.5;
                canvas.fill_circle(cx, cy, geometry.disc_radius, disc_brush);
                canvas.stroke_circle(
                    cx,
                    cy,
                    geometry.disc_radius,
                    brush_ref(&canvas.brushes.border_strong),
                    1.0,
                );
                let icon_bounds = rect(
                    cx - icon_size * 0.5,
                    cy - icon_size * 0.5,
                    cx + icon_size * 0.5,
                    cy + icon_size * 0.5,
                );
                icons::draw(
                    canvas,
                    icon,
                    icon_bounds,
                    brush_ref(&canvas.brushes.ink),
                    1.5,
                );
            };
            disc_icon(geometry.music_disc, Icon::Music);
            disc_icon(geometry.settings_disc, Icon::Settings);
        }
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

fn draw_schedule_disclosure(canvas: &Canvas<'_>, context: &PageContext<'_>, world: D2D_RECT_F) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    let available = width(bounds);
    if available <= 0.0 {
        return;
    }
    let char_width = TYPE_CAPTION * 0.62;
    let max_chars = ((available / char_width).floor() as usize).max(1);
    for (index, line) in charts::wrap_lines(SCHEDULE_DISCLOSURE, max_chars, 3)
        .iter()
        .enumerate()
    {
        let top = bounds.top + index as f32 * 16.0;
        let line_bounds = rect(bounds.left, top, bounds.right, top + 16.0);
        canvas.text_caption(line, line_bounds, brush_ref(&canvas.brushes.muted));
    }
}

fn schedules_for_card(context: &PageContext<'_>) -> (usize, Option<(usize, CleanupSchedule)>) {
    let settings = context.shell.current_settings();
    let total = settings.schedules.len();
    let selected = context.shell.selected_schedule_index().and_then(|index| {
        settings
            .schedules
            .get(index)
            .cloned()
            .map(|item| (index, item))
    });
    (total, selected)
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
    draw_card_title(canvas, Icon::Calendar, title, "Scheduled cleanup");
    let subtitle = screen_rect(
        context.viewport,
        measured.schedule_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Named schedules for cleanup runs; new schedules start off.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    draw_schedule_disclosure(canvas, context, measured.schedule_disclosure);

    let (total, selected) = schedules_for_card(context);
    let can_switch = total > 1;
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(
            context.viewport,
            measured.schedule_prev,
            context.scroll_offset,
        ),
        Icon::ChevronLeft,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SelectSchedule(-1)),
        Some(SCHEDULE_PREV_FOCUS),
        can_switch,
    );
    paint_icon_button_feedback(
        canvas,
        context,
        screen_rect(
            context.viewport,
            measured.schedule_next,
            context.scroll_offset,
        ),
        Icon::ChevronRight,
        ButtonKind::Secondary,
        Action::Command(PageCommand::SelectSchedule(1)),
        Some(SCHEDULE_NEXT_FOCUS),
        can_switch,
    );
    let position_bounds = screen_rect(
        context.viewport,
        measured.schedule_position,
        context.scroll_offset,
    );
    let position = schedule_position_text(selected.as_ref().map(|(index, _)| *index), total);
    canvas.text_small(
        &charts::fit_text(&position, width(position_bounds), TYPE_SMALL),
        position_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.schedule_add,
        Icon::Plus,
        "Add schedule",
        ButtonKind::Primary,
        Action::Command(PageCommand::AddSchedule),
        Some(SCHEDULE_ADD_FOCUS),
        true,
    );
    draw_command_button_icon(
        canvas,
        context,
        measured.schedule_remove,
        Icon::Trash,
        "Remove schedule",
        ButtonKind::Danger,
        Action::Command(PageCommand::RemoveSelectedSchedule),
        Some(SCHEDULE_REMOVE_FOCUS),
        selected.is_some(),
    );
    if let Some(message_bounds) = measured.schedule_message {
        let bounds = screen_rect(context.viewport, message_bounds, context.scroll_offset);
        let message = "Add a schedule to choose operations, trigger, cooldown and protection.";
        canvas.text_caption(
            &charts::fit_text(message, width(bounds), TYPE_CAPTION),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let Some((_, selected)) = selected else {
        return;
    };

    if let Some(row) = &measured.schedule_enabled_row {
        let detail = schedule_trigger_summary(selected.trigger, selected.cooldown_minutes);
        draw_toggle_row(
            canvas,
            context,
            row,
            "Enabled",
            &detail,
            selected.enabled,
            Action::Command(PageCommand::ToggleSelectedSchedule),
            SCHEDULE_ENABLED_FOCUS,
            true,
        );
    }

    if let (Some(label_bounds), Some(field_bounds)) =
        (measured.schedule_name_label, measured.schedule_name_field)
    {
        let label = screen_rect(context.viewport, label_bounds, context.scroll_offset);
        canvas.text_small("Schedule name", label, brush_ref(&canvas.brushes.muted));
        let field = screen_rect(context.viewport, field_bounds, context.scroll_offset);
        let editing = context.shell.schedule_name_editing();
        let draft = context.shell.schedule_name_draft();
        let empty = draft.as_deref().unwrap_or(&selected.name).trim().is_empty();
        let mut shown = draft.unwrap_or_else(|| selected.name.clone());
        if editing {
            let caret = context.shell.schedule_name_caret().min(shown.len());
            let caret = if shown.is_char_boundary(caret) {
                caret
            } else {
                shown.len()
            };
            shown.insert(caret, '|');
        }
        if shown.is_empty() {
            shown = "Name this schedule".to_string();
        }
        canvas.fill_round(field, RADIUS_CONTROL, brush_ref(&canvas.brushes.card_alt));
        let border = if editing {
            brush_ref(&canvas.brushes.accent)
        } else if context.hover == Some(Action::Command(PageCommand::BeginScheduleNameEdit)) {
            brush_ref(&canvas.brushes.border_strong)
        } else {
            brush_ref(&canvas.brushes.border)
        };
        canvas.stroke_round(
            field,
            RADIUS_CONTROL,
            border,
            if editing { 2.0 } else { 1.0 },
        );
        let text_bounds = rect(
            field.left + SPACE_3,
            field.top + SPACE_2,
            (field.right - SPACE_3).max(field.left),
            (field.bottom - SPACE_2).max(field.top),
        );
        canvas.text_small(
            &charts::fit_text(&shown, width(text_bounds), TYPE_SMALL),
            text_bounds,
            brush_ref(if empty && !editing {
                &canvas.brushes.muted
            } else {
                &canvas.brushes.ink
            }),
        );
        if context.focused == Some(SCHEDULE_NAME_FOCUS) {
            canvas.focus_ring(field, RADIUS_CONTROL);
        }
    }

    if let Some(validation_bounds) = measured.schedule_validation {
        let bounds = screen_rect(context.viewport, validation_bounds, context.scroll_offset);
        let draft = context.shell.schedule_name_draft();
        match schedule_validation_message(&selected, draft.as_deref()) {
            Some(message) => {
                let text = format!("Not ready: {message}");
                canvas.text_caption(
                    &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                    bounds,
                    brush_ref(&canvas.brushes.amber),
                );
            }
            None => {
                canvas.text_caption(
                    &charts::fit_text(
                        "Schedule is valid and ready when enabled.",
                        width(bounds),
                        TYPE_CAPTION,
                    ),
                    bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }

    if let Some(row) = &measured.schedule_trigger_row {
        let label = screen_rect(context.viewport, row.label, context.scroll_offset);
        canvas.text_small("Trigger type", label, brush_ref(&canvas.brushes.muted));
        let control = screen_rect(context.viewport, row.control, context.scroll_offset);
        let hovered = (0..SCHEDULE_TRIGGER_LABELS.len()).find(|index| {
            context.hover
                == Some(Action::Command(PageCommand::SetScheduleTriggerKind(
                    *index == 0,
                )))
        });
        let trigger_index = schedule_trigger_index(selected.trigger);
        let pill = context.motion.control_spring(
            "settings-schedule-trigger",
            trigger_index as f32,
            context.now_ms,
        );
        canvas.segmented(
            control,
            &SCHEDULE_TRIGGER_LABELS,
            trigger_index,
            Some(pill),
            hovered,
        );
        if context
            .focused
            .is_some_and(|id| SCHEDULE_TRIGGER_FOCUS.contains(&id))
        {
            canvas.focus_ring(control, RADIUS_CONTROL);
        }
    }

    if let Some(row) = &measured.schedule_time_row {
        let label = screen_rect(context.viewport, row.label, context.scroll_offset);
        canvas.text_small("Time trigger", label, brush_ref(&canvas.brushes.muted));
        let control = screen_rect(context.viewport, row.control, context.scroll_offset);
        let hovered = (0..SCHEDULE_TIME_LABELS.len()).find(|index| {
            context.hover
                == Some(Action::Command(PageCommand::SetSelectedScheduleTrigger(
                    *index as u8,
                )))
        });
        let time_index = schedule_time_index(selected.trigger);
        let pill = context.motion.control_spring(
            "settings-schedule-time-mode",
            time_index as f32,
            context.now_ms,
        );
        canvas.segmented(
            control,
            &SCHEDULE_TIME_LABELS,
            time_index,
            Some(pill),
            hovered,
        );
        if context
            .focused
            .is_some_and(|id| SCHEDULE_TIME_FOCUS.contains(&id))
        {
            canvas.focus_ring(control, RADIUS_CONTROL);
        }
    }

    if let Some(row) = &measured.schedule_value_row {
        let (label, value) = match selected.trigger {
            ScheduleTrigger::Interval { minutes } => ("Run every", format!("{minutes} min")),
            ScheduleTrigger::LowMemory { threshold_percent } => {
                ("Memory threshold", format!("{threshold_percent:.0}%"))
            }
            ScheduleTrigger::SignIn => ("Trigger value", "Not needed".to_string()),
        };
        draw_adjust_row(
            canvas,
            context,
            row,
            label,
            &value,
            Action::Command(PageCommand::AdjustScheduleTriggerValue(-5)),
            Action::Command(PageCommand::AdjustScheduleTriggerValue(5)),
            SCHEDULE_VALUE_MINUS_FOCUS,
            SCHEDULE_VALUE_PLUS_FOCUS,
        );
    }

    if let Some(help_bounds) = measured.schedule_help {
        let bounds = screen_rect(context.viewport, help_bounds, context.scroll_offset);
        canvas.text_caption(
            &charts::fit_text(
                &schedule_trigger_help(selected.trigger),
                width(bounds),
                TYPE_CAPTION,
            ),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }

    if let Some(row) = &measured.schedule_cooldown_row {
        draw_adjust_row(
            canvas,
            context,
            row,
            "Cooldown",
            &format!("{} min", selected.cooldown_minutes),
            Action::Command(PageCommand::AdjustScheduleCooldown(-5)),
            Action::Command(PageCommand::AdjustScheduleCooldown(5)),
            SCHEDULE_COOLDOWN_MINUS_FOCUS,
            SCHEDULE_COOLDOWN_PLUS_FOCUS,
        );
    }

    if let Some(label) = measured.schedule_operations_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_small("Operations", bounds, brush_ref(&canvas.brushes.ink));
    }
    for (index, row) in measured.schedule_operation_rows.iter().enumerate() {
        let Some(operation) = MemoryOperation::ALL.get(index).copied() else {
            continue;
        };
        let included = selected.operations.contains(&operation);
        let label = MemoryOperationCatalog::get_info(operation).display_name;
        draw_toggle_row(
            canvas,
            context,
            row,
            label,
            if included {
                "Included in this schedule."
            } else {
                "Not included."
            },
            included,
            Action::Command(PageCommand::ToggleScheduleOperation(index)),
            SCHEDULE_OP_FOCUS[index],
            true,
        );
    }

    if let Some(label) = measured.schedule_protected_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_small(
            "Protected processes for this schedule",
            bounds,
            brush_ref(&canvas.brushes.ink),
        );
    }
    for (index, row) in measured.schedule_protected_rows.iter().enumerate() {
        let Some(candidate) = PROTECTED_PROCESS_CANDIDATES.get(index) else {
            continue;
        };
        let protected = selected
            .protected_process_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(candidate));
        let label = format!("Protect {candidate}");
        draw_toggle_row(
            canvas,
            context,
            row,
            &label,
            "Skipped by this schedule.",
            protected,
            Action::Command(PageCommand::ToggleScheduleProtected(index)),
            SCHEDULE_PROTECTED_FOCUS[index],
            true,
        );
    }
}

fn draw_alert_card(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &SettingsLayout) {
    let card = screen_rect(context.viewport, layout.alert_card, context.scroll_offset);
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
    draw_page_heading(canvas, context);

    draw_alert_card(canvas, context, &measured);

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
            draw_card_title(canvas, Icon::Palette, title, "Appearance");
            let subtitle = screen_rect(
                context.viewport,
                measured.appearance_subtitle,
                context.scroll_offset,
            );
            canvas.text_caption(
                "Theme applies to the whole app.",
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
        },
    );

    with_card_entrance(canvas, context, 1, measured.rail_card, |canvas, context| {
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
        draw_rail_size_slider(
            canvas,
            context,
            &measured.rail_size_row,
            settings.rail_size_dip,
            RAIL_SIZE_FOCUS,
        );
        draw_update_latency_row(
            canvas,
            context,
            &measured.update_latency_row,
            settings.update_latency_ms,
        );
        draw_rail_preview(
            canvas,
            context,
            &measured,
            settings.rail_enabled,
            settings.rail_edge,
            settings.rail_size_dip,
        );
        draw_update_latency_menu(
            canvas,
            context,
            &measured.update_latency_row,
            settings.update_latency_ms,
        );
    });

    with_card_entrance(
        canvas,
        context,
        2,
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
            draw_card_title(canvas, Icon::Bell, title, "Health alerts");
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
        },
    );

    with_card_entrance(
        canvas,
        context,
        3,
        measured.schedule_card,
        |canvas, context| {
            draw_schedule_card(canvas, context, &measured);
        },
    );

    with_card_entrance(canvas, context, 4, measured.data_card, |canvas, context| {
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
            "Import legacy selection",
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
            "Copy diagnostics",
            ButtonKind::Secondary,
            Action::Command(PageCommand::CopyDiagnostics),
            Some(COPY_FOCUS),
            true,
        );
        let history_bounds = screen_rect(
            context.viewport,
            measured.history_note,
            context.scroll_offset,
        );
        let metric_count = context.history.metric_names().len();
        let history_text = if metric_count == 0 {
            "Metric history is empty.".to_string()
        } else if context.history.is_persistent() {
            format!("Metric history: {metric_count} metrics stored locally.")
        } else {
            format!("Metric history: {metric_count} metrics in memory only (diagnostic).")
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
        5,
        measured.about_card,
        |canvas, context| {
            let card = screen_rect(context.viewport, measured.about_card, context.scroll_offset);
            canvas.card(card);
            let title = screen_rect(
                context.viewport,
                measured.about_title,
                context.scroll_offset,
            );
            draw_card_title(canvas, Icon::Info, title, "About");
            let version_bounds = screen_rect(
                context.viewport,
                measured.about_version,
                context.scroll_offset,
            );
            canvas.text_small(
                &format!("Norlith Cleaner version {}", env!("CARGO_PKG_VERSION")),
                version_bounds,
                brush_ref(&canvas.brushes.ink),
            );
            let note_bounds =
                screen_rect(context.viewport, measured.about_note, context.scroll_offset);
            let note = if context.shell.diagnostic {
                "Diagnostic build: settings changes stay in memory."
            } else {
                "Settings are saved locally on this PC."
            };
            canvas.text_caption(
                &charts::fit_text(note, width(note_bounds), TYPE_CAPTION),
                note_bounds,
                brush_ref(&canvas.brushes.muted),
            );
            for (bounds, text) in measured.about_lines.iter().zip(ABOUT_GUIDE_LINES) {
                let line_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
                canvas.text_caption(
                    &charts::fit_text(text, width(line_bounds), TYPE_CAPTION),
                    line_bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        },
    );

    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_layout_stacks_cards_and_keeps_rows_inside() {
        let layout = layout_for(720.0);
        assert!(layout.alert_card.bottom <= layout.appearance_card.top);
        assert!(layout.appearance_card.bottom <= layout.rail_card.top);
        assert!(layout.rail_card.bottom <= layout.alerts_card.top);
        assert!(layout.alerts_card.bottom <= layout.schedule_card.top);
        assert!(layout.schedule_card.bottom <= layout.data_card.top);
        assert!(layout.data_card.bottom <= layout.about_card.top);
        assert!(layout.content_height > layout.about_card.bottom);
        assert_eq!(layout.threshold_rows.len(), 4);
        assert_eq!(layout.protected_rows.len(), 3);
        assert_eq!(layout.data_buttons.len(), 3);
        for row in &layout.protected_rows {
            assert!(row.row.bottom <= layout.data_card.bottom);
            assert!(row.toggle.right <= row.row.right + 1e-3);
        }
        assert!(layout.alert_ack.right <= 720.0 + 1e-3);
        assert!(layout.rail_preview.bottom <= layout.rail_card.bottom);
        assert!(layout.rail_preview_note.bottom <= layout.rail_card.bottom);
        let enabled = layout.schedule_enabled_row.expect("enabled row");
        assert!(enabled.row.bottom <= layout.schedule_card.bottom);
        let name_field = layout.schedule_name_field.expect("name field");
        assert!(name_field.bottom <= layout.schedule_card.bottom);
        assert!(layout.schedule_value_row.is_some());
        for row in layout
            .schedule_operation_rows
            .iter()
            .chain(layout.schedule_protected_rows.iter())
        {
            assert!(row.row.right <= layout.schedule_card.right + 1e-3);
            assert!(row.row.bottom <= layout.schedule_card.bottom);
        }
    }

    #[test]
    fn schedule_editor_layout_matches_selection_and_trigger() {
        let empty = layout_with_schedule(720.0, false, None);
        assert!(empty.schedule_message.is_some());
        assert!(empty.schedule_enabled_row.is_none());
        assert!(empty.schedule_name_field.is_none());
        assert!(empty.schedule_trigger_row.is_none());
        assert!(empty.schedule_value_row.is_none());
        assert!(empty.schedule_cooldown_row.is_none());
        assert!(empty.schedule_card.bottom <= empty.data_card.top);

        let sign_in = layout_with_schedule(720.0, true, Some(ScheduleTrigger::SignIn));
        assert!(sign_in.schedule_value_row.is_none());
        assert!(sign_in.schedule_time_row.is_some());
        assert!(sign_in.schedule_message.is_none());
        assert!(sign_in.schedule_enabled_row.is_some());

        let interval =
            layout_with_schedule(720.0, true, Some(ScheduleTrigger::Interval { minutes: 60 }));
        assert!(interval.schedule_time_row.is_some());
        assert!(interval.schedule_value_row.is_some());
        assert!(interval.schedule_card.bottom <= interval.data_card.top);
        assert!(interval.content_height > sign_in.content_height);

        let low = layout_with_schedule(
            720.0,
            true,
            Some(ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            }),
        );
        assert!(low.schedule_time_row.is_none());
        assert!(low.schedule_value_row.is_some());
        assert!(low.schedule_help.is_some());
    }

    #[test]
    fn schedule_labels_and_validation_are_honest() {
        assert_eq!(schedule_trigger_index(ScheduleTrigger::SignIn), 1);
        assert_eq!(
            schedule_trigger_index(ScheduleTrigger::Interval { minutes: 60 }),
            1
        );
        assert_eq!(
            schedule_trigger_index(ScheduleTrigger::LowMemory {
                threshold_percent: 85.0,
            }),
            0
        );
        assert_eq!(schedule_time_index(ScheduleTrigger::SignIn), 0);
        assert_eq!(
            schedule_time_index(ScheduleTrigger::Interval { minutes: 60 }),
            1
        );
        assert!(schedule_trigger_help(ScheduleTrigger::LowMemory {
            threshold_percent: 85.0
        })
        .contains("85%"));
        assert_eq!(schedule_position_text(None, 0), "No schedules yet");
        assert_eq!(schedule_position_text(Some(1), 3), "Schedule 2 of 3");
        let summary = schedule_trigger_summary(ScheduleTrigger::Interval { minutes: 60 }, 15);
        assert!(summary.contains("Every 60 min"));
        assert!(summary.contains("15 min cooldown"));
        let schedule = CleanupSchedule::new(
            "sched-1",
            "Morning",
            ScheduleTrigger::Interval { minutes: 60 },
            vec![MemoryOperation::LowPriorityStandbyList],
        );
        assert!(schedule_validation_message(&schedule, None).is_none());
        let blank = schedule_validation_message(&schedule, Some("   "));
        assert!(blank.is_some());
        assert!(blank.unwrap_or_default().contains("name"));
        let mut without_operations = schedule.clone();
        without_operations.operations.clear();
        assert!(schedule_validation_message(&without_operations, None).is_some());
    }

    #[test]
    fn settings_layout_stacks_ack_and_buttons_when_narrow() {
        let layout = layout_for(300.0);
        assert!(layout.alert_ack.top > layout.alert_detail.bottom);
        assert!(layout.data_buttons[0].bottom < layout.data_buttons[1].top);
        assert!(layout.data_buttons[1].bottom < layout.data_buttons[2].top);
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
        for row in layout
            .schedule_operation_rows
            .iter()
            .chain(layout.schedule_protected_rows.iter())
        {
            assert!(row.row.left >= 0.0);
            assert!(row.row.right <= 300.0 + 1e-3);
            assert!(row.row.bottom <= layout.schedule_card.bottom);
        }
        for bounds in [
            layout.schedule_prev,
            layout.schedule_next,
            layout.schedule_add,
            layout.schedule_remove,
        ] {
            assert!(bounds.left >= 0.0);
            assert!(bounds.right <= 300.0 + 1e-3);
        }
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
            assert!(layout.data_card.bottom <= layout.about_card.top);
            assert!(layout.content_height > layout.about_card.bottom);
        }
    }

    #[test]
    fn rail_preview_geometry_matches_approved_proportions_and_saved_edge() {
        let frame = rect(16.0, 100.0, 776.0, 400.0);
        let left = rail_preview_geometry(frame, 51, RailEdge::Left);
        let right = rail_preview_geometry(frame, 51, RailEdge::Right);
        let small = rail_preview_geometry(frame, 34, RailEdge::Left);
        let large = rail_preview_geometry(frame, 68, RailEdge::Left);
        assert!(width(small.slab) < width(left.slab));
        assert!(width(left.slab) < width(large.slab));
        let ratio = height(left.slab) / width(left.slab);
        assert!((ratio - SLAB_HEIGHT_DIP / SLAB_WIDTH_DIP).abs() < 0.05);
        let disc_ratio =
            width(left.music_disc) / width(left.slab) - DISC_DIAMETER_DIP / SLAB_WIDTH_DIP;
        assert!(disc_ratio.abs() < 0.02);
        assert!(left.music_disc.top > left.slab.bottom);
        assert!(left.settings_disc.top > left.music_disc.bottom);
        let expected_music_left =
            left.slab.left + (width(left.slab) - width(left.music_disc)) * 0.5;
        assert!((left.music_disc.left - expected_music_left).abs() < 1e-3);
        assert!(left.slab.left >= frame.left);
        assert!(right.slab.right <= frame.right);
        assert!((left.slab.top - right.slab.top).abs() < 1e-3);
        assert!(left.slab.top >= frame.top);
        assert!(left.settings_disc.bottom <= frame.bottom);
        for (cx, cy) in left.ring_centres {
            assert!(cx > left.slab.left && cx < left.slab.right);
            assert!(cy > left.slab.top && cy < left.slab.bottom);
        }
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
    fn rail_preview_reveal_shift_lands_on_real_gap_and_never_leaves_frame() {
        let frame = rect(0.0, 0.0, 360.0, 140.0);
        for edge in [RailEdge::Left, RailEdge::Right] {
            let geometry = rail_preview_geometry(frame, 34, edge);
            let settled = rail_preview_reveal_shift(frame, edge, &geometry, 1.0);
            assert!(settled.abs() < 1e-4);
            let start = rail_preview_reveal_shift(frame, edge, &geometry, 0.0);
            let gap = match edge {
                RailEdge::Left => geometry.slab.left - frame.left,
                RailEdge::Right => frame.right - geometry.slab.right,
            };
            assert!(start > 0.0);
            assert!((start - gap).abs() < 1e-4);
            let clamped = rail_preview_reveal_shift(frame, edge, &geometry, 2.0);
            assert!(clamped.abs() < 1e-4);
        }
    }

    #[test]
    fn theme_order_and_edge_order_are_stable() {
        assert_eq!(theme_index(AppTheme::Light), 0);
        assert_eq!(theme_index(AppTheme::Dark), 1);
        assert_eq!(theme_index(AppTheme::Amoled), 2);
        assert_eq!(theme_index(AppTheme::System), 3);
        assert_eq!(THEME_LABELS[2], "AMOLED");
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
    }
}
