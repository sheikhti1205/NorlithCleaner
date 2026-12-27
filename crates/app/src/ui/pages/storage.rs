//! Storage page: activity summary, disk/drive cards and disk-activity history.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{self, ChartInput, SeriesColor};
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas, TextAlign};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    control_hits, draw_card_title, draw_chart_card, draw_page_heading, metric_entry,
    page_header_layout, screen_rect, timeline_chart_for_metrics, timeline_metrics_for_page,
    tweened_entry_text, unavailable_message, ChartControlsLayout, ChartResizeLayout, HitRegion,
    PageContext, PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const CARD_PADDING: f32 = SPACE_4;
const TITLE_HEIGHT: f32 = 24.0;
const SUMMARY_LABEL_HEIGHT: f32 = 16.0;
const SUMMARY_VALUE_HEIGHT: f32 = 30.0;
const SUMMARY_STACK_WIDTH: f32 = 340.0;
const SUMMARY_COLUMN_GAP: f32 = SPACE_3;
const DRIVE_ROW_HEIGHT: f32 = 58.0;
const DRIVE_ROW_GAP: f32 = SPACE_1;
const DRIVE_MESSAGE_HEIGHT: f32 = 44.0;

/// Geometry of the Storage now activity panel.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageNowLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub panel: D2D_RECT_F,
    pub busy_label: D2D_RECT_F,
    pub busy_value: D2D_RECT_F,
    pub read_label: D2D_RECT_F,
    pub read_value: D2D_RECT_F,
    pub write_label: D2D_RECT_F,
    pub write_value: D2D_RECT_F,
    pub height: f32,
}

/// Geometry of the disk/drive card.
#[derive(Clone, Debug, PartialEq)]
pub struct DrivesLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measured content-space geometry of the Storage page.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageLayout {
    pub header: D2D_RECT_F,
    pub now: StorageNowLayout,
    pub drives: DrivesLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub content_height: f32,
}

fn now_layout(width: f32, top: f32) -> StorageNowLayout {
    let width = width.max(0.0);
    let inner_left = CARD_PADDING.min(width * 0.5);
    let inner_right = (width - CARD_PADDING).max(inner_left);
    let inner_width = inner_right - inner_left;
    let title = rect(
        inner_left,
        top + CARD_PADDING,
        inner_right,
        top + CARD_PADDING + TITLE_HEIGHT,
    );
    let updated = title;
    let mut y = title.bottom + SPACE_3;
    let panel_top = y;
    let pad = SPACE_3;
    let content_left = inner_left + pad;
    let content_right = (inner_right - pad).max(content_left);
    let content_width = content_right - content_left;
    let stacked = content_width < SUMMARY_STACK_WIDTH;
    let mut cursor = panel_top + pad;
    let (busy_label, busy_value, read_label, read_value, write_label, write_value);
    if stacked {
        busy_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        busy_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT + SPACE_2;
        read_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        read_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT + SPACE_2;
        write_label = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        write_value = rect(
            content_left,
            cursor,
            content_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    } else {
        let column_width = ((content_width - SUMMARY_COLUMN_GAP * 2.0) / 3.0).max(0.0);
        let first_right = content_left + column_width;
        let second_left = first_right + SUMMARY_COLUMN_GAP;
        let second_right = second_left + column_width;
        let third_left = second_right + SUMMARY_COLUMN_GAP;
        busy_label = rect(
            content_left,
            cursor,
            first_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        read_label = rect(
            second_left,
            cursor,
            second_right,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        write_label = rect(
            third_left,
            cursor,
            third_left + column_width,
            cursor + SUMMARY_LABEL_HEIGHT,
        );
        cursor += SUMMARY_LABEL_HEIGHT + 2.0;
        busy_value = rect(
            content_left,
            cursor,
            first_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        read_value = rect(
            second_left,
            cursor,
            second_right,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        write_value = rect(
            third_left,
            cursor,
            third_left + column_width,
            cursor + SUMMARY_VALUE_HEIGHT,
        );
        cursor += SUMMARY_VALUE_HEIGHT;
    }
    let panel = rect(inner_left, panel_top, inner_right, cursor + pad);
    let bottom = panel.bottom + CARD_PADDING;
    StorageNowLayout {
        card: rect(0.0, top, width, bottom),
        title,
        updated,
        panel,
        busy_label,
        busy_value,
        read_label,
        read_value,
        write_label,
        write_value,
        height: bottom - top,
    }
}

fn drives_layout(width: f32, top: f32, row_count: usize) -> DrivesLayout {
    let width = width.max(0.0);
    let inner_left = CARD_PADDING.min(width * 0.5);
    let inner_right = (width - CARD_PADDING).max(inner_left);
    let title = rect(
        inner_left,
        top + CARD_PADDING,
        inner_right,
        top + CARD_PADDING + TITLE_HEIGHT,
    );
    let mut y = title.bottom + SPACE_2;
    let mut rows = Vec::new();
    let message;
    if row_count > 0 {
        message = None;
        for index in 0..row_count {
            let row_top = y + index as f32 * (DRIVE_ROW_HEIGHT + DRIVE_ROW_GAP);
            rows.push(rect(
                inner_left,
                row_top,
                inner_right,
                row_top + DRIVE_ROW_HEIGHT,
            ));
        }
        y += row_count as f32 * DRIVE_ROW_HEIGHT
            + (row_count.saturating_sub(1)) as f32 * DRIVE_ROW_GAP;
    } else {
        message = Some(rect(inner_left, y, inner_right, y + DRIVE_MESSAGE_HEIGHT));
        y += DRIVE_MESSAGE_HEIGHT;
    }
    let bottom = y + CARD_PADDING;
    DrivesLayout {
        card: rect(0.0, top, width, bottom),
        title,
        rows,
        message,
        height: bottom - top,
    }
}

/// Lays out the Storage page for a content width, drive count and chart height.
pub fn layout_for(width: f32, drive_count: usize, chart_height: f32) -> StorageLayout {
    let width = width.max(0.0);
    let chart_height = clamped_chart_height(chart_height);
    let header = page_header_layout(width);
    let now = now_layout(width, header.bottom + SECTION_GAP);
    let drives = drives_layout(width, now.card.bottom + SECTION_GAP, drive_count);
    let mut y = drives.card.bottom + SECTION_GAP;
    let controls = chart_controls_layout(width, y);
    y += controls.height + SPACE_2;
    let chart = rect(0.0, y, width, y + chart_height);
    let resize = chart_resize_layout(width, chart.bottom);
    let content_height = resize.bounds.bottom + BOTTOM_PADDING;
    StorageLayout {
        header,
        now,
        drives,
        controls,
        chart,
        resize,
        content_height,
    }
}

fn previous_drive<'a>(
    drives: &'a [crate::sampler::telemetry::DriveReading],
    letter: &str,
) -> Option<&'a crate::sampler::telemetry::DriveReading> {
    drives.iter().find(|item| item.letter == letter)
}

struct DriveRowContent {
    title: String,
    detail: String,
    right_top: String,
    right_bottom: String,
}

fn availability_text(entry: &MetricEntry, missing: &str) -> String {
    if entry.is_available() && entry.value.value.is_finite() {
        entry.value.display_value()
    } else {
        missing.to_string()
    }
}

fn drive_health_text(entry: &MetricEntry) -> String {
    if entry.is_available() && entry.value.value.is_finite() {
        format!("Health {}", entry.value.display_value())
    } else {
        "Health not reported".to_string()
    }
}

fn drive_temperature_text(entry: &MetricEntry) -> String {
    if entry.is_available() && entry.value.value.is_finite() {
        format!("{} °C", entry.value.display_value())
    } else {
        "Temperature not reported".to_string()
    }
}

fn drive_capacity_detail(drive: &crate::sampler::telemetry::DriveReading) -> String {
    if drive.free.is_available() && drive.total.is_available() {
        let mut text = format!(
            "{} free of {}",
            drive.free.value.display_value(),
            drive.total.value.display_value()
        );
        if drive.used.is_available() {
            let total = drive.total.value.value;
            let used = drive.used.value.value;
            if total.is_finite() && total > 0.0 && used.is_finite() {
                let percent = ((used / total) * 100.0).round() as u64;
                text.push_str(&format!(" · {percent}% used"));
            }
        }
        text
    } else if drive.free.is_available() {
        format!("{} free", drive.free.value.display_value())
    } else {
        "Space not reported".to_string()
    }
}

fn physical_disk_detail(
    context: &PageContext<'_>,
    disk: &crate::sampler::telemetry::PhysicalDiskReading,
) -> String {
    let storage = &context.telemetry.storage;
    if disk.volumes.is_empty() {
        return "No drive letter reported".to_string();
    }
    let mut parts = Vec::new();
    for letter in &disk.volumes {
        let trimmed = letter.trim();
        if let Some(drive) = storage
            .drives
            .iter()
            .find(|drive| drive.letter.eq_ignore_ascii_case(trimmed))
        {
            parts.push(format!("{trimmed} {}", drive_capacity_detail(drive)));
        } else {
            parts.push(format!("{trimmed} space not reported"));
        }
    }
    parts.join(" · ")
}

/// Human-readable rows for physical disks, or logical drives when physical disk
/// data is unavailable.
pub fn drive_display_rows(context: &PageContext<'_>) -> Vec<DriveRowContent> {
    let storage = &context.telemetry.storage;
    let previous_disks = context
        .previous_telemetry
        .map(|bundle| bundle.storage.physical_disks.as_slice())
        .unwrap_or(&[]);
    if !storage.physical_disks.is_empty() {
        return storage
            .physical_disks
            .iter()
            .map(|disk| {
                let previous = previous_disks
                    .iter()
                    .find(|item| item.disk_number == disk.disk_number);
                let model = if disk.model.trim().is_empty() {
                    disk.bus_type.trim().to_string()
                } else if disk.bus_type.trim().is_empty() {
                    disk.model.trim().to_string()
                } else {
                    format!("{} ({})", disk.model.trim(), disk.bus_type.trim())
                };
                let title = if model.is_empty() {
                    format!("Disk {}", disk.disk_number)
                } else {
                    format!("Disk {} · {}", disk.disk_number, model)
                };
                DriveRowContent {
                    title,
                    detail: physical_disk_detail(context, disk),
                    right_top: format!(
                        "{} · {}",
                        drive_health_text(&disk.smart_health),
                        drive_temperature_text(&disk.smart_temperature)
                    ),
                    right_bottom: format!(
                        "Busy {}",
                        availability_text(&disk.utilization, "No reading")
                    ),
                }
                .with_previous_busy(
                    context,
                    &disk.utilization,
                    previous.map(|d| &d.utilization),
                )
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
            DriveRowContent {
                title: format!("{} ({})", drive.letter, drive.kind.label()),
                detail: drive_capacity_detail(drive),
                right_top: format!(
                    "{} · {}",
                    drive_health_text(&drive.smart_health),
                    drive_temperature_text(&drive.smart_temperature)
                ),
                right_bottom: format!(
                    "Busy {}",
                    availability_text(&drive.utilization, "No reading")
                ),
            }
            .with_previous_busy(
                context,
                &drive.utilization,
                previous.map(|d| &d.utilization),
            )
        })
        .collect()
}

impl DriveRowContent {
    fn with_previous_busy(
        mut self,
        context: &PageContext<'_>,
        entry: &MetricEntry,
        previous: Option<&MetricEntry>,
    ) -> Self {
        if entry.is_available() && entry.value.value.is_finite() {
            self.right_bottom = format!("Busy {}", tweened_entry_text(context, entry, previous));
        }
        self
    }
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

fn format_updated(context: &PageContext<'_>) -> String {
    let captured = context.telemetry.captured_at.max(0) as u64;
    let full = crate::clock::local_timestamp_ms(captured.saturating_mul(1_000));
    let time = full.split_whitespace().nth(1).unwrap_or(full.as_str());
    format!("Updated {time}")
}

fn draw_now_panel(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &StorageNowLayout) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Storage, title, "Storage now");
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
    let panel = screen_rect(context.viewport, layout.panel, context.scroll_offset);
    canvas.inset_panel(panel, RADIUS_CONTROL);
    let storage = &context.telemetry.storage;
    let previous = context.previous_telemetry.map(|bundle| &bundle.storage);
    let draw_entry = |label_world: D2D_RECT_F,
                      value_world: D2D_RECT_F,
                      label: &str,
                      entry: &MetricEntry,
                      previous_entry: Option<&MetricEntry>| {
        let label_bounds = screen_rect(context.viewport, label_world, context.scroll_offset);
        if width(label_bounds) > 0.0 && height(label_bounds) > 0.0 {
            let fitted = charts::fit_text(label, width(label_bounds), TYPE_SMALL);
            let _ = canvas.text(
                &fitted,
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
            let text = if entry.is_available() && entry.value.value.is_finite() {
                tweened_entry_text(context, entry, previous_entry)
            } else {
                "No reading".to_string()
            };
            let fitted = charts::fit_text(&text, width(value_bounds), TYPE_HEADING);
            let _ = canvas.text(
                &fitted,
                value_bounds,
                TYPE_HEADING,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Leading,
                true,
                brush_ref(if entry.is_available() {
                    &canvas.brushes.ink
                } else {
                    &canvas.brushes.muted
                }),
            );
        }
    };
    draw_entry(
        layout.busy_label,
        layout.busy_value,
        "Busy now",
        &storage.activity,
        previous.map(|s| &s.activity),
    );
    draw_entry(
        layout.read_label,
        layout.read_value,
        "Reading",
        &storage.read,
        previous.map(|s| &s.read),
    );
    draw_entry(
        layout.write_label,
        layout.write_value,
        "Writing",
        &storage.write,
        previous.map(|s| &s.write),
    );
}

fn draw_drives_panel(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &DrivesLayout) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(canvas, Icon::Storage, title, "Drives");
    let storage = &context.telemetry.storage;
    let rows = drive_display_rows(context);
    if rows.is_empty() {
        if let Some(message) = layout.message {
            let bounds = screen_rect(context.viewport, message, context.scroll_offset);
            if width(bounds) > 0.0 && height(bounds) > 0.0 {
                canvas.nested_row(bounds, false, false);
                let inner = rect(
                    bounds.left + SPACE_3,
                    bounds.top,
                    (bounds.right - SPACE_3).max(bounds.left + SPACE_3),
                    bounds.bottom,
                );
                let text = unavailable_message(
                    storage.drives_unavailable_reason.as_deref(),
                    "No drives were reported.",
                );
                let fitted = charts::fit_text(&text, width(inner), TYPE_SMALL);
                let _ = canvas.text(
                    &fitted,
                    inner,
                    TYPE_SMALL,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Leading,
                    true,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
        return;
    }
    for (row, content) in layout.rows.iter().zip(rows.iter()) {
        let bounds = screen_rect(context.viewport, *row, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            continue;
        }
        canvas.nested_row(bounds, false, false);
        let inner = rect(
            bounds.left + SPACE_3,
            bounds.top,
            (bounds.right - SPACE_3).max(bounds.left + SPACE_3),
            bounds.bottom,
        );
        let right_width = (width(inner) * 0.42).clamp(110.0, 250.0).min(width(inner));
        let left_right = (inner.right - right_width - SPACE_2).max(inner.left);
        let left_bounds = rect(inner.left, inner.top, left_right, inner.bottom);
        let right_bounds = rect(
            inner.right - right_width,
            inner.top,
            inner.right,
            inner.bottom,
        );
        let first_top = inner.top + ((height(inner) - 34.0) * 0.5).max(0.0);
        let second_top = (first_top + 18.0).min((inner.bottom - 16.0).max(inner.top));
        let draw_line =
            |text: &str,
             bounds: D2D_RECT_F,
             weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
             align: TextAlign,
             brush: &windows::Win32::Graphics::Direct2D::ID2D1Brush| {
                let fitted = charts::fit_text(text, width(bounds), TYPE_SMALL);
                let _ = canvas.text(&fitted, bounds, TYPE_SMALL, weight, align, true, brush);
            };
        let left_top = rect(
            left_bounds.left,
            first_top,
            left_bounds.right,
            (first_top + 16.0).min(inner.bottom),
        );
        let left_bottom = rect(
            left_bounds.left,
            second_top,
            left_bounds.right,
            (second_top + 16.0).min(inner.bottom),
        );
        let right_top = rect(
            right_bounds.left,
            first_top,
            right_bounds.right,
            (first_top + 16.0).min(inner.bottom),
        );
        let right_bottom = rect(
            right_bounds.left,
            second_top,
            right_bounds.right,
            (second_top + 16.0).min(inner.bottom),
        );
        draw_line(
            &content.title,
            left_top,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            brush_ref(&canvas.brushes.ink),
        );
        draw_line(
            &content.detail,
            left_bottom,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            brush_ref(&canvas.brushes.muted),
        );
        draw_line(
            &content.right_top,
            right_top,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Trailing,
            brush_ref(&canvas.brushes.muted),
        );
        draw_line(
            &content.right_bottom,
            right_bottom,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Trailing,
            brush_ref(&canvas.brushes.ink),
        );
    }
}

/// Paints the Storage page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    draw_now_panel(canvas, context, &measured.now);
    draw_drives_panel(canvas, context, &measured.drives);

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
        2,
        &measured.controls,
        measured.chart,
        &input,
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
    fn layout_puts_drives_before_activity_chart_and_keeps_rows_inside_card() {
        let layout = layout_for(720.0, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.panel.top >= layout.now.card.top);
        assert!(layout.now.panel.bottom <= layout.now.card.bottom);
        assert!(layout.drives.card.top >= layout.now.card.bottom);
        assert_eq!(layout.drives.rows.len(), 2);
        assert!(layout.drives.title.top >= layout.drives.card.top);
        let last = layout.drives.rows.last().expect("drive row");
        assert!(last.bottom <= layout.drives.card.bottom);
        assert!(layout.controls.range.top >= layout.drives.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.resize.bounds.top >= layout.chart.bottom);
        assert!(layout.content_height >= layout.resize.bounds.bottom);
    }

    #[test]
    fn layout_keeps_honest_message_when_drives_are_missing() {
        let layout = layout_for(720.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.drives.rows.is_empty());
        let message = layout.drives.message.expect("drive message");
        assert!(message.top >= layout.now.card.bottom);
        assert!(message.bottom <= layout.drives.card.bottom);
        assert!(layout.controls.range.top >= layout.drives.card.bottom);
        assert!(layout.content_height > layout.chart.bottom);
    }

    #[test]
    fn narrow_layout_stacks_activity_columns_and_controls() {
        let layout = layout_for(220.0, 1, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.card.left >= 0.0);
        assert!(layout.now.card.right <= 220.0 + 1e-3);
        assert!(layout.now.busy_label.bottom <= layout.now.busy_value.top + 1e-3);
        assert!(layout.now.read_label.top >= layout.now.busy_value.bottom - 1e-3);
        assert!(layout.drives.rows[0].right <= 220.0 + 1e-3);
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.content_height > layout.chart.bottom);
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
