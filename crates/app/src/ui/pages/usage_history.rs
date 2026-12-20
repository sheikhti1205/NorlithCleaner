//! Dedicated usage-history page over the local usage archive, recorded metric
//! buckets and cleanup runs. Dates are recorded buckets; no synthetic samples
//! are added.

use std::collections::BTreeMap;

use norlith_core::memory::MemoryDisplay;
use norlith_core::usage::{civil_date_from_day, CalendarDaySummary, MetricDelta, UsageRange};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::activity_store::ActivityRecord;
use crate::clock::local_timestamp_ms;
use crate::ui::tokens::{
    SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas};

use super::{
    draw_card_title, draw_page_heading, page_header_layout, screen_rect, HitRegion, PageContext,
    PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const SUMMARY_CARDS: usize = 4;
const SUMMARY_HEIGHT: f32 = 88.0;
const ROW_HEIGHT: f32 = 44.0;

#[derive(Clone, Debug, PartialEq)]
pub struct UsageHistoryLayout {
    pub header: D2D_RECT_F,
    pub summary: [D2D_RECT_F; SUMMARY_CARDS],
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

fn usage_rows(context: &PageContext<'_>) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let archive = context.shell.usage_archive();
    let apps = archive
        .top_by_foreground(10)
        .into_iter()
        .map(|app| {
            format!(
                "{}  |  {} foreground  |  {} opens  |  peak {}",
                app.display_name,
                format_duration_ms(app.foreground_ms),
                app.observed_activations,
                MemoryDisplay::format_bytes(app.peak_working_set_bytes)
            )
        })
        .collect();
    let sessions = archive
        .foreground_sessions
        .iter()
        .rev()
        .take(10)
        .map(|session| {
            format!(
                "{}  |  {}  |  {}  |  {} opens",
                local_timestamp_ms(session.start_ms as u64),
                session.display_name,
                format_duration_ms(session.duration_ms()),
                session.observed_activations
            )
        })
        .collect();
    let battery = archive
        .battery_sessions
        .iter()
        .rev()
        .take(10)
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
    (apps, sessions, battery, comparison)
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

    let (apps, sessions, battery, comparison) = usage_rows(context);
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

    let apps_card = rect(0.0, y, width, y + section_height(apps.len()));
    let app_rows = make_rows(apps.len().max(1), y + 66.0);
    y = apps_card.bottom + SECTION_GAP;

    let sessions_card = rect(0.0, y, width, y + section_height(sessions.len()));
    let session_rows = make_rows(sessions.len().max(1), y + 66.0);
    y = sessions_card.bottom + SECTION_GAP;

    let battery_card = rect(0.0, y, width, y + section_height(battery.len()));
    let battery_rows = make_rows(battery.len().max(1), y + 66.0);
    y = battery_card.bottom + SECTION_GAP;

    let comparison_card = rect(0.0, y, width, y + section_height(comparison.len()));
    let comparison_rows = make_rows(comparison.len().max(1), y + 66.0);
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

pub fn hit_regions(_context: &PageContext<'_>) -> Vec<HitRegion> {
    Vec::new()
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
        value,
        rect(inner.left, inner.top + 16.0, inner.right, inner.top + 44.0),
        brush_ref(&canvas.brushes.ink),
    );
    canvas.text_caption(
        detail,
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
    draw_card_title(
        canvas,
        crate::ui::icons::Icon::Activity,
        title_bounds,
        title,
    );
    canvas.text_caption(
        subtitle,
        rect(
            card.left + SPACE_3,
            card.top + 40.0,
            card.right - SPACE_3,
            card.top + 58.0,
        ),
        brush_ref(&canvas.brushes.muted),
    );
    if lines.is_empty() {
        canvas.text_small(
            empty,
            screen_rect(context.viewport, rows[0], context.scroll_offset),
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
        let max_chars = (((width(clipped) / (TYPE_SMALL * 0.56)).floor() as usize).max(4));
        let wrapped = crate::ui::charts::wrap_lines(line, max_chars, 2);
        for (index, text) in wrapped.iter().enumerate() {
            let top = clipped.top + index as f32 * 18.0;
            if top + 16.0 > clipped.bottom {
                break;
            }
            canvas.text_small(
                text,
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
            clipped.bottom,
            clipped.right,
            clipped.bottom + 1.0,
        );
        canvas.fill_rect(rule, brush_ref(&canvas.brushes.border));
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

    let (apps, sessions, battery, comparison) = usage_rows(context);
    draw_section_card(
        canvas,
        context,
        measured.apps_card,
        &measured.app_rows,
        "Foreground apps",
        "Apps with the most observed foreground time; time, opens and peak working set.",
        "No foreground app usage has been recorded yet.",
        &apps,
    );
    draw_section_card(
        canvas,
        context,
        measured.sessions_card,
        &measured.session_rows,
        "Recent foreground sessions",
        "Newest observed switches and how long each stayed in front.",
        "No foreground sessions have been recorded yet.",
        &sessions,
    );
    draw_section_card(
        canvas,
        context,
        measured.battery_card,
        &measured.battery_rows,
        "Battery sessions",
        "Real charge, duration and rate readings; unavailable fields stay absent.",
        "No battery sessions have been recorded yet.",
        &battery,
    );
    draw_section_card(
        canvas,
        context,
        measured.comparison_card,
        &measured.comparison_rows,
        "Recent comparison",
        "Latest recorded day against the previous day, using only recorded data.",
        "No recorded days to compare yet.",
        &comparison,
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

    #[test]
    fn section_height_stays_positive_and_grows_with_rows() {
        assert!(section_height(0) > 76.0);
        assert!(section_height(3) > section_height(1));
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
}
