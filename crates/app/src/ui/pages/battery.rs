//! Battery page: current charge/status panel, charge chart and honest detail
//! rows for estimate, capacity and health.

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
    tweened_entry_text, BarListRow, ChartControlsLayout, ChartResizeLayout, HitRegion, PageContext,
    PageOutput, BOTTOM_PADDING, SECTION_GAP,
};

const NOW_PANEL_HEIGHT: f32 = 112.0;
const DETAIL_ROW_HEIGHT: f32 = 44.0;
const DETAIL_ROW_GAP: f32 = SPACE_1;
const DETAIL_MESSAGE_HEIGHT: f32 = 44.0;

/// Geometry of the single Battery now panel.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryNowLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub panel: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub status: D2D_RECT_F,
    pub remaining: D2D_RECT_F,
    pub value: D2D_RECT_F,
    pub meter: D2D_RECT_F,
    pub height: f32,
}

/// Geometry of the Battery details card.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryDetailsLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub rows: Vec<D2D_RECT_F>,
    pub message: Option<D2D_RECT_F>,
    pub height: f32,
}

/// Measured content-space geometry of the Battery page.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryLayout {
    pub header: D2D_RECT_F,
    pub now: BatteryNowLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub details: BatteryDetailsLayout,
    pub content_height: f32,
}

fn now_layout(width: f32, top: f32) -> BatteryNowLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4.min(width * 0.5);
    let inner_right = (width - SPACE_4).max(inner_left);
    let title = rect(inner_left, top + SPACE_4, inner_right, top + SPACE_4 + 24.0);
    let updated = title;
    let panel = rect(
        inner_left,
        title.bottom + SPACE_2,
        inner_right,
        title.bottom + SPACE_2 + NOW_PANEL_HEIGHT,
    );
    let pad = SPACE_3;
    let inner = rect(
        panel.left + pad,
        panel.top + pad,
        (panel.right - pad).max(panel.left + pad),
        (panel.bottom - pad).max(panel.top + pad),
    );
    let inner_width = crate::ui::widgets::width(inner);
    let value_width = (inner_width * 0.28).clamp(76.0, 140.0).min(inner_width);
    let left_right = (inner.right - value_width - SPACE_2).max(inner.left);
    let label = rect(inner.left, inner.top, left_right, inner.top + 16.0);
    let status = rect(
        inner.left,
        label.bottom + SPACE_1,
        left_right,
        (label.bottom + SPACE_1 + 18.0).min(inner.bottom),
    );
    let remaining = rect(
        inner.left,
        status.bottom + SPACE_1,
        left_right,
        (status.bottom + SPACE_1 + 16.0).min(inner.bottom),
    );
    let meter_top = remaining.bottom + SPACE_3;
    let meter = rect(
        inner.left,
        meter_top.min(inner.bottom),
        inner.right,
        (meter_top + 8.0).min(inner.bottom),
    );
    let value_top = inner.top + ((height(inner) - 40.0) * 0.5).max(0.0);
    let value = rect(
        inner.right - value_width,
        value_top,
        inner.right,
        (value_top + 40.0).min(inner.bottom),
    );
    let bottom = panel.bottom + SPACE_4;
    BatteryNowLayout {
        card: rect(0.0, top, width, bottom),
        title,
        updated,
        panel,
        label,
        status,
        remaining,
        value,
        meter,
        height: bottom - top,
    }
}

fn details_layout(width: f32, top: f32, row_count: usize) -> BatteryDetailsLayout {
    let width = width.max(0.0);
    let inner_left = SPACE_4.min(width * 0.5);
    let inner_right = (width - SPACE_4).max(inner_left);
    let title = rect(inner_left, top + SPACE_4, inner_right, top + SPACE_4 + 24.0);
    let mut y = title.bottom + SPACE_2;
    let mut rows = Vec::new();
    let message;
    if row_count > 0 {
        message = None;
        for index in 0..row_count {
            let row_top = y + index as f32 * (DETAIL_ROW_HEIGHT + DETAIL_ROW_GAP);
            rows.push(rect(
                inner_left,
                row_top,
                inner_right,
                row_top + DETAIL_ROW_HEIGHT,
            ));
        }
        y += row_count as f32 * DETAIL_ROW_HEIGHT
            + (row_count.saturating_sub(1)) as f32 * DETAIL_ROW_GAP;
    } else {
        message = Some(rect(inner_left, y, inner_right, y + DETAIL_MESSAGE_HEIGHT));
        y += DETAIL_MESSAGE_HEIGHT;
    }
    let bottom = y + SPACE_4;
    BatteryDetailsLayout {
        card: rect(0.0, top, width, bottom),
        title,
        rows,
        message,
        height: bottom - top,
    }
}

/// Lays out the Battery page for a content width, detail row count and chart height.
pub fn layout_for(width: f32, detail_count: usize, chart_height: f32) -> BatteryLayout {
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
    let details = details_layout(width, y, detail_count);
    let content_height = details.card.bottom + BOTTOM_PADDING;
    BatteryLayout {
        header,
        now,
        controls,
        chart,
        resize,
        details,
        content_height,
    }
}

/// Battery detail rows, naming unavailable and estimated fields honestly.
pub fn detail_rows(context: &PageContext<'_>) -> Vec<BarListRow> {
    let battery = &context.telemetry.battery;
    let previous_battery = context.previous_telemetry.map(|bundle| &bundle.battery);
    let prev = |pick: fn(&crate::sampler::telemetry::BatterySection) -> &MetricEntry| {
        previous_battery.map(pick)
    };
    vec![
        BarListRow {
            label: "Health".to_string(),
            value: tweened_entry_text(context, &battery.health, prev(|b| &b.health)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Power rate".to_string(),
            value: tweened_entry_text(context, &battery.rate, prev(|b| &b.rate)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Remaining (estimated)".to_string(),
            value: tweened_entry_text(context, &battery.remaining, prev(|b| &b.remaining)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Remaining (Windows)".to_string(),
            value: tweened_entry_text(
                context,
                &battery.remaining_reported,
                prev(|b| &b.remaining_reported),
            ),
            fraction: 0.0,
        },
        BarListRow {
            label: "Full charge capacity".to_string(),
            value: tweened_entry_text(context, &battery.full_capacity, prev(|b| &b.full_capacity)),
            fraction: 0.0,
        },
        BarListRow {
            label: "Design capacity".to_string(),
            value: tweened_entry_text(
                context,
                &battery.design_capacity,
                prev(|b| &b.design_capacity),
            ),
            fraction: 0.0,
        },
        BarListRow {
            label: "Cycle count".to_string(),
            value: tweened_entry_text(context, &battery.cycle_count, prev(|b| &b.cycle_count)),
            fraction: 0.0,
        },
    ]
}

fn battery_percent_text(entry: &MetricEntry) -> String {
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

fn battery_status_text(ac: &MetricEntry, charging: &MetricEntry) -> String {
    let ac_text = if ac.is_available() {
        ac.value.display_value()
    } else {
        String::new()
    };
    let charging_text = if charging.is_available() {
        charging.value.display_value()
    } else {
        String::new()
    };
    match (ac_text.is_empty(), charging_text.is_empty()) {
        (false, false) => format!("{ac_text} · {charging_text}"),
        (false, true) => ac_text,
        (true, false) => charging_text,
        (true, true) => "Battery status unavailable".to_string(),
    }
}

fn battery_remaining_text(remaining: &MetricEntry, reported: &MetricEntry) -> String {
    if remaining.is_available() && remaining.value.value.is_finite() {
        format!("Estimated remaining: {}", remaining.value.display_value())
    } else if reported.is_available() && reported.value.value.is_finite() {
        format!("Windows estimate: {}", reported.value.display_value())
    } else {
        "Time remaining unavailable".to_string()
    }
}

/// Measures the Battery page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> BatteryLayout {
    layout_for(
        context.content_width,
        detail_rows(context).len(),
        context.chart_height(),
    )
}

/// Interactive regions returned by the Battery page.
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

fn draw_now_panel(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &BatteryNowLayout) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let battery = &context.telemetry.battery;
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Battery, title, "Battery now");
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

    let draw_line = |world: D2D_RECT_F,
                     text: &str,
                     size: f32,
                     weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                     brush: &windows::Win32::Graphics::Direct2D::ID2D1Brush| {
        let bounds = screen_rect(context.viewport, world, context.scroll_offset);
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        let fitted = charts::fit_text(text, width(bounds), size);
        let _ = canvas.text(
            &fitted,
            bounds,
            size,
            weight,
            TextAlign::Leading,
            true,
            brush,
        );
    };
    draw_line(
        layout.label,
        "Charge",
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        brush_ref(&canvas.brushes.muted),
    );
    let status_text = battery_status_text(&battery.ac, &battery.charging);
    draw_line(
        layout.status,
        &status_text,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        brush_ref(&canvas.brushes.ink),
    );
    let remaining_text = battery_remaining_text(&battery.remaining, &battery.remaining_reported);
    draw_line(
        layout.remaining,
        &remaining_text,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        brush_ref(&canvas.brushes.muted),
    );
    let value_bounds = screen_rect(context.viewport, layout.value, context.scroll_offset);
    if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
        let value = battery_percent_text(&battery.percent);
        let live = battery.percent.is_available();
        let fitted = charts::fit_text(&value, width(value_bounds), TYPE_HEADING);
        let _ = canvas.text(
            &fitted,
            value_bounds,
            TYPE_HEADING,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Trailing,
            true,
            brush_ref(if live {
                &canvas.brushes.ink
            } else {
                &canvas.brushes.muted
            }),
        );
    }
    let meter_bounds = screen_rect(context.viewport, layout.meter, context.scroll_offset);
    if width(meter_bounds) > 0.0 && height(meter_bounds) > 0.0 {
        let radius = height(meter_bounds) * 0.5;
        canvas.fill_round(meter_bounds, radius, brush_ref(&canvas.brushes.track));
        if battery.percent.is_available() && battery.percent.value.value.is_finite() {
            let fraction = (battery.percent.value.value / 100.0).clamp(0.0, 1.0) as f32;
            if fraction > 0.0 {
                let filled = rect(
                    meter_bounds.left,
                    meter_bounds.top,
                    meter_bounds.left + width(meter_bounds) * fraction,
                    meter_bounds.bottom,
                );
                if width(filled) > 0.0 {
                    canvas.fill_round(filled, radius, brush_ref(&canvas.brushes.mint));
                }
            }
        }
    }
}

fn draw_details_card(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    layout: &BatteryDetailsLayout,
) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    draw_card_title(canvas, Icon::Battery, title, "Battery details");
    let rows = detail_rows(context);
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
                let fitted =
                    charts::fit_text("No battery detail readings.", width(inner), TYPE_SMALL);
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
        let value_width = (width(inner) * 0.42).clamp(64.0, 200.0).min(width(inner));
        let label_bounds = rect(
            inner.left,
            inner.top,
            (inner.right - value_width - SPACE_2).max(inner.left),
            inner.bottom,
        );
        let value_bounds = rect(
            inner.right - value_width,
            inner.top,
            inner.right,
            inner.bottom,
        );
        let text_top = inner.top + ((height(inner) - 16.0) * 0.5).max(0.0);
        let label_line = rect(
            label_bounds.left,
            text_top,
            label_bounds.right,
            (text_top + 16.0).min(inner.bottom),
        );
        let value_line = rect(
            value_bounds.left,
            text_top,
            value_bounds.right,
            (text_top + 16.0).min(inner.bottom),
        );
        let fitted_label = charts::fit_text(&content.label, width(label_line), TYPE_SMALL);
        let _ = canvas.text(
            &fitted_label,
            label_line,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
        let fitted_value = charts::fit_text(&content.value, width(value_line), TYPE_SMALL);
        let _ = canvas.text(
            &fitted_value,
            value_line,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Trailing,
            true,
            brush_ref(&canvas.brushes.ink),
        );
    }
}

/// Paints the Battery page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    draw_now_panel(canvas, context, &measured.now);

    let metrics = timeline_metrics_for_page(Page::Battery).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let labels = ["Charge"];
    let colors = [SeriesColor::Mint];
    let reason = metric_entry(context.telemetry, ids::BATTERY_PERCENT)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live battery charge reading is available.");
    let input = ChartInput {
        title: "Battery charge",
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

    draw_details_card(canvas, context, &measured.details);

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
    fn layout_puts_now_panel_chart_and_detail_rows_in_order() {
        let layout = layout_for(720.0, 7, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.panel.top >= layout.now.card.top);
        assert!(layout.now.panel.bottom <= layout.now.card.bottom);
        assert_eq!(layout.details.rows.len(), 7);
        assert!(layout.controls.range.top >= layout.now.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.details.card.top >= layout.resize.bounds.bottom);
        assert!(layout.details.card.top > layout.chart.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
        let last = layout.details.rows.last().expect("detail row");
        assert!(last.bottom <= layout.details.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_keeps_message_space_when_details_are_missing() {
        let layout = layout_for(720.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.details.rows.is_empty());
        let message = layout.details.message.expect("detail message");
        assert!(message.top >= layout.chart.bottom);
        assert!(message.bottom <= layout.details.card.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
    }

    #[test]
    fn narrow_layout_keeps_now_panel_inside_width_and_stacks_controls() {
        let layout = layout_for(220.0, 7, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.card.left >= 0.0);
        assert!(layout.now.card.right <= 220.0 + 1e-3);
        assert!(layout.now.meter.bottom <= layout.now.panel.bottom);
        assert!(layout
            .details
            .rows
            .iter()
            .all(|row| row.right <= 220.0 + 1e-3));
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.content_height > layout.details.card.bottom);
    }

    #[test]
    fn battery_text_helpers_cover_zero_small_missing_and_fallbacks() {
        let percent = |value: Option<f64>| MetricEntry {
            value: match value {
                Some(value) => norlith_core::metrics::MetricValue::new(
                    ids::BATTERY_PERCENT,
                    value,
                    MetricUnit::Percent,
                    norlith_core::metrics::Provenance::Live,
                ),
                None => norlith_core::metrics::MetricValue::unavailable(
                    ids::BATTERY_PERCENT,
                    MetricUnit::Percent,
                    "No battery.",
                ),
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        assert_eq!(battery_percent_text(&percent(Some(0.0))), "0%");
        assert_eq!(battery_percent_text(&percent(Some(0.4))), "<1%");
        assert_eq!(battery_percent_text(&percent(Some(12.0))), "12%");
        assert_eq!(battery_percent_text(&percent(None)), "No reading");

        let text_entry = |id, label: Option<&str>| MetricEntry {
            value: match label {
                Some(label) => norlith_core::metrics::MetricValue::text(
                    id,
                    label,
                    norlith_core::metrics::Provenance::Live,
                ),
                None => norlith_core::metrics::MetricValue::unavailable(
                    id,
                    MetricUnit::Text,
                    "Unavailable.",
                ),
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        assert_eq!(
            battery_status_text(
                &text_entry(ids::BATTERY_AC, Some("On battery")),
                &text_entry(ids::BATTERY_CHARGING, Some("Discharging"))
            ),
            "On battery · Discharging"
        );
        assert_eq!(
            battery_status_text(
                &text_entry(ids::BATTERY_AC, None),
                &text_entry(ids::BATTERY_CHARGING, None)
            ),
            "Battery status unavailable"
        );

        let minutes = |id, value: Option<f64>| MetricEntry {
            value: match value {
                Some(value) => norlith_core::metrics::MetricValue::new(
                    id,
                    value,
                    MetricUnit::Minutes,
                    norlith_core::metrics::Provenance::Live,
                ),
                None => norlith_core::metrics::MetricValue::unavailable(
                    id,
                    MetricUnit::Minutes,
                    "Unavailable.",
                ),
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        assert!(battery_remaining_text(
            &minutes(ids::BATTERY_REMAINING, Some(35.0)),
            &minutes(ids::BATTERY_REMAINING_REPORTED, Some(60.0))
        )
        .contains("Estimated remaining"));
        assert!(battery_remaining_text(
            &minutes(ids::BATTERY_REMAINING, None),
            &minutes(ids::BATTERY_REMAINING_REPORTED, Some(60.0))
        )
        .contains("Windows estimate"));
        assert_eq!(
            battery_remaining_text(
                &minutes(ids::BATTERY_REMAINING, None),
                &minutes(ids::BATTERY_REMAINING_REPORTED, None)
            ),
            "Time remaining unavailable"
        );
    }
}
