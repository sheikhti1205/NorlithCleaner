//! Dedicated NPU page: real neural processing unit utilization and memory.
//!
//! Windows exposes neural engines in the GPU Engine counter set with
//! `engtype_neural` and their memory in the GPU Adapter Memory counters keyed
//! by the same LUID. Both are read separately from the GPU by the sampler and
//! stay on this page, their own sidebar route and their own history family.
//! A PC with no neural engine gets honest unavailable cards and chart state.

use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, composition_layout, control_hits, draw_bar_list_card, draw_chart_card,
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    screen_rect, series_for_metric, unavailable_message, BarListRow, ChartControlsLayout,
    CompositionLayout, GridLayout, HitRegion, PageContext, PageOutput, BOTTOM_PADDING,
    CHART_CARD_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 3;
const MEMORY_CARD_INDEX: usize = SUMMARY_CARDS + 1;

/// Honest fallback when Windows reports no NPU engine at all.
pub const NPU_UNAVAILABLE: &str = "No neural processing unit (NPU) engine is detected on this PC.";

/// Measured content-space geometry of the NPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct NpuLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub memory: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the NPU page for a content width and NPU memory row count.
pub fn layout_for(width: f32, memory_row_count: usize) -> NpuLayout {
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
        3,
    );
    y += summary.height + SECTION_GAP;
    let controls = chart_controls_layout(width, y);
    y += controls.height + SPACE_2;
    let chart = rect(0.0, y, width, y + CHART_CARD_HEIGHT);
    y = chart.bottom + SECTION_GAP;
    let memory = composition_layout(width, y, memory_row_count);
    let content_height = memory.card.bottom + BOTTOM_PADDING;
    NpuLayout {
        header,
        summary,
        controls,
        chart,
        memory,
        content_height,
    }
}

/// Memory rows derived from the real NPU memory entries.
pub fn memory_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let npu = &context.telemetry.npu;
    if !npu.present {
        return Vec::new();
    }
    let dedicated = &npu.dedicated_memory;
    let shared = &npu.shared_memory;
    if !dedicated.is_available() && !shared.is_available() {
        return Vec::new();
    }
    let dedicated_bytes = if dedicated.is_available() {
        dedicated.value.value.max(0.0)
    } else {
        0.0
    };
    let shared_bytes = if shared.is_available() {
        shared.value.value.max(0.0)
    } else {
        0.0
    };
    let total = dedicated_bytes + shared_bytes;
    let mut rows = Vec::with_capacity(2);
    if dedicated.is_available() {
        rows.push(BarListRow {
            label: "Dedicated NPU memory".to_string(),
            value: MemoryDisplay::format_bytes(dedicated_bytes as u64),
            fraction: if total > 0.0 {
                (dedicated_bytes / total) as f32
            } else {
                0.0
            },
        });
    }
    if shared.is_available() {
        rows.push(BarListRow {
            label: "Shared NPU memory".to_string(),
            value: MemoryDisplay::format_bytes(shared_bytes as u64),
            fraction: if total > 0.0 {
                (shared_bytes / total) as f32
            } else {
                0.0
            },
        });
    }
    rows
}

/// Measures the NPU page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> NpuLayout {
    layout_for(context.content_width, memory_rows(context).len())
}

/// Interactive regions returned by the NPU page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &layout(context).controls,
    )
}

/// Paints the NPU page and returns its content height and hits.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let npu = &context.telemetry.npu;

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("NPU utilization", &npu.utilization),
        ("Dedicated NPU memory", &npu.dedicated_memory),
        ("Shared NPU memory", &npu.shared_memory),
    ];
    for (index, ((title, entry), bounds)) in cards
        .into_iter()
        .zip(measured.summary.cards.iter())
        .enumerate()
    {
        let detail = if index == 0 && npu.present {
            Some("Neural processing unit")
        } else {
            None
        };
        draw_metric_card_entrance(
            canvas,
            context,
            index,
            screen_rect(context.viewport, *bounds, context.scroll_offset),
            title,
            entry,
            detail,
        );
    }

    let series = [series_for_metric(
        context,
        ids::NPU_UTILIZATION,
        MetricUnit::Percent,
        31,
    )];
    let labels = ["NPU utilization"];
    let colors = [SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::NPU_UTILIZATION)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live NPU utilization reading is available.");
    let input = ChartInput {
        title: "NPU utilization",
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

    let rows = memory_rows(context);
    let memory_message = unavailable_message(
        npu.unavailable_reason.as_deref(),
        if npu.present {
            "No NPU memory readings."
        } else {
            NPU_UNAVAILABLE
        },
    );
    draw_bar_list_card(
        canvas,
        context,
        MEMORY_CARD_INDEX,
        &measured.memory,
        "NPU memory",
        &rows,
        &memory_message,
        !npu.present || npu.unavailable_reason.is_some(),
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
    fn layout_keeps_chart_and_memory_inside_content_and_page_height() {
        let layout = layout_for(720.0, 2);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.memory.card.top > layout.chart.bottom);
        assert_eq!(layout.memory.rows.len(), 2);
        assert!(layout.content_height > layout.memory.card.bottom);
    }

    #[test]
    fn absent_npu_layout_keeps_honest_message_area() {
        let layout = layout_for(320.0, 0);
        assert!(layout.memory.message.is_some());
        assert!(layout.content_height > layout.chart.bottom);
        assert!(NPU_UNAVAILABLE.contains("No neural processing unit"));
        assert!(layout
            .summary
            .cards
            .iter()
            .all(|card| card.right <= 320.0 + 1e-3));
    }
}
