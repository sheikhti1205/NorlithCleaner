//! CPU page: summary cards, total-activity chart, per-core cards and top
//! processes by CPU.

use norlith_core::metrics::{MetricId, MetricUnit, Provenance, Range, Series, SeriesPoint};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, CoreReading, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{self, ChartBucketMeta, ChartInput, ChartPresentation, SeriesColor};
use crate::ui::icons::Icon;
use crate::ui::tokens::{
    RADIUS_CONTROL, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL,
};
use crate::ui::widgets::{brush_ref, height, rect, width, Canvas, TextAlign};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    control_hits, core_section_layout, draw_card_title, draw_chart_card, draw_core_section,
    draw_page_heading, draw_process_table, metric_entry, page_header_layout, process_table_hits,
    process_table_layout_with_actions, screen_rect, timeline_chart_for_metrics,
    timeline_metrics_for_page, visible_process_count, ChartControlsLayout, ChartResizeLayout,
    CoreSectionLayout, HitRegion, PageContext, PageOutput, ProcessEmphasis, ProcessTableLayout,
    BOTTOM_PADDING, SECTION_GAP,
};

const NOW_PANEL_HEIGHT: f32 = 104.0;

const CPU_ALL_METRICS: [MetricId; 3] = [ids::CPU_TOTAL, ids::CPU_KERNEL, ids::CPU_USER];
const CPU_ALL_LABELS: [&str; 3] = ["Total", "Kernel", "User"];
const CPU_ALL_COLORS: [SeriesColor; 3] = [SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal];

/// How many busy logical cores Petals lists before folding the rest into one
/// `Other cores` slice.
const PETAL_TOP_CORES: usize = 5;
/// Distinct colours for the top cores in utilization order.
const PETAL_CORE_COLORS: [SeriesColor; PETAL_TOP_CORES] = [
    SeriesColor::Blue,
    SeriesColor::Teal,
    SeriesColor::Mauve,
    SeriesColor::Slate,
    SeriesColor::Mint,
];
/// The folded remainder gets its own colour so it never looks like a core.
const PETAL_OTHER_COLOR: SeriesColor = SeriesColor::Rose;
const PETAL_OTHER_LABEL: &str = "Other cores";
/// Display-only identity for the folded remainder; these Petals series are
/// built from the current snapshot and never recorded into history.
const PETAL_OTHER_METRIC: MetricId = MetricId("cpu.petals.other");

/// Whether the CPU chart shows the per-core Petals snapshot composition.
fn uses_petal_slices(presentation: ChartPresentation) -> bool {
    presentation == ChartPresentation::Donut
}

/// Metric ids, labels and colours for the CPU timeline chart, in series order.
/// Petals is a snapshot composition of per-core readings and is built by
/// [`petal_slices`] instead.
pub fn timeline_series_plan() -> (
    &'static [MetricId],
    &'static [&'static str],
    &'static [SeriesColor],
) {
    (&CPU_ALL_METRICS, &CPU_ALL_LABELS, &CPU_ALL_COLORS)
}

/// One slice of the CPU Petals composition: a busy core or the folded rest.
#[derive(Clone, Debug, PartialEq)]
struct PetalSlice {
    label: String,
    value: f64,
    color: SeriesColor,
    metric: MetricId,
    provenance: Provenance,
}

/// Builds the Petals slices from the current per-core readings: the busiest
/// available cores in descending utilization order (ties keep the lower core
/// index), labelled with their actual core index, plus an `Other cores` slice
/// holding the sum of the remaining available cores' utilization values when
/// that sum is positive.
///
/// Summing the remaining utilization values (rather than averaging them) keeps
/// the `Other cores` slice's donut share equal to the sum of the shares of the
/// cores it stands for, so every core is counted exactly once. Unavailable
/// cores are omitted instead of being treated as zero load, and zero-valued
/// available cores keep their honest zero reading. With five or fewer available
/// cores every one is listed and no `Other cores` slice appears.
fn petal_slices(cores: &[CoreReading]) -> Vec<PetalSlice> {
    let mut available: Vec<(u32, f64, Provenance)> = cores
        .iter()
        .filter(|core| core.utilization.is_available())
        .filter_map(|core| {
            let value = core.utilization.value.value;
            value
                .is_finite()
                .then_some((core.index, value, core.utilization.provenance()))
        })
        .collect();
    available.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });

    let top_len = available.len().min(PETAL_TOP_CORES);
    let mut slices = Vec::with_capacity(top_len + 1);
    for (rank, &(index, value, provenance)) in available[..top_len].iter().enumerate() {
        slices.push(PetalSlice {
            label: format!("Core {index}"),
            value,
            color: PETAL_CORE_COLORS[rank],
            metric: ids::CPU_CORE,
            provenance,
        });
    }

    let rest = &available[top_len..];
    let other_sum: f64 = rest.iter().map(|&(_, value, _)| value).sum();
    if other_sum > 0.0 && other_sum.is_finite() {
        let provenance = rest
            .first()
            .map(|&(_, _, provenance)| provenance)
            .unwrap_or(Provenance::Live);
        slices.push(PetalSlice {
            label: PETAL_OTHER_LABEL.to_string(),
            value: other_sum,
            color: PETAL_OTHER_COLOR,
            metric: PETAL_OTHER_METRIC,
            provenance,
        });
    }
    slices
}

/// Turns Petals slices into one-point snapshot series for the shared chart
/// renderer. An empty slice list becomes a single unavailable series so the
/// chart reports the unavailable state rather than a fabricated reading.
fn petal_series(slices: &[PetalSlice], captured_at: i64) -> Vec<Series> {
    if slices.is_empty() {
        return vec![Series::new(
            ids::CPU_CORE,
            MetricUnit::Percent,
            Provenance::Unavailable,
            Vec::new(),
        )];
    }
    slices
        .iter()
        .map(|slice| {
            Series::new(
                slice.metric,
                MetricUnit::Percent,
                slice.provenance,
                vec![SeriesPoint {
                    at: captured_at,
                    value: slice.value,
                }],
            )
        })
        .collect()
}

/// Geometry of the single CPU now panel.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuNowLayout {
    pub card: D2D_RECT_F,
    pub title: D2D_RECT_F,
    pub updated: D2D_RECT_F,
    pub panel: D2D_RECT_F,
    pub label: D2D_RECT_F,
    pub parts: D2D_RECT_F,
    pub value: D2D_RECT_F,
    pub meter: D2D_RECT_F,
    pub height: f32,
}

fn now_layout(width: f32, top: f32) -> CpuNowLayout {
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
    let parts = rect(
        inner.left,
        label.bottom + SPACE_1,
        left_right,
        (label.bottom + SPACE_1 + 18.0).min(inner.bottom),
    );
    let meter_top = parts.bottom + SPACE_3;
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
    CpuNowLayout {
        card: rect(0.0, top, width, bottom),
        title,
        updated,
        panel,
        label,
        parts,
        value,
        meter,
        height: bottom - top,
    }
}

/// Measured content-space geometry of the CPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuLayout {
    pub header: D2D_RECT_F,
    pub now: CpuNowLayout,
    pub controls: ChartControlsLayout,
    pub chart: D2D_RECT_F,
    pub resize: ChartResizeLayout,
    pub cores: CoreSectionLayout,
    pub processes: ProcessTableLayout,
    pub content_height: f32,
}

/// Lays out the CPU page for a content width, core count, process count and chart height.
pub fn layout_for(
    width: f32,
    core_count: usize,
    process_count: usize,
    chart_height: f32,
) -> CpuLayout {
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
    let processes = process_table_layout_with_actions(width, y, process_count);
    y = processes.card.bottom + SECTION_GAP;
    let cores = core_section_layout(width, y, core_count);
    let content_height = cores.title.top + cores.height + BOTTOM_PADDING;
    CpuLayout {
        header,
        now,
        controls,
        chart,
        resize,
        cores,
        processes,
        content_height,
    }
}

/// Measures the CPU page from the active telemetry bundle.
pub fn layout(context: &PageContext<'_>) -> CpuLayout {
    layout_for(
        context.content_width,
        context.telemetry.cpu.cores.len(),
        visible_process_count(context, &context.telemetry.cpu.top_processes),
        context.chart_height(),
    )
}

/// Interactive regions returned by the CPU page.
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
        &context.telemetry.cpu.top_processes,
        ProcessEmphasis::Cpu,
    );
    hits
}

fn cpu_percent_text(entry: &MetricEntry) -> String {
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

fn cpu_component_text(entry: &MetricEntry) -> String {
    if entry.is_available() && entry.value.value.is_finite() {
        cpu_percent_text(entry)
    } else {
        "unavailable".to_string()
    }
}

fn cpu_parts_text(kernel: &MetricEntry, user: &MetricEntry) -> String {
    format!(
        "System {} · Programs {}",
        cpu_component_text(kernel),
        cpu_component_text(user)
    )
}

fn format_updated(context: &PageContext<'_>) -> String {
    let captured = context.telemetry.captured_at.max(0) as u64;
    let full = crate::clock::local_timestamp_ms(captured.saturating_mul(1_000));
    let time = full.split_whitespace().nth(1).unwrap_or(full.as_str());
    format!("Updated {time}")
}

fn draw_now_panel(canvas: &Canvas<'_>, context: &PageContext<'_>, layout: &CpuNowLayout) {
    let card = screen_rect(context.viewport, layout.card, context.scroll_offset);
    if width(card) <= 0.0 || height(card) <= 0.0 {
        return;
    }
    canvas.card(card);
    let cpu = &context.telemetry.cpu;
    let title = screen_rect(context.viewport, layout.title, context.scroll_offset);
    let updated = screen_rect(context.viewport, layout.updated, context.scroll_offset);
    draw_card_title(canvas, Icon::Cpu, title, "CPU now");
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
    let label_bounds = screen_rect(context.viewport, layout.label, context.scroll_offset);
    if width(label_bounds) > 0.0 && height(label_bounds) > 0.0 {
        let _ = canvas.text(
            &charts::fit_text("CPU total", width(label_bounds), TYPE_SMALL),
            label_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let parts_bounds = screen_rect(context.viewport, layout.parts, context.scroll_offset);
    if width(parts_bounds) > 0.0 && height(parts_bounds) > 0.0 {
        let parts = cpu_parts_text(&cpu.kernel, &cpu.user);
        let _ = canvas.text(
            &charts::fit_text(&parts, width(parts_bounds), TYPE_CAPTION),
            parts_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let value_bounds = screen_rect(context.viewport, layout.value, context.scroll_offset);
    if width(value_bounds) > 0.0 && height(value_bounds) > 0.0 {
        let value = cpu_percent_text(&cpu.total);
        let live = cpu.total.is_available();
        let _ = canvas.text(
            &charts::fit_text(&value, width(value_bounds), TYPE_HEADING),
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
        if cpu.total.is_available() && cpu.total.value.value.is_finite() {
            let fraction = (cpu.total.value.value / 100.0).clamp(0.0, 1.0) as f32;
            if fraction > 0.0 {
                let filled = rect(
                    meter_bounds.left,
                    meter_bounds.top,
                    meter_bounds.left + width(meter_bounds) * fraction,
                    meter_bounds.bottom,
                );
                if width(filled) > 0.0 {
                    canvas.fill_round(filled, radius, brush_ref(&canvas.brushes.chart_blue));
                }
            }
        }
    }
}

/// Paints the CPU page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);
    draw_now_panel(canvas, context, &measured.now);

    let presentation = context.presentation();
    let is_petals = uses_petal_slices(presentation);
    let petals = if is_petals {
        petal_slices(&context.telemetry.cpu.cores)
    } else {
        Vec::new()
    };
    let petal_labels: Vec<String> = petals.iter().map(|slice| slice.label.clone()).collect();
    let petal_label_refs: Vec<&str> = petal_labels.iter().map(String::as_str).collect();
    let petal_colors: Vec<SeriesColor> = petals.iter().map(|slice| slice.color).collect();
    let (series, buckets): (Vec<Series>, Vec<Vec<ChartBucketMeta>>) = if is_petals {
        (
            petal_series(&petals, context.telemetry.captured_at),
            vec![Vec::new()],
        )
    } else {
        let metrics = timeline_metrics_for_page(Page::Cpu).unwrap_or(&[]);
        let timeline = timeline_chart_for_metrics(context, metrics);
        (timeline.series, timeline.buckets)
    };
    let (labels, colors): (&[&str], &[SeriesColor]) = if is_petals {
        (&petal_label_refs, &petal_colors)
    } else {
        let (_, labels, colors) = timeline_series_plan();
        (labels, colors)
    };
    let timeline_reason = metric_entry(context.telemetry, ids::CPU_TOTAL)
        .and_then(|entry| entry.reason())
        .unwrap_or("No live CPU reading is available.");
    let petal_reason = context
        .telemetry
        .cpu
        .cores_unavailable_reason
        .as_deref()
        .filter(|reason| !reason.trim().is_empty())
        .unwrap_or("No per-core CPU readings are available.");
    let unavailable_reason = if is_petals {
        petal_reason
    } else {
        timeline_reason
    };
    // Petals is a snapshot of current per-core readings, so its single-point
    // series are ready in every selected range; timeline presentations keep
    // the page's history range.
    let input_range = if is_petals {
        Range::Live
    } else {
        context.range()
    };
    let input = ChartInput {
        title: "CPU activity",
        unit: MetricUnit::Percent,
        range: input_range,
        series: &series,
        labels,
        colors,
        presentation,
        baseline: 0.0,
        full_scale: Some(100.0),
        unavailable_reason: Some(unavailable_reason),
        // CPU Petals is a genuine composition of per-core shares; timeline
        // presentations show Total/Kernel/User as before.
        composition: true,
        time_window: context.chart_time_window(),
        combo_styles: &[],
        buckets: &buckets,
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

    draw_process_table(
        canvas,
        context,
        2,
        &measured.processes,
        "Top processes by CPU",
        &context.telemetry.cpu.top_processes,
        ProcessEmphasis::Cpu,
        context
            .telemetry
            .cpu
            .processes_unavailable_reason
            .as_deref(),
    );

    draw_core_section(
        canvas,
        context,
        &measured.cores,
        &context.telemetry.cpu.cores,
        context.telemetry.cpu.cores_unavailable_reason.as_deref(),
    );

    PageOutput {
        content_height: measured.content_height,
        hits: hit_regions(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::chart::ChartState;
    use norlith_core::metrics::MetricValue;

    #[test]
    fn layout_puts_processes_before_per_core_cards() {
        let layout = layout_for(720.0, 8, 5, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.panel.top >= layout.now.card.top);
        assert!(layout.now.panel.bottom <= layout.now.card.bottom);
        assert!(layout.controls.range.top >= layout.now.card.bottom);
        assert_eq!(layout.cores.cards.len(), 8);
        assert_eq!(layout.processes.rows.len(), 5);
        assert!(layout.processes.card.top >= layout.resize.bounds.bottom);
        assert!(layout.processes.card.top > layout.chart.bottom);
        assert!(layout.cores.title.top > layout.processes.card.bottom);
        assert!(layout.cores.title.top >= layout.processes.card.bottom + SECTION_GAP - 1e-3);
        let last = layout.processes.rows.last().expect("process row");
        assert!(last.bottom <= layout.processes.card.bottom);
        assert!(layout.content_height > layout.cores.title.top);
        let last_core = layout.cores.cards.last().expect("core card");
        assert!(last_core.bottom <= layout.content_height);
        assert!(layout.content_height >= layout.cores.title.top + layout.cores.height);
    }

    #[test]
    fn cpu_now_text_handles_zero_small_missing_and_components() {
        let entry = |value: Option<f64>| MetricEntry {
            value: match value {
                Some(value) => {
                    MetricValue::new(ids::CPU_TOTAL, value, MetricUnit::Percent, Provenance::Live)
                }
                None => {
                    MetricValue::unavailable(ids::CPU_TOTAL, MetricUnit::Percent, "No reading.")
                }
            },
            captured_at: 100,
            stale: false,
            error: None,
        };
        assert_eq!(cpu_percent_text(&entry(Some(0.0))), "0%");
        assert_eq!(cpu_percent_text(&entry(Some(0.4))), "<1%");
        assert_eq!(cpu_percent_text(&entry(Some(32.0))), "32%");
        assert_eq!(cpu_percent_text(&entry(None)), "No reading");
        assert_eq!(cpu_component_text(&entry(Some(7.0))), "7%");
        assert_eq!(cpu_component_text(&entry(None)), "unavailable");
        assert_eq!(
            cpu_parts_text(&entry(Some(7.0)), &entry(Some(25.0))),
            "System 7% · Programs 25%"
        );
        assert_eq!(
            cpu_parts_text(&entry(None), &entry(Some(25.0))),
            "System unavailable · Programs 25%"
        );
    }

    #[test]
    fn layout_uses_an_honest_message_when_cores_are_missing() {
        let layout = layout_for(720.0, 0, 0, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.cores.cards.is_empty());
        let message = layout.cores.message.expect("core message");
        assert!(message.top > layout.processes.card.bottom);
        assert!(layout.processes.message.is_some());
        assert!(layout.content_height > message.bottom);
        assert!(layout.content_height >= layout.processes.card.bottom);
    }

    #[test]
    fn narrow_layout_keeps_now_panel_and_core_grid_inside_width() {
        let layout = layout_for(300.0, 6, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert!(layout.now.card.left >= 0.0);
        assert!(layout.now.card.right <= 300.0 + 1e-3);
        assert!(layout.now.meter.bottom <= layout.now.panel.bottom);
        for card in &layout.cores.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 300.0 + 1e-3);
        }
        assert_eq!(layout.cores.cards.len(), 6);
        for card in &layout.cores.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= 300.0 + 1e-3);
        }
    }

    fn core_reading(index: u32, value: f64) -> CoreReading {
        CoreReading {
            index,
            utilization: MetricEntry {
                value: MetricValue::new(
                    ids::CPU_CORE,
                    value,
                    MetricUnit::Percent,
                    Provenance::Live,
                ),
                captured_at: 1_700_000_000,
                stale: false,
                error: None,
            },
        }
    }

    fn unavailable_core(index: u32) -> CoreReading {
        CoreReading {
            index,
            utilization: MetricEntry {
                value: MetricValue::unavailable(
                    ids::CPU_CORE,
                    MetricUnit::Percent,
                    "Core could not be read.",
                ),
                captured_at: 1_700_000_000,
                stale: false,
                error: None,
            },
        }
    }

    fn slice_labels(slices: &[PetalSlice]) -> Vec<&str> {
        slices.iter().map(|slice| slice.label.as_str()).collect()
    }

    fn slice_values(slices: &[PetalSlice]) -> Vec<f64> {
        slices.iter().map(|slice| slice.value).collect()
    }

    #[test]
    fn petals_rank_top_five_busy_cores_and_fold_the_rest_into_other() {
        let cores = vec![
            core_reading(0, 5.0),
            core_reading(1, 90.0),
            core_reading(2, 40.0),
            core_reading(3, 70.0),
            core_reading(4, 10.0),
            core_reading(5, 55.0),
            core_reading(6, 25.0),
            core_reading(7, 80.0),
        ];
        let slices = petal_slices(&cores);
        assert_eq!(
            slice_labels(&slices),
            vec![
                "Core 1",
                "Core 7",
                "Core 3",
                "Core 5",
                "Core 2",
                "Other cores"
            ]
        );
        // Other cores sums the remaining utilization values: 5 + 10 + 25.
        assert_eq!(
            slice_values(&slices),
            vec![90.0, 80.0, 70.0, 55.0, 40.0, 40.0]
        );
        assert_eq!(slices[5].color, SeriesColor::Rose);
        assert_eq!(slices[5].metric, PETAL_OTHER_METRIC);
        assert!(slices[..5]
            .iter()
            .all(|slice| slice.metric == ids::CPU_CORE));
        for (first, a) in slices.iter().enumerate() {
            for b in slices.iter().skip(first + 1) {
                assert_ne!(a.color, b.color, "colors should stay distinct");
            }
        }

        // No double counting: displayed slice values sum to every core's value.
        let core_sum: f64 = cores.iter().map(|core| core.utilization.value.value).sum();
        let slice_sum: f64 = slice_values(&slices).iter().sum();
        assert!((slice_sum - core_sum).abs() < 1e-9);
        let fractions = crate::ui::charts::slice_fractions(&slice_values(&slices));
        assert!((fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!((fractions[0] - 90.0 / core_sum).abs() < 1e-9);
        assert!((fractions[5] - 40.0 / core_sum).abs() < 1e-9);
    }

    #[test]
    fn petals_show_every_core_when_five_or_fewer_and_tie_by_index() {
        let cores = vec![
            core_reading(0, 10.0),
            core_reading(1, 50.0),
            core_reading(2, 50.0),
            core_reading(3, 0.0),
        ];
        let slices = petal_slices(&cores);
        assert_eq!(
            slice_labels(&slices),
            vec!["Core 1", "Core 2", "Core 0", "Core 3"]
        );
        assert_eq!(slice_values(&slices), vec![50.0, 50.0, 10.0, 0.0]);
        assert!(slices.iter().all(|slice| slice.label != "Other cores"));

        let five: Vec<CoreReading> = (0..5)
            .map(|index| core_reading(index, index as f64 + 1.0))
            .collect();
        let five_slices = petal_slices(&five);
        assert_eq!(five_slices.len(), 5);
        assert!(five_slices.iter().all(|slice| slice.label != "Other cores"));
        assert_eq!(five_slices[0].label, "Core 4");
    }

    #[test]
    fn petals_omit_unavailable_cores_and_keep_zero_load_honest() {
        let cores = vec![
            core_reading(0, 40.0),
            unavailable_core(1),
            core_reading(2, 0.0),
            core_reading(3, 20.0),
        ];
        let slices = petal_slices(&cores);
        assert_eq!(slice_labels(&slices), vec!["Core 0", "Core 3", "Core 2"]);
        assert_eq!(slice_values(&slices), vec![40.0, 20.0, 0.0]);
        assert!(slices
            .iter()
            .all(|slice| slice.label != "Core 1" && slice.label != "Other cores"));
        let fractions = crate::ui::charts::slice_fractions(&slice_values(&slices));
        assert!((fractions[0] - 40.0 / 60.0).abs() < 1e-9);
        assert_eq!(fractions[2], 0.0);
        assert!((fractions.iter().sum::<f64>() - 1.0).abs() < 1e-9);

        // Remaining cores with zero load do not create an empty Other slice.
        let six = vec![
            core_reading(0, 50.0),
            core_reading(1, 40.0),
            core_reading(2, 30.0),
            core_reading(3, 20.0),
            core_reading(4, 10.0),
            core_reading(5, 0.0),
        ];
        let six_slices = petal_slices(&six);
        assert_eq!(six_slices.len(), 5);
        assert!(six_slices.iter().all(|slice| slice.label != "Other cores"));

        // No available cores at all becomes an unavailable series, not fake slices.
        let none = vec![unavailable_core(0), unavailable_core(1)];
        assert!(petal_slices(&none).is_empty());
        let series = petal_series(&petal_slices(&none), 42);
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].provenance, Provenance::Unavailable);

        // All-zero cores keep honest zeros and never divide by zero.
        let idle: Vec<CoreReading> = (0..8).map(|index| core_reading(index, 0.0)).collect();
        let idle_slices = petal_slices(&idle);
        assert_eq!(idle_slices.len(), PETAL_TOP_CORES);
        assert!(idle_slices.iter().all(|slice| slice.value == 0.0));
        let idle_fractions = crate::ui::charts::slice_fractions(&slice_values(&idle_slices));
        assert!(idle_fractions.iter().all(|&fraction| fraction == 0.0));
        assert!(idle_fractions.iter().all(|fraction| fraction.is_finite()));
    }

    #[test]
    fn petal_series_are_snapshot_ready_and_keep_labels_and_colors() {
        let cores = vec![core_reading(0, 30.0), core_reading(1, 10.0)];
        let slices = petal_slices(&cores);
        let series = petal_series(&slices, 1_700_000_000);
        assert_eq!(series.len(), 2);
        assert!(series.iter().all(|item| item.points.len() == 1));
        assert_eq!(series[0].points[0].value, 30.0);
        assert_eq!(series[0].provenance, Provenance::Live);

        let labels_owned: Vec<String> = slices.iter().map(|slice| slice.label.clone()).collect();
        let label_refs: Vec<&str> = labels_owned.iter().map(String::as_str).collect();
        let colors: Vec<SeriesColor> = slices.iter().map(|slice| slice.color).collect();
        let input = ChartInput {
            title: "CPU activity",
            unit: MetricUnit::Percent,
            range: Range::Live,
            series: &series,
            labels: &label_refs,
            colors: &colors,
            presentation: ChartPresentation::Donut,
            baseline: 0.0,
            full_scale: Some(100.0),
            unavailable_reason: None,
            composition: true,
            time_window: None,
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        };
        assert_eq!(crate::ui::charts::chart_state(&input), ChartState::Ready);
        assert_eq!(input.series_label(0), "Core 0");
        assert_eq!(input.series_label(1), "Core 1");
        assert_eq!(input.series_color(0), SeriesColor::Blue);
        assert_eq!(input.series_color(1), SeriesColor::Teal);

        let empty_series = petal_series(&[], 1);
        let empty_labels: [&str; 0] = [];
        let empty_colors: [SeriesColor; 0] = [];
        let empty_input = ChartInput {
            title: "CPU activity",
            unit: MetricUnit::Percent,
            range: Range::Live,
            series: &empty_series,
            labels: &empty_labels,
            colors: &empty_colors,
            presentation: ChartPresentation::Donut,
            baseline: 0.0,
            full_scale: Some(100.0),
            unavailable_reason: None,
            composition: true,
            time_window: None,
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        };
        assert_eq!(
            crate::ui::charts::chart_state(&empty_input),
            ChartState::Unavailable
        );
    }

    #[test]
    fn timeline_presentations_keep_total_kernel_user_plan() {
        let (metrics, labels, colors) = timeline_series_plan();
        assert_eq!(
            metrics,
            &[ids::CPU_TOTAL, ids::CPU_KERNEL, ids::CPU_USER][..]
        );
        assert_eq!(labels, &["Total", "Kernel", "User"][..]);
        assert_eq!(
            colors,
            &[SeriesColor::Blue, SeriesColor::Mauve, SeriesColor::Teal][..]
        );
        for presentation in ChartPresentation::ALL {
            assert_eq!(
                uses_petal_slices(presentation),
                presentation == ChartPresentation::Donut,
                "{presentation:?}"
            );
        }
    }

    #[test]
    fn eight_core_cards_stay_inside_content_at_760_window_width() {
        let content_width = 520.0;
        let layout = layout_for(
            content_width,
            8,
            4,
            crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT,
        );
        assert_eq!(layout.cores.cards.len(), 8);
        assert_eq!(
            layout
                .cores
                .cards
                .iter()
                .map(|card| card.left)
                .fold(0.0_f32, f32::min),
            0.0
        );
        assert!(layout.processes.card.top > layout.chart.bottom);
        for card in &layout.cores.cards {
            assert!(card.left >= 0.0);
            assert!(card.right <= content_width + 1e-3);
            assert!(card.top >= layout.processes.card.bottom);
            assert!(card.bottom <= layout.cores.title.top + layout.cores.height + 1e-3);
        }
        assert!(layout
            .cores
            .cards
            .iter()
            .all(|card| card.bottom <= layout.content_height));
    }
}
