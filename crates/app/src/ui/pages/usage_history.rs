//! Dedicated usage-history page over the complete local usage archive,
//! recorded metric buckets and cleanup runs. Dates are UTC day buckets, and no
//! synthetic samples are added.

use std::collections::BTreeMap;

use norlith_core::memory::MemoryDisplay;
use norlith_core::usage::{
    civil_date_from_day, month_day_bounds, month_index, month_parts, AppForegroundSession,
    AppUsageSummary, CalendarDaySummary, MetricDelta, UsageRange,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::activity_store::ActivityRecord;
use crate::clock::local_timestamp_ms;
use crate::state::{PageCommand, UsageSort, UsageSortKey};
use crate::ui::charts;
use crate::ui::focus::FocusId;
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING,
    TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, ButtonKind, Canvas};

use super::{
    add_hit, draw_card_title, draw_page_heading, page_header_layout, paint_button_feedback,
    screen_rect, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const SUMMARY_CARDS: usize = 4;
const SUMMARY_HEIGHT: f32 = 88.0;
const ROW_HEIGHT: f32 = 48.0;
const CALENDAR_ROWS: usize = 6;
const CALENDAR_COLUMNS: usize = 7;
const CALENDAR_CELLS: usize = CALENDAR_ROWS * CALENDAR_COLUMNS;
const CALENDAR_CELL_HEIGHT: f32 = 34.0;
const WEEKDAY_LABELS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const PREVIOUS_MONTH_FOCUS: FocusId = FocusId::new("page-usage-prev-month");
const NEXT_MONTH_FOCUS: FocusId = FocusId::new("page-usage-next-month");
const TODAY_FOCUS: FocusId = FocusId::new("page-usage-today");
const SEARCH_FOCUS: FocusId = FocusId::new("page-usage-search");
const CLEAR_SEARCH_FOCUS: FocusId = FocusId::new("page-usage-search-clear");
const SORT_FOCUS: [FocusId; 5] = [
    FocusId::new("page-usage-sort-0"),
    FocusId::new("page-usage-sort-1"),
    FocusId::new("page-usage-sort-2"),
    FocusId::new("page-usage-sort-3"),
    FocusId::new("page-usage-sort-4"),
];
const SORT_DIRECTION_FOCUS: FocusId = FocusId::new("page-usage-sort-direction");
const EXPORT_CSV_FOCUS: FocusId = FocusId::new("page-usage-export-csv");
const EXPORT_JSON_FOCUS: FocusId = FocusId::new("page-usage-export-json");

/// Visible month and selected day for the Usage history calendar.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageCalendarState {
    pub visible_month: i64,
    pub selected_day: i64,
}

impl UsageCalendarState {
    pub fn new(today_day: i64) -> Self {
        let mut state = Self {
            visible_month: 0,
            selected_day: today_day,
        };
        state.select_day(today_day);
        state
    }

    /// Moves the visible month. When the selected day is not in the new month,
    /// the new month's first day becomes selected.
    pub fn navigate_month(&mut self, delta: i32) {
        self.visible_month = self.visible_month.saturating_add(i64::from(delta));
        if let Some((start, end)) = month_day_bounds(self.visible_month) {
            if self.selected_day < start || self.selected_day >= end {
                self.selected_day = start;
            }
        }
    }

    pub fn select_day(&mut self, day: i64) {
        self.selected_day = day;
        let date = civil_date_from_day(day);
        if let Some(index) = month_index(date.year, date.month) {
            self.visible_month = index;
        }
    }

    pub fn go_to_today(&mut self, today: i64) {
        self.select_day(today);
    }

    pub fn month_label(&self) -> String {
        let (year, month) = month_parts(self.visible_month);
        format!("{year:04}-{month:02}")
    }

    pub fn selected_date_label(&self) -> String {
        let date = civil_date_from_day(self.selected_day);
        format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageCalendarCell {
    pub bounds: D2D_RECT_F,
    pub day: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsageHistoryLayout {
    pub header: D2D_RECT_F,
    pub summary: [D2D_RECT_F; SUMMARY_CARDS],
    pub calendar_card: D2D_RECT_F,
    pub month_label: D2D_RECT_F,
    pub previous_month: D2D_RECT_F,
    pub next_month: D2D_RECT_F,
    pub today_button: D2D_RECT_F,
    pub weekdays: D2D_RECT_F,
    pub calendar_cells: [UsageCalendarCell; CALENDAR_CELLS],
    pub day_summary: D2D_RECT_F,
    pub toolbar_card: D2D_RECT_F,
    pub search_field: D2D_RECT_F,
    pub clear_search: D2D_RECT_F,
    pub export_csv: D2D_RECT_F,
    pub export_json: D2D_RECT_F,
    pub sort_label: D2D_RECT_F,
    pub sort_buttons: [D2D_RECT_F; 5],
    pub sort_direction: D2D_RECT_F,
    pub timeline_card: D2D_RECT_F,
    pub timeline_summary: D2D_RECT_F,
    pub timeline_rows: Vec<D2D_RECT_F>,
    pub apps_card: D2D_RECT_F,
    pub app_rows: Vec<D2D_RECT_F>,
    pub sessions_card: D2D_RECT_F,
    pub session_rows: Vec<D2D_RECT_F>,
    pub battery_card: D2D_RECT_F,
    pub battery_rows: Vec<D2D_RECT_F>,
    pub comparison_card: D2D_RECT_F,
    pub comparison_rows: Vec<D2D_RECT_F>,
    pub days_card: D2D_RECT_F,
    pub day_rows: Vec<D2D_RECT_F>,
    pub metrics_card: D2D_RECT_F,
    pub metrics_rows: Vec<D2D_RECT_F>,
    pub activity_card: D2D_RECT_F,
    pub activity_rows: Vec<D2D_RECT_F>,
    pub content_height: f32,
}

fn section_height(rows: usize) -> f32 {
    76.0 + rows.max(1) as f32 * ROW_HEIGHT + SPACE_3
}

fn timeline_height(rows: usize) -> f32 {
    112.0 + rows.max(1) as f32 * ROW_HEIGHT + SPACE_3
}

fn recorded_day_summaries(context: &PageContext<'_>) -> Vec<(i64, usize, u64)> {
    let snapshot = context.history.snapshot();
    let mut days: BTreeMap<i64, (usize, u64)> = BTreeMap::new();
    for metric in &snapshot.metrics {
        for bucket in &metric.days {
            let day = bucket.at.div_euclid(86_400);
            let entry = days.entry(day).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(bucket.aggregate.count);
        }
    }
    days.into_iter()
        .map(|(day, (metrics, count))| (day, metrics, count))
        .collect()
}

fn usage_days(context: &PageContext<'_>) -> Vec<CalendarDaySummary> {
    context.shell.usage_archive().recorded_calendar_days()
}

fn merged_days(context: &PageContext<'_>) -> Vec<(i64, usize, u64)> {
    let mut days: BTreeMap<i64, (usize, u64)> = recorded_day_summaries(context)
        .into_iter()
        .map(|(day, metrics, samples)| (day, (metrics, samples)))
        .collect();
    for day in usage_days(context) {
        days.entry(day.day).or_insert((0, 0));
    }
    days.into_iter()
        .map(|(day, (metrics, samples))| (day, metrics, samples))
        .collect()
}

fn foreground_apps(context: &PageContext<'_>) -> usize {
    context
        .shell
        .usage_archive()
        .apps
        .values()
        .filter(|app| app.foreground_ms > 0)
        .count()
}

fn matches_query(query: &str, values: &[&str]) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    values
        .iter()
        .any(|value| value.to_lowercase().contains(&needle))
}

fn app_sort_value(app: &AppUsageSummary, key: UsageSortKey) -> u64 {
    match key {
        UsageSortKey::Foreground => app.foreground_ms,
        UsageSortKey::Activations => app.observed_activations,
        UsageSortKey::Memory => app.peak_working_set_bytes,
        UsageSortKey::Cpu => app.cpu_time_ms,
        UsageSortKey::Name => 0,
    }
}

fn session_sort_value(session: &AppForegroundSession, key: UsageSortKey) -> u64 {
    match key {
        UsageSortKey::Foreground => session.duration_ms(),
        UsageSortKey::Activations => session.observed_activations,
        UsageSortKey::Memory => session.peak_working_set_bytes,
        UsageSortKey::Cpu => session.cpu_time_ms,
        UsageSortKey::Name => 0,
    }
}

fn sort_apps(apps: &mut [AppUsageSummary], sort: UsageSort) {
    apps.sort_by(|left, right| {
        let ordering = if sort.key == UsageSortKey::Name {
            left.display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase())
        } else {
            app_sort_value(left, sort.key).cmp(&app_sort_value(right, sort.key))
        };
        let ordering = if sort.descending {
            ordering.reverse()
        } else {
            ordering
        };
        ordering
            .then_with(|| {
                left.display_name
                    .to_lowercase()
                    .cmp(&right.display_name.to_lowercase())
            })
            .then_with(|| left.executable_key.cmp(&right.executable_key))
    });
}

fn sort_sessions(sessions: &mut [AppForegroundSession], sort: UsageSort) {
    sessions.sort_by(|left, right| {
        let ordering = if sort.key == UsageSortKey::Name {
            left.display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase())
        } else {
            session_sort_value(left, sort.key).cmp(&session_sort_value(right, sort.key))
        };
        let ordering = if sort.descending {
            ordering.reverse()
        } else {
            ordering
        };
        ordering
            .then_with(|| right.start_ms.cmp(&left.start_ms))
            .then_with(|| left.id.cmp(&right.id))
    });
}

fn filtered_apps(context: &PageContext<'_>) -> Vec<AppUsageSummary> {
    let archive = context.shell.usage_archive();
    let query = context.shell.usage_search_query();
    let sort = context.shell.usage_sort();
    let mut apps: Vec<AppUsageSummary> = archive
        .app_usage_in_range(UsageRange::AllTime)
        .into_iter()
        .filter(|app| {
            matches_query(
                &query,
                &[&app.display_name, &app.executable_key, &app.executable_path],
            )
        })
        .collect();
    sort_apps(&mut apps, sort);
    apps
}

fn filtered_sessions(
    archive: &norlith_core::usage::UsageStore,
    day: Option<i64>,
    query: &str,
    sort: UsageSort,
) -> Vec<AppForegroundSession> {
    let mut sessions: Vec<AppForegroundSession> = match day {
        Some(day) => archive
            .foreground_sessions_for_day(day)
            .into_iter()
            .cloned()
            .collect(),
        None => archive.foreground_sessions().to_vec(),
    };
    sessions.retain(|session| {
        matches_query(
            query,
            &[
                &session.display_name,
                &session.executable_key,
                &session.executable_path,
            ],
        )
    });
    sort_sessions(&mut sessions, sort);
    sessions
}

fn format_duration_ms(ms: u64) -> String {
    if ms >= 3_600_000 {
        format!("{:.1} h", ms as f64 / 3_600_000.0)
    } else if ms >= 60_000 {
        format!("{:.1} min", ms as f64 / 60_000.0)
    } else if ms >= 1_000 {
        format!("{:.1} s", ms as f64 / 1_000.0)
    } else {
        format!("{ms} ms")
    }
}

fn format_delta(delta: &MetricDelta) -> String {
    let sign = if delta.absolute_delta >= 0 { "+" } else { "-" };
    let value = delta.absolute_delta.unsigned_abs();
    match delta.percent_change {
        Some(percent) => format!("{sign}{value} ({percent:+.1}%)"),
        None => format!("{sign}{value} (baseline n/a)"),
    }
}

struct UsageRows {
    apps: Vec<String>,
    sessions: Vec<String>,
    battery: Vec<String>,
    comparison: Vec<String>,
    timeline: Vec<String>,
    timeline_subtitle: String,
}

fn usage_rows(context: &PageContext<'_>) -> UsageRows {
    let archive = context.shell.usage_archive();
    let query = context.shell.usage_search_query();
    let sort = context.shell.usage_sort();
    let calendar = context.shell.usage_calendar();
    let apps = filtered_apps(context)
        .into_iter()
        .map(|app| {
            format!(
                "{}  |  {} foreground  |  {} opens  |  peak {}  |  cpu {}",
                app.display_name,
                format_duration_ms(app.foreground_ms),
                app.observed_activations,
                MemoryDisplay::format_bytes(app.peak_working_set_bytes),
                format_duration_ms(app.cpu_time_ms)
            )
        })
        .collect();
    let all_sessions = filtered_sessions(&archive, None, &query, sort);
    let sessions = all_sessions
        .iter()
        .map(|session| {
            format!(
                "{}  |  {}  |  {}  |  {} opens  |  peak {}",
                local_timestamp_ms(session.start_ms as u64),
                session.display_name,
                format_duration_ms(session.duration_ms()),
                session.observed_activations,
                MemoryDisplay::format_bytes(session.peak_working_set_bytes)
            )
        })
        .collect();
    let selected_sessions = filtered_sessions(&archive, Some(calendar.selected_day), &query, sort);
    let timeline = selected_sessions
        .iter()
        .map(|session| {
            format!(
                "{}  |  {}  |  {}  |  {} opens  |  cpu {}  |  peak {}",
                local_timestamp_ms(session.start_ms as u64),
                session.display_name,
                format_duration_ms(session.duration_ms()),
                session.observed_activations,
                format_duration_ms(session.cpu_time_ms),
                MemoryDisplay::format_bytes(session.peak_working_set_bytes)
            )
        })
        .collect();
    let day = archive.calendar_day(calendar.selected_day);
    let timeline_subtitle = if day.has_data {
        format!(
            "{}  |  {} foreground  |  {} opens  |  {} apps  |  {} battery sessions  |  {} metric samples",
            calendar.selected_date_label(),
            format_duration_ms(day.foreground_ms),
            day.observed_activations,
            day.app_count,
            day.battery_sessions,
            day.metric_samples
        )
    } else {
        format!(
            "{}  |  No recorded app, battery or metric data on this day.",
            calendar.selected_date_label()
        )
    };
    let battery = archive
        .battery_sessions
        .iter()
        .rev()
        .filter(|session| query.trim().is_empty() || matches_query(&query, &[session.kind.name()]))
        .map(|session| {
            let percent = match (session.start_percent, session.end_percent) {
                (Some(start), Some(end)) => format!("{start:.0}% to {end:.0}%"),
                (Some(start), None) => format!("{start:.0}%"),
                _ => "charge unavailable".to_string(),
            };
            let watts = session
                .average_watts()
                .map(|watts| format!("{watts:.1} W"))
                .unwrap_or_else(|| "rate unavailable".to_string());
            format!(
                "{}  |  {}  |  {}  |  {}  |  {}",
                local_timestamp_ms(session.start_ms as u64),
                session.kind.name(),
                format_duration_ms(session.duration_ms()),
                percent,
                watts
            )
        })
        .collect();
    let comparison = archive
        .recorded_calendar_days()
        .last()
        .map(|latest| {
            let compare = archive.compare_ranges(
                UsageRange::Day(latest.day),
                UsageRange::Day(latest.day.saturating_sub(1)),
            );
            let date = civil_date_from_day(latest.day);
            vec![
                format!(
                    "{:04}-{:02}-{:02} vs previous day  |  foreground {}  |  opens {}",
                    date.year,
                    date.month,
                    date.day,
                    format_delta(&compare.foreground),
                    format_delta(&compare.observed_activations)
                ),
                format!(
                    "CPU time {}  |  battery discharging {}  |  metric samples {}",
                    format_delta(&compare.cpu_time),
                    format_delta(&compare.battery_discharging_duration),
                    format_delta(&compare.recorded_duration)
                ),
            ]
        })
        .unwrap_or_default();
    UsageRows {
        apps,
        sessions,
        battery,
        comparison,
        timeline,
        timeline_subtitle,
    }
}

fn calendar_month_cells(
    state: &UsageCalendarState,
    grid_left: f32,
    grid_top: f32,
    cell_width: f32,
) -> [UsageCalendarCell; CALENDAR_CELLS] {
    let bounds = month_day_bounds(state.visible_month);
    std::array::from_fn(|index| {
        let column = index % CALENDAR_COLUMNS;
        let row = index / CALENDAR_COLUMNS;
        let cell_bounds = rect(
            grid_left + column as f32 * cell_width + 1.0,
            grid_top + row as f32 * CALENDAR_CELL_HEIGHT + 1.0,
            grid_left + (column + 1) as f32 * cell_width - 1.0,
            grid_top + (row + 1) as f32 * CALENDAR_CELL_HEIGHT - 1.0,
        );
        let day = bounds.and_then(|(start, end)| {
            let weekday = (start + 4).rem_euclid(7) as i64;
            let day = start - weekday + index as i64;
            (day >= start && day < end).then_some(day)
        });
        UsageCalendarCell {
            bounds: cell_bounds,
            day,
        }
    })
}

pub fn layout(context: &PageContext<'_>) -> UsageHistoryLayout {
    let width = context.content_width.max(0.0);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let gap = SPACE_3;
    let card_width = ((width - gap) * 0.5).max(0.0);
    let summary = [
        rect(0.0, y, card_width, y + SUMMARY_HEIGHT),
        rect(card_width + gap, y, width, y + SUMMARY_HEIGHT),
        rect(
            0.0,
            y + SUMMARY_HEIGHT + gap,
            card_width,
            y + SUMMARY_HEIGHT * 2.0 + gap,
        ),
        rect(
            card_width + gap,
            y + SUMMARY_HEIGHT + gap,
            width,
            y + SUMMARY_HEIGHT * 2.0 + gap,
        ),
    ];
    y += SUMMARY_HEIGHT * 2.0 + gap + SECTION_GAP;

    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    let calendar_state = context.shell.usage_calendar();
    let calendar_top = y;
    let calendar_card = rect(0.0, calendar_top, width, calendar_top + 326.0);
    let next_month = rect(
        (inner_right - 48.0).max(inner_left),
        calendar_top + 10.0,
        inner_right,
        calendar_top + 40.0,
    );
    let today_button = rect(
        (next_month.left - 6.0 - 60.0).max(inner_left),
        calendar_top + 10.0,
        (next_month.left - 6.0).max(inner_left),
        calendar_top + 40.0,
    );
    let previous_month = rect(
        (today_button.left - 6.0 - 48.0).max(inner_left),
        calendar_top + 10.0,
        (today_button.left - 6.0).max(inner_left),
        calendar_top + 40.0,
    );
    let month_label = rect(
        inner_left,
        calendar_top + 14.0,
        (previous_month.left - SPACE_2).max(inner_left),
        calendar_top + 38.0,
    );
    let weekdays = rect(
        inner_left,
        calendar_top + 46.0,
        inner_right,
        calendar_top + 62.0,
    );
    let cell_width = inner_width / CALENDAR_COLUMNS as f32;
    let grid_top = calendar_top + 66.0;
    let calendar_cells = calendar_month_cells(&calendar_state, inner_left, grid_top, cell_width);
    let day_summary = rect(
        inner_left,
        grid_top + CALENDAR_ROWS as f32 * CALENDAR_CELL_HEIGHT + 8.0,
        inner_right,
        grid_top + CALENDAR_ROWS as f32 * CALENDAR_CELL_HEIGHT + 34.0,
    );
    y = calendar_card.bottom + SECTION_GAP;

    let toolbar_card = rect(0.0, y, width, y + 184.0);
    let clear_search = rect(
        (inner_right - 68.0).max(inner_left),
        y + 36.0,
        inner_right,
        y + 66.0,
    );
    let search_field = rect(
        inner_left,
        y + 36.0,
        (clear_search.left - SPACE_2).max(inner_left),
        y + 66.0,
    );
    let export_csv = rect(
        inner_left,
        y + 74.0,
        (inner_left + 136.0).min(inner_right),
        y + 104.0,
    );
    let export_json = rect(
        (export_csv.right + 6.0).min(inner_right),
        y + 74.0,
        (export_csv.right + 6.0 + 96.0).min(inner_right),
        y + 104.0,
    );
    let sort_label = rect(inner_left, y + 110.0, inner_right, y + 126.0);
    let sort_gap = 4.0;
    let sort_width = ((inner_width - sort_gap * 5.0) / 6.0).max(0.0);
    let sort_top = y + 128.0;
    let sort_buttons = std::array::from_fn(|index| {
        let left = inner_left + index as f32 * (sort_width + sort_gap);
        rect(
            left,
            sort_top,
            (left + sort_width).min(inner_right),
            sort_top + 32.0,
        )
    });
    let sort_direction = rect(
        (inner_left + 5.0 * (sort_width + sort_gap)).min(inner_right),
        sort_top,
        inner_right,
        sort_top + 32.0,
    );
    y = toolbar_card.bottom + SECTION_GAP;

    let rows = usage_rows(context);
    let snapshot = context.history.snapshot();
    let days = merged_days(context);
    let activity = context.shell.activity_records();

    let make_rows = |count: usize, start_y: f32| -> Vec<D2D_RECT_F> {
        (0..count)
            .map(|index| {
                let top = start_y + index as f32 * ROW_HEIGHT;
                rect(
                    SPACE_3,
                    top,
                    (width - SPACE_3).max(SPACE_3),
                    top + ROW_HEIGHT - 2.0,
                )
            })
            .collect()
    };

    let timeline_card = rect(0.0, y, width, y + timeline_height(rows.timeline.len()));
    let timeline_summary = rect(SPACE_3, y + 62.0, (width - SPACE_3).max(SPACE_3), y + 86.0);
    let timeline_rows = make_rows(rows.timeline.len(), y + 94.0);
    y = timeline_card.bottom + SECTION_GAP;

    let apps_card = rect(0.0, y, width, y + section_height(rows.apps.len()));
    let app_rows = make_rows(rows.apps.len().max(1), y + 66.0);
    y = apps_card.bottom + SECTION_GAP;

    let sessions_card = rect(0.0, y, width, y + section_height(rows.sessions.len()));
    let session_rows = make_rows(rows.sessions.len().max(1), y + 66.0);
    y = sessions_card.bottom + SECTION_GAP;

    let battery_card = rect(0.0, y, width, y + section_height(rows.battery.len()));
    let battery_rows = make_rows(rows.battery.len().max(1), y + 66.0);
    y = battery_card.bottom + SECTION_GAP;

    let comparison_card = rect(0.0, y, width, y + section_height(rows.comparison.len()));
    let comparison_rows = make_rows(rows.comparison.len().max(1), y + 66.0);
    y = comparison_card.bottom + SECTION_GAP;

    let days_card = rect(0.0, y, width, y + section_height(days.len()));
    let day_rows = make_rows(days.len().max(1), y + 66.0);
    y = days_card.bottom + SECTION_GAP;

    let metrics_card = rect(0.0, y, width, y + section_height(snapshot.metrics.len()));
    let metrics_rows = make_rows(snapshot.metrics.len().max(1), y + 66.0);
    y = metrics_card.bottom + SECTION_GAP;

    let activity_card = rect(0.0, y, width, y + section_height(activity.len()));
    let activity_rows = make_rows(activity.len().max(1), y + 66.0);
    let content_height = activity_card.bottom + BOTTOM_PADDING;

    UsageHistoryLayout {
        header,
        summary,
        calendar_card,
        month_label,
        previous_month,
        next_month,
        today_button,
        weekdays,
        calendar_cells,
        day_summary,
        toolbar_card,
        search_field,
        clear_search,
        export_csv,
        export_json,
        sort_label,
        sort_buttons,
        sort_direction,
        timeline_card,
        timeline_summary,
        timeline_rows,
        apps_card,
        app_rows,
        sessions_card,
        session_rows,
        battery_card,
        battery_rows,
        comparison_card,
        comparison_rows,
        days_card,
        day_rows,
        metrics_card,
        metrics_rows,
        activity_card,
        activity_rows,
        content_height,
    }
}

pub fn content_height(context: &PageContext<'_>) -> f32 {
    layout(context).content_height
}

pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = Vec::new();
    for (bounds, command, focus) in [
        (
            measured.previous_month,
            PageCommand::PreviousUsageMonth,
            PREVIOUS_MONTH_FOCUS,
        ),
        (
            measured.next_month,
            PageCommand::NextUsageMonth,
            NEXT_MONTH_FOCUS,
        ),
        (measured.today_button, PageCommand::UsageToday, TODAY_FOCUS),
    ] {
        add_hit(
            &mut hits,
            context,
            bounds,
            Action::Command(command),
            Some(focus),
        );
    }
    for cell in measured.calendar_cells {
        if let Some(day) = cell.day {
            add_hit(
                &mut hits,
                context,
                cell.bounds,
                Action::Command(PageCommand::SelectUsageDate { day }),
                None,
            );
        }
    }
    for (bounds, command, focus) in [
        (
            measured.search_field,
            PageCommand::BeginUsageSearchEdit,
            SEARCH_FOCUS,
        ),
        (
            measured.clear_search,
            PageCommand::ClearUsageSearch,
            CLEAR_SEARCH_FOCUS,
        ),
        (
            measured.export_csv,
            PageCommand::ExportUsage { json: false },
            EXPORT_CSV_FOCUS,
        ),
        (
            measured.export_json,
            PageCommand::ExportUsage { json: true },
            EXPORT_JSON_FOCUS,
        ),
        (
            measured.sort_direction,
            PageCommand::ToggleUsageSortDirection,
            SORT_DIRECTION_FOCUS,
        ),
    ] {
        add_hit(
            &mut hits,
            context,
            bounds,
            Action::Command(command),
            Some(focus),
        );
    }
    for (index, key) in UsageSortKey::ALL.iter().copied().enumerate() {
        if let Some(bounds) = measured.sort_buttons.get(index).copied() {
            add_hit(
                &mut hits,
                context,
                bounds,
                Action::Command(PageCommand::SetUsageSort(key)),
                Some(SORT_FOCUS[index]),
            );
        }
    }
    hits
}

fn draw_summary_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    label: &str,
    value: &str,
    detail: &str,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    canvas.card(bounds);
    let inner = rect(
        bounds.left + SPACE_3,
        bounds.top + SPACE_2,
        bounds.right - SPACE_3,
        bounds.bottom - SPACE_2,
    );
    canvas.text_caption(
        label,
        rect(inner.left, inner.top, inner.right, inner.top + 16.0),
        brush_ref(&canvas.brushes.muted),
    );
    canvas.text_heading(
        &charts::fit_text(value, width(inner), TYPE_HEADING),
        rect(inner.left, inner.top + 16.0, inner.right, inner.top + 44.0),
        brush_ref(&canvas.brushes.ink),
    );
    canvas.text_caption(
        &charts::fit_text(detail, width(inner), TYPE_CAPTION),
        rect(inner.left, inner.bottom - 16.0, inner.right, inner.bottom),
        brush_ref(&canvas.brushes.muted),
    );
}

fn draw_section_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_world: D2D_RECT_F,
    rows: &[D2D_RECT_F],
    title: &str,
    subtitle: &str,
    empty: &str,
    lines: &[String],
) {
    let card = screen_rect(context.viewport, card_world, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = rect(
        card.left + SPACE_3,
        card.top + 14.0,
        card.right - SPACE_3,
        card.top + 38.0,
    );
    draw_card_title(canvas, Icon::Activity, title_bounds, title);
    let subtitle_bounds = rect(
        card.left + SPACE_3,
        card.top + 40.0,
        card.right - SPACE_3,
        card.top + 58.0,
    );
    canvas.text_caption(
        &charts::fit_text(subtitle, width(subtitle_bounds), TYPE_CAPTION),
        subtitle_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    if lines.is_empty() {
        let empty_bounds = rows
            .first()
            .copied()
            .map(|row| screen_rect(context.viewport, row, context.scroll_offset))
            .unwrap_or(card);
        canvas.text_small(
            &charts::fit_text(empty, width(empty_bounds), TYPE_SMALL),
            empty_bounds,
            brush_ref(&canvas.brushes.muted),
        );
        return;
    }
    for (row_world, line) in rows.iter().zip(lines.iter()) {
        let row = screen_rect(context.viewport, *row_world, context.scroll_offset);
        if row.bottom <= card.top || row.top >= card.bottom {
            continue;
        }
        let clipped = rect(
            row.left,
            row.top.max(card.top + 60.0),
            row.right,
            row.bottom.min(card.bottom - SPACE_2),
        );
        if width(clipped) <= 0.0 || height(clipped) <= 0.0 {
            continue;
        }
        let max_chars = ((width(clipped) / (TYPE_SMALL * 0.56)).floor() as usize).max(4);
        let wrapped = charts::wrap_lines(line, max_chars, 2);
        for (index, text) in wrapped.iter().enumerate() {
            let top = clipped.top + index as f32 * 18.0;
            if top + 16.0 > clipped.bottom {
                break;
            }
            canvas.text_small(
                &charts::fit_text(text, width(clipped), TYPE_SMALL),
                rect(
                    clipped.left,
                    top,
                    clipped.right,
                    (top + 16.0).min(clipped.bottom),
                ),
                brush_ref(&canvas.brushes.ink),
            );
        }
        let rule = rect(
            clipped.left,
            clipped.bottom - 4.0,
            clipped.right,
            clipped.bottom - 3.0,
        );
        canvas.fill_rect(rule, brush_ref(&canvas.brushes.border));
    }
}

fn draw_calendar_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
    archive: &norlith_core::usage::UsageStore,
    calendar: &UsageCalendarState,
) {
    let card = screen_rect(
        context.viewport,
        measured.calendar_card,
        context.scroll_offset,
    );
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(
        context.viewport,
        rect(
            SPACE_4,
            measured.calendar_card.top + 12.0,
            measured.calendar_card.right - SPACE_4,
            measured.calendar_card.top + 38.0,
        ),
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Calendar, title_bounds, "Usage calendar");
    let label_bounds = screen_rect(
        context.viewport,
        measured.month_label,
        context.scroll_offset,
    );
    canvas.text_small(
        &calendar.month_label(),
        label_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    let nav = [
        (
            measured.previous_month,
            "Prev",
            PageCommand::PreviousUsageMonth,
            PREVIOUS_MONTH_FOCUS,
        ),
        (
            measured.today_button,
            "Today",
            PageCommand::UsageToday,
            TODAY_FOCUS,
        ),
        (
            measured.next_month,
            "Next",
            PageCommand::NextUsageMonth,
            NEXT_MONTH_FOCUS,
        ),
    ];
    for (world, label, command, focus) in nav {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        paint_button_feedback(
            canvas,
            context,
            bounds,
            label,
            ButtonKind::Secondary,
            Action::Command(command),
            Some(focus),
            true,
        );
    }
    let weeks = screen_rect(context.viewport, measured.weekdays, context.scroll_offset);
    for (column, label) in WEEKDAY_LABELS.iter().enumerate() {
        let left = weeks.left + width(weeks) * column as f32 / CALENDAR_COLUMNS as f32;
        let right = weeks.left + width(weeks) * (column + 1) as f32 / CALENDAR_COLUMNS as f32;
        canvas.text_caption_centered(
            label,
            rect(left, weeks.top, right, weeks.bottom),
            brush_ref(&canvas.brushes.muted),
        );
    }
    for cell in measured.calendar_cells {
        let Some(day) = cell.day else {
            continue;
        };
        let bounds = screen_rect(context.viewport, cell.bounds, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        let summary = archive.calendar_day(day);
        let selected = day == calendar.selected_day;
        let hovered = context.hover == Some(Action::Command(PageCommand::SelectUsageDate { day }));
        if selected {
            canvas.fill_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.accent_soft));
        } else if hovered {
            canvas.fill_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.card_hover));
        }
        let date = civil_date_from_day(day);
        canvas.text_caption_centered(
            &date.day.to_string(),
            rect(
                bounds.left,
                bounds.top + 3.0,
                bounds.right,
                bounds.top + 20.0,
            ),
            brush_ref(if selected || summary.has_data {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.faint
            }),
        );
        if summary.has_data {
            let dot = rect(
                bounds.left + width(bounds) * 0.5 - 2.0,
                bounds.bottom - 9.0,
                bounds.left + width(bounds) * 0.5 + 2.0,
                bounds.bottom - 5.0,
            );
            canvas.fill_round(dot, 2.0, brush_ref(&canvas.brushes.accent));
        }
    }
    let day_bounds = screen_rect(
        context.viewport,
        measured.day_summary,
        context.scroll_offset,
    );
    let day = archive.calendar_day(calendar.selected_day);
    let date = civil_date_from_day(calendar.selected_day);
    let line = if day.has_data {
        format!(
            "{:04}-{:02}-{:02}  |  {} foreground  |  {} opens  |  {} apps  |  {} battery sessions  |  {} metric samples",
            date.year,
            date.month,
            date.day,
            format_duration_ms(day.foreground_ms),
            day.observed_activations,
            day.app_count,
            day.battery_sessions,
            day.metric_samples
        )
    } else {
        format!(
            "{:04}-{:02}-{:02}  |  No recorded app, battery or metric data on this day.",
            date.year, date.month, date.day
        )
    };
    canvas.text_small(
        &charts::fit_text(&line, width(day_bounds), TYPE_SMALL),
        day_bounds,
        brush_ref(&canvas.brushes.ink),
    );
}

fn draw_toolbar_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
) {
    let card = screen_rect(
        context.viewport,
        measured.toolbar_card,
        context.scroll_offset,
    );
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(
        context.viewport,
        rect(
            SPACE_4,
            measured.toolbar_card.top + 10.0,
            measured.toolbar_card.right - SPACE_4,
            measured.toolbar_card.top + 34.0,
        ),
        context.scroll_offset,
    );
    draw_card_title(
        canvas,
        Icon::Search,
        title_bounds,
        "Search, sort and export",
    );
    let query = context.shell.usage_search_query();
    let editing = context.shell.usage_search_editing();
    let search = screen_rect(
        context.viewport,
        measured.search_field,
        context.scroll_offset,
    );
    if width(search) > 0.0 && height(search) > 0.0 {
        canvas.fill_round(
            search,
            RADIUS_CONTROL,
            brush_ref(if editing {
                &canvas.brushes.card_hover
            } else {
                &canvas.brushes.card_alt
            }),
        );
        canvas.stroke_round(
            search,
            RADIUS_CONTROL,
            brush_ref(if editing {
                &canvas.brushes.accent
            } else {
                &canvas.brushes.border
            }),
            1.0,
        );
        let text_bounds = rect(
            search.left + SPACE_2,
            search.top,
            search.right - SPACE_2,
            search.bottom,
        );
        if query.is_empty() && !editing {
            canvas.text_small(
                "Search foreground apps and sessions",
                text_bounds,
                brush_ref(&canvas.brushes.muted),
            );
        } else {
            canvas.text_small(
                &charts::fit_text(&query, width(text_bounds), TYPE_SMALL),
                text_bounds,
                brush_ref(&canvas.brushes.ink),
            );
        }
    }
    for (world, label, command, focus, kind) in [
        (
            measured.clear_search,
            "Clear",
            PageCommand::ClearUsageSearch,
            CLEAR_SEARCH_FOCUS,
            ButtonKind::Secondary,
        ),
        (
            measured.export_csv,
            "Export CSV",
            PageCommand::ExportUsage { json: false },
            EXPORT_CSV_FOCUS,
            ButtonKind::Secondary,
        ),
        (
            measured.export_json,
            "Export JSON",
            PageCommand::ExportUsage { json: true },
            EXPORT_JSON_FOCUS,
            ButtonKind::Secondary,
        ),
    ] {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        paint_button_feedback(
            canvas,
            context,
            bounds,
            label,
            kind,
            Action::Command(command),
            Some(focus),
            true,
        );
    }
    let sort_label = screen_rect(context.viewport, measured.sort_label, context.scroll_offset);
    let sort = context.shell.usage_sort();
    let label = format!(
        "Sort apps and sessions: {} ({})",
        sort.key.label(),
        if sort.descending { "desc" } else { "asc" }
    );
    canvas.text_caption(
        &charts::fit_text(&label, width(sort_label), TYPE_CAPTION),
        sort_label,
        brush_ref(&canvas.brushes.muted),
    );
    for (index, key) in UsageSortKey::ALL.iter().copied().enumerate() {
        let Some(world) = measured.sort_buttons.get(index).copied() else {
            continue;
        };
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        paint_button_feedback(
            canvas,
            context,
            bounds,
            key.label(),
            if key == sort.key {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            },
            Action::Command(PageCommand::SetUsageSort(key)),
            Some(SORT_FOCUS[index]),
            true,
        );
    }
    let direction = screen_rect(
        context.viewport,
        measured.sort_direction,
        context.scroll_offset,
    );
    paint_button_feedback(
        canvas,
        context,
        direction,
        if sort.descending { "Desc" } else { "Asc" },
        ButtonKind::Secondary,
        Action::Command(PageCommand::ToggleUsageSortDirection),
        Some(SORT_DIRECTION_FOCUS),
        true,
    );
}

fn draw_timeline_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
    subtitle: &str,
    rows: &[String],
) {
    let card = screen_rect(
        context.viewport,
        measured.timeline_card,
        context.scroll_offset,
    );
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(
        context.viewport,
        rect(
            SPACE_4,
            measured.timeline_card.top + 14.0,
            measured.timeline_card.right - SPACE_4,
            measured.timeline_card.top + 38.0,
        ),
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title_bounds, "Selected day timeline");
    let subtitle_bounds = screen_rect(
        context.viewport,
        measured.timeline_summary,
        context.scroll_offset,
    );
    canvas.text_small(
        &charts::fit_text(subtitle, width(subtitle_bounds), TYPE_SMALL),
        subtitle_bounds,
        brush_ref(&canvas.brushes.muted),
    );
    if rows.is_empty() {
        let empty_bounds = measured
            .timeline_rows
            .first()
            .copied()
            .map(|row| screen_rect(context.viewport, row, context.scroll_offset))
            .unwrap_or(card);
        canvas.text_small(
            "No foreground sessions recorded for this day with the current search.",
            rect(
                empty_bounds.left,
                empty_bounds.top,
                empty_bounds.right,
                empty_bounds.top + 24.0,
            ),
            brush_ref(&canvas.brushes.muted),
        );
        return;
    }
    for (row_world, line) in measured.timeline_rows.iter().zip(rows.iter()) {
        let row = screen_rect(context.viewport, *row_world, context.scroll_offset);
        if row.bottom <= card.top || row.top >= card.bottom {
            continue;
        }
        let clipped = rect(
            row.left,
            row.top.max(card.top + 90.0),
            row.right,
            row.bottom.min(card.bottom - SPACE_2),
        );
        if width(clipped) <= 0.0 || height(clipped) <= 0.0 {
            continue;
        }
        let max_chars = ((width(clipped) / (TYPE_SMALL * 0.56)).floor() as usize).max(4);
        let wrapped = charts::wrap_lines(line, max_chars, 2);
        for (index, text) in wrapped.iter().enumerate() {
            let top = clipped.top + index as f32 * 18.0;
            if top + 16.0 > clipped.bottom {
                break;
            }
            canvas.text_small(
                &charts::fit_text(text, width(clipped), TYPE_SMALL),
                rect(
                    clipped.left,
                    top,
                    clipped.right,
                    (top + 16.0).min(clipped.bottom),
                ),
                brush_ref(&canvas.brushes.ink),
            );
        }
    }
}

fn metric_lines(context: &PageContext<'_>) -> Vec<String> {
    let snapshot = context.history.snapshot();
    snapshot
        .metrics
        .into_iter()
        .map(|metric| {
            let unit = if metric.unit.is_empty() {
                ""
            } else {
                &metric.unit
            };
            let lifetime = metric.lifetime;
            let average = if lifetime.count > 0 {
                lifetime.sum / lifetime.count as f64
            } else {
                0.0
            };
            format!(
                "{}  |  {} raw  |  {} buckets  |  avg {:.1}{} ({:.1}..{:.1})",
                metric.metric,
                metric.raw.len(),
                metric.days.len(),
                average,
                if unit.is_empty() {
                    String::new()
                } else {
                    format!(" {unit}")
                },
                lifetime.min,
                lifetime.max
            )
        })
        .collect()
}

fn day_lines(context: &PageContext<'_>) -> Vec<String> {
    let archive_days: BTreeMap<i64, CalendarDaySummary> = usage_days(context)
        .into_iter()
        .map(|summary| (summary.day, summary))
        .collect();
    merged_days(context)
        .into_iter()
        .map(|(day, metrics, buckets)| {
            let date = civil_date_from_day(day);
            match archive_days.get(&day) {
                Some(summary) => format!(
                    "{:04}-{:02}-{:02}  |  {} foreground  |  {} opens  |  {} battery sessions  |  {} metric samples",
                    date.year,
                    date.month,
                    date.day,
                    format_duration_ms(summary.foreground_ms),
                    summary.observed_activations,
                    summary.battery_sessions,
                    summary.metric_samples
                ),
                None => format!(
                    "{:04}-{:02}-{:02}  |  {} metrics  |  {} rollup samples",
                    date.year, date.month, date.day, metrics, buckets
                ),
            }
        })
        .collect()
}

fn activity_lines(records: &[ActivityRecord]) -> Vec<String> {
    records
        .iter()
        .rev()
        .map(|record| {
            let status = if record.failed_count == 0 {
                "ok"
            } else {
                "partial"
            };
            let delta_mb = (record.available_after_bytes as i128
                - record.available_before_bytes as i128) as f64
                / (1024.0 * 1024.0);
            format!(
                "{}  |  {}  |  {} ops ({} failed)  |  {:+.1} MiB",
                local_timestamp_ms(record.started_at_ms),
                status,
                record.succeeded_count + record.failed_count,
                record.failed_count,
                delta_mb
            )
        })
        .collect()
}

pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let snapshot = context.history.snapshot();
    let archive = context.shell.usage_archive();
    let records = context.shell.activity_records();
    let days = merged_days(context);
    let raw_samples: usize = snapshot.metrics.iter().map(|metric| metric.raw.len()).sum();
    let summary = archive.period_summary(UsageRange::AllTime);
    let battery_summary = archive.battery_summary();
    let started = snapshot
        .started_at
        .map(|at| local_timestamp_ms(at.saturating_mul(1000) as u64))
        .unwrap_or_else(|| "Not recorded yet".to_string());

    draw_summary_card(
        canvas,
        context,
        measured.summary[0],
        "Foreground apps",
        &foreground_apps(context).to_string(),
        &format!(
            "{} tracked apps  |  {} foreground",
            archive.apps.len(),
            format_duration_ms(summary.foreground_ms)
        ),
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[1],
        "Battery sessions",
        &battery_summary.total_sessions.to_string(),
        &format!(
            "{} on battery  |  {} completed",
            format_duration_ms(
                battery_summary
                    .total_on_battery_seconds
                    .saturating_mul(1000)
            ),
            battery_summary.completed_sessions
        ),
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[2],
        "Stored raw samples",
        &raw_samples.to_string(),
        "Kept by local metric history",
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[3],
        "Recorded days",
        &days.len().to_string(),
        &format!("Since {started}"),
    );

    let calendar = context.shell.usage_calendar();
    draw_calendar_card(canvas, context, &measured, &archive, &calendar);
    draw_toolbar_card(canvas, context, &measured);
    let rows = usage_rows(context);
    draw_timeline_card(
        canvas,
        context,
        &measured,
        &rows.timeline_subtitle,
        &rows.timeline,
    );
    draw_section_card(
        canvas,
        context,
        measured.apps_card,
        &measured.app_rows,
        "Foreground apps",
        "Every matching tracked app, sorted by the selected column.",
        "No foreground app usage matches the current search.",
        &rows.apps,
    );
    draw_section_card(
        canvas,
        context,
        measured.sessions_card,
        &measured.session_rows,
        "Foreground sessions",
        "Every recorded session matching the search, sorted by the selected column.",
        "No foreground sessions match the current search.",
        &rows.sessions,
    );
    draw_section_card(
        canvas,
        context,
        measured.battery_card,
        &measured.battery_rows,
        "Battery sessions",
        "Real charge, duration and rate readings; unavailable fields stay absent.",
        "No battery sessions have been recorded yet.",
        &rows.battery,
    );
    draw_section_card(
        canvas,
        context,
        measured.comparison_card,
        &measured.comparison_rows,
        "Recent comparison",
        "Latest recorded day against the previous day, using only recorded data.",
        "No recorded days to compare yet.",
        &rows.comparison,
    );
    let day_lines = day_lines(context);
    draw_section_card(
        canvas,
        context,
        measured.days_card,
        &measured.day_rows,
        "Recorded days",
        "Days with any recorded app, battery or metric data.",
        "No recorded day buckets yet.",
        &day_lines,
    );
    let metric_lines = metric_lines(context);
    draw_section_card(
        canvas,
        context,
        measured.metrics_card,
        &measured.metrics_rows,
        "Metric archive",
        "Every locally recorded metric family and lifetime span.",
        "No metric history has been recorded yet.",
        &metric_lines,
    );
    let activity = activity_lines(&records);
    draw_section_card(
        canvas,
        context,
        measured.activity_card,
        &measured.activity_rows,
        "Cleanup run log",
        "Actual cleanup runs, newest first.",
        "No cleanup runs recorded yet.",
        &activity,
    );

    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::usage::{month_index, UsageStore};

    #[test]
    fn section_height_stays_positive_and_grows_with_rows() {
        assert!(section_height(0) > 76.0);
        assert!(section_height(3) > section_height(1));
        assert!(timeline_height(2) > timeline_height(0));
        assert!(
            ROW_HEIGHT > TYPE_CAPTION && ROW_HEIGHT > TYPE_SMALL && SUMMARY_HEIGHT > TYPE_HEADING
        );
        assert!(SPACE_1 > 0.0 && SPACE_2 > SPACE_1 && SPACE_3 > SPACE_2 && SPACE_4 > SPACE_3);
    }

    #[test]
    fn duration_formatting_keeps_units_readable() {
        assert_eq!(format_duration_ms(500), "500 ms");
        assert_eq!(format_duration_ms(2_500), "2.5 s");
        assert_eq!(format_duration_ms(120_000), "2.0 min");
        assert_eq!(format_duration_ms(7_200_000), "2.0 h");
    }

    #[test]
    fn usage_calendar_starts_on_today_and_navigates_months() {
        let mut state = UsageCalendarState::new(20_000);
        assert_eq!(state.selected_day, 20_000);
        assert_eq!(state.month_label().len(), 7);
        let original_month = state.visible_month;
        state.navigate_month(-1);
        assert_eq!(state.visible_month, original_month - 1);
        let (year, month) = month_parts(state.visible_month);
        assert_eq!(
            state.selected_day,
            month_day_bounds(month_index(year, month).unwrap())
                .unwrap()
                .0
        );
        state.navigate_month(1);
        assert_eq!(state.visible_month, original_month);
        state.select_day(20_010);
        let selected = civil_date_from_day(20_010);
        assert_eq!(
            state.selected_date_label(),
            format!(
                "{:04}-{:02}-{:02}",
                selected.year, selected.month, selected.day
            )
        );
        state.go_to_today(20_000);
        assert_eq!(state.selected_day, 20_000);
    }

    #[test]
    fn calendar_grid_has_six_weeks_and_only_current_month_days() {
        let state = UsageCalendarState::new(20_000);
        let cells = calendar_month_cells(&state, 0.0, 0.0, 40.0);
        assert_eq!(cells.len(), 42);
        let days: Vec<i64> = cells.iter().filter_map(|cell| cell.day).collect();
        assert_eq!(
            days.first().copied(),
            Some(month_day_bounds(state.visible_month).unwrap().0)
        );
        assert!(days.windows(2).all(|pair| pair[1] == pair[0] + 1));
        assert!(cells[41].bounds.bottom > cells[0].bounds.bottom);
    }

    #[test]
    fn app_sorting_respects_key_and_direction() {
        let make = |name: &str, foreground: u64| AppUsageSummary {
            executable_key: name.to_string(),
            executable_path: String::new(),
            display_name: name.to_string(),
            foreground_ms: foreground,
            observed_activations: 0,
            peak_working_set_bytes: 0,
            working_set_byte_ms: 0,
            cpu_time_ms: 0,
        };
        let mut apps = vec![make("beta", 10), make("alpha", 30)];
        sort_apps(
            &mut apps,
            UsageSort {
                key: UsageSortKey::Foreground,
                descending: true,
            },
        );
        assert_eq!(apps[0].display_name, "alpha");
        sort_apps(
            &mut apps,
            UsageSort {
                key: UsageSortKey::Name,
                descending: false,
            },
        );
        assert_eq!(apps[0].display_name, "alpha");
        sort_apps(
            &mut apps,
            UsageSort {
                key: UsageSortKey::Name,
                descending: true,
            },
        );
        assert_eq!(apps[0].display_name, "beta");
    }

    #[test]
    fn search_matches_case_insensitively_and_ignores_blanks() {
        assert!(matches_query("", &["anything"]));
        assert!(matches_query("  CODE ", &["Visual Studio Code"]));
        assert!(!matches_query("firefox", &["Notepad"]));
    }

    #[test]
    fn empty_archive_has_no_timeline_day_data() {
        let archive = UsageStore::new(1);
        assert!(!archive.calendar_day(0).has_data);
        assert!(archive.recorded_calendar_days().is_empty());
    }
}
