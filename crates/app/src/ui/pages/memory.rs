//! Memory page: one capacity panel, load history chart and top processes by
//! working set.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{self, ChartInput, SeriesColor};
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas, TextAlign};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    control_hits, draw_card_title, draw_chart_card, draw_page_heading, draw_process_table,
    metric_entry, page_header_layout, process_table_hits, process_table_layout_with_actions,
    screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page, tweened_entry_text,
    visible_process_count, ChartControlsLayout, ChartResizeLayout, HitRegion, PageContext,
    PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING, SECTION_GAP,
};

const CARD_PADDING: f32 = SPACE_4;
const TITLE_HEIGHT: f32 = 24.0;
const SUMMARY_LABEL_HEIGHT: f32 = 16.0;
const SUMMARY_VALUE_HEIGHT: f32 = 30.0;
const SUMMARY_STRIP_HEIGHT: f32 = 12.0;
const SUMMARY_RATIO_HEIGHT: f32 = 16.0;
const SUMMARY_COLUMN_GAP: f32 = SPACE_3;
const SUMMARY_STACK_WIDTH: f32 = 260.0;
const DETAIL_ROW_HEIGHT: f32 = 40.0;
const DETAIL_ROW_GAP: f32 = SPACE_1;
const DETAIL_MESSAGE_HEIGHT: f32 = 44.0;
const DETAIL_LABELS: [&str; 4] = [
    "Cached",
    "Committed / limit",
    "System memory (paged)",
    "System memory (nonpaged)",
];

/// Geometry of the single Memory now capacity panel.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryCapacityLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub summary: D2D_RECT_F,
    pub in_use_label: D2D_RECT_F,
    pub in_use_value: D2D_RECT_F,
    pub available_label: D2D_RECT_F,
    pub available_value: D2D_RECT_F,
    pub strip: D2D_RECT_F,
    pub ratio: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measured content-space geometry of the Memory page.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryLayout {
    pub header: D2D_RECT_F,
    pub capacity: MemoryCapacityLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

fn capacity_layout(width: f32, top: f32, details_available: bool) -> MemoryCapacityLayout {
    let width = width.max(0.0);
    let inner_left = CARD_PADDING.min(width * 0.5);
    let inner_right = (width - CARD_PADDING).max(inner_left);
    let inner_width = inner_right - inner_left;
    let title = rect(
        inner_left,
        top + CARD_PADDING,
        inner_right,
        top + CARD_PADDING + TITLE_HEIGHT,
    );
    let updated = title;
    let mut y = title.bottom + SPACE_3;

    let summary_top = y;
    let pad = SPACE_3;
    let content_left = inner_left + pad;
    let content_right = (inner_right - pad).max(content_left);
    let content_width = content_right - content_left;
    let mut cursor = summary_top + pad;
    let stacked = content_width < SUMMARY_STACK_WIDTH;
    let (in_use_label, in_use_value, available_label, available_value);
    if stacked {
        in_use_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        in_use_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT + SPACE_2;
        available_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        available_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    } else {
        let column_width = ((content_width - SUMMARY_COLUMN_GAP) * 0.5).max(0.0);
        let left_right = content_left + column_width;
        let right_left = left_right + SUMMARY_COLUMN_GAP;
        in_use_label = rect(
            content_left,
            cursor,
            left_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        available_label = rect(
            right_left,
            cursor,
            right_left + column_width,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        in_use_value = rect(
            content_left,
            cursor,
            left_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        available_value = rect(
            right_left,
            cursor,
            right_left + column_width,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    }
    cursor += SPACE_2;
    let strip = rect(
        content_left,
        cursor,
        content_right,
        cursor + SUMMARY_STRIP_HEIGHT,
    );
    cursor = strip.bottom + SPACE_2;
    let ratio = rect(
        content_left,
        cursor,
        content_right,
        cursor + SUMMARY_RATIO_HEIGHT,
    );
    cursor = ratio.bottom + pad;
    let summary = rect(inner_left, summary_top, inner_right, cursor);
    y = summary.bottom + SPACE_3;

    let mut rows = Vec::new();
    let message;
    if details_available {
        message = None;
        for index in 0..DETAIL_LABELS.len() {
            let row_top = y + index as f32 * (DETAIL_ROW_HEIGHT + DETAIL_ROW_GAP);
            rows.push(rect(
                inner_left,
                row_top,
                inner_right,
                row_top + DETAIL_ROW_HEIGHT,
            ));
        }
        y += DETAIL_LABELS.len() as f32 * DETAIL_ROW_HEIGHT
            + (DETAIL_LABELS.len() as f32 - 1.0) * DETAIL_ROW_GAP;
    } else {
        message = Some(rect(inner_left, y, inner_right, y + DETAIL_MESSAGE_HEIGHT));
        y += DETAIL_MESSAGE_HEIGHT;
    }
    let bottom = y + CARD_PADDING;
    MemoryCapacityLayout {
        card: rect(0.0, top, width, bottom),
        title,
        updated,
        summary,
        in_use_label,
        in_use_value,
        available_label,
        available_value,
        strip,
        ratio,
        rows,
        message,
        height: bottom - top,
    }
}

/// Lays out the Memory page for a content width, process count, chart height
/// and whether extra memory detail rows are available.
pub fn layout_for(
    width: f32,
    process_count: usize,
    chart_height: f32,
    details_available: bool,
) -> MemoryLayout {
    let width = width.max(0.0);
    let chart_height = clamped_chart_height(chart_height);
    let header = page_header_layout(width);
    let capacity = capacity_layout(width, header.bottom + SECTION_GAP, details_available);
    let mut y = capacity.card.bottom + SECTION_GAP;
    let controls = chart_controls_layout(width, y);
    y += controls.height + SPACE_2;
    let chart = rect(0.0, y, width, y + chart_height);
    let resize = chart_resize_layout(width, chart.bottom);
    y = resize.bounds.bottom + SECTION_GAP;
    let processes = process_table_layout_with_actions(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    MemoryLayout {
        header,
        capacity,
        controls,
        chart,
        resize,
        processes,
        content_height,
    }
}

fn details_available(context: &PageContext<'_>) -> bool {
    let memory = &context.telemetry.memory;
    memory.cached.is_available()
        || memory.committed.is_available()
        || memory.kernel_paged.is_available()
        || memory.kernel_nonpaged.is_available()
}

/// Measures the Memory page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> MemoryLayout {
    layout_for(
        context.content_width,
        visible_process_count(context, &context.telemetry.memory.top_processes),
        context.chart_height(),
        details_available(context),
    )
}

/// Interactive regions returned by the Memory page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &measured.controls,
    );
    hits.extend(chart_resize_hits(context.page, context, &measured.resize));
    process_table_hits(
        &mut hits,
        context,
        &measured.processes,
        &context.telemetry.memory.top_processes,
        ProcessEmphasis::Memory,
    );
    hits
}

fn memory_value_text(
    context: &PageContext<'_>,
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
) -> String {
    if !entry.is_available() || !entry.value.value.is_finite() {
        return "No reading".to_string();
    }
    tweened_entry_text(context, entry, previous)
}

fn previous_memory<'a>(
    context: &'a PageContext<'_>,
) -> Option<&'a crate::sampler::telemetry::MemorySection> {
    context.previous_telemetry.map(|bundle| &bundle.memory)
}

fn memory_split(context: &PageContext<'_>) -> Option<(f64, f64, f64)> {
    let memory = &context.telemetry.memory;
    if !memory.total.is_available()
        || !memory.used.is_available()
        || !memory.available.is_available()
    {
        return None;
    }
    let total = memory.total.value.value;
    let used = memory.used.value.value;
    let available = memory.available.value.value;
    if !total.is_finite() || !used.is_finite() || !available.is_finite() || total <= 0.0 {
        return None;
    }
    let sum = used + available;
    if (sum - total).abs() > total * 0.01 {
        return None;
    }
    Some((used.clamp(0.0, total), available.clamp(0.0, total), total))
}

fn format_updated(context: &PageContext<'_>) -> String {
    let captured = context.telemetry.captured_at.max(0) as u64;
    let full = crate::clock::local_timestamp_ms(captured.saturating_mul(1_000));
    let time = full.split_whitespace().nth(1).unwrap_or(full.as_str());
    format!("Updated {time}")
}

fn draw_metric_value(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    text: &str,
    align: TextAlign,
    muted: bool,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let fitted = charts::fit_text(text, width(bounds), TYPE_HEADING);
    let _ = canvas.text(
        &fitted,
        bounds,
        TYPE_HEADING,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        align,
        true,
        brush_ref(if muted {
            &canvas.brushes.muted
        } else {
            &canvas.brushes.ink
        }),
    );
}

fn draw_capacity_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &MemoryCapacityLayout,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Memory, title, "Memory now");
    let updated_text = format_updated(context);
    let _ = canvas.text(
        &charts::fit_text(&updated_text, width(updated) * 0.5, TYPE_CAPTION),
        updated,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Trailing,
        true,
        brush_ref(&canvas.brushes.muted),
    );

    let summary = screen_rect(context.viewport, layout.summary, context.scroll_offset);
    canvas.inset_panel(summary, RADIUS_CONTROL);
    let memory = &context.telemetry.memory;
    let previous = previous_memory(context);
    let used_text = memory_value_text(context, &memory.used, previous.map(|m| &m.used));
    let available_text =
        memory_value_text(context, &memory.available, previous.map(|m| &m.available));

    let draw_label = |world: D2D_RECT_F, text: &str| {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if width(bounds) > 0.0 && height(bounds) > 0.0 {
            let fitted = charts::fit_text(text, width(bounds), TYPE_SMALL);
            let _ = canvas.text(
                &fitted,
                bounds,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        }
    };
    draw_label(layout.in_use_label, "In use");
    draw_label(layout.available_label, "Available");
    draw_metric_value(
        canvas,
        screen_rect(context.viewport, layout.in_use_value, context.scroll_offset),
        &used_text,
        TextAlign::Leading,
        !memory.used.is_available(),
    );
    draw_metric_value(
        canvas,
        screen_rect(
            context.viewport,
            layout.available_value,
            context.scroll_offset,
        ),
        &available_text,
        TextAlign::Leading,
        !memory.available.is_available(),
    );

    let strip = screen_rect(context.viewport, layout.strip, context.scroll_offset);
    if width(strip) > 0.0 && height(strip) > 0.0 {
        let radius = height(strip) * 0.5;
        canvas.fill_round(strip, radius, brush_ref(&canvas.brushes.track));
        if let Some((used, available, total)) = memory_split(context) {
            let used_right =
                (strip.left + width(strip) * (used / total) as f32).clamp(strip.left, strip.right);
            let available_left = (strip.right - width(strip) * (available / total) as f32)
                .clamp(strip.left, used_right);
            if used_right > strip.left {
                let used_rect = rect(strip.left, strip.top, used_right, strip.bottom);
                canvas.fill_round(used_rect, radius, brush_ref(&canvas.brushes.chart_blue));
            }
            if available_left < strip.right {
                let available_rect = rect(available_left, strip.top, strip.right, strip.bottom);
                canvas.fill_round(
                    available_rect,
                    radius,
                    brush_ref(&canvas.brushes.chart_teal),
                );
            }
        }
    }
    if let Some((used, _, total)) = memory_split(context) {
        let ratio = screen_rect(context.viewport, layout.ratio, context.scroll_offset);
        if width(ratio) > 0.0 && height(ratio) > 0.0 {
            let percent = (used / total * 100.0).round() as u64;
            let text = format!(
                "{percent}% in use · {} total",
                memory.total.value.display_value()
            );
            let fitted = charts::fit_text(&text, width(ratio), TYPE_CAPTION);
            let _ = canvas.text(
                &fitted,
                ratio,
                TYPE_CAPTION,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        }
    }

    if let Some(message) = layout.message {
        let bounds = screen_rect(context.viewport, message, context.scroll_offset);
        if width(bounds) > 0.0 && height(bounds) > 0.0 {
            canvas.nested_row(bounds, false, false);
            let inner = rect(
                bounds.left + SPACE_3,
                bounds.top,
                (bounds.right - SPACE_3).max(bounds.left + SPACE_3),
                bounds.bottom,
            );
            let text = "Windows didn't report extra memory details.";
            let fitted = charts::fit_text(text, width(inner), TYPE_SMALL);
            let _ = canvas.text(
                &fitted,
                inner,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        }
    } else {
        let values = [
            memory_value_text(context, &memory.cached, previous.map(|m| &m.cached)),
            if memory.committed.is_available() && memory.commit_limit.is_available() {
                format!(
                    "{} / {}",
                    tweened_entry_text(context, &memory.committed, previous.map(|m| &m.committed)),
                    tweened_entry_text(
                        context,
                        &memory.commit_limit,
                        previous.map(|m| &m.commit_limit)
                    )
                )
            } else {
                memory_value_text(context, &memory.committed, previous.map(|m| &m.committed))
            },
            memory_value_text(
                context,
                &memory.kernel_paged,
                previous.map(|m| &m.kernel_paged),
            ),
            memory_value_text(
                context,
                &memory.kernel_nonpaged,
                previous.map(|m| &m.kernel_nonpaged),
            ),
        ];
        for (index, row) in layout.rows.iter().enumerate() {
            let bounds = screen_rect(context.viewport, *row, context.scroll_offset);
            if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
                continue;
            }
            canvas.nested_row(bounds, false, false);
            let inner = rect(
                bounds.left + SPACE_3,
                bounds.top,
                (bounds.right - SPACE_3).max(bounds.left + SPACE_3),
                bounds.bottom,
            );
            let label = DETAIL_LABELS.get(index).copied().unwrap_or_default();
            let value = values
                .get(index)
                .map(String::as_str)
                .unwrap_or("No reading");
            let value_width = (width(inner) * 0.42).clamp(64.0, 200.0).min(width(inner));
            let label_bounds = rect(
                inner.left,
                inner.top,
                (inner.right - value_width - SPACE_2).max(inner.left),
                inner.bottom,
            );
            let value_bounds = rect(
                inner.right - value_width,
                inner.top,
                inner.right,
                inner.bottom,
            );
            let text_top = inner.top + ((height(inner) - 16.0) * 0.5).max(0.0);
            let label_line = rect(
                label_bounds.left,
                text_top,
                label_bounds.right,
                (text_top + 16.0).min(inner.bottom),
            );
            let value_line = rect(
                value_bounds.left,
                text_top,
                value_bounds.right,
                (text_top + 16.0).min(inner.bottom),
            );
            let fitted_label = charts::fit_text(label, width(label_line), TYPE_SMALL);
            let _ = canvas.text(
                &fitted_label,
                label_line,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
            let fitted_value = charts::fit_text(value, width(value_line), TYPE_SMALL);
            let _ = canvas.text(
                &fitted_value,
                value_line,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Trailing,
                true,
                brush_ref(&canvas.brushes.ink),
            );
        }
    }
}

/// Paints the Memory page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    draw_capacity_card(canvas, context, &measured.capacity);

    let metrics = timeline_metrics_for_page(Page::Memory).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Used", "Available"];
    let colors = [SeriesColor::Blue, SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::MEMORY_AVAILABLE)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live memory availability reading is available.");
    let input = ChartInput {
        title: "Memory used and available",
        unit: MetricUnit::Bytes,
        range: context.range(),
        series: &timeline.series,
        labels: &labels,
        colors: &colors,
        presentation: context.presentation(),
        baseline: 0.0,
        full_scale: None,
        unavailable_reason: Some(reason),
        composition: true,
        time_window: context.chart_time_window(),
        combo_styles: &[],
        buckets: &timeline.buckets,
        inspecting: context.is_inspecting(),
        recorded_span: context.chart_recorded_span(),
    };
    draw_chart_card(
        canvas,
        context,
        1,
        &measured.controls,
        measured.chart,
        &input,
    );

    draw_process_table(
        canvas,
        context,
        2,
        &measured.processes,
        "Top processes by memory",
        &context.telemetry.memory.top_processes,
        ProcessEmphasis::Memory,
        context
            .telemetry
            .memory
            .processes_unavailable_reason
            .as_deref(),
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
    fn layout_keeps_capacity_panel_above_controls_and_processes() {
        let layout = layout_for(720.0, 4, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT, true);
        assert_eq!(layout.capacity.rows.len(), DETAIL_LABELS.len());
        assert!(layout.capacity.message.is_none());
        assert!(layout.capacity.rows[0].top >= layout.capacity.card.top);
        assert!(layout.capacity.rows.last().unwrap().bottom <= layout.capacity.card.bottom);
        assert!(layout.controls.range.top >= layout.capacity.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.processes.card.top >= layout.resize.bounds.bottom);
        assert_eq!(layout.processes.rows.len(), 4);
        assert!(layout.content_height > layout.processes.card.bottom);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn missing_details_use_one_honest_message_row() {
        let layout = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT, false);
        assert!(layout.capacity.rows.is_empty());
        let message = layout.capacity.message.expect("detail message");
        assert!(message.top >= layout.capacity.summary.bottom);
        assert!(message.bottom <= layout.capacity.card.bottom);
        let with_details = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT, true);
        assert_eq!(with_details.capacity.rows.len(), 4);
        assert!(with_details.capacity.card.bottom > layout.capacity.card.bottom);
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn narrow_layout_stacks_summary_and_controls_without_overflow() {
        let layout = layout_for(220.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT, false);
        assert!(layout.capacity.card.left >= 0.0);
        assert!(layout.capacity.card.right <= 220.0 + 1e-3);
        assert!(layout.capacity.in_use_label.bottom <= layout.capacity.in_use_value.top + 1e-3);
        assert!(layout.capacity.available_label.top >= layout.capacity.in_use_value.bottom - 1e-3);
        assert!(layout.capacity.ratio.bottom <= layout.capacity.summary.bottom);
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }
}
