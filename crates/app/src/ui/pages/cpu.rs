//! CPU page: summary cards, total-activity chart, per-core cards and top
//! processes by CPU.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, control_hits, core_section_layout, draw_chart_card, draw_core_section,
    draw_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout, metric_entry,
    page_header_layout, process_table_layout, screen_rect, series_for_metric, ChartControlsLayout,
    CoreSectionLayout, GridLayout, HitRegion, PageContext, PageOutput, ProcessEmphasis,
    ProcessTableLayout, BOTTOM_PADDING, CHART_CARD_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Measured content-space geometry of the CPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub cores: CoreSectionLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the CPU page for a content width, core count and process count.
pub fn layout_for(width: f32, core_count: usize, process_count: usize) -> CpuLayout {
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
    let cores = core_section_layout(width, y, core_count);
    y += cores.height + SECTION_GAP;
    let processes = process_table_layout(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    CpuLayout {
        header,
        summary,
        controls,
        chart,
        cores,
        processes,
        content_height,
    }
}

/// Measures the CPU page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> CpuLayout {
    layout_for(
        context.content_width,
        context.telemetry.cpu.cores.len(),
        context.telemetry.cpu.top_processes.len(),
    )
}

/// Interactive regions returned by the CPU page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &layout(context).controls,
    )
}

/// Paints the CPU page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("CPU", &context.telemetry.cpu.total),
        ("Kernel", &context.telemetry.cpu.kernel),
        ("User", &context.telemetry.cpu.user),
        ("Max core", &context.telemetry.cpu.max_core),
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

    let series = [
        series_for_metric(context, ids::CPU_TOTAL, MetricUnit::Percent, 17),
        series_for_metric(context, ids::CPU_KERNEL, MetricUnit::Percent, 18),
        series_for_metric(context, ids::CPU_USER, MetricUnit::Percent, 19),
    ];
    let labels = ["Total", "Kernel", "User"];
    let colors = [SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal];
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
        composition: false,
    };
    draw_chart_card(
        canvas,
        context,
        SUMMARY_CARDS,
        &measured.controls,
        measured.chart,
        &input,
    );

    draw_core_section(
        canvas,
        context,
        &measured.cores,
        &context.telemetry.cpu.cores,
        context.telemetry.cpu.cores_unavailable_reason.as_deref(),
    );

    draw_process_table(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.processes,
        "Top processes by CPU",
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
    fn layout_reaches_process_rows_after_per_core_cards() {
        let layout = layout_for(720.0, 8, 5);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.cores.cards.len(), 8);
        assert_eq!(layout.processes.rows.len(), 5);
        assert!(layout.cores.title.top > layout.chart.bottom);
        assert!(layout.processes.card.top > layout.cores.cards[0].top);
        assert!(layout.content_height > layout.processes.card.bottom);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_uses_an_honest_message_when_cores_are_missing() {
        let layout = layout_for(720.0, 0, 0);
        assert!(layout.cores.cards.is_empty());
        let message = layout.cores.message.expect("core message");
        assert!(message.top >= layout.chart.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards_and_core_grid() {
        let layout = layout_for(300.0, 6, 2);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 300.0 + 1e-3);
        }
        assert_eq!(layout.cores.cards.len(), 6);
        for card in &layout.cores.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 300.0 + 1e-3);
        }
    }
}
