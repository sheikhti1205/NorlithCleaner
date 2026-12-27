//! Dedicated usage-history page over the complete local usage archive,
//! recorded metric buckets and cleanup runs. Dates are UTC day buckets, and no
//! synthetic samples are added.

use std::collections::BTreeMap;

use norlith_core::history::MetricSnapshot;
use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::MetricUnit;
use norlith_core::usage::{
    civil_date_from_day, month_day_bounds, month_index, month_parts, AppForegroundSession,
    AppUsageSummary, BatterySession, CalendarDaySummary, MetricDelta, UsageRange, UsageStore,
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
    RADIUS_CONTROL, RADIUS_SMALL, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, ButtonKind, Canvas, TextAlign};

use super::data_chart::{self, ChartValueFormat, DataChartMode, DataChartSection, VisualRow};
use super::{
    add_hit, draw_card_title, draw_page_heading, page_header_layout, paint_button_feedback,
    screen_rect, Action, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const SUMMARY_CARDS: usize = 4;
const SUMMARY_HEIGHT: f32 = 88.0;
const CALENDAR_ROWS: usize = 6;
const CALENDAR_COLUMNS: usize = 7;
const CALENDAR_CELLS: usize = CALENDAR_ROWS * CALENDAR_COLUMNS;
const CALENDAR_CELL_HEIGHT: f32 = 32.0;
const TOOLBAR_CARD_HEIGHT: f32 = 164.0;
const WEEKDAY_LABELS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const TOP_ITEMS: usize = data_chart::TOP_ITEMS;
const MORE_LINE_HEIGHT: f32 = data_chart::MORE_LINE_HEIGHT;
const APPS_CHART_EMPTY: &str = "No foreground app usage matches the current search.";
const METRIC_SAMPLES_LABEL: &str = "Metric raw samples";
const METRIC_SAMPLES_DETAIL: &str = "Kept by local metric history";
const RECORDED_DAYS_LABEL: &str = "Recorded days";
const RECORDED_DAYS_DETAIL: &str = "Usage or metric day buckets";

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
        Self::opening(today_day, None)
    }

    /// Opens on the latest recorded day when there is history, otherwise on today.
    pub fn opening(today_day: i64, latest_recorded_day: Option<i64>) -> Self {
        let mut state = Self {
            visible_month: 0,
            selected_day: today_day,
        };
        state.select_day(latest_recorded_day.unwrap_or(today_day));
        state
    }

    /// Moves the visible month without silently changing the selected day.
    pub fn navigate_month(&mut self, delta: i32) {
        self.visible_month = self.visible_month.saturating_add(i64::from(delta));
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
struct AppChartEntry {
    label: String,
    duration_ms: u64,
    row: VisualRow,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct AppChartData {
    entries: Vec<AppChartEntry>,
    total_ms: u64,
    total_apps: usize,
}

impl AppChartData {
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct UsageVisuals {
    app_chart: AppChartData,
    sessions: Vec<VisualRow>,
    sessions_more: usize,
    battery: Vec<VisualRow>,
    battery_more: usize,
    comparison: Vec<VisualRow>,
    day_apps: Vec<VisualRow>,
    timeline_sessions: Vec<VisualRow>,
    timeline_sessions_more: usize,
    days: Vec<VisualRow>,
    days_more: usize,
    metrics: Vec<VisualRow>,
    metrics_more: usize,
    activity: Vec<VisualRow>,
    activity_more: usize,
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
    pub timeline_apps_selector: Option<D2D_RECT_F>,
    pub timeline_apps_body: Option<D2D_RECT_F>,
    pub timeline_sessions_selector: Option<D2D_RECT_F>,
    pub timeline_sessions_body: Option<D2D_RECT_F>,
    pub timeline_day_app_rows: Vec<D2D_RECT_F>,
    pub timeline_rows: Vec<D2D_RECT_F>,
    pub timeline_more: Option<D2D_RECT_F>,
    pub timeline_message: Option<D2D_RECT_F>,
    pub apps_card: D2D_RECT_F,
    pub apps_chart_selector: D2D_RECT_F,
    pub apps_chart_body: D2D_RECT_F,
    pub app_chart_rows: Vec<D2D_RECT_F>,
    pub sessions_card: D2D_RECT_F,
    pub sessions_selector: D2D_RECT_F,
    pub sessions_body: D2D_RECT_F,
    pub session_rows: Vec<D2D_RECT_F>,
    pub sessions_more: Option<D2D_RECT_F>,
    pub battery_card: D2D_RECT_F,
    pub battery_selector: D2D_RECT_F,
    pub battery_body: D2D_RECT_F,
    pub battery_rows: Vec<D2D_RECT_F>,
    pub battery_more: Option<D2D_RECT_F>,
    pub comparison_card: D2D_RECT_F,
    pub comparison_selector: D2D_RECT_F,
    pub comparison_body: D2D_RECT_F,
    pub comparison_rows: Vec<D2D_RECT_F>,
    pub days_card: D2D_RECT_F,
    pub days_selector: D2D_RECT_F,
    pub days_body: D2D_RECT_F,
    pub day_rows: Vec<D2D_RECT_F>,
    pub days_more: Option<D2D_RECT_F>,
    pub metrics_card: D2D_RECT_F,
    pub metrics_selector: D2D_RECT_F,
    pub metrics_body: D2D_RECT_F,
    pub metrics_rows: Vec<D2D_RECT_F>,
    pub metrics_more: Option<D2D_RECT_F>,
    pub activity_card: D2D_RECT_F,
    pub activity_selector: D2D_RECT_F,
    pub activity_body: D2D_RECT_F,
    pub activity_rows: Vec<D2D_RECT_F>,
    pub activity_more: Option<D2D_RECT_F>,
    pub content_height: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct SectionCardLayout {
    card: D2D_RECT_F,
    selector: D2D_RECT_F,
    body: D2D_RECT_F,
    rows: Vec<D2D_RECT_F>,
    more: Option<D2D_RECT_F>,
}

fn section_card_layout(
    width: f32,
    y: f32,
    inner_left: f32,
    inner_right: f32,
    row_count: usize,
    mode: DataChartMode,
    hidden: usize,
    selector_h: f32,
) -> SectionCardLayout {
    let width = width.max(0.0);
    let selector_height = if row_count == 0 {
        0.0
    } else {
        selector_h.max(0.0)
    };
    let selector = rect(
        inner_left,
        y + 62.0,
        inner_right,
        y + 62.0 + selector_height,
    );
    let body_top = selector.bottom + 6.0;
    let body = rect(
        inner_left,
        body_top,
        inner_right,
        body_top + data_chart::body_height(mode, row_count),
    );
    let rows = data_chart::body_rows(body, row_count);
    let more = if hidden > 0 {
        let top = body.bottom + 2.0;
        Some(rect(inner_left, top, inner_right, top + MORE_LINE_HEIGHT))
    } else {
        None
    };
    let bottom = more.map(|bounds| bounds.bottom).unwrap_or(body.bottom) + SPACE_3;
    SectionCardLayout {
        card: rect(0.0, y, width, bottom),
        selector,
        body,
        rows,
        more,
    }
}

fn apps_chart_layout(
    width: f32,
    y: f32,
    entry_count: usize,
    mode: DataChartMode,
) -> SectionCardLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4.min(width);
    let inner_right = (width - SPACE_4).max(inner_left);
    let inner_width = (inner_right - inner_left).max(0.0);
    section_card_layout(
        width,
        y,
        inner_left,
        inner_right,
        entry_count,
        mode,
        0,
        data_chart::selector_height(inner_width),
    )
}

fn capped_rows(mut rows: Vec<VisualRow>, limit: usize) -> (Vec<VisualRow>, usize) {
    let hidden = rows.len().saturating_sub(limit);
    if hidden > 0 {
        rows.truncate(limit);
    }
    (rows, hidden)
}

fn more_summary(hidden: usize, noun: &str) -> Option<String> {
    (hidden > 0).then(|| format!("{hidden} more {noun} not shown"))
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

fn foreground_apps_detail(
    foreground_apps: usize,
    tracked_apps: usize,
    foreground_ms: u64,
) -> String {
    format!(
        "{foreground_apps} of {tracked_apps} tracked · {} all-time",
        format_duration_ms(foreground_ms)
    )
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

fn format_delta(delta: &MetricDelta, format_amount: fn(u64) -> String) -> String {
    let sign = if delta.absolute_delta >= 0 { "+" } else { "-" };
    let value = u64::try_from(delta.absolute_delta.unsigned_abs()).unwrap_or(u64::MAX);
    let amount = format_amount(value);
    match delta.percent_change {
        Some(percent) => format!("{sign}{amount} ({percent:+.1}%)"),
        None => format!("{sign}{amount} (baseline n/a)"),
    }
}

fn format_count(value: u64) -> String {
    value.to_string()
}

fn day_date_label(day: i64) -> String {
    let date = civil_date_from_day(day);
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

fn bar_fraction_u64(value: u64, max: u64) -> f32 {
    if max == 0 {
        0.0
    } else {
        (value.min(max) as f32 / max as f32).clamp(0.0, 1.0)
    }
}

fn format_share(value: u64, total: u64) -> String {
    if total == 0 {
        "0%".to_string()
    } else {
        format!("{:.0}%", value as f64 / total as f64 * 100.0)
    }
}

fn comparison_fraction(delta: &MetricDelta) -> Option<f32> {
    delta
        .percent_change
        .filter(|percent| percent.is_finite())
        .map(|percent| ((percent.abs() / 100.0) as f32).clamp(0.0, 1.0))
}

fn top_app_chart(apps: &[AppUsageSummary], limit: usize) -> AppChartData {
    let mut sorted: Vec<&AppUsageSummary> =
        apps.iter().filter(|app| app.foreground_ms > 0).collect();
    sorted.sort_by(|left, right| {
        right
            .foreground_ms
            .cmp(&left.foreground_ms)
            .then_with(|| {
                left.display_name
                    .to_lowercase()
                    .cmp(&right.display_name.to_lowercase())
            })
            .then_with(|| left.executable_key.cmp(&right.executable_key))
    });
    let total_ms = sorted
        .iter()
        .fold(0u64, |acc, app| acc.saturating_add(app.foreground_ms));
    let total_apps = sorted.len();
    let shown = total_apps.min(limit);
    let mut entries = Vec::with_capacity(shown + usize::from(total_apps > shown));
    for app in sorted.iter().take(shown) {
        entries.push(AppChartEntry {
            label: app.display_name.clone(),
            duration_ms: app.foreground_ms,
            row: VisualRow {
                label: app.display_name.clone(),
                value: format_duration_ms(app.foreground_ms),
                detail: format!(
                    "{} opens · {} share · peak {} · cpu {}",
                    app.observed_activations,
                    format_share(app.foreground_ms, total_ms),
                    MemoryDisplay::format_bytes(app.peak_working_set_bytes),
                    format_duration_ms(app.cpu_time_ms)
                ),
                fraction: Some(bar_fraction_u64(app.foreground_ms, total_ms)),
                amount: Some(app.foreground_ms as f64 / 1000.0),
            },
        });
    }
    if total_apps > shown {
        let others = &sorted[shown..];
        let duration = others
            .iter()
            .fold(0u64, |acc, app| acc.saturating_add(app.foreground_ms));
        let opens = others.iter().fold(0u64, |acc, app| {
            acc.saturating_add(app.observed_activations)
        });
        let cpu = others
            .iter()
            .fold(0u64, |acc, app| acc.saturating_add(app.cpu_time_ms));
        let peak = others
            .iter()
            .map(|app| app.peak_working_set_bytes)
            .max()
            .unwrap_or(0);
        let label = format!("Other apps ({})", others.len());
        entries.push(AppChartEntry {
            label: label.clone(),
            duration_ms: duration,
            row: VisualRow {
                label,
                value: format_duration_ms(duration),
                detail: format!(
                    "{} apps · {} opens · {} share · peak {} · cpu {}",
                    others.len(),
                    opens,
                    format_share(duration, total_ms),
                    MemoryDisplay::format_bytes(peak),
                    format_duration_ms(cpu)
                ),
                fraction: Some(bar_fraction_u64(duration, total_ms)),
                amount: Some(duration as f64 / 1000.0),
            },
        });
    }
    AppChartData {
        entries,
        total_ms,
        total_apps,
    }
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
    let total_count = totals.len();
    let shown = total_count.min(TOP_ITEMS);
    let mut rows: Vec<VisualRow> = totals
        .iter()
        .take(shown)
        .map(|(label, duration, opens, cpu, peak)| VisualRow {
            label: label.clone(),
            value: format_duration_ms(*duration),
            detail: format!(
                "{} opens · cpu {} · peak {}",
                opens,
                format_duration_ms(*cpu),
                MemoryDisplay::format_bytes(*peak)
            ),
            fraction: Some(bar_fraction_u64(*duration, max)),
            amount: Some(*duration as f64 / 1000.0),
        })
        .collect();
    if total_count > shown {
        let others = &totals[shown..];
        let duration = others
            .iter()
            .fold(0u64, |acc, total| acc.saturating_add(total.1));
        let opens = others
            .iter()
            .fold(0u64, |acc, total| acc.saturating_add(total.2));
        let cpu = others
            .iter()
            .fold(0u64, |acc, total| acc.saturating_add(total.3));
        let peak = others.iter().map(|total| total.4).max().unwrap_or(0);
        rows.push(VisualRow {
            label: format!("Other apps ({})", others.len()),
            value: format_duration_ms(duration),
            detail: format!(
                "{} apps · {} opens · cpu {} · peak {}",
                others.len(),
                opens,
                format_duration_ms(cpu),
                MemoryDisplay::format_bytes(peak)
            ),
            fraction: Some(bar_fraction_u64(duration, max)),
            amount: Some(duration as f64 / 1000.0),
        });
    }
    rows
}

fn session_visual_rows(sessions: &[AppForegroundSession], limit: usize) -> (Vec<VisualRow>, usize) {
    let max = sessions
        .iter()
        .map(AppForegroundSession::duration_ms)
        .max()
        .unwrap_or(0);
    let hidden = sessions.len().saturating_sub(limit);
    let rows = sessions
        .iter()
        .take(limit)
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
                amount: Some(duration as f64 / 1000.0),
            }
        })
        .collect();
    (rows, hidden)
}

fn battery_visual_rows_from(
    sessions: &[BatterySession],
    query: &str,
    limit: usize,
) -> (Vec<VisualRow>, usize) {
    let matching: Vec<&BatterySession> = sessions
        .iter()
        .rev()
        .filter(|session| query.trim().is_empty() || matches_query(query, &[session.kind.name()]))
        .collect();
    let max_duration = matching
        .iter()
        .map(|session| session.duration_ms())
        .max()
        .unwrap_or(0);
    let rows: Vec<VisualRow> = matching
        .into_iter()
        .map(|session| {
            let duration = session.duration_ms();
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
                value: format_duration_ms(duration),
                detail: format!("{percent} · {watts}"),
                fraction: Some(bar_fraction_u64(duration, max_duration)),
                amount: Some(duration as f64 / 1000.0),
            }
        })
        .collect();
    capped_rows(rows, limit)
}

fn battery_visual_rows(archive: &UsageStore, query: &str) -> (Vec<VisualRow>, usize) {
    battery_visual_rows_from(&archive.battery_sessions, query, TOP_ITEMS)
}

fn comparison_visual_rows(archive: &UsageStore, selected_day: i64) -> Vec<VisualRow> {
    let previous_day = selected_day.saturating_sub(1);
    let compare =
        archive.compare_ranges(UsageRange::Day(selected_day), UsageRange::Day(previous_day));
    if compare.current.recorded_days == 0 && compare.baseline.recorded_days == 0 {
        return Vec::new();
    }
    let selected_label = day_date_label(selected_day);
    let previous_label = day_date_label(previous_day);
    let entries: [(&str, &MetricDelta, fn(u64) -> String); 4] = [
        ("Foreground", &compare.foreground, format_duration_ms),
        ("Opens", &compare.observed_activations, format_count),
        ("CPU time", &compare.cpu_time, format_duration_ms),
        (
            "Battery discharging",
            &compare.battery_discharging_duration,
            format_duration_ms,
        ),
    ];
    entries
        .into_iter()
        .map(|(label, delta, format_amount)| VisualRow {
            label: label.to_string(),
            value: format_delta(delta, format_amount),
            detail: format!(
                "{selected_label} {} · {previous_label} {}",
                format_amount(delta.current),
                format_amount(delta.baseline)
            ),
            fraction: comparison_fraction(delta),
            amount: delta
                .percent_change
                .filter(|percent| percent.is_finite())
                .map(f64::abs),
        })
        .collect()
}

fn day_visual_rows_from(
    merged: &[(i64, usize, u64)],
    archive_days: &BTreeMap<i64, CalendarDaySummary>,
) -> (Vec<VisualRow>, usize) {
    let max_foreground = archive_days
        .values()
        .map(|summary| summary.foreground_ms)
        .max()
        .unwrap_or(0);
    let mut rows: Vec<VisualRow> = merged
        .iter()
        .map(|&(day, metrics, buckets)| {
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
                    amount: Some(summary.foreground_ms as f64 / 1000.0),
                },
                None => VisualRow {
                    label,
                    value: format!("{buckets} rollup samples"),
                    detail: format!("{metrics} metrics · no foreground data"),
                    fraction: None,
                    amount: None,
                },
            }
        })
        .collect();
    let hidden = rows.len().saturating_sub(TOP_ITEMS);
    if hidden > 0 {
        rows = rows.split_off(rows.len() - TOP_ITEMS);
    }
    rows.reverse();
    (rows, hidden)
}

fn day_visual_rows(context: &PageContext<'_>, archive: &UsageStore) -> (Vec<VisualRow>, usize) {
    let archive_days: BTreeMap<i64, CalendarDaySummary> = archive
        .recorded_calendar_days()
        .into_iter()
        .map(|summary| (summary.day, summary))
        .collect();
    let merged = merged_days(context);
    day_visual_rows_from(&merged, &archive_days)
}

fn metric_visual_rows_from(mut metrics: Vec<MetricSnapshot>) -> (Vec<VisualRow>, usize) {
    metrics.sort_by(|left, right| {
        right
            .latest_at
            .cmp(&left.latest_at)
            .then_with(|| left.metric.to_lowercase().cmp(&right.metric.to_lowercase()))
    });
    let hidden = metrics.len().saturating_sub(TOP_ITEMS);
    metrics.truncate(TOP_ITEMS);
    let averages: Vec<f64> = metrics
        .iter()
        .map(|metric| {
            if metric.lifetime.count > 0 {
                metric.lifetime.sum / metric.lifetime.count as f64
            } else {
                0.0
            }
        })
        .collect();
    let max_average = averages
        .iter()
        .map(|average| average.abs())
        .fold(0.0_f64, f64::max);
    let rows = metrics
        .into_iter()
        .zip(averages.into_iter())
        .map(|(metric, average)| {
            let unit = metric.unit.trim();
            let lifetime = metric.lifetime;
            let value = if unit.is_empty() {
                format!("avg {average:.1}")
            } else {
                format!("avg {average:.1} {unit}")
            };
            let share = if max_average > 0.0 {
                (average.abs() / max_average).clamp(0.0, 1.0)
            } else {
                0.0
            };
            VisualRow {
                label: norlith_core::metrics::metric_display_label(&metric.metric),
                value,
                detail: format!(
                    "{:.0}% of top average · {} recent readings · {} daily summaries · {:.1}..{:.1}",
                    share * 100.0,
                    metric.raw.len(),
                    metric.days.len(),
                    lifetime.min,
                    lifetime.max
                ),
                fraction: (max_average > 0.0).then_some(share as f32),
                amount: Some(share * 100.0),
            }
        })
        .collect();
    (rows, hidden)
}

fn metric_visual_rows(context: &PageContext<'_>) -> (Vec<VisualRow>, usize) {
    let snapshot = context.history.snapshot();
    metric_visual_rows_from(snapshot.metrics)
}

pub(super) fn activity_visual_rows(records: &[ActivityRecord]) -> (Vec<VisualRow>, usize) {
    let ordered: Vec<&ActivityRecord> = records.iter().collect();
    let max_delta = ordered
        .iter()
        .map(|record| (record.available_change_bytes() as i128).unsigned_abs() as f64)
        .fold(0.0_f64, f64::max);
    let rows: Vec<VisualRow> = ordered
        .into_iter()
        .map(|record| {
            let status = if record.failed_count == 0 {
                "ok"
            } else {
                "partial"
            };
            let change = record.available_change_bytes();
            let magnitude = (change as i128).unsigned_abs() as f64;
            VisualRow {
                label: format!("{} · {status}", local_timestamp_ms(record.started_at_ms)),
                value: MemoryDisplay::format_signed_bytes(change),
                detail: format!(
                    "{} ops · {} failed",
                    record.succeeded_count + record.failed_count,
                    record.failed_count
                ),
                fraction: (max_delta > 0.0).then(|| (magnitude / max_delta).clamp(0.0, 1.0) as f32),
                amount: Some(magnitude),
            }
        })
        .collect();
    capped_rows(rows, TOP_ITEMS)
}

fn usage_visuals(context: &PageContext<'_>) -> UsageVisuals {
    let archive = context.shell.usage_archive();
    let query = context.shell.usage_search_query();
    let sort = context.shell.usage_sort();
    let calendar = context.shell.usage_calendar();
    let filtered = filtered_apps(context);
    let app_chart = top_app_chart(&filtered, TOP_ITEMS);
    let all_sessions = filtered_sessions(&archive, None, &query, sort);
    let (sessions, sessions_more) = session_visual_rows(&all_sessions, TOP_ITEMS);
    let selected_sessions = filtered_sessions(&archive, Some(calendar.selected_day), &query, sort);
    let day_apps = selected_day_app_rows(&selected_sessions);
    let (timeline_sessions, timeline_sessions_more) =
        session_visual_rows(&selected_sessions, TOP_ITEMS);
    let (battery, battery_more) = battery_visual_rows(&archive, &query);
    let comparison = comparison_visual_rows(&archive, calendar.selected_day);
    let (days, days_more) = day_visual_rows(context, &archive);
    let (metrics, metrics_more) = metric_visual_rows(context);
    let (activity, activity_more) = activity_visual_rows(&context.shell.activity_records());
    UsageVisuals {
        app_chart,
        sessions,
        sessions_more,
        battery,
        battery_more,
        comparison,
        day_apps,
        timeline_sessions,
        timeline_sessions_more,
        days,
        days_more,
        metrics,
        metrics_more,
        activity,
        activity_more,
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

fn summary_columns_per_row(available_width: f32) -> usize {
    let available_width = available_width.max(0.0);
    ((available_width / 96.0).floor() as usize).clamp(1, 6)
}

fn summary_layout_height(available_width: f32, item_count: usize) -> f32 {
    if item_count == 0 {
        return 20.0;
    }
    let per_row = summary_columns_per_row(available_width);
    let rows = (item_count + per_row - 1) / per_row;
    rows as f32 * 20.0
}

/// Wrapped summary items with explicit non-overlapping bounds at any width.
fn summary_item_rects(bounds: D2D_RECT_F, count: usize) -> Vec<D2D_RECT_F> {
    if count == 0 || width(bounds) <= 0.0 {
        return Vec::new();
    }
    let per_row = summary_columns_per_row(width(bounds));
    let each = width(bounds) / per_row as f32;
    (0..count)
        .map(|index| {
            let row = index / per_row;
            let column = index % per_row;
            let left = bounds.left + each * column as f32;
            let right = if column + 1 == per_row {
                bounds.right
            } else {
                (left + each - SPACE_2).max(left)
            };
            let top = bounds.top + row as f32 * 20.0;
            rect(
                left,
                top,
                right.min(bounds.right),
                (top + 18.0).min(bounds.bottom),
            )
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

fn merged_day_record(days: &[(i64, usize, u64)], day: i64) -> Option<(usize, u64)> {
    days.binary_search_by_key(&day, |entry| entry.0)
        .ok()
        .map(|index| (days[index].1, days[index].2))
}

fn selected_day_summary_items(
    date_label: &str,
    day: &CalendarDaySummary,
    history: Option<(usize, u64)>,
    latest_recorded_day: bool,
) -> Vec<String> {
    let mut items = vec![date_label.to_string()];
    if latest_recorded_day {
        items.push("Latest recorded day".to_string());
    }
    if day.has_data || history.is_some() {
        let samples = day
            .metric_samples
            .max(history.map(|(_, count)| count).unwrap_or(0));
        items.push(format!(
            "{} foreground",
            format_duration_ms(day.foreground_ms)
        ));
        items.push(format!("{} opens", day.observed_activations));
        items.push(format!("{} apps", day.app_count));
        items.push(format!("{} battery", day.battery_sessions));
        items.push(format!("{samples} samples"));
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
    let selector_h = data_chart::selector_height(inner_width);
    let calendar_state = context.shell.usage_calendar();
    let archive = context.shell.usage_archive();
    let merged = merged_days(context);
    let selected_day = archive.calendar_day(calendar_state.selected_day);
    let latest_recorded_day = merged
        .last()
        .is_some_and(|entry| entry.0 == calendar_state.selected_day);
    let summary_items = selected_day_summary_items(
        &calendar_state.selected_date_label(),
        &selected_day,
        merged_day_record(&merged, calendar_state.selected_day),
        latest_recorded_day,
    );
    let summary_h = summary_layout_height(inner_width, summary_items.len());
    let calendar_top = y;
    let calendar_card_top = calendar_top;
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
        day_summary_top + summary_h,
    );
    let calendar_card = rect(0.0, calendar_card_top, width, day_summary.bottom + SPACE_3);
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
    let row_left = inner_left;
    let row_right = inner_right;

    let timeline_top = y;
    let timeline_summary = rect(
        row_left,
        timeline_top + 40.0,
        row_right,
        timeline_top + 40.0 + summary_h,
    );
    let mut body_y = timeline_summary.bottom + 6.0;
    let mut timeline_apps_label = None;
    let mut timeline_sessions_label = None;
    let mut timeline_apps_selector = None;
    let mut timeline_apps_body = None;
    let mut timeline_sessions_selector = None;
    let mut timeline_sessions_body = None;
    let mut timeline_day_app_rows = Vec::new();
    let mut timeline_rows = Vec::new();
    let mut timeline_more = None;
    let timeline_message;
    let timeline_apps_mode = context
        .shell
        .data_chart_mode(DataChartSection::UsageTimelineApps);
    let timeline_sessions_mode = context
        .shell
        .data_chart_mode(DataChartSection::UsageTimelineSessions);
    if visuals.day_apps.is_empty() && visuals.timeline_sessions.is_empty() {
        timeline_message = Some(rect(row_left, body_y, row_right, body_y + 28.0));
        body_y += 28.0;
    } else {
        timeline_message = None;
        if !visuals.day_apps.is_empty() {
            timeline_apps_label = Some(rect(row_left, body_y, row_right, body_y + 16.0));
            body_y += 18.0;
            timeline_apps_selector = Some(rect(row_left, body_y, row_right, body_y + selector_h));
            body_y += selector_h + 4.0;
            let body_h = data_chart::body_height(timeline_apps_mode, visuals.day_apps.len());
            let body = rect(row_left, body_y, row_right, body_y + body_h);
            timeline_apps_body = Some(body);
            timeline_day_app_rows = data_chart::body_rows(body, visuals.day_apps.len());
            body_y += body_h + SPACE_2;
        }
        if !visuals.timeline_sessions.is_empty() {
            timeline_sessions_label = Some(rect(row_left, body_y, row_right, body_y + 16.0));
            body_y += 18.0;
            timeline_sessions_selector =
                Some(rect(row_left, body_y, row_right, body_y + selector_h));
            body_y += selector_h + 4.0;
            let body_h =
                data_chart::body_height(timeline_sessions_mode, visuals.timeline_sessions.len());
            let body = rect(row_left, body_y, row_right, body_y + body_h);
            timeline_sessions_body = Some(body);
            timeline_rows = data_chart::body_rows(body, visuals.timeline_sessions.len());
            body_y += body_h;
            if visuals.timeline_sessions_more > 0 {
                timeline_more = Some(rect(
                    row_left,
                    body_y + 2.0,
                    row_right,
                    body_y + 2.0 + MORE_LINE_HEIGHT,
                ));
                body_y += 2.0 + MORE_LINE_HEIGHT;
            }
            body_y += SPACE_2;
        }
    }
    let timeline_card = rect(0.0, timeline_top, width, body_y + SPACE_3);
    y = timeline_card.bottom + SECTION_GAP;

    let apps_mode = context
        .shell
        .data_chart_mode(DataChartSection::UsageTopApps);
    let chart = apps_chart_layout(width, y, visuals.app_chart.entries.len(), apps_mode);
    let apps_card = chart.card;
    let apps_chart_selector = chart.selector;
    let apps_chart_body = chart.body;
    let app_chart_rows = chart.rows;
    y = apps_card.bottom + SECTION_GAP;

    let section_layout =
        |y: f32, row_count: usize, mode: DataChartMode, hidden: usize| -> SectionCardLayout {
            section_card_layout(
                width, y, row_left, row_right, row_count, mode, hidden, selector_h,
            )
        };

    let sessions_layout = section_layout(
        y,
        visuals.sessions.len(),
        context
            .shell
            .data_chart_mode(DataChartSection::UsageSessions),
        visuals.sessions_more,
    );
    let sessions_card = sessions_layout.card;
    let sessions_selector = sessions_layout.selector;
    let sessions_body = sessions_layout.body;
    let session_rows = sessions_layout.rows;
    let sessions_more = sessions_layout.more;
    y = sessions_card.bottom + SECTION_GAP;

    let battery_layout = section_layout(
        y,
        visuals.battery.len(),
        context
            .shell
            .data_chart_mode(DataChartSection::UsageBattery),
        visuals.battery_more,
    );
    let battery_card = battery_layout.card;
    let battery_selector = battery_layout.selector;
    let battery_body = battery_layout.body;
    let battery_rows = battery_layout.rows;
    let battery_more = battery_layout.more;
    y = battery_card.bottom + SECTION_GAP;

    let comparison_layout = section_layout(
        y,
        visuals.comparison.len(),
        context
            .shell
            .data_chart_mode(DataChartSection::UsageComparison),
        0,
    );
    let comparison_card = comparison_layout.card;
    let comparison_selector = comparison_layout.selector;
    let comparison_body = comparison_layout.body;
    let comparison_rows = comparison_layout.rows;
    y = comparison_card.bottom + SECTION_GAP;

    let days_layout = section_layout(
        y,
        visuals.days.len(),
        context.shell.data_chart_mode(DataChartSection::UsageDays),
        visuals.days_more,
    );
    let days_card = days_layout.card;
    let days_selector = days_layout.selector;
    let days_body = days_layout.body;
    let day_rows = days_layout.rows;
    let days_more = days_layout.more;
    y = days_card.bottom + SECTION_GAP;

    let metrics_layout = section_layout(
        y,
        visuals.metrics.len(),
        context
            .shell
            .data_chart_mode(DataChartSection::UsageMetrics),
        visuals.metrics_more,
    );
    let metrics_card = metrics_layout.card;
    let metrics_selector = metrics_layout.selector;
    let metrics_body = metrics_layout.body;
    let metrics_rows = metrics_layout.rows;
    let metrics_more = metrics_layout.more;
    y = metrics_card.bottom + SECTION_GAP;

    let activity_layout = section_layout(
        y,
        visuals.activity.len(),
        context
            .shell
            .data_chart_mode(DataChartSection::UsageActivity),
        visuals.activity_more,
    );
    let activity_card = activity_layout.card;
    let activity_selector = activity_layout.selector;
    let activity_body = activity_layout.body;
    let activity_rows = activity_layout.rows;
    let activity_more = activity_layout.more;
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
        timeline_apps_selector,
        timeline_apps_body,
        timeline_sessions_selector,
        timeline_sessions_body,
        timeline_day_app_rows,
        timeline_rows,
        timeline_more,
        timeline_message,
        apps_card,
        apps_chart_selector,
        apps_chart_body,
        app_chart_rows,
        sessions_card,
        sessions_selector,
        sessions_body,
        session_rows,
        sessions_more,
        battery_card,
        battery_selector,
        battery_body,
        battery_rows,
        battery_more,
        comparison_card,
        comparison_selector,
        comparison_body,
        comparison_rows,
        days_card,
        days_selector,
        days_body,
        day_rows,
        days_more,
        metrics_card,
        metrics_selector,
        metrics_body,
        metrics_rows,
        metrics_more,
        activity_card,
        activity_selector,
        activity_body,
        activity_rows,
        activity_more,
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
    let selector_rects = [
        (
            DataChartSection::UsageTimelineApps,
            measured.timeline_apps_selector,
        ),
        (
            DataChartSection::UsageTimelineSessions,
            measured.timeline_sessions_selector,
        ),
        (
            DataChartSection::UsageTopApps,
            Some(measured.apps_chart_selector),
        ),
        (
            DataChartSection::UsageSessions,
            Some(measured.sessions_selector),
        ),
        (
            DataChartSection::UsageBattery,
            Some(measured.battery_selector),
        ),
        (
            DataChartSection::UsageComparison,
            Some(measured.comparison_selector),
        ),
        (DataChartSection::UsageDays, Some(measured.days_selector)),
        (
            DataChartSection::UsageMetrics,
            Some(measured.metrics_selector),
        ),
        (
            DataChartSection::UsageActivity,
            Some(measured.activity_selector),
        ),
    ];
    for (section, bounds) in selector_rects {
        if let Some(bounds) = bounds {
            data_chart::selector_hits(&mut hits, context, section, bounds);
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

fn draw_summary_columns(canvas: &Canvas<'_>, bounds: D2D_RECT_F, items: &[String]) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    for (index, (column, item)) in summary_item_rects(bounds, items.len())
        .iter()
        .zip(items.iter())
        .enumerate()
    {
        if width(*column) <= 0.0 || height(*column) <= 0.0 {
            continue;
        }
        let text = charts::fit_text(item, width(*column), TYPE_CAPTION);
        canvas.text_caption(
            &text,
            *column,
            brush_ref(if index == 0 {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.muted
            }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_section_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    card_world: D2D_RECT_F,
    selector_world: D2D_RECT_F,
    body_world: D2D_RECT_F,
    rows: &[D2D_RECT_F],
    title: &str,
    subtitle: &str,
    empty: &str,
    lines: &[VisualRow],
    more_bounds: Option<D2D_RECT_F>,
    more_text: &str,
    section: DataChartSection,
    mode: DataChartMode,
    format: ChartValueFormat,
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
    let selector = screen_rect(context.viewport, selector_world, context.scroll_offset);
    data_chart::draw_mode_selector(canvas, context, section, selector);
    data_chart::draw_section_body(
        canvas, context, section, body_world, rows, lines, mode, format, empty,
    );
    data_chart::draw_mode_tooltip(canvas, context, section, selector);
    if let Some(world) = more_bounds {
        if !more_text.is_empty() {
            let bounds = screen_rect(context.viewport, world, context.scroll_offset);
            if bounds.top < card.bottom && bounds.bottom > card.top {
                canvas.text_caption(
                    &charts::fit_text(more_text, width(bounds), TYPE_CAPTION),
                    bounds,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }
}

fn draw_apps_chart_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
    visuals: &UsageVisuals,
) {
    let rows: Vec<VisualRow> = visuals
        .app_chart
        .entries
        .iter()
        .map(|entry| entry.row.clone())
        .collect();
    let mode = context
        .shell
        .data_chart_mode(DataChartSection::UsageTopApps);
    draw_section_card(
        canvas,
        context,
        measured.apps_card,
        measured.apps_chart_selector,
        measured.apps_chart_body,
        &measured.app_chart_rows,
        "Top apps by foreground time",
        "Top 5 matching apps by foreground time; remaining apps are summed as Other apps.",
        APPS_CHART_EMPTY,
        &rows,
        None,
        "",
        DataChartSection::UsageTopApps,
        mode,
        ChartValueFormat::Unit(MetricUnit::Seconds),
    );
}

fn draw_calendar_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    measured: &UsageHistoryLayout,
    archive: &UsageStore,
    calendar: &UsageCalendarState,
    recorded_days: &[(i64, usize, u64)],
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
        let selected = day == calendar.selected_day;
        let has_records = merged_day_record(recorded_days, day).is_some();
        let hovered = context.hover == Some(Action::Command(PageCommand::SelectUsageDate { day }));
        canvas.choice_tile(bounds, selected, hovered, false, RADIUS_SMALL, 1.0);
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
            brush_ref(if selected || has_records {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.faint
            }),
        );
        if has_records {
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
    let items = selected_day_summary_items(
        &calendar.selected_date_label(),
        &day,
        merged_day_record(recorded_days, calendar.selected_day),
        recorded_days
            .last()
            .is_some_and(|entry| entry.0 == calendar.selected_day),
    );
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
        canvas.field_surface(search, editing, false, RADIUS_CONTROL, 1.0);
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
        "Sort sessions: {} ({})",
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
    recorded_days: &[(i64, usize, u64)],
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
    let items = selected_day_summary_items(
        &calendar.selected_date_label(),
        &day,
        merged_day_record(recorded_days, calendar.selected_day),
        recorded_days
            .last()
            .is_some_and(|entry| entry.0 == calendar.selected_day),
    );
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
        canvas.text_caption(
            &charts::fit_text(
                "Top 5 apps on this day + other",
                width(bounds),
                TYPE_CAPTION,
            ),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    if let Some(selector) = measured.timeline_apps_selector {
        let bounds = screen_rect(context.viewport, selector, context.scroll_offset);
        data_chart::draw_mode_selector(
            canvas,
            context,
            DataChartSection::UsageTimelineApps,
            bounds,
        );
    }
    if let Some(body) = measured.timeline_apps_body {
        let mode = context
            .shell
            .data_chart_mode(DataChartSection::UsageTimelineApps);
        data_chart::draw_section_body(
            canvas,
            context,
            DataChartSection::UsageTimelineApps,
            body,
            &measured.timeline_day_app_rows,
            &visuals.day_apps,
            mode,
            ChartValueFormat::Unit(MetricUnit::Seconds),
            "",
        );
    }
    if let Some(label) = measured.timeline_sessions_label {
        let bounds = screen_rect(context.viewport, label, context.scroll_offset);
        canvas.text_caption(
            &charts::fit_text(
                "Top 5 sessions on this day (selected sort)",
                width(bounds),
                TYPE_CAPTION,
            ),
            bounds,
            brush_ref(&canvas.brushes.muted),
        );
    }
    if let Some(selector) = measured.timeline_sessions_selector {
        let bounds = screen_rect(context.viewport, selector, context.scroll_offset);
        data_chart::draw_mode_selector(
            canvas,
            context,
            DataChartSection::UsageTimelineSessions,
            bounds,
        );
    }
    if let Some(body) = measured.timeline_sessions_body {
        let mode = context
            .shell
            .data_chart_mode(DataChartSection::UsageTimelineSessions);
        data_chart::draw_section_body(
            canvas,
            context,
            DataChartSection::UsageTimelineSessions,
            body,
            &measured.timeline_rows,
            &visuals.timeline_sessions,
            mode,
            ChartValueFormat::Unit(MetricUnit::Seconds),
            "",
        );
    }
    if let Some(world) = measured.timeline_more {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if bounds.top < card.bottom && bounds.bottom > card.top {
            let text = more_summary(visuals.timeline_sessions_more, "sessions on this day")
                .unwrap_or_default();
            canvas.text_caption(
                &charts::fit_text(&text, width(bounds), TYPE_CAPTION),
                bounds,
                brush_ref(&canvas.brushes.muted),
            );
        }
    }
    for (section, selector) in [
        (
            DataChartSection::UsageTimelineApps,
            measured.timeline_apps_selector,
        ),
        (
            DataChartSection::UsageTimelineSessions,
            measured.timeline_sessions_selector,
        ),
    ] {
        if let Some(selector) = selector {
            let bounds = screen_rect(context.viewport, selector, context.scroll_offset);
            data_chart::draw_mode_tooltip(canvas, context, section, bounds);
        }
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

    let foreground_app_count = foreground_apps(context);
    draw_summary_card(
        canvas,
        context,
        measured.summary[0],
        "Foreground apps",
        &foreground_app_count.to_string(),
        &foreground_apps_detail(
            foreground_app_count,
            archive.apps.len(),
            summary.foreground_ms,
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
        METRIC_SAMPLES_LABEL,
        &raw_samples.to_string(),
        METRIC_SAMPLES_DETAIL,
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[3],
        RECORDED_DAYS_LABEL,
        &days.len().to_string(),
        RECORDED_DAYS_DETAIL,
    );

    let calendar = context.shell.usage_calendar();
    draw_calendar_card(canvas, context, &measured, &archive, &calendar, &days);
    draw_toolbar_card(canvas, context, &measured);
    draw_timeline_card(
        canvas, context, &measured, &archive, &calendar, &days, &visuals,
    );
    draw_apps_chart_card(canvas, context, &measured, &visuals);
    let sessions_more_text = more_summary(visuals.sessions_more, "sessions").unwrap_or_default();
    draw_section_card(
        canvas,
        context,
        measured.sessions_card,
        measured.sessions_selector,
        measured.sessions_body,
        &measured.session_rows,
        "Foreground sessions",
        "Top 5 matching sessions in the selected sort order; remaining matches are counted below.",
        "No foreground sessions match the current search.",
        &visuals.sessions,
        measured.sessions_more,
        &sessions_more_text,
        DataChartSection::UsageSessions,
        context
            .shell
            .data_chart_mode(DataChartSection::UsageSessions),
        ChartValueFormat::Unit(MetricUnit::Seconds),
    );
    let battery_more_text =
        more_summary(visuals.battery_more, "battery sessions").unwrap_or_default();
    draw_section_card(
        canvas,
        context,
        measured.battery_card,
        measured.battery_selector,
        measured.battery_body,
        &measured.battery_rows,
        "Battery sessions",
        "Five newest sessions; real charge, duration and rate readings; unavailable fields stay absent.",
        "No battery sessions have been recorded yet.",
        &visuals.battery,
        measured.battery_more,
        &battery_more_text,
        DataChartSection::UsageBattery,
        context
            .shell
            .data_chart_mode(DataChartSection::UsageBattery),
        ChartValueFormat::Unit(MetricUnit::Seconds),
    );
    draw_section_card(
        canvas,
        context,
        measured.comparison_card,
        measured.comparison_selector,
        measured.comparison_body,
        &measured.comparison_rows,
        "Recent comparison",
        "Selected day against the previous day, using only recorded data.",
        &format!(
            "No recorded data for {} or {}.",
            calendar.selected_date_label(),
            day_date_label(calendar.selected_day.saturating_sub(1))
        ),
        &visuals.comparison,
        None,
        "",
        DataChartSection::UsageComparison,
        context
            .shell
            .data_chart_mode(DataChartSection::UsageComparison),
        ChartValueFormat::Unit(MetricUnit::Percent),
    );
    let days_more_text = more_summary(visuals.days_more, "days").unwrap_or_default();
    draw_section_card(
        canvas,
        context,
        measured.days_card,
        measured.days_selector,
        measured.days_body,
        &measured.day_rows,
        "Recorded days",
        "Five most recent recorded days, newest first; older days are counted below.",
        "No recorded day buckets yet.",
        &visuals.days,
        measured.days_more,
        &days_more_text,
        DataChartSection::UsageDays,
        context.shell.data_chart_mode(DataChartSection::UsageDays),
        ChartValueFormat::Unit(MetricUnit::Seconds),
    );
    let metrics_more_text = more_summary(visuals.metrics_more, "metrics").unwrap_or_default();
    draw_section_card(
        canvas,
        context,
        measured.metrics_card,
        measured.metrics_selector,
        measured.metrics_body,
        &measured.metrics_rows,
        "Metric archive",
        "Five newest metric families; list keeps true units, charts plot share of top average.",
        "No metric history has been recorded yet.",
        &visuals.metrics,
        measured.metrics_more,
        &metrics_more_text,
        DataChartSection::UsageMetrics,
        context
            .shell
            .data_chart_mode(DataChartSection::UsageMetrics),
        ChartValueFormat::Unit(MetricUnit::Percent),
    );
    let activity_more_text =
        more_summary(visuals.activity_more, "cleanup runs").unwrap_or_default();
    draw_section_card(
        canvas,
        context,
        measured.activity_card,
        measured.activity_selector,
        measured.activity_body,
        &measured.activity_rows,
        "Cleanup run log",
        "Five newest actual cleanup runs; older runs are counted below.",
        "No cleanup runs recorded yet.",
        &visuals.activity,
        measured.activity_more,
        &activity_more_text,
        DataChartSection::UsageActivity,
        context
            .shell
            .data_chart_mode(DataChartSection::UsageActivity),
        ChartValueFormat::BinaryBytes,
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
    use crate::activity_store::ActivitySource;
    use norlith_core::history::RollupAggregate;
    use norlith_core::usage::{month_index, BatterySessionKind, UsageStore};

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

    fn app_summary(
        name: &str,
        foreground_ms: u64,
        opens: u64,
        cpu_ms: u64,
        peak_bytes: u64,
    ) -> AppUsageSummary {
        AppUsageSummary {
            executable_key: name.to_lowercase(),
            executable_path: String::new(),
            display_name: name.to_string(),
            foreground_ms,
            observed_activations: opens,
            peak_working_set_bytes: peak_bytes,
            working_set_byte_ms: 0,
            cpu_time_ms: cpu_ms,
        }
    }

    fn battery_session(
        id: u64,
        start_ms: i64,
        duration_ms: i64,
        kind: BatterySessionKind,
    ) -> BatterySession {
        BatterySession {
            id,
            start_ms,
            end_ms: start_ms + duration_ms,
            kind,
            start_percent: Some(80.0),
            end_percent: Some(70.0),
            start_capacity_mwh: None,
            end_capacity_mwh: None,
            start_watts: Some(5.0),
            end_watts: Some(5.0),
            sample_count: 2,
            complete: true,
            partial_reason: None,
        }
    }

    fn activity_record(started_at_ms: u64, delta_mib: u64) -> ActivityRecord {
        ActivityRecord {
            started_at_ms,
            finished_at_ms: started_at_ms + 100,
            elapsed_ms: 100,
            available_before_bytes: 0,
            available_after_bytes: delta_mib * 1024 * 1024,
            succeeded_count: 1,
            failed_count: 0,
            source: ActivitySource::Manual,
            rows: Vec::new(),
        }
    }

    fn metric_snapshot(name: &str, latest_at: Option<i64>) -> MetricSnapshot {
        MetricSnapshot {
            metric: name.to_string(),
            unit: "%".to_string(),
            latest_at,
            raw: Vec::new(),
            minutes: Vec::new(),
            hours: Vec::new(),
            days: Vec::new(),
            lifetime: RollupAggregate::EMPTY,
        }
    }

    fn metric_snapshot_with(
        name: &str,
        unit: &str,
        latest_at: i64,
        values: &[f64],
    ) -> MetricSnapshot {
        let mut lifetime = RollupAggregate::EMPTY;
        for value in values {
            lifetime.push(*value);
        }
        MetricSnapshot {
            metric: name.to_string(),
            unit: unit.to_string(),
            latest_at: Some(latest_at),
            raw: Vec::new(),
            minutes: Vec::new(),
            hours: Vec::new(),
            days: Vec::new(),
            lifetime,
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
    fn section_heights_stay_positive_and_grow_with_rows() {
        assert!(data_chart::body_height(DataChartMode::Bars, 0) > 50.0);
        assert_eq!(
            data_chart::body_height(DataChartMode::Bars, 3),
            3.0 * data_chart::VISUAL_ROW_HEIGHT
        );
        assert!(
            data_chart::body_height(DataChartMode::Bars, 5)
                > data_chart::body_height(DataChartMode::Bars, 1)
        );
        assert!(data_chart::body_height(DataChartMode::Line, 5) >= data_chart::CHART_BODY_HEIGHT);
        assert_eq!(
            data_chart::body_height(DataChartMode::List, 2),
            2.0 * data_chart::VISUAL_ROW_HEIGHT
        );
        assert_eq!(
            data_chart::body_height(DataChartMode::List, 5),
            5.0 * data_chart::VISUAL_ROW_HEIGHT
        );
        assert!(data_chart::selector_height(720.0) > 0.0);
        assert!(data_chart::selector_height(160.0) > data_chart::selector_height(720.0));
        assert!(
            data_chart::VISUAL_ROW_HEIGHT > TYPE_CAPTION
                && data_chart::VISUAL_ROW_HEIGHT > TYPE_SMALL
                && SUMMARY_HEIGHT > TYPE_HEADING
        );
        assert!(SPACE_2 > 0.0 && SPACE_3 > SPACE_2 && SPACE_4 > SPACE_3);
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
    }

    #[test]
    fn summary_columns_stay_inside_bounds_without_overlap() {
        for width_value in [120.0_f32, 394.0, 720.0] {
            let bounds = rect(
                16.0,
                10.0,
                16.0 + width_value,
                10.0 + summary_layout_height(width_value, 6),
            );
            let columns = summary_item_rects(bounds, 6);
            assert_eq!(columns.len(), 6);
            for column in &columns {
                assert!(column.left >= bounds.left - 0.001);
                assert!(column.right <= bounds.right + 0.001);
                assert!(column.top >= bounds.top - 0.001);
                assert!(column.bottom <= bounds.bottom + 0.001);
                assert!(column.right >= column.left);
                assert!(column.bottom >= column.top);
            }
            for (index, first) in columns.iter().enumerate() {
                for second in columns.iter().skip(index + 1) {
                    let overlap_x = first.right.min(second.right) - first.left.max(second.left);
                    let overlap_y = first.bottom.min(second.bottom) - first.top.max(second.top);
                    assert!(!(overlap_x > 0.01 && overlap_y > 0.01));
                }
            }
            assert!(summary_layout_height(width_value, 6) >= 20.0);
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
        let items = selected_day_summary_items("2026-12-21", &summary, None, false);
        assert_eq!(items.len(), 6);
        assert_eq!(items[0], "2026-12-21");
        assert_eq!(items[1], "1.0 h foreground");
        assert_eq!(items[2], "4 opens");
        assert_eq!(items[3], "2 apps");
        assert_eq!(items[4], "1 battery");
        assert_eq!(items[5], "6 samples");
        let latest = selected_day_summary_items("2026-12-21", &summary, None, true);
        assert_eq!(latest.len(), 7);
        assert_eq!(latest[1], "Latest recorded day");
        assert_eq!(latest[2], "1.0 h foreground");
        let empty_day = CalendarDaySummary {
            has_data: false,
            foreground_ms: 0,
            observed_activations: 0,
            app_count: 0,
            battery_sessions: 0,
            metric_samples: 0,
            ..summary
        };
        let empty = selected_day_summary_items("2026-12-21", &empty_day, None, false);
        assert_eq!(empty.len(), 2);
        assert!(empty[1].contains("No recorded"));
        let history_only =
            selected_day_summary_items("2026-12-21", &empty_day, Some((2, 7)), false);
        assert_eq!(history_only.len(), 6);
        assert_eq!(history_only[1], "0 ms foreground");
        assert_eq!(history_only[5], "7 samples");
        assert!(!history_only.contains(&"No recorded data on this day.".to_string()));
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
    fn usage_calendar_opens_on_latest_recorded_day_and_browses_without_selecting() {
        let mut state = UsageCalendarState::new(20_000);
        assert_eq!(state.selected_day, 20_000);
        assert_eq!(state.month_label().len(), 7);
        let original_month = state.visible_month;
        state.navigate_month(-1);
        assert_eq!(state.visible_month, original_month - 1);
        assert_eq!(state.selected_day, 20_000);

        let latest = UsageCalendarState::opening(20_000, Some(19_900));
        assert_eq!(latest.selected_day, 19_900);
        let saved_day = civil_date_from_day(19_900);
        assert_eq!(
            latest.visible_month,
            month_index(saved_day.year, saved_day.month).unwrap()
        );
        assert_eq!(latest.selected_date_label(), "2024-06-26");
        assert_eq!(
            UsageCalendarState::opening(20_000, None).selected_day,
            20_000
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

    #[test]
    fn top_app_chart_selects_five_and_aggregates_others() {
        let apps = vec![
            app_summary("A", 100_000, 1, 1_000, 100),
            app_summary("B", 80_000, 2, 2_000, 200),
            app_summary("C", 60_000, 3, 3_000, 300),
            app_summary("D", 40_000, 4, 4_000, 400),
            app_summary("E", 20_000, 5, 5_000, 500),
            app_summary("F", 10_000, 6, 6_000, 600),
            app_summary("G", 5_000, 7, 7_000, 700),
        ];
        let chart = top_app_chart(&apps, TOP_ITEMS);
        assert_eq!(chart.total_apps, 7);
        assert_eq!(chart.total_ms, 315_000);
        assert_eq!(chart.entries.len(), 6);
        let labels: Vec<&str> = chart
            .entries
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        assert_eq!(labels, vec!["A", "B", "C", "D", "E", "Other apps (2)"]);
        assert_eq!(chart.entries[5].duration_ms, 15_000);
        assert_eq!(chart.entries[5].row.value, "15.0 s");
        assert!(chart.entries[5].row.detail.contains("2 apps"));
        assert!(chart.entries[5].row.detail.contains("13 opens"));
        assert!(chart.entries[5].row.detail.contains("cpu 13.0 s"));
        assert!((chart.entries[5].row.fraction.unwrap() - 15.0 / 315.0).abs() < 0.001);
        assert!((chart.entries[0].row.fraction.unwrap() - 100.0 / 315.0).abs() < 0.001);
    }

    #[test]
    fn top_app_chart_keeps_fewer_items_and_empty_states_honest() {
        let apps = vec![
            app_summary("A", 10_000, 1, 100, 10),
            app_summary("B", 5_000, 1, 100, 10),
            app_summary("C", 1_000, 1, 100, 10),
        ];
        let chart = top_app_chart(&apps, TOP_ITEMS);
        assert_eq!(chart.total_apps, 3);
        assert_eq!(chart.total_ms, 16_000);
        assert_eq!(chart.entries.len(), 3);
        assert!(chart
            .entries
            .iter()
            .all(|entry| !entry.label.contains("Other apps")));
        assert!(!chart.is_empty());
        let empty = top_app_chart(&[], TOP_ITEMS);
        assert!(empty.is_empty());
        assert_eq!(empty.total_ms, 0);
        assert_eq!(empty.total_apps, 0);
        let zero = top_app_chart(&[app_summary("Idle", 0, 0, 0, 0)], TOP_ITEMS);
        assert!(zero.is_empty());
        assert_eq!(more_summary(0, "sessions"), None);
        assert_eq!(
            more_summary(3, "sessions"),
            Some("3 more sessions not shown".to_string())
        );
        assert_eq!(
            APPS_CHART_EMPTY,
            "No foreground app usage matches the current search."
        );
    }

    #[test]
    fn selected_day_app_rows_caps_at_five_and_aggregates_others() {
        let sessions: Vec<AppForegroundSession> = (0..7)
            .map(|index| {
                let duration = (7 - index) as i64 * 10_000;
                session(
                    index as u64 + 1,
                    &format!("App {}", index + 1),
                    index as i64 * 100_000,
                    duration,
                    1,
                    1_000,
                    100,
                )
            })
            .collect();
        let rows = selected_day_app_rows(&sessions);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].label, "App 1");
        assert_eq!(rows[4].label, "App 5");
        assert_eq!(rows[5].label, "Other apps (2)");
        assert_eq!(rows[5].value, "30.0 s");
        assert!(rows[5].detail.contains("2 apps"));
        assert!(rows[5].detail.contains("2 opens"));
        assert!(rows[5].detail.contains("cpu 2.0 s"));
    }

    #[test]
    fn session_rows_cap_at_five_and_report_hidden_count() {
        let sessions: Vec<AppForegroundSession> = (0..8)
            .map(|index| {
                session(
                    index as u64 + 1,
                    &format!("S{}", index + 1),
                    index as i64 * 10_000,
                    (8 - index) as i64 * 1_000,
                    1,
                    100,
                    10,
                )
            })
            .collect();
        let (rows, hidden) = session_visual_rows(&sessions, TOP_ITEMS);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 3);
        assert!(rows[0].label.contains("S1"));
        assert_eq!(rows[0].value, "8.0 s");
        assert_eq!(rows[4].value, "4.0 s");
        let (short_rows, short_hidden) = session_visual_rows(&sessions[..2], TOP_ITEMS);
        assert_eq!(short_rows.len(), 2);
        assert_eq!(short_hidden, 0);
    }

    #[test]
    fn battery_rows_cap_at_five_newest_and_report_hidden_count() {
        let sessions: Vec<BatterySession> = (0..7)
            .map(|index| {
                battery_session(
                    index as u64 + 1,
                    index as i64 * 10_000,
                    (index as i64 + 1) * 1_000,
                    BatterySessionKind::Discharging,
                )
            })
            .collect();
        let (rows, hidden) = battery_visual_rows_from(&sessions, "", TOP_ITEMS);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 2);
        assert_eq!(rows[0].value, "7.0 s");
        assert_eq!(rows[4].value, "3.0 s");
        let (filtered, filtered_hidden) =
            battery_visual_rows_from(&sessions, "no-such-kind", TOP_ITEMS);
        assert!(filtered.is_empty());
        assert_eq!(filtered_hidden, 0);
        let (empty, empty_hidden) = battery_visual_rows_from(&[], "", TOP_ITEMS);
        assert!(empty.is_empty());
        assert_eq!(empty_hidden, 0);
    }

    #[test]
    fn recorded_days_cap_to_recent_five_and_report_hidden_count() {
        let mut archive_days = BTreeMap::new();
        let mut merged = Vec::new();
        for day in 100..=106 {
            let foreground = ((day - 99) as u64) * 10_000;
            archive_days.insert(day, day_summary(day, foreground));
            merged.push((day, 1usize, 2u64));
        }
        let (rows, hidden) = day_visual_rows_from(&merged, &archive_days);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 2);
        let newest = civil_date_from_day(106);
        assert_eq!(
            rows[0].label,
            format!("{:04}-{:02}-{:02}", newest.year, newest.month, newest.day)
        );
        assert_eq!(rows[0].value, "1.2 min");
        let fifth = civil_date_from_day(102);
        assert_eq!(
            rows[4].label,
            format!("{:04}-{:02}-{:02}", fifth.year, fifth.month, fifth.day)
        );
        assert_eq!(rows[4].value, "30.0 s");
        let (few, few_hidden) = day_visual_rows_from(&merged[..3], &archive_days);
        assert_eq!(few.len(), 3);
        assert_eq!(few_hidden, 0);
    }

    #[test]
    fn metric_rows_sort_recent_and_cap_at_five() {
        let metrics = vec![
            metric_snapshot("M1", Some(100)),
            metric_snapshot("M2", Some(200)),
            metric_snapshot("M3", Some(300)),
            metric_snapshot("M4", Some(400)),
            metric_snapshot("M5", Some(500)),
            metric_snapshot("M6", Some(600)),
            metric_snapshot("M7", None),
        ];
        let (rows, hidden) = metric_visual_rows_from(metrics);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 2);
        assert_eq!(rows[0].label, "M6");
        assert_eq!(rows[4].label, "M2");
        let (empty, empty_hidden) = metric_visual_rows_from(Vec::new());
        assert!(empty.is_empty());
        assert_eq!(empty_hidden, 0);
    }

    #[test]
    fn cleanup_log_caps_at_five_newest_and_reports_hidden_count() {
        let records: Vec<ActivityRecord> = (1u64..=7)
            .rev()
            .map(|index| activity_record(index * 1_000, index))
            .collect();
        let (rows, hidden) = activity_visual_rows(&records);
        assert_eq!(rows.len(), 5);
        assert_eq!(hidden, 2);
        assert_eq!(rows[0].value, "+7 MB");
        assert_eq!(rows[4].value, "+3 MB");
        let (empty, empty_hidden) = activity_visual_rows(&[]);
        assert!(empty.is_empty());
        assert_eq!(empty_hidden, 0);
    }

    #[test]
    fn apps_chart_layout_and_presentation_selector_fit_wide_and_narrow_widths() {
        for mode in data_chart::DATA_CHART_MODES {
            for width_value in [760.0_f32, 420.0, 240.0, 160.0] {
                let layout = apps_chart_layout(width_value, 100.0, 6, mode);
                assert_eq!(layout.card.left, 0.0);
                assert!(layout.card.right <= width_value + 0.001);
                assert!(layout.card.bottom > layout.card.top);
                assert!(layout.selector.left >= layout.card.left - 0.001);
                assert!(layout.selector.right <= layout.card.right + 0.001);
                assert!(layout.selector.bottom <= layout.body.top + 0.001);
                assert!(layout.body.bottom <= layout.card.bottom + 0.001);
                assert_eq!(layout.rows.len(), 6);
                for row in &layout.rows {
                    assert!(row.left >= layout.body.left - 0.001);
                    assert!(row.right <= layout.body.right + 0.001);
                    assert!(row.top >= layout.body.top - 0.001);
                    assert!(row.bottom <= layout.body.bottom + 0.001);
                    assert!(row.bottom >= row.top);
                }
                for pair in layout.rows.windows(2) {
                    assert!(pair[0].bottom <= pair[1].top + 0.001);
                }
                let rows = data_chart::selector_rows(layout.selector);
                let segments: Vec<(DataChartMode, D2D_RECT_F)> = rows
                    .iter()
                    .flat_map(|row| row.segments.iter().copied())
                    .collect();
                assert_eq!(segments.len(), data_chart::DATA_CHART_MODES.len());
                for (_mode, segment) in &segments {
                    assert!(segment.left >= layout.selector.left - 0.001);
                    assert!(segment.right <= layout.selector.right + 0.001);
                    assert!(segment.top >= layout.selector.top - 0.001);
                    assert!(segment.bottom <= layout.selector.bottom + 0.001);
                    assert!(segment.right > segment.left);
                }
                for (index, first) in segments.iter().enumerate() {
                    for second in segments.iter().skip(index + 1) {
                        let overlap_x =
                            first.1.right.min(second.1.right) - first.1.left.max(second.1.left);
                        let overlap_y =
                            first.1.bottom.min(second.1.bottom) - first.1.top.max(second.1.top);
                        assert!(!(overlap_x > 0.01 && overlap_y > 0.01));
                    }
                }
                for (mode, segment) in &segments {
                    let center_x = (segment.left + segment.right) * 0.5;
                    let center_y = (segment.top + segment.bottom) * 0.5;
                    let hit = segments.iter().find(|item| {
                        let bounds = item.1;
                        center_x >= bounds.left
                            && center_x <= bounds.right
                            && center_y >= bounds.top
                            && center_y <= bounds.bottom
                    });
                    assert_eq!(hit.map(|item| item.0), Some(*mode));
                }
            }
        }
        let empty = apps_chart_layout(760.0, 0.0, 0, DataChartMode::Bars);
        assert!(empty.rows.is_empty());
        assert_eq!(height(empty.selector), 0.0);
        assert!(data_chart::selector_rows(empty.selector).is_empty());
        assert!(height(empty.body) > 0.0);
        assert!(empty.card.bottom > empty.body.bottom);
        let non_empty = apps_chart_layout(760.0, 0.0, 3, DataChartMode::Bars);
        assert_eq!(non_empty.rows.len(), 3);
        assert!(height(non_empty.selector) > 0.0);
    }

    #[test]
    fn empty_sections_hide_their_selector_and_keep_card_height() {
        for mode in data_chart::DATA_CHART_MODES {
            let layout = section_card_layout(
                720.0,
                40.0,
                SPACE_4,
                720.0 - SPACE_4,
                0,
                mode,
                0,
                data_chart::selector_height(720.0 - 2.0 * SPACE_4),
            );
            assert_eq!(height(layout.selector), 0.0);
            assert!(data_chart::selector_rows(layout.selector).is_empty());
            assert!(layout.rows.is_empty());
            assert!(height(layout.body) > 0.0);
            assert!(layout.card.bottom > layout.body.bottom);
        }
        let non_empty = section_card_layout(
            720.0,
            40.0,
            SPACE_4,
            720.0 - SPACE_4,
            3,
            DataChartMode::Bars,
            0,
            data_chart::selector_height(720.0 - 2.0 * SPACE_4),
        );
        assert!(height(non_empty.selector) > 0.0);
        assert_eq!(non_empty.rows.len(), 3);
    }

    #[test]
    fn every_usage_section_layout_keeps_selector_body_and_rows_inside_the_card() {
        for width_value in [760.0_f32, 420.0, 240.0, 160.0] {
            for mode in data_chart::DATA_CHART_MODES {
                let layout = section_card_layout(
                    width_value,
                    40.0,
                    SPACE_4.min(width_value),
                    (width_value - SPACE_4).max(SPACE_4.min(width_value)),
                    5,
                    mode,
                    3,
                    data_chart::selector_height((width_value - 2.0 * SPACE_4).max(0.0)),
                );
                assert!(layout.card.left >= 0.0);
                assert!(layout.card.right <= width_value + 0.001);
                assert!(layout.selector.top > layout.card.top + 40.0);
                assert!(layout.selector.bottom <= layout.body.top + 0.001);
                assert!(layout.body.bottom <= layout.card.bottom + 0.001);
                assert!(layout
                    .rows
                    .iter()
                    .all(|row| row.left >= layout.body.left - 0.001
                        && row.right <= layout.body.right + 0.001
                        && row.bottom <= layout.body.bottom + 0.001));
                for pair in layout.rows.windows(2) {
                    assert!(pair[0].bottom <= pair[1].top + 0.001);
                }
                if let Some(more) = layout.more {
                    assert!(more.top >= layout.body.bottom - 0.001);
                    assert!(more.bottom <= layout.card.bottom + 0.001);
                }
            }
        }
    }

    #[test]
    fn row_outputs_stay_truthful_for_list_bars_and_plot_modes() {
        let day_rows = selected_day_app_rows(&[
            session(1, "A", 0, 10_000, 1, 100, 10),
            session(2, "B", 20_000, 5_000, 1, 100, 10),
        ]);
        assert_eq!(day_rows[0].value, "10.0 s");
        assert_eq!(day_rows[0].amount, Some(10.0));
        assert_eq!(day_rows[1].value, "5.0 s");
        assert_eq!(day_rows[1].amount, Some(5.0));
        assert_eq!(day_rows[1].fraction, Some(0.5));
        assert!(day_rows[0].detail.contains("1 opens"));

        let records = vec![activity_record(1_000, 7)];
        let (cleanup_rows, cleanup_hidden) = activity_visual_rows(&records);
        assert_eq!(cleanup_hidden, 0);
        assert_eq!(cleanup_rows[0].value, "+7 MB");
        assert_eq!(cleanup_rows[0].amount, Some(7.0 * 1024.0 * 1024.0));
        assert_eq!(cleanup_rows[0].fraction, Some(1.0));
        assert!(cleanup_rows[0].detail.contains("1 ops"));
        assert!(comparison_visual_rows(&UsageStore::new(1), 20_000).is_empty());
    }

    #[test]
    fn comparison_follows_the_selected_day_and_formats_durations() {
        let day = 20_000;
        let mut archive = UsageStore::new(0);
        let start = day * 86_400_000 + 1_000;
        assert!(archive.record_foreground_sample(
            "C:\\Apps\\a.exe",
            "A",
            start,
            30 * 60 * 1_000,
            true,
        ));
        assert!(archive.record_foreground_sample(
            "C:\\Apps\\a.exe",
            "A",
            (day - 1) * 86_400_000 + 1_000,
            45 * 60 * 1_000,
            true,
        ));
        assert!(archive.record_foreground_sample(
            "C:\\Apps\\a.exe",
            "A",
            (day - 20) * 86_400_000 + 1_000,
            90 * 60 * 1_000,
            true,
        ));
        let rows = comparison_visual_rows(&archive, day);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].label, "Foreground");
        assert_eq!(rows[0].value, "-15.0 min (-33.3%)");
        assert_eq!(rows[0].detail, "2024-10-04 30.0 min · 2024-10-03 45.0 min");
        assert!(rows.iter().all(|row| row.label != "Metric samples"));
    }

    #[test]
    fn metric_rows_plot_mixed_units_as_share_of_top_average() {
        let metrics = vec![
            metric_snapshot_with("cpu.total", "%", 4, &[40.0, 60.0]),
            metric_snapshot_with("memory.used", "bytes", 3, &[8_000_000_000.0]),
            metric_snapshot_with("clock.hertz", "Hz", 2, &[2_000_000_000.0]),
            metric_snapshot_with("temp.board", "C", 1, &[0.5]),
        ];
        let (rows, hidden) = metric_visual_rows_from(metrics);
        assert_eq!(hidden, 0);
        assert_eq!(rows[0].label, "CPU total");
        assert_eq!(rows[0].value, "avg 50.0 %");
        assert_eq!(rows[1].value, "avg 8000000000.0 bytes");
        assert_eq!(rows[2].value, "avg 2000000000.0 Hz");
        assert_eq!(rows[3].value, "avg 0.5 C");
        assert_eq!(rows[1].amount, Some(100.0));
        let cpu_share = 50.0 / 8_000_000_000.0 * 100.0;
        assert!((rows[0].amount.unwrap() - cpu_share).abs() < 1e-12);
        let hertz_share = 2_000_000_000.0 / 8_000_000_000.0 * 100.0;
        assert!((rows[2].amount.unwrap() - hertz_share).abs() < 1e-9);
        assert!(rows.iter().all(|row| row.amount.unwrap() <= 100.0));
        assert!(rows.iter().any(|row| row.amount.unwrap() < 0.001));
        assert_ne!(rows[1].amount, Some(8_000_000_000.0));
        assert!(rows[0].detail.contains("of top average"));
        for row in &rows {
            assert!(row.fraction.unwrap() <= 1.0);
        }
    }

    #[test]
    fn summary_copy_makes_total_scope_explicit() {
        assert_eq!(
            foreground_apps_detail(1, 2, 10_000),
            "1 of 2 tracked · 10.0 s all-time"
        );
        assert_eq!(METRIC_SAMPLES_LABEL, "Metric raw samples");
        assert_eq!(METRIC_SAMPLES_DETAIL, "Kept by local metric history");
        assert_eq!(RECORDED_DAYS_LABEL, "Recorded days");
        assert_eq!(RECORDED_DAYS_DETAIL, "Usage or metric day buckets");
    }
}
