//! Dedicated NPU page: real neural processing unit utilization, memory and
//! OS-reported device details.
//!
//! Windows exposes neural engines in the GPU Engine counter set with
//! `engtype_neural` and their memory in the GPU Adapter Memory counters keyed
//! by the same LUID. Both are read separately from the GPU by the sampler and
//! stay on this page, their own sidebar route and their own history family.
//! Plug and Play and DXCore device facts come from the platform layer; a PC
//! with no neural engine gets honest unavailable cards and chart state.

use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry, NpuDetailRow, NpuSection};
use crate::state::Page;
use crate::ui::charts::{chars_for_width, fit_text, wrap_lines, ChartInput, SeriesColor};
use crate::ui::tokens::{
    SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_SECTION, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    composition_layout, control_hits, draw_bar_list_card, draw_chart_card,
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page, unavailable_message,
    BarListRow, ChartControlsLayout, ChartResizeLayout, CompositionLayout, GridLayout, HitRegion,
    PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 3;
const MEMORY_CARD_INDEX: usize = SUMMARY_CARDS + 2;

/// Row height for an inline label/value device detail row.
const DEVICE_ROW_INLINE_HEIGHT: f32 = 28.0;
/// Row height for a stacked label-over-value device detail row.
const DEVICE_ROW_STACKED_HEIGHT: f32 = 40.0;
/// Narrowest inner width that keeps labels and values on one line.
const DEVICE_INLINE_MIN_WIDTH: f32 = 360.0;
/// Widest label column in an inline device detail row.
const DEVICE_ROW_LABEL_MAX: f32 = 170.0;
/// Height reserved for an honest note under device details.
const DEVICE_NOTE_HEIGHT: f32 = 32.0;

/// Honest fallback when Windows reports no NPU engine at all.
pub const NPU_UNAVAILABLE: &str = "No NPU detected.";

/// Geometry of the OS-reported NPU device details card in content space.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceSectionLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub note: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measured content-space geometry of the NPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct NpuLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub device: Option<DeviceSectionLayout>,
    pub memory: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the NPU page for a content width, NPU memory row count and chart height.
pub fn layout_for(width: f32, memory_row_count: usize, chart_height: f32) -> NpuLayout {
    layout_page(width, 0, false, memory_row_count, chart_height)
}

/// Lays out the NPU page, including an optional device details card and note.
pub fn layout_page(
    width: f32,
    device_row_count: usize,
    device_note: bool,
    memory_row_count: usize,
    chart_height: f32,
) -> NpuLayout {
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
        3,
    );
    y += summary.height + SECTION_GAP;
    let controls = chart_controls_layout(width, y);
    y += controls.height + SPACE_2;
    let chart = rect(0.0, y, width, y + chart_height);
    let resize = chart_resize_layout(width, chart.bottom);
    y = resize.bounds.bottom + SECTION_GAP;
    let device = device_section_layout(width, y, device_row_count, device_note);
    if let Some(device_layout) = &device {
        y = device_layout.card.bottom + SECTION_GAP;
    }
    let memory = composition_layout(width, y, memory_row_count);
    let content_height = memory.card.bottom + BOTTOM_PADDING;
    NpuLayout {
        header,
        summary,
        controls,
        chart,
        resize,
        device,
        memory,
        content_height,
    }
}

fn device_section_layout(
    width: f32,
    y: f32,
    row_count: usize,
    has_note: bool,
) -> Option<DeviceSectionLayout> {
    if row_count == 0 && !has_note {
        return None;
    }
    let inner_left = SPACE_4;
    let inner_right = (width - SPACE_4).max(inner_left);
    let title_top = y + SPACE_4;
    let title = rect(inner_left, title_top, inner_right, title_top + 22.0);
    let body_top = title.bottom + SPACE_2;
    let inner_width = (inner_right - inner_left).max(0.0);
    let row_height = if inner_width >= DEVICE_INLINE_MIN_WIDTH {
        DEVICE_ROW_INLINE_HEIGHT
    } else {
        DEVICE_ROW_STACKED_HEIGHT
    };
    let mut rows = Vec::with_capacity(row_count);
    for index in 0..row_count {
        let top = body_top + index as f32 * row_height;
        rows.push(rect(inner_left, top, inner_right, top + row_height));
    }
    let rows_bottom = rows.last().map(|bounds| bounds.bottom).unwrap_or(body_top);
    let note = if has_note {
        let note_top = rows_bottom + if rows.is_empty() { 0.0 } else { SPACE_1 };
        Some(rect(
            inner_left,
            note_top,
            inner_right,
            note_top + DEVICE_NOTE_HEIGHT,
        ))
    } else {
        None
    };
    let body_bottom = note.map(|bounds| bounds.bottom).unwrap_or(rows_bottom);
    let card = rect(0.0, y, width, body_bottom + SPACE_4);
    Some(DeviceSectionLayout {
        card,
        title,
        rows,
        note,
        height: card.bottom - y,
    })
}

/// Splits one device detail row into non-overlapping label and value bounds.
fn device_row_columns(bounds: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F) {
    if width(bounds) >= DEVICE_INLINE_MIN_WIDTH {
        let label_width = (width(bounds) * 0.32).clamp(96.0, DEVICE_ROW_LABEL_MAX);
        let label_right = (bounds.left + label_width - SPACE_2).max(bounds.left);
        let value_left = (bounds.left + label_width).min(bounds.right);
        (
            rect(bounds.left, bounds.top, label_right, bounds.bottom),
            rect(value_left, bounds.top, bounds.right, bounds.bottom),
        )
    } else {
        let label_bottom = (bounds.top + 14.0).min(bounds.bottom);
        let label_bounds = rect(bounds.left, bounds.top, bounds.right, label_bottom);
        let value_bounds = rect(
            bounds.left,
            label_bottom,
            bounds.right,
            (bounds.top + 32.0).min(bounds.bottom),
        );
        (label_bounds, value_bounds)
    }
}

/// OS-reported NPU device detail rows. Empty when no facts are available.
pub fn device_detail_rows(context: &PageContext<'_>) -> Vec<NpuDetailRow> {
    context.telemetry.npu.device_details.clone()
}

/// Honest note when a device is identified but no live readings are available.
pub fn device_note(context: &PageContext<'_>) -> Option<String> {
    device_note_for(&context.telemetry.npu)
}

fn device_note_for(npu: &NpuSection) -> Option<String> {
    if !npu.present || npu.device_details.is_empty() {
        return None;
    }
    let live_available = npu.utilization.is_available()
        || npu.dedicated_memory.is_available()
        || npu.shared_memory.is_available();
    if live_available {
        None
    } else {
        Some(
            npu.unavailable_reason
                .clone()
                .filter(|reason| !reason.trim().is_empty())
                .unwrap_or_else(|| "Live NPU readings are unavailable.".to_string()),
        )
    }
}

/// Memory rows derived from the real NPU memory entries and capacities.
pub fn memory_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    memory_rows_for(&context.telemetry.npu)
}

fn memory_rows_for(npu: &NpuSection) -> Vec<BarListRow> {
    if !npu.present {
        return Vec::new();
    }
    let dedicated = &npu.dedicated_memory;
    let shared = &npu.shared_memory;
    if !dedicated.is_available() && !shared.is_available() {
        return Vec::new();
    }
    let mut rows = Vec::with_capacity(4);
    if dedicated.is_available() {
        push_npu_memory_rows(
            &mut rows,
            "Dedicated NPU memory",
            npu_metric_bytes(dedicated),
            npu.dedicated_capacity_bytes,
        );
    }
    if shared.is_available() {
        push_npu_memory_rows(
            &mut rows,
            "Shared NPU memory",
            npu_metric_bytes(shared),
            npu.shared_capacity_bytes,
        );
    }
    rows
}

fn npu_metric_bytes(entry: &MetricEntry) -> u64 {
    let value = entry.value.value;
    if value.is_finite() && value > 0.0 {
        value.round().min(u64::MAX as f64) as u64
    } else {
        0
    }
}

/// Usage over reported capacity, clamped to 0..=1. Never derived when the
/// capacity is absent or zero.
fn npu_memory_fraction(used: u64, capacity: Option<u64>) -> f32 {
    let Some(capacity) = capacity.filter(|capacity| *capacity > 0) else {
        return 0.0;
    };
    (used as f64 / capacity as f64).clamp(0.0, 1.0) as f32
}

fn npu_memory_value(used: u64, capacity: Option<u64>) -> String {
    match capacity {
        Some(capacity) => format!(
            "{} / {}",
            MemoryDisplay::format_bytes(used),
            MemoryDisplay::format_bytes(capacity)
        ),
        None => MemoryDisplay::format_bytes(used),
    }
}

fn push_npu_memory_rows(rows: &mut Vec<BarListRow>, label: &str, used: u64, capacity: Option<u64>) {
    rows.push(BarListRow {
        label: format!("{label} used"),
        value: npu_memory_value(used, capacity),
        fraction: npu_memory_fraction(used, capacity),
    });
    if capacity.is_none() {
        rows.push(BarListRow {
            label: format!("{label} capacity"),
            value: "Unavailable".to_string(),
            fraction: 0.0,
        });
    }
}

/// Measures the NPU page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> NpuLayout {
    layout_page(
        context.content_width,
        device_detail_rows(context).len(),
        device_note(context).is_some(),
        memory_rows(context).len(),
        context.chart_height(),
    )
}

/// Interactive regions returned by the NPU page.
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

/// Paints the NPU page and returns its content height and hits.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let npu = &context.telemetry.npu;

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("NPU utilization", &npu.utilization),
        ("Dedicated NPU memory used", &npu.dedicated_memory),
        ("Shared NPU memory used", &npu.shared_memory),
    ];
    for (index, ((title, entry), bounds)) in cards
        .into_iter()
        .zip(measured.summary.cards.iter())
        .enumerate()
    {
        let detail = if index == 0 && npu.present {
            let name = npu.name.trim();
            if name.is_empty() || name == "NPU" {
                Some("Neural processing unit")
            } else {
                Some(name)
            }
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

    let metrics = timeline_metrics_for_page(Page::Npu).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["NPU utilization"];
    let colors = [SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::NPU_UTILIZATION)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live NPU utilization reading is available.");
    let input = ChartInput {
        title: "NPU utilization",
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

    if let Some(device_layout) = &measured.device {
        let details = device_detail_rows(context);
        let note = device_note(context);
        draw_device_card(canvas, context, device_layout, &details, note.as_deref());
    }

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

fn draw_device_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &DeviceSectionLayout,
    rows: &[NpuDetailRow],
    note: Option<&str>,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title_bounds = screen_rect(context.viewport, layout.title, context.scroll_offset);
    canvas.text_section(
        &fit_text("NPU device", width(title_bounds), TYPE_SECTION),
        title_bounds,
        brush_ref(&canvas.brushes.ink),
    );
    for (row, bounds) in rows.iter().zip(layout.rows.iter()) {
        let row_bounds = screen_rect(context.viewport, *bounds, context.scroll_offset);
        draw_device_row(canvas, row_bounds, row);
    }
    if let (Some(note), Some(note_rect)) = (note, layout.note) {
        let note_bounds = screen_rect(context.viewport, note_rect, context.scroll_offset);
        if width(note_bounds) > 0.0 && height(note_bounds) > 0.0 {
            let max_chars = chars_for_width(width(note_bounds), TYPE_SMALL * 0.55).max(8);
            let lines = wrap_lines(note, max_chars, 2);
            let line_height = 15.0_f32;
            for (index, line) in lines.iter().enumerate() {
                let top = note_bounds.top + index as f32 * line_height;
                if top >= note_bounds.bottom {
                    break;
                }
                let line_bounds = rect(
                    note_bounds.left,
                    top,
                    note_bounds.right,
                    (top + line_height).min(note_bounds.bottom),
                );
                canvas.text_small(line, line_bounds, brush_ref(&canvas.brushes.muted));
            }
        }
    }
}

fn draw_device_row(canvas: &Canvas<'_>, bounds: D2D_RECT_F, row: &NpuDetailRow) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let (label_bounds, value_bounds) = device_row_columns(bounds);
    if width(bounds) >= DEVICE_INLINE_MIN_WIDTH {
        let line_top = bounds.top + ((height(bounds) - 16.0) * 0.5).max(0.0);
        let label_line = rect(
            label_bounds.left,
            line_top,
            label_bounds.right,
            (line_top + 16.0).min(bounds.bottom),
        );
        let value_line = rect(
            value_bounds.left,
            line_top,
            value_bounds.right,
            (line_top + 16.0).min(bounds.bottom),
        );
        canvas.text_small(
            &fit_text(row.label, width(label_line), TYPE_SMALL),
            label_line,
            brush_ref(&canvas.brushes.muted),
        );
        canvas.text_small(
            &fit_text(&row.value, width(value_line), TYPE_SMALL),
            value_line,
            brush_ref(&canvas.brushes.ink),
        );
    } else {
        let label_top = label_bounds.top + ((height(label_bounds) - 14.0) * 0.5).max(0.0);
        let label_line = rect(
            label_bounds.left,
            label_top,
            label_bounds.right,
            (label_top + 14.0).min(label_bounds.bottom),
        );
        let value_line = rect(
            value_bounds.left,
            value_bounds.top,
            value_bounds.right,
            (value_bounds.top + 16.0).min(value_bounds.bottom),
        );
        canvas.text_caption(
            &fit_text(row.label, width(label_line), TYPE_CAPTION),
            label_line,
            brush_ref(&canvas.brushes.muted),
        );
        canvas.text_small(
            &fit_text(&row.value, width(value_line), TYPE_SMALL),
            value_line,
            brush_ref(&canvas.brushes.ink),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use norlith_core::metrics::{MetricId, MetricValue, Provenance};

    fn byte_metric(id: MetricId, value: Option<f64>) -> MetricEntry {
        let value = match value {
            Some(bytes) => MetricValue::new(id, bytes, MetricUnit::Bytes, Provenance::Live),
            None => MetricValue::unavailable(id, MetricUnit::Bytes, "Unavailable."),
        };
        MetricEntry {
            value,
            captured_at: 100,
            stale: false,
            error: None,
        }
    }

    fn unavailable_percent() -> MetricEntry {
        MetricEntry {
            value: MetricValue::unavailable(
                ids::NPU_UTILIZATION,
                MetricUnit::Percent,
                "Unavailable.",
            ),
            captured_at: 100,
            stale: false,
            error: None,
        }
    }

    fn npu_for_test(
        dedicated: Option<f64>,
        shared: Option<f64>,
        dedicated_capacity: Option<u64>,
        shared_capacity: Option<u64>,
    ) -> NpuSection {
        NpuSection {
            present: true,
            name: "NPU".to_string(),
            utilization: unavailable_percent(),
            dedicated_memory: byte_metric(ids::NPU_MEMORY_DEDICATED, dedicated),
            shared_memory: byte_metric(ids::NPU_MEMORY_SHARED, shared),
            dedicated_capacity_bytes: dedicated_capacity,
            shared_capacity_bytes: shared_capacity,
            device_details: Vec::new(),
            unavailable_reason: None,
        }
    }

    #[test]
    fn layout_keeps_chart_and_memory_inside_content_and_page_height() {
        let layout = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.memory.card.top >= layout.resize.bounds.bottom);
        assert!(layout.memory.card.top > layout.chart.bottom);
        assert!(layout.device.is_none());
        assert_eq!(layout.memory.rows.len(), 2);
        assert!(layout.content_height > layout.memory.card.bottom);
    }

    #[test]
    fn absent_npu_layout_keeps_honest_message_area() {
        let layout = layout_for(320.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.memory.message.is_some());
        assert!(layout.content_height > layout.chart.bottom);
        assert!(NPU_UNAVAILABLE.contains("No NPU"));
        assert!(layout
            .summary
            .cards
            .iter()
            .all(|card| card.right <= 320.0 + 1e-3));
    }

    #[test]
    fn device_details_layout_fits_wide_and_narrow_widths_without_overlap() {
        for content_width in [760.0_f32, 360.0, 220.0] {
            let layout = layout_page(
                content_width,
                5,
                true,
                2,
                crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT,
            );
            let device = layout.device.as_ref().expect("device details card");
            assert!(device.card.left >= 0.0);
            assert!(device.card.right <= content_width + 1e-3);
            assert!(device.title.top >= device.card.top);
            assert!(device.title.bottom <= device.card.bottom);
            assert_eq!(device.rows.len(), 5);
            let mut previous_bottom = device.title.bottom;
            for row in &device.rows {
                assert!(row.top >= previous_bottom);
                assert!(row.left >= device.card.left);
                assert!(row.right <= device.card.right + 1e-3);
                let (label, value) = device_row_columns(*row);
                assert!(label.left >= row.left - 1e-3);
                assert!(value.right <= row.right + 1e-3);
                if width(*row) >= 360.0 {
                    assert!(label.right <= value.left + 1e-3);
                } else {
                    assert!(label.left >= row.left - 1e-3);
                    assert!(label.bottom <= value.top + 1e-3);
                    assert!(value.bottom <= row.bottom + 1e-3);
                }
                previous_bottom = row.bottom;
            }
            let note = device.note.expect("note rect");
            assert!(note.top >= previous_bottom);
            assert!(note.right <= device.card.right + 1e-3);
            assert!(note.bottom <= device.card.bottom + 1e-3);
            assert!(layout.memory.card.top > device.card.bottom);
            assert!(layout.content_height > layout.memory.card.bottom);
        }
        let without_device = layout_page(
            760.0,
            0,
            false,
            2,
            crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT,
        );
        assert!(without_device.device.is_none());
    }

    #[test]
    fn memory_rows_show_usage_over_capacity_and_clamp_fraction() {
        let npu = npu_for_test(Some(2048.0), Some(4096.0), Some(4096), Some(2048));
        let rows = memory_rows_for(&npu);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Dedicated NPU memory used");
        assert_eq!(
            rows[0].value,
            format!(
                "{} / {}",
                MemoryDisplay::format_bytes(2048),
                MemoryDisplay::format_bytes(4096)
            )
        );
        assert!((rows[0].fraction - 0.5).abs() < 1e-6);
        assert_eq!(rows[1].label, "Shared NPU memory used");
        assert_eq!(
            rows[1].value,
            format!(
                "{} / {}",
                MemoryDisplay::format_bytes(4096),
                MemoryDisplay::format_bytes(2048)
            )
        );
        assert_eq!(rows[1].fraction, 1.0);
    }

    #[test]
    fn memory_rows_without_capacity_state_unavailable_and_never_fabricate() {
        let npu = npu_for_test(Some(8192.0), None, None, None);
        let rows = memory_rows_for(&npu);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "Dedicated NPU memory used");
        assert_eq!(rows[0].value, MemoryDisplay::format_bytes(8192));
        assert_eq!(rows[0].fraction, 0.0);
        assert_eq!(rows[1].label, "Dedicated NPU memory capacity");
        assert_eq!(rows[1].value, "Unavailable");
        assert_eq!(rows[1].fraction, 0.0);
    }

    #[test]
    fn zero_capacity_is_reported_honestly_with_zero_fraction() {
        let npu = npu_for_test(Some(0.0), None, Some(0), None);
        let rows = memory_rows_for(&npu);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].value,
            format!(
                "{} / {}",
                MemoryDisplay::format_bytes(0),
                MemoryDisplay::format_bytes(0)
            )
        );
        assert_eq!(rows[0].fraction, 0.0);
    }

    #[test]
    fn device_note_appears_only_for_identified_device_without_live_readings() {
        let mut npu = npu_for_test(None, None, None, None);
        npu.device_details = vec![NpuDetailRow {
            label: "Device",
            value: "Generic NPU".to_string(),
        }];
        npu.unavailable_reason = Some("Live NPU readings are unavailable.".to_string());
        let note = device_note_for(&npu);
        assert_eq!(note.as_deref(), Some("Live NPU readings are unavailable."));

        npu.dedicated_memory = byte_metric(ids::NPU_MEMORY_DEDICATED, Some(1024.0));
        assert!(device_note_for(&npu).is_none());

        npu.device_details.clear();
        npu.dedicated_memory = byte_metric(ids::NPU_MEMORY_DEDICATED, None);
        assert!(device_note_for(&npu).is_none());
    }
}
