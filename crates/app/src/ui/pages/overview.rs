//! Overview page: summary cards, one chart and the top CPU processes.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, control_hits, draw_chart_card, draw_metric_card, draw_page_heading,
    draw_process_table, grid_layout, metric_entry, page_header_layout, process_table_layout,
    screen_rect, series_for_metric, ChartControlsLayout, GridLayout, HitRegion, PageContext,
    PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING, CHART_CARD_HEIGHT,
    SECTION_GAP, SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Measured content-space geometry of the Overview page.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the Overview page for a content width and process row count.
pub fn layout_for(width: f32, process_count: usize) -> OverviewLayout {
    let width = width.max(0.0);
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
    let chart = rect(0.0, y, width, y + CHART_CARD_HEIGHT);
    y = chart.bottom + SECTION_GAP;
    let processes = process_table_layout(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    OverviewLayout {
        header,
        summary,
        controls,
        chart,
        processes,
        content_height,
    }
}

/// Measures the Overview page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> OverviewLayout {
    layout_for(
        context.content_width,
        context.telemetry.cpu.top_processes.len(),
    )
}

/// Interactive regions returned by the Overview page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &layout(context).controls,
    )
}

/// Paints the Overview page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("CPU", &context.telemetry.cpu.total),
        ("Memory in use", &context.telemetry.memory.used),
        ("GPU", &context.telemetry.gpu.max_engine),
        ("Disk activity", &context.telemetry.storage.activity),
    ];
    for ((title, entry), bounds) in cards.into_iter().zip(measured.summary.cards.iter()) {
        draw_metric_card(
            canvas,
            screen_rect(context.viewport, *bounds, context.scroll_offset),
            title,
            entry,
            None,
        );
    }

    let series = [series_for_metric(
        context,
        ids::CPU_TOTAL,
        MetricUnit::Percent,
        11,
    )];
    let labels = ["CPU"];
    let colors = [SeriesColor::Blue];
    let reason = metric_entry(context.telemetry, ids::CPU_TOTAL)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live CPU reading is available.");
    let input = ChartInput {
        title: "CPU activity",
        unit: MetricUnit::Percent,
        range: context.range(),
        series: &series,
        labels: &labels,
        colors: &colors,
        presentation: context.presentation(),
        baseline: 0.0,
        full_scale: Some(100.0),
        unavailable_reason: Some(reason),
    };
    draw_chart_card(canvas, context, &measured.controls, measured.chart, &input);

    draw_process_table(
        canvas,
        context,
        &measured.processes,
        "Top processes",
        &context.telemetry.cpu.top_processes,
        ProcessEmphasis::Cpu,
        context
            .telemetry
            .cpu
            .processes_unavailable_reason
            .as_deref(),
    );

    PageOutput {
        content_height: measured.content_height,
        hits: control_hits(
            context.page,
            context.viewport,
            context.scroll_offset,
            &measured.controls,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_reaches_bottom_rows_and_keeps_chart_below_controls() {
        let layout = layout_for(720.0, 4);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert!(layout.content_height > layout.processes.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert_eq!(layout.processes.rows.len(), 4);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn narrow_layout_wraps_cards_and_stacks_controls() {
        let layout = layout_for(220.3125, 0);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.3125 + 1e-3);
            assert!(card.bottom <= layout.summary.cards[0].bottom + layout.summary.height + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }
}
