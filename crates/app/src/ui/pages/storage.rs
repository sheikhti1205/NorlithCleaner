//! Storage page: activity summary, disk-activity chart, per-drive utilization,
//! drive capacity and honest SMART health rows.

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
    draw_metric_card_entrance, draw_page_heading, grid_layout, metric_entry, page_header_layout,
    screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page, tweened_entry_text,
    tweened_percent_fraction, tweened_ratio_fraction, unavailable_message, BarListRow,
    ChartControlsLayout, ChartResizeLayout, CompositionLayout, GridLayout, HitRegion, PageContext,
    PageOutput, BOTTOM_PADDING, SECTION_GAP, SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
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
    pub resize: ChartResizeLayout,
    pub drives: CompositionLayout,
    pub capacity: CompositionLayout,
    pub health: CompositionLayout,
    pub content_height: f32,
}

/// Lays out the Storage page for a content width, drive count and chart height.
pub fn layout_for(width: f32, drive_count: usize, chart_height: f32) -> StorageLayout {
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
        resize,
        drives,
        capacity,
        health,
        content_height,
    }
}

fn previous_drive<'a>(
    drives: &'a [crate::sampler::telemetry::DriveReading],
    letter: &str,
) -> Option<&'a crate::sampler::telemetry::DriveReading> {
    drives.iter().find(|item| item.letter == letter)
}

/// Per-disk utilization rows: one row per physical disk when Windows reports
/// physical disks, otherwise one row per logical drive.
pub fn drive_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let storage = &context.telemetry.storage;
    if !storage.physical_disks.is_empty() {
        let previous_disks = context
            .previous_telemetry
            .map(|bundle| bundle.storage.physical_disks.as_slice())
            .unwrap_or(&[]);
        return storage
            .physical_disks
            .iter()
            .map(|disk| {
                let previous = previous_disks
                    .iter()
                    .find(|item| item.disk_number == disk.disk_number);
                let previous_utilization = previous.map(|item| &item.utilization);
                let model = if disk.model.trim().is_empty() {
                    disk.bus_type.clone()
                } else if disk.bus_type.trim().is_empty() {
                    disk.model.clone()
                } else {
                    format!("{} {}", disk.model, disk.bus_type)
                };
                let label = if disk.volumes.is_empty() {
                    format!("Disk {} · {}", disk.disk_number, model.trim())
                } else {
                    format!(
                        "Disk {} · {} · {}",
                        disk.disk_number,
                        model.trim(),
                        disk.volumes.join(", ")
                    )
                };
                BarListRow {
                    label,
                    value: tweened_entry_text(context, &disk.utilization, previous_utilization),
                    fraction: tweened_percent_fraction(
                        context,
                        &disk.utilization,
                        previous_utilization,
                    ),
                }
            })
            .collect();
    }
    let previous_drives = context
        .previous_telemetry
        .map(|bundle| bundle.storage.drives.as_slice())
        .unwrap_or(&[]);
    storage
        .drives
        .iter()
        .map(|drive| {
            let previous = previous_drive(previous_drives, &drive.letter);
            let previous_utilization = previous.map(|item| &item.utilization);
            BarListRow {
                label: format!("{} ({})", drive.letter, drive.kind.label()),
                value: tweened_entry_text(context, &drive.utilization, previous_utilization),
                fraction: tweened_percent_fraction(
                    context,
                    &drive.utilization,
                    previous_utilization,
                ),
            }
        })
        .collect()
}

/// Summary-drive capacity rows, empty when no drives are reported.
pub fn capacity_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let storage = &context.telemetry.storage;
    if storage.drives.is_empty() {
        return Vec::new();
    }
    let previous_storage = context.previous_telemetry.map(|bundle| &bundle.storage);
    let previous_total = previous_storage.map(|section| &section.total);
    let previous_used = previous_storage.map(|section| &section.used);
    let previous_free = previous_storage.map(|section| &section.free);
    let total_fraction = if storage.total.is_available() {
        1.0
    } else {
        0.0
    };
    vec![
        BarListRow {
            label: "Total".to_string(),
            value: tweened_entry_text(context, &storage.total, previous_total),
            fraction: total_fraction,
        },
        BarListRow {
            label: "Used".to_string(),
            value: tweened_entry_text(context, &storage.used, previous_used),
            fraction: tweened_ratio_fraction(
                context,
                &storage.used,
                &storage.total,
                previous_used,
                previous_total,
            ),
        },
        BarListRow {
            label: "Free".to_string(),
            value: tweened_entry_text(context, &storage.free, previous_free),
            fraction: tweened_ratio_fraction(
                context,
                &storage.free,
                &storage.total,
                previous_free,
                previous_total,
            ),
        },
    ]
}

/// Per-disk SMART health and temperature rows, unavailable when unverified.
/// Shows one pair of rows per physical disk, not per logical drive.
pub fn health_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let storage = &context.telemetry.storage;
    if !storage.physical_disks.is_empty() {
        let previous_disks = context
            .previous_telemetry
            .map(|bundle| bundle.storage.physical_disks.as_slice())
            .unwrap_or(&[]);
        let mut rows = Vec::with_capacity(storage.physical_disks.len() * 2);
        for disk in &storage.physical_disks {
            let previous = previous_disks
                .iter()
                .find(|item| item.disk_number == disk.disk_number);
            let previous_health = previous.map(|item| &item.smart_health);
            let previous_temperature = previous.map(|item| &item.smart_temperature);
            rows.push(BarListRow {
                label: format!("Disk {} SMART health", disk.disk_number),
                value: tweened_entry_text(context, &disk.smart_health, previous_health),
                fraction: tweened_percent_fraction(context, &disk.smart_health, previous_health),
            });
            rows.push(BarListRow {
                label: format!("Disk {} SMART temperature", disk.disk_number),
                value: tweened_entry_text(context, &disk.smart_temperature, previous_temperature),
                fraction: 0.0,
            });
        }
        return rows;
    }
    let previous_drives = context
        .previous_telemetry
        .map(|bundle| bundle.storage.drives.as_slice())
        .unwrap_or(&[]);
    let mut rows = Vec::with_capacity(storage.drives.len() * 2);
    for drive in &storage.drives {
        let previous = previous_drive(previous_drives, &drive.letter);
        let previous_health = previous.map(|item| &item.smart_health);
        let previous_temperature = previous.map(|item| &item.smart_temperature);
        rows.push(BarListRow {
            label: format!("{} SMART health", drive.letter),
            value: tweened_entry_text(context, &drive.smart_health, previous_health),
            fraction: tweened_percent_fraction(context, &drive.smart_health, previous_health),
        });
        rows.push(BarListRow {
            label: format!("{} SMART temperature", drive.letter),
            value: tweened_entry_text(context, &drive.smart_temperature, previous_temperature),
            fraction: 0.0,
        });
    }
    rows
}

/// Measures the Storage page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> StorageLayout {
    let storage = &context.telemetry.storage;
    let disk_count = if storage.physical_disks.is_empty() {
        storage.drives.len()
    } else {
        storage.physical_disks.len()
    };
    layout_for(context.content_width, disk_count, context.chart_height())
}

/// Interactive regions returned by the Storage page.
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

    let metrics = timeline_metrics_for_page(Page::Storage).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Disk"];
    let colors = [SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::DISK_ACTIVITY)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live disk activity reading is available.");
    let input = ChartInput {
        title: "Disk activity",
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

    let drives_reason = storage.drives_unavailable_reason.as_deref();
    let empty_reason = drives_reason.or_else(|| storage.total.reason());
    let drive_message = unavailable_message(drives_reason, "No drive readings.");
    draw_bar_list_card(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.drives,
        "Physical disks",
        &drive_rows(context),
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
        &capacity_rows(context),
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
        &health_rows(context),
        &health_message,
        empty_reason.is_some(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_reaches_health_rows_after_drive_and_capacity_cards() {
        let layout = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert_eq!(layout.drives.rows.len(), 2);
        assert_eq!(layout.capacity.rows.len(), CAPACITY_ROWS);
        assert_eq!(layout.health.rows.len(), 4);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.drives.card.top >= layout.resize.bounds.bottom);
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
        let layout = layout_for(720.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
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
        let layout = layout_for(220.0, 1, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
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

    #[test]
    fn previous_drive_matches_by_letter_without_index_fallback() {
        let entry = |value: f64| MetricEntry {
            value: norlith_core::metrics::MetricValue::new(
                norlith_core::metrics::MetricId("storage.drive"),
                value,
                MetricUnit::Percent,
                norlith_core::metrics::Provenance::Live,
            ),
            captured_at: 100,
            stale: false,
            error: None,
        };
        let drive = |letter: &str, value: f64| crate::sampler::telemetry::DriveReading {
            letter: letter.to_string(),
            kind: crate::sampler::telemetry::DriveKind::Fixed,
            total: entry(100.0),
            used: entry(50.0),
            free: entry(50.0),
            utilization: entry(value),
            smart_health: entry(100.0),
            smart_temperature: entry(40.0),
        };
        let drives = [drive("D:", 10.0), drive("E:", 20.0)];
        let matched = previous_drive(&drives, "E:").expect("matched");
        assert_eq!(matched.utilization.value.value, 20.0);
        assert!(previous_drive(&drives, "F:").is_none());
    }
}
