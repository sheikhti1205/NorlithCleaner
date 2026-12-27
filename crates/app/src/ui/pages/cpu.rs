//! CPU page: summary cards, total-activity chart, per-core cards and top
//! processes by CPU.

use norlith_core::metrics::{MetricId, MetricUnit, Provenance, Range, Series, SeriesPoint};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::sampler::telemetry::{ids, CoreReading, MetricEntry};
use crate::state::Page;
use crate::ui::charts::{ChartBucketMeta, ChartInput, ChartPresentation, SeriesColor};
use crate::ui::tokens::{SPACE_2, SPACE_3};
use crate::ui::widgets::{rect, Canvas};

use super::{
    chart_controls_layout, chart_resize_hits, chart_resize_layout, clamped_chart_height,
    control_hits, core_section_layout, draw_chart_card, draw_core_section,
    draw_metric_card_entrance, draw_page_heading, draw_process_table, grid_layout, metric_entry,
    page_header_layout, process_table_hits, process_table_layout_with_actions, screen_rect,
    timeline_chart_for_metrics, timeline_metrics_for_page, visible_process_count,
    ChartControlsLayout, ChartResizeLayout, CoreSectionLayout, GridLayout, HitRegion, PageContext,
    PageOutput, ProcessEmphasis, ProcessTableLayout, BOTTOM_PADDING, SECTION_GAP,
    SUMMARY_CARD_HEIGHT, SUMMARY_CARD_MIN_WIDTH,
};

const SUMMARY_CARDS: usize = 4;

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

/// Measured content-space geometry of the CPU page.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuLayout {
    pub header: D2D_RECT_F,
    pub summary: GridLayout,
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
    let processes = process_table_layout_with_actions(width, y, process_count);
    y = processes.card.bottom + SECTION_GAP;
    let cores = core_section_layout(width, y, core_count);
    let content_height = cores.title.top + cores.height + BOTTOM_PADDING;
    CpuLayout {
        header,
        summary,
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

/// Paints the CPU page and returns its content height and hit regions.
pub fn draw(canvas: &Canvas<'_>, context: &PageContext<'_>) -> PageOutput {
    let measured = layout(context);
    draw_page_heading(canvas, context);

    let cards: [(&'static str, &MetricEntry); SUMMARY_CARDS] = [
        ("CPU", &context.telemetry.cpu.total),
        ("Kernel", &context.telemetry.cpu.kernel),
        ("User", &context.telemetry.cpu.user),
        ("Max core", &context.telemetry.cpu.max_core),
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
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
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
    fn narrow_layout_wraps_summary_cards_and_core_grid() {
        let layout = layout_for(300.0, 6, 2, crate::ui::pages::CHART_CARD_DEFAULT_HEIGHT);
        assert_eq!(layout.summary.cards.len(), SUMMARY_CARDS);
        for card in &layout.summary.cards {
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
