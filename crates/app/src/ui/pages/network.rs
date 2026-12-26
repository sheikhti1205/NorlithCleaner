//! Network page: live aggregate transfer rates, session totals and every
//! reported adapter with its link speed and current rates.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry, NetworkSection};
use crate::state::Page;
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    composition_layout, control_hits, draw_bar_list_card, draw_chart_card,
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page, unavailable_message,
    BarListRow, ChartControlsLayout, ChartResizeLayout, CompositionLayout, GridLayout, HitRegion,
    PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Measured content-space geometry of the Network page.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub adapters: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the Network page for a content width, adapter count and chart height.
pub fn layout_for(width: f32, adapter_count: usize, chart_height: f32) -> NetworkLayout {
    let width = width.max(0.0);
    let chart_height = clamped_chart_height(chart_height);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    let summary = grid_layout(
        width,
        y,
        SUMMARY_CARDS,
        SUMMARY_CARD_HEIGHT,
        SUMMARY_CARD_MIN_WIDTH,
        SPACE_3,
        4,
    );
    y += summary.height + SECTION_GAP;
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
    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("Receive rate", &network.receive_rate),
        ("Send rate", &network.send_rate),
        ("Received since start", &network.received_total),
        ("Sent since start", &network.sent_total),
    ];
    for (index, ((title, entry), bounds)) in cards
        .into_iter()
        .zip(measured.summary.cards.iter())
        .enumerate()
    {
        draw_metric_card_entrance(
            canvas,
            context,
            index,
            screen_rect(context.viewport, *bounds, context.scroll_offset),
            title,
            entry,
            None,
        );
    }
    let metrics = timeline_metrics_for_page(Page::Network).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Receive", "Send"];
    let colors = [SeriesColor::Blue, SeriesColor::Teal];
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
        SUMMARY_CARDS,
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
        SUMMARY_CARDS,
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
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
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
        assert!(message.top > layout.summary.cards[0].bottom);
        assert!(layout.content_height > layout.adapters.card.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards() {
        let layout = layout_for(220.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.0 + 1e-3);
        }
        assert!(layout.content_height > layout.adapters.card.bottom);
    }
}
