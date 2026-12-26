//! GPU & devices page: adapter and VRAM summary, engine-activity chart,
//! per-engine utilization, the device-monitoring stub and top processes by GPU.

use norlith_core::memory::MemoryDisplay;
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
    draw_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout, metric_entry,
    page_header_layout, process_table_hits, process_table_layout_with_actions, screen_rect,
    timeline_chart_for_metrics, timeline_metrics_for_page, tweened_entry_text,
    tweened_percent_fraction, unavailable_message, visible_process_count, BarListRow,
    ChartControlsLayout, ChartResizeLayout, CompositionLayout, GridLayout, HitRegion, PageContext,
    PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING, SECTION_GAP,
    SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

/// Honest fallback when Windows reports no hardware adapter.
pub const ADAPTERS_UNAVAILABLE: &str = "No graphics adapters are available.";

/// Measured content-space geometry of the GPU & devices page.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub engines: CompositionLayout,
    pub devices: CompositionLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the GPU & devices page for a content width, engine count,
/// adapter count, process count and chart height.
pub fn layout_for(
    width: f32,
    engine_count: usize,
    adapter_count: usize,
    process_count: usize,
    chart_height: f32,
) -> GpuLayout {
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
    let engines = composition_layout(width, y, engine_count);
    y = engines.card.bottom + SECTION_GAP;
    let devices = composition_layout(width, y, adapter_count);
    y = devices.card.bottom + SECTION_GAP;
    let processes = process_table_layout_with_actions(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    GpuLayout {
        header,
        summary,
        controls,
        chart,
        resize,
        engines,
        devices,
        processes,
        content_height,
    }
}

fn previous_engine_utilization<'a>(
    engines: &'a [crate::sampler::telemetry::EngineReading],
    key: &str,
) -> Option<&'a MetricEntry> {
    engines
        .iter()
        .find(|engine| engine.key == key)
        .map(|engine| &engine.utilization)
}

/// Engine utilization rows derived from the live GPU entries.
pub fn engine_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let gpu = &context.telemetry.gpu;
    let previous_engines = context
        .previous_telemetry
        .map(|bundle| bundle.gpu.engines.as_slice())
        .unwrap_or(&[]);
    gpu.engines
        .iter()
        .filter_map(|engine| {
            let label = engine.label.trim();
            if label.is_empty() {
                return None;
            }
            let previous = previous_engine_utilization(previous_engines, &engine.key);
            Some(BarListRow {
                label: label.to_string(),
                value: tweened_entry_text(context, &engine.utilization, previous),
                fraction: tweened_percent_fraction(context, &engine.utilization, previous),
            })
        })
        .collect()
}

/// One row per real hardware adapter, showing its dedicated and shared memory.
fn adapter_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    context
        .telemetry
        .gpu
        .adapters
        .iter()
        .map(|adapter| {
            let dedicated = adapter.dedicated_video_memory_bytes;
            let shared = adapter.shared_system_memory_bytes;
            let total = dedicated.saturating_add(shared);
            let fraction = if total > 0 {
                dedicated as f32 / total as f32
            } else {
                0.0
            };
            BarListRow {
                label: adapter.name.clone(),
                value: format!(
                    "{} dedicated / {} shared",
                    MemoryDisplay::format_bytes(dedicated),
                    MemoryDisplay::format_bytes(shared)
                ),
                fraction: fraction.clamp(0.0, 1.0),
            }
        })
        .collect()
}

/// Measures the GPU & devices page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> GpuLayout {
    layout_for(
        context.content_width,
        context.telemetry.gpu.engines.len(),
        context.telemetry.gpu.adapters.len(),
        visible_process_count(context, &context.telemetry.gpu.top_processes),
        context.chart_height(),
    )
}

/// Interactive regions returned by the GPU & devices page.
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
        &context.telemetry.gpu.top_processes,
        ProcessEmphasis::Gpu,
    );
    hits
}

/// Paints the GPU & devices page and returns its content height and hits.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let gpu = &context.telemetry.gpu;

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("Max engine", &gpu.max_engine),
        ("VRAM used", &gpu.vram_used),
        ("VRAM budget", &gpu.vram_budget),
        ("VRAM share", &gpu.vram_share),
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

    let metrics = timeline_metrics_for_page(Page::Gpu).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Max engine", "VRAM share"];
    let colors = [SeriesColor::Mauve, SeriesColor::Blue];
    let reason = metric_entry(context.telemetry, ids::GPU_ENGINE_MAX)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live GPU engine reading is available.");
    let input = ChartInput {
        title: "GPU engine and VRAM share",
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

    let rows = engine_rows(context);
    let engine_message = unavailable_message(
        gpu.engines_unavailable_reason.as_deref(),
        "No GPU engine readings.",
    );
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.engines,
        "GPU engines",
        &rows,
        &engine_message,
        gpu.engines_unavailable_reason.is_some(),
    );
    let adapters = adapter_rows(context);
    let adapter_message = unavailable_message(
        gpu.adapters_unavailable_reason.as_deref(),
        ADAPTERS_UNAVAILABLE,
    );
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 2,
        &measured.devices,
        "Graphics adapters",
        &adapters,
        &adapter_message,
        gpu.adapters_unavailable_reason.is_some(),
    );

    draw_process_table(
        canvas,
        context,
        SUMMARY_CARDS + 3,
        &measured.processes,
        "Top processes by GPU",
        &gpu.top_processes,
        ProcessEmphasis::Gpu,
        gpu.processes_unavailable_reason.as_deref(),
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
    fn layout_reaches_process_rows_after_engine_and_device_sections() {
        let layout = layout_for(720.0, 4, 1, 3, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.engines.rows.len(), 4);
        assert_eq!(layout.devices.rows.len(), 1);
        assert!(layout.devices.message.is_none());
        assert_eq!(layout.processes.rows.len(), 3);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.engines.card.top >= layout.resize.bounds.bottom);
        assert!(layout.engines.card.top > layout.chart.bottom);
        assert!(layout.devices.card.top > layout.engines.card.bottom);
        assert!(layout.processes.card.top > layout.devices.card.bottom);
        assert!(layout.content_height > layout.processes.card.bottom);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_keeps_honest_messages_when_engines_and_devices_are_missing() {
        let layout = layout_for(720.0, 0, 0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        let engines_message = layout.engines.message.expect("engine message");
        let devices_message = layout.devices.message.expect("device message");
        assert!(engines_message.top >= layout.chart.bottom);
        assert!(devices_message.top >= layout.engines.card.bottom);
        assert!(layout.processes.message.is_some());
        assert!(ADAPTERS_UNAVAILABLE.contains("No graphics adapters"));
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards_and_stacks_controls() {
        let layout = layout_for(220.0, 2, 0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.0 + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.devices.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn previous_engine_matches_by_key_when_order_changes() {
        let entry = |value: f64| MetricEntry {
            value: norlith_core::metrics::MetricValue::new(
                norlith_core::metrics::MetricId("gpu.engine"),
                value,
                MetricUnit::Percent,
                norlith_core::metrics::Provenance::Live,
            ),
            captured_at: 100,
            stale: false,
            error: None,
        };
        let engines = [
            crate::sampler::telemetry::EngineReading {
                key: "engine.second".to_string(),
                label: "Second".to_string(),
                utilization: entry(20.0),
            },
            crate::sampler::telemetry::EngineReading {
                key: "engine.first".to_string(),
                label: "First".to_string(),
                utilization: entry(40.0),
            },
        ];
        let matched = previous_engine_utilization(&engines, "engine.first").expect("matched");
        assert_eq!(matched.value.value, 40.0);
        assert!(previous_engine_utilization(&engines, "engine.new").is_none());
    }
}
