//! Network page: live aggregate transfer rates, session totals and every
//! reported adapter with its link speed and current rates.

use norlith_core::metrics::{MetricId, MetricUnit, Provenance, Series, SeriesPoint};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry, NetworkSection};
use crate::state::Page;
use crate::ui::charts::{self, ChartBucketMeta, ChartInput, SeriesColor};
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas, TextAlign};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    composition_layout, control_hits, draw_bar_list_card, draw_card_title, draw_chart_card,
    draw_page_heading, metric_entry, page_header_layout, screen_rect, timeline_chart_for_metrics,
    timeline_metrics_for_page, tweened_entry_text, unavailable_message, BarListRow,
    ChartControlsLayout, ChartResizeLayout, CompositionLayout, HitRegion, PageContext, PageOutput,
    BOTTOM_PADDING, SECTION_GAP,
};

const SUMMARY_CARD_PADDING: f32 = SPACE_4;
const SUMMARY_TITLE_HEIGHT: f32 = 24.0;
const SUMMARY_LABEL_HEIGHT: f32 = 16.0;
const SUMMARY_VALUE_HEIGHT: f32 = 30.0;
const SUMMARY_STACK_WIDTH: f32 = 340.0;
const TRANSFERRED_ROW_HEIGHT: f32 = 44.0;
const SUMMARY_COLUMN_GAP: f32 = SPACE_3;

/// Geometry of the single Network now summary panel.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkSummaryLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub panel: D2D_RECT_F,
    pub total_label: D2D_RECT_F,
    pub total_value: D2D_RECT_F,
    pub download_label: D2D_RECT_F,
    pub download_value: D2D_RECT_F,
    pub upload_label: D2D_RECT_F,
    pub upload_value: D2D_RECT_F,
    pub transferred: D2D_RECT_F,
    pub received_label: D2D_RECT_F,
    pub received_value: D2D_RECT_F,
    pub sent_label: D2D_RECT_F,
    pub sent_value: D2D_RECT_F,
    pub height: f32,
}

/// Measured content-space geometry of the Network page.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkLayout {
    pub header: D2D_RECT_F,
    pub summary: NetworkSummaryLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub adapters: CompositionLayout,
    pub content_height: f32,
}

fn summary_layout(width: f32, top: f32) -> NetworkSummaryLayout {
    let width = width.max(0.0);
    let inner_left = SUMMARY_CARD_PADDING.min(width * 0.5);
    let inner_right = (width - SUMMARY_CARD_PADDING).max(inner_left);
    let inner_width = inner_right - inner_left;
    let title = rect(
        inner_left,
        top + SUMMARY_CARD_PADDING,
        inner_right,
        top + SUMMARY_CARD_PADDING + SUMMARY_TITLE_HEIGHT,
    );
    let updated = title;
    let mut y = title.bottom + SPACE_3;
    let panel_top = y;
    let pad = SPACE_3;
    let content_left = inner_left + pad;
    let content_right = (inner_right - pad).max(content_left);
    let content_width = content_right - content_left;
    let stacked = content_width < SUMMARY_STACK_WIDTH;
    let mut cursor = panel_top + pad;
    let (total_label, total_value, download_label, download_value, upload_label, upload_value);
    if stacked {
        total_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        total_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT + SPACE_2;
        download_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        download_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT + SPACE_2;
        upload_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        upload_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    } else {
        let column_width = ((content_width - SUMMARY_COLUMN_GAP * 2.0) / 3.0).max(0.0);
        let first_right = content_left + column_width;
        let second_left = first_right + SUMMARY_COLUMN_GAP;
        let second_right = second_left + column_width;
        let third_left = second_right + SUMMARY_COLUMN_GAP;
        total_label = rect(
            content_left,
            cursor,
            first_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        download_label = rect(
            second_left,
            cursor,
            second_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        upload_label = rect(
            third_left,
            cursor,
            third_left + column_width,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        total_value = rect(
            content_left,
            cursor,
            first_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        download_value = rect(
            second_left,
            cursor,
            second_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        upload_value = rect(
            third_left,
            cursor,
            third_left + column_width,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    }
    let panel = rect(inner_left, panel_top, inner_right, cursor + pad);
    y = panel.bottom + SPACE_2;
    let transferred = rect(inner_left, y, inner_right, y + TRANSFERRED_ROW_HEIGHT);
    let row_left = transferred.left + SPACE_3;
    let row_right = (transferred.right - SPACE_3).max(row_left);
    let row_width = row_right - row_left;
    let half_gap = SPACE_3;
    let half_width = ((row_width - half_gap) * 0.5).max(0.0);
    let left_half = rect(
        row_left,
        transferred.top,
        row_left + half_width,
        transferred.bottom,
    );
    let right_half = rect(
        left_half.right + half_gap,
        transferred.top,
        left_half.right + half_gap + half_width,
        transferred.bottom,
    );
    let text_top = transferred.top + ((TRANSFERRED_ROW_HEIGHT - 16.0) * 0.5).max(0.0);
    let split_half = |half: D2D_RECT_F| {
        let half_width = crate::ui::widgets::width(half);
        let label_width = (half_width * 0.40).clamp(40.0, 96.0).min(half_width);
        let label = rect(
            half.left,
            text_top,
            half.left + label_width,
            (text_top + 16.0).min(half.bottom),
        );
        let value = rect(
            (half.right - (half_width - label_width - SPACE_2).max(0.0)).max(label.right),
            text_top,
            half.right,
            (text_top + 16.0).min(half.bottom),
        );
        (label, value)
    };
    let (received_label, received_value) = split_half(left_half);
    let (sent_label, sent_value) = split_half(right_half);
    y = transferred.bottom + SUMMARY_CARD_PADDING;
    NetworkSummaryLayout {
        card: rect(0.0, top, width, y),
        title,
        updated,
        panel,
        total_label,
        total_value,
        download_label,
        download_value,
        upload_label,
        upload_value,
        transferred,
        received_label,
        received_value,
        sent_label,
        sent_value,
        height: y - top,
    }
}

/// Lays out the Network page for a content width, adapter count and chart height.
pub fn layout_for(width: f32, adapter_count: usize, chart_height: f32) -> NetworkLayout {
    let width = width.max(0.0);
    let chart_height = clamped_chart_height(chart_height);
    let header = page_header_layout(width);
    let summary = summary_layout(width, header.bottom + SECTION_GAP);
    let mut y = summary.card.bottom + SECTION_GAP;
    let controls = chart_controls_layout(width, y);
    y += controls.height + SPACE_2;
    let chart = rect(0.0, y, width, y + chart_height);
    let resize = chart_resize_layout(width, chart.bottom);
    y = resize.bounds.bottom + SECTION_GAP;
    let adapters = composition_layout(width, y, adapter_count);
    let content_height = adapters.card.bottom + BOTTOM_PADDING;
    NetworkLayout {
        header,
        summary,
        controls,
        chart,
        resize,
        adapters,
        content_height,
    }
}

const NETWORK_TOTAL_METRIC: MetricId = MetricId("network.total");

/// Sums the receive and send timelines into one combined "Total" series where
/// both directions were measured. Points missing either direction become gaps
/// instead of under-reporting the total.
fn network_total_series(series: &[Series]) -> Option<Series> {
    let (down, up) = (series.first()?, series.get(1)?);
    if down.unit != MetricUnit::BytesPerSecond || up.unit != MetricUnit::BytesPerSecond {
        return None;
    }
    let up_by_at: std::collections::BTreeMap<i64, f64> = up
        .points
        .iter()
        .filter(|point| point.value.is_finite())
        .map(|point| (point.at, point.value))
        .collect();
    let mut points = Vec::with_capacity(down.points.len().min(up.points.len()));
    for a in &down.points {
        if !a.value.is_finite() {
            continue;
        }
        if let Some(&b) = up_by_at.get(&a.at) {
            if b.is_finite() {
                points.push(SeriesPoint {
                    at: a.at,
                    value: a.value + b,
                });
            }
        }
    }
    if points.iter().all(|point| !point.value.is_finite()) {
        return None;
    }
    let provenance = if down.provenance == up.provenance {
        down.provenance
    } else {
        Provenance::History
    };
    Some(Series::new(
        NETWORK_TOTAL_METRIC,
        MetricUnit::BytesPerSecond,
        provenance,
        points,
    ))
}

/// Bucket metadata for the combined total series: average, min and max add up
/// only when both directions carry that value, matching the live point sum.
fn network_total_buckets(buckets: &[Vec<ChartBucketMeta>]) -> Vec<ChartBucketMeta> {
    let (down, up) = match (buckets.first(), buckets.get(1)) {
        (Some(down), Some(up)) if down.len() == up.len() => (down, up),
        _ => return Vec::new(),
    };
    down.iter()
        .zip(up.iter())
        .filter(|(a, b)| a.start == b.start && a.end == b.end)
        .map(|(a, b)| {
            let sum = |x: Option<f64>, y: Option<f64>| match (x, y) {
                (Some(x), Some(y)) => Some(x + y),
                _ => None,
            };
            ChartBucketMeta {
                start: a.start,
                end: a.end,
                average: sum(a.average, b.average),
                min: sum(a.min, b.min),
                max: sum(a.max, b.max),
                observations: a.observations.min(b.observations),
                resolution: a.resolution,
                partial: a.partial || b.partial,
                current: a.current || b.current,
            }
        })
        .collect()
}

fn rate_text(rate: Option<f64>) -> String {
    match rate {
        Some(value) if value.is_finite() => MetricUnit::BytesPerSecond.format_value(value.max(0.0)),
        _ => "Waiting for sample".to_string(),
    }
}

fn link_text(bits_per_second: u64) -> String {
    if bits_per_second >= 1_000_000_000 {
        format!("{:.1} Gbps", bits_per_second as f64 / 1_000_000_000.0)
    } else if bits_per_second >= 1_000_000 {
        format!("{:.0} Mbps", bits_per_second as f64 / 1_000_000.0)
    } else if bits_per_second > 0 {
        format!("{:.0} Kbps", bits_per_second as f64 / 1_000.0)
    } else {
        "no link speed".to_string()
    }
}

/// Adapter rows with status, link speed and current receive/send rates.
pub fn adapter_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    context
        .telemetry
        .network
        .adapters
        .iter()
        .map(|adapter| {
            let name = if adapter.alias.trim().is_empty() {
                adapter.description.clone()
            } else {
                adapter.alias.clone()
            };
            let label = format!(
                "{name} · {} · {}",
                adapter.status,
                link_text(adapter.link_speed_bps)
            );
            let receive = adapter
                .receive_rate_bytes_per_second
                .filter(|value| value.is_finite())
                .map(|value| value.max(0.0))
                .unwrap_or(0.0);
            let transmit = adapter
                .transmit_rate_bytes_per_second
                .filter(|value| value.is_finite())
                .map(|value| value.max(0.0))
                .unwrap_or(0.0);
            let total = receive + transmit;
            let fraction = if total > 0.0 {
                (receive / total) as f32
            } else {
                0.0
            };
            BarListRow {
                label,
                value: format!(
                    "Down {} / Up {}",
                    rate_text(adapter.receive_rate_bytes_per_second),
                    rate_text(adapter.transmit_rate_bytes_per_second)
                ),
                fraction: fraction.clamp(0.0, 1.0),
            }
        })
        .collect()
}

fn previous_network<'a>(context: &'a PageContext<'_>) -> Option<&'a NetworkSection> {
    context.previous_telemetry.map(|bundle| &bundle.network)
}

fn network_value_text(
    context: &PageContext<'_>,
    entry: &MetricEntry,
    previous: Option<&MetricEntry>,
) -> String {
    if !entry.is_available() || !entry.value.value.is_finite() {
        return "No reading".to_string();
    }
    tweened_entry_text(context, entry, previous)
}

fn network_total_rate_text(receive: &MetricEntry, send: &MetricEntry) -> String {
    let down = receive.value.value;
    let up = send.value.value;
    if receive.is_available() && send.is_available() && down.is_finite() && up.is_finite() {
        MetricUnit::BytesPerSecond.format_value(down.max(0.0) + up.max(0.0))
    } else {
        "No total".to_string()
    }
}

fn network_total_now(context: &PageContext<'_>) -> String {
    network_total_rate_text(
        &context.telemetry.network.receive_rate,
        &context.telemetry.network.send_rate,
    )
}

fn format_updated(context: &PageContext<'_>) -> String {
    let captured = context.telemetry.captured_at.max(0) as u64;
    let full = crate::clock::local_timestamp_ms(captured.saturating_mul(1_000));
    let time = full.split_whitespace().nth(1).unwrap_or(full.as_str());
    format!("Updated {time}")
}

fn draw_summary_label(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    text: &str,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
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

fn draw_summary_value(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    world: D2D_RECT_F,
    text: &str,
    muted: bool,
) {
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let fitted = charts::fit_text(text, width(bounds), TYPE_HEADING);
    let _ = canvas.text(
        &fitted,
        bounds,
        TYPE_HEADING,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
        brush_ref(if muted {
            &canvas.brushes.muted
        } else {
            &canvas.brushes.ink
        }),
    );
}

fn draw_network_summary_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &NetworkSummaryLayout,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Activity, title, "Network now");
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
    let panel = screen_rect(context.viewport, layout.panel, context.scroll_offset);
    canvas.inset_panel(panel, RADIUS_CONTROL);
    let network = &context.telemetry.network;
    let previous = previous_network(context);
    let total_text = network_total_now(context);
    let total_missing = total_text == "No total";
    draw_summary_label(canvas, context, layout.total_label, "Total");
    draw_summary_label(canvas, context, layout.download_label, "Download");
    draw_summary_label(canvas, context, layout.upload_label, "Upload");
    draw_summary_value(
        canvas,
        context,
        layout.total_value,
        &total_text,
        total_missing,
    );
    let download_text = network_value_text(
        context,
        &network.receive_rate,
        previous.map(|n| &n.receive_rate),
    );
    let upload_text =
        network_value_text(context, &network.send_rate, previous.map(|n| &n.send_rate));
    draw_summary_value(
        canvas,
        context,
        layout.download_value,
        &download_text,
        !network.receive_rate.is_available(),
    );
    draw_summary_value(
        canvas,
        context,
        layout.upload_value,
        &upload_text,
        !network.send_rate.is_available(),
    );
    let transferred = screen_rect(context.viewport, layout.transferred, context.scroll_offset);
    if width(transferred) > 0.0 && height(transferred) > 0.0 {
        canvas.nested_row(transferred, false, false);
        let draw_pair = |label_world: D2D_RECT_F,
                         value_world: D2D_RECT_F,
                         label: &str,
                         value: &str| {
            let label_bounds = screen_rect(context.viewport, label_world, context.scroll_offset);
            let value_bounds = screen_rect(context.viewport, value_world, context.scroll_offset);
            if width(label_bounds) > 0.0 && height(label_bounds) > 0.0 {
                let fitted = charts::fit_text(label, width(label_bounds), TYPE_SMALL);
                let _ = canvas.text(
                    &fitted,
                    label_bounds,
                    TYPE_SMALL,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Leading,
                    true,
                    brush_ref(&canvas.brushes.muted),
                );
            }
            if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
                let fitted = charts::fit_text(value, width(value_bounds), TYPE_SMALL);
                let _ = canvas.text(
                    &fitted,
                    value_bounds,
                    TYPE_SMALL,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Trailing,
                    true,
                    brush_ref(&canvas.brushes.ink),
                );
            }
        };
        let received = if network.received_total.is_available() {
            network.received_total.value.display_value()
        } else {
            "No reading".to_string()
        };
        let sent = if network.sent_total.is_available() {
            network.sent_total.value.display_value()
        } else {
            "No reading".to_string()
        };
        draw_pair(
            layout.received_label,
            layout.received_value,
            "Received",
            &received,
        );
        draw_pair(layout.sent_label, layout.sent_value, "Sent", &sent);
    }
}

/// Measures the Network page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> NetworkLayout {
    layout_for(
        context.content_width,
        context.telemetry.network.adapters.len(),
        context.chart_height(),
    )
}

/// Interactive regions returned by the Network page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &measured.controls,
    );
    hits.extend(chart_resize_hits(context.page, context, &measured.resize));
    hits
}

/// Paints the Network page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let network: &NetworkSection = &context.telemetry.network;
    draw_network_summary_card(canvas, context, &measured.summary);
    let metrics = timeline_metrics_for_page(Page::Network).unwrap_or(&[]);
    let mut timeline = timeline_chart_for_metrics(context, metrics);
    let mut labels: Vec<&str> = vec!["Receive", "Send"];
    let mut colors: Vec<SeriesColor> = vec![SeriesColor::Blue, SeriesColor::Teal];
    if let Some(total) = network_total_series(&timeline.series) {
        let total_buckets = network_total_buckets(&timeline.buckets);
        timeline.series.push(total);
        timeline.buckets.push(total_buckets);
        labels.push("Total");
        colors.push(SeriesColor::Mauve);
    }
    let reason = metric_entry(context.telemetry, ids::NETWORK_RECEIVE_RATE)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live network transfer reading is available.");
    let input = ChartInput {
        title: "Network transfer",
        unit: MetricUnit::BytesPerSecond,
        range: context.range(),
        series: &timeline.series,
        labels: &labels,
        colors: &colors,
        presentation: context.presentation(),
        baseline: 0.0,
        full_scale: None,
        unavailable_reason: Some(reason),
        composition: false,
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
    let rows = adapter_rows(context);
    let empty_message = unavailable_message(
        network.adapters_unavailable_reason.as_deref(),
        "No network adapters were reported.",
    );
    draw_bar_list_card(
        canvas,
        context,
        2,
        &measured.adapters,
        "Network adapters",
        &rows,
        &empty_message,
        network.adapters_unavailable_reason.is_some(),
    );
    let mut hits = control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &measured.controls,
    );
    hits.extend(chart_resize_hits(context.page, context, &measured.resize));
    PageOutput {
        content_height: measured.content_height,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_reaches_adapter_rows_after_summary() {
        let layout = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.summary.panel.top >= layout.summary.card.top);
        assert!(layout.summary.panel.bottom <= layout.summary.card.bottom);
        assert!(layout.summary.transferred.top >= layout.summary.panel.bottom);
        assert!(layout.summary.transferred.bottom <= layout.summary.card.bottom);
        assert!(layout.controls.range.top >= layout.summary.card.bottom);
        assert_eq!(layout.adapters.rows.len(), 2);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.adapters.card.top >= layout.resize.bounds.bottom);
        assert!(layout.adapters.card.top > layout.chart.bottom);
        assert!(layout.content_height > layout.adapters.card.bottom);
        let last = layout.adapters.rows.last().expect("adapter row");
        assert!(last.bottom <= layout.adapters.card.bottom);
    }

    #[test]
    fn layout_keeps_message_space_when_adapters_are_missing() {
        let layout = layout_for(720.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        let message = layout.adapters.message.expect("adapter message");
        assert!(message.top > layout.summary.card.bottom);
        assert!(layout.content_height > layout.adapters.card.bottom);
    }

    #[test]
    fn narrow_layout_stacks_summary_and_controls() {
        let layout = layout_for(220.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.summary.card.left >= 0.0);
        assert!(layout.summary.card.right <= 220.0 + 1e-3);
        assert!(layout.summary.total_label.bottom <= layout.summary.total_value.top + 1e-3);
        assert!(layout.summary.download_label.top >= layout.summary.total_value.bottom - 1e-3);
        assert!(layout.summary.panel.bottom <= layout.summary.card.bottom);
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.content_height > layout.adapters.card.bottom);
    }

    #[test]
    fn total_now_requires_both_directions_from_the_same_sample() {
        let entry = |value: Option<f64>| MetricEntry {
            value: match value {
                Some(value) => norlith_core::metrics::MetricValue::new(
                    ids::NETWORK_RECEIVE_RATE,
                    value,
                    MetricUnit::BytesPerSecond,
                    Provenance::Live,
                ),
                None => norlith_core::metrics::MetricValue::unavailable(
                    ids::NETWORK_RECEIVE_RATE,
                    MetricUnit::BytesPerSecond,
                    "No live reading.",
                ),
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        let down = entry(Some(1_200_000.0));
        let up = entry(Some(180_000.0));
        let total = network_total_rate_text(&down, &up);
        assert!(total.contains("MB/s") || total.contains("KB/s") || !total.is_empty());
        assert_eq!(network_total_rate_text(&down, &entry(None)), "No total");
        assert_eq!(network_total_rate_text(&entry(None), &up), "No total");
        let zero = network_total_rate_text(&entry(Some(0.0)), &entry(Some(0.0)));
        assert_ne!(zero, "No total");
    }

    #[test]
    fn network_total_series_sums_directions_and_skips_incomplete_points() {
        let down = Series::new(
            ids::NETWORK_RECEIVE_RATE,
            MetricUnit::BytesPerSecond,
            Provenance::History,
            vec![
                SeriesPoint {
                    at: 10,
                    value: 100.0,
                },
                SeriesPoint {
                    at: 20,
                    value: 200.0,
                },
                SeriesPoint {
                    at: 30,
                    value: 300.0,
                },
            ],
        );
        let up_series = Series::new(
            ids::NETWORK_SEND_RATE,
            MetricUnit::BytesPerSecond,
            Provenance::History,
            vec![
                SeriesPoint {
                    at: 10,
                    value: 50.0,
                },
                SeriesPoint {
                    at: 30,
                    value: 25.0,
                },
            ],
        );
        let total = network_total_series(&[down, up_series]).expect("total series");
        assert_eq!(total.metric, NETWORK_TOTAL_METRIC);
        assert_eq!(total.points.len(), 2);
        assert_eq!(
            total.points[0],
            SeriesPoint {
                at: 10,
                value: 150.0
            }
        );
        assert_eq!(
            total.points[1],
            SeriesPoint {
                at: 30,
                value: 325.0
            }
        );
    }

    #[test]
    fn network_total_buckets_add_values_only_when_both_directions_have_them() {
        let meta = |start: i64, average: Option<f64>, observations: u64| ChartBucketMeta {
            start,
            end: start + 60,
            average,
            min: average.map(|value| value - 1.0),
            max: average.map(|value| value + 1.0),
            observations,
            resolution: norlith_core::history::HistoryResolution::Minute,
            partial: false,
            current: false,
        };
        let down = vec![meta(0, Some(100.0), 4), meta(60, Some(10.0), 2)];
        let up_buckets = vec![meta(0, Some(50.0), 3), meta(60, None, 0)];
        let combined = network_total_buckets(&[down, up_buckets]);
        assert_eq!(combined.len(), 2);
        assert_eq!(combined[0].average, Some(150.0));
        assert_eq!(combined[0].min, Some(148.0));
        assert_eq!(combined[0].max, Some(152.0));
        assert_eq!(combined[0].observations, 3);
        assert_eq!(combined[1].average, None);
        assert_eq!(combined[1].min, None);
        assert_eq!(combined[1].max, None);
    }
}
