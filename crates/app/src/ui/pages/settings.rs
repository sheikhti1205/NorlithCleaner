//! Settings page: theme, startup, rail, health alerts, protected processes,
//! maintenance actions and an honest About section.

use norlith_core::rail::{
    EDGE_GAP_DIP, FIRST_RING_DIP, RING_COUNT, RING_PITCH_DIP, RING_RADIUS_DIP, RING_STROKE_DIP,
    SLAB_CORNER_DIP, SLAB_HEIGHT_DIP, SLAB_WIDTH_DIP,
};
use norlith_core::settings::{AppTheme, RailEdge, RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::state::{
    next_rail_size, quiet_window_preset_index, AlertField, AutoStart, PageCommand,
    PROTECTED_PROCESS_CANDIDATES, QUIET_WINDOW_PRESET_LABELS, RAIL_SIZE_STEPS,
};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::motion;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, segment_rect, width, ButtonKind, Canvas};

use super::{
    add_hit, alert_detail, alert_summary, button_visual, clip_rect, command_hit,
    draw_command_button, draw_page_heading, page_header_layout, screen_rect, Action, HitRegion,
    PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const THEMES: [AppTheme; 4] = [
    AppTheme::Light,
    AppTheme::Dark,
    AppTheme::Amoled,
    AppTheme::System,
];
const THEME_LABELS: [&str; 4] = ["Light", "Dark", "AMOLED", "System"];
const EDGE_LABELS: [&str; 2] = ["Left", "Right"];
const PROTECTED_LABELS: [&str; 3] = [
    "Protect explorer.exe",
    "Protect csrss.exe",
    "Protect dwm.exe",
];

const THEME_FOCUS: FocusId = FocusId::new("settings-theme");
const START_FOCUS: FocusId = FocusId::new("settings-start-with-windows");
const TRAY_FOCUS: FocusId = FocusId::new("settings-close-to-tray");
const RAIL_FOCUS: FocusId = FocusId::new("settings-rail");
const RAIL_EDGE_FOCUS: FocusId = FocusId::new("settings-rail-edge");
const RAIL_SIZE_FOCUS: FocusId = FocusId::new("settings-rail-size");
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

const TOGGLE_ROW_HEIGHT: f32 = 56.0;
const SEGMENT_ROW_HEIGHT: f32 = 64.0;
const ADJUST_ROW_HEIGHT: f32 = 48.0;
const BUTTON_HEIGHT: f32 = 36.0;
const RAIL_PREVIEW_HEIGHT: f32 = 140.0;

/// Content-space shape preview of the edge rail at one size and side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RailPreviewGeometry {
    slab: D2D_RECT_F,
    corner_radius: f32,
    ring_centres: [(f32, f32); RING_COUNT],
    ring_radius: f32,
    ring_stroke: f32,
}

fn rail_preview_geometry(
    frame: D2D_RECT_F,
    rail_size_dip: u32,
    edge: RailEdge,
) -> RailPreviewGeometry {
    let rail_scale =
        rail_size_dip.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP) as f32 / SLAB_WIDTH_DIP;
    let frame_height = height(frame).max(0.0);
    let fit = if frame_height > 0.0 {
        frame_height / (SLAB_HEIGHT_DIP + EDGE_GAP_DIP * 2.0)
    } else {
        0.0
    };
    let scale = fit * rail_scale;
    let slab_width = SLAB_WIDTH_DIP * scale;
    let slab_height = SLAB_HEIGHT_DIP * scale;
    let edge_gap = EDGE_GAP_DIP * scale;
    let slab_left = match edge {
        RailEdge::Left => frame.left + edge_gap,
        RailEdge::Right => frame.right - edge_gap - slab_width,
    };
    let slab_top = frame.top + (frame_height - slab_height) / 2.0;
    let slab = rect(
        slab_left,
        slab_top,
        slab_left + slab_width,
        slab_top + slab_height,
    );
    let ring_x = slab_left + slab_width / 2.0;
    let mut ring_centres = [(0.0, 0.0); RING_COUNT];
    for (index, centre) in ring_centres.iter_mut().enumerate() {
        *centre = (
            ring_x,
            slab_top + (FIRST_RING_DIP + RING_PITCH_DIP * index as f32) * scale,
        );
    }
    RailPreviewGeometry {
        slab,
        corner_radius: SLAB_CORNER_DIP * scale,
        ring_centres,
        ring_radius: RING_RADIUS_DIP * scale,
        ring_stroke: RING_STROKE_DIP * scale,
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
        "Preview only. Changes apply when saved to the live rail.".to_string()
    } else {
        "Edge rail is currently off. Preview only; changes apply when saved.".to_string()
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
    pub start_row: ToggleRowLayout,
    pub tray_row: ToggleRowLayout,
    pub rail_card: D2D_RECT_F,
    pub rail_title: D2D_RECT_F,
    pub rail_subtitle: D2D_RECT_F,
    pub rail_enabled_row: ToggleRowLayout,
    pub rail_edge_row: SegmentRowLayout,
    pub rail_size_row: AdjustRowLayout,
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
    pub about_stub_updates: D2D_RECT_F,
    pub about_stub_cloud: D2D_RECT_F,
    pub content_height: f32,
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
    }
}

/// Lays out the Settings page for a content width.
pub fn layout_for(width: f32) -> SettingsLayout {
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
            (inner_right - 152.0).max(inner_left),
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
    let rail_size_row = adjust_row(row_y, inner_left, inner_right);
    row_y += ADJUST_ROW_HEIGHT;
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
    let about_stub_updates = rect(inner_left, y + 88.0, inner_right, y + 104.0);
    let about_stub_cloud = rect(inner_left, y + 108.0, inner_right, y + 124.0);
    let about_card = rect(0.0, y, width, y + 138.0);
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
        start_row,
        tray_row,
        rail_card,
        rail_title,
        rail_subtitle,
        rail_enabled_row,
        rail_edge_row,
        rail_size_row,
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
        about_stub_updates,
        about_stub_cloud,
        content_height,
    }
}

/// Measures the Settings page.
pub fn layout(context: &PageContext<'_>) -> SettingsLayout {
    layout_for(context.content_width)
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
    canvas.segmented(control_bounds, labels, selected, None, hovered);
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
    canvas.toggle(toggle_bounds, on, if on { 1.0 } else { 0.0 }, focused);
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
    canvas.button(
        minus_bounds,
        "-",
        ButtonKind::Ghost,
        button_visual(context, minus_action, Some(minus_focus), true),
    );
    let plus_bounds = screen_rect(context.viewport, row.plus, context.scroll_offset);
    canvas.button(
        plus_bounds,
        "+",
        ButtonKind::Ghost,
        button_visual(context, plus_action, Some(plus_focus), true),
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
        geometry.slab.left += dx;
        geometry.slab.right += dx;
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
            let ring_brush = if suppressed {
                brush_ref(&canvas.brushes.muted)
            } else {
                brush_ref(&canvas.brushes.accent)
            };
            for (cx, cy) in geometry.ring_centres {
                canvas.stroke_circle(
                    cx,
                    cy,
                    geometry.ring_radius,
                    ring_brush,
                    geometry.ring_stroke,
                );
            }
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

fn draw_alert_card(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &SettingsLayout) {
    let card = screen_rect(context.viewport, layout.alert_card, context.scroll_offset);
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
        canvas.chip(chip_bounds, &label, tone);
    }
    let detail_bounds = screen_rect(context.viewport, layout.alert_detail, context.scroll_offset);
    let detail = alert_detail(&status);
    canvas.text_caption(
        &charts::fit_text(&detail, width(detail_bounds), TYPE_CAPTION),
        detail_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    draw_command_button(
        canvas,
        context,
        layout.alert_ack,
        "Acknowledge alerts",
        ButtonKind::Secondary,
        Action::Command(PageCommand::AcknowledgeAlerts),
        Some(ACK_FOCUS),
        !status.active.is_empty(),
    );
}

/// Paints the Settings page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    let settings = context.shell.current_settings();
    let health = &settings.health_alerts;
    draw_page_heading(canvas, context);

    draw_alert_card(canvas, context, &measured);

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
    canvas.text_section("Appearance", title, brush_ref(&canvas.brushes.ink));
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
    let hovered_theme = THEMES
        .iter()
        .position(|theme| context.hover == Some(Action::Command(PageCommand::SetTheme(*theme))));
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

    let card = screen_rect(context.viewport, measured.rail_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(context.viewport, measured.rail_title, context.scroll_offset);
    canvas.text_section("Edge rail", title, brush_ref(&canvas.brushes.ink));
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
    draw_adjust_row(
        canvas,
        context,
        &measured.rail_size_row,
        "Rail size",
        &format!("{} DIP", settings.rail_size_dip),
        Action::Command(PageCommand::SetRailSize(previous_rail_size(
            settings.rail_size_dip,
        ))),
        Action::Command(PageCommand::SetRailSize(next_rail_size(
            settings.rail_size_dip,
        ))),
        RAIL_SIZE_FOCUS,
        RAIL_SIZE_FOCUS,
    );
    draw_rail_preview(
        canvas,
        context,
        &measured,
        settings.rail_enabled,
        settings.rail_edge,
        settings.rail_size_dip,
    );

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
    canvas.text_section("Health alerts", title, brush_ref(&canvas.brushes.ink));
    let subtitle = screen_rect(
        context.viewport,
        measured.alerts_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Only real live readings trigger alerts; changes save immediately.",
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

    let card = screen_rect(context.viewport, measured.data_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(context.viewport, measured.data_title, context.scroll_offset);
    canvas.text_section("Data & maintenance", title, brush_ref(&canvas.brushes.ink));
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
    draw_command_button(
        canvas,
        context,
        measured.data_buttons[0],
        "Clear metric history",
        ButtonKind::Danger,
        Action::Command(PageCommand::ClearHistory),
        Some(CLEAR_HISTORY_FOCUS),
        clear_history_enabled,
    );
    let import_ready = import_enabled(context);
    draw_command_button(
        canvas,
        context,
        measured.data_buttons[1],
        "Import legacy selection",
        ButtonKind::Secondary,
        Action::Command(PageCommand::ImportLegacy),
        Some(IMPORT_FOCUS),
        import_ready,
    );
    draw_command_button(
        canvas,
        context,
        measured.data_buttons[2],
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

    let card = screen_rect(context.viewport, measured.about_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        measured.about_title,
        context.scroll_offset,
    );
    canvas.text_section("About", title, brush_ref(&canvas.brushes.ink));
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
    let note_bounds = screen_rect(context.viewport, measured.about_note, context.scroll_offset);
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
    for (bounds, text) in [
        (
            measured.about_stub_updates,
            "Automatic updates: Not built yet.",
        ),
        (measured.about_stub_cloud, "Cloud sync: Not built yet."),
    ] {
        let stub_bounds = screen_rect(context.viewport, bounds, context.scroll_offset);
        canvas.text_caption(
            &charts::fit_text(text, width(stub_bounds), TYPE_CAPTION),
            stub_bounds,
            brush_ref(&canvas.brushes.amber),
        );
    }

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
        assert!(layout.alerts_card.bottom <= layout.data_card.top);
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
    }

    #[test]
    fn rail_preview_fits_card_width_and_stays_compact() {
        for page_width in [760.0_f32, 480.0, 300.0, 200.0] {
            let layout = layout_for(page_width);
            let preview = layout.rail_preview;
            assert!(preview.left >= 0.0);
            assert!(preview.right <= page_width + 1e-3);
            assert!(height(preview) >= 120.0);
            assert!(height(preview) <= 160.0);
            assert!(layout.rail_preview_heading.bottom <= preview.top);
            assert!(preview.bottom <= layout.rail_preview_note.top);
            assert!(layout.rail_preview_note.bottom <= layout.rail_card.bottom);
            assert!(layout.rail_card.bottom <= layout.alerts_card.top);
            assert!(layout.data_card.bottom <= layout.about_card.top);
            assert!(layout.content_height > layout.about_card.bottom);
        }
    }

    #[test]
    fn rail_preview_geometry_uses_real_proportions_and_saved_edge() {
        let frame = rect(16.0, 100.0, 776.0, 240.0);
        let expected_scale =
            height(frame) / (SLAB_HEIGHT_DIP + EDGE_GAP_DIP * 2.0) * 51.0 / SLAB_WIDTH_DIP;
        let left = rail_preview_geometry(frame, 51, RailEdge::Left);
        let right = rail_preview_geometry(frame, 51, RailEdge::Right);
        assert!((width(left.slab) - SLAB_WIDTH_DIP * expected_scale).abs() < 1e-3);
        assert!((height(left.slab) - SLAB_HEIGHT_DIP * expected_scale).abs() < 1e-3);
        assert!((left.corner_radius - SLAB_CORNER_DIP * expected_scale).abs() < 1e-3);
        assert!((left.slab.left - (frame.left + EDGE_GAP_DIP * expected_scale)).abs() < 1e-3);
        assert!((frame.right - right.slab.right - EDGE_GAP_DIP * expected_scale).abs() < 1e-3);
        assert!((left.slab.top - right.slab.top).abs() < 1e-3);
        assert!(left.slab.top >= frame.top);
        assert!(left.slab.bottom <= frame.bottom);
        for (cx, cy) in left.ring_centres {
            assert!(cx > left.slab.left && cx < left.slab.right);
            assert!(cy > left.slab.top && cy < left.slab.bottom);
        }
        let small = rail_preview_geometry(frame, 34, RailEdge::Left);
        assert!(width(small.slab) < width(left.slab));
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
        let disabled = rail_preview_note_text(false, false);
        assert!(disabled.contains("Preview"));
        assert!(disabled.to_ascii_lowercase().contains("off"));
        let suppressed = rail_preview_note_text(true, true);
        assert!(suppressed.contains("Preview"));
        assert!(suppressed.to_ascii_lowercase().contains("suppressed"));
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
