//! CPU page: summary cards, total-activity chart, per-core cards and top
//! processes by CPU.

use norlith_core::metrics::{MetricId, MetricUnit, Series};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::ui::charts::{ChartInput, ChartPresentation, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, control_hits, core_section_layout, draw_chart_card, draw_core_section,
    draw_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout, metric_entry,
    page_header_layout, process_table_hits, process_table_layout_with_actions, screen_rect,
    series_for_metric, visible_process_count, ChartControlsLayout, CoreSectionLayout, GridLayout,
    HitRegion, PageContext, PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING,
    CHART_CARD_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

const CPU_ALL_METRICS: [MetricId; 3] = [ids::CPU_TOTAL, ids::CPU_KERNEL, ids::CPU_USER];
const CPU_ALL_LABELS: [&str; 3] = ["Total", "Kernel", "User"];
const CPU_ALL_COLORS: [SeriesColor; 3] = [SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal];
/// Busy CPU time is disjointly Kernel + User; Petals never includes Total
/// alongside them or the composition would double-count.
const CPU_PETAL_METRICS: [MetricId; 2] = [ids::CPU_KERNEL, ids::CPU_USER];
const CPU_PETAL_LABELS: [&str; 2] = ["Kernel", "User"];
const CPU_PETAL_COLORS: [SeriesColor; 2] = [SeriesColor::Mauve, SeriesColor::Teal];

/// Metric ids, labels and colours for the CPU chart, in series order. Petals
/// receives only the disjoint Kernel and User parts of busy CPU time.
pub fn chart_series_plan(
    presentation: ChartPresentation,
) -> (
    &'static [MetricId],
    &'static [&'static str],
    &'static [SeriesColor],
) {
    if presentation == ChartPresentation::Donut {
        (&CPU_PETAL_METRICS, &CPU_PETAL_LABELS, &CPU_PETAL_COLORS)
    } else {
        (&CPU_ALL_METRICS, &CPU_ALL_LABELS, &CPU_ALL_COLORS)
    }
}

fn chart_seed(metric: MetricId) -> u64 {
    if metric == ids::CPU_TOTAL {
        17
    } else if metric == ids::CPU_KERNEL {
        18
    } else {
        19
    }
}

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
    let processes = process_table_layout_with_actions(width, y, process_count);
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
        visible_process_count(context, &context.telemetry.cpu.top_processes),
    )
}

/// Interactive regions returned by the CPU page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &measured.controls,
    );
    process_table_hits(
        &mut hits,
        context,
        &measured.processes,
        &context.telemetry.cpu.top_processes,
        ProcessEmphasis::Cpu,
    );
    hits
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

    let presentation = context.presentation();
    let (metrics, labels, colors) = chart_series_plan(presentation);
    let series: Vec<Series> = metrics
        .iter()
        .map(|&metric| series_for_metric(context, metric, MetricUnit::Percent, chart_seed(metric)))
        .collect();
    let reason = metric_entry(context.telemetry, ids::CPU_TOTAL)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live CPU reading is available.");
    let input = ChartInput {
        title: "CPU activity",
        unit: MetricUnit::Percent,
        range: context.range(),
        series: &series,
        labels,
        colors,
        presentation,
        baseline: 0.0,
        full_scale: Some(100.0),
        unavailable_reason: Some(reason),
        // CPU Petals shows only the disjoint Kernel and User series planned
        // above, never Total together with them.
        composition: true,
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
        hits: hit_regions(context),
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

    #[test]
    fn petals_use_disjoint_kernel_and_user_parts_without_total() {
        let (metrics, labels, colors) = chart_series_plan(ChartPresentation::Donut);
        assert_eq!(metrics, &[ids::CPU_KERNEL, ids::CPU_USER][..]);
        assert_eq!(labels, &["Kernel", "User"][..]);
        assert_eq!(colors, &[SeriesColor::Mauve, SeriesColor::Teal][..]);
        assert!(!metrics.contains(&ids::CPU_TOTAL));
        assert!(!labels.contains(&"Total"));

        // Total is the sum of the disjoint parts; Petals divides only those
        // parts, so the fractions sum to one and never include Total again.
        let kernel = 15.0;
        let user = 40.0;
        let total = kernel + user;
        let fractions = crate::ui::charts::slice_fractions(&[kernel, user]);
        assert!((fractions[0] - kernel / total).abs() < 1e-9);
        assert!((fractions[1] - user / total).abs() < 1e-9);
        assert!((fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!((fractions[0] + fractions[1] - (total / total)).abs() < 1e-9);

        let (full_metrics, full_labels, _) = chart_series_plan(ChartPresentation::Combo);
        assert_eq!(
            full_metrics,
            &[ids::CPU_TOTAL, ids::CPU_KERNEL, ids::CPU_USER][..]
        );
        assert_eq!(full_labels, &["Total", "Kernel", "User"][..]);
    }

    #[test]
    fn eight_core_cards_stay_inside_content_at_760_window_width() {
        let content_width = 520.0;
        let layout = layout_for(content_width, 8, 4);
        assert_eq!(layout.cores.cards.len(), 8);
        assert_eq!(
            layout
                .cores
                .cards
                .iter()
                .map(|card| card.left)
                .fold(0.0_f32, f32::min),
            0.0
        );
        for card in &layout.cores.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= content_width + 1e-3);
            assert!(card.bottom <= layout.cores.title.top + layout.cores.height + 1e-3);
            assert!(card.bottom <= layout.processes.card.top + 1e-3);
        }
        assert!(layout
            .cores
            .cards
            .iter()
            .all(|card| card.bottom <= layout.content_height));
    }
}
