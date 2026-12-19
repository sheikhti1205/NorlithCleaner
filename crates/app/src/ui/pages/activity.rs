//! Activity page: recorded cleanup runs, schedule builder and local export.

use norlith_core::metrics::Range;
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::activity_store::ActivityRecord;
use crate::state::PageCommand;
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::tokens::{
    RADIUS_CONTROL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, height, rect, segment_rect, width, ButtonKind, Canvas, ChipTone,
};

use super::{
    add_hit, clip_rect, command_hit, draw_card_title, draw_command_button_icon, draw_message,
    draw_page_heading, page_header_layout, paint_button_feedback_icon, screen_rect,
    with_card_entrance, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const RANGE_FOCUS: FocusId = FocusId::new("page-activity-range");
const ADD_SCHEDULE_FOCUS: FocusId = FocusId::new("activity-add-schedule");
const EXPORT_CSV_FOCUS: FocusId = FocusId::new("activity-export-csv");
const EXPORT_JSON_FOCUS: FocusId = FocusId::new("activity-export-json");
const CLEAR_FOCUS: FocusId = FocusId::new("activity-clear");

const RECORD_ROW_HEIGHT: f32 = 56.0;
const RECORD_MESSAGE_HEIGHT: f32 = 48.0;
const NOTE_HEIGHT: f32 = 36.0;
const EXPORT_BUTTON_HEIGHT: f32 = 36.0;
const SCHEDULE_ROW_HEIGHT: f32 = 112.0;
const SCHEDULE_MESSAGE_HEIGHT: f32 = 48.0;

/// Measured content-space geometry of the Activity page.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityLayout {
    pub header: D2D_RECT_F,
    pub history_card: D2D_RECT_F,
    pub history_title: D2D_RECT_F,
    pub history_subtitle: D2D_RECT_F,
    pub history_note: Option<D2D_RECT_F>,
    pub record_rows: Vec<D2D_RECT_F>,
    pub history_message: Option<D2D_RECT_F>,
    pub export_card: D2D_RECT_F,
    pub export_title: D2D_RECT_F,
    pub export_subtitle: D2D_RECT_F,
    pub range_label: D2D_RECT_F,
    pub range_control: D2D_RECT_F,
    pub export_buttons: Vec<D2D_RECT_F>,
    pub export_note: Option<D2D_RECT_F>,
    pub schedules_card: D2D_RECT_F,
    pub schedules_title: D2D_RECT_F,
    pub schedules_subtitle: D2D_RECT_F,
    pub add_schedule: D2D_RECT_F,
    pub schedule_rows: Vec<D2D_RECT_F>,
    pub schedule_message: Option<D2D_RECT_F>,
    pub content_height: f32,
}

/// Lays out the Activity page for a content width and the current row counts.
pub fn layout_for(
    width: f32,
    record_count: usize,
    schedule_count: usize,
    notice: bool,
    export_blocked: bool,
) -> ActivityLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);

    let history_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let history_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let mut body_top = y + 62.0;
    let history_note = if notice {
        let bounds = rect(inner_left, body_top, inner_right, body_top + NOTE_HEIGHT);
        body_top = bounds.bottom + SPACE_2;
        Some(bounds)
    } else {
        None
    };
    let record_rows: Vec<D2D_RECT_F> = (0..record_count)
        .map(|index| {
            let top = body_top + index as f32 * RECORD_ROW_HEIGHT;
            rect(inner_left, top, inner_right, top + RECORD_ROW_HEIGHT)
        })
        .collect();
    let history_message = if record_count == 0 {
        Some(rect(
            inner_left,
            body_top,
            inner_right,
            body_top + RECORD_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let history_body_bottom = history_message
        .map(|bounds| bounds.bottom)
        .or_else(|| record_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(body_top);
    let history_card = rect(0.0, y, width, history_body_bottom + SPACE_4);
    y = history_card.bottom + SECTION_GAP;

    let export_title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
    let export_subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
    let range_label = rect(inner_left, y + 62.0, inner_right, y + 80.0);
    let range_right = (inner_left + 360.0).min(inner_right);
    let range_control = rect(inner_left, y + 82.0, range_right, y + 114.0);
    let mut export_cursor = range_control.bottom + SPACE_2;
    let export_note = if export_blocked {
        let bounds = rect(
            inner_left,
            export_cursor,
            inner_right,
            export_cursor + NOTE_HEIGHT,
        );
        export_cursor = bounds.bottom + SPACE_2;
        Some(bounds)
    } else {
        None
    };
    let button_count = 3usize;
    let columns = if width >= 420.0 { button_count } else { 1 };
    let inner_width = (inner_right - inner_left).max(0.0);
    let mut export_buttons = Vec::with_capacity(button_count);
    if columns == 1 {
        for index in 0..button_count {
            let top = export_cursor + index as f32 * (EXPORT_BUTTON_HEIGHT + SPACE_2);
            export_buttons.push(rect(
                inner_left,
                top,
                inner_right,
                top + EXPORT_BUTTON_HEIGHT,
            ));
        }
    } else {
        let gap = SPACE_2;
        let button_width = ((inner_width - gap * 2.0) / 3.0).max(0.0);
        for index in 0..button_count {
            let left = inner_left + index as f32 * (button_width + gap);
            let right = if index + 1 == button_count {
                inner_right
            } else {
                (left + button_width).min(inner_right)
            };
            export_buttons.push(rect(
                left,
                export_cursor,
                right,
                export_cursor + EXPORT_BUTTON_HEIGHT,
            ));
        }
    }
    let export_buttons_bottom = export_buttons
        .last()
        .map(|bounds| bounds.bottom)
        .unwrap_or(export_cursor);
    let export_card = rect(0.0, y, width, export_buttons_bottom + SPACE_4);
    y = export_card.bottom + SECTION_GAP;

    let inner_width = (inner_right - inner_left).max(0.0);
    let wide_add = inner_width >= 420.0;
    let add_width = 148.0_f32.min(inner_width);
    let text_right = if wide_add {
        (inner_right - add_width - SPACE_3).max(inner_left)
    } else {
        inner_right
    };
    let schedules_title = rect(inner_left, y + 16.0, text_right, y + 38.0);
    let schedules_subtitle = rect(inner_left, y + 38.0, text_right, y + 54.0);
    let (add_schedule, rows_top) = if wide_add {
        let add = rect(
            inner_right - add_width,
            y + 16.0,
            inner_right,
            y + 16.0 + EXPORT_BUTTON_HEIGHT,
        );
        (add, y + 72.0)
    } else {
        let add = rect(
            inner_left,
            y + 60.0,
            inner_right,
            y + 60.0 + EXPORT_BUTTON_HEIGHT,
        );
        (add, add.bottom + SPACE_3)
    };
    let schedule_rows: Vec<D2D_RECT_F> = (0..schedule_count)
        .map(|index| {
            let top = rows_top + index as f32 * SCHEDULE_ROW_HEIGHT;
            rect(inner_left, top, inner_right, top + SCHEDULE_ROW_HEIGHT)
        })
        .collect();
    let schedule_message = if schedule_count == 0 {
        Some(rect(
            inner_left,
            rows_top,
            inner_right,
            rows_top + SCHEDULE_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let schedules_body_bottom = schedule_message
        .map(|bounds| bounds.bottom)
        .or_else(|| schedule_rows.last().map(|bounds| bounds.bottom))
        .unwrap_or(rows_top);
    let schedules_card = rect(0.0, y, width, schedules_body_bottom + SPACE_4);
    let content_height = schedules_card.bottom + BOTTOM_PADDING;

    ActivityLayout {
        header,
        history_card,
        history_title,
        history_subtitle,
        history_note,
        record_rows,
        history_message,
        export_card,
        export_title,
        export_subtitle,
        range_label,
        range_control,
        export_buttons,
        export_note,
        schedules_card,
        schedules_title,
        schedules_subtitle,
        add_schedule,
        schedule_rows,
        schedule_message,
        content_height,
    }
}

fn history_note_text(context: &PageContext<'_>) -> Option<String> {
    let warning = context.shell.activity_load_warning();
    let persistent = context.shell.activity_is_persistent();
    match (warning, persistent) {
        (Some(warning), true) => Some(format!("Activity file warning: {warning}")),
        (Some(warning), false) => Some(format!(
            "Memory-only activity ({warning}); runs are not saved."
        )),
        (None, false) => {
            Some("Memory-only activity: the diagnostic build does not save runs.".to_string())
        }
        (None, true) => None,
    }
}

/// Measures the Activity page from the shell's current state.
pub fn layout(context: &PageContext<'_>) -> ActivityLayout {
    let record_count = context.shell.activity_records().len();
    let schedule_count = context.shell.current_settings().schedules.len();
    layout_for(
        context.content_width,
        record_count,
        schedule_count,
        history_note_text(context).is_some(),
        false,
    )
}

fn export_action(range: Range, json: bool) -> Action {
    Action::Command(PageCommand::Export { range, json })
}

fn schedule_control_bounds(row: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F, D2D_RECT_F) {
    let inner_left = row.left + SPACE_3;
    let inner_right = (row.right - SPACE_3).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let top = row.top + 74.0;
    let bottom = (row.bottom - 6.0).max(top + 26.0);
    let gap = SPACE_2;
    let edit_width = 128.0_f32.min(inner_width * 0.36);
    let toggle_width = 108.0_f32.min(inner_width * 0.32);
    let remove_width = 104.0_f32.min(inner_width * 0.30);
    let total = edit_width + toggle_width + remove_width + gap * 2.0;
    let (edit_width, toggle_width, remove_width) = if total > inner_width {
        let scale = inner_width / total.max(1.0);
        (
            edit_width * scale,
            toggle_width * scale,
            remove_width * scale,
        )
    } else {
        (edit_width, toggle_width, remove_width)
    };
    let toggle = rect(inner_left, top, inner_left + toggle_width, bottom);
    let trigger = rect(
        (toggle.right + gap).min(inner_right),
        top,
        (toggle.right + gap + edit_width).min(inner_right),
        bottom,
    );
    let remove = rect(
        (inner_right - remove_width)
            .max(trigger.right + gap)
            .min(inner_right),
        top,
        inner_right,
        bottom,
    );
    (toggle, trigger, remove)
}

/// Interactive regions returned by the Activity page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = Vec::new();
    let range_screen = screen_rect(
        context.viewport,
        measured.range_control,
        context.scroll_offset,
    );
    for (index, range) in Range::ALL.iter().copied().enumerate() {
        if let Some(segment) = segment_rect(range_screen, index, Range::ALL.len()) {
            if let Some(bounds) = clip_rect(segment, context.viewport) {
                hits.push(HitRegion {
                    bounds,
                    action: Action::SetRange(context.page, range),
                    focus: Some(RANGE_FOCUS),
                });
            }
        }
    }
    let range = context.range();
    let export_enabled = true;
    if let Some(bounds) = measured.export_buttons.first().copied() {
        command_hit(
            &mut hits,
            context,
            bounds,
            export_action(range, false),
            Some(EXPORT_CSV_FOCUS),
            export_enabled,
        );
    }
    if let Some(bounds) = measured.export_buttons.get(1).copied() {
        command_hit(
            &mut hits,
            context,
            bounds,
            export_action(range, true),
            Some(EXPORT_JSON_FOCUS),
            export_enabled,
        );
    }
    if let Some(bounds) = measured.export_buttons.get(2).copied() {
        command_hit(
            &mut hits,
            context,
            bounds,
            Action::Command(PageCommand::ClearActivity),
            Some(CLEAR_FOCUS),
            !context.shell.activity_records().is_empty(),
        );
    }
    command_hit(
        &mut hits,
        context,
        measured.add_schedule,
        Action::Command(PageCommand::AddSchedule),
        Some(ADD_SCHEDULE_FOCUS),
        true,
    );
    let schedule_count = measured.schedule_rows.len();
    for index in 0..schedule_count {
        let row = measured.schedule_rows[index];
        let (toggle, trigger, remove) = schedule_control_bounds(row);
        add_hit(
            &mut hits,
            context,
            toggle,
            Action::Command(PageCommand::ToggleSchedule(index)),
            None,
        );
        add_hit(
            &mut hits,
            context,
            trigger,
            Action::Command(PageCommand::EditSchedule(index)),
            None,
        );
        add_hit(
            &mut hits,
            context,
            remove,
            Action::Command(PageCommand::RemoveSchedule(index)),
            None,
        );
    }
    hits
}

fn signed_bytes(change: i64) -> String {
    if change >= 0 {
        format!(
            "+{}",
            norlith_core::memory::MemoryDisplay::format_bytes(change as u64)
        )
    } else {
        format!(
            "-{}",
            norlith_core::memory::MemoryDisplay::format_bytes(change.unsigned_abs())
        )
    }
}

fn format_time_ms(ms: u64) -> String {
    let seconds = (ms / 1000) as i64;
    let year_month = charts::format_time_label(seconds, Range::Month);
    let month_day = charts::format_time_label(seconds, Range::Week);
    let time = charts::format_time_label(seconds, Range::Live);
    let year = year_month.get(0..4).unwrap_or("0000");
    if month_day.len() == 5 {
        format!("{year}-{month_day} {time} UTC")
    } else {
        format!("{year_month} {time} UTC")
    }
}

fn trigger_label(trigger: ScheduleTrigger) -> String {
    match trigger {
        ScheduleTrigger::SignIn => "Sign-in".to_string(),
        ScheduleTrigger::Interval { minutes } => format!("Every {minutes} min"),
        ScheduleTrigger::LowMemory { threshold_percent } => {
            format!("Memory >= {threshold_percent:.0}%")
        }
    }
}

fn record_status(record: &ActivityRecord) -> (&'static str, ChipTone) {
    if record.succeeded_count == 0 && record.failed_count == 0 {
        ("No ops", ChipTone::Neutral)
    } else if record.failed_count == 0 {
        ("OK", ChipTone::Success)
    } else if record.succeeded_count == 0 {
        ("Failed", ChipTone::Danger)
    } else {
        ("Partial", ChipTone::Warning)
    }
}

fn record_summary(record: &ActivityRecord) -> String {
    let total = record.succeeded_count + record.failed_count;
    format!(
        "{} of {} operations succeeded | available memory {} | {} ms",
        record.succeeded_count,
        total,
        signed_bytes(record.available_change_bytes()),
        record.elapsed_ms
    )
}

fn schedule_summary(schedule: &CleanupSchedule) -> String {
    let mut summary = format!(
        "{} | {} operations | cooldown {} min | {} protected",
        trigger_label(schedule.trigger),
        schedule.operations.len(),
        schedule.cooldown_minutes,
        schedule.protected_process_names.len()
    );
    if let Some(last_run) = schedule.last_run_ms {
        summary.push_str(" | last run ");
        summary.push_str(&format_time_ms(last_run));
    }
    summary
}

fn draw_history(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &ActivityLayout) {
    let card = screen_rect(context.viewport, layout.history_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        layout.history_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title, "Cleanup runs");
    let subtitle = screen_rect(
        context.viewport,
        layout.history_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Completed runs recorded from real cleanup reports, newest first.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    if let Some(note) = layout.history_note {
        let note_bounds = screen_rect(context.viewport, note, context.scroll_offset);
        let text = history_note_text(context).unwrap_or_default();
        draw_message(canvas, note_bounds, &text, true);
    }
    let records = context.shell.activity_records();
    if records.is_empty() {
        if let Some(message) = layout.history_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                "No cleanup runs recorded yet. Run a cleanup or enable a schedule.",
                false,
            );
        }
        return;
    }
    for (index, (record, bounds)) in records
        .iter()
        .rev()
        .zip(layout.record_rows.iter())
        .enumerate()
    {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        if index == 0 {
            let progress = crate::host::clamp_alpha(
                context
                    .motion
                    .sample(crate::ui::motion::RESULT, context.now_ms)
                    .unwrap_or(1.0),
            );
            if progress <= 0.001 {
                continue;
            }
            let rise = (1.0 - progress) * 4.0;
            let shifted = rect(
                row_bounds.left,
                row_bounds.top + rise,
                row_bounds.right,
                row_bounds.bottom + rise,
            );
            let _ = crate::host::paint_with_alpha(canvas.target, shifted, progress, || {
                draw_history_row(canvas, record, shifted);
                Ok(())
            });
        } else {
            draw_history_row(canvas, record, row_bounds);
        }
    }
}

fn draw_history_row(canvas: &Canvas<'_>, record: &ActivityRecord, row_bounds: D2D_RECT_F) {
    let (status, tone) = record_status(record);
    let chip_width = charts::badge_width(status).min(width(row_bounds));
    let chip_bounds = rect(
        row_bounds.right - chip_width,
        row_bounds.top + 6.0,
        row_bounds.right,
        row_bounds.top + 24.0,
    );
    let line_one_right = (chip_bounds.left - SPACE_2).max(row_bounds.left);
    let line_one = rect(
        row_bounds.left,
        row_bounds.top + 7.0,
        line_one_right,
        row_bounds.top + 25.0,
    );
    let heading = format!(
        "{} - {}",
        record.source.label(),
        format_time_ms(record.finished_at_ms)
    );
    canvas.text_small(
        &charts::fit_text(&heading, width(line_one), TYPE_SMALL),
        line_one,
        brush_ref(&canvas.brushes.ink),
    );
    if width(chip_bounds) > 0.0 {
        canvas.chip(chip_bounds, status, tone);
    }
    let line_two = rect(
        row_bounds.left,
        row_bounds.top + 29.0,
        row_bounds.right,
        row_bounds.top + 47.0,
    );
    let summary = record_summary(record);
    canvas.text_caption(
        &charts::fit_text(&summary, width(line_two), TYPE_CAPTION),
        line_two,
        brush_ref(&canvas.brushes.muted),
    );
    canvas.line(
        row_bounds.left,
        row_bounds.bottom,
        row_bounds.right,
        row_bounds.bottom,
        1.0,
        brush_ref(&canvas.brushes.border),
    );
}

fn draw_export(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &ActivityLayout) {
    let card = screen_rect(context.viewport, layout.export_card, context.scroll_offset);
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.export_title, context.scroll_offset);
    draw_card_title(canvas, Icon::Download, title, "Export report");
    let subtitle = screen_rect(
        context.viewport,
        layout.export_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Write recorded activity for the selected range as CSV or JSON. Files stay local.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    let range_title = screen_rect(context.viewport, layout.range_label, context.scroll_offset);
    canvas.text_small("Range", range_title, brush_ref(&canvas.brushes.muted));

    let selected = Range::ALL
        .iter()
        .position(|range| *range == context.range())
        .unwrap_or(0);
    let labels: Vec<&str> = Range::ALL.iter().map(|range| range.short_label()).collect();
    let hovered = Range::ALL
        .iter()
        .position(|range| context.hover == Some(Action::SetRange(context.page, *range)));
    let range_bounds = screen_rect(
        context.viewport,
        layout.range_control,
        context.scroll_offset,
    );
    let key = RANGE_FOCUS.as_str();
    let pill = context
        .motion
        .control_spring(key, selected as f32, context.now_ms);
    canvas.segmented(range_bounds, &labels, selected, Some(pill), hovered);
    if context.focused == Some(RANGE_FOCUS) {
        canvas.focus_ring(range_bounds, RADIUS_CONTROL);
    }

    if let Some(note) = layout.export_note {
        draw_message(
            canvas,
            screen_rect(context.viewport, note, context.scroll_offset),
            "Export is unavailable in the diagnostic build; no file is written.",
            true,
        );
    }
    let range = context.range();
    let export_enabled = true;
    if let Some(bounds) = layout.export_buttons.first().copied() {
        draw_command_button_icon(
            canvas,
            context,
            bounds,
            Icon::Download,
            "Export CSV",
            ButtonKind::Secondary,
            export_action(range, false),
            Some(EXPORT_CSV_FOCUS),
            export_enabled,
        );
    }
    if let Some(bounds) = layout.export_buttons.get(1).copied() {
        draw_command_button_icon(
            canvas,
            context,
            bounds,
            Icon::Download,
            "Export JSON",
            ButtonKind::Secondary,
            export_action(range, true),
            Some(EXPORT_JSON_FOCUS),
            export_enabled,
        );
    }
    if let Some(bounds) = layout.export_buttons.get(2).copied() {
        draw_command_button_icon(
            canvas,
            context,
            bounds,
            Icon::Trash,
            "Clear runs",
            ButtonKind::Danger,
            Action::Command(PageCommand::ClearActivity),
            Some(CLEAR_FOCUS),
            !context.shell.activity_records().is_empty(),
        );
    }
}

fn draw_schedules(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &ActivityLayout) {
    let card = screen_rect(
        context.viewport,
        layout.schedules_card,
        context.scroll_offset,
    );
    canvas.card(card);
    let title = screen_rect(
        context.viewport,
        layout.schedules_title,
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Calendar, title, "Scheduled cleanup");
    let subtitle = screen_rect(
        context.viewport,
        layout.schedules_subtitle,
        context.scroll_offset,
    );
    canvas.text_caption(
        "Schedules are off by default; runs skip protected processes and are recorded above.",
        subtitle,
        brush_ref(&canvas.brushes.muted),
    );
    draw_command_button_icon(
        canvas,
        context,
        layout.add_schedule,
        Icon::Plus,
        "Add schedule",
        ButtonKind::Primary,
        Action::Command(PageCommand::AddSchedule),
        Some(ADD_SCHEDULE_FOCUS),
        true,
    );
    let schedules = context.shell.current_settings().schedules;
    if schedules.is_empty() {
        if let Some(message) = layout.schedule_message {
            draw_message(
                canvas,
                screen_rect(context.viewport, message, context.scroll_offset),
                "No schedules yet. Add a schedule to configure a disabled cleanup schedule.",
                false,
            );
        }
        return;
    }
    for (index, schedule) in schedules.iter().enumerate() {
        let Some(row) = layout.schedule_rows.get(index).copied() else {
            continue;
        };
        let row_bounds = screen_rect(context.viewport, row, context.scroll_offset);
        let status = if schedule.enabled {
            "Enabled"
        } else {
            "Disabled"
        };
        let tone = if schedule.enabled {
            ChipTone::Success
        } else {
            ChipTone::Neutral
        };
        let chip_width = charts::badge_width(status).min(width(row_bounds));
        let chip_bounds = rect(
            row_bounds.right - chip_width,
            row_bounds.top + 8.0,
            row_bounds.right,
            row_bounds.top + 26.0,
        );
        let name_bounds = rect(
            row_bounds.left,
            row_bounds.top + 9.0,
            (chip_bounds.left - SPACE_2).max(row_bounds.left),
            row_bounds.top + 27.0,
        );
        canvas.text_small(
            &charts::fit_text(&schedule.name, width(name_bounds), TYPE_SMALL),
            name_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        if width(chip_bounds) > 0.0 {
            canvas.chip(chip_bounds, status, tone);
        }
        let trigger_icon = match schedule.trigger {
            ScheduleTrigger::LowMemory { .. } => Icon::Memory,
            ScheduleTrigger::SignIn => Icon::Clock,
            ScheduleTrigger::Interval { .. } => Icon::Calendar,
        };
        let trigger_bounds = rect(
            row_bounds.left,
            row_bounds.top + 30.0,
            row_bounds.right,
            row_bounds.top + 48.0,
        );
        let icon_size = 15.0_f32.min(height(trigger_bounds));
        let icon_bounds = rect(
            trigger_bounds.left,
            trigger_bounds.top + (height(trigger_bounds) - icon_size) / 2.0,
            trigger_bounds.left + icon_size,
            trigger_bounds.top + (height(trigger_bounds) + icon_size) / 2.0,
        );
        icons::draw(
            canvas,
            trigger_icon,
            icon_bounds,
            brush_ref(&canvas.brushes.accent),
            1.7,
        );
        let trigger_bounds = rect(
            icon_bounds.right + SPACE_2,
            trigger_bounds.top,
            trigger_bounds.right,
            trigger_bounds.bottom,
        );
        canvas.text_small(
            &charts::fit_text(
                &trigger_label(schedule.trigger),
                width(trigger_bounds),
                TYPE_SMALL,
            ),
            trigger_bounds,
            brush_ref(&canvas.brushes.ink),
        );
        let detail_bounds = rect(
            row_bounds.left,
            row_bounds.top + 50.0,
            row_bounds.right,
            row_bounds.top + 66.0,
        );
        let detail = format!(
            "{} operations | cooldown {} min | {} protected",
            schedule.operations.len(),
            schedule.cooldown_minutes,
            schedule.protected_process_names.len()
        );
        canvas.text_caption(
            &charts::fit_text(&detail, width(detail_bounds), TYPE_CAPTION),
            detail_bounds,
            brush_ref(&canvas.brushes.muted),
        );

        let (toggle, trigger, remove) = schedule_control_bounds(row);
        let toggle_action = Action::Command(PageCommand::ToggleSchedule(index));
        let trigger_action = Action::Command(PageCommand::EditSchedule(index));
        let remove_action = Action::Command(PageCommand::RemoveSchedule(index));
        let toggle_label = if schedule.enabled {
            "Disable"
        } else {
            "Enable"
        };
        paint_button_feedback_icon(
            canvas,
            context,
            screen_rect(context.viewport, toggle, context.scroll_offset),
            if schedule.enabled {
                Icon::Cross
            } else {
                Icon::Check
            },
            toggle_label,
            ButtonKind::Secondary,
            toggle_action,
            None,
            true,
        );
        paint_button_feedback_icon(
            canvas,
            context,
            screen_rect(context.viewport, trigger, context.scroll_offset),
            Icon::Settings,
            "Edit",
            ButtonKind::Secondary,
            trigger_action,
            None,
            true,
        );
        paint_button_feedback_icon(
            canvas,
            context,
            screen_rect(context.viewport, remove, context.scroll_offset),
            Icon::Trash,
            "Remove",
            ButtonKind::Danger,
            remove_action,
            None,
            true,
        );
        canvas.line(
            row_bounds.left,
            row_bounds.bottom,
            row_bounds.right,
            row_bounds.bottom,
            1.0,
            brush_ref(&canvas.brushes.border),
        );
    }
}

/// Paints the Activity page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    with_card_entrance(
        canvas,
        context,
        0,
        measured.history_card,
        |canvas, context| {
            draw_history(canvas, context, &measured);
        },
    );
    with_card_entrance(
        canvas,
        context,
        1,
        measured.export_card,
        |canvas, context| {
            draw_export(canvas, context, &measured);
        },
    );
    with_card_entrance(
        canvas,
        context,
        2,
        measured.schedules_card,
        |canvas, context| {
            draw_schedules(canvas, context, &measured);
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
    fn activity_layout_stacks_history_export_and_schedules() {
        let layout = layout_for(720.0, 3, 2, false, false);
        assert!(layout.history_card.bottom <= layout.export_card.top);
        assert!(layout.export_card.bottom <= layout.schedules_card.top);
        assert_eq!(layout.record_rows.len(), 3);
        assert_eq!(layout.schedule_rows.len(), 2);
        assert!(layout.history_message.is_none());
        assert!(layout.schedule_message.is_none());
        assert!(layout.export_note.is_none());
        assert_eq!(layout.export_buttons.len(), 3);
        assert!(layout.content_height > layout.schedules_card.bottom);
        let last = layout.schedule_rows.last().expect("schedule row");
        assert!(last.bottom <= layout.schedules_card.bottom);
    }

    #[test]
    fn activity_layout_stacks_narrow_buttons_and_shows_empty_states() {
        let layout = layout_for(300.0, 0, 0, true, true);
        assert!(layout.history_note.is_some());
        assert!(layout.history_message.is_some());
        assert!(layout.export_note.is_some());
        assert!(layout.schedule_message.is_some());
        assert_eq!(layout.export_buttons.len(), 3);
        assert!(layout.export_buttons[0].bottom < layout.export_buttons[1].top);
        assert!(layout.export_buttons[1].bottom < layout.export_buttons[2].top);
        assert!(layout.add_schedule.top > layout.schedules_subtitle.bottom);
        assert!(layout.schedule_rows.is_empty());
        for bounds in &layout.export_buttons {
            assert!(bounds.left >= 0.0);
            assert!(bounds.right <= 300.0 + 1e-3);
        }
    }

    #[test]
    fn schedule_trigger_labels_are_compact_and_stable() {
        assert_eq!(trigger_label(ScheduleTrigger::SignIn), "Sign-in");
        assert_eq!(
            trigger_label(ScheduleTrigger::Interval { minutes: 60 }),
            "Every 60 min"
        );
        assert_eq!(
            trigger_label(ScheduleTrigger::LowMemory {
                threshold_percent: 85.0
            }),
            "Memory >= 85%"
        );
    }

    #[test]
    fn export_actions_carry_the_selected_range_and_format() {
        assert_eq!(
            export_action(Range::Week, false),
            Action::Command(PageCommand::Export {
                range: Range::Week,
                json: false,
            })
        );
        assert_eq!(
            export_action(Range::Lifetime, true),
            Action::Command(PageCommand::Export {
                range: Range::Lifetime,
                json: true,
            })
        );
    }

    #[test]
    fn unix_time_zero_formats_as_full_utc_timestamp() {
        assert_eq!(format_time_ms(0), "1970-01-01 00:00:00 UTC");
    }
}
