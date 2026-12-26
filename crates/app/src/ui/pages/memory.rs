//! Memory page: summary cards, load history chart, composition bars and top
//! processes by working set.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    composition_layout, control_hits, draw_chart_card, draw_composition_card,
    draw_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout, metric_entry,
    page_header_layout, process_table_hits, process_table_layout_with_actions, screen_rect,
    timeline_chart_for_metrics, timeline_metrics_for_page, tweened_entry_text,
    tweened_ratio_fraction, visible_process_count, BarRowData, ChartControlsLayout,
    ChartResizeLayout, CompositionLayout, GridLayout, HitRegion, PageContext, PageOutput,
    ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Measured content-space geometry of the Memory page.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub composition: CompositionLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the Memory page for a content width, composition rows, process count and chart height.
pub fn layout_for(
    width: f32,
    composition_rows: usize,
    process_count: usize,
    chart_height: f32,
) -> MemoryLayout {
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
    let composition = composition_layout(width, y, composition_rows);
    y = composition.card.bottom + SECTION_GAP;
    let processes = process_table_layout_with_actions(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    MemoryLayout {
        header,
        summary,
        controls,
        chart,
        resize,
        composition,
        processes,
        content_height,
    }
}

/// Composition rows derived from the live memory entries.
pub fn composition_rows(context: &PageContext<'_>) -> Vec<BarRowData> {
    let memory = &context.telemetry.memory;
    let previous_memory = context.previous_telemetry.map(|bundle| &bundle.memory);
    let prev = |pick: fn(&crate::sampler::telemetry::MemorySection) -> &MetricEntry| {
        previous_memory.map(pick)
    };
    let total = &memory.total;
    let previous_total = prev(|m| &m.total);
    vec![
        BarRowData {
            label: "In use",
            value: tweened_entry_text(context, &memory.used, prev(|m| &m.used)),
            fraction: tweened_ratio_fraction(
                context,
                &memory.used,
                total,
                prev(|m| &m.used),
                previous_total,
            ),
        },
        BarRowData {
            label: "Available",
            value: tweened_entry_text(context, &memory.available, prev(|m| &m.available)),
            fraction: tweened_ratio_fraction(
                context,
                &memory.available,
                total,
                prev(|m| &m.available),
                previous_total,
            ),
        },
        BarRowData {
            label: "Cached",
            value: tweened_entry_text(context, &memory.cached, prev(|m| &m.cached)),
            fraction: tweened_ratio_fraction(
                context,
                &memory.cached,
                total,
                prev(|m| &m.cached),
                previous_total,
            ),
        },
        BarRowData {
            label: "Kernel paged",
            value: tweened_entry_text(context, &memory.kernel_paged, prev(|m| &m.kernel_paged)),
            fraction: tweened_ratio_fraction(
                context,
                &memory.kernel_paged,
                total,
                prev(|m| &m.kernel_paged),
                previous_total,
            ),
        },
        BarRowData {
            label: "Kernel nonpaged",
            value: tweened_entry_text(
                context,
                &memory.kernel_nonpaged,
                prev(|m| &m.kernel_nonpaged),
            ),
            fraction: tweened_ratio_fraction(
                context,
                &memory.kernel_nonpaged,
                total,
                prev(|m| &m.kernel_nonpaged),
                previous_total,
            ),
        },
        BarRowData {
            label: "Committed",
            value: tweened_entry_text(context, &memory.committed, prev(|m| &m.committed)),
            fraction: tweened_ratio_fraction(
                context,
                &memory.committed,
                &memory.commit_limit,
                prev(|m| &m.committed),
                prev(|m| &m.commit_limit),
            ),
        },
    ]
}

/// Measures the Memory page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> MemoryLayout {
    layout_for(
        context.content_width,
        composition_rows(context).len(),
        visible_process_count(context, &context.telemetry.memory.top_processes),
        context.chart_height(),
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

/// Paints the Memory page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("Memory in use", &context.telemetry.memory.used),
        ("Available", &context.telemetry.memory.available),
        ("Committed", &context.telemetry.memory.committed),
        ("Cached", &context.telemetry.memory.cached),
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
        SUMMARY_CARDS,
        &measured.controls,
        measured.chart,
        &input,
    );

    let rows = composition_rows(context);
    draw_composition_card(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.composition,
        &rows,
        None,
    );

    draw_process_table(
        canvas,
        context,
        SUMMARY_CARDS + 2,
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
    fn layout_reaches_process_rows_after_composition_card() {
        let layout = layout_for(720.0, 6, 4, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.composition.rows.len(), 6);
        assert_eq!(layout.processes.rows.len(), 4);
        assert!(layout.composition.card.top >= layout.resize.bounds.bottom);
        assert!(layout.composition.card.top > layout.chart.bottom);
        assert!(layout.processes.card.top > layout.composition.card.bottom);
        assert!(layout.content_height > layout.processes.card.bottom);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards_and_stacks_controls() {
        let layout = layout_for(220.0, 6, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.0 + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }
}
