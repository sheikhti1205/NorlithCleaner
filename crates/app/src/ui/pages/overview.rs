//! Overview page: summary cards, two shared-time trend plots and top processes.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::alerts::AlertStatus;
use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::{Page, PageCommand};
use crate::ui::charts::{self, ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_1, SPACE_2, SPACE_3, TYPE_CAPTION};
use crate::ui::widgets::{brush_ref, height, inset, rect, width, Canvas};

use super::{
    add_hit, alert_detail, alert_summary, chart_controls_layout, chart_resize_hits,
    chart_resize_layout, clamped_chart_height, control_hits, draw_chart_controls, draw_chart_plot,
    draw_chart_resize_controls, draw_nav_metric_card_entrance, draw_page_heading,
    draw_process_table, grid_layout, metric_entry, page_header_layout, process_table_hits,
    process_table_layout_with_actions, screen_rect, series_for_metric, timeline_chart_for_metrics,
    timeline_metrics_for_page, visible_process_count, Action, ChartControlsLayout,
    ChartResizeLayout, GridLayout, HitRegion, PageContext, PageOutput, ProcessEmphasis,
    ProcessTableLayout, BOTTOM_PADDING, PAGE_HEADER_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 7;
/// Reading order prioritized by the Overview proposal: memory headroom first,
/// then current CPU, disk and network activity, then secondary devices.
const CARD_PAGES: [Page; SUMMARY_CARDS] = [
    Page::Memory,
    Page::Cpu,
    Page::Storage,
    Page::Network,
    Page::Gpu,
    Page::Npu,
    Page::Battery,
];

/// Measured content-space geometry of the Overview page.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    /// System activity plot (CPU and disk activity, 0-100%).
    pub chart: D2D_RECT_F,
    /// Network traffic plot (download and upload, shared time window).
    pub network_chart: D2D_RECT_F,
    /// Shared chart-height strip below both plots.
    pub resize: ChartResizeLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the Overview page for a content width, process row count and chart height.
pub fn layout_for(width: f32, process_count: usize, chart_height: f32) -> OverviewLayout {
    let width = width.max(0.0);
    let chart_height = clamped_chart_height(chart_height);
    let header = page_header_layout(width);
    let mut y = header.bottom + SECTION_GAP;
    if let Some(alert) = compact_alert_bounds(width) {
        if alert.top >= header.bottom {
            y = y.max(alert.bottom + SPACE_2);
        }
    }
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
    y = chart.bottom + SPACE_3;
    let network_chart = rect(0.0, y, width, y + chart_height);
    let resize = chart_resize_layout(width, network_chart.bottom);
    y = resize.bounds.bottom + SECTION_GAP;
    let processes = process_table_layout_with_actions(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    OverviewLayout {
        header,
        summary,
        controls,
        chart,
        network_chart,
        resize,
        processes,
        content_height,
    }
}

/// Measures the Overview page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> OverviewLayout {
    layout_for(
        context.content_width,
        visible_process_count(context, &context.telemetry.memory.top_processes),
        context.chart_height(),
    )
}

const COMPACT_ALERT_HEIGHT: f32 = 32.0;

fn compact_alert_bounds(width: f32) -> Option<D2D_RECT_F> {
    if width < 280.0 {
        return None;
    }
    if width < 500.0 {
        let top = PAGE_HEADER_HEIGHT + SPACE_1;
        return Some(rect(0.0, top, width, top + COMPACT_ALERT_HEIGHT));
    }
    let card_width = (width - 140.0).clamp(140.0, 320.0).min(width);
    Some(rect(
        width - card_width,
        4.0,
        width,
        4.0 + COMPACT_ALERT_HEIGHT,
    ))
}

fn draw_compact_alert(canvas: &Canvas<'_>, context: &PageContext<'_>, status: &AlertStatus) {
    let Some(world) = compact_alert_bounds(context.content_width) else {
        return;
    };
    let bounds = screen_rect(context.viewport, world, context.scroll_offset);
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let progress = crate::host::clamp_alpha(
        context
            .motion
            .sample(crate::ui::motion::ALERT, context.now_ms)
            .unwrap_or(1.0),
    );
    let rise = (1.0 - progress) * 4.0;
    let bounds = rect(
        bounds.left,
        bounds.top + rise,
        bounds.right,
        bounds.bottom + rise,
    );
    let action = Action::Command(PageCommand::AcknowledgeAlerts);
    let clickable = status.active.iter().any(|alert| !alert.acknowledged);
    let hovered = clickable && context.hover == Some(action);
    let badge_alpha = context
        .motion
        .existing_fade("alert-badge", context.now_ms)
        .unwrap_or(1.0);
    let _ = crate::host::paint_with_alpha(canvas.target, bounds, progress, || {
        canvas.card_state(bounds, hovered);
        let (label, tone) = alert_summary(status);
        let detail = alert_detail(status);
        let inner = inset(bounds, SPACE_2, SPACE_1);
        if width(inner) <= 0.0 || height(inner) <= 0.0 {
            return Ok(());
        }
        let chip_width = charts::badge_width(&label).min(width(inner));
        let chip_height = 18.0_f32.min(height(inner));
        let chip_top = inner.top + ((height(inner) - chip_height) * 0.5).max(0.0);
        let chip_bounds = rect(
            inner.left,
            chip_top,
            inner.left + chip_width,
            chip_top + chip_height,
        );
        if chip_width > 0.0 && chip_height > 0.0 {
            let _ = crate::host::paint_with_alpha(canvas.target, chip_bounds, badge_alpha, || {
                canvas.chip(chip_bounds, &label, tone);
                Ok(())
            });
        }
        let detail_left = (chip_bounds.right + SPACE_2).min(inner.right);
        if inner.right > detail_left {
            let detail_bounds = rect(detail_left, chip_top, inner.right, chip_top + chip_height);
            canvas.text_caption_centered(
                &charts::fit_text(&detail, width(detail_bounds), TYPE_CAPTION),
                detail_bounds,
                brush_ref(&canvas.brushes.muted),
            );
        }
        Ok(())
    });
}

/// Interactive regions returned by the Overview page.
pub fn hit_regions(context: &PageContext<'_>) -> Vec<HitRegion> {
    let measured = layout(context);
    let mut hits = control_hits(
        context.page,
        context.viewport,
        context.scroll_offset,
        &measured.controls,
    );
    hits.extend(chart_resize_hits(context.page, context, &measured.resize));
    for (target, bounds) in CARD_PAGES.into_iter().zip(measured.summary.cards.iter()) {
        add_hit(&mut hits, context, *bounds, Action::Navigate(target), None);
    }
    let status = context.shell.alert_status();
    let has_unacknowledged = status.active.iter().any(|alert| !alert.acknowledged);
    if has_unacknowledged {
        if let Some(world) = compact_alert_bounds(context.content_width) {
            add_hit(
                &mut hits,
                context,
                world,
                Action::Command(PageCommand::AcknowledgeAlerts),
                None,
            );
        }
    }
    process_table_hits(
        &mut hits,
        context,
        &measured.processes,
        &context.telemetry.memory.top_processes,
        ProcessEmphasis::Memory,
    );
    hits
}

/// Paints the Overview page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let status = context.shell.alert_status();
    draw_compact_alert(canvas, context, &status);

    let memory_detail = if context.telemetry.memory.used.is_available()
        && context.telemetry.memory.total.is_available()
    {
        Some(format!(
            "{} used of {}",
            context.telemetry.memory.used.value.display_value(),
            context.telemetry.memory.total.value.display_value()
        ))
    } else {
        None
    };
    let network_detail = context
        .telemetry
        .network
        .send_rate
        .value
        .is_available()
        .then(|| {
            format!(
                "Upload {}",
                context.telemetry.network.send_rate.value.display_value()
            )
        });
    let battery_detail = context
        .telemetry
        .battery
        .charging
        .value
        .is_available()
        .then(|| context.telemetry.battery.charging.value.display_value());
    let details = [
        memory_detail,
        None,
        None,
        network_detail,
        None,
        None,
        battery_detail,
    ];
    let cards: [(
        &'static str,
        &MetricEntry,
        norlith_core::metrics::MetricId,
        MetricUnit,
    ); SUMMARY_CARDS] = [
        (
            "Memory available",
            &context.telemetry.memory.available,
            ids::MEMORY_AVAILABLE,
            MetricUnit::Bytes,
        ),
        (
            "CPU",
            &context.telemetry.cpu.total,
            ids::CPU_TOTAL,
            MetricUnit::Percent,
        ),
        (
            "Disk activity",
            &context.telemetry.storage.activity,
            ids::DISK_ACTIVITY,
            MetricUnit::Percent,
        ),
        (
            "Network download",
            &context.telemetry.network.receive_rate,
            ids::NETWORK_RECEIVE_RATE,
            MetricUnit::BytesPerSecond,
        ),
        (
            "GPU",
            &context.telemetry.gpu.max_engine,
            ids::GPU_ENGINE_MAX,
            MetricUnit::Percent,
        ),
        (
            "NPU",
            &context.telemetry.npu.utilization,
            ids::NPU_UTILIZATION,
            MetricUnit::Percent,
        ),
        (
            "Battery",
            &context.telemetry.battery.percent,
            ids::BATTERY_PERCENT,
            MetricUnit::Percent,
        ),
    ];
    let mut card_index = 0usize;
    for ((title, entry, metric, unit), bounds) in
        cards.into_iter().zip(measured.summary.cards.iter())
    {
        let target = CARD_PAGES[card_index];
        let sparkline = series_for_metric(context, metric, unit, 70 + card_index as u64);
        draw_nav_metric_card_entrance(
            canvas,
            context,
            card_index,
            screen_rect(context.viewport, *bounds, context.scroll_offset),
            title,
            entry,
            details[card_index].as_deref(),
            Action::Navigate(target),
            Some(&sparkline),
        );
        card_index += 1;
    }

    // Both trend plots come from one combined bucket plan so their time
    // window, gaps and inspected interval always agree.
    let metrics = timeline_metrics_for_page(Page::Overview).unwrap_or(&[]);
    let timeline = timeline_chart_for_metrics(context, metrics);
    let style_split = 2.min(timeline.series.len());
    let (system_series, network_series) = timeline.series.split_at(style_split);
    let bucket_split = 2.min(timeline.buckets.len());
    let (system_buckets, network_buckets) = timeline.buckets.split_at(bucket_split);
    let combo_styles = context.view.combo_layer_styles(Page::Overview);
    let style_split = 2.min(combo_styles.len());
    let (system_styles, network_styles) = combo_styles.split_at(style_split);
    let presentation = context.presentation();
    draw_chart_controls(canvas, context, &measured.controls);
    draw_chart_resize_controls(canvas, context, &measured.resize);

    let system_labels = ["CPU", "Disk"];
    let system_colors = [SeriesColor::Blue, SeriesColor::Teal];
    let system_reason = metric_entry(context.telemetry, ids::CPU_TOTAL)
        .and_then(|entry| entry.reason())
        .or_else(|| {
            metric_entry(context.telemetry, ids::DISK_ACTIVITY).and_then(|entry| entry.reason())
        })
        .unwrap_or("No live CPU or disk reading is available.");
    let system_input = ChartInput {
        title: "System activity",
        unit: MetricUnit::Percent,
        range: context.range(),
        series: system_series,
        labels: &system_labels,
        colors: &system_colors,
        presentation,
        baseline: 0.0,
        full_scale: Some(100.0),
        unavailable_reason: Some(system_reason),
        composition: false,
        time_window: context.chart_time_window(),
        combo_styles: system_styles,
        buckets: system_buckets,
        inspecting: context.is_inspecting(),
        recorded_span: context.chart_recorded_span(),
    };
    draw_chart_plot(
        canvas,
        context,
        SUMMARY_CARDS,
        measured.chart,
        &system_input,
    );

    let network_labels = ["Download", "Upload"];
    let network_colors = [SeriesColor::Blue, SeriesColor::Teal];
    let network_reason = metric_entry(context.telemetry, ids::NETWORK_RECEIVE_RATE)
        .and_then(|entry| entry.reason())
        .or_else(|| {
            metric_entry(context.telemetry, ids::NETWORK_SEND_RATE).and_then(|entry| entry.reason())
        })
        .unwrap_or("No live network transfer reading is available.");
    let network_input = ChartInput {
        title: "Network traffic",
        unit: MetricUnit::BytesPerSecond,
        range: context.range(),
        series: network_series,
        labels: &network_labels,
        colors: &network_colors,
        presentation,
        baseline: 0.0,
        full_scale: None,
        unavailable_reason: Some(network_reason),
        composition: false,
        time_window: context.chart_time_window(),
        combo_styles: network_styles,
        buckets: network_buckets,
        inspecting: context.is_inspecting(),
        recorded_span: context.chart_recorded_span(),
    };
    draw_chart_plot(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        measured.network_chart,
        &network_input,
    );

    draw_process_table(
        canvas,
        context,
        SUMMARY_CARDS + 2,
        &measured.processes,
        "Top processes",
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
    fn summary_cards_lead_with_memory_then_activity_and_devices() {
        assert_eq!(
            CARD_PAGES,
            [
                Page::Memory,
                Page::Cpu,
                Page::Storage,
                Page::Network,
                Page::Gpu,
                Page::Npu,
                Page::Battery,
            ]
        );
        let layout = layout_for(720.0, 4, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), CARD_PAGES.len());
    }

    #[test]
    fn layout_reaches_bottom_rows_and_keeps_chart_below_controls() {
        let layout = layout_for(720.0, 4, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert!(layout.content_height > layout.processes.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert!(layout.network_chart.top >= layout.chart.bottom);
        assert!(layout.processes.card.top >= layout.resize.bounds.bottom);
        assert_eq!(layout.processes.rows.len(), 4);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
    }

    #[test]
    fn layout_applies_height_bounds_without_overlap() {
        for (height, expected) in [
            (crate::ui::pages::CHART_CARD_MIN_HEIGHT, 278.0),
            (crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT, 320.0),
            (crate::ui::pages::CHART_CARD_MAX_HEIGHT, 640.0),
            (9999.0, 640.0),
            (1.0, 278.0),
        ] {
            for width in [720.0_f32, 680.0] {
                let layout = layout_for(width, 2, height);
                assert!((layout.chart.bottom - layout.chart.top - expected).abs() < 1e-3);
                assert!(
                    (layout.network_chart.bottom - layout.network_chart.top - expected).abs()
                        < 1e-3
                );
                assert!(layout.network_chart.top >= layout.chart.bottom);
                assert!(layout.resize.bounds.top >= layout.network_chart.bottom);
                assert!(layout.resize.decrease.left >= 0.0);
                assert!(layout.resize.increase.right <= width + 1e-3);
                assert!(layout.processes.card.top >= layout.resize.bounds.bottom);
                assert!(layout.content_height > layout.processes.card.bottom);
            }
        }
    }

    #[test]
    fn two_trend_plots_share_controls_and_one_height_strip() {
        let layout = layout_for(720.0, 3, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.chart.left, layout.network_chart.left);
        assert_eq!(layout.chart.right, layout.network_chart.right);
        assert_eq!(width(layout.chart), width(layout.network_chart));
        assert_eq!(height(layout.chart), height(layout.network_chart));
        assert!(layout.chart.bottom <= layout.network_chart.top);
        assert!(layout.controls.range.bottom <= layout.chart.top);
        assert!(layout.controls.presentation.bottom <= layout.chart.top);
        assert!(layout.controls.live.bottom <= layout.chart.top);
        assert!(layout.controls.presentation.bottom < layout.chart.top);
        assert!(layout.resize.bounds.top >= layout.network_chart.bottom);
        assert!(layout.processes.card.top >= layout.resize.bounds.bottom);
        assert_eq!(
            crate::ui::pages::timeline_metrics_for_page(Page::Overview)
                .map(|entries| entries.iter().map(|entry| entry.0).collect::<Vec<_>>()),
            Some(vec![
                ids::CPU_TOTAL,
                ids::DISK_ACTIVITY,
                ids::NETWORK_RECEIVE_RATE,
                ids::NETWORK_SEND_RATE,
            ])
        );
        assert_eq!(
            crate::ui::pages::combo_series_for_page(Page::Overview)
                .iter()
                .map(|spec| spec.metric)
                .collect::<Vec<_>>(),
            vec![
                ids::CPU_TOTAL,
                ids::DISK_ACTIVITY,
                ids::NETWORK_RECEIVE_RATE,
                ids::NETWORK_SEND_RATE,
            ]
        );
    }

    #[test]
    fn compact_alert_card_stays_in_the_header_and_hides_when_narrow() {
        assert!(compact_alert_bounds(220.0).is_none());
        let bounds = compact_alert_bounds(720.0).expect("compact card");
        assert!(bounds.left >= 0.0);
        assert!(bounds.right <= 720.0 + 1e-3);
        assert!(bounds.top >= 4.0 - 1e-3);
        assert!(bounds.bottom <= 36.0 + 1e-3);
        let wide = compact_alert_bounds(1600.0).expect("wide card");
        assert!(wide.right <= 1600.0 + 1e-3);
        assert!(wide.left > bounds.left);
        let stacked = compact_alert_bounds(426.0).expect("stacked card");
        assert_eq!(stacked.left, 0.0);
        assert_eq!(stacked.right, 426.0);
        assert!(stacked.top >= PAGE_HEADER_HEIGHT);
        assert!(stacked.bottom <= PAGE_HEADER_HEIGHT + COMPACT_ALERT_HEIGHT + SPACE_1 + 1e-3);
        let narrow = layout_for(426.0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(narrow.summary.cards[0].top >= stacked.bottom + SPACE_2 - 1e-3);
    }

    #[test]
    fn narrow_layout_wraps_cards_and_stacks_controls() {
        let layout = layout_for(220.3125, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.3125 + 1e-3);
            assert!(card.bottom <= layout.summary.cards[0].bottom + layout.summary.height + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.network_chart.top >= layout.chart.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn overview_process_table_uses_action_rows_at_wide_and_narrow_widths() {
        let wide = layout_for(720.0, 3, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(
            wide.processes.action_mode,
            crate::ui::pages::ProcessActionMode::Inline
        );
        assert!(wide
            .processes
            .rows
            .iter()
            .all(|row| row.bottom <= wide.processes.card.bottom + 1e-3));
        let narrow = layout_for(220.3125, 3, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(
            narrow.processes.action_mode,
            crate::ui::pages::ProcessActionMode::Stacked
        );
        assert!(narrow
            .processes
            .rows
            .iter()
            .all(|row| row.bottom <= narrow.processes.card.bottom + 1e-3));
        assert!(narrow.content_height >= narrow.processes.card.bottom);
    }
}
