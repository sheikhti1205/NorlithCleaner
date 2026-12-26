//! Battery page: power and charge summary, charge chart, and honest detail
//! rows for estimate, capacity, health and unsupported fields.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    composition_layout, control_hits, draw_bar_list_card, draw_chart_card,
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page, tweened_entry_text,
    tweened_percent_fraction, BarListRow, ChartControlsLayout, ChartResizeLayout,
    CompositionLayout, GridLayout, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
    SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Measured content-space geometry of the Battery page.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub details: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the Battery page for a content width, detail row count and chart height.
pub fn layout_for(width: f32, detail_count: usize, chart_height: f32) -> BatteryLayout {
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
    let details = composition_layout(width, y, detail_count);
    let content_height = details.card.bottom + BOTTOM_PADDING;
    BatteryLayout {
        header,
        summary,
        controls,
        chart,
        resize,
        details,
        content_height,
    }
}

/// Battery detail rows, naming unavailable and estimated fields honestly.
pub fn detail_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let battery = &context.telemetry.battery;
    let previous_battery = context.previous_telemetry.map(|bundle| &bundle.battery);
    let prev = |pick: fn(&crate::sampler::telemetry::BatterySection) -> &MetricEntry| {
        previous_battery.map(pick)
    };
    vec![
        BarListRow {
            label: "Charge".to_string(),
            value: tweened_entry_text(context, &battery.percent, prev(|b| &b.percent)),
            fraction: tweened_percent_fraction(context, &battery.percent, prev(|b| &b.percent)),
        },
        BarListRow {
            label: "Health".to_string(),
            value: tweened_entry_text(context, &battery.health, prev(|b| &b.health)),
            fraction: tweened_percent_fraction(context, &battery.health, prev(|b| &b.health)),
        },
        BarListRow {
            label: "Power rate".to_string(),
            value: tweened_entry_text(context, &battery.rate, prev(|b| &b.rate)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Remaining (estimated)".to_string(),
            value: tweened_entry_text(context, &battery.remaining, prev(|b| &b.remaining)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Remaining (Windows)".to_string(),
            value: tweened_entry_text(
                context,
                &battery.remaining_reported,
                prev(|b| &b.remaining_reported),
            ),
            fraction: 0.0,
        },
        BarListRow {
            label: "Full charge capacity".to_string(),
            value: tweened_entry_text(context, &battery.full_capacity, prev(|b| &b.full_capacity)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Design capacity".to_string(),
            value: tweened_entry_text(
                context,
                &battery.design_capacity,
                prev(|b| &b.design_capacity),
            ),
            fraction: 0.0,
        },
        BarListRow {
            label: "Cycle count".to_string(),
            value: tweened_entry_text(context, &battery.cycle_count, prev(|b| &b.cycle_count)),
            fraction: 0.0,
        },
    ]
}

/// Measures the Battery page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> BatteryLayout {
    layout_for(
        context.content_width,
        detail_rows(context).len(),
        context.chart_height(),
    )
}

/// Interactive regions returned by the Battery page.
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

/// Paints the Battery page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let battery = &context.telemetry.battery;

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("AC power", &battery.ac),
        ("Charging", &battery.charging),
        ("Charge", &battery.percent),
        ("Remaining", &battery.remaining),
    ];
    let mut card_index = 0usize;
    for ((title, entry), bounds) in cards.into_iter().zip(measured.summary.cards.iter()) {
        draw_metric_card_entrance(
            canvas,
            context,
            card_index,
            screen_rect(context.viewport, *bounds, context.scroll_offset),
            title,
            entry,
            None,
        );
        card_index += 1;
    }

    let metrics = timeline_metrics_for_page(Page::Battery).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Charge"];
    let colors = [SeriesColor::Mint];
    let reason = metric_entry(context.telemetry, ids::BATTERY_PERCENT)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live battery charge reading is available.");
    let input = ChartInput {
        title: "Battery charge",
        unit: MetricUnit::Percent,
        range: context.range(),
        series: &timeline.series,
        labels: &labels,
        colors: &colors,
        presentation: context.presentation(),
        baseline: 0.0,
        full_scale: Some(100.0),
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

    let rows = detail_rows(context);
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.details,
        "Battery details",
        &rows,
        "No battery detail readings.",
        false,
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
    fn layout_reaches_detail_rows_after_chart() {
        let layout = layout_for(720.0, 8, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.details.rows.len(), 8);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.details.card.top >= layout.resize.bounds.bottom);
        assert!(layout.details.card.top > layout.chart.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
        let last = layout.details.rows.last().expect("detail row");
        assert!(last.bottom <= layout.details.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_keeps_message_space_when_details_are_missing() {
        let layout = layout_for(720.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        let message = layout.details.message.expect("detail message");
        assert!(message.top >= layout.chart.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards_and_stacks_controls() {
        let layout = layout_for(220.0, 8, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.0 + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
    }
}
