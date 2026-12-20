//! Dedicated usage-history page over every locally recorded metric bucket and
//! cleanup run. Dates are recorded buckets; no synthetic samples are added.

use std::collections::BTreeMap;

use norlith_core::usage::civil_date_from_day;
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
const ROW_HEIGHT: f32 = 32.0;

#[derive(Clone, Debug, PartialEq)]
pub struct UsageHistoryLayout {
    pub header: D2D_RECT_F,
    pub summary: [D2D_RECT_F; SUMMARY_CARDS],
    pub metrics_card: D2D_RECT_F,
    pub metrics_rows: Vec<D2D_RECT_F>,
    pub days_card: D2D_RECT_F,
    pub day_rows: Vec<D2D_RECT_F>,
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

    let snapshot = context.history.snapshot();
    let activity = context.shell.activity_records();
    let days = recorded_day_summaries(context);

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

    let metrics_card = rect(0.0, y, width, y + section_height(snapshot.metrics.len()));
    let metrics_rows = make_rows(snapshot.metrics.len().max(1), y + 66.0);
    y = metrics_card.bottom + SECTION_GAP;

    let days_card = rect(0.0, y, width, y + section_height(days.len()));
    let day_rows = make_rows(days.len().max(1), y + 66.0);
    y = days_card.bottom + SECTION_GAP;

    let activity_card = rect(0.0, y, width, y + section_height(activity.len()));
    let activity_rows = make_rows(activity.len().max(1), y + 66.0);
    let content_height = activity_card.bottom + BOTTOM_PADDING;

    UsageHistoryLayout {
        header,
        summary,
        metrics_card,
        metrics_rows,
        days_card,
        day_rows,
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
        canvas.text_small(line, clipped, brush_ref(&canvas.brushes.ink));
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
                "{}  ·  {} raw  ·  {} buckets  ·  avg {:.1}{} ({:.1}–{:.1})",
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
    recorded_day_summaries(context)
        .into_iter()
        .map(|(day, metrics, buckets)| {
            let date = civil_date_from_day(day);
            format!(
                "{:04}-{:02}-{:02}  ·  {} metrics  ·  {} rollup samples",
                date.year, date.month, date.day, metrics, buckets
            )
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
                "{}  ·  {}  ·  {} ops ({} failed)  ·  {:+.1} MiB",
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
    let records = context.shell.activity_records();
    let days = recorded_day_summaries(context);
    let raw_samples: usize = snapshot.metrics.iter().map(|metric| metric.raw.len()).sum();
    let started = snapshot
        .started_at
        .map(|at| local_timestamp_ms(at.saturating_mul(1000) as u64))
        .unwrap_or_else(|| "Not recorded yet".to_string());

    draw_summary_card(
        canvas,
        context,
        measured.summary[0],
        "Tracked metrics",
        &snapshot.metrics.len().to_string(),
        &format!("Since {started}"),
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[1],
        "Stored raw samples",
        &raw_samples.to_string(),
        "All samples kept on this PC",
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[2],
        "Recorded days",
        &days.len().to_string(),
        "Every day bucket retained",
    );
    draw_summary_card(
        canvas,
        context,
        measured.summary[3],
        "Cleanup runs",
        &records.len().to_string(),
        "Local activity log",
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
    let day_lines = day_lines(context);
    draw_section_card(
        canvas,
        context,
        measured.days_card,
        &measured.day_rows,
        "Recorded days",
        "Day buckets preserved without a 90-day cut-off.",
        "No recorded day buckets yet.",
        &day_lines,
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
}
