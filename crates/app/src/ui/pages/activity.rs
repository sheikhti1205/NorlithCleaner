//! Activity page: recorded cleanup runs, schedule builder and local export.

use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::{MetricUnit, Range};
use norlith_core::schedule::{CleanupSchedule, ScheduleTrigger};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::activity_store::{ActivityFilter, ActivityRecord};
use crate::state::{activity_page_count, PageCommand, ACTIVITY_HISTORY_PAGE_SIZE};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::{self, Icon};
use crate::ui::tokens::{RADIUS_CONTROL, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SMALL};
use crate::ui::widgets::{
    brush_ref, height, rect, segment_rect, width, ButtonKind, Canvas, ChipTone,
};

use super::data_chart::{self, ChartValueFormat, DataChartMode, DataChartSection, VisualRow};
use super::{
    add_hit, clip_rect, command_hit, draw_card_title, draw_command_button_icon, draw_message,
    draw_page_heading, page_header_layout, paint_button_feedback, paint_button_feedback_icon,
    screen_rect, with_card_entrance, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING,
    SECTION_GAP,
};

const RANGE_FOCUS: FocusId = FocusId::new("page-activity-range");
const FILTER_FOCUS: FocusId = FocusId::new("page-activity-filter");
const TOGGLE_FOCUS: FocusId = FocusId::new("activity-toggle-expanded");
const PREV_PAGE_FOCUS: FocusId = FocusId::new("activity-page-previous");
const NEXT_PAGE_FOCUS: FocusId = FocusId::new("activity-page-next");
const ADD_SCHEDULE_FOCUS: FocusId = FocusId::new("activity-add-schedule");
const EXPORT_CSV_FOCUS: FocusId = FocusId::new("activity-export-csv");
const EXPORT_JSON_FOCUS: FocusId = FocusId::new("activity-export-json");
const CLEAR_FOCUS: FocusId = FocusId::new("activity-clear");

const NOTE_HEIGHT: f32 = 36.0;
const EXPORT_BUTTON_HEIGHT: f32 = 36.0;
const SCHEDULE_ROW_HEIGHT: f32 = 112.0;
const SCHEDULE_MESSAGE_HEIGHT: f32 = 48.0;
const FILTER_ROW_HEIGHT: f32 = 34.0;
const TOP_ITEMS: usize = data_chart::TOP_ITEMS;
const MORE_LINE_HEIGHT: f32 = data_chart::MORE_LINE_HEIGHT;

/// Measured content-space geometry of the Activity page.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityLayout {
    pub header: D2D_RECT_F,
    pub history_card: D2D_RECT_F,
    pub history_title: D2D_RECT_F,
    pub history_subtitle: D2D_RECT_F,
    pub history_note: Option<D2D_RECT_F>,
    pub history_filter: Option<D2D_RECT_F>,
    pub history_toggle: Option<D2D_RECT_F>,
    pub history_selector: D2D_RECT_F,
    pub history_body: D2D_RECT_F,
    pub record_rows: Vec<D2D_RECT_F>,
    pub history_more: Option<D2D_RECT_F>,
    pub history_message: Option<D2D_RECT_F>,
    pub browser_card: Option<D2D_RECT_F>,
    pub browser_title: Option<D2D_RECT_F>,
    pub browser_subtitle: Option<D2D_RECT_F>,
    pub browser_body: Option<D2D_RECT_F>,
    pub browser_rows: Vec<D2D_RECT_F>,
    pub browser_message: Option<D2D_RECT_F>,
    pub browser_prev: Option<D2D_RECT_F>,
    pub browser_next: Option<D2D_RECT_F>,
    pub browser_page_label: Option<D2D_RECT_F>,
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
    pub schedules_selector: D2D_RECT_F,
    pub schedules_body: D2D_RECT_F,
    pub schedule_rows: Vec<D2D_RECT_F>,
    pub schedules_more: Option<D2D_RECT_F>,
    pub schedule_message: Option<D2D_RECT_F>,
    pub schedule_mode: DataChartMode,
    pub content_height: f32,
}

fn capped_rows(mut rows: Vec<VisualRow>, limit: usize) -> (Vec<VisualRow>, usize) {
    let hidden = rows.len().saturating_sub(limit);
    if hidden > 0 {
        rows.truncate(limit);
    }
    (rows, hidden)
}

fn more_summary(hidden: usize, noun: &str) -> String {
    if hidden > 0 {
        format!("{hidden} more {noun} not shown")
    } else {
        String::new()
    }
}

fn bar_fraction_u64(value: u64, max: u64) -> f32 {
    if max == 0 {
        0.0
    } else {
        (value.min(max) as f32 / max as f32).clamp(0.0, 1.0)
    }
}

fn activity_visual_rows(records: &[ActivityRecord]) -> Vec<VisualRow> {
    let max_delta = records
        .iter()
        .map(|record| (record.available_change_bytes() as i128).unsigned_abs() as f64)
        .fold(0.0_f64, f64::max);
    records
        .iter()
        .map(|record| {
            let (status, _) = record_status(record);
            let change = record.available_change_bytes();
            let magnitude = (change as i128).unsigned_abs() as f64;
            VisualRow::new(
                format!(
                    "{} · {status} · {}",
                    record.source.label(),
                    format_time_ms(record.finished_at_ms)
                ),
                MemoryDisplay::format_signed_bytes(change),
                record_summary(record),
                (max_delta > 0.0).then(|| (magnitude / max_delta).clamp(0.0, 1.0) as f32),
                Some(magnitude),
            )
        })
        .collect()
}

fn activity_record_rows(records: &[ActivityRecord]) -> (Vec<VisualRow>, usize) {
    let mut rows = activity_visual_rows(records);
    let hidden = rows.len().saturating_sub(TOP_ITEMS);
    rows.truncate(TOP_ITEMS);
    (rows, hidden)
}

fn filtered_activity_records(context: &PageContext<'_>) -> Vec<ActivityRecord> {
    let filter = context.shell.activity_filter();
    context
        .shell
        .activity_records()
        .into_iter()
        .filter(|record| filter.matches(record))
        .collect()
}

fn schedule_visual_rows(schedules: &[CleanupSchedule]) -> (Vec<VisualRow>, usize) {
    let max_ops = schedules
        .iter()
        .map(|schedule| schedule.operations.len() as u64)
        .max()
        .unwrap_or(0);
    let rows: Vec<VisualRow> = schedules
        .iter()
        .map(|schedule| {
            let ops = schedule.operations.len() as u64;
            VisualRow::new(
                schedule.name.clone(),
                trigger_label(schedule.trigger),
                schedule_summary(schedule),
                (max_ops > 0).then(|| bar_fraction_u64(ops, max_ops)),
                Some(ops as f64),
            )
        })
        .collect();
    capped_rows(rows, TOP_ITEMS)
}

/// Lays out the Activity page for a content width, row counts and chart modes.
#[allow(clippy::too_many_arguments)]
pub fn layout_for_modes(
    width: f32,
    record_count: usize,
    schedule_count: usize,
    notice: bool,
    export_blocked: bool,
    record_mode: DataChartMode,
    schedule_mode: DataChartMode,
) -> ActivityLayout {
    layout_for_browser(
        width,
        record_count,
        record_count,
        schedule_count,
        notice,
        export_blocked,
        record_mode,
        schedule_mode,
        false,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn layout_for_browser(
    width: f32,
    record_count: usize,
    total_records: usize,
    schedule_count: usize,
    notice: bool,
    export_blocked: bool,
    record_mode: DataChartMode,
    schedule_mode: DataChartMode,
    expanded: bool,
    page: usize,
) -> ActivityLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let selector_h = data_chart::selector_height(inner_width);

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
    let (history_filter, history_toggle) = if total_records > 0 {
        let toggle_width = 148.0_f32.min(inner_width);
        if inner_width >= 480.0 {
            let toggle = rect(
                inner_right - toggle_width,
                body_top,
                inner_right,
                body_top + FILTER_ROW_HEIGHT,
            );
            let filter = rect(
                inner_left,
                body_top,
                (toggle.left - SPACE_2).max(inner_left),
                body_top + FILTER_ROW_HEIGHT,
            );
            body_top += FILTER_ROW_HEIGHT + SPACE_2;
            (Some(filter), Some(toggle))
        } else {
            let filter = rect(
                inner_left,
                body_top,
                inner_right,
                body_top + FILTER_ROW_HEIGHT,
            );
            let toggle = rect(
                inner_left,
                filter.bottom + SPACE_2,
                (inner_left + toggle_width).min(inner_right),
                filter.bottom + SPACE_2 + FILTER_ROW_HEIGHT,
            );
            body_top = toggle.bottom + SPACE_2;
            (Some(filter), Some(toggle))
        }
    } else {
        (None, None)
    };
    let shown_records = record_count.min(TOP_ITEMS);
    let hidden_records = record_count.saturating_sub(shown_records);
    let history_selector_h = if record_count == 0 { 0.0 } else { selector_h };
    let history_selector = rect(
        inner_left,
        body_top,
        inner_right,
        body_top + history_selector_h,
    );
    let history_body_top = history_selector.bottom + 6.0;
    let history_body = rect(
        inner_left,
        history_body_top,
        inner_right,
        history_body_top + data_chart::body_height(record_mode, shown_records),
    );
    let record_rows: Vec<D2D_RECT_F> = if shown_records == 0 {
        Vec::new()
    } else {
        data_chart::body_rows(history_body, shown_records)
    };
    let history_more = if hidden_records > 0 {
        let top = history_body.bottom + 2.0;
        Some(rect(inner_left, top, inner_right, top + MORE_LINE_HEIGHT))
    } else {
        None
    };
    let history_message = if shown_records == 0 {
        Some(history_body)
    } else {
        None
    };
    let history_body_bottom = history_more
        .map(|bounds| bounds.bottom)
        .unwrap_or(history_body.bottom);
    let history_card = rect(0.0, y, width, history_body_bottom + SPACE_4);
    y = history_card.bottom + SECTION_GAP;

    let mut browser_card = None;
    let mut browser_title = None;
    let mut browser_subtitle = None;
    let mut browser_body = None;
    let mut browser_rows = Vec::new();
    let mut browser_message = None;
    let mut browser_prev = None;
    let mut browser_next = None;
    let mut browser_page_label = None;
    if expanded {
        let page_count = activity_page_count(record_count);
        let page = page.min(page_count.saturating_sub(1));
        let start = page.saturating_mul(ACTIVITY_HISTORY_PAGE_SIZE);
        let shown_page = record_count
            .saturating_sub(start)
            .min(ACTIVITY_HISTORY_PAGE_SIZE);
        let title = rect(inner_left, y + 16.0, inner_right, y + 38.0);
        let subtitle = rect(inner_left, y + 38.0, inner_right, y + 54.0);
        let body_top_browser = y + 62.0;
        let body = rect(
            inner_left,
            body_top_browser,
            inner_right,
            body_top_browser + data_chart::body_height(DataChartMode::List, shown_page),
        );
        let rows = if shown_page == 0 {
            Vec::new()
        } else {
            data_chart::body_rows(body, shown_page)
        };
        let message = (shown_page == 0).then_some(body);
        let pager_top = body.bottom + SPACE_2;
        let pager_button = 104.0_f32.min(inner_width * 0.32);
        let prev = rect(
            inner_left,
            pager_top,
            (inner_left + pager_button).min(inner_right),
            pager_top + FILTER_ROW_HEIGHT,
        );
        let next = rect(
            (inner_right - pager_button).max(inner_left),
            pager_top,
            inner_right,
            pager_top + FILTER_ROW_HEIGHT,
        );
        let page_label = rect(
            (prev.right + SPACE_2).min(inner_right),
            pager_top,
            (next.left - SPACE_2).max(prev.right).min(inner_right),
            pager_top + FILTER_ROW_HEIGHT,
        );
        let card = rect(0.0, y, width, pager_top + FILTER_ROW_HEIGHT + SPACE_4);
        y = card.bottom + SECTION_GAP;
        browser_card = Some(card);
        browser_title = Some(title);
        browser_subtitle = Some(subtitle);
        browser_body = Some(body);
        browser_rows = rows;
        browser_message = message;
        browser_prev = Some(prev);
        browser_next = Some(next);
        browser_page_label = Some(page_label);
    }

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

    let wide_add = inner_width >= 420.0;
    let add_width = 148.0_f32.min(inner_width);
    let text_right = if wide_add {
        (inner_right - add_width - SPACE_3).max(inner_left)
    } else {
        inner_right
    };
    let schedules_title = rect(inner_left, y + 16.0, text_right, y + 38.0);
    let schedules_subtitle = rect(inner_left, y + 38.0, text_right, y + 54.0);
    let (add_schedule, controls_top) = if wide_add {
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
    let shown_schedules = schedule_count.min(TOP_ITEMS);
    let hidden_schedules = schedule_count.saturating_sub(shown_schedules);
    let schedules_selector_h = if schedule_count == 0 { 0.0 } else { selector_h };
    let schedules_selector = rect(
        inner_left,
        controls_top,
        inner_right,
        controls_top + schedules_selector_h,
    );
    let schedules_body_top = schedules_selector.bottom + 6.0;
    let schedule_rows_height = if schedule_mode == DataChartMode::List {
        shown_schedules as f32 * SCHEDULE_ROW_HEIGHT
    } else {
        data_chart::body_height(schedule_mode, shown_schedules)
    };
    let schedules_body = rect(
        inner_left,
        schedules_body_top,
        inner_right,
        schedules_body_top + schedule_rows_height,
    );
    let schedule_rows: Vec<D2D_RECT_F> = if shown_schedules == 0 {
        Vec::new()
    } else if schedule_mode == DataChartMode::List {
        (0..shown_schedules)
            .map(|index| {
                let top = schedules_body_top + index as f32 * SCHEDULE_ROW_HEIGHT;
                rect(inner_left, top, inner_right, top + SCHEDULE_ROW_HEIGHT)
            })
            .collect()
    } else {
        data_chart::body_rows(schedules_body, shown_schedules)
    };
    let schedule_message = if shown_schedules == 0 {
        Some(rect(
            inner_left,
            schedules_body_top,
            inner_right,
            schedules_body_top + SCHEDULE_MESSAGE_HEIGHT,
        ))
    } else {
        None
    };
    let schedules_more = if hidden_schedules > 0 {
        let top = schedules_body.bottom + 2.0;
        Some(rect(inner_left, top, inner_right, top + MORE_LINE_HEIGHT))
    } else {
        None
    };
    let schedules_body_bottom = schedules_more
        .map(|bounds| bounds.bottom)
        .or_else(|| schedule_message.map(|bounds| bounds.bottom))
        .unwrap_or(schedules_body.bottom);
    let schedules_card = rect(0.0, y, width, schedules_body_bottom + SPACE_4);
    let content_height = schedules_card.bottom + BOTTOM_PADDING;

    ActivityLayout {
        header,
        history_card,
        history_title,
        history_subtitle,
        history_note,
        history_filter,
        history_toggle,
        history_selector,
        history_body,
        record_rows,
        history_more,
        history_message,
        browser_card,
        browser_title,
        browser_subtitle,
        browser_body,
        browser_rows,
        browser_message,
        browser_prev,
        browser_next,
        browser_page_label,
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
        schedules_selector,
        schedules_body,
        schedule_rows,
        schedules_more,
        schedule_message,
        schedule_mode,
        content_height,
    }
}

/// Lays out the Activity page with the default List/Bars modes.
pub fn layout_for(
    width: f32,
    record_count: usize,
    schedule_count: usize,
    notice: bool,
    export_blocked: bool,
) -> ActivityLayout {
    layout_for_modes(
        width,
        record_count,
        schedule_count,
        notice,
        export_blocked,
        DataChartSection::ActivityCleanupRuns.default_mode(),
        DataChartSection::ActivitySchedules.default_mode(),
    )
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
            Some("Memory-only activity: runs are not saved in this temporary view.".to_string())
        }
        (None, true) => None,
    }
}

/// Measures the Activity page from the shell's current state.
pub fn layout(context: &PageContext<'_>) -> ActivityLayout {
    let records = context.shell.activity_records();
    let filter = context.shell.activity_filter();
    let filtered = records
        .iter()
        .filter(|record| filter.matches(record))
        .count();
    let schedule_count = context.shell.current_settings().schedules.len();
    layout_for_browser(
        context.content_width,
        filtered,
        records.len(),
        schedule_count,
        history_note_text(context).is_some(),
        false,
        context
            .shell
            .data_chart_mode(DataChartSection::ActivityCleanupRuns),
        context
            .shell
            .data_chart_mode(DataChartSection::ActivitySchedules),
        context.shell.activity_expanded(),
        context.shell.activity_page(),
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
    data_chart::selector_hits(
        &mut hits,
        context,
        DataChartSection::ActivityCleanupRuns,
        measured.history_selector,
    );
    data_chart::selector_hits(
        &mut hits,
        context,
        DataChartSection::ActivitySchedules,
        measured.schedules_selector,
    );
    if let Some(world) = measured.history_filter {
        let filter_bounds = screen_rect(context.viewport, world, context.scroll_offset);
        for (index, filter) in ActivityFilter::ALL.iter().copied().enumerate() {
            if let Some(segment) = segment_rect(filter_bounds, index, ActivityFilter::ALL.len()) {
                if let Some(bounds) = clip_rect(segment, context.viewport) {
                    hits.push(HitRegion {
                        bounds,
                        action: Action::Command(PageCommand::SetActivityFilter(filter)),
                        focus: Some(FILTER_FOCUS),
                    });
                }
            }
        }
    }
    if let Some(world) = measured.history_toggle {
        command_hit(
            &mut hits,
            context,
            world,
            Action::Command(PageCommand::ToggleActivityExpanded),
            Some(TOGGLE_FOCUS),
            true,
        );
    }
    let records = context.shell.activity_records();
    let filter = context.shell.activity_filter();
    let filtered = records
        .iter()
        .filter(|record| filter.matches(record))
        .count();
    let page_count = activity_page_count(filtered);
    let page = context.shell.activity_page().min(page_count - 1);
    if let Some(world) = measured.browser_prev {
        command_hit(
            &mut hits,
            context,
            world,
            Action::Command(PageCommand::ActivityPagePrevious),
            Some(PREV_PAGE_FOCUS),
            page > 0,
        );
    }
    if let Some(world) = measured.browser_next {
        command_hit(
            &mut hits,
            context,
            world,
            Action::Command(PageCommand::ActivityPageNext),
            Some(NEXT_PAGE_FOCUS),
            page + 1 < page_count,
        );
    }
    if measured.schedule_mode == DataChartMode::List {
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
    }
    hits
}

fn format_time_ms(ms: u64) -> String {
    crate::clock::local_timestamp_ms(ms)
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
        MemoryDisplay::format_signed_bytes(record.available_change_bytes()),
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
    if let Some(world) = layout.history_filter {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        let current = context.shell.activity_filter();
        for (index, filter) in ActivityFilter::ALL.iter().copied().enumerate() {
            if let Some(segment) = segment_rect(bounds, index, ActivityFilter::ALL.len()) {
                let kind = if filter == current {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                };
                paint_button_feedback(
                    canvas,
                    context,
                    segment,
                    filter.label(),
                    kind,
                    Action::Command(PageCommand::SetActivityFilter(filter)),
                    Some(FILTER_FOCUS),
                    true,
                );
            }
        }
    }
    if let Some(world) = layout.history_toggle {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        let expanded = context.shell.activity_expanded();
        paint_button_feedback(
            canvas,
            context,
            bounds,
            if expanded {
                "Show summary"
            } else {
                "Show all runs"
            },
            ButtonKind::Secondary,
            Action::Command(PageCommand::ToggleActivityExpanded),
            Some(TOGGLE_FOCUS),
            true,
        );
    }
    let selector = screen_rect(
        context.viewport,
        layout.history_selector,
        context.scroll_offset,
    );
    data_chart::draw_mode_selector(
        canvas,
        context,
        DataChartSection::ActivityCleanupRuns,
        selector,
    );
    let records = filtered_activity_records(context);
    let total_records = context.shell.activity_records().len();
    let (rows, hidden) = activity_record_rows(&records);
    let mode = context
        .shell
        .data_chart_mode(DataChartSection::ActivityCleanupRuns);
    let empty_message = if total_records == 0 {
        "No cleanup runs recorded yet. Run a cleanup or enable a schedule."
    } else {
        "No runs match this filter."
    };
    data_chart::draw_section_body(
        canvas,
        context,
        DataChartSection::ActivityCleanupRuns,
        layout.history_body,
        &layout.record_rows,
        &rows,
        mode,
        ChartValueFormat::BinaryBytes,
        empty_message,
    );
    data_chart::draw_mode_tooltip(
        canvas,
        context,
        DataChartSection::ActivityCleanupRuns,
        selector,
    );
    if let Some(world) = layout.history_more {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if bounds.top < card.bottom && bounds.bottom > card.top {
            let text = more_summary(hidden, "cleanup runs");
            if !text.is_empty() {
                canvas.text_caption(
                    &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                    bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }
}

fn draw_browser(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &ActivityLayout) {
    let Some(card_world) = layout.browser_card else {
        return;
    };
    let card = screen_rect(context.viewport, card_world, context.scroll_offset);
    canvas.card(card);
    if let Some(world) = layout.browser_title {
        let title = screen_rect(context.viewport, world, context.scroll_offset);
        draw_card_title(canvas, Icon::Clock, title, "All cleanup runs");
    }
    let records = filtered_activity_records(context);
    let filter = context.shell.activity_filter();
    let page_count = activity_page_count(records.len());
    let page = context.shell.activity_page().min(page_count - 1);
    if let Some(world) = layout.browser_subtitle {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        let text = format!(
            "Filter: {} \u{00b7} {} matching runs \u{00b7} page {} of {}",
            filter.label(),
            records.len(),
            page + 1,
            page_count
        );
        canvas.text_caption(
            &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let all_rows = activity_visual_rows(&records);
    let start = page.saturating_mul(ACTIVITY_HISTORY_PAGE_SIZE);
    let page_rows: Vec<VisualRow> = all_rows
        .iter()
        .skip(start)
        .take(ACTIVITY_HISTORY_PAGE_SIZE)
        .cloned()
        .collect();
    if let Some(world) = layout.browser_body {
        let body_bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if page_rows.is_empty() {
            if let Some(message_world) = layout.browser_message {
                let message = screen_rect(context.viewport, message_world, context.scroll_offset);
                draw_message(canvas, message, "No runs match this filter.", true);
            }
        } else {
            for (row, world) in page_rows.iter().zip(layout.browser_rows.iter()) {
                let bounds = screen_rect(context.viewport, *world, context.scroll_offset);
                if bounds.bottom > body_bounds.top && bounds.top < body_bounds.bottom {
                    data_chart::draw_visual_row(canvas, bounds, row, DataChartMode::List);
                }
            }
        }
    }
    if let Some(world) = layout.browser_prev {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        paint_button_feedback(
            canvas,
            context,
            bounds,
            "Previous",
            ButtonKind::Secondary,
            Action::Command(PageCommand::ActivityPagePrevious),
            Some(PREV_PAGE_FOCUS),
            page > 0,
        );
    }
    if let Some(world) = layout.browser_next {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        paint_button_feedback(
            canvas,
            context,
            bounds,
            "Next",
            ButtonKind::Secondary,
            Action::Command(PageCommand::ActivityPageNext),
            Some(NEXT_PAGE_FOCUS),
            page + 1 < page_count,
        );
    }
    if let Some(world) = layout.browser_page_label {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        let text = format!("Page {} of {}", page + 1, page_count);
        let fitted = charts::fit_text(&text, width(bounds), TYPE_CAPTION);
        let (fit_bounds, brush) = (
            rect(bounds.left, bounds.top, bounds.right, bounds.bottom),
            brush_ref(&canvas.brushes.muted),
        );
        let _ = canvas.text(
            &fitted,
            fit_bounds,
            TYPE_SMALL,
            windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_NORMAL,
            crate::ui::widgets::TextAlign::Center,
            true,
            brush,
        );
    }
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
            "Export is unavailable in this temporary view; no file is written.",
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
    let selector = screen_rect(
        context.viewport,
        layout.schedules_selector,
        context.scroll_offset,
    );
    data_chart::draw_mode_selector(
        canvas,
        context,
        DataChartSection::ActivitySchedules,
        selector,
    );
    let schedules = context.shell.current_settings().schedules;
    let mode = context
        .shell
        .data_chart_mode(DataChartSection::ActivitySchedules);
    if schedules.is_empty() {
        if mode == DataChartMode::List {
            if let Some(message) = layout.schedule_message {
                draw_message(
                    canvas,
                    screen_rect(context.viewport, message, context.scroll_offset),
                    "No schedules yet. Add a schedule to configure a disabled cleanup schedule.",
                    false,
                );
            }
        } else {
            data_chart::draw_section_body(
                canvas,
                context,
                DataChartSection::ActivitySchedules,
                layout.schedules_body,
                &layout.schedule_rows,
                &[],
                mode,
                ChartValueFormat::Unit(MetricUnit::Count),
                "No schedules yet. Add a schedule to configure a disabled cleanup schedule.",
            );
        }
        data_chart::draw_mode_tooltip(
            canvas,
            context,
            DataChartSection::ActivitySchedules,
            selector,
        );
        return;
    }
    if mode != DataChartMode::List {
        let (rows, hidden) = schedule_visual_rows(&schedules);
        data_chart::draw_section_body(
            canvas,
            context,
            DataChartSection::ActivitySchedules,
            layout.schedules_body,
            &layout.schedule_rows,
            &rows,
            mode,
            ChartValueFormat::Unit(MetricUnit::Count),
            "No schedules yet. Add a schedule to configure a disabled cleanup schedule.",
        );
        if let Some(world) = layout.schedules_more {
            let bounds = screen_rect(context.viewport, world, context.scroll_offset);
            if bounds.top < card.bottom && bounds.bottom > card.top {
                let text = more_summary(hidden, "schedules");
                if !text.is_empty() {
                    canvas.text_caption(
                        &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                        bounds,
                        brush_ref(&canvas.brushes.muted),
                    );
                }
            }
        }
        data_chart::draw_mode_tooltip(
            canvas,
            context,
            DataChartSection::ActivitySchedules,
            selector,
        );
        return;
    }
    for (index, schedule) in schedules.iter().take(TOP_ITEMS).enumerate() {
        let Some(row) = layout.schedule_rows.get(index).copied() else {
            continue;
        };
        let row_bounds = screen_rect(context.viewport, row, context.scroll_offset);
        canvas.nested_row(row_bounds, false, false);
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
    if let Some(world) = layout.schedules_more {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if bounds.top < card.bottom && bounds.bottom > card.top {
            let hidden = schedules.len().saturating_sub(TOP_ITEMS);
            let text = more_summary(hidden, "schedules");
            if !text.is_empty() {
                canvas.text_caption(
                    &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                    bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }
    data_chart::draw_mode_tooltip(
        canvas,
        context,
        DataChartSection::ActivitySchedules,
        selector,
    );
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
    if let Some(card) = measured.browser_card {
        with_card_entrance(canvas, context, 1, card, |canvas, context| {
            draw_browser(canvas, context, &measured);
        });
    }
    with_card_entrance(
        canvas,
        context,
        2,
        measured.export_card,
        |canvas, context| {
            draw_export(canvas, context, &measured);
        },
    );
    with_card_entrance(
        canvas,
        context,
        3,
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
    use super::data_chart;
    use super::*;

    fn activity_record(started_at_ms: u64, delta_mib: u64) -> ActivityRecord {
        ActivityRecord {
            started_at_ms,
            finished_at_ms: started_at_ms + 100,
            elapsed_ms: 100,
            available_before_bytes: 0,
            available_after_bytes: delta_mib * 1024 * 1024,
            succeeded_count: 1,
            failed_count: 0,
            source: crate::activity_store::ActivitySource::Manual,
            rows: Vec::new(),
        }
    }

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
        assert_eq!(height(layout.history_selector), 0.0);
        assert_eq!(height(layout.schedules_selector), 0.0);
        assert!(data_chart::selector_rows(layout.history_selector).is_empty());
        assert!(data_chart::selector_rows(layout.schedules_selector).is_empty());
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
    fn activity_record_rows_cap_at_five_and_carry_chart_values() {
        let records: Vec<ActivityRecord> = (1u64..=8)
            .rev()
            .map(|index| activity_record(index * 1_000, index))
            .collect();
        let (rows, hidden) = activity_record_rows(&records);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 3);
        assert_eq!(rows[0].value, "+8 MB");
        assert_eq!(rows[4].value, "+4 MB");
        assert_eq!(rows[0].amount, Some(8.0 * 1024.0 * 1024.0));
        assert_eq!(rows[0].fraction, Some(1.0));
        assert_eq!(rows[4].fraction, Some(0.5));
        let (empty, empty_hidden) = activity_record_rows(&[]);
        assert!(empty.is_empty());
        assert_eq!(empty_hidden, 0);
        assert_eq!(
            more_summary(3, "cleanup runs"),
            "3 more cleanup runs not shown"
        );
    }

    #[test]
    fn activity_filters_classify_records_and_page_counts_round_up() {
        let mut ok = activity_record(1_000, 1);
        ok.succeeded_count = 2;
        ok.failed_count = 0;
        let mut partial = activity_record(2_000, 2);
        partial.succeeded_count = 1;
        partial.failed_count = 1;
        let mut failed = activity_record(3_000, 0);
        failed.succeeded_count = 0;
        failed.failed_count = 2;
        let mut none = activity_record(4_000, 0);
        none.succeeded_count = 0;
        none.failed_count = 0;
        let records = [ok, partial, failed, none];
        let count = |filter: ActivityFilter| {
            records
                .iter()
                .filter(|record| filter.matches(record))
                .count()
        };
        assert_eq!(count(ActivityFilter::All), 4);
        assert_eq!(count(ActivityFilter::Completed), 1);
        assert_eq!(count(ActivityFilter::Partial), 1);
        assert_eq!(count(ActivityFilter::Failed), 1);
        assert_eq!(activity_page_count(0), 1);
        assert_eq!(activity_page_count(25), 1);
        assert_eq!(activity_page_count(26), 2);
        let expanded = layout_for_browser(
            720.0,
            30,
            30,
            0,
            false,
            false,
            DataChartMode::List,
            DataChartMode::List,
            true,
            0,
        );
        let card = expanded.browser_card.expect("browser card");
        assert!(expanded.history_card.bottom <= card.top);
        assert!(card.bottom <= expanded.export_card.top);
        assert_eq!(expanded.browser_rows.len(), 25);
        assert!(expanded.browser_prev.is_some());
        assert!(expanded.browser_next.is_some());
        let second = layout_for_browser(
            720.0,
            30,
            30,
            0,
            false,
            false,
            DataChartMode::List,
            DataChartMode::List,
            true,
            1,
        );
        assert_eq!(second.browser_rows.len(), 5);
        assert!(second.history_filter.is_some());
        assert!(second.history_toggle.is_some());
    }

    #[test]
    fn schedule_rows_cap_at_five_and_carry_chart_values() {
        let make = |index: usize| {
            let mut schedule = CleanupSchedule::new(
                format!("s{index}"),
                format!("Schedule {index}"),
                ScheduleTrigger::Interval { minutes: 60 },
                vec![norlith_core::operations::MemoryOperation::WorkingSets; index],
            );
            schedule.cooldown_minutes = 5;
            schedule.enabled = index % 2 == 0;
            schedule
        };
        let schedules: Vec<CleanupSchedule> = (1..=7).map(make).collect();
        let (rows, hidden) = schedule_visual_rows(&schedules);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 2);
        assert_eq!(rows[0].value, "Every 60 min");
        assert_eq!(rows[0].amount, Some(1.0));
        assert_eq!(rows[4].amount, Some(5.0));
        assert!((rows[4].fraction.unwrap() - 5.0 / 7.0).abs() < 0.001);
        let (empty, empty_hidden) = schedule_visual_rows(&[]);
        assert!(empty.is_empty());
        assert_eq!(empty_hidden, 0);
    }

    #[test]
    fn activity_layout_chart_modes_fit_wide_and_narrow_cards() {
        for mode in data_chart::DATA_CHART_MODES {
            for width_value in [760.0_f32, 420.0, 240.0, 160.0] {
                let layout = layout_for_modes(width_value, 7, 7, true, true, mode, mode);
                assert!(layout.history_card.right <= width_value + 0.001);
                assert!(layout.history_selector.left >= layout.history_card.left - 0.001);
                assert!(layout.history_selector.right <= layout.history_card.right + 0.001);
                assert!(layout.history_selector.bottom <= layout.history_body.top + 0.001);
                assert!(layout.history_body.bottom <= layout.history_card.bottom + 0.001);
                assert!(layout.record_rows.len() <= TOP_ITEMS);
                assert!(layout.history_more.is_some());
                for row in &layout.record_rows {
                    assert!(row.left >= layout.history_body.left - 0.001);
                    assert!(row.right <= layout.history_body.right + 0.001);
                    assert!(row.bottom <= layout.history_body.bottom + 0.001);
                }
                assert!(layout.schedules_selector.left >= layout.schedules_card.left - 0.001);
                assert!(layout.schedules_selector.right <= layout.schedules_card.right + 0.001);
                assert!(layout.schedules_selector.bottom <= layout.schedules_body.top + 0.001);
                assert!(layout.schedules_body.bottom <= layout.schedules_card.bottom + 0.001);
                assert!(layout.schedule_rows.len() <= TOP_ITEMS);
                assert!(layout.schedules_more.is_some());
                assert!(layout.add_schedule.bottom <= layout.schedules_selector.top + 0.001);
                for row in &layout.schedule_rows {
                    assert!(row.left >= layout.schedules_body.left - 0.001);
                    assert!(row.right <= layout.schedules_body.right + 0.001);
                    assert!(row.bottom <= layout.schedules_body.bottom + 0.001);
                }
                for pair in layout.schedule_rows.windows(2) {
                    assert!(pair[0].bottom <= pair[1].top + 0.001);
                }
                let history_segments: Vec<(DataChartMode, D2D_RECT_F)> =
                    data_chart::selector_rows(layout.history_selector)
                        .iter()
                        .flat_map(|row| row.segments.iter().copied())
                        .collect();
                assert_eq!(history_segments.len(), data_chart::DATA_CHART_MODES.len());
                for (_, segment) in &history_segments {
                    assert!(segment.left >= layout.history_selector.left - 0.001);
                    assert!(segment.right <= layout.history_selector.right + 0.001);
                    assert!(segment.top >= layout.history_selector.top - 0.001);
                    assert!(segment.bottom <= layout.history_selector.bottom + 0.001);
                }
                assert!(layout.content_height > layout.schedules_card.bottom);
            }
        }
    }

    #[test]
    fn cleanup_memory_units_match_across_activity_and_usage_pages() {
        let records = vec![
            activity_record(1_000, 7),
            ActivityRecord {
                started_at_ms: 2_000,
                finished_at_ms: 2_100,
                elapsed_ms: 100,
                available_before_bytes: 10 * 1024 * 1024,
                available_after_bytes: 3 * 1024 * 1024,
                succeeded_count: 1,
                failed_count: 0,
                source: crate::activity_store::ActivitySource::Manual,
                rows: Vec::new(),
            },
        ];
        let (activity_rows, _) = activity_record_rows(&records);
        let (usage_rows, _) = super::super::usage_history::activity_visual_rows(&records);
        assert_eq!(activity_rows.len(), 2);
        assert_eq!(usage_rows.len(), 2);
        for (activity_row, usage_row) in activity_rows.iter().zip(usage_rows.iter()) {
            assert_eq!(activity_row.value, usage_row.value);
        }
        assert_eq!(activity_rows[0].value, "+7 MB");
        assert_eq!(activity_rows[1].value, "-7 MB");
        let format = data_chart::ChartValueFormat::BinaryBytes;
        assert_eq!(format.format_value(7.0 * 1024.0 * 1024.0), "7 MB");
        assert_eq!(format.format_value(-2.0 * 1024.0 * 1024.0), "-2 MB");
    }

    #[test]
    fn unix_time_formats_as_local_timestamp_without_utc_suffix() {
        let text = format_time_ms(1_797_689_258_087);
        assert_eq!(text, crate::clock::local_timestamp_ms(1_797_689_258_087));
        assert_eq!(text.len(), 19);
        assert!(!text.contains("UTC"));
    }
}
