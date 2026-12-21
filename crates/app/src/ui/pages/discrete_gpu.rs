//! Dedicated discrete GPU page: runtime adapter facts and live per-adapter
//! metrics for adapters Windows classified as discrete hardware.
//!
//! The page is only reachable when a classified discrete adapter exists. Every
//! value is optional and renders as Unavailable when Windows did not report it;
//! no vendor, device or memory-size guess is made here.

use norlith_core::memory::MemoryDisplay;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::GpuAdapterReading;
use crate::ui::widgets::Canvas;

use super::{
    composition_layout, draw_bar_list_card, draw_page_heading, page_header_layout, BarListRow,
    CompositionLayout, HitRegion, PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

/// Honest fallback when the page is painted with no discrete adapter present.
pub const DISCRETE_UNAVAILABLE: &str = "No discrete graphics adapter is available.";

/// Measured content-space geometry of the discrete GPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscreteGpuLayout {
    pub header: D2D_RECT_F,
    pub details: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the discrete GPU page for a content width and detail row count.
pub fn layout_for(width: f32, row_count: usize) -> DiscreteGpuLayout {
    let width = width.max(0.0);
    let header = page_header_layout(width);
    let details = composition_layout(width, header.bottom + SECTION_GAP, row_count);
    let content_height = details.card.bottom + BOTTOM_PADDING;
    DiscreteGpuLayout {
        header,
        details,
        content_height,
    }
}

/// Measures the discrete GPU page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> DiscreteGpuLayout {
    let rows = detail_rows(&context.telemetry.discrete_gpu.adapters);
    layout_for(context.content_width, rows.len())
}

/// The discrete page exposes no interactive controls.
pub fn hit_regions(_context: &PageContext<'_>) -> Vec<HitRegion> {
    Vec::new()
}

/// Paints the discrete GPU page and returns its content height and hits.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let rows = detail_rows(&context.telemetry.discrete_gpu.adapters);
    let unavailable = rows.is_empty();
    draw_bar_list_card(
        canvas,
        context,
        0,
        &measured.details,
        "Adapter details",
        &rows,
        DISCRETE_UNAVAILABLE,
        unavailable,
    );
    PageOutput {
        content_height: measured.content_height,
        hits: Vec::new(),
    }
}

fn format_hex_id(value: u32) -> String {
    format!("0x{value:04X}")
}

fn adapter_rows(prefix: &str, adapter: &GpuAdapterReading) -> Vec<BarListRow> {
    let row = |label: &str, value: String, fraction: f32| BarListRow {
        label: format!("{prefix}{label}"),
        value,
        fraction: fraction.clamp(0.0, 1.0),
    };
    let mut rows = Vec::with_capacity(8);
    let name = adapter.name.trim();
    rows.push(row(
        "Name",
        if name.is_empty() {
            "Unavailable".to_string()
        } else {
            name.to_string()
        },
        0.0,
    ));
    rows.push(row("Vendor ID", format_hex_id(adapter.vendor_id), 0.0));
    rows.push(row("Device ID", format_hex_id(adapter.device_id), 0.0));
    rows.push(row(
        "Dedicated video memory",
        MemoryDisplay::format_bytes(adapter.dedicated_video_memory_bytes),
        0.0,
    ));
    rows.push(row(
        "Shared system memory",
        MemoryDisplay::format_bytes(adapter.shared_system_memory_bytes),
        0.0,
    ));
    let (dedicated_value, dedicated_fraction) = match (
        adapter.vram_used_bytes,
        adapter.vram_budget_bytes,
    ) {
        (Some(used), Some(budget)) if budget > 0 => (
            format!(
                "{} / {}",
                MemoryDisplay::format_bytes(used),
                MemoryDisplay::format_bytes(budget)
            ),
            (used as f64 / budget as f64).clamp(0.0, 1.0) as f32,
        ),
        (Some(used), _) => (MemoryDisplay::format_bytes(used), 0.0),
        _ => ("Unavailable".to_string(), 0.0),
    };
    rows.push(row(
        "Dedicated memory used",
        dedicated_value,
        dedicated_fraction,
    ));
    rows.push(row(
        "Shared GPU memory used",
        match adapter.shared_usage_bytes {
            Some(bytes) => MemoryDisplay::format_bytes(bytes),
            None => "Unavailable".to_string(),
        },
        0.0,
    ));
    let (engine_value, engine_fraction) = match adapter.max_engine_share {
        Some(share) if share.is_finite() => {
            let share = share.clamp(0.0, 1.0);
            (format!("{:.0}%", share * 100.0), share)
        }
        _ => ("Unavailable".to_string(), 0.0),
    };
    rows.push(row("Max engine activity", engine_value, engine_fraction));
    rows
}

/// Builds the adapter fact rows shown in the details card. Multiple discrete
/// adapters are listed in DXGI enumeration order with numbered prefixes.
pub fn detail_rows(adapters: &[GpuAdapterReading]) -> Vec<BarListRow> {
    let multiple = adapters.len() > 1;
    let mut rows = Vec::new();
    for (index, adapter) in adapters.iter().enumerate() {
        let prefix = if multiple {
            format!("Adapter {} ", index + 1)
        } else {
            String::new()
        };
        rows.extend(adapter_rows(&prefix, adapter));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str) -> GpuAdapterReading {
        GpuAdapterReading {
            name: name.to_string(),
            vendor_id: 0x1234,
            device_id: 0x00AB,
            luid: 42,
            is_discrete: Some(true),
            dedicated_video_memory_bytes: 2 * 1024 * 1024 * 1024,
            shared_system_memory_bytes: 1024 * 1024 * 1024,
            vram_used_bytes: Some(512 * 1024 * 1024),
            vram_budget_bytes: Some(1024 * 1024 * 1024),
            shared_usage_bytes: Some(64 * 1024 * 1024),
            max_engine_share: Some(0.25),
        }
    }

    fn row_value<'a>(rows: &'a [BarListRow], label: &str) -> &'a str {
        rows.iter()
            .find(|row| row.label == label)
            .map(|row| row.value.as_str())
            .unwrap_or_else(|| panic!("missing row {label}"))
    }

    #[test]
    fn detail_rows_show_generic_facts_capacities_and_live_metrics() {
        let rows = detail_rows(&[adapter("Test Adapter")]);
        assert_eq!(rows.len(), 8);
        assert_eq!(row_value(&rows, "Name"), "Test Adapter");
        assert_eq!(row_value(&rows, "Vendor ID"), "0x1234");
        assert_eq!(row_value(&rows, "Device ID"), "0x00AB");
        assert_eq!(
            row_value(&rows, "Dedicated video memory"),
            MemoryDisplay::format_bytes(2 * 1024 * 1024 * 1024)
        );
        assert_eq!(
            row_value(&rows, "Shared system memory"),
            MemoryDisplay::format_bytes(1024 * 1024 * 1024)
        );
        assert_eq!(
            row_value(&rows, "Dedicated memory used"),
            format!(
                "{} / {}",
                MemoryDisplay::format_bytes(512 * 1024 * 1024),
                MemoryDisplay::format_bytes(1024 * 1024 * 1024)
            )
        );
        assert_eq!(
            row_value(&rows, "Shared GPU memory used"),
            MemoryDisplay::format_bytes(64 * 1024 * 1024)
        );
        assert_eq!(row_value(&rows, "Max engine activity"), "25%");
        assert!(rows
            .iter()
            .all(|row| row.fraction.is_finite() && (0.0..=1.0).contains(&row.fraction)));
    }

    #[test]
    fn missing_live_values_render_unavailable_not_zero() {
        let mut missing = adapter("Test Adapter");
        missing.vram_used_bytes = None;
        missing.vram_budget_bytes = None;
        missing.shared_usage_bytes = None;
        missing.max_engine_share = None;
        let rows = detail_rows(&[missing]);
        assert_eq!(row_value(&rows, "Dedicated memory used"), "Unavailable");
        assert_eq!(row_value(&rows, "Shared GPU memory used"), "Unavailable");
        assert_eq!(row_value(&rows, "Max engine activity"), "Unavailable");
        assert_eq!(
            rows.iter()
                .filter(|row| row.value == "Unavailable")
                .count(),
            3
        );
        assert_eq!(row_value(&rows, "Vendor ID"), "0x1234");
    }

    #[test]
    fn multiple_discrete_adapters_are_listed_in_order() {
        let rows = detail_rows(&[
            adapter("Test Adapter One"),
            adapter("Test Adapter Two"),
        ]);
        assert_eq!(rows.len(), 16);
        assert_eq!(row_value(&rows, "Adapter 1 Name"), "Test Adapter One");
        assert_eq!(row_value(&rows, "Adapter 2 Name"), "Test Adapter Two");
        assert_eq!(row_value(&rows, "Adapter 1 Vendor ID"), "0x1234");
        assert_eq!(row_value(&rows, "Adapter 2 Device ID"), "0x00AB");
    }

    #[test]
    fn layout_fits_wide_and_narrow_widths_without_overlap() {
        for width in [760.0_f32, 360.0, 220.0] {
            let measured = layout_for(width, 16);
            assert!(measured.header.right <= width + 1e-3);
            assert!(measured.details.card.right <= width + 1e-3);
            assert!(measured.details.card.top >= measured.header.bottom);
            assert_eq!(measured.details.rows.len(), 16);
            let mut previous_bottom = measured.details.title.bottom;
            for row in &measured.details.rows {
                assert!(row.top >= previous_bottom);
                assert!(row.right <= width + 1e-3);
                previous_bottom = row.bottom;
            }
            assert!(measured.content_height > measured.details.card.bottom);
        }
        let empty = layout_for(320.0, 0);
        assert!(empty.details.message.is_some());
        assert!(empty.content_height > empty.details.card.bottom);
        assert!(DISCRETE_UNAVAILABLE.contains("No discrete"));
    }
}
