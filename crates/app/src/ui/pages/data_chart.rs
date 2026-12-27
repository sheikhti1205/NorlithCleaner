//! Shared chart presentation controls and compact data visualizations for the
//! Usage history and Activity pages. Every section chooses its own presentation
//! from the same full set of modes, and renders honest List/Bars/Line/Area/
//! Dotted/Petals/Spark/Combo views over the section's real rows.

use norlith_core::chart::Point;
use norlith_core::memory::MemoryDisplay;
use norlith_core::metrics::MetricUnit;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::state::PageCommand;
use crate::ui::charts::{
    self, ChartMotion, ChartPresentation, DonutHover, DonutSlice, SeriesColor,
};
use crate::ui::focus::FocusId;
use crate::ui::tokens::{RADIUS_CONTROL, RADIUS_SMALL, SPACE_2, SPACE_3, TYPE_CAPTION, TYPE_SMALL};
use crate::ui::widgets::{brush_ref, height, rect, segment_rect, width, Canvas, TextAlign};

use super::{add_hit, screen_rect, Action, HitRegion, PageContext};

/// Height reserved for one List/Bars row with explicit, non-overlapping lines.
pub const VISUAL_ROW_HEIGHT: f32 = 48.0;
/// Minimum height reserved for a plotted chart body (Line, Area, Dotted, Petals, Spark, Combo).
pub const CHART_BODY_HEIGHT: f32 = 190.0;
/// Height of the selector's single row and gap between wrapped selector rows.
pub const SELECTOR_ROW_HEIGHT: f32 = 28.0;
pub const SELECTOR_ROW_GAP: f32 = 4.0;
/// Minimum width reserved per selector segment before rows wrap.
const SELECTOR_SEGMENT_MIN_WIDTH: f32 = 52.0;
/// Top-5 rows plus an aggregated Other row where the section is a whole.
pub const TOP_ITEMS: usize = 5;
/// Height of the "N more" line below a capped section.
pub const MORE_LINE_HEIGHT: f32 = 20.0;

/// A section that owns its own chart presentation state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataChartSection {
    UsageTimelineApps,
    UsageTimelineSessions,
    UsageTopApps,
    UsageSessions,
    UsageBattery,
    UsageComparison,
    UsageDays,
    UsageMetrics,
    UsageActivity,
    ActivityCleanupRuns,
    ActivitySchedules,
}

impl DataChartSection {
    pub const ALL: [DataChartSection; 11] = [
        DataChartSection::UsageTimelineApps,
        DataChartSection::UsageTimelineSessions,
        DataChartSection::UsageTopApps,
        DataChartSection::UsageSessions,
        DataChartSection::UsageBattery,
        DataChartSection::UsageComparison,
        DataChartSection::UsageDays,
        DataChartSection::UsageMetrics,
        DataChartSection::UsageActivity,
        DataChartSection::ActivityCleanupRuns,
        DataChartSection::ActivitySchedules,
    ];
    pub const COUNT: usize = 11;

    pub const fn index(self) -> usize {
        match self {
            DataChartSection::UsageTimelineApps => 0,
            DataChartSection::UsageTimelineSessions => 1,
            DataChartSection::UsageTopApps => 2,
            DataChartSection::UsageSessions => 3,
            DataChartSection::UsageBattery => 4,
            DataChartSection::UsageComparison => 5,
            DataChartSection::UsageDays => 6,
            DataChartSection::UsageMetrics => 7,
            DataChartSection::UsageActivity => 8,
            DataChartSection::ActivityCleanupRuns => 9,
            DataChartSection::ActivitySchedules => 10,
        }
    }

    /// Default presentation: usage sections start as bars, Activity sections
    /// start as the readable list of real runs/schedules.
    pub const fn default_mode(self) -> DataChartMode {
        match self {
            DataChartSection::ActivityCleanupRuns | DataChartSection::ActivitySchedules => {
                DataChartMode::List
            }
            _ => DataChartMode::Bars,
        }
    }

    /// Focus id registered in the page's focus metadata.
    pub const fn focus_id(self) -> FocusId {
        match self {
            DataChartSection::UsageTimelineApps => FocusId::new("page-usage-chart-timeline-apps"),
            DataChartSection::UsageTimelineSessions => {
                FocusId::new("page-usage-chart-timeline-sessions")
            }
            DataChartSection::UsageTopApps => FocusId::new("page-usage-chart-top-apps"),
            DataChartSection::UsageSessions => FocusId::new("page-usage-chart-sessions"),
            DataChartSection::UsageBattery => FocusId::new("page-usage-chart-battery"),
            DataChartSection::UsageComparison => FocusId::new("page-usage-chart-comparison"),
            DataChartSection::UsageDays => FocusId::new("page-usage-chart-days"),
            DataChartSection::UsageMetrics => FocusId::new("page-usage-chart-metrics"),
            DataChartSection::UsageActivity => FocusId::new("page-usage-chart-activity"),
            DataChartSection::ActivityCleanupRuns => FocusId::new("page-activity-chart-runs"),
            DataChartSection::ActivitySchedules => FocusId::new("page-activity-chart-schedules"),
        }
    }

    /// Stable key used for motion and donut hover emphasis.
    pub const fn key(self) -> &'static str {
        match self {
            DataChartSection::UsageTimelineApps => "usage-timeline-apps",
            DataChartSection::UsageTimelineSessions => "usage-timeline-sessions",
            DataChartSection::UsageTopApps => "usage-top-apps",
            DataChartSection::UsageSessions => "usage-sessions",
            DataChartSection::UsageBattery => "usage-battery",
            DataChartSection::UsageComparison => "usage-comparison",
            DataChartSection::UsageDays => "usage-days",
            DataChartSection::UsageMetrics => "usage-metrics",
            DataChartSection::UsageActivity => "usage-activity",
            DataChartSection::ActivityCleanupRuns => "activity-runs",
            DataChartSection::ActivitySchedules => "activity-schedules",
        }
    }
}

/// Full chart presentation options offered by every data section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataChartMode {
    List,
    Bars,
    Line,
    Area,
    Dotted,
    Petals,
    Spark,
    Combo,
}

/// Display order for the per-section selector.
pub const DATA_CHART_MODES: [DataChartMode; 8] = [
    DataChartMode::List,
    DataChartMode::Bars,
    DataChartMode::Line,
    DataChartMode::Area,
    DataChartMode::Dotted,
    DataChartMode::Petals,
    DataChartMode::Spark,
    DataChartMode::Combo,
];

impl DataChartMode {
    pub fn label(self) -> &'static str {
        match self {
            DataChartMode::List => "List",
            DataChartMode::Bars => "Bars",
            DataChartMode::Line => "Line",
            DataChartMode::Area => "Area",
            DataChartMode::Dotted => "Dotted",
            DataChartMode::Petals => "Petals",
            DataChartMode::Spark => "Spark",
            DataChartMode::Combo => "Combo",
        }
    }

    /// Short help text shown when a selector segment is hovered.
    pub fn description(self) -> &'static str {
        match self {
            DataChartMode::List => "Readable rows with label, value and detail; no plotted axis.",
            DataChartMode::Bars => {
                "Horizontal bars sized by each row's share of the largest value."
            }
            DataChartMode::Line => "Connected line plot of each row's numeric value.",
            DataChartMode::Area => "Line plot with the area under the line filled.",
            DataChartMode::Dotted => "Dashed trend line with point markers.",
            DataChartMode::Petals => {
                "Radial wedges sized by value, like a donut of each row's share."
            }
            DataChartMode::Spark => "Compact trend sparkline without axis labels.",
            DataChartMode::Combo => "Bars with a trend line drawn over them.",
        }
    }

    pub fn next(self) -> DataChartMode {
        let index = DATA_CHART_MODES
            .iter()
            .position(|mode| *mode == self)
            .unwrap_or(0);
        DATA_CHART_MODES[(index + 1) % DATA_CHART_MODES.len()]
    }
}

/// How a chart section formats its values and axis ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartValueFormat {
    Unit(MetricUnit),
    /// Binary memory sizes using the app-wide `MemoryDisplay` labels.
    BinaryBytes,
}

impl ChartValueFormat {
    pub fn format_value(self, value: f64) -> String {
        match self {
            ChartValueFormat::Unit(unit) => unit.format_value(value),
            ChartValueFormat::BinaryBytes => {
                if !value.is_finite() {
                    return MetricUnit::Text.format_value(value);
                }
                let text = MemoryDisplay::format_bytes(value.abs().round() as u64);
                if value < 0.0 {
                    format!("-{text}")
                } else {
                    text
                }
            }
        }
    }
}

/// One visual row shared by Usage history and Activity cards.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualRow {
    pub label: String,
    pub value: String,
    pub detail: String,
    /// Relative fill for Bars; None when the row is not a share of a maximum.
    pub fraction: Option<f32>,
    /// Numeric magnitude used by Line/Area/Dotted/Petals/Spark/Combo plots.
    /// Signed quantities are stored as absolute magnitudes and keep their sign
    /// in `value`/`detail`, so a plot never hides direction.
    pub amount: Option<f64>,
}

impl VisualRow {
    pub fn new(
        label: impl Into<String>,
        value: impl Into<String>,
        detail: impl Into<String>,
        fraction: Option<f32>,
        amount: Option<f64>,
    ) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            detail: detail.into(),
            fraction,
            amount: amount.filter(|value| value.is_finite()).map(f64::abs),
        }
    }
}

/// Numeric values in row order; non-finite or absent amounts stay None.
pub fn numeric_amounts(rows: &[VisualRow]) -> Vec<Option<f64>> {
    rows.iter()
        .map(|row| {
            row.amount
                .filter(|value| value.is_finite())
                .map(|value| value.max(0.0))
        })
        .collect()
}

/// Positive amounts in row order with their row index, for Petals slices.
pub fn petal_values(rows: &[VisualRow]) -> Vec<(usize, f64)> {
    numeric_amounts(rows)
        .into_iter()
        .enumerate()
        .filter_map(|(index, amount)| {
            amount
                .filter(|value| *value > 0.0)
                .map(|value| (index, value))
        })
        .collect()
}

/// Height of the selector block for the available width; wraps to extra rows
/// on narrow cards so no segment text is squeezed into overlapping controls.
pub fn selector_height(available_width: f32) -> f32 {
    let width = available_width.max(0.0);
    let per_row =
        ((width / SELECTOR_SEGMENT_MIN_WIDTH).floor() as usize).clamp(2, DATA_CHART_MODES.len());
    let rows = (DATA_CHART_MODES.len() + per_row - 1) / per_row;
    rows as f32 * SELECTOR_ROW_HEIGHT + rows.saturating_sub(1) as f32 * SELECTOR_ROW_GAP
}

/// One wrapped selector row with its segment rects.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectorRow {
    pub bounds: D2D_RECT_F,
    pub segments: Vec<(DataChartMode, D2D_RECT_F)>,
}

/// Splits a selector rect into wrapped rows of non-overlapping segments.
pub fn selector_rows(bounds: D2D_RECT_F) -> Vec<SelectorRow> {
    let available = width(bounds).max(0.0);
    if available <= 0.0 || height(bounds) <= 0.0 {
        return Vec::new();
    }
    let per_row = ((available / SELECTOR_SEGMENT_MIN_WIDTH).floor() as usize)
        .clamp(2, DATA_CHART_MODES.len());
    let row_count = (DATA_CHART_MODES.len() + per_row - 1) / per_row;
    let mut rows = Vec::with_capacity(row_count);
    for row_index in 0..row_count {
        let start = row_index * per_row;
        let end = (start + per_row).min(DATA_CHART_MODES.len());
        let top = bounds.top + row_index as f32 * (SELECTOR_ROW_HEIGHT + SELECTOR_ROW_GAP);
        let row_bounds = rect(
            bounds.left,
            top,
            bounds.right,
            (top + SELECTOR_ROW_HEIGHT).min(bounds.bottom),
        );
        if height(row_bounds) <= 0.0 {
            continue;
        }
        let count = end - start;
        let segments = (start..end)
            .filter_map(|index| {
                segment_rect(row_bounds, index - start, count)
                    .map(|segment| (DATA_CHART_MODES[index], segment))
            })
            .collect();
        rows.push(SelectorRow {
            bounds: row_bounds,
            segments,
        });
    }
    rows
}

fn hovered_mode(context: &PageContext<'_>, section: DataChartSection) -> Option<DataChartMode> {
    match context.hover {
        Some(Action::Command(PageCommand::SetDataChartMode {
            section: hovered_section,
            mode,
        })) if hovered_section == section => Some(mode),
        _ => None,
    }
}

/// Paints one section's full presentation selector.
pub fn draw_mode_selector(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    section: DataChartSection,
    bounds: D2D_RECT_F,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let selected = context.shell.data_chart_mode(section);
    let hovered = hovered_mode(context, section);
    for row in selector_rows(bounds) {
        if width(row.bounds) <= 0.0 || height(row.bounds) <= 0.0 {
            continue;
        }
        canvas.fill_round(row.bounds, RADIUS_CONTROL, brush_ref(&canvas.brushes.track));
        for (mode, segment) in row.segments {
            if mode == selected {
                canvas.fill_round(
                    segment,
                    RADIUS_SMALL,
                    brush_ref(&canvas.brushes.accent_soft),
                );
                canvas.stroke_round(
                    segment,
                    RADIUS_SMALL,
                    brush_ref(&canvas.brushes.accent),
                    1.0,
                );
            } else if hovered == Some(mode) {
                canvas.fill_round(segment, RADIUS_SMALL, brush_ref(&canvas.brushes.card_hover));
            }
            let label = charts::fit_text(mode.label(), (width(segment) - 4.0).max(0.0), TYPE_SMALL);
            let brush = if mode == selected || hovered == Some(mode) {
                brush_ref(&canvas.brushes.ink)
            } else {
                brush_ref(&canvas.brushes.muted)
            };
            canvas.text_centered(
                &label,
                segment,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                brush,
            );
        }
    }
    if context.focused == Some(section.focus_id()) {
        canvas.focus_ring(bounds, RADIUS_CONTROL);
    }
}

/// Tooltip area and anchor for the hovered mode segment.
fn mode_tooltip_placement(segment: D2D_RECT_F, viewport: D2D_RECT_F) -> (D2D_RECT_F, Point) {
    let anchor = Point::new(
        (segment.left + width(segment) * 0.5) as f64,
        (segment.top + height(segment) * 0.5) as f64,
    );
    (viewport, anchor)
}

/// Paints the help tooltip for a hovered selector segment, above the chart body.
pub fn draw_mode_tooltip(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    section: DataChartSection,
    bounds: D2D_RECT_F,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let Some(mode) = hovered_mode(context, section) else {
        return;
    };
    let Some(segment) = selector_rows(bounds)
        .into_iter()
        .flat_map(|row| row.segments)
        .find_map(|(segment_mode, segment)| (segment_mode == mode).then_some(segment))
    else {
        return;
    };
    let (area, anchor) = mode_tooltip_placement(segment, context.viewport);
    charts::draw_tooltip(canvas, area, anchor, mode.label(), mode.description());
}

/// Adds hit regions for every selector segment in one section.
pub fn selector_hits(
    hits: &mut Vec<HitRegion>,
    context: &PageContext<'_>,
    section: DataChartSection,
    bounds: D2D_RECT_F,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    for row in selector_rows(bounds) {
        for (mode, segment) in row.segments {
            add_hit(
                hits,
                context,
                segment,
                Action::Command(PageCommand::SetDataChartMode { section, mode }),
                Some(section.focus_id()),
            );
        }
    }
}

/// Height of a section body for the chosen mode and row count. List and Bars
/// fit one row per entry, plotted chart modes reserve at least
/// `CHART_BODY_HEIGHT`, and empty sections reserve a compact state height.
pub fn body_height(mode: DataChartMode, row_count: usize) -> f32 {
    if row_count == 0 {
        56.0
    } else if matches!(mode, DataChartMode::List | DataChartMode::Bars) {
        row_count as f32 * VISUAL_ROW_HEIGHT
    } else {
        (row_count as f32 * VISUAL_ROW_HEIGHT).max(CHART_BODY_HEIGHT)
    }
}

/// Row rects inside a section body, spaced at VISUAL_ROW_HEIGHT. Zero rows
/// produce no row rects.
pub fn body_rows(bounds: D2D_RECT_F, row_count: usize) -> Vec<D2D_RECT_F> {
    (0..row_count)
        .map(|index| {
            let top = bounds.top + index as f32 * VISUAL_ROW_HEIGHT;
            rect(
                bounds.left,
                top,
                bounds.right,
                (top + VISUAL_ROW_HEIGHT).min(bounds.bottom),
            )
        })
        .collect()
}

fn series_color_for(index: usize) -> SeriesColor {
    match index % 7 {
        0 => SeriesColor::Blue,
        1 => SeriesColor::Teal,
        2 => SeriesColor::Mauve,
        3 => SeriesColor::Slate,
        4 => SeriesColor::Amber,
        5 => SeriesColor::Rose,
        _ => SeriesColor::Mint,
    }
}

/// Shared inset row surface for one List/Bars data row: full row width with a
/// small vertical gap so adjacent rows read as nested rows in their group card.
pub fn visual_row_surface(bounds: D2D_RECT_F) -> D2D_RECT_F {
    rect(
        bounds.left,
        bounds.top + 2.0,
        bounds.right,
        bounds.bottom - 2.0,
    )
}

/// Content bounds inside a visual row surface, inset horizontally so text and
/// bars clear the rounded corners.
pub fn visual_row_content(bounds: D2D_RECT_F) -> D2D_RECT_F {
    let surface = visual_row_surface(bounds);
    rect(
        surface.left + SPACE_3,
        bounds.top + 2.0,
        (surface.right - SPACE_3).max(surface.left + SPACE_3),
        bounds.bottom - 2.0,
    )
}

/// Draws one List/Bars row with explicit non-overlapping label, value, bar and
/// detail bounds.
pub fn draw_visual_row(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    row: &VisualRow,
    mode: DataChartMode,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    canvas.nested_row(visual_row_surface(bounds), false, false);
    let content = visual_row_content(bounds);
    let line_top = bounds.top + 2.0;
    let line_bottom = (line_top + 18.0).min(bounds.bottom);
    let line_bounds = rect(content.left, line_top, content.right, line_bottom);
    let gap = SPACE_2;
    let value_width = (width(content) * 0.30)
        .clamp(64.0, 150.0)
        .min((width(content) - 48.0).max(0.0));
    let value_left = (content.right - value_width).max(content.left);
    let label_right = (value_left - gap).max(content.left);
    let label_bounds = rect(
        content.left,
        line_bounds.top,
        label_right,
        line_bounds.bottom,
    );
    let value_bounds = rect(
        value_left,
        line_bounds.top,
        content.right,
        line_bounds.bottom,
    );
    if width(label_bounds) > 0.0 {
        let label = charts::fit_text(&row.label, width(label_bounds), TYPE_SMALL);
        let _ = canvas.text(
            &label,
            label_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.ink),
        );
    }
    if width(value_bounds) > 0.0 {
        let value = charts::fit_text(&row.value, width(value_bounds), TYPE_SMALL);
        let _ = canvas.text(
            &value,
            value_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Trailing,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
    let detail_top;
    if mode == DataChartMode::Bars {
        if let Some(fraction) = row.fraction {
            let track_top = line_bounds.bottom + 4.0;
            let track_bottom = (track_top + 6.0).min(bounds.bottom);
            let track = rect(content.left, track_top, content.right, track_bottom);
            canvas.fill_round(track, RADIUS_SMALL, brush_ref(&canvas.brushes.track));
            let fraction = if fraction.is_finite() {
                fraction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if fraction > 0.0 && width(track) > 0.0 {
                let fill = rect(
                    track.left,
                    track.top,
                    track.left + width(track) * fraction,
                    track.bottom,
                );
                canvas.fill_round(fill, RADIUS_SMALL, brush_ref(&canvas.brushes.accent));
            }
            detail_top = track_bottom + 3.0;
        } else {
            detail_top = line_bounds.bottom + 4.0;
        }
    } else {
        detail_top = line_bounds.bottom + 4.0;
    }
    let detail_bottom = (bounds.bottom - 2.0).max(detail_top);
    let detail_bounds = rect(content.left, detail_top, content.right, detail_bottom);
    if height(detail_bounds) > 0.0 && !row.detail.is_empty() {
        let detail = charts::fit_text(&row.detail, width(detail_bounds), TYPE_CAPTION);
        canvas.text_caption(&detail, detail_bounds, brush_ref(&canvas.brushes.muted));
    }
}

fn format_amount(value: f64, format: ChartValueFormat) -> String {
    format.format_value(value)
}

fn hovered_plot_index(plot: D2D_RECT_F, count: usize, mouse: Option<(f32, f32)>) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let (mouse_x, mouse_y) = mouse?;
    if mouse_x < plot.left || mouse_x > plot.right || mouse_y < plot.top || mouse_y > plot.bottom {
        return None;
    }
    let slot = width(plot) / count as f32;
    let relative = ((mouse_x - plot.left) / slot.max(0.001)).floor() as isize;
    Some(relative.clamp(0, count as isize - 1) as usize)
}

fn draw_plot_chart(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    rows: &[VisualRow],
    mode: DataChartMode,
    format: ChartValueFormat,
    mouse: Option<(f32, f32)>,
) {
    let amounts = numeric_amounts(rows);
    if !amounts.iter().any(Option::is_some) {
        charts::draw_unavailable_state(
            canvas,
            bounds,
            "This section has no numeric values to plot.",
        );
        return;
    }
    let max = amounts
        .iter()
        .filter_map(|value| *value)
        .fold(0.0_f64, f64::max);
    let scale = if max > 0.0 { max } else { 1.0 };
    let y_axis_width = if mode == DataChartMode::Spark {
        0.0
    } else {
        44.0_f32.min(width(bounds) * 0.28)
    };
    let x_label_height = 18.0_f32.min(height(bounds) * 0.25);
    let plot = rect(
        bounds.left + y_axis_width,
        bounds.top + 4.0,
        bounds.right,
        (bounds.bottom - x_label_height).max(bounds.top + 16.0),
    );
    if width(plot) <= 0.0 || height(plot) <= 0.0 {
        return;
    }
    let plot_height = height(plot);
    let y_for = |value: f64| -> f32 {
        let fraction = (value / scale).clamp(0.0, 1.0) as f32;
        plot.bottom - plot_height * fraction
    };
    // Horizontal grid lines and y-axis ticks.
    if mode != DataChartMode::Spark {
        for tick in 0..=2 {
            let fraction = tick as f64 / 2.0;
            let y = y_for(scale * fraction);
            canvas.line(
                plot.left,
                y,
                plot.right,
                y,
                1.0,
                brush_ref(&canvas.brushes.border),
            );
            let label = charts::fit_text(
                &format_amount(scale * fraction, format),
                (y_axis_width - 4.0).max(0.0),
                TYPE_CAPTION,
            );
            let label_bounds = rect(
                bounds.left,
                (y - 8.0).max(bounds.top),
                (plot.left - 4.0).max(bounds.left),
                (y + 8.0).min(bounds.bottom),
            );
            if width(label_bounds) > 0.0 {
                let _ = canvas.text(
                    &label,
                    label_bounds,
                    TYPE_CAPTION,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Trailing,
                    true,
                    brush_ref(&canvas.brushes.muted),
                );
            }
        }
    }
    let count = rows.len();
    let slot = width(plot) / count as f32;
    let x_center = |index: usize| plot.left + slot * (index as f32 + 0.5);
    let point_y = |index: usize| amounts[index].map(y_for);

    // Combo overlays bars under the line.
    if mode == DataChartMode::Combo {
        let bar_width = (slot * 0.42).clamp(2.0, 28.0);
        for (index, amount) in amounts.iter().enumerate() {
            let Some(value) = amount else {
                continue;
            };
            let center = x_center(index);
            let top = y_for(*value);
            let bar = rect(
                (center - bar_width * 0.5).max(plot.left),
                top.min(plot.bottom),
                (center + bar_width * 0.5).min(plot.right),
                plot.bottom,
            );
            if height(bar) > 0.0 {
                canvas.fill_round(bar, RADIUS_SMALL, brush_ref(&canvas.brushes.accent_soft));
            }
        }
    }

    // Area fill under consecutive numeric points.
    if mode == DataChartMode::Area {
        let strips = (width(plot) / 2.0).ceil().clamp(1.0, 160.0) as usize;
        for strip in 0..strips {
            let x = plot.left + width(plot) * (strip as f32 + 0.5) / strips as f32;
            let relative = (x - plot.left) / slot.max(0.001);
            let left_index = relative.floor() as usize;
            if left_index + 1 >= count {
                continue;
            }
            let (Some(left_value), Some(right_value)) =
                (amounts[left_index], amounts[left_index + 1])
            else {
                continue;
            };
            let t = (relative - left_index as f32).clamp(0.0, 1.0);
            let value = left_value + (right_value - left_value) * f64::from(t);
            let top = y_for(value);
            if top < plot.bottom {
                canvas.fill_round(
                    rect(x, top, (x + 2.0).min(plot.right), plot.bottom),
                    0.0,
                    brush_ref(&canvas.brushes.accent_soft),
                );
            }
        }
    }

    // Lines and markers.
    {
        let line_width = if mode == DataChartMode::Spark {
            1.5
        } else {
            2.0
        };
        for index in 0..count.saturating_sub(1) {
            let (Some(y1), Some(y2)) = (point_y(index), point_y(index + 1)) else {
                continue;
            };
            let x1 = x_center(index);
            let x2 = x_center(index + 1);
            if mode == DataChartMode::Dotted {
                let steps = 7;
                for step in 0..steps {
                    if step % 2 == 0 {
                        continue;
                    }
                    let t1 = step as f32 / steps as f32;
                    let t2 = (step as f32 + 0.7) / steps as f32;
                    let ax = x1 + (x2 - x1) * t1;
                    let ay = y1 + (y2 - y1) * t1;
                    let bx = x1 + (x2 - x1) * t2;
                    let by = y1 + (y2 - y1) * t2;
                    canvas.line(
                        ax,
                        ay,
                        bx,
                        by,
                        line_width,
                        brush_ref(&canvas.brushes.accent),
                    );
                }
            } else {
                canvas.line(
                    x1,
                    y1,
                    x2,
                    y2,
                    line_width,
                    brush_ref(&canvas.brushes.accent),
                );
            }
        }
        for index in 0..count {
            if let Some(y) = point_y(index) {
                let radius = if mode == DataChartMode::Dotted {
                    2.4
                } else {
                    2.8
                };
                canvas.fill_circle(
                    x_center(index),
                    y,
                    radius,
                    brush_ref(&canvas.brushes.accent),
                );
            }
        }
    }

    // Category labels, one slot per row, fitted so neighbours never collide.
    let label_top = plot.bottom + 2.0;
    for (index, row) in rows.iter().enumerate() {
        let left = plot.left + slot * index as f32;
        let right = plot.left + slot * (index + 1) as f32;
        let label_bounds = rect(
            left + 1.0,
            label_top,
            (right - 1.0).max(left + 1.0),
            bounds.bottom,
        );
        if width(label_bounds) <= 0.0 {
            continue;
        }
        let label = charts::fit_text(&row.label, width(label_bounds), TYPE_CAPTION);
        canvas.text_centered(
            &label,
            label_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            brush_ref(&canvas.brushes.muted),
        );
    }

    // Hover highlight and compact tooltip.
    if let Some(index) = hovered_plot_index(plot, count, mouse) {
        let center = x_center(index);
        canvas.line(
            center,
            plot.top,
            center,
            plot.bottom,
            1.0,
            brush_ref(&canvas.brushes.accent),
        );
        if let Some(y) = point_y(index) {
            canvas.fill_circle(center, y, 3.5, brush_ref(&canvas.brushes.accent));
        }
        let row = &rows[index];
        let tooltip_width = (width(bounds) * 0.5).clamp(120.0, 220.0).min(width(bounds));
        let tooltip = rect(
            bounds.left + 4.0,
            bounds.top + 4.0,
            (bounds.left + 4.0 + tooltip_width).min(bounds.right),
            (bounds.top + 46.0).min(bounds.bottom),
        );
        if width(tooltip) > 0.0 && height(tooltip) > 0.0 {
            canvas.fill_round(tooltip, RADIUS_SMALL, brush_ref(&canvas.brushes.card_alt));
            canvas.stroke_round(
                tooltip,
                RADIUS_SMALL,
                brush_ref(&canvas.brushes.border),
                1.0,
            );
            let inner = rect(
                tooltip.left + SPACE_2,
                tooltip.top + 2.0,
                (tooltip.right - SPACE_2).max(tooltip.left + SPACE_2),
                tooltip.bottom - 2.0,
            );
            let line_one = rect(
                inner.left,
                inner.top,
                inner.right,
                (inner.top + 18.0).min(inner.bottom),
            );
            let line_two = rect(
                inner.left,
                (inner.top + 20.0).min(inner.bottom),
                inner.right,
                inner.bottom,
            );
            let title = format!("{}  {}", row.label, row.value);
            let title = charts::fit_text(&title, width(line_one), TYPE_CAPTION);
            canvas.text_caption(&title, line_one, brush_ref(&canvas.brushes.ink));
            let detail = charts::fit_text(&row.detail, width(line_two), TYPE_CAPTION);
            canvas.text_caption(&detail, line_two, brush_ref(&canvas.brushes.muted));
        }
    }
}

fn draw_empty_message(canvas: &Canvas<'_>, bounds: D2D_RECT_F, message: &str) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let label = charts::fit_text(message, width(bounds), TYPE_SMALL);
    canvas.text_centered(
        &label,
        bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        brush_ref(&canvas.brushes.faint),
    );
}

/// Draws a section body in the active mode: List/Bars rows, Petals donut, or
/// Line/Area/Dotted/Spark/Combo plot. Empty and unavailable states stay honest.
#[allow(clippy::too_many_arguments)]
pub fn draw_section_body(
    canvas: &Canvas<'_>,
    context: &PageContext<'_>,
    section: DataChartSection,
    body_world: D2D_RECT_F,
    row_worlds: &[D2D_RECT_F],
    rows: &[VisualRow],
    mode: DataChartMode,
    format: ChartValueFormat,
    empty_message: &str,
) {
    let body = screen_rect(context.viewport, body_world, context.scroll_offset);
    if width(body) <= 0.0 || height(body) <= 0.0 {
        return;
    }
    if rows.is_empty() {
        draw_empty_message(canvas, body, empty_message);
        return;
    }
    match mode {
        DataChartMode::List | DataChartMode::Bars => {
            for (row_world, row) in row_worlds.iter().zip(rows.iter()) {
                let bounds = screen_rect(context.viewport, *row_world, context.scroll_offset);
                if bounds.bottom <= body.top || bounds.top >= body.bottom {
                    continue;
                }
                draw_visual_row(canvas, bounds, row, mode);
            }
        }
        DataChartMode::Petals => {
            let slices: Vec<DonutSlice<'_>> = petal_values(rows)
                .into_iter()
                .map(|(index, value)| DonutSlice {
                    label: rows[index].label.as_str(),
                    value,
                    color: series_color_for(index),
                })
                .collect();
            if slices.is_empty() {
                charts::draw_unavailable_state(
                    canvas,
                    body,
                    "No positive numeric values to show as Petals.",
                );
                return;
            }
            let motion =
                ChartMotion::from_state(context.motion, context.now_ms, ChartPresentation::Donut);
            charts::draw_donut_chart(
                canvas,
                body,
                &slices,
                |value| format.format_value(value),
                motion.reveal,
                context.mouse,
                Some(DonutHover {
                    motion: context.motion,
                    now_ms: context.now_ms,
                    key: section.key(),
                }),
            );
        }
        _ => draw_plot_chart(canvas, body, rows, mode, format, context.mouse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
        rect(left, top, right, bottom)
    }

    #[test]
    fn every_data_chart_focus_id_is_registered_in_page_focus_order() {
        for section in DataChartSection::ALL {
            let page = match section {
                DataChartSection::ActivityCleanupRuns | DataChartSection::ActivitySchedules => {
                    crate::state::Page::Activity
                }
                _ => crate::state::Page::Usage,
            };
            assert!(
                super::super::focus_order(page).contains(&section.focus_id()),
                "missing focus id for {section:?}"
            );
        }
    }

    #[test]
    fn every_section_has_a_unique_focus_id_and_default_mode() {
        let mut focus_ids = Vec::new();
        for section in DataChartSection::ALL {
            let focus = section.focus_id();
            assert!(!focus_ids.contains(&focus));
            focus_ids.push(focus);
            assert!(DataChartSection::ALL[section.index()] == section);
            assert!(DATA_CHART_MODES.contains(&section.default_mode()));
        }
        assert_eq!(focus_ids.len(), DataChartSection::COUNT);
    }

    #[test]
    fn selector_wraps_into_non_overlapping_segments_at_every_width() {
        for width_value in [760.0_f32, 420.0, 240.0, 160.0, 80.0] {
            let selector = bounds(
                10.0,
                20.0,
                10.0 + width_value,
                20.0 + selector_height(width_value),
            );
            let rows = selector_rows(selector);
            assert!(!rows.is_empty());
            let segments: Vec<(DataChartMode, D2D_RECT_F)> = rows
                .iter()
                .flat_map(|row| row.segments.iter().copied())
                .collect();
            assert_eq!(segments.len(), DATA_CHART_MODES.len());
            for (mode, segment) in &segments {
                assert!(segment.left >= selector.left - 0.001);
                assert!(segment.right <= selector.right + 0.001);
                assert!(segment.top >= selector.top - 0.001);
                assert!(segment.bottom <= selector.bottom + 0.001);
                assert!(segment.right > segment.left);
                assert!(segment.bottom > segment.top);
                assert!(!mode.label().is_empty());
            }
            for (index, first) in segments.iter().enumerate() {
                for second in segments.iter().skip(index + 1) {
                    let overlap_x =
                        first.1.right.min(second.1.right) - first.1.left.max(second.1.left);
                    let overlap_y =
                        first.1.bottom.min(second.1.bottom) - first.1.top.max(second.1.top);
                    assert!(!(overlap_x > 0.01 && overlap_y > 0.01));
                }
            }
        }
    }

    #[test]
    fn chart_modes_cover_list_bars_line_area_dotted_petals_spark_and_combo() {
        let labels: Vec<&str> = DATA_CHART_MODES.iter().map(|mode| mode.label()).collect();
        assert_eq!(
            labels,
            vec!["List", "Bars", "Line", "Area", "Dotted", "Petals", "Spark", "Combo"]
        );
        assert_eq!(DataChartMode::List.next(), DataChartMode::Bars);
        assert_eq!(DataChartMode::Combo.next(), DataChartMode::List);
    }

    #[test]
    fn mode_help_text_explains_every_presentation_and_fits_a_tooltip() {
        let mut seen: Vec<&str> = Vec::new();
        for mode in DATA_CHART_MODES {
            let description = mode.description();
            assert!(!description.is_empty(), "missing help text for {mode:?}");
            assert!(
                !seen.contains(&description),
                "duplicate help text for {mode:?}"
            );
            seen.push(description);
            let (width, height) = charts::tooltip_size(mode.label(), description);
            assert!(width > 0.0 && width <= 360.0);
            assert!(height > 0.0 && height <= 200.0);
        }
        assert!(DataChartMode::List.description().contains("rows"));
        assert!(DataChartMode::Bars.description().contains("bars"));
        assert!(DataChartMode::Line.description().contains("line"));
        assert!(DataChartMode::Area.description().contains("area"));
        assert!(DataChartMode::Dotted.description().contains("Dashed"));
        assert!(DataChartMode::Petals.description().contains("wedges"));
        assert!(DataChartMode::Spark.description().contains("sparkline"));
        assert!(DataChartMode::Combo.description().contains("trend line"));
    }

    #[test]
    fn mode_help_tooltip_stays_inside_the_viewport() {
        let viewport = bounds(0.0, 0.0, 320.0, 600.0);
        let selector = bounds(16.0, 80.0, 304.0, 80.0 + selector_height(288.0));
        let segments: Vec<(DataChartMode, D2D_RECT_F)> = selector_rows(selector)
            .into_iter()
            .flat_map(|row| row.segments)
            .collect();
        assert!(!segments.is_empty());
        for (mode, segment) in segments {
            let (area, anchor) = mode_tooltip_placement(segment, viewport);
            let size = charts::tooltip_size(mode.label(), mode.description());
            let placed = charts::place_tooltip(area, anchor, size);
            assert!(placed.left >= viewport.left - 0.001);
            assert!(placed.top >= viewport.top - 0.001);
            assert!(placed.right <= viewport.right + 0.001);
            assert!(placed.bottom <= viewport.bottom + 0.001);
            assert!(placed.right > placed.left && placed.bottom > placed.top);
        }
    }

    #[test]
    fn selected_mode_pill_stands_out_in_light_dark_and_amoled() {
        use crate::ui::tokens::{amoled, contrast_ratio, dark, light};
        for tokens in [light(), dark(), amoled()] {
            assert!(contrast_ratio(tokens.accent, tokens.accent_soft) >= 3.0);
            assert_ne!(tokens.accent_soft, tokens.track);
        }
    }

    #[test]
    fn visual_rows_keep_signed_detail_and_absolute_amounts() {
        let rows = vec![
            VisualRow::new("Up", "+4", "signed", Some(1.0), Some(4.0)),
            VisualRow::new("Down", "-2", "signed", Some(0.5), Some(-2.0)),
            VisualRow::new("Unknown", "n/a", "no value", None, None),
            VisualRow::new("NaN", "n/a", "not finite", None, Some(f64::NAN)),
        ];
        assert_eq!(
            numeric_amounts(&rows),
            vec![Some(4.0), Some(2.0), None, None]
        );
        assert_eq!(petal_values(&rows), vec![(0, 4.0), (1, 2.0)]);
        assert_eq!(rows[1].value, "-2");
        assert_eq!(rows[1].amount, Some(2.0));
    }

    #[test]
    fn hover_only_triggers_inside_the_plot_body() {
        let plot = bounds(10.0, 20.0, 110.0, 120.0);
        assert_eq!(hovered_plot_index(plot, 4, Some((60.0, 70.0))), Some(2));
        assert_eq!(hovered_plot_index(plot, 4, Some((12.0, 20.0))), Some(0));
        assert_eq!(hovered_plot_index(plot, 4, Some((60.0, 121.0))), None);
        assert_eq!(hovered_plot_index(plot, 4, Some((60.0, 19.0))), None);
        assert_eq!(hovered_plot_index(plot, 4, Some((9.0, 70.0))), None);
        assert_eq!(hovered_plot_index(plot, 4, Some((111.0, 70.0))), None);
        assert_eq!(hovered_plot_index(plot, 0, Some((60.0, 70.0))), None);
        assert_eq!(hovered_plot_index(plot, 4, None), None);
    }

    #[test]
    fn visual_row_surface_leaves_gaps_and_content_stays_inside() {
        let rows = body_rows(bounds(0.0, 0.0, 100.0, 190.0), 3);
        for pair in rows.windows(2) {
            let first = visual_row_surface(pair[0]);
            let second = visual_row_surface(pair[1]);
            assert_eq!(second.top - first.bottom, 4.0);
        }
        for row in &rows {
            let surface = visual_row_surface(*row);
            let content = visual_row_content(*row);
            assert!(surface.top > row.top && surface.bottom < row.bottom);
            assert!(content.left >= surface.left + SPACE_3 - 1e-3);
            assert!(content.right <= surface.right - SPACE_3 + 1e-3);
            assert!(content.top >= surface.top - 1e-3);
            assert!(content.bottom <= surface.bottom + 1e-3);
        }
    }

    #[test]
    fn body_height_uses_chart_floor_only_for_plotted_modes_and_body_rows_stay_empty() {
        assert_eq!(body_height(DataChartMode::List, 3), 3.0 * VISUAL_ROW_HEIGHT);
        assert_eq!(body_height(DataChartMode::Bars, 3), 3.0 * VISUAL_ROW_HEIGHT);
        assert_eq!(
            body_height(DataChartMode::Line, 1),
            CHART_BODY_HEIGHT.max(VISUAL_ROW_HEIGHT)
        );
        assert_eq!(body_height(DataChartMode::Petals, 0), 56.0);
        let zero_rows = body_rows(bounds(0.0, 0.0, 100.0, 190.0), 0);
        assert!(zero_rows.is_empty());
        assert_eq!(body_rows(bounds(0.0, 0.0, 100.0, 190.0), 2).len(), 2);
    }

    #[test]
    fn chart_value_format_keeps_binary_bytes_and_unit_rules() {
        let mebibyte = 1024.0 * 1024.0;
        assert_eq!(
            ChartValueFormat::BinaryBytes.format_value(7.0 * mebibyte),
            "7 MB"
        );
        assert_eq!(
            ChartValueFormat::BinaryBytes.format_value(-2.0 * mebibyte),
            "-2 MB"
        );
        assert_eq!(
            ChartValueFormat::Unit(MetricUnit::Percent).format_value(50.0),
            "50%"
        );
        assert_eq!(
            ChartValueFormat::BinaryBytes.format_value(f64::NAN),
            MetricUnit::Text.format_value(f64::NAN)
        );
    }
}
