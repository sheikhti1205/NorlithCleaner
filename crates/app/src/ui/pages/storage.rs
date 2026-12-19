//! Storage page: activity summary, disk-activity chart, per-drive utilization,
//! drive capacity and honest SMART health rows.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, MetricEntry, StorageSection};
use crate::ui::charts::{ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, composition_layout, control_hits, draw_bar_list_card, draw_chart_card,
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    ratio_fraction, row_value, screen_rect, series_for_metric, unavailable_message, BarListRow,
    ChartControlsLayout, CompositionLayout, GridLayout, HitRegion, PageContext, PageOutput,
    BOTTOM_PADDING, CHART_CARD_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;
const CAPACITY_ROWS: usize = 3;

/// Measured content-space geometry of the Storage page.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub drives: CompositionLayout,
    pub capacity: CompositionLayout,
    pub health: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the Storage page for a content width and drive count.
pub fn layout_for(width: f32, drive_count: usize) -> StorageLayout {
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
    let drives = composition_layout(width, y, drive_count);
    y = drives.card.bottom + SECTION_GAP;
    let capacity = composition_layout(width, y, if drive_count > 0 { CAPACITY_ROWS } else { 0 });
    y = capacity.card.bottom + SECTION_GAP;
    let health = composition_layout(width, y, drive_count * 2);
    let content_height = health.card.bottom + BOTTOM_PADDING;
    StorageLayout {
        header,
        summary,
        controls,
        chart,
        drives,
        capacity,
        health,
        content_height,
    }
}

/// Per-drive utilization rows derived from the live storage entries.
pub fn drive_rows(storage: &StorageSection) -> Vec<BarListRow> {
    storage
        .drives
        .iter()
        .map(|drive| {
            let fraction = if drive.utilization.is_available() {
                (drive.utilization.value.value / 100.0).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            BarListRow {
                label: format!("{} ({})", drive.letter, drive.kind.label()),
                value: row_value(&drive.utilization),
                fraction,
            }
        })
        .collect()
}

/// Summary-drive capacity rows, empty when no drives are reported.
pub fn capacity_rows(storage: &StorageSection) -> Vec<BarListRow> {
    if storage.drives.is_empty() {
        return Vec::new();
    }
    let total_fraction = if storage.total.is_available() {
        1.0
    } else {
        0.0
    };
    vec![
        BarListRow {
            label: "Total".to_string(),
            value: row_value(&storage.total),
            fraction: total_fraction,
        },
        BarListRow {
            label: "Used".to_string(),
            value: row_value(&storage.used),
            fraction: ratio_fraction(&storage.used, &storage.total),
        },
        BarListRow {
            label: "Free".to_string(),
            value: row_value(&storage.free),
            fraction: ratio_fraction(&storage.free, &storage.total),
        },
    ]
}

/// Per-drive SMART health and temperature rows, unavailable when unverified.
pub fn health_rows(storage: &StorageSection) -> Vec<BarListRow> {
    let mut rows = Vec::with_capacity(storage.drives.len() * 2);
    for drive in &storage.drives {
        let health_fraction = if drive.smart_health.is_available() {
            (drive.smart_health.value.value / 100.0).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        rows.push(BarListRow {
            label: format!("{} SMART health", drive.letter),
            value: row_value(&drive.smart_health),
            fraction: health_fraction,
        });
        rows.push(BarListRow {
            label: format!("{} SMART temperature", drive.letter),
            value: row_value(&drive.smart_temperature),
            fraction: 0.0,
        });
    }
    rows
}

/// Measures the Storage page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> StorageLayout {
    layout_for(
        context.content_width,
        context.telemetry.storage.drives.len(),
    )
}

/// Interactive regions returned by the Storage page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &layout(context).controls,
    )
}

/// Paints the Storage page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let storage = &context.telemetry.storage;

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("Disk activity", &storage.activity),
        ("Read", &storage.read),
        ("Write", &storage.write),
        ("Drive used", &storage.utilization),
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

    let series = [series_for_metric(
        context,
        ids::DISK_ACTIVITY,
        MetricUnit::Percent,
        31,
    )];
    let labels = ["Disk"];
    let colors = [SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::DISK_ACTIVITY)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live disk activity reading is available.");
    let input = ChartInput {
        title: "Disk activity",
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
    draw_chart_card(
        canvas,
        context,
        SUMMARY_CARDS,
        &measured.controls,
        measured.chart,
        &input,
    );

    let drives_reason = storage.drives_unavailable_reason.as_deref();
    let empty_reason = drives_reason.or_else(|| storage.total.reason());
    let drive_message = unavailable_message(drives_reason, "No drive readings.");
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.drives,
        "Drives",
        &drive_rows(storage),
        &drive_message,
        drives_reason.is_some(),
    );
    let capacity_message = unavailable_message(empty_reason, "No drive capacity readings.");
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 2,
        &measured.capacity,
        "Drive capacity",
        &capacity_rows(storage),
        &capacity_message,
        empty_reason.is_some(),
    );
    let health_message = unavailable_message(empty_reason, "No drive health readings.");
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 3,
        &measured.health,
        "Drive health",
        &health_rows(storage),
        &health_message,
        empty_reason.is_some(),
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
    fn layout_reaches_health_rows_after_drive_and_capacity_cards() {
        let layout = layout_for(720.0, 2);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.drives.rows.len(), 2);
        assert_eq!(layout.capacity.rows.len(), CAPACITY_ROWS);
        assert_eq!(layout.health.rows.len(), 4);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.drives.card.top > layout.chart.bottom);
        assert!(layout.capacity.card.top > layout.drives.card.bottom);
        assert!(layout.health.card.top > layout.capacity.card.bottom);
        assert!(layout.content_height > layout.health.card.bottom);
        let last = layout.health.rows.last().expect("health row");
        assert!(last.bottom <= layout.health.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_keeps_honest_messages_when_drives_are_missing() {
        let layout = layout_for(720.0, 0);
        let drives_message = layout.drives.message.expect("drive message");
        let capacity_message = layout.capacity.message.expect("capacity message");
        let health_message = layout.health.message.expect("health message");
        assert!(drives_message.top >= layout.chart.bottom);
        assert!(capacity_message.top >= layout.drives.card.bottom);
        assert!(health_message.top >= layout.capacity.card.bottom);
        assert!(layout.content_height > layout.health.card.bottom);
    }

    #[test]
    fn narrow_layout_wraps_summary_cards_and_stacks_controls() {
        let layout = layout_for(220.0, 1);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.0 + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert_eq!(layout.health.rows.len(), 2);
        assert!(layout.content_height > layout.health.card.bottom);
    }
}
