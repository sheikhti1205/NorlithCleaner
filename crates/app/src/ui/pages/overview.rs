//! Overview page: summary cards, one chart and the top CPU processes.

use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::alerts::AlertStatus;
use crate::sampler::telemetry::{ids, MetricEntry};
use crate::state::{Page, PageCommand};
use crate::ui::charts::{self, ChartInput, SeriesColor};
use crate::ui::tokens::{SPACE_1, SPACE_2, SPACE_3, TYPE_CAPTION};
use crate::ui::widgets::{brush_ref, height, inset, rect, width, Canvas};

use super::{
    add_hit, alert_detail, alert_summary, chart_controls_layout, control_hits, draw_chart_card,
    draw_nav_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout,
    metric_entry, ordered_processes, page_header_layout, process_action_buttons, process_columns,
    process_entry_is_user_protected, process_row_text_bounds, process_table_layout_with_actions,
    screen_rect, series_for_metric, Action, ChartControlsLayout, GridLayout, HitRegion,
    PageContext, PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING,
    CHART_CARD_HEIGHT, PAGE_HEADER_HEIGHT, SECTION_GAP, SUMMARY_CARD_HEIGHT,
    SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 7;
const CARD_PAGES: [Page; SUMMARY_CARDS] = [
    Page::Cpu,
    Page::Memory,
    Page::Gpu,
    Page::Npu,
    Page::Storage,
    Page::Battery,
    Page::Network,
];

/// Measured content-space geometry of the Overview page.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the Overview page for a content width and process row count.
pub fn layout_for(width: f32, process_count: usize) -> OverviewLayout {
    let width = width.max(0.0);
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
    let chart = rect(0.0, y, width, y + CHART_CARD_HEIGHT);
    y = chart.bottom + SECTION_GAP;
    let processes = process_table_layout_with_actions(width, y, process_count);
    let content_height = processes.card.bottom + BOTTOM_PADDING;
    OverviewLayout {
        header,
        summary,
        controls,
        chart,
        processes,
        content_height,
    }
}

/// Measures the Overview page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> OverviewLayout {
    layout_for(
        context.content_width,
        context.telemetry.cpu.top_processes.len(),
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
    let ordered = ordered_processes(context, &context.telemetry.cpu.top_processes)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    for (entry, row) in ordered.iter().zip(measured.processes.rows.iter()) {
        let protected = process_entry_is_user_protected(context, entry);
        for button in process_action_buttons(measured.processes.action_mode, *row, entry)
            .into_iter()
            .filter(|_| !protected)
        {
            add_hit(
                &mut hits,
                context,
                button.bounds,
                Action::Command(button.command),
                None,
            );
        }
        if let Some(pid) = entry.pid {
            add_hit(
                &mut hits,
                context,
                *row,
                Action::Command(PageCommand::SelectProcess(pid)),
                None,
            );
        }
    }
    let header_text = process_row_text_bounds(
        measured.processes.action_mode,
        measured.processes.column_header,
    );
    let (header_name, header_pid, header_primary, header_secondary) = process_columns(header_text);
    for (bounds, key) in [
        (header_name, crate::state::ProcessSortKey::Name),
        (header_pid, crate::state::ProcessSortKey::Pid),
        (header_primary, crate::state::ProcessSortKey::Cpu),
        (header_secondary, crate::state::ProcessSortKey::Memory),
    ] {
        add_hit(
            &mut hits,
            context,
            bounds,
            Action::Command(PageCommand::SortProcesses(key)),
            None,
        );
    }
    hits
}

/// Paints the Overview page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    let status = context.shell.alert_status();
    draw_compact_alert(canvas, context, &status);

    let cards: [(
        &'static str,
        &MetricEntry,
        norlith_core::metrics::MetricId,
        MetricUnit,
    ); SUMMARY_CARDS] = [
        (
            "CPU",
            &context.telemetry.cpu.total,
            ids::CPU_TOTAL,
            MetricUnit::Percent,
        ),
        (
            "Memory in use",
            &context.telemetry.memory.used,
            ids::MEMORY_USED,
            MetricUnit::Bytes,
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
            "Disk activity",
            &context.telemetry.storage.activity,
            ids::DISK_ACTIVITY,
            MetricUnit::Percent,
        ),
        (
            "Battery",
            &context.telemetry.battery.percent,
            ids::BATTERY_PERCENT,
            MetricUnit::Percent,
        ),
        (
            "Network receive",
            &context.telemetry.network.receive_rate,
            ids::NETWORK_RECEIVE_RATE,
            MetricUnit::BytesPerSecond,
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
            None,
            Action::Navigate(target),
            Some(&sparkline),
        );
        card_index += 1;
    }

    let series = [
        series_for_metric(context, ids::CPU_TOTAL, MetricUnit::Percent, 11),
        series_for_metric(context, ids::CPU_KERNEL, MetricUnit::Percent, 12),
        series_for_metric(context, ids::CPU_USER, MetricUnit::Percent, 13),
    ];
    let labels = ["Total", "Kernel", "User"];
    let colors = [SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal];
    let reason = metric_entry(context.telemetry, ids::CPU_TOTAL)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live CPU reading is available.");
    let input = ChartInput {
        title: "CPU activity",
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

    draw_process_table(
        canvas,
        context,
        SUMMARY_CARDS + 1,
        &measured.processes,
        "Top processes",
        &context.telemetry.cpu.top_processes,
        ProcessEmphasis::Cpu,
        context
            .telemetry
            .cpu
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
    fn layout_reaches_bottom_rows_and_keeps_chart_below_controls() {
        let layout = layout_for(720.0, 4);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        assert!(layout.content_height > layout.processes.card.bottom);
        assert!(layout.chart.top >= layout.controls.presentation.bottom);
        assert_eq!(layout.processes.rows.len(), 4);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height >= last.bottom);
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
        let narrow = layout_for(426.0, 0);
        assert!(narrow.summary.cards[0].top >= stacked.bottom + SPACE_2 - 1e-3);
    }

    #[test]
    fn narrow_layout_wraps_cards_and_stacks_controls() {
        let layout = layout_for(220.3125, 0);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 220.3125 + 1e-3);
            assert!(card.bottom <= layout.summary.cards[0].bottom + layout.summary.height + 1e-3);
        }
        assert!(layout.controls.range.bottom < layout.controls.presentation.top);
        assert!(layout.chart.top > layout.controls.presentation.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > layout.processes.card.bottom);
    }

    #[test]
    fn overview_process_table_uses_action_rows_at_wide_and_narrow_widths() {
        let wide = layout_for(720.0, 3);
        assert_eq!(
            wide.processes.action_mode,
            crate::ui::pages::ProcessActionMode::Inline
        );
        assert!(wide
            .processes
            .rows
            .iter()
            .all(|row| row.bottom <= wide.processes.card.bottom + 1e-3));
        let narrow = layout_for(220.3125, 3);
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
