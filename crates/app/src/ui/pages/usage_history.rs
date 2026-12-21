//! Dedicated usage-history page over the complete local usage archive,
//! recorded metric buckets and cleanup runs. Dates are UTC day buckets, and no
//! synthetic samples are added.

use std::collections::BTreeMap;

use norlith_core::memory::MemoryDisplay;
use norlith_core::usage::{
    civil_date_from_day, month_day_bounds, month_index, month_parts, AppForegroundSession,
    AppUsageSummary, CalendarDaySummary, MetricDelta, UsageRange, UsageStore,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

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
use crate::ui::widgets::{brush_ref, height, rect, width, ButtonKind, Canvas, TextAlign};

use super::{
    add_hit, draw_bar_row, draw_card_title, draw_page_heading, page_header_layout,
    paint_button_feedback, screen_rect, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING,
    SECTION_GAP,
};

const SUMMARY_CARDS: usize = 4;
const SUMMARY_HEIGHT: f32 = 88.0;
const ROW_HEIGHT: f32 = 44.0;
const DAY_APP_ROW_HEIGHT: f32 = 30.0;
const CALENDAR_ROWS: usize = 6;
const CALENDAR_COLUMNS: usize = 7;
const CALENDAR_CELLS: usize = CALENDAR_ROWS * CALENDAR_COLUMNS;
const CALENDAR_CELL_HEIGHT: f32 = 32.0;
const CALENDAR_CARD_HEIGHT: f32 = 334.0;
const TOOLBAR_CARD_HEIGHT: f32 = 164.0;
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
struct VisualRow {
    label: String,
    value: String,
    detail: String,
    fraction: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct UsageVisuals {
    apps: Vec<VisualRow>,
    sessions: Vec<VisualRow>,
    battery: Vec<VisualRow>,
    comparison: Vec<VisualRow>,
    day_apps: Vec<VisualRow>,
    timeline_sessions: Vec<VisualRow>,
    days: Vec<VisualRow>,
    metrics: Vec<VisualRow>,
    activity: Vec<VisualRow>,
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
    pub timeline_apps_label: Option<D2D_RECT_F>,
    pub timeline_sessions_label: Option<D2D_RECT_F>,
    pub timeline_day_app_rows: Vec<D2D_RECT_F>,
    pub timeline_rows: Vec<D2D_RECT_F>,
    pub timeline_message: Option<D2D_RECT_F>,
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
    62.0 + rows.max(1) as f32 * ROW_HEIGHT + SPACE_3
}

fn timeline_height_for(day_apps: usize, sessions: usize) -> f32 {
    if day_apps == 0 && sessions == 0 {
        return 68.0 + 28.0 + SPACE_3;
    }
    let mut height = 68.0;
    if day_apps > 0 {
        height += 18.0 + day_apps as f32 * DAY_APP_ROW_HEIGHT + SPACE_1;
    }
    if sessions > 0 {
        height += 18.0 + sessions as f32 * ROW_HEIGHT;
    }
    height + SPACE_3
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

fn merged_days(context: &PageContext<'_>) -> Vec<(i64, usize, u64)> {
    let mut days: BTreeMap<i64, (usize, u64)> = recorded_day_summaries(context)
        .into_iter()
        .map(|(day, metrics, samples)| (day, (metrics, samples)))
        .collect();
    for day in context.shell.usage_archive().recorded_calendar_days() {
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
    archive: &UsageStore,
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

fn format_clock(ms: i64) -> String {
    let full = local_timestamp_ms(ms.max(0) as u64);
    match full.split_once(' ') {
        Some((_, time)) => time.chars().take(5).collect(),
        None => full,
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

fn normalized_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn bar_fraction_u64(value: u64, max: u64) -> f32 {
    if max == 0 {
        0.0
    } else {
        (value.min(max) as f32 / max as f32).clamp(0.0, 1.0)
    }
}

fn comparison_fraction(delta: &MetricDelta) -> Option<f32> {
    delta
        .percent_change
        .filter(|percent| percent.is_finite())
        .map(|percent| ((percent.abs() / 100.0) as f32).clamp(0.0, 1.0))
}

fn selected_day_app_rows(sessions: &[AppForegroundSession]) -> Vec<VisualRow> {
    let mut grouped: BTreeMap<String, (String, u64, u64, u64, u64)> = BTreeMap::new();
    for session in sessions {
        let entry = grouped
            .entry(session.executable_key.clone())
            .or_insert_with(|| (session.display_name.clone(), 0, 0, 0, 0));
        entry.1 = entry.1.saturating_add(session.duration_ms());
        entry.2 = entry.2.saturating_add(session.observed_activations);
        entry.3 = entry.3.saturating_add(session.cpu_time_ms);
        entry.4 = entry.4.max(session.peak_working_set_bytes);
    }
    let mut totals: Vec<(String, u64, u64, u64, u64)> = grouped.into_values().collect();
    totals.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.to_lowercase().cmp(&right.0.to_lowercase()))
    });
    let max = totals.iter().map(|total| total.1).max().unwrap_or(0);
    totals
        .into_iter()
        .map(|(label, duration, opens, cpu, peak)| VisualRow {
            label,
            value: format_duration_ms(duration),
            detail: format!(
                "{opens} opens · cpu {} · peak {}",
                format_duration_ms(cpu),
                MemoryDisplay::format_bytes(peak)
            ),
            fraction: Some(bar_fraction_u64(duration, max)),
        })
        .collect()
}

fn session_visual_rows(sessions: &[AppForegroundSession]) -> Vec<VisualRow> {
    let max = sessions
        .iter()
        .map(AppForegroundSession::duration_ms)
        .max()
        .unwrap_or(0);
    sessions
        .iter()
        .map(|session| {
            let duration = session.duration_ms();
            VisualRow {
                label: format!(
                    "{}  {}",
                    format_clock(session.start_ms),
                    session.display_name
                ),
                value: format_duration_ms(duration),
                detail: format!(
                    "{} opens · cpu {} · peak {}",
                    session.observed_activations,
                    format_duration_ms(session.cpu_time_ms),
                    MemoryDisplay::format_bytes(session.peak_working_set_bytes)
                ),
                fraction: Some(bar_fraction_u64(duration, max)),
            }
        })
        .collect()
}

fn battery_visual_rows(archive: &UsageStore, query: &str) -> Vec<VisualRow> {
    archive
        .battery_sessions
        .iter()
        .rev()
        .filter(|session| query.trim().is_empty() || matches_query(query, &[session.kind.name()]))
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
            VisualRow {
                label: format!(
                    "{} · {}",
                    local_timestamp_ms(session.start_ms as u64),
                    session.kind.name()
                ),
                value: format_duration_ms(session.duration_ms()),
                detail: format!("{percent} · {watts}"),
                fraction: None,
            }
        })
        .collect()
}

fn comparison_visual_rows(archive: &UsageStore) -> Vec<VisualRow> {
    let recorded = archive.recorded_calendar_days();
    let Some(latest) = recorded.last() else {
        return Vec::new();
    };
    let compare = archive.compare_ranges(
        UsageRange::Day(latest.day),
        UsageRange::Day(latest.day.saturating_sub(1)),
    );
    let entries: [(&str, &MetricDelta); 5] = [
        ("Foreground", &compare.foreground),
        ("Opens", &compare.observed_activations),
        ("CPU time", &compare.cpu_time),
        ("Battery discharging", &compare.battery_discharging_duration),
        ("Metric samples", &compare.recorded_duration),
    ];
    entries
        .into_iter()
        .map(|(label, delta)| VisualRow {
            label: label.to_string(),
            value: format_delta(delta),
            detail: format!("now {} · before {}", delta.current, delta.baseline),
            fraction: comparison_fraction(delta),
        })
        .collect()
}

fn day_visual_rows(context: &PageContext<'_>, archive: &UsageStore) -> Vec<VisualRow> {
    let archive_days: BTreeMap<i64, CalendarDaySummary> = archive
        .recorded_calendar_days()
        .into_iter()
        .map(|summary| (summary.day, summary))
        .collect();
    let max_foreground = archive_days
        .values()
        .map(|summary| summary.foreground_ms)
        .max()
        .unwrap_or(0);
    merged_days(context)
        .into_iter()
        .map(|(day, metrics, buckets)| {
            let date = civil_date_from_day(day);
            let label = format!("{:04}-{:02}-{:02}", date.year, date.month, date.day);
            match archive_days.get(&day) {
                Some(summary) => VisualRow {
                    label,
                    value: format_duration_ms(summary.foreground_ms),
                    detail: format!(
                        "{} opens · {} battery · {} metric samples",
                        summary.observed_activations,
                        summary.battery_sessions,
                        summary.metric_samples
                    ),
                    fraction: Some(bar_fraction_u64(summary.foreground_ms, max_foreground)),
                },
                None => VisualRow {
                    label,
                    value: format!("{buckets} rollup samples"),
                    detail: format!("{metrics} metrics · no foreground data"),
                    fraction: None,
                },
            }
        })
        .collect()
}

fn metric_visual_rows(context: &PageContext<'_>) -> Vec<VisualRow> {
    let snapshot = context.history.snapshot();
    snapshot
        .metrics
        .into_iter()
        .map(|metric| {
            let unit = metric.unit.trim();
            let lifetime = metric.lifetime;
            let average = if lifetime.count > 0 {
                lifetime.sum / lifetime.count as f64
            } else {
                0.0
            };
            let value = if unit.is_empty() {
                format!("avg {average:.1}")
            } else {
                format!("avg {average:.1} {unit}")
            };
            VisualRow {
                label: metric.metric,
                value,
                detail: format!(
                    "{} raw · {} buckets · {:.1}..{:.1}",
                    metric.raw.len(),
                    metric.days.len(),
                    lifetime.min,
                    lifetime.max
                ),
                fraction: None,
            }
        })
        .collect()
}

fn activity_visual_rows(records: &[ActivityRecord]) -> Vec<VisualRow> {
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
            VisualRow {
                label: format!("{} · {status}", local_timestamp_ms(record.started_at_ms)),
                value: format!("{delta_mb:+.1} MiB"),
                detail: format!(
                    "{} ops · {} failed",
                    record.succeeded_count + record.failed_count,
                    record.failed_count
                ),
                fraction: None,
            }
        })
        .collect()
}

fn usage_visuals(context: &PageContext<'_>) -> UsageVisuals {
    let archive = context.shell.usage_archive();
    let query = context.shell.usage_search_query();
    let sort = context.shell.usage_sort();
    let calendar = context.shell.usage_calendar();
    let filtered = filtered_apps(context);
    let max_foreground = filtered
        .iter()
        .map(|app| app.foreground_ms)
        .max()
        .unwrap_or(0);
    let apps = filtered
        .iter()
        .map(|app| VisualRow {
            label: app.display_name.clone(),
            value: format_duration_ms(app.foreground_ms),
            detail: format!(
                "{} opens · peak {} · cpu {}",
                app.observed_activations,
                MemoryDisplay::format_bytes(app.peak_working_set_bytes),
                format_duration_ms(app.cpu_time_ms)
            ),
            fraction: Some(bar_fraction_u64(app.foreground_ms, max_foreground)),
        })
        .collect();
    let all_sessions = filtered_sessions(&archive, None, &query, sort);
    let sessions = session_visual_rows(&all_sessions);
    let selected_sessions = filtered_sessions(&archive, Some(calendar.selected_day), &query, sort);
    let day_apps = selected_day_app_rows(&selected_sessions);
    let timeline_sessions = session_visual_rows(&selected_sessions);
    let battery = battery_visual_rows(&archive, &query);
    let comparison = comparison_visual_rows(&archive);
    let days = day_visual_rows(context, &archive);
    let metrics = metric_visual_rows(context);
    let activity = activity_visual_rows(&context.shell.activity_records());
    UsageVisuals {
        apps,
        sessions,
        battery,
        comparison,
        day_apps,
        timeline_sessions,
        days,
        metrics,
        activity,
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

fn calendar_dot_bounds(cell: D2D_RECT_F) -> D2D_RECT_F {
    let center_x = cell.left + width(cell) * 0.5;
    rect(
        center_x - 2.0,
        cell.bottom - 9.0,
        center_x + 2.0,
        cell.bottom - 5.0,
    )
}

fn summary_column_rects(bounds: D2D_RECT_F, count: usize) -> Vec<D2D_RECT_F> {
    if count == 0 || width(bounds) <= 0.0 {
        return Vec::new();
    }
    let each = width(bounds) / count as f32;
    (0..count)
        .map(|index| {
            let left = bounds.left + each * index as f32;
            let right = if index + 1 == count {
                bounds.right
            } else {
                (bounds.left + each * (index + 1) as f32 - SPACE_2).max(left)
            };
            rect(left, bounds.top, right.min(bounds.right), bounds.bottom)
        })
        .collect()
}

fn export_button_bounds(
    inner_left: f32,
    inner_right: f32,
    top: f32,
    button_height: f32,
) -> (D2D_RECT_F, D2D_RECT_F) {
    let inner_width = (inner_right - inner_left).max(0.0);
    let gap = 6.0;
    let (csv_width, json_width) = if inner_width < 250.0 {
        let each = ((inner_width - gap) * 0.5).max(0.0);
        (each, each)
    } else {
        let csv = 136.0_f32.min(inner_width);
        let json = 96.0_f32.min((inner_width - gap - csv).max(0.0));
        (csv, json)
    };
    let csv = rect(
        inner_left,
        top,
        (inner_left + csv_width).min(inner_right),
        top + button_height,
    );
    let json_left = (csv.right + gap).min(inner_right);
    let json = rect(
        json_left,
        top,
        (json_left + json_width).min(inner_right),
        top + button_height,
    );
    (csv, json)
}

fn selected_day_summary_items(date_label: &str, day: &CalendarDaySummary) -> Vec<String> {
    let mut items = vec![date_label.to_string()];
    if day.has_data {
        items.push(format!(
            "{} foreground",
            format_duration_ms(day.foreground_ms)
        ));
        items.push(format!("{} opens", day.observed_activations));
        items.push(format!("{} apps", day.app_count));
        items.push(format!("{} battery", day.battery_sessions));
        items.push(format!("{} samples", day.metric_samples));
    } else {
        items.push("No recorded data on this day.".to_string());
    }
    items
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
    let calendar_card = rect(
        0.0,
        calendar_top,
        width,
        calendar_top + CALENDAR_CARD_HEIGHT,
    );
    let nav_top = calendar_top + 42.0;
    let next_month = rect(
        (inner_right - 64.0).max(inner_left),
        nav_top,
        inner_right,
        nav_top + 30.0,
    );
    let today_button = rect(
        (next_month.left - 6.0 - 76.0).max(inner_left),
        nav_top,
        (next_month.left - 6.0).max(inner_left),
        nav_top + 30.0,
    );
    let previous_month = rect(
        (today_button.left - 6.0 - 64.0).max(inner_left),
        nav_top,
        (today_button.left - 6.0).max(inner_left),
        nav_top + 30.0,
    );
    let month_label = rect(
        inner_left,
        nav_top + 6.0,
        (previous_month.left - SPACE_2).max(inner_left),
        nav_top + 24.0,
    );
    let weekdays = rect(
        inner_left,
        calendar_top + 78.0,
        inner_right,
        calendar_top + 94.0,
    );
    let cell_width = inner_width / CALENDAR_COLUMNS as f32;
    let grid_top = calendar_top + 98.0;
    let calendar_cells = calendar_month_cells(&calendar_state, inner_left, grid_top, cell_width);
    let day_summary_top = grid_top + CALENDAR_ROWS as f32 * CALENDAR_CELL_HEIGHT + 6.0;
    let day_summary = rect(
        inner_left,
        day_summary_top,
        inner_right,
        day_summary_top + 26.0,
    );
    y = calendar_card.bottom + SECTION_GAP;

    let toolbar_card = rect(0.0, y, width, y + TOOLBAR_CARD_HEIGHT);
    let clear_search = rect(
        (inner_right - 68.0).max(inner_left),
        y + 38.0,
        inner_right,
        y + 66.0,
    );
    let search_field = rect(
        inner_left,
        y + 38.0,
        (clear_search.left - SPACE_2).max(inner_left),
        y + 66.0,
    );
    let (export_csv, export_json) = export_button_bounds(inner_left, inner_right, y + 72.0, 28.0);
    let sort_label = rect(inner_left, y + 106.0, inner_right, y + 122.0);
    let sort_gap = 4.0;
    let sort_width = ((inner_width - sort_gap * 5.0) / 6.0).max(0.0);
    let sort_top = y + 124.0;
    let sort_buttons = std::array::from_fn(|index| {
        let left = inner_left + index as f32 * (sort_width + sort_gap);
        rect(
            left,
            sort_top,
            (left + sort_width).min(inner_right),
            sort_top + 28.0,
        )
    });
    let sort_direction = rect(
        (inner_left + 5.0 * (sort_width + sort_gap)).min(inner_right),
        sort_top,
        inner_right,
        sort_top + 28.0,
    );
    y = toolbar_card.bottom + SECTION_GAP;

    let visuals = usage_visuals(context);
    let row_left = SPACE_4.min(width);
    let row_right = (width - SPACE_4).max(row_left);
    let make_rows = |count: usize, start_y: f32| -> Vec<D2D_RECT_F> {
        (0..count)
            .map(|index| {
                let top = start_y + index as f32 * ROW_HEIGHT;
                rect(row_left, top, row_right, top + ROW_HEIGHT)
            })
            .collect()
    };

    let timeline_top = y;
    let timeline_summary = rect(
        row_left,
        timeline_top + 40.0,
        row_right,
        timeline_top + 62.0,
    );
    let mut body_y = timeline_top + 68.0;
    let mut timeline_apps_label = None;
    let mut timeline_sessions_label = None;
    let mut timeline_day_app_rows = Vec::new();
    let mut timeline_rows = Vec::new();
    let timeline_message;
    if visuals.day_apps.is_empty() && visuals.timeline_sessions.is_empty() {
        timeline_message = Some(rect(row_left, body_y, row_right, body_y + 28.0));
        body_y += 28.0;
    } else {
        timeline_message = None;
        if !visuals.day_apps.is_empty() {
            timeline_apps_label = Some(rect(row_left, body_y, row_right, body_y + 16.0));
            body_y += 18.0;
            timeline_day_app_rows = (0..visuals.day_apps.len())
                .map(|index| {
                    let top = body_y + index as f32 * DAY_APP_ROW_HEIGHT;
                    rect(row_left, top, row_right, top + DAY_APP_ROW_HEIGHT)
                })
                .collect();
            body_y += visuals.day_apps.len() as f32 * DAY_APP_ROW_HEIGHT + SPACE_1;
        }
        if !visuals.timeline_sessions.is_empty() {
            timeline_sessions_label = Some(rect(row_left, body_y, row_right, body_y + 16.0));
            body_y += 18.0;
            timeline_rows = make_rows(visuals.timeline_sessions.len(), body_y);
            body_y += visuals.timeline_sessions.len() as f32 * ROW_HEIGHT;
        }
    }
    let timeline_card = rect(0.0, timeline_top, width, body_y + SPACE_3);
    debug_assert!(
        (timeline_card.bottom
            - timeline_top
            - timeline_height_for(visuals.day_apps.len(), visuals.timeline_sessions.len()))
        .abs()
            < 0.01
    );
    y = timeline_card.bottom + SECTION_GAP;

    let apps_card = rect(0.0, y, width, y + section_height(visuals.apps.len()));
    let app_rows = make_rows(visuals.apps.len().max(1), y + 62.0);
    y = apps_card.bottom + SECTION_GAP;

    let sessions_card = rect(0.0, y, width, y + section_height(visuals.sessions.len()));
    let session_rows = make_rows(visuals.sessions.len().max(1), y + 62.0);
    y = sessions_card.bottom + SECTION_GAP;

    let battery_card = rect(0.0, y, width, y + section_height(visuals.battery.len()));
    let battery_rows = make_rows(visuals.battery.len().max(1), y + 62.0);
    y = battery_card.bottom + SECTION_GAP;

    let comparison_card = rect(0.0, y, width, y + section_height(visuals.comparison.len()));
    let comparison_rows = make_rows(visuals.comparison.len().max(1), y + 62.0);
    y = comparison_card.bottom + SECTION_GAP;

    let days_card = rect(0.0, y, width, y + section_height(visuals.days.len()));
    let day_rows = make_rows(visuals.days.len().max(1), y + 62.0);
    y = days_card.bottom + SECTION_GAP;

    let metrics_card = rect(0.0, y, width, y + section_height(visuals.metrics.len()));
    let metrics_rows = make_rows(visuals.metrics.len().max(1), y + 62.0);
    y = metrics_card.bottom + SECTION_GAP;

    let activity_card = rect(0.0, y, width, y + section_height(visuals.activity.len()));
    let activity_rows = make_rows(visuals.activity.len().max(1), y + 62.0);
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
        timeline_apps_label,
        timeline_sessions_label,
        timeline_day_app_rows,
        timeline_rows,
        timeline_message,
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
        &charts::fit_text(label, width(inner), TYPE_CAPTION),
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

fn draw_visual_row(canvas: &Canvas<'_>, bounds: D2D_RECT_F, row: &VisualRow) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let value_width = (width(bounds) * 0.30).clamp(64.0, 150.0).min(width(bounds));
    let gap = SPACE_2;
    let value_left = (bounds.right - value_width).max(bounds.left);
    let label_right = (value_left - gap).max(bounds.left);
    let top_line = rect(
        bounds.left,
        bounds.top + 2.0,
        bounds.right,
        (bounds.top + 18.0).min(bounds.bottom),
    );
    let label_bounds = rect(bounds.left, top_line.top, label_right, top_line.bottom);
    let value_bounds = rect(value_left, top_line.top, bounds.right, top_line.bottom);
    let _ = canvas.text(
        &charts::fit_text(&row.label, width(label_bounds), TYPE_SMALL),
        label_bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.ink),
    );
    let _ = canvas.text(
        &charts::fit_text(&row.value, width(value_bounds), TYPE_SMALL),
        value_bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Trailing,
        true,
        brush_ref(&canvas.brushes.muted),
    );
    let detail_top;
    if let Some(fraction) = row.fraction {
        let track_top = bounds.top + 21.0;
        let track_bottom = (track_top + 7.0).min(bounds.bottom);
        let track = rect(bounds.left, track_top, bounds.right, track_bottom);
        canvas.fill_round(track, RADIUS_SMALL, brush_ref(&canvas.brushes.track));
        let fraction = normalized_fraction(fraction);
        if fraction > 0.0 && width(track) > 0.0 {
            let fill = rect(
                track.left,
                track.top,
                track.left + width(track) * fraction,
                track.bottom,
            );
            canvas.fill_round(fill, RADIUS_SMALL, brush_ref(&canvas.brushes.accent));
        }
        detail_top = track_bottom + 2.0;
    } else {
        detail_top = bounds.top + 21.0;
    }
    let detail_bounds = rect(
        bounds.left,
        detail_top,
        bounds.right,
        (bounds.bottom - 2.0).max(detail_top),
    );
    if height(detail_bounds) > 0.0 && !row.detail.is_empty() {
        canvas.text_caption(
            &charts::fit_text(&row.detail, width(detail_bounds), TYPE_CAPTION),
            detail_bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    canvas.line(
        bounds.left,
        bounds.bottom - 1.0,
        bounds.right,
        bounds.bottom - 1.0,
        1.0,
        brush_ref(&canvas.brushes.border),
    );
}

fn draw_summary_columns(canvas: &Canvas<'_>, bounds: D2D_RECT_F, items: &[String]) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    for (index, (column, item)) in summary_column_rects(bounds, items.len())
        .iter()
        .zip(items.iter())
        .enumerate()
    {
        canvas.text_caption(
            &charts::fit_text(item, width(*column), TYPE_CAPTION),
            *column,
            brush_ref(if index == 0 {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.muted
            }),
        );
    }
}

fn draw_section_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_world: D2D_RECT_F,
    rows: &[D2D_RECT_F],
    title: &str,
    subtitle: &str,
    empty: &str,
    lines: &[VisualRow],
) {
    let card = screen_rect(context.viewport, card_world, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = rect(
        card.left + SPACE_4,
        card.top + 14.0,
        card.right - SPACE_4,
        card.top + 38.0,
    );
    draw_card_title(canvas, Icon::Activity, title_bounds, title);
    let subtitle_bounds = rect(
        card.left + SPACE_4,
        card.top + 40.0,
        card.right - SPACE_4,
        card.top + 56.0,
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
        if row.bottom <= card.top + 58.0 || row.top >= card.bottom {
            continue;
        }
        draw_visual_row(canvas, row, line);
    }
}

fn draw_calendar_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
    archive: &UsageStore,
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
            measured.calendar_card.top + 10.0,
            measured.calendar_card.right - SPACE_4,
            measured.calendar_card.top + 34.0,
        ),
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Calendar, title_bounds, "Usage calendar");
    let label_bounds = screen_rect(
        context.viewport,
        measured.month_label,
        context.scroll_offset,
    );
    let _ = canvas.text(
        &charts::fit_text(&calendar.month_label(), width(label_bounds), TYPE_SMALL),
        label_bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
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
        let _ = canvas.text(
            label,
            rect(left, weeks.top, right, weeks.bottom),
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Center,
            true,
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
            canvas.stroke_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.accent), 1.0);
        } else if hovered {
            canvas.fill_round(bounds, RADIUS_SMALL, brush_ref(&canvas.brushes.card_hover));
        }
        let date = civil_date_from_day(day);
        let date_bounds = rect(
            bounds.left,
            bounds.top,
            bounds.right,
            (bounds.top + 20.0).min(bounds.bottom),
        );
        let _ = canvas.text(
            &date.day.to_string(),
            date_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Center,
            true,
            brush_ref(if selected || summary.has_data {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.faint
            }),
        );
        if summary.has_data {
            canvas.fill_round(
                calendar_dot_bounds(bounds),
                2.0,
                brush_ref(&canvas.brushes.accent),
            );
        }
    }
    let day_bounds = screen_rect(
        context.viewport,
        measured.day_summary,
        context.scroll_offset,
    );
    let day = archive.calendar_day(calendar.selected_day);
    let items = selected_day_summary_items(&calendar.selected_date_label(), &day);
    draw_summary_columns(canvas, day_bounds, &items);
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
            (search.right - SPACE_2).max(search.left + SPACE_2),
            search.bottom,
        );
        let (text, brush) = if query.is_empty() && !editing {
            (
                charts::fit_text(
                    "Search foreground apps and sessions",
                    width(text_bounds),
                    TYPE_SMALL,
                ),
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
    archive: &UsageStore,
    calendar: &UsageCalendarState,
    visuals: &UsageVisuals,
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
            measured.timeline_card.top + 12.0,
            measured.timeline_card.right - SPACE_4,
            measured.timeline_card.top + 36.0,
        ),
        context.scroll_offset,
    );
    draw_card_title(canvas, Icon::Clock, title_bounds, "Selected day timeline");
    let summary_bounds = screen_rect(
        context.viewport,
        measured.timeline_summary,
        context.scroll_offset,
    );
    let day = archive.calendar_day(calendar.selected_day);
    let items = selected_day_summary_items(&calendar.selected_date_label(), &day);
    draw_summary_columns(canvas, summary_bounds, &items);
    if visuals.day_apps.is_empty() && visuals.timeline_sessions.is_empty() {
        let empty_bounds = measured
            .timeline_message
            .map(|bounds| screen_rect(context.viewport, bounds, context.scroll_offset))
            .unwrap_or(card);
        canvas.text_small(
            &charts::fit_text(
                "No foreground sessions recorded for this day with the current search.",
                width(empty_bounds),
                TYPE_SMALL,
            ),
            empty_bounds,
            brush_ref(&canvas.brushes.muted),
        );
        return;
    }
    if let Some(label) = measured.timeline_apps_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_caption("Apps on this day", bounds, brush_ref(&canvas.brushes.muted));
    }
    for (world, row) in measured
        .timeline_day_app_rows
        .iter()
        .zip(visuals.day_apps.iter())
    {
        let bounds = screen_rect(context.viewport, *world, context.scroll_offset);
        if bounds.bottom <= card.top || bounds.top >= card.bottom {
            continue;
        }
        draw_bar_row(
            canvas,
            bounds,
            &row.label,
            &row.value,
            row.fraction.unwrap_or(0.0),
        );
    }
    if let Some(label) = measured.timeline_sessions_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_caption("Sessions", bounds, brush_ref(&canvas.brushes.muted));
    }
    for (world, row) in measured
        .timeline_rows
        .iter()
        .zip(visuals.timeline_sessions.iter())
    {
        let bounds = screen_rect(context.viewport, *world, context.scroll_offset);
        if bounds.bottom <= card.top + 60.0 || bounds.top >= card.bottom {
            continue;
        }
        draw_visual_row(canvas, bounds, row);
    }
}

pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let snapshot = context.history.snapshot();
    let archive = context.shell.usage_archive();
    let days = merged_days(context);
    let raw_samples: usize = snapshot.metrics.iter().map(|metric| metric.raw.len()).sum();
    let summary = archive.period_summary(UsageRange::AllTime);
    let battery_summary = archive.battery_summary();
    let visuals = usage_visuals(context);

    draw_summary_card(
        canvas,
        context,
        measured.summary[0],
        "Foreground apps",
        &foreground_apps(context).to_string(),
        &format!(
            "{} tracked apps · {} foreground",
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
            "{} on battery · {} completed",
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
        "UTC day buckets with data",
    );

    let calendar = context.shell.usage_calendar();
    draw_calendar_card(canvas, context, &measured, &archive, &calendar);
    draw_toolbar_card(canvas, context, &measured);
    draw_timeline_card(canvas, context, &measured, &archive, &calendar, &visuals);
    draw_section_card(
        canvas,
        context,
        measured.apps_card,
        &measured.app_rows,
        "Foreground apps",
        "Foreground bars across every matching app, in the selected sort order.",
        "No foreground app usage matches the current search.",
        &visuals.apps,
    );
    draw_section_card(
        canvas,
        context,
        measured.sessions_card,
        &measured.session_rows,
        "Foreground sessions",
        "Session bars match the search, sorted by the selected column.",
        "No foreground sessions match the current search.",
        &visuals.sessions,
    );
    draw_section_card(
        canvas,
        context,
        measured.battery_card,
        &measured.battery_rows,
        "Battery sessions",
        "Real charge, duration and rate readings; unavailable fields stay absent.",
        "No battery sessions have been recorded yet.",
        &visuals.battery,
    );
    draw_section_card(
        canvas,
        context,
        measured.comparison_card,
        &measured.comparison_rows,
        "Recent comparison",
        "Latest recorded day against the previous day, using only recorded data.",
        "No recorded days to compare yet.",
        &visuals.comparison,
    );
    draw_section_card(
        canvas,
        context,
        measured.days_card,
        &measured.day_rows,
        "Recorded days",
        "Foreground bars per day; days without session data show rollup sample counts.",
        "No recorded day buckets yet.",
        &visuals.days,
    );
    draw_section_card(
        canvas,
        context,
        measured.metrics_card,
        &measured.metrics_rows,
        "Metric archive",
        "Every locally recorded metric family and lifetime span.",
        "No metric history has been recorded yet.",
        &visuals.metrics,
    );
    draw_section_card(
        canvas,
        context,
        measured.activity_card,
        &measured.activity_rows,
        "Cleanup run log",
        "Actual cleanup runs, newest first.",
        "No cleanup runs recorded yet.",
        &visuals.activity,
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

    fn session(
        id: u64,
        app: &str,
        start_ms: i64,
        duration_ms: i64,
        opens: u64,
        cpu_ms: u64,
        peak_bytes: u64,
    ) -> AppForegroundSession {
        AppForegroundSession {
            id,
            executable_key: app.to_lowercase(),
            executable_path: String::new(),
            display_name: app.to_string(),
            start_ms,
            end_ms: start_ms + duration_ms,
            foreground_ms: duration_ms.max(0) as u64,
            observed_activations: opens,
            cpu_time_ms: cpu_ms,
            peak_working_set_bytes: peak_bytes,
            working_set_byte_ms: 0,
        }
    }

    fn day_summary(day: i64, foreground_ms: u64) -> CalendarDaySummary {
        CalendarDaySummary {
            day,
            year: 2026,
            month: 12,
            day_of_month: 21,
            has_data: true,
            foreground_ms,
            observed_activations: 4,
            cpu_time_ms: 1200,
            working_set_byte_ms: 0,
            peak_working_set_bytes: 1024,
            app_count: 2,
            battery_sessions: 1,
            battery_charging_ms: 0,
            battery_discharging_ms: 0,
            metric_samples: 6,
        }
    }

    #[test]
    fn section_height_stays_positive_and_grows_with_rows() {
        assert!(section_height(0) > 76.0);
        assert!(section_height(3) > section_height(1));
        assert!(timeline_height_for(2, 0) > timeline_height_for(0, 0));
        assert!(timeline_height_for(0, 2) > timeline_height_for(0, 0));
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
    fn bar_fraction_is_bounded_and_empty_max_is_zero() {
        assert_eq!(bar_fraction_u64(0, 0), 0.0);
        assert_eq!(bar_fraction_u64(5, 10), 0.5);
        assert_eq!(bar_fraction_u64(20, 10), 1.0);
        assert_eq!(normalized_fraction(f32::NAN), 0.0);
        assert_eq!(normalized_fraction(2.0), 1.0);
    }

    #[test]
    fn summary_columns_stay_inside_bounds_without_overlap() {
        for width_value in [120.0_f32, 394.0, 720.0] {
            let bounds = rect(16.0, 10.0, 16.0 + width_value, 36.0);
            let columns = summary_column_rects(bounds, 6);
            assert_eq!(columns.len(), 6);
            for column in &columns {
                assert!(column.left >= bounds.left - 0.001);
                assert!(column.right <= bounds.right + 0.001);
                assert!(column.right >= column.left);
            }
            for pair in columns.windows(2) {
                assert!(pair[0].right <= pair[1].left + 0.001);
            }
        }
    }

    #[test]
    fn export_buttons_stay_inside_narrow_and_wide_cards() {
        for width_value in [140.0_f32, 240.0, 386.0, 472.0] {
            let inner_left = 16.0;
            let inner_right = inner_left + width_value;
            let (csv, json) = export_button_bounds(inner_left, inner_right, 20.0, 28.0);
            assert!(csv.left >= inner_left - 0.001);
            assert!(csv.right <= inner_right + 0.001);
            assert!(json.left >= inner_left - 0.001);
            assert!(json.right <= inner_right + 0.001);
            assert!(csv.right <= json.left + 0.001);
            assert_eq!(csv.bottom - csv.top, 28.0);
            assert_eq!(json.bottom - json.top, 28.0);
        }
    }

    #[test]
    fn selected_day_app_rows_aggregate_and_sort_by_duration() {
        let sessions = vec![
            session(1, "Editor", 1_000, 20_000, 2, 1_000, 500),
            session(2, "Browser", 30_000, 40_000, 1, 2_000, 800),
            session(3, "Editor", 80_000, 10_000, 3, 500, 600),
        ];
        let rows = selected_day_app_rows(&sessions);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Browser");
        assert_eq!(rows[0].value, "40.0 s");
        assert_eq!(rows[0].fraction, Some(1.0));
        assert_eq!(rows[1].label, "Editor");
        assert_eq!(rows[1].value, "30.0 s");
        assert_eq!(rows[1].fraction, Some(0.75));
        assert!(rows[1].detail.contains("5 opens"));
        assert!(rows[1].detail.contains("cpu 1.5 s"));
    }

    #[test]
    fn selected_day_summary_items_match_recorded_fields() {
        let summary = day_summary(20_000, 3_600_000);
        let items = selected_day_summary_items("2026-12-21", &summary);
        assert_eq!(items.len(), 6);
        assert_eq!(items[0], "2026-12-21");
        assert_eq!(items[1], "1.0 h foreground");
        assert_eq!(items[2], "4 opens");
        assert_eq!(items[3], "2 apps");
        assert_eq!(items[4], "1 battery");
        assert_eq!(items[5], "6 samples");
        let empty = selected_day_summary_items(
            "2026-12-21",
            &CalendarDaySummary {
                has_data: false,
                ..summary
            },
        );
        assert_eq!(empty.len(), 2);
        assert!(empty[1].contains("No recorded"));
    }

    #[test]
    fn comparison_fraction_requires_a_finite_percent() {
        let base = MetricDelta {
            current: 5,
            baseline: 4,
            absolute_delta: 1,
            percent_change: None,
            percent_unavailable_reason: None,
        };
        assert_eq!(comparison_fraction(&base), None);
        let with_percent = MetricDelta {
            percent_change: Some(50.0),
            ..base
        };
        assert_eq!(comparison_fraction(&with_percent), Some(0.5));
        let negative = MetricDelta {
            percent_change: Some(-120.0),
            ..base
        };
        assert_eq!(comparison_fraction(&negative), Some(1.0));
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
        for cell in &cells {
            let dot = calendar_dot_bounds(cell.bounds);
            assert!(dot.left >= cell.bounds.left - 0.001);
            assert!(dot.right <= cell.bounds.right + 0.001);
            assert!(dot.top >= cell.bounds.top - 0.001);
            assert!(dot.bottom <= cell.bounds.bottom + 0.001);
        }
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
