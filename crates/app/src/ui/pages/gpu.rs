//! GPU & devices page: adapter and VRAM summary, engine-activity chart,
//! per-engine utilization, the device-monitoring stub and top processes by GPU.

use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{self, ChartInput, SeriesColor};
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
    draw_page_heading, draw_process_table, metric_entry, page_header_layout, process_table_hits,
    process_table_layout_with_actions, screen_rect, timeline_chart_for_metrics,
    timeline_metrics_for_page, tweened_entry_text, tweened_percent_fraction, unavailable_message,
    visible_process_count, BarListRow, ChartControlsLayout, ChartResizeLayout, CompositionLayout,
    HitRegion, PageContext, PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING,
    SECTION_GAP,
};

const NOW_PANEL_HEIGHT: f32 = 104.0;
const NOW_STACK_WIDTH: f32 = 460.0;
const NOW_PANEL_GAP: f32 = SPACE_3;

/// Honest fallback when Windows reports no hardware adapter.
pub const ADAPTERS_UNAVAILABLE: &str = "No graphics adapters are available.";

/// Geometry of the single GPU now panel.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuNowLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub activity_panel: D2D_RECT_F,
    pub activity_label: D2D_RECT_F,
    pub activity_value: D2D_RECT_F,
    pub activity_note: D2D_RECT_F,
    pub activity_meter: D2D_RECT_F,
    pub memory_panel: D2D_RECT_F,
    pub memory_label: D2D_RECT_F,
    pub memory_value: D2D_RECT_F,
    pub memory_note: D2D_RECT_F,
    pub memory_meter: D2D_RECT_F,
    pub height: f32,
}

fn now_panel_bounds(panel: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F, D2D_RECT_F, D2D_RECT_F) {
    let pad = SPACE_3;
    let inner = rect(
        panel.left + pad,
        panel.top + pad,
        (panel.right - pad).max(panel.left + pad),
        (panel.bottom - pad).max(panel.top + pad),
    );
    let label = rect(inner.left, inner.top, inner.right, inner.top + 16.0);
    let value = rect(
        inner.left,
        label.bottom + 2.0,
        inner.right,
        (label.bottom + 2.0 + 30.0).min(inner.bottom),
    );
    let note_top = (value.bottom + 2.0).min(inner.bottom);
    let note = rect(
        inner.left,
        note_top,
        inner.right,
        (note_top + 16.0).min(inner.bottom),
    );
    let meter_top = (note.bottom + SPACE_2).min(inner.bottom);
    let meter = rect(
        inner.left,
        meter_top,
        inner.right,
        (meter_top + 6.0).min(inner.bottom),
    );
    (label, value, note, meter)
}

fn now_layout(width: f32, top: f32) -> GpuNowLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4.min(width * 0.5);
    let inner_right = (width - SPACE_4).max(inner_left);
    let title = rect(inner_left, top + SPACE_4, inner_right, top + SPACE_4 + 24.0);
    let updated = title;
    let mut y = title.bottom + SPACE_3;
    let inner_width = inner_right - inner_left;
    let stacked = inner_width < NOW_STACK_WIDTH;
    let (activity_panel, memory_panel) = if stacked {
        let activity = rect(inner_left, y, inner_right, y + NOW_PANEL_HEIGHT);
        let memory = rect(
            inner_left,
            activity.bottom + SPACE_2,
            inner_right,
            activity.bottom + SPACE_2 + NOW_PANEL_HEIGHT,
        );
        (activity, memory)
    } else {
        let column_width = ((inner_width - NOW_PANEL_GAP) * 0.5).max(0.0);
        let activity = rect(
            inner_left,
            y,
            inner_left + column_width,
            y + NOW_PANEL_HEIGHT,
        );
        let memory = rect(
            activity.right + NOW_PANEL_GAP,
            y,
            inner_right,
            y + NOW_PANEL_HEIGHT,
        );
        (activity, memory)
    };
    let (activity_label, activity_value, activity_note, activity_meter) =
        now_panel_bounds(activity_panel);
    let (memory_label, memory_value, memory_note, memory_meter) = now_panel_bounds(memory_panel);
    y = memory_panel.bottom + SPACE_4;
    GpuNowLayout {
        card: rect(0.0, top, width, y),
        title,
        updated,
        activity_panel,
        activity_label,
        activity_value,
        activity_note,
        activity_meter,
        memory_panel,
        memory_label,
        memory_value,
        memory_note,
        memory_meter,
        height: y - top,
    }
}

/// Measured content-space geometry of the GPU & devices page.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuLayout {
    pub header: D2D_RECT_F,
    pub now: GpuNowLayout,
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
    let now = now_layout(width, header.bottom + SECTION_GAP);
    let mut y = now.card.bottom + SECTION_GAP;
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
        now,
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

fn gpu_percent_text(entry: &MetricEntry) -> String {
    if !entry.is_available() || !entry.value.value.is_finite() {
        return "No reading".to_string();
    }
    let value = entry.value.value;
    if value <= 0.0 {
        "0%".to_string()
    } else if value < 1.0 {
        "<1%".to_string()
    } else {
        format!("{value:.0}%")
    }
}

fn gpu_memory_value(entry: &MetricEntry) -> String {
    if !entry.is_available() || !entry.value.value.is_finite() {
        return "No reading".to_string();
    }
    MemoryDisplay::format_bytes(entry.value.value.max(0.0).round() as u64)
}

fn gpu_memory_fraction(used: &MetricEntry, budget: &MetricEntry) -> f32 {
    if !used.is_available() || !budget.is_available() {
        return 0.0;
    }
    let used = used.value.value;
    let budget = budget.value.value;
    if !used.is_finite() || !budget.is_finite() || budget <= 0.0 || used <= 0.0 {
        return 0.0;
    }
    (used / budget).clamp(0.0, 1.0) as f32
}

fn gpu_memory_note(used: &MetricEntry, budget: &MetricEntry) -> String {
    if !used.is_available() || !used.value.value.is_finite() {
        return "Windows didn't report GPU memory use.".to_string();
    }
    if budget.is_available() && budget.value.value.is_finite() && budget.value.value > 0.0 {
        let percent = (used.value.value / budget.value.value * 100.0).round() as u64;
        format!(
            "of {} available · {percent}%",
            MemoryDisplay::format_bytes(budget.value.value.round() as u64)
        )
    } else {
        "Budget unavailable; showing used memory alone.".to_string()
    }
}

fn busiest_task_note(context: &PageContext<'_>) -> String {
    let mut best: Option<(&str, f64)> = None;
    for engine in &context.telemetry.gpu.engines {
        let label = engine.label.trim();
        let value = engine.utilization.value.value;
        if label.is_empty()
            || !engine.utilization.is_available()
            || !value.is_finite()
            || value <= 0.0
        {
            continue;
        }
        if best.is_none_or(|(_, previous)| value > previous) {
            best = Some((label, value));
        }
    }
    match best {
        Some((label, _)) => format!("Busiest task: {label}"),
        None => "Windows didn't report a GPU task reading.".to_string(),
    }
}

fn format_updated(context: &PageContext<'_>) -> String {
    let captured = context.telemetry.captured_at.max(0) as u64;
    let full = crate::clock::local_timestamp_ms(captured.saturating_mul(1_000));
    let time = full.split_whitespace().nth(1).unwrap_or(full.as_str());
    format!("Updated {time}")
}

#[allow(clippy::too_many_arguments)]
fn draw_now_inset(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    panel: D2D_RECT_F,
    label_world: D2D_RECT_F,
    value_world: D2D_RECT_F,
    note_world: D2D_RECT_F,
    meter_world: D2D_RECT_F,
    label: &str,
    value: &str,
    note: &str,
    fraction: f32,
    muted: bool,
    meter_brush: &windows::Win32::Graphics::Direct2D::ID2D1Brush,
) {
    let panel_bounds = screen_rect(context.viewport, panel, context.scroll_offset);
    if width(panel_bounds) <= 0.0 || height(panel_bounds) <= 0.0 {
        return;
    }
    canvas.inset_panel(panel_bounds, RADIUS_CONTROL);
    let label_bounds = screen_rect(context.viewport, label_world, context.scroll_offset);
    if width(label_bounds) > 0.0 && height(label_bounds) > 0.0 {
        let _ = canvas.text(
            &charts::fit_text(label, width(label_bounds), TYPE_SMALL),
            label_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let value_bounds = screen_rect(context.viewport, value_world, context.scroll_offset);
    if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
        let _ = canvas.text(
            &charts::fit_text(value, width(value_bounds), TYPE_HEADING),
            value_bounds,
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
    let note_bounds = screen_rect(context.viewport, note_world, context.scroll_offset);
    if width(note_bounds) > 0.0 && height(note_bounds) > 0.0 {
        let _ = canvas.text(
            &charts::fit_text(note, width(note_bounds), TYPE_CAPTION),
            note_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let meter_bounds = screen_rect(context.viewport, meter_world, context.scroll_offset);
    if width(meter_bounds) > 0.0 && height(meter_bounds) > 0.0 {
        let radius = height(meter_bounds) * 0.5;
        canvas.fill_round(meter_bounds, radius, brush_ref(&canvas.brushes.track));
        let fraction = fraction.clamp(0.0, 1.0);
        if fraction > 0.0 {
            let filled = rect(
                meter_bounds.left,
                meter_bounds.top,
                meter_bounds.left + width(meter_bounds) * fraction,
                meter_bounds.bottom,
            );
            if width(filled) > 0.0 {
                canvas.fill_round(filled, radius, meter_brush);
            }
        }
    }
}

fn draw_gpu_now_panel(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &GpuNowLayout) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let gpu = &context.telemetry.gpu;
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Gpu, title, "GPU now");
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
    let activity_value = gpu_percent_text(&gpu.max_engine);
    let activity_fraction = if gpu.max_engine.is_available() {
        (gpu.max_engine.value.value / 100.0).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    draw_now_inset(
        canvas,
        context,
        layout.activity_panel,
        layout.activity_label,
        layout.activity_value,
        layout.activity_note,
        layout.activity_meter,
        "GPU activity",
        &activity_value,
        &busiest_task_note(context),
        activity_fraction,
        !gpu.max_engine.is_available(),
        brush_ref(&canvas.brushes.chart_mauve),
    );
    let memory_value = gpu_memory_value(&gpu.vram_used);
    draw_now_inset(
        canvas,
        context,
        layout.memory_panel,
        layout.memory_label,
        layout.memory_value,
        layout.memory_note,
        layout.memory_meter,
        "Graphics memory",
        &memory_value,
        &gpu_memory_note(&gpu.vram_used, &gpu.vram_budget),
        gpu_memory_fraction(&gpu.vram_used, &gpu.vram_budget),
        !gpu.vram_used.is_available(),
        brush_ref(&canvas.brushes.chart_blue),
    );
}

/// Paints the GPU & devices page and returns its content height and hits.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let gpu = &context.telemetry.gpu;
    draw_gpu_now_panel(canvas, context, &measured.now);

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
        1,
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
        2,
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
        3,
        &measured.devices,
        "Graphics adapters",
        &adapters,
        &adapter_message,
        gpu.adapters_unavailable_reason.is_some(),
    );

    draw_process_table(
        canvas,
        context,
        4,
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
    fn layout_puts_now_panel_then_chart_then_sections() {
        let layout = layout_for(720.0, 4, 1, 3, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.activity_panel.top >= layout.now.title.bottom);
        assert!(layout.now.memory_panel.top >= layout.now.card.top);
        assert!(layout.controls.range.top >= layout.now.card.bottom);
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
    fn narrow_layout_stacks_now_panels_and_controls() {
        let layout = layout_for(220.0, 2, 0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.card.left >= 0.0);
        assert!(layout.now.card.right <= 220.0 + 1e-3);
        assert!(layout.now.activity_panel.bottom <= layout.now.memory_panel.top + 1e-3);
        assert!(layout.now.memory_panel.bottom <= layout.now.card.bottom);
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.devices.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn now_values_format_zero_small_missing_and_over_budget_honestly() {
        let entry = |value: Option<f64>| MetricEntry {
            value: match value {
                Some(value) => norlith_core::metrics::MetricValue::new(
                    ids::GPU_VRAM_USED,
                    value,
                    MetricUnit::Bytes,
                    norlith_core::metrics::Provenance::Live,
                ),
                None => norlith_core::metrics::MetricValue::unavailable(
                    ids::GPU_VRAM_USED,
                    MetricUnit::Bytes,
                    "Unavailable.",
                ),
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        let mut percent_entry = entry(Some(0.0));
        percent_entry.value = norlith_core::metrics::MetricValue::new(
            ids::GPU_ENGINE_MAX,
            0.0,
            MetricUnit::Percent,
            norlith_core::metrics::Provenance::Live,
        );
        assert_eq!(gpu_percent_text(&percent_entry), "0%");
        percent_entry.value.value = 0.4;
        assert_eq!(gpu_percent_text(&percent_entry), "<1%");
        percent_entry.value.value = 13.4;
        assert_eq!(gpu_percent_text(&percent_entry), "13%");
        assert_eq!(gpu_percent_text(&entry(None)), "No reading");
        assert_eq!(
            gpu_memory_value(&entry(Some(2048.0))),
            MemoryDisplay::format_bytes(2048)
        );
        assert_eq!(gpu_memory_value(&entry(None)), "No reading");
        assert_eq!(
            gpu_memory_fraction(&entry(Some(600.0)), &entry(Some(500.0))),
            1.0
        );
        assert_eq!(
            gpu_memory_fraction(&entry(Some(250.0)), &entry(Some(500.0))),
            0.5
        );
        assert_eq!(gpu_memory_fraction(&entry(Some(250.0)), &entry(None)), 0.0);
        assert!(gpu_memory_note(&entry(Some(250.0)), &entry(Some(500.0))).contains("50%"));
        assert!(
            gpu_memory_note(&entry(Some(250.0)), &entry(Some(0.0))).contains("Budget unavailable")
        );
        assert!(gpu_memory_note(&entry(None), &entry(Some(500.0))).contains("didn't report"));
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
