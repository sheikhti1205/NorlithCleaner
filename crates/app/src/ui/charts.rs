//! Shared chart rendering over Direct2D and DirectWrite.
//!
//! Every chart is laid out from pure helpers in this module and from the
//! geometry in `norlith_core::chart`, so hit testing, axes, labels and drawn
//! marks share one set of numbers. Painting consumes animation values sampled
//! by the host through `ui::motion::MotionState`; no timer is started here.

use norlith_core::chart;
use norlith_core::history::{HistoryResolution, HistoryWindow};
use norlith_core::metrics::{
    MetricUnit, Provenance, Range, Series, SeriesPoint, NO_VALUE_REASON, UNAVAILABLE_TEXT,
};
use norlith_core::motion::Easing;
pub use norlith_core::settings::{ChartFillDirection, ComboLayerStyle};

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::ID2D1Brush;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::ui::motion::{self, MotionState, BAR, CHART};
use crate::ui::tokens::{
    mix_color, with_alpha, RADIUS_CHIP, SPACE_1, SPACE_2, SPACE_3, SPACE_4, TYPE_CAPTION,
    TYPE_MICRO, TYPE_SECTION, TYPE_SMALL,
};
use crate::ui::widgets::{
    brush_ref, clamp01, height, inset, rect, segment_hit, width, Canvas, ChipTone, TextAlign,
};

/// Gap between bars inside one grouped category, in DIPs.
pub const BAR_GAP: f64 = 3.0;
/// Fraction of a category slot reserved as spacing around grouped bars.
pub const BAR_GROUP_PADDING: f64 = 0.24;

const HEADER_HEIGHT: f32 = 24.0;
const LEGEND_HEIGHT: f32 = 20.0;
const X_AXIS_HEIGHT: f32 = 18.0;
const Y_AXIS_WIDTH: f32 = 52.0;
/// Minimum vertical row height reserved for each petal legend entry.
const LEGEND_ROW_MIN: f32 = 16.0;
/// Maximum angular gap reserved between adjacent petals, in radians.
pub const PETAL_GAP: f64 = 0.055;

/// One chart series colour role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeriesColor {
    Blue,
    Teal,
    Mauve,
    Slate,
    Mint,
    Amber,
    Rose,
}

/// Default series colour order.
pub const DEFAULT_SERIES_COLORS: [SeriesColor; 4] = [
    SeriesColor::Blue,
    SeriesColor::Teal,
    SeriesColor::Mauve,
    SeriesColor::Slate,
];

/// Default colour for the series at `index`, cycling the chart palette.
pub fn default_series_color(index: usize) -> SeriesColor {
    DEFAULT_SERIES_COLORS[index % DEFAULT_SERIES_COLORS.len()]
}

/// Resolves a series colour from the active theme tokens.
pub fn token_color(tokens: &crate::ui::tokens::Tokens, color: SeriesColor) -> D2D1_COLOR_F {
    match color {
        SeriesColor::Blue => tokens.chart_blue,
        SeriesColor::Teal => tokens.chart_teal,
        SeriesColor::Mauve => tokens.chart_mauve,
        SeriesColor::Slate => tokens.chart_slate,
        SeriesColor::Mint => tokens.mint,
        SeriesColor::Amber => tokens.amber,
        SeriesColor::Rose => tokens.rose,
    }
}

fn series_brush<'a>(canvas: &'a Canvas<'_>, color: SeriesColor) -> &'a ID2D1Brush {
    match color {
        SeriesColor::Blue => brush_ref(&canvas.brushes.chart_blue),
        SeriesColor::Teal => brush_ref(&canvas.brushes.chart_teal),
        SeriesColor::Mauve => brush_ref(&canvas.brushes.chart_mauve),
        SeriesColor::Slate => brush_ref(&canvas.brushes.chart_slate),
        SeriesColor::Mint => brush_ref(&canvas.brushes.mint),
        SeriesColor::Amber => brush_ref(&canvas.brushes.amber),
        SeriesColor::Rose => brush_ref(&canvas.brushes.rose),
    }
}

/// Which drawing a chart uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartPresentation {
    Line,
    Area,
    Dotted,
    Combo,
    Bars,
    GroupedBars,
    StackedBars,
    Ring,
    Donut,
    Sparkline,
}

/// Presentations the dashboard chart selectors expose, in display order.
/// `Combo` leads because it is the intended default when multiple series exist.
pub const SELECTABLE_PRESENTATIONS: [ChartPresentation; 7] = [
    ChartPresentation::Combo,
    ChartPresentation::Line,
    ChartPresentation::Area,
    ChartPresentation::Bars,
    ChartPresentation::Dotted,
    ChartPresentation::Donut,
    ChartPresentation::Sparkline,
];

/// Presentations the dashboard selectors can offer without duplicating a list.
pub fn selector_presentations() -> &'static [ChartPresentation] {
    &SELECTABLE_PRESENTATIONS
}

/// Alias for the shared selector presentation list.
pub fn supported_presentations() -> &'static [ChartPresentation] {
    &SELECTABLE_PRESENTATIONS
}

/// Default presentation for a chart: `Combo` when more than one series is
/// available, otherwise `Line`.
pub fn default_presentation(series_count: usize) -> ChartPresentation {
    if series_count > 1 {
        ChartPresentation::Combo
    } else {
        ChartPresentation::Line
    }
}

impl ChartPresentation {
    /// Every presentation, in stable enumeration order.
    pub const ALL: [ChartPresentation; 10] = [
        ChartPresentation::Line,
        ChartPresentation::Area,
        ChartPresentation::Dotted,
        ChartPresentation::Combo,
        ChartPresentation::Bars,
        ChartPresentation::GroupedBars,
        ChartPresentation::StackedBars,
        ChartPresentation::Ring,
        ChartPresentation::Donut,
        ChartPresentation::Sparkline,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ChartPresentation::Line => "Line",
            ChartPresentation::Area => "Area",
            ChartPresentation::Dotted => "Dotted",
            ChartPresentation::Combo => "Combo",
            ChartPresentation::Bars => "Bars",
            ChartPresentation::GroupedBars => "Grouped",
            ChartPresentation::StackedBars => "Stacked",
            ChartPresentation::Ring => "Ring",
            ChartPresentation::Donut => "Petals",
            ChartPresentation::Sparkline => "Spark",
        }
    }

    /// Matches a presentation label without regard to case or surrounding space.
    pub fn from_label(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if let Some(found) = Self::ALL
            .iter()
            .copied()
            .find(|presentation| trimmed.eq_ignore_ascii_case(presentation.label()))
        {
            return Some(found);
        }
        // Keep the previous label readable for stored selections.
        if trimmed.eq_ignore_ascii_case("Donut") {
            return Some(ChartPresentation::Donut);
        }
        None
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|&presentation| presentation == self)
            .unwrap_or(0)
    }

    pub fn uses_axes(self) -> bool {
        matches!(
            self,
            ChartPresentation::Line
                | ChartPresentation::Area
                | ChartPresentation::Dotted
                | ChartPresentation::Combo
                | ChartPresentation::Bars
                | ChartPresentation::GroupedBars
                | ChartPresentation::StackedBars
        )
    }

    /// Whether the card reserves a legend row for several series.
    pub fn uses_legend(self) -> bool {
        matches!(
            self,
            ChartPresentation::Line
                | ChartPresentation::Area
                | ChartPresentation::Dotted
                | ChartPresentation::Combo
                | ChartPresentation::Bars
                | ChartPresentation::GroupedBars
                | ChartPresentation::StackedBars
        )
    }

    pub fn is_bar(self) -> bool {
        matches!(
            self,
            ChartPresentation::Bars
                | ChartPresentation::GroupedBars
                | ChartPresentation::StackedBars
        )
    }
}

/// One series' configured Combo layers: a primary style and, for a
/// single-series chart, an optional overlay style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComboSeriesStyle {
    pub style: ComboLayerStyle,
    pub overlay: Option<ComboLayerStyle>,
}

/// Default Combo style for a series at `index` in a multi-series chart.
pub fn default_combo_style(index: usize) -> ComboLayerStyle {
    match index {
        0 => ComboLayerStyle::Bars,
        1 => ComboLayerStyle::Area,
        2 => ComboLayerStyle::Dotted,
        other if other % 2 == 1 => ComboLayerStyle::Line,
        _ => ComboLayerStyle::Dotted,
    }
}

impl ComboSeriesStyle {
    pub fn default_for(index: usize, series_count: usize) -> Self {
        if series_count <= 1 {
            Self {
                style: ComboLayerStyle::Bars,
                overlay: Some(ComboLayerStyle::Line),
            }
        } else {
            Self {
                style: default_combo_style(index),
                overlay: None,
            }
        }
    }
}

/// Aggregate metadata for one displayed timeline bucket, carried beside the
/// series points from the shared history bucket plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartBucketMeta {
    pub start: i64,
    pub end: i64,
    pub average: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub observations: u64,
    pub resolution: HistoryResolution,
    /// True when this is a shorter final bucket at the window edge.
    pub partial: bool,
    /// True when this is the live right-edge bucket still accumulating.
    pub current: bool,
}

impl ChartBucketMeta {
    pub fn span(self) -> ChartBucketSpan {
        ChartBucketSpan {
            start: self.start,
            end: self.end,
            resolution: self.resolution,
            partial: self.partial,
            current: self.current,
        }
    }
}

/// Shared interval metadata of one timeline bucket hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartBucketSpan {
    pub start: i64,
    pub end: i64,
    pub resolution: HistoryResolution,
    pub partial: bool,
    pub current: bool,
}

/// Input for one shared chart card.
#[derive(Clone, Copy, Debug)]
pub struct ChartInput<'a> {
    pub title: &'a str,
    pub unit: MetricUnit,
    pub range: Range,
    pub series: &'a [Series],
    /// Optional display labels, in series order; the metric id is the fallback.
    pub labels: &'a [&'a str],
    /// Optional colours, in series order; the default palette is the fallback.
    pub colors: &'a [SeriesColor],
    pub presentation: ChartPresentation,
    /// Baseline for area charts and the zero reference for bars.
    pub baseline: f64,
    /// Full scale for a ring gauge; `None` uses 100.
    pub full_scale: Option<f64>,
    /// Reason shown when the series reports `Provenance::Unavailable`.
    pub unavailable_reason: Option<&'a str>,
    /// Whether the series are disjoint parts of one whole, so Petals can
    /// honestly show composition instead of double-counted or unrelated values.
    pub composition: bool,
    /// Absolute visible time window for bucket-aligned timeline charts; when
    /// set, the x domain is this window even if history covers only part of it.
    pub time_window: Option<HistoryWindow>,
    /// Per-series Combo layer styles; empty uses the page defaults.
    pub combo_styles: &'a [ComboSeriesStyle],
    /// Per-series bucket metadata aligned to each series' points; empty for
    /// preview or non-timeline series.
    pub buckets: &'a [Vec<ChartBucketMeta>],
    /// Whether the visible window is a frozen inspected interval.
    pub inspecting: bool,
    /// Actual recorded span `[recording start, newest]` when the chart shows
    /// measured history; `None` for preview, synthetic and non-timeline charts.
    /// Axis labels outside this span are hidden so neither future time nor
    /// pre-recording time is presented as recorded.
    pub recorded_span: Option<HistoryWindow>,
}

impl ChartInput<'_> {
    pub fn series_label(&self, index: usize) -> &str {
        if let Some(label) = self.labels.get(index) {
            return *label;
        }
        self.series
            .get(index)
            .map(|series| series.metric.as_str())
            .unwrap_or("")
    }

    pub fn series_color(&self, index: usize) -> SeriesColor {
        self.colors
            .get(index)
            .copied()
            .unwrap_or(default_series_color(index))
    }

    pub fn combo_style(&self, index: usize) -> ComboSeriesStyle {
        self.combo_styles
            .get(index)
            .copied()
            .unwrap_or_else(|| ComboSeriesStyle::default_for(index, self.series.len()))
    }

    pub fn combo_styles(&self) -> Vec<ComboSeriesStyle> {
        (0..self.series.len())
            .map(|index| self.combo_style(index))
            .collect()
    }

    /// Bucket metadata for one series at a bucket midpoint timestamp.
    pub fn bucket_at(&self, series_index: usize, at: i64) -> Option<(usize, ChartBucketMeta)> {
        let row = self.buckets.get(series_index)?;
        row.iter()
            .enumerate()
            .find(|(_, meta)| meta.start + (meta.end - meta.start) / 2 == at)
            .or_else(|| {
                row.iter()
                    .enumerate()
                    .find(|(_, meta)| meta.start <= at && at < meta.end)
            })
            .map(|(index, meta)| (index, *meta))
    }

    /// Bucket metadata from any series sharing a bucket at a midpoint.
    pub fn any_bucket_at(&self, at: i64) -> Option<(usize, ChartBucketMeta)> {
        self.buckets
            .iter()
            .enumerate()
            .find_map(|(series_index, _)| self.bucket_at(series_index, at))
    }
}

/// Reason text for the unavailable state, never empty.
pub fn unavailable_reason<'a>(input: &'a ChartInput<'_>) -> &'a str {
    match input.unavailable_reason {
        Some(reason) if !reason.trim().is_empty() => reason,
        _ => NO_VALUE_REASON,
    }
}

/// Message shown when a range does not yet hold enough samples for a chart.
pub fn empty_range_message(range: Range) -> &'static str {
    match range {
        Range::Live => "No live samples yet.",
        Range::Day => "Not enough history for 1D yet.",
        Range::Week => "Not enough history for 1W yet.",
        Range::Month => "Not enough history for 1M yet.",
        Range::Lifetime => "Not enough history for All yet.",
    }
}

/// Chart state derived from provenance and finite sample presence. Any range
/// with at least one finite point is ready so a single retained aggregate still
/// renders honestly; a series with no finite points is Empty.
pub fn chart_state(input: &ChartInput<'_>) -> chart::ChartState {
    if input.series.is_empty() {
        return chart::ChartState::Empty;
    }
    let mut any_usable = false;
    let mut any_ready = false;
    for series in input.series {
        let classified = match chart::classify_series(series) {
            chart::ChartState::Ready => {
                let usable = series
                    .points
                    .iter()
                    .filter(|point| point.value.is_finite())
                    .count();
                if usable >= 1 {
                    chart::ChartState::Ready
                } else {
                    chart::ChartState::Empty
                }
            }
            other => other,
        };
        match classified {
            chart::ChartState::Ready => {
                any_usable = true;
                any_ready = true;
            }
            chart::ChartState::Empty => {
                any_usable = true;
            }
            chart::ChartState::Unavailable => {}
        }
    }
    if any_ready {
        chart::ChartState::Ready
    } else if any_usable {
        chart::ChartState::Empty
    } else {
        chart::ChartState::Unavailable
    }
}

/// Visible label and tone for a provenance badge.
pub fn provenance_badge(provenance: Provenance) -> Option<(&'static str, ChipTone)> {
    match provenance {
        Provenance::Preview => Some(("Preview", ChipTone::Warning)),
        Provenance::Estimate => Some(("Estimate", ChipTone::Accent)),
        Provenance::History => Some(("History", ChipTone::Neutral)),
        Provenance::Live => Some(("Live", ChipTone::Success)),
        Provenance::Unavailable => None,
    }
}

/// Provenances present in the chart, ordered so Preview is listed first.
pub fn header_provenances(series: &[Series]) -> Vec<Provenance> {
    let mut found = Vec::new();
    for provenance in [
        Provenance::Preview,
        Provenance::Estimate,
        Provenance::History,
        Provenance::Live,
    ] {
        if series.iter().any(|item| item.provenance == provenance) {
            found.push(provenance);
        }
    }
    found
}

fn series_drawable(series: &Series) -> bool {
    !matches!(series.provenance, Provenance::Unavailable)
        && series.points.iter().any(|point| point.value.is_finite())
}

/// Latest finite sample in a series.
pub fn latest_value(series: &Series) -> Option<f64> {
    series
        .points
        .iter()
        .rev()
        .find(|point| point.value.is_finite())
        .map(|point| point.value)
}

/// Animation values consumed by chart painting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartMotion {
    /// Left-to-right reveal, bar growth or ring sweep, `0..=1`.
    pub reveal: f32,
}

impl ChartMotion {
    /// Final, settled drawing with no reveal.
    pub const SETTLED: Self = Self { reveal: 1.0 };

    pub fn from_reveal(reveal: f32) -> Self {
        Self {
            reveal: clamp01(reveal),
        }
    }

    /// Builds the reveal from the host's shared motion state. Reduced motion
    /// and unset channels resolve to the settled frame.
    pub fn from_state(state: &MotionState, now_ms: u64, presentation: ChartPresentation) -> Self {
        let reveal = if presentation.is_bar() {
            state.sample(BAR, now_ms)
        } else {
            state.sample(CHART, now_ms)
        };
        Self::from_reveal(reveal.unwrap_or(1.0))
    }
}

/// Visible horizontal window inside a chart's full x domain.
///
/// `start` and `end` are fractions of the full time range (`0.0..=1.0`);
/// [`ChartWindow::FULL`] is the unzoomed view. The window is stored per page
/// and validated against the current series, so live appends keep the same
/// relative slice and a right-anchored zoom (`end == 1.0`) stays on the newest
/// data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartWindow {
    pub start: f64,
    pub end: f64,
}

impl ChartWindow {
    /// Fully unzoomed view: the whole x domain.
    pub const FULL: Self = Self {
        start: 0.0,
        end: 1.0,
    };

    /// Smallest visible fraction; zooming stops here so at least 6% of the
    /// range stays visible and detail stays readable.
    pub const MIN_SPAN: f64 = 0.06;

    /// Wheel/button zoom step for one notch or key press.
    pub const ZOOM_FACTOR: f64 = 0.8;

    /// True when the window is valid and covers the whole range.
    pub fn is_full(self) -> bool {
        let window = self.normalized();
        window.start <= 0.0 && window.end >= 1.0
    }

    /// True when both bounds are finite and ordered inside `0..=1`.
    pub fn is_valid(self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.0
            && self.end <= 1.0
            && self.start < self.end
    }

    /// Clamps a window into `0..=1`, falling back to [`ChartWindow::FULL`] for
    /// non-finite or inverted input. Zoom span limits live in [`Self::zoom_at`].
    pub fn normalized(self) -> Self {
        if !self.start.is_finite() || !self.end.is_finite() || self.end <= self.start {
            return Self::FULL;
        }
        let start = self.start.clamp(0.0, 1.0);
        let end = self.end.clamp(0.0, 1.0);
        if end <= start {
            Self::FULL
        } else {
            Self { start, end }
        }
    }

    /// Zooms by `factor` around `fraction_x` (`0..=1` across the plot), keeping
    /// the point under the pointer fixed. The visible span is clamped between
    /// [`Self::MIN_SPAN`] and the full range.
    pub fn zoom_at(self, fraction_x: f64, factor: f64) -> Self {
        let current = self.normalized();
        let span = current.end - current.start;
        let t = if fraction_x.is_finite() {
            fraction_x.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        let next_span = (span * factor).clamp(Self::MIN_SPAN, 1.0);
        if next_span >= 1.0 {
            return Self::FULL;
        }
        let anchor = current.start + t * span;
        let mut start = anchor - t * next_span;
        let mut end = start + next_span;
        if start < 0.0 {
            start = 0.0;
            end = next_span;
        }
        if end > 1.0 {
            end = 1.0;
            start = 1.0 - next_span;
        }
        Self {
            start: start.clamp(0.0, 1.0),
            end: end.clamp(0.0, 1.0),
        }
    }

    /// One wheel or keyboard zoom step. `zoom_in` shrinks the window by
    /// [`Self::ZOOM_FACTOR`]; zooming out expands it back toward full.
    pub fn zoom_step(self, fraction_x: f64, zoom_in: bool) -> Self {
        let factor = if zoom_in {
            Self::ZOOM_FACTOR
        } else {
            1.0 / Self::ZOOM_FACTOR
        };
        self.zoom_at(fraction_x, factor)
    }

    /// Pans by `delta` in full-range fractions, preserving the visible span and
    /// stopping at either end of the data.
    pub fn pan(self, delta: f64) -> Self {
        let current = self.normalized();
        let span = current.end - current.start;
        if span >= 1.0 || !delta.is_finite() || delta == 0.0 {
            return current;
        }
        let start = (current.start + delta).clamp(0.0, 1.0 - span);
        Self {
            start,
            end: start + span,
        }
    }

    /// Pans by wheel notches in the existing scroll convention (positive
    /// notches move later/right); one notch shifts 12% of the visible window.
    pub fn pan_notches(self, notches: f64) -> Self {
        let current = self.normalized();
        let span = current.end - current.start;
        self.pan(notches * span * 0.12)
    }

    /// Maps the window onto a full x domain, returning the visible subrange.
    pub fn visible_domain(self, full: chart::Domain) -> chart::Domain {
        let window = self.normalized();
        if full.is_empty() || !full.is_valid() || window.is_full() {
            return full;
        }
        let span = full.span();
        if !span.is_finite() || span <= 0.0 {
            return full;
        }
        chart::Domain::new(full.min + span * window.start, full.min + span * window.end)
    }

    /// Fraction of the plot under pointer `x` in `plot` bounds, clamped to
    /// `0..=1`; an invalid plot falls back to the centre.
    pub fn pointer_fraction(plot: chart::Rect, x: f64) -> f64 {
        if !plot.width.is_finite() || plot.width <= 0.0 || !x.is_finite() {
            return 0.5;
        }
        ((x - plot.x) / plot.width).clamp(0.0, 1.0)
    }
}

/// Measured regions of one chart card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartLayout {
    pub card: D2D_RECT_F,
    pub header: D2D_RECT_F,
    pub plot: D2D_RECT_F,
    pub y_axis: D2D_RECT_F,
    pub x_axis: D2D_RECT_F,
    pub legend: D2D_RECT_F,
}

/// Pure layout for a chart card. Every region stays inside `bounds` and keeps
/// non-negative size, even for very small input.
pub fn chart_layout(bounds: D2D_RECT_F, show_legend: bool, show_axes: bool) -> ChartLayout {
    let inner = inset(bounds, SPACE_4, SPACE_4);
    let header_bottom = (inner.top + HEADER_HEIGHT).min(inner.bottom);
    let header = rect(inner.left, inner.top, inner.right, header_bottom);
    let body_top = (header.bottom + SPACE_2).min(inner.bottom);
    let legend_height = if show_legend { LEGEND_HEIGHT } else { 0.0 };
    let legend_top = (inner.bottom - legend_height).max(body_top);
    let legend = if show_legend {
        rect(inner.left, legend_top, inner.right, inner.bottom)
    } else {
        rect(inner.left, inner.bottom, inner.right, inner.bottom)
    };
    let body_bottom = if show_legend {
        (legend_top - SPACE_2).max(body_top)
    } else {
        inner.bottom
    };
    if !show_axes {
        let plot = rect(inner.left, body_top, inner.right, body_bottom);
        return ChartLayout {
            card: bounds,
            header,
            plot,
            y_axis: rect(inner.left, body_top, inner.left, body_top),
            x_axis: rect(inner.left, body_bottom, inner.right, body_bottom),
            legend,
        };
    }
    let plot_left = (inner.left + Y_AXIS_WIDTH).min(inner.right);
    let body_height = (body_bottom - body_top).max(0.0);
    let x_axis_height = X_AXIS_HEIGHT.min(body_height);
    let x_axis_top = (body_bottom - x_axis_height).max(body_top);
    let plot_bottom = (x_axis_top - SPACE_1).max(body_top);
    let plot = rect(plot_left, body_top, inner.right, plot_bottom);
    let y_axis = rect(
        inner.left,
        body_top,
        (plot_left - SPACE_1).max(inner.left),
        plot_bottom,
    );
    let x_axis = rect(plot_left, x_axis_top, inner.right, body_bottom);
    ChartLayout {
        card: bounds,
        header,
        plot,
        y_axis,
        x_axis,
        legend,
    }
}

/// Value output of a line or area chart's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineDomains {
    pub x: chart::Domain,
    pub y: chart::Domain,
}

fn pad_d2d(bounds: D2D_RECT_F) -> chart::Rect {
    chart::Rect::from_ltrb(
        bounds.left as f64,
        bounds.top as f64,
        bounds.right as f64,
        bounds.bottom as f64,
    )
}

fn to_d2d(plot: chart::Rect) -> D2D_RECT_F {
    rect(
        plot.x as f32,
        plot.y as f32,
        plot.right() as f32,
        plot.bottom() as f32,
    )
}

/// Pads a value domain for drawing, but keeps non-negative metrics on a zero
/// floor instead of rounding a percentage or byte axis below zero.
fn padded_value_domain(extent: chart::Domain, fraction: f64) -> chart::Domain {
    let padded = extent.padded(fraction);
    if extent.min >= 0.0 && padded.min < 0.0 {
        chart::Domain::new(0.0, padded.max)
    } else {
        padded
    }
}

/// Computes the shared time and value domains for line and area charts.
pub fn line_domains(series: &[Series]) -> LineDomains {
    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    let mut found = false;
    for item in series {
        if !series_drawable(item) {
            continue;
        }
        for point in &item.points {
            if !point.value.is_finite() {
                continue;
            }
            found = true;
            let at = point.at as f64;
            if at < x_min {
                x_min = at;
            }
            if at > x_max {
                x_max = at;
            }
            if point.value < y_min {
                y_min = point.value;
            }
            if point.value > y_max {
                y_max = point.value;
            }
        }
    }
    if !found {
        return LineDomains {
            x: chart::Domain::empty(),
            y: chart::Domain::empty(),
        };
    }
    let x = chart::Domain::new(x_min, x_max);
    let extent = chart::Domain::new(y_min, y_max);
    let y = chart::nice_domain(padded_value_domain(extent, 0.08), 4);
    LineDomains { x, y }
}

/// Finite samples whose timestamp falls inside the x domain, in input order.
fn points_in_domain(points: &[SeriesPoint], x: chart::Domain) -> Vec<SeriesPoint> {
    if x.is_empty() {
        return Vec::new();
    }
    points
        .iter()
        .copied()
        .filter(|point| point.value.is_finite() && x.contains(point.at as f64))
        .collect()
}

/// Domains for line, area and dotted charts zoomed to `window`: the x domain
/// is the visible subrange and the y domain is recomputed from the samples
/// inside it so zoomed detail uses the full plot height. An empty visible
/// subset keeps the zoomed x axis and the full y domain.
pub fn line_domains_windowed(series: &[Series], window: ChartWindow) -> LineDomains {
    let full = line_domains(series);
    if window.is_full()
        || full.x.is_empty()
        || full.y.is_empty()
        || full.x.is_degenerate()
        || full.x.span() <= 0.0
    {
        return full;
    }
    let x = window.visible_domain(full.x);
    if x.is_empty() || x.span() <= 0.0 {
        return full;
    }
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    let mut found = false;
    for item in series {
        if !series_drawable(item) {
            continue;
        }
        for point in points_in_domain(&item.points, x) {
            if point.value < y_min {
                y_min = point.value;
            }
            if point.value > y_max {
                y_max = point.value;
            }
            found = true;
        }
    }
    if !found {
        return LineDomains { x, y: full.y };
    }
    let extent = chart::Domain::new(y_min, y_max);
    let y = chart::nice_domain(padded_value_domain(extent, 0.08), 4);
    LineDomains {
        x,
        y: if y.is_empty() { full.y } else { y },
    }
}

fn time_window_domain(time_window: Option<HistoryWindow>) -> Option<chart::Domain> {
    let window = time_window?;
    if window.is_empty() {
        return None;
    }
    Some(chart::Domain::new(window.start as f64, window.end as f64))
}

/// Resolves the window drawn for a timeline chart that is not being inspected.
/// A FromRight chart keeps its rolling window so the newest reading stays on
/// the right edge. A FromLeft chart whose recording has not yet filled the
/// selected duration pins recording start to the left edge and keeps the full
/// duration width, leaving the unfilled future blank. Once full, both modes
/// use the rolling window and scroll together. Inspected windows ignore fill.
pub fn resolve_fill_window(
    base: HistoryWindow,
    fill: ChartFillDirection,
    inspecting: bool,
    recorded: Option<HistoryWindow>,
) -> HistoryWindow {
    if inspecting || fill == ChartFillDirection::FromRight {
        return base;
    }
    let (Some(recorded), duration) = (recorded, base.duration_seconds()) else {
        return base;
    };
    if duration <= 0 {
        return base;
    }
    let elapsed = recorded.duration_seconds();
    if elapsed <= 0 || elapsed >= duration {
        return base;
    }
    if recorded.start <= base.start || recorded.start >= base.end {
        return base;
    }
    match fill {
        ChartFillDirection::FromLeft => {
            HistoryWindow::new(recorded.start, recorded.start.saturating_add(duration))
        }
        ChartFillDirection::Center => {
            let spare = duration - elapsed;
            let left_spare = spare / 2;
            let start = recorded.start.saturating_sub(left_spare);
            HistoryWindow::new(start, start.saturating_add(duration))
        }
        ChartFillDirection::FromRight => base,
    }
}

/// Whether a timeline axis tick falls on real recorded time.
pub fn time_label_is_recorded(at: i64, recorded: Option<HistoryWindow>) -> bool {
    match recorded {
        Some(span) => !span.is_empty() && at >= span.start && at <= span.end,
        None => true,
    }
}

/// Domains for line, area and dotted charts over an absolute time window: the
/// x domain is the full selected window even when history covers only part of
/// it, while y is computed from finite samples.
pub fn line_domains_with_time(
    series: &[Series],
    time_window: Option<HistoryWindow>,
) -> LineDomains {
    let base = line_domains(series);
    match time_window_domain(time_window) {
        Some(x) if !base.y.is_empty() => LineDomains { x, y: base.y },
        _ => base,
    }
}

fn input_line_domains(input: &ChartInput<'_>, window: ChartWindow) -> LineDomains {
    if input.time_window.is_some() {
        line_domains_with_time(input.series, input.time_window)
    } else {
        line_domains_windowed(input.series, window)
    }
}

/// Splits a series at non-finite gap markers so lines, dots and areas never
/// bridge a missing bucket.
fn finite_point_runs(points: &[SeriesPoint]) -> Vec<Vec<SeriesPoint>> {
    let mut runs = Vec::new();
    let mut current = Vec::new();
    for point in points {
        if point.value.is_finite() {
            current.push(*point);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

fn chart_render_runs(
    input: &ChartInput<'_>,
    series: &Series,
    domains: LineDomains,
    window: ChartWindow,
    max_points: usize,
) -> Vec<Vec<SeriesPoint>> {
    if input.time_window.is_some() {
        return finite_point_runs(&series.points)
            .into_iter()
            .map(|run| {
                run.into_iter()
                    .filter(|point| domains.x.contains(point.at as f64))
                    .collect::<Vec<_>>()
            })
            .filter(|run| !run.is_empty())
            .collect();
    }
    let zoomed = !window.is_full();
    let sampled = if zoomed {
        chart::downsample(&points_in_domain(&series.points, domains.x), max_points)
    } else {
        chart::downsample_series(series, max_points)
    };
    if sampled.is_empty() {
        Vec::new()
    } else {
        vec![sampled]
    }
}

/// Scales finite samples into plot pixels, preserving order.
pub fn scaled_points(
    points: &[SeriesPoint],
    x_domain: chart::Domain,
    y_domain: chart::Domain,
    plot: chart::Rect,
) -> Vec<chart::Point> {
    points
        .iter()
        .filter(|point| point.value.is_finite())
        .map(|point| {
            chart::Point::new(
                chart::scale_x(x_domain, plot, point.at as f64),
                chart::scale_y(y_domain, plot, point.value),
            )
        })
        .collect()
}

/// Clips a left-to-right polyline to `x <= max_x`, interpolating the cut edge.
pub fn clip_polyline_x(points: &[chart::Point], max_x: f64) -> Vec<chart::Point> {
    if points.is_empty() || !max_x.is_finite() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (index, &point) in points.iter().enumerate() {
        if point.x <= max_x {
            out.push(point);
        } else if index == 0 {
            return Vec::new();
        } else if points[index - 1].x < max_x {
            let last = points[index - 1];
            let dx = point.x - last.x;
            let t = if dx.abs() > 1e-9 {
                (max_x - last.x) / dx
            } else {
                0.0
            };
            out.push(chart::Point::new(
                max_x,
                last.y + (point.y - last.y) * t.clamp(0.0, 1.0),
            ));
            break;
        } else {
            break;
        }
    }
    out
}

/// Clips a polygon to `x <= max_x` with Sutherland-Hodgman clipping.
pub fn clip_polygon_x(points: &[chart::Point], max_x: f64) -> Vec<chart::Point> {
    if points.len() < 3 || !max_x.is_finite() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut previous = points[points.len() - 1];
    let mut previous_inside = previous.x <= max_x;
    for &current in points {
        let inside = current.x <= max_x;
        if inside != previous_inside {
            let dx = current.x - previous.x;
            let t = if dx.abs() > 1e-9 {
                (max_x - previous.x) / dx
            } else {
                0.0
            };
            let y = previous.y + (current.y - previous.y) * t.clamp(0.0, 1.0);
            out.push(chart::Point::new(max_x, y));
        }
        if inside {
            out.push(current);
        }
        previous = current;
        previous_inside = inside;
    }
    out
}

/// Grows a bar from the zero baseline by `progress` (`0..=1`).
pub fn grow_bar(segment: chart::Rect, baseline_y: f64, progress: f32) -> chart::Rect {
    let amount = chart::clamp_fraction(progress as f64);
    let baseline = if baseline_y.is_finite() {
        baseline_y
    } else {
        0.0
    };
    let first = baseline + (segment.y - baseline) * amount;
    let second = baseline + ((segment.y + segment.height) - baseline) * amount;
    let top = first.min(second);
    let bottom = first.max(second);
    chart::Rect::new(segment.x, top, segment.width, (bottom - top).max(0.0))
}

/// One category of aligned bar values, preserving series indices.
#[derive(Clone, Debug, PartialEq)]
pub struct BarCategory {
    pub at: i64,
    pub values: Vec<Option<f64>>,
}

/// Aligns finite samples across series onto ascending timestamps for bars.
pub fn bar_categories(series: &[Series]) -> Vec<BarCategory> {
    if series.is_empty() {
        return Vec::new();
    }
    let mut timestamps: Vec<i64> = Vec::new();
    for item in series {
        for point in &item.points {
            timestamps.push(point.at);
        }
    }
    timestamps.sort_unstable();
    timestamps.dedup();
    if timestamps.is_empty() {
        return Vec::new();
    }
    let preserve_empty = series
        .iter()
        .any(|item| item.points.iter().any(|point| !point.value.is_finite()));
    let usable: Vec<bool> = series
        .iter()
        .map(|item| !matches!(item.provenance, Provenance::Unavailable))
        .collect();
    let mut values: Vec<Vec<Option<f64>>> = vec![vec![None; timestamps.len()]; series.len()];
    for (series_index, item) in series.iter().enumerate() {
        if !usable[series_index] {
            continue;
        }
        for point in &item.points {
            if !point.value.is_finite() {
                continue;
            }
            if let Ok(index) = timestamps.binary_search(&point.at) {
                values[series_index][index] = Some(point.value);
            }
        }
    }
    let mut categories = Vec::new();
    for (timestamp_index, &at) in timestamps.iter().enumerate() {
        let row: Vec<Option<f64>> = values
            .iter()
            .map(|per_series| per_series[timestamp_index])
            .collect();
        if preserve_empty || row.iter().any(|value| value.is_some()) {
            categories.push(BarCategory { at, values: row });
        }
    }
    categories
}

fn domain_for_categories(categories: &[BarCategory]) -> chart::Domain {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut found = false;
    for category in categories {
        for value in &category.values {
            if let Some(value) = value {
                if value.is_finite() {
                    found = true;
                    if *value < min {
                        min = *value;
                    }
                    if *value > max {
                        max = *value;
                    }
                }
            }
        }
    }
    if !found {
        return chart::Domain::empty();
    }
    let base = chart::Domain::new(min.min(0.0), max.max(0.0));
    chart::nice_domain(base, 4)
}

/// Vertical domain for bar charts, always including the zero baseline.
pub fn bar_domain(series: &[Series]) -> chart::Domain {
    let categories = bar_categories(series);
    domain_for_categories(&categories)
}

/// Measured bar layout for one chart.
#[derive(Clone, Debug, PartialEq)]
pub struct BarGeometry {
    pub categories: Vec<BarCategory>,
    pub domain: chart::Domain,
    pub segments: Vec<chart::BarSegment>,
}

/// Lays out grouped or stacked bars in `plot_bounds`.
pub fn bar_geometry(input: &ChartInput<'_>, plot_bounds: D2D_RECT_F) -> BarGeometry {
    let categories = bar_categories(input.series);
    bar_geometry_for_categories(input, plot_bounds, categories)
}

/// Categories whose timestamps fall inside the visible x window. A full window
/// keeps every category; zoomed bars draw and hit only visible categories.
fn visible_bar_categories(categories: &[BarCategory], window: ChartWindow) -> Vec<BarCategory> {
    if categories.len() < 2 || window.is_full() {
        return categories.to_vec();
    }
    let Some(first) = categories.first() else {
        return Vec::new();
    };
    let Some(last) = categories.last() else {
        return Vec::new();
    };
    let full_x = chart::Domain::new(first.at as f64, last.at as f64);
    let x = window.visible_domain(full_x);
    if x.is_empty() || x.span() <= 0.0 {
        return categories.to_vec();
    }
    categories
        .iter()
        .filter(|category| x.contains(category.at as f64))
        .cloned()
        .collect()
}

/// Bar layout zoomed to `window`: visible categories are re-spaced across the
/// plot and the value domain is recomputed from them.
pub fn bar_geometry_windowed(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    window: ChartWindow,
) -> BarGeometry {
    if input.time_window.is_some() || window.is_full() {
        return bar_geometry(input, plot_bounds);
    }
    let categories = visible_bar_categories(&bar_categories(input.series), window);
    bar_geometry_for_categories(input, plot_bounds, categories)
}

fn bar_geometry_for_categories(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    categories: Vec<BarCategory>,
) -> BarGeometry {
    let plot = pad_d2d(plot_bounds);
    let domain = domain_for_categories(&categories);
    if plot.is_empty() || domain.is_empty() || categories.is_empty() {
        return BarGeometry {
            categories,
            domain,
            segments: Vec::new(),
        };
    }
    let series_count = categories
        .first()
        .map(|category| category.values.len())
        .unwrap_or(0);
    let mut values: Vec<Vec<f64>> = vec![Vec::with_capacity(categories.len()); series_count];
    for category in &categories {
        for (series_index, row) in values.iter_mut().enumerate() {
            row.push(
                category
                    .values
                    .get(series_index)
                    .copied()
                    .flatten()
                    .unwrap_or(f64::NAN),
            );
        }
    }
    let slices: Vec<&[f64]> = values.iter().map(|values| values.as_slice()).collect();
    let mut segments = if matches!(input.presentation, ChartPresentation::StackedBars) {
        chart::stacked_bars(plot, domain, &slices, BAR_GROUP_PADDING)
    } else {
        chart::grouped_bars(plot, domain, &slices, BAR_GROUP_PADDING, BAR_GAP)
    };
    position_timeline_bars(input, &categories, plot, &mut segments);
    BarGeometry {
        categories,
        domain,
        segments,
    }
}

fn timeline_x_for_at(input: &ChartInput<'_>, at: i64, plot: chart::Rect) -> Option<f64> {
    let window = input.time_window?;
    let span = window.duration_seconds() as f64;
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let fraction = ((at as f64 - window.start as f64) / span).clamp(0.0, 1.0);
    Some(plot.x + fraction * plot.width)
}

/// Bucket interval width in seconds for the bucket centred on `at`, if a
/// matching bucket metadata row is present.
fn bucket_duration_at(input: &ChartInput<'_>, at: i64) -> Option<i64> {
    for row in input.buckets {
        for meta in row {
            let center = meta.start + (meta.end - meta.start) / 2;
            if center == at {
                let duration = meta.end - meta.start;
                if duration > 0 {
                    return Some(duration);
                }
            }
        }
    }
    None
}

fn position_timeline_bars(
    input: &ChartInput<'_>,
    categories: &[BarCategory],
    plot: chart::Rect,
    segments: &mut [chart::BarSegment],
) {
    if input.time_window.is_none() {
        return;
    }
    let durations: Vec<Option<i64>> = categories
        .iter()
        .map(|category| bucket_duration_at(input, category.at))
        .collect();
    let nominal = durations.iter().flatten().copied().max().unwrap_or(0);
    for (category_index, category) in categories.iter().enumerate() {
        let Some(target_x) = timeline_x_for_at(input, category.at, plot) else {
            continue;
        };
        let mut min_left = f64::INFINITY;
        let mut max_right = f64::NEG_INFINITY;
        for segment in segments
            .iter()
            .filter(|segment| segment.category == category_index)
        {
            min_left = min_left.min(segment.rect.x);
            max_right = max_right.max(segment.rect.x + segment.rect.width);
        }
        if !min_left.is_finite() || !max_right.is_finite() {
            continue;
        }
        let dx = target_x - (min_left + max_right) * 0.5;
        for segment in segments
            .iter_mut()
            .filter(|segment| segment.category == category_index)
        {
            segment.rect.x += dx;
        }
        // A shorter partial bucket narrows its bars in proportion to its
        // duration instead of keeping a full-width slot.
        if nominal > 0 {
            if let Some(duration) = durations.get(category_index).copied().flatten() {
                if duration > 0 && duration < nominal {
                    let ratio = duration as f64 / nominal as f64;
                    for segment in segments
                        .iter_mut()
                        .filter(|segment| segment.category == category_index)
                    {
                        let offset = segment.rect.x - target_x;
                        segment.rect.x = target_x + offset * ratio;
                        segment.rect.width *= ratio;
                    }
                }
            }
        }
    }
}

/// Finds the topmost bar under a cursor.
pub fn bar_hit(segments: &[chart::BarSegment], cursor: chart::Point) -> Option<chart::BarSegment> {
    if !cursor.is_finite() {
        return None;
    }
    segments
        .iter()
        .rev()
        .find(|segment| segment.rect.contains(cursor))
        .copied()
}

/// Corner radius for a thick bar column, proportional to the category band and
/// clamped to half the drawn column so short or narrow bars stay valid.
pub fn bar_corner_radius(band_width: f64, bar_width: f64, bar_height: f64) -> f32 {
    let band = if band_width.is_finite() && band_width > 0.0 {
        band_width
    } else {
        0.0
    };
    let column = if bar_width.is_finite() && bar_width > 0.0 {
        bar_width
    } else {
        0.0
    };
    let tall = if bar_height.is_finite() && bar_height > 0.0 {
        bar_height
    } else {
        0.0
    };
    if column <= 0.0 || tall <= 0.0 {
        return 0.0;
    }
    (band * 0.24)
        .min(column * 0.5)
        .min(tall * 0.5)
        .clamp(0.0, 18.0) as f32
}

/// Combined time and value domains for a Combo chart. The value domain always
/// includes the zero baseline used by the bars, and the time domain is extended
/// by half a category on each side so line samples land on bar centres.
pub fn combo_domains(series: &[Series]) -> LineDomains {
    let base = line_domains(series);
    if base.x.is_empty() || base.y.is_empty() {
        return base;
    }
    let extent = chart::Domain::new(base.y.min.min(0.0), base.y.max.max(0.0));
    let rounded = chart::nice_domain(padded_value_domain(extent, 0.06), 4);
    let y = if rounded.is_empty() { base.y } else { rounded };
    let categories = bar_categories(series);
    let x = if categories.len() >= 2 && base.x.span() > 0.0 {
        let step = base.x.span() / (categories.len() - 1) as f64;
        let extended = chart::Domain::new(base.x.min - step * 0.5, base.x.max + step * 0.5);
        if !extended.is_empty() && extended.span().is_finite() && extended.span() > 0.0 {
            extended
        } else {
            base.x
        }
    } else {
        base.x
    };
    LineDomains { x, y }
}

/// Bar layout for the leading series of a Combo chart, sharing the Combo value
/// domain so bars and line series read against one scale.
pub fn combo_bar_geometry(input: &ChartInput<'_>, plot_bounds: D2D_RECT_F) -> BarGeometry {
    let categories = bar_categories(input.series);
    let domain = input_combo_domains(input, ChartWindow::FULL).y;
    combo_bar_geometry_for_categories(input, plot_bounds, categories, domain)
}

fn combo_visible_categories(
    all: &[BarCategory],
    full: LineDomains,
    window: ChartWindow,
) -> Vec<BarCategory> {
    if all.len() < 2 || window.is_full() || full.x.is_empty() || full.x.span() <= 0.0 {
        return all.to_vec();
    }
    let x_view = window.visible_domain(full.x);
    if x_view.is_empty() || x_view.span() <= 0.0 {
        return all.to_vec();
    }
    all.iter()
        .filter(|category| x_view.contains(category.at as f64))
        .cloned()
        .collect()
}

/// Combo bar layout zoomed to `window`, using the same visible categories and
/// value domain as [`combo_domains_windowed`].
pub fn combo_bar_geometry_windowed(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    window: ChartWindow,
) -> BarGeometry {
    if input.time_window.is_some() || window.is_full() {
        return combo_bar_geometry(input, plot_bounds);
    }
    let all = bar_categories(input.series);
    let full = combo_domains(input.series);
    let categories = combo_visible_categories(&all, full, window);
    let domain = input_combo_domains(input, window).y;
    combo_bar_geometry_for_categories(input, plot_bounds, categories, domain)
}

fn combo_bar_geometry_for_categories(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    categories: Vec<BarCategory>,
    domain: chart::Domain,
) -> BarGeometry {
    let plot = pad_d2d(plot_bounds);
    if plot.is_empty() || domain.is_empty() || categories.is_empty() || input.series.is_empty() {
        return BarGeometry {
            categories,
            domain,
            segments: Vec::new(),
        };
    }
    let bar_layers: Vec<ComboLayer> = combo_layers(input)
        .into_iter()
        .filter(|layer| layer.style == ComboLayerStyle::Bars && layer.series < input.series.len())
        .collect();
    if bar_layers.is_empty() {
        return BarGeometry {
            categories,
            domain,
            segments: Vec::new(),
        };
    }
    let values: Vec<Vec<f64>> = bar_layers
        .iter()
        .map(|layer| {
            categories
                .iter()
                .map(|category| {
                    category
                        .values
                        .get(layer.series)
                        .copied()
                        .flatten()
                        .unwrap_or(f64::NAN)
                })
                .collect()
        })
        .collect();
    let slices: Vec<&[f64]> = values.iter().map(Vec::as_slice).collect();
    let mut segments = chart::grouped_bars(plot, domain, &slices, BAR_GROUP_PADDING, 0.0);
    for segment in &mut segments {
        if let Some(layer) = bar_layers.get(segment.series) {
            segment.series = layer.series;
        }
    }
    position_timeline_bars(input, &categories, plot, &mut segments);
    BarGeometry {
        categories,
        domain,
        segments,
    }
}

/// Combined domains for a Combo chart zoomed to `window`: visible categories
/// stay centred on the line samples and the value domain is recomputed from
/// the visible line points and bar values, still including the zero baseline.
pub fn combo_domains_windowed(series: &[Series], window: ChartWindow) -> LineDomains {
    let full = combo_domains(series);
    if window.is_full()
        || full.x.is_empty()
        || full.y.is_empty()
        || full.x.is_degenerate()
        || full.x.span() <= 0.0
    {
        return full;
    }
    let base = line_domains(series);
    let all_categories = bar_categories(series);
    let x_view = window.visible_domain(full.x);
    if x_view.is_empty() || x_view.span() <= 0.0 {
        return full;
    }
    let visible_categories: Vec<BarCategory> =
        combo_visible_categories(&all_categories, full, window);
    let step = if all_categories.len() >= 2 && base.x.is_valid() && base.x.span() > 0.0 {
        base.x.span() / (all_categories.len() - 1) as f64
    } else {
        0.0
    };
    let x = match (visible_categories.first(), visible_categories.last()) {
        (Some(first), Some(last)) if step > 0.0 => {
            let extended =
                chart::Domain::new(first.at as f64 - step * 0.5, last.at as f64 + step * 0.5);
            if !extended.is_empty() && extended.span() > 0.0 {
                extended
            } else {
                x_view
            }
        }
        _ => x_view,
    };
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    let mut found = false;
    for item in series {
        if !series_drawable(item) {
            continue;
        }
        for point in &item.points {
            if !point.value.is_finite() || !x_view.contains(point.at as f64) {
                continue;
            }
            if point.value < y_min {
                y_min = point.value;
            }
            if point.value > y_max {
                y_max = point.value;
            }
            found = true;
        }
    }
    for category in &visible_categories {
        for value in category.values.iter().flatten() {
            if !value.is_finite() {
                continue;
            }
            if *value < y_min {
                y_min = *value;
            }
            if *value > y_max {
                y_max = *value;
            }
            found = true;
        }
    }
    if !found {
        return LineDomains { x, y: full.y };
    }
    let extent = chart::Domain::new(y_min.min(0.0), y_max.max(0.0));
    let y = chart::nice_domain(padded_value_domain(extent, 0.06), 4);
    LineDomains {
        x,
        y: if y.is_empty() { full.y } else { y },
    }
}

/// Combo domains over an absolute time window: x is the selected window and y
/// keeps the Combo zero baseline and rounded extent.
pub fn combo_domains_with_time(
    series: &[Series],
    time_window: Option<HistoryWindow>,
) -> LineDomains {
    let base = combo_domains(series);
    match time_window_domain(time_window) {
        Some(x) if !base.y.is_empty() => LineDomains { x, y: base.y },
        _ => base,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ComboLayer {
    series: usize,
    style: ComboLayerStyle,
}

fn combo_layers(input: &ChartInput<'_>) -> Vec<ComboLayer> {
    let single = input.series.len() == 1;
    let mut layers = Vec::new();
    for index in 0..input.series.len() {
        let style = input.combo_style(index);
        layers.push(ComboLayer {
            series: index,
            style: style.style,
        });
        if single {
            if let Some(overlay) = style.overlay {
                if overlay != style.style {
                    layers.push(ComboLayer {
                        series: index,
                        style: overlay,
                    });
                }
            }
        }
    }
    layers
}

fn combo_style_needs_zero(input: &ChartInput<'_>) -> bool {
    combo_layers(input)
        .iter()
        .any(|layer| matches!(layer.style, ComboLayerStyle::Bars | ComboLayerStyle::Area))
}

fn combo_series_has_curve(input: &ChartInput<'_>, series_index: usize) -> bool {
    combo_layers(input)
        .iter()
        .any(|layer| layer.series == series_index && layer.style != ComboLayerStyle::Bars)
}

fn input_combo_domains(input: &ChartInput<'_>, window: ChartWindow) -> LineDomains {
    if combo_style_needs_zero(input) {
        if input.time_window.is_some() {
            combo_domains_with_time(input.series, input.time_window)
        } else {
            combo_domains_windowed(input.series, window)
        }
    } else if input.time_window.is_some() {
        line_domains_with_time(input.series, input.time_window)
    } else {
        line_domains_windowed(input.series, window)
    }
}

/// Dot centres spaced evenly along a polyline, including the first and last
/// finite points. `spacing` is in DIPs and has a floor of 0.5 to bound loops.
pub fn dotted_points(points: &[chart::Point], spacing: f64) -> Vec<chart::Point> {
    if points.is_empty() {
        return Vec::new();
    }
    let Some(first) = points.first().filter(|point| point.is_finite()).copied() else {
        return Vec::new();
    };
    if !spacing.is_finite() || spacing <= 0.0 {
        return Vec::new();
    }
    let spacing = spacing.max(0.5);
    let mut out = Vec::with_capacity(points.len() * 2);
    out.push(first);
    let mut since_last = 0.0_f64;
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if !a.is_finite() || !b.is_finite() {
            continue;
        }
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= 1e-9 {
            continue;
        }
        let mut travelled = 0.0;
        while since_last + (len - travelled) >= spacing {
            let step = spacing - since_last;
            if step <= 0.0 {
                break;
            }
            travelled += step;
            let t = (travelled / len).clamp(0.0, 1.0);
            out.push(chart::Point::new(a.x + dx * t, a.y + dy * t));
            since_last = 0.0;
        }
        since_last += len - travelled;
    }
    if let Some(last) = points.last().filter(|point| point.is_finite()).copied() {
        if let Some(previous) = out.last().copied() {
            let gap = (last.x - previous.x).hypot(last.y - previous.y);
            if gap > spacing * 0.2 {
                out.push(last);
            }
        }
    }
    out
}

/// One series value at the shared hovered x, used by the multi-row tooltip.
///
/// A series with no finite sample at the hovered time still gets a row, with
/// `value: None` and `value_text` set to the unavailable marker, so the tooltip
/// shows an honest gap instead of a fabricated zero. Its `pixel` carries a NaN
/// y and is never drawn as a marker.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartHitEntry {
    pub series_index: usize,
    pub label: String,
    pub value_text: String,
    pub value: Option<f64>,
    pub color: SeriesColor,
    pub pixel: chart::Point,
    /// Whether this series is drawn as bars in the active presentation.
    pub is_bar: bool,
    /// Bucket aggregate metadata for this series at the hovered time.
    pub bucket: Option<ChartBucketMeta>,
    /// Secondary tooltip line with min/max/count or a gap message.
    pub detail_text: String,
    /// Drawing style label for this series in the active presentation.
    pub style_text: Option<String>,
}

impl ChartHitEntry {
    /// True when the series has no finite sample at the hovered x.
    pub fn is_missing(&self) -> bool {
        self.value.is_none()
    }
}

/// One sample hit used for crosshair and tooltip rendering.
///
/// The primary fields (`series_index`, `point_index`, `sample`, `pixel`,
/// `series_label`, `value_text`, `time_text`) keep the nearest-series meaning
/// callers already rely on. `at` is the shared hovered timestamp and `entries`
/// holds every series at that x, so a multi-series chart can show all values
/// at once.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartHit {
    pub series_index: usize,
    pub point_index: Option<usize>,
    pub sample: SeriesPoint,
    pub pixel: chart::Point,
    pub series_label: String,
    pub value_text: String,
    pub time_text: String,
    /// Shared hovered timestamp, in caller clock seconds.
    pub at: i64,
    /// Crosshair anchor: the shared x with the primary series' value height.
    pub crosshair: chart::Point,
    /// Every series value at `at`, in series order.
    pub entries: Vec<ChartHitEntry>,
    /// Shared timeline bucket interval metadata when this hit is a bucket.
    pub bucket: Option<ChartBucketSpan>,
}

impl ChartHit {
    /// Entry for a series index, when the chart reported it.
    pub fn entry(&self, series_index: usize) -> Option<&ChartHitEntry> {
        self.entries
            .iter()
            .find(|entry| entry.series_index == series_index)
    }

    /// Entry for the nearest series, falling back to the first row.
    pub fn primary_entry(&self) -> Option<&ChartHitEntry> {
        self.entry(self.series_index)
            .or_else(|| self.entries.first())
    }
}

/// Resolves the nearest sample or bar under a cursor in plot bounds.
pub fn hit_test(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    cursor_x: f32,
    cursor_y: f32,
) -> Option<ChartHit> {
    hit_test_windowed(input, plot_bounds, cursor_x, cursor_y, ChartWindow::FULL)
}

/// Resolves the nearest sample or bar under a cursor in the zoomed view.
pub fn hit_test_windowed(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    cursor_x: f32,
    cursor_y: f32,
    window: ChartWindow,
) -> Option<ChartHit> {
    let plot = pad_d2d(plot_bounds);
    if plot.is_empty() || !cursor_x.is_finite() || !cursor_y.is_finite() {
        return None;
    }
    let cursor = chart::Point::new(cursor_x as f64, cursor_y as f64);
    if !plot.contains(cursor) {
        return None;
    }
    if input.presentation.is_bar() {
        return hit_bar_windowed(input, plot_bounds, cursor, window);
    }
    match input.presentation {
        ChartPresentation::Line | ChartPresentation::Area | ChartPresentation::Dotted => {
            hit_line_windowed(input, plot, cursor, window)
        }
        ChartPresentation::Combo => hit_combo_windowed(input, plot_bounds, plot, cursor, window),
        _ => None,
    }
}

fn hit_line_windowed(
    input: &ChartInput<'_>,
    plot: chart::Rect,
    cursor: chart::Point,
    window: ChartWindow,
) -> Option<ChartHit> {
    let domains = input_line_domains(input, window);
    hit_line_with_domains(input, plot, cursor, domains, |_| true)
}

/// Nearest finite sample inside the x domain, never one clipped outside the view.
fn nearest_visible_x_index(
    points: &[SeriesPoint],
    x_domain: chart::Domain,
    plot: chart::Rect,
    cursor_x: f64,
) -> Option<usize> {
    if x_domain.is_empty() || !cursor_x.is_finite() {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for (index, sample) in points.iter().enumerate() {
        if !sample.value.is_finite() || !x_domain.contains(sample.at as f64) {
            continue;
        }
        let x = chart::scale_x(x_domain, plot, sample.at as f64);
        let distance = (x - cursor_x).abs();
        if !distance.is_finite() {
            continue;
        }
        let replace = match best {
            None => true,
            Some((_, best_distance)) => distance < best_distance,
        };
        if replace {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

fn hit_time_text(input: &ChartInput<'_>, at: i64, bucket: Option<ChartBucketSpan>) -> String {
    match bucket {
        Some(span) => bucket_tooltip_text(input, span),
        None => input_time_label(input, at),
    }
}

fn hit_bucket_span(
    input: &ChartInput<'_>,
    series_index: usize,
    at: i64,
) -> Option<ChartBucketSpan> {
    input
        .bucket_at(series_index, at)
        .map(|(_, meta)| meta)
        .or_else(|| input.any_bucket_at(at).map(|(_, meta)| meta))
        .map(ChartBucketMeta::span)
}

fn hit_line_with_domains(
    input: &ChartInput<'_>,
    plot: chart::Rect,
    cursor: chart::Point,
    domains: LineDomains,
    include: impl Fn(usize) -> bool,
) -> Option<ChartHit> {
    if domains.x.is_empty() || domains.y.is_empty() {
        return None;
    }
    let mut best: Option<(usize, usize, SeriesPoint, chart::Point, f64)> = None;
    for (series_index, series) in input.series.iter().enumerate() {
        if !include(series_index) {
            continue;
        }
        if !series_drawable(series) {
            continue;
        }
        let Some(point_index) = nearest_visible_x_index(&series.points, domains.x, plot, cursor.x)
        else {
            continue;
        };
        let sample = series.points[point_index];
        let pixel = chart::Point::new(
            chart::scale_x(domains.x, plot, sample.at as f64),
            chart::scale_y(domains.y, plot, sample.value),
        );
        let distance = (pixel.x - cursor.x).abs();
        let replace = match best {
            None => true,
            Some((_, _, _, _, best_distance)) => distance < best_distance,
        };
        if replace {
            best = Some((series_index, point_index, sample, pixel, distance));
        }
    }
    let (series_index, point_index, sample, pixel, _) = best?;
    let at = sample.at;
    let entries = line_entries(input, at, domains, plot);
    let bucket = hit_bucket_span(input, series_index, at);
    Some(ChartHit {
        series_index,
        point_index: Some(point_index),
        sample,
        pixel,
        series_label: input.series_label(series_index).to_string(),
        value_text: input.unit.format_value(sample.value),
        time_text: hit_time_text(input, at, bucket),
        at,
        crosshair: pixel,
        entries,
        bucket,
    })
}

fn hit_combo_windowed(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    plot: chart::Rect,
    cursor: chart::Point,
    window: ChartWindow,
) -> Option<ChartHit> {
    let geometry = combo_bar_geometry_windowed(input, plot_bounds, window);
    let domains = input_combo_domains(input, window);
    if let Some(segment) = bar_hit(&geometry.segments, cursor) {
        let category = geometry.categories.get(segment.category)?;
        let at = category.at;
        let entries = bar_entries(input, &geometry, segment.category, plot);
        let slot = if geometry.categories.is_empty() {
            0.0
        } else {
            plot.width / geometry.categories.len() as f64
        };
        let category_x = timeline_x_for_at(input, at, plot)
            .unwrap_or_else(|| plot.x + slot * (segment.category as f64 + 0.5));
        let bucket = hit_bucket_span(input, segment.series, at);
        return Some(ChartHit {
            series_index: segment.series,
            point_index: None,
            sample: SeriesPoint {
                at,
                value: segment.value,
            },
            pixel: segment.rect.center(),
            series_label: input.series_label(segment.series).to_string(),
            value_text: input.unit.format_value(segment.value),
            time_text: hit_time_text(input, at, bucket),
            at,
            crosshair: chart::Point::new(
                category_x,
                chart::scale_y(domains.y, plot, segment.value),
            ),
            entries,
            bucket,
        });
    }
    hit_line_with_domains(input, plot, cursor, domains, |series_index| {
        combo_series_has_curve(input, series_index)
    })
}

fn hit_bar_windowed(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    cursor: chart::Point,
    window: ChartWindow,
) -> Option<ChartHit> {
    let geometry = bar_geometry_windowed(input, plot_bounds, window);
    let segment = bar_hit(&geometry.segments, cursor)?;
    let category = geometry.categories.get(segment.category)?;
    let at = category.at;
    let plot = pad_d2d(plot_bounds);
    let entries = bar_entries(input, &geometry, segment.category, plot);
    let slot = if geometry.categories.is_empty() {
        0.0
    } else {
        plot.width / geometry.categories.len() as f64
    };
    let category_x = timeline_x_for_at(input, at, plot)
        .unwrap_or_else(|| plot.x + slot * (segment.category as f64 + 0.5));
    let bucket = hit_bucket_span(input, segment.series, at);
    Some(ChartHit {
        series_index: segment.series,
        point_index: None,
        sample: SeriesPoint {
            at,
            value: segment.value,
        },
        pixel: segment.rect.center(),
        series_label: input.series_label(segment.series).to_string(),
        value_text: input.unit.format_value(segment.value),
        time_text: hit_time_text(input, at, bucket),
        at,
        crosshair: chart::Point::new(
            category_x,
            chart::scale_y(geometry.domain, plot, segment.value),
        ),
        entries,
        bucket,
    })
}

/// Finds the painted bar under a cursor and returns its bucket metadata.
/// Line/area/dot marks, gaps, overlays and non-bar Combo layers return None.
pub fn bar_bucket_at(
    input: &ChartInput<'_>,
    plot_bounds: D2D_RECT_F,
    cursor_x: f32,
    cursor_y: f32,
) -> Option<ChartBucketMeta> {
    if !cursor_x.is_finite() || !cursor_y.is_finite() {
        return None;
    }
    let cursor = chart::Point::new(cursor_x as f64, cursor_y as f64);
    let geometry = match input.presentation {
        ChartPresentation::Bars
        | ChartPresentation::GroupedBars
        | ChartPresentation::StackedBars => {
            bar_geometry_windowed(input, plot_bounds, ChartWindow::FULL)
        }
        ChartPresentation::Combo => {
            combo_bar_geometry_windowed(input, plot_bounds, ChartWindow::FULL)
        }
        _ => return None,
    };
    let segment = bar_hit(&geometry.segments, cursor)?;
    if segment.rect.width <= 0.0 || segment.rect.height <= 0.0 {
        return None;
    }
    let category = geometry.categories.get(segment.category)?;
    input
        .bucket_at(segment.series, category.at)
        .or_else(|| input.any_bucket_at(category.at))
        .map(|(_, meta)| meta)
}

/// Whether a series is drawn as bars in this presentation.
fn entry_is_bar(input: &ChartInput<'_>, series_index: usize) -> bool {
    match input.presentation {
        ChartPresentation::Bars
        | ChartPresentation::GroupedBars
        | ChartPresentation::StackedBars => true,
        ChartPresentation::Combo => combo_layers(input)
            .iter()
            .any(|layer| layer.series == series_index && layer.style == ComboLayerStyle::Bars),
        _ => false,
    }
}

/// Last finite sample exactly at `at`, matching `align_series` duplicate rules.
fn series_value_at(series: &Series, at: i64) -> Option<f64> {
    let mut found = None;
    for point in &series.points {
        if point.at == at && point.value.is_finite() {
            found = Some(point.value);
        }
    }
    found
}

fn entry_value(input: &ChartInput<'_>, series_index: usize, at: i64) -> Option<f64> {
    let series = input.series.get(series_index)?;
    if !series_drawable(series) {
        return None;
    }
    series_value_at(series, at)
}

fn entry_style_label(input: &ChartInput<'_>, series_index: usize) -> String {
    match input.presentation {
        ChartPresentation::Combo => {
            let style = input.combo_style(series_index);
            match style.overlay {
                Some(overlay) if overlay != style.style => {
                    format!("{} + {}", style.style.label(), overlay.label())
                }
                _ => style.style.label().to_string(),
            }
        }
        other => other.label().to_string(),
    }
}

fn bucket_entry_detail(input: &ChartInput<'_>, bucket: &ChartBucketMeta) -> String {
    if bucket.observations == 0 || bucket.average.is_none() {
        return "No readings in this interval".to_string();
    }
    if bucket.observations == 1 {
        if let Some(value) = bucket.average.or(bucket.min).or(bucket.max) {
            return format!("{} · 1 reading", input.unit.format_value(value));
        }
    }
    let min = bucket
        .min
        .map(|value| input.unit.format_value(value))
        .unwrap_or_else(|| UNAVAILABLE_TEXT.to_string());
    let max = bucket
        .max
        .map(|value| input.unit.format_value(value))
        .unwrap_or_else(|| UNAVAILABLE_TEXT.to_string());
    format!("min {min} · max {max} · {} readings", bucket.observations)
}

fn chart_hit_entry(
    input: &ChartInput<'_>,
    series_index: usize,
    value: Option<f64>,
    pixel: chart::Point,
    at: i64,
) -> ChartHitEntry {
    let bucket = input.bucket_at(series_index, at).map(|(_, meta)| meta);
    let detail_text = bucket
        .as_ref()
        .map(|meta| bucket_entry_detail(input, meta))
        .unwrap_or_default();
    let style_text = bucket
        .is_some()
        .then(|| entry_style_label(input, series_index));
    ChartHitEntry {
        series_index,
        label: input.series_label(series_index).to_string(),
        value_text: value
            .map(|value| input.unit.format_value(value))
            .unwrap_or_else(|| UNAVAILABLE_TEXT.to_string()),
        value,
        color: input.series_color(series_index),
        pixel,
        is_bar: entry_is_bar(input, series_index),
        bucket,
        detail_text,
        style_text,
    }
}

/// One row per series at a shared time for line and combo charts.
fn line_entries(
    input: &ChartInput<'_>,
    at: i64,
    domains: LineDomains,
    plot: chart::Rect,
) -> Vec<ChartHitEntry> {
    let x = chart::scale_x(domains.x, plot, at as f64);
    (0..input.series.len())
        .map(|series_index| {
            let value = entry_value(input, series_index, at);
            let pixel = match value {
                Some(value) => chart::Point::new(x, chart::scale_y(domains.y, plot, value)),
                // Built directly so the NaN y survives; `Point::new` would zero it.
                None => chart::Point { x, y: f64::NAN },
            };
            chart_hit_entry(input, series_index, value, pixel, at)
        })
        .collect()
}

/// One row per series for the hovered bar category.
fn bar_entries(
    input: &ChartInput<'_>,
    geometry: &BarGeometry,
    category_index: usize,
    plot: chart::Rect,
) -> Vec<ChartHitEntry> {
    let at = geometry
        .categories
        .get(category_index)
        .map(|category| category.at)
        .unwrap_or(0);
    let slot = if geometry.categories.is_empty() {
        0.0
    } else {
        plot.width / geometry.categories.len() as f64
    };
    let x = plot.x + slot * (category_index as f64 + 0.5);
    (0..input.series.len())
        .map(|series_index| {
            let value = entry_value(input, series_index, at);
            let pixel = match value {
                Some(value) => chart::Point::new(x, chart::scale_y(geometry.domain, plot, value)),
                None => chart::Point { x, y: f64::NAN },
            };
            chart_hit_entry(input, series_index, value, pixel, at)
        })
        .collect()
}

/// Formats an axis tick with the unit's own display rules.
pub fn format_tick(unit: MetricUnit, value: f64) -> String {
    unit.format_value(value)
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    (year, month as u32, day as u32)
}

/// Formats a timestamp compactly for the selected range, in UTC.
pub fn format_time_label(at: i64, range: Range) -> String {
    let (year, month, day, hour, minute, second) = local_parts_or_utc(at);
    match range {
        Range::Live => format!("{hour:02}:{minute:02}:{second:02}"),
        Range::Day => format!("{hour:02}:{minute:02}"),
        Range::Week => format!("{month:02}-{day:02}"),
        Range::Month | Range::Lifetime => format!("{year:04}-{month:02}"),
    }
}

/// Local calendar parts for axis labels and tooltips, falling back to UTC
/// arithmetic when the platform conversion is unavailable.
fn local_parts_or_utc(at: i64) -> (i64, i64, i64, i64, i64, i64) {
    if let Some(parts) = crate::clock::local_parts_from_unix_seconds(at) {
        return parts;
    }
    let days = at.div_euclid(86_400);
    let day_seconds = at.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (
        year,
        i64::from(month),
        i64::from(day),
        day_seconds / 3_600,
        (day_seconds % 3_600) / 60,
        day_seconds % 60,
    )
}

/// Formats a timestamp for the visible duration, independent of the range
/// name: short connected windows show clock time, multi-day windows dates and
/// year-scale windows months.
pub fn format_time_label_for_duration(at: i64, duration_seconds: i64) -> String {
    let (year, month, day, hour, minute, second) = local_parts_or_utc(at);
    let duration = duration_seconds.max(0);
    if duration <= 2 * 3_600 {
        format!("{hour:02}:{minute:02}:{second:02}")
    } else if duration <= 2 * 86_400 {
        format!("{hour:02}:{minute:02}")
    } else if duration <= 120 * 86_400 {
        format!("{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}")
    }
}

fn input_time_duration(input: &ChartInput<'_>) -> Option<i64> {
    input
        .time_window
        .map(HistoryWindow::duration_seconds)
        .filter(|duration| *duration > 0)
}

/// Tooltip and axis timestamp text for this chart input.
pub fn input_time_label(input: &ChartInput<'_>, at: i64) -> String {
    match input_time_duration(input) {
        Some(duration) => format_time_label_for_duration(at, duration),
        None => format_time_label(at, input.range),
    }
}

/// Human wording for one stored history resolution.
pub fn resolution_phrase(resolution: HistoryResolution) -> &'static str {
    match resolution {
        HistoryResolution::Raw => "raw readings",
        HistoryResolution::Minute => "minute averages",
        HistoryResolution::Hour => "hourly averages",
        HistoryResolution::Day => "daily averages",
    }
}

fn format_interval_endpoint(at: i64, visible_duration: i64, span: i64) -> String {
    let days = at.div_euclid(86_400);
    let day_seconds = at.rem_euclid(86_400);
    let hour = day_seconds / 3_600;
    let minute = (day_seconds % 3_600) / 60;
    let second = day_seconds % 60;
    let (year, month, day) = civil_from_days(days);
    if visible_duration <= 2 * 3_600 || span < 60 {
        if visible_duration > 86_400 {
            format!("{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
        } else {
            format!("{hour:02}:{minute:02}:{second:02}")
        }
    } else if visible_duration <= 2 * 86_400 || span < 3_600 {
        if visible_duration > 86_400 {
            format!("{month:02}-{day:02} {hour:02}:{minute:02}")
        } else {
            format!("{hour:02}:{minute:02}")
        }
    } else if visible_duration <= 120 * 86_400 {
        if span < 86_400 {
            format!("{month:02}-{day:02} {hour:02}:{minute:02}")
        } else {
            format!("{month:02}-{day:02}")
        }
    } else if span < 86_400 {
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
    } else if span < 28 * 86_400 {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}")
    }
}

/// Formats a half-open interval `[start, end)` for tooltip and inspection text,
/// using precision suited to the visible duration and interval span.
pub fn format_bucket_interval_label(start: i64, end: i64, visible_duration: Option<i64>) -> String {
    let span = end.saturating_sub(start).max(0);
    let visible = visible_duration.unwrap_or(span).max(0);
    format!(
        "{}–{}",
        format_interval_endpoint(start, visible, span),
        format_interval_endpoint(end, visible, span)
    )
}

fn bucket_tooltip_suffix(span: ChartBucketSpan) -> &'static str {
    match (span.partial, span.current) {
        (true, true) => " · partial current",
        (true, false) => " · partial",
        (false, true) => " · current",
        (false, false) => "",
    }
}

/// Tooltip heading timestamp for a hit, widening to the bucket interval.
pub fn bucket_tooltip_text(input: &ChartInput<'_>, span: ChartBucketSpan) -> String {
    let duration = input_time_duration(input);
    format!(
        "{}{}",
        format_bucket_interval_label(span.start, span.end, duration),
        bucket_tooltip_suffix(span)
    )
}

fn timeline_resolution(input: &ChartInput<'_>) -> Option<HistoryResolution> {
    input
        .buckets
        .iter()
        .find_map(|row| row.first().map(|meta| meta.resolution))
        .or_else(|| input.time_window.map(HistoryResolution::for_window))
}

/// Header summary text while a frozen timeline window is being inspected,
/// naming the absolute interval and its resolution; a single source bucket
/// reports honestly that no finer detail is retained.
pub fn inspection_status_text(input: &ChartInput<'_>) -> Option<String> {
    if !input.inspecting {
        return None;
    }
    let window = input.time_window?;
    if window.is_empty() {
        return None;
    }
    let interval =
        format_bucket_interval_label(window.start, window.end, Some(window.duration_seconds()));
    let resolution = timeline_resolution(input)?;
    let phrase = resolution_phrase(resolution);
    let single_source_bucket = input
        .buckets
        .iter()
        .any(|row| row.len() == 1 && row[0].start == window.start && row[0].end == window.end);
    if single_source_bucket {
        Some(format!(
            "Viewing {interval} · Only {phrase} are available for this period."
        ))
    } else {
        Some(format!("Viewing {interval} · {phrase}"))
    }
}

/// Shortens a label to at most `max_chars` characters, ending in an ellipsis.
pub fn truncate_label(value: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = value.chars().count();
    if count <= max_chars {
        return value.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = value.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn estimated_glyph_width(character: char, font_size: f32) -> f32 {
    let factor = match character {
        ' ' => 0.30,
        'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.28,
        '0'..='9' => 0.58,
        'A'..='Z' => 0.68,
        'a'..='z' => 0.52,
        '-' | '_' | '(' | ')' | '/' | '\\' | '+' | '=' => 0.38,
        '…' => 0.80,
        other if other as u32 > 0x2E80 => 1.0,
        _ => 0.62,
    };
    factor * font_size
}

static TEXT_SCALE_PERCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// Sets the ambient app text scale used by text fitting and measurement.
pub fn set_text_scale_percent(percent: u32) {
    let percent = norlith_core::settings::clamp_app_text_scale_percent(percent);
    TEXT_SCALE_PERCENT.store(percent, std::sync::atomic::Ordering::Relaxed);
}

/// The ambient app text scale in percent.
pub fn text_scale_percent() -> u32 {
    TEXT_SCALE_PERCENT.load(std::sync::atomic::Ordering::Relaxed)
}

/// The ambient app text scale as a multiplier.
pub fn text_scale_factor() -> f32 {
    text_scale_percent() as f32 / 100.0
}

fn sanitize_text_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Number of characters of `char_width` that fit in `available_width` at the
/// ambient text scale. Returns zero for non-positive or non-finite inputs.
pub fn chars_for_width(available_width: f32, char_width: f32) -> usize {
    chars_for_width_at_scale(available_width, char_width, text_scale_factor())
}

fn chars_for_width_at_scale(available_width: f32, char_width: f32, scale: f32) -> usize {
    let char_width = char_width * sanitize_text_scale(scale);
    if !available_width.is_finite()
        || available_width <= 0.0
        || !char_width.is_finite()
        || char_width <= 0.0
    {
        return 0;
    }
    (available_width / char_width).floor() as usize
}

/// Fits a label to an estimated pixel width for the given font size, using
/// narrower estimates for lowercase and punctuation than wide capitals and
/// digits so ordinary values are not truncated early.
pub fn fit_text(value: &str, available_width: f32, font_size: f32) -> String {
    fit_text_at_scale(value, available_width, font_size, text_scale_factor())
}

/// Like `fit_text`, with an explicit font size multiplier for the ambient text
/// scale so truncation matches the scaled glyphs.
pub fn fit_text_at_scale(value: &str, available_width: f32, font_size: f32, scale: f32) -> String {
    if value.is_empty() || !available_width.is_finite() || available_width <= 0.0 {
        return String::new();
    }
    if !font_size.is_finite() || font_size <= 0.0 {
        return String::new();
    }
    let font_size = font_size * sanitize_text_scale(scale);
    let total = value.chars().count();
    let mut width = 0.0_f32;
    let mut fitting = 0usize;
    for character in value.chars() {
        let next = width + estimated_glyph_width(character, font_size);
        if next > available_width {
            break;
        }
        width = next;
        fitting += 1;
    }
    if fitting >= total {
        return value.to_string();
    }
    if fitting == 0 {
        return String::new();
    }
    let mut out: String = value.chars().take(fitting.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Wraps text into at most `max_lines` lines of `max_chars` characters without
/// silently dropping the remainder of a long word. If text does not fit, the
/// last line ends with an ellipsis.
pub fn wrap_lines(value: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    if max_chars == 0 || max_lines == 0 {
        return Vec::new();
    }
    let mut words: Vec<String> = value.split_whitespace().map(ToString::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;
    let mut index = 0;
    while index < words.len() && lines.len() < max_lines {
        let word_len = words[index].chars().count();
        if word_len > max_chars {
            let at_limit = lines.len() + 1 == max_lines;
            if at_limit {
                let chunk = if max_chars == 1 {
                    "…".to_string()
                } else {
                    let kept: String = words[index].chars().take(max_chars - 1).collect();
                    format!("{kept}…")
                };
                lines.push(chunk);
                truncated = true;
                break;
            }
            let chunk: String = words[index].chars().take(max_chars).collect();
            let remainder: String = words[index].chars().skip(max_chars).collect();
            lines.push(chunk);
            if lines.len() >= max_lines {
                truncated = true;
                break;
            }
            words[index] = remainder;
            continue;
        }
        let mut line = String::new();
        while index < words.len() {
            let extra = if line.is_empty() { 0 } else { 1 };
            let needed = line.chars().count() + extra + words[index].chars().count();
            if needed > max_chars {
                break;
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&words[index]);
            index += 1;
        }
        if line.is_empty() {
            lines.push(words[index].chars().take(max_chars).collect());
            index += 1;
        } else {
            lines.push(line);
        }
    }
    if index < words.len() {
        truncated = true;
    }
    if truncated {
        if let Some(last) = lines.last_mut() {
            if max_chars == 1 {
                *last = "…".to_string();
            } else {
                let kept: String = last.chars().take(max_chars - 1).collect();
                *last = format!("{kept}…");
            }
        }
    }
    lines.truncate(max_lines);
    lines
}

/// Labels for the five range chips, in display order.
pub fn range_chip_labels() -> [&'static str; 5] {
    [
        Range::Live.short_label(),
        Range::Day.short_label(),
        Range::Week.short_label(),
        Range::Month.short_label(),
        Range::Lifetime.short_label(),
    ]
}

/// Position of a range in the chip row.
pub fn range_chip_index(range: Range) -> usize {
    Range::ALL
        .iter()
        .position(|&item| item == range)
        .unwrap_or(0)
}

/// Range for a chip position.
pub fn range_chip_at(index: usize) -> Option<Range> {
    Range::ALL.get(index).copied()
}

/// Which range chip a pointer lands on.
pub fn range_chip_hit(bounds: D2D_RECT_F, x: f32, y: f32) -> Option<Range> {
    let index = segment_hit(bounds, Range::ALL.len(), x, y)?;
    range_chip_at(index)
}

/// Draws the shared range chip row with an optional sampled pill position.
pub fn draw_range_chips_at(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    selected: Range,
    hovered: Option<Range>,
    pill_position: Option<f32>,
) {
    let labels = range_chip_labels();
    let selected_index = range_chip_index(selected);
    let hovered_index = hovered.map(range_chip_index);
    canvas.segmented(
        bounds,
        &labels,
        selected_index,
        pill_position,
        hovered_index,
    );
}

/// Draws the shared range chip row.
pub fn draw_range_chips(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    selected: Range,
    hovered: Option<Range>,
) {
    draw_range_chips_at(canvas, bounds, selected, hovered, None);
}

/// Which presentation a pointer selects inside a selector of `presentations`.
pub fn presentation_selector_hit(
    bounds: D2D_RECT_F,
    presentations: &[ChartPresentation],
    x: f32,
    y: f32,
) -> Option<ChartPresentation> {
    let index = segment_hit(bounds, presentations.len(), x, y)?;
    presentations.get(index).copied()
}

/// Draws a presentation selector with an optional sampled pill position.
pub fn draw_presentation_selector_at(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    presentations: &[ChartPresentation],
    selected: ChartPresentation,
    hovered: Option<ChartPresentation>,
    pill_position: Option<f32>,
) {
    if presentations.is_empty() {
        return;
    }
    let labels: Vec<&str> = presentations
        .iter()
        .map(|presentation| presentation.label())
        .collect();
    let selected_index = presentations
        .iter()
        .position(|&item| item == selected)
        .unwrap_or(0);
    let hovered_index =
        hovered.and_then(|value| presentations.iter().position(|&item| item == value));
    canvas.segmented(
        bounds,
        &labels,
        selected_index,
        pill_position,
        hovered_index,
    );
}

/// Draws a presentation selector over the supplied presentations.
pub fn draw_presentation_selector(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    presentations: &[ChartPresentation],
    selected: ChartPresentation,
    hovered: Option<ChartPresentation>,
) {
    draw_presentation_selector_at(canvas, bounds, presentations, selected, hovered, None);
}

/// Default badge width estimate for a short provenance label.
pub fn badge_width(label: &str) -> f32 {
    badge_width_at_scale(label, text_scale_factor())
}

fn badge_width_at_scale(label: &str, scale: f32) -> f32 {
    (label.chars().count() as f32 * 7.0 + SPACE_3 + SPACE_2) * sanitize_text_scale(scale)
}

/// A legend entry with an optional formatted value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegendEntry<'a> {
    pub label: &'a str,
    pub color: SeriesColor,
    pub value: Option<&'a str>,
}

/// Equal horizontal slots for legend items.
pub fn legend_slots(bounds: D2D_RECT_F, count: usize) -> Vec<D2D_RECT_F> {
    if count == 0 {
        return Vec::new();
    }
    let slot_width = width(bounds) / count as f32;
    (0..count)
        .map(|index| {
            let left = bounds.left + slot_width * index as f32;
            let right = if index + 1 == count {
                bounds.right
            } else {
                left + slot_width
            };
            rect(left, bounds.top, right, bounds.bottom)
        })
        .collect()
}

/// Equal vertical slots for stacked legends.
pub fn stacked_slots(bounds: D2D_RECT_F, count: usize) -> Vec<D2D_RECT_F> {
    if count == 0 {
        return Vec::new();
    }
    let slot_height = height(bounds) / count as f32;
    (0..count)
        .map(|index| {
            let top = bounds.top + slot_height * index as f32;
            let bottom = if index + 1 == count {
                bounds.bottom
            } else {
                top + slot_height
            };
            rect(bounds.left, top, bounds.right, bottom)
        })
        .collect()
}

fn combined_legend_text(label: &str, value: Option<&str>) -> String {
    match value {
        Some(value) if !value.is_empty() => format!("{label}  {value}"),
        _ => label.to_string(),
    }
}

/// Draws a single-row legend inside `bounds`.
pub fn draw_legend(canvas: &Canvas<'_>, bounds: D2D_RECT_F, entries: &[LegendEntry<'_>]) {
    if entries.is_empty() || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let slots = legend_slots(bounds, entries.len());
    let center_y = bounds.top + height(bounds) * 0.5;
    for (slot, entry) in slots.iter().zip(entries.iter()) {
        let dot_x = slot.left + SPACE_1 + 3.0;
        canvas.fill_circle(dot_x, center_y, 3.0, series_brush(canvas, entry.color));
        let text_left = (dot_x + 3.0 + SPACE_2).min(slot.right);
        let text_bounds = rect(text_left, slot.top, slot.right, slot.bottom);
        let text = combined_legend_text(entry.label, entry.value);
        draw_text_fit(
            canvas,
            &text,
            text_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

/// Label box on the vertical axis, clamped inside the axis column.
pub fn axis_y_label_rect(axis: D2D_RECT_F, center_y: f32, label_height: f32) -> D2D_RECT_F {
    let height_value = if label_height.is_finite() {
        label_height.max(0.0).min(height(axis))
    } else {
        0.0
    };
    let max_top = (axis.bottom - height_value).max(axis.top);
    let top = (center_y - height_value * 0.5).clamp(axis.top, max_top);
    rect(
        axis.left,
        top,
        axis.right,
        (top + height_value).min(axis.bottom),
    )
}

/// Label box on the horizontal axis, clamped inside the axis strip.
pub fn axis_x_label_rect(axis: D2D_RECT_F, center_x: f32, label_width: f32) -> D2D_RECT_F {
    let width_value = if label_width.is_finite() {
        label_width.max(0.0).min(width(axis))
    } else {
        0.0
    };
    let max_left = (axis.right - width_value).max(axis.left);
    let left = (center_x - width_value * 0.5).clamp(axis.left, max_left);
    rect(
        left,
        axis.top,
        (left + width_value).min(axis.right),
        axis.bottom,
    )
}

/// Evenly spaced category indices for a limited number of x labels.
pub fn category_tick_indices(count: usize, max_ticks: usize) -> Vec<usize> {
    if count == 0 || max_ticks == 0 {
        return Vec::new();
    }
    if count <= max_ticks {
        return (0..count).collect();
    }
    if max_ticks == 1 {
        return vec![0];
    }
    let mut out = Vec::new();
    for step in 0..max_ticks {
        let index = step * (count - 1) / (max_ticks - 1);
        if out.last().copied() != Some(index) {
            out.push(index);
        }
    }
    out
}

/// Normalizes raw slice values into positive shares summing to one.
pub fn slice_fractions(values: &[f64]) -> Vec<f64> {
    let cleaned: Vec<f64> = values
        .iter()
        .map(|&value| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                0.0
            }
        })
        .collect();
    let total: f64 = cleaned.iter().sum();
    if !total.is_finite() || total <= 0.0 {
        return vec![0.0; values.len()];
    }
    cleaned.into_iter().map(|value| value / total).collect()
}

/// One slice of a donut chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DonutSlice<'a> {
    pub label: &'a str,
    pub value: f64,
    pub color: SeriesColor,
}

/// Measured regions and radii of a donut chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DonutLayout {
    pub ring: D2D_RECT_F,
    pub legend: D2D_RECT_F,
    pub center: chart::Point,
    pub outer_radius: f64,
    pub inner_radius: f64,
}

/// Pure donut layout: ring beside the legend when wide, stacked when narrow.
pub fn donut_layout(bounds: D2D_RECT_F) -> DonutLayout {
    donut_layout_for(bounds, 0)
}

/// Petal ring layout that reserves enough stacked legend height for
/// `slice_count` rows so crowded slices do not overlap or clip.
pub fn donut_layout_for(bounds: D2D_RECT_F, slice_count: usize) -> DonutLayout {
    let area = inset(bounds, SPACE_3, SPACE_3);
    let area_width = width(area);
    let area_height = height(area);
    let (ring, legend) = if area_width >= area_height * 1.4 && area_height > 40.0 {
        let ring = rect(area.left, area.top, area.left + area_height, area.bottom);
        let legend_left = (ring.right + SPACE_3).min(area.right);
        let legend = rect(legend_left, area.top, area.right, area.bottom);
        (ring, legend)
    } else {
        let base_height = (area_height * 0.34).clamp(18.0, 120.0).min(area_height);
        let desired_height = if slice_count > 0 {
            (slice_count as f32 * LEGEND_ROW_MIN + SPACE_1 * 2.0).min(area_height)
        } else {
            0.0
        };
        let max_height = (area_height * 0.58)
            .max(18.0_f32.min(area_height))
            .min(area_height);
        let legend_height = base_height.max(desired_height).min(max_height);
        let legend_top = (area.bottom - legend_height).max(area.top);
        let ring = rect(area.left, area.top, area.right, legend_top);
        let legend = rect(area.left, legend_top, area.right, area.bottom);
        (ring, legend)
    };
    let size = width(ring).min(height(ring));
    let outer_radius = (size * 0.5 - 2.0).max(0.0) as f64;
    let inner_radius = outer_radius * 0.24;
    let center = chart::Point::new(
        ring.left as f64 + width(ring) as f64 * 0.5,
        ring.top as f64 + height(ring) as f64 * 0.5,
    );
    DonutLayout {
        ring,
        legend,
        center,
        outer_radius,
        inner_radius,
    }
}

/// Which donut slice lies under a cursor.
pub fn donut_hit(
    fractions: &[f64],
    center: chart::Point,
    outer_radius: f64,
    inner_radius: f64,
    start_angle: f64,
    cursor: chart::Point,
) -> Option<usize> {
    if !center.is_finite()
        || !cursor.is_finite()
        || !outer_radius.is_finite()
        || outer_radius <= 0.0
        || !inner_radius.is_finite()
        || !start_angle.is_finite()
    {
        return None;
    }
    let dx = cursor.x - center.x;
    let dy = cursor.y - center.y;
    let distance = dx.hypot(dy);
    if distance > outer_radius || distance <= inner_radius.max(0.0) {
        return None;
    }
    let tau = std::f64::consts::TAU;
    let point_angle = dy.atan2(dx);
    let mut sweep = point_angle - start_angle;
    while sweep < 0.0 {
        sweep += tau;
    }
    while sweep >= tau {
        sweep -= tau;
    }
    let normalized = sweep / tau;
    let cleaned: Vec<f64> = fractions
        .iter()
        .map(|&fraction| {
            if fraction.is_finite() && fraction > 0.0 {
                fraction.min(1.0)
            } else {
                0.0
            }
        })
        .collect();
    let total: f64 = cleaned.iter().sum();
    if !total.is_finite() || total <= 0.0 {
        return None;
    }
    let mut running = 0.0;
    let mut last_positive = None;
    for (index, fraction) in cleaned.iter().enumerate() {
        if *fraction <= 0.0 {
            continue;
        }
        last_positive = Some(index);
        let share = fraction / total;
        if normalized < running + share {
            return Some(index);
        }
        running += share;
    }
    last_positive
}

/// Relative radial fill of a petal: `inner + (outer - inner) * value / max`.
/// Non-finite input or a non-positive maximum collapses to the inner radius.
pub fn petal_fill_radius(inner_radius: f64, outer_radius: f64, value: f64, max_value: f64) -> f64 {
    let inner = if inner_radius.is_finite() {
        inner_radius.max(0.0)
    } else {
        0.0
    };
    let outer = if outer_radius.is_finite() {
        outer_radius.max(inner)
    } else {
        inner
    };
    if !value.is_finite() || !max_value.is_finite() || max_value <= 0.0 {
        return inner;
    }
    let share = (value / max_value).clamp(0.0, 1.0);
    inner + (outer - inner) * share
}

fn chaikin_closed(points: &[chart::Point], iterations: usize) -> Vec<chart::Point> {
    let mut current = points.to_vec();
    for _ in 0..iterations {
        if current.len() < 3 {
            break;
        }
        let count = current.len();
        let mut next = Vec::with_capacity(count * 2);
        for index in 0..count {
            let a = current[index];
            let b = current[(index + 1) % count];
            next.push(chart::Point::new(
                a.x * 0.75 + b.x * 0.25,
                a.y * 0.75 + b.y * 0.25,
            ));
            next.push(chart::Point::new(
                a.x * 0.25 + b.x * 0.75,
                a.y * 0.25 + b.y * 0.75,
            ));
        }
        current = next;
    }
    current
}

/// Rounded organic petal polygon between an inner hole and outer radius.
/// A gap angle is split across both angular edges so neighbouring petals stay
/// separated; a zero or negative span produces an empty polygon.
pub fn petal_sector_polygon(
    center: chart::Point,
    inner_radius: f64,
    outer_radius: f64,
    start_angle: f64,
    end_angle: f64,
    gap_angle: f64,
    segments: usize,
) -> Vec<chart::Point> {
    if !center.is_finite()
        || !inner_radius.is_finite()
        || !outer_radius.is_finite()
        || !start_angle.is_finite()
        || !end_angle.is_finite()
    {
        return Vec::new();
    }
    let outer = outer_radius.max(0.0);
    let inner = inner_radius.max(0.0).min(outer);
    if outer <= 0.0 {
        return Vec::new();
    }
    let span = end_angle - start_angle;
    if !span.is_finite() || span <= 1e-6 {
        return Vec::new();
    }
    let gap = if gap_angle.is_finite() {
        gap_angle.max(0.0)
    } else {
        0.0
    };
    let half_gap = (gap * 0.5).min(span * 0.4);
    let start = start_angle + half_gap;
    let end = end_angle - half_gap;
    if end <= start {
        return Vec::new();
    }
    let sharp = chart::ring_arc_polygon(center, outer, inner, start, end, segments);
    if sharp.len() < 6 {
        return Vec::new();
    }
    chaikin_closed(&sharp, 2)
}

/// Usable horizontal chord width inside a petal at the text line, in DIPs.
pub fn petal_chord_width(inner_radius: f64, fill_outer_radius: f64, span_radians: f64) -> f32 {
    if !inner_radius.is_finite() || !fill_outer_radius.is_finite() || !span_radians.is_finite() {
        return 0.0;
    }
    let thickness = (fill_outer_radius - inner_radius).max(0.0);
    if thickness <= 0.0 || span_radians <= 0.0 {
        return 0.0;
    }
    let mid_radius = inner_radius + thickness * 0.58;
    let half_span = (span_radians * 0.5).min(std::f64::consts::FRAC_PI_2);
    let chord = 2.0 * mid_radius * half_span.sin() - 4.0;
    if chord.is_finite() && chord > 0.0 {
        chord as f32
    } else {
        0.0
    }
}

/// Which pieces of petal text fit inside a petal without clipping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetalTextFit {
    pub show_value: bool,
    pub show_label: bool,
}

/// Decides whether the value and label fit inside a petal. Crowded slices drop
/// petal text and rely on the integrated legend and hover emphasis instead.
pub fn petal_text_fit(
    value_text: &str,
    label: &str,
    span_radians: f64,
    inner_radius: f64,
    fill_outer_radius: f64,
) -> PetalTextFit {
    petal_text_fit_at_scale(
        value_text,
        label,
        span_radians,
        inner_radius,
        fill_outer_radius,
        text_scale_factor(),
    )
}

fn petal_text_fit_at_scale(
    value_text: &str,
    label: &str,
    span_radians: f64,
    inner_radius: f64,
    fill_outer_radius: f64,
    scale: f32,
) -> PetalTextFit {
    if !inner_radius.is_finite() || !fill_outer_radius.is_finite() || !span_radians.is_finite() {
        return PetalTextFit {
            show_value: false,
            show_label: false,
        };
    }
    let scale = sanitize_text_scale(scale);
    let thickness = (fill_outer_radius - inner_radius).max(0.0);
    let chord = petal_chord_width(inner_radius, fill_outer_radius, span_radians);
    if thickness <= 0.0 || chord <= 6.0 * scale {
        return PetalTextFit {
            show_value: false,
            show_label: false,
        };
    }
    let value_width = value_text.chars().count() as f32 * TYPE_SMALL * 0.68 * scale;
    let label_width = label.chars().count() as f32 * TYPE_MICRO * 0.68 * scale;
    PetalTextFit {
        show_value: thickness >= 14.0 * f64::from(scale) && chord >= value_width,
        show_label: thickness >= 26.0 * f64::from(scale)
            && chord >= label_width
            && chord > 12.0 * scale,
    }
}

fn petal_text_color(fill: D2D1_COLOR_F) -> D2D1_COLOR_F {
    let dark = D2D1_COLOR_F {
        r: 0.08,
        g: 0.10,
        b: 0.14,
        a: 1.0,
    };
    let light = D2D1_COLOR_F {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    if crate::ui::tokens::contrast_ratio(fill, dark)
        >= crate::ui::tokens::contrast_ratio(fill, light)
    {
        dark
    } else {
        light
    }
}

fn petal_gap_angle(full_span: f64) -> f64 {
    if !full_span.is_finite() || full_span <= 0.0 {
        return 0.0;
    }
    (full_span * 0.08).clamp(0.012, PETAL_GAP)
}

fn petal_steps(span: f64) -> usize {
    if !span.is_finite() || span <= 0.0 {
        return 6;
    }
    (span / std::f64::consts::TAU * 96.0)
        .ceil()
        .clamp(6.0, 48.0) as usize
}

/// Center, outer radius and inner radius of a ring gauge.
pub fn ring_geometry(bounds: D2D_RECT_F) -> (chart::Point, f64, f64) {
    let center = chart::Point::new(
        bounds.left as f64 + width(bounds) as f64 * 0.5,
        bounds.top as f64 + height(bounds) as f64 * 0.5,
    );
    let size = width(bounds).min(height(bounds));
    let outer = (size * 0.5 - 4.0).max(0.0) as f64;
    let thickness = (outer * 0.22).clamp(5.0, 16.0).min(outer);
    let inner = (outer - thickness).max(0.0);
    (center, outer, inner)
}

/// Gauge fraction from a reading and an optional full scale (default 100).
pub fn gauge_fraction(value: f64, full_scale: Option<f64>) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let scale = full_scale
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(100.0);
    chart::clamp_fraction(value / scale)
}

/// Center label, caption and sweep of a ring gauge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingSpec<'a> {
    pub fraction: f64,
    pub color: SeriesColor,
    pub center_label: &'a str,
    pub caption: &'a str,
}

/// Estimated pixel width of one line using the shared glyph estimate.
#[cfg(test)]
fn estimated_text_width(value: &str, font_size: f32) -> f32 {
    estimated_text_width_at_scale(value, font_size, text_scale_factor())
}

fn estimated_text_width_at_scale(value: &str, font_size: f32, scale: f32) -> f32 {
    let font_size = font_size * sanitize_text_scale(scale);
    value
        .chars()
        .map(|character| estimated_glyph_width(character, font_size))
        .sum()
}

/// Wraps tooltip lines to the tooltip's inner width so long values and
/// details stay complete instead of ending in an ellipsis. Titles allow four
/// lines and details allow up to sixteen, enough for the longest Cleanup and
/// About hover copy at narrow widths while still bounding a tooltip inside a
/// chart or page viewport.
#[cfg(test)]
fn tooltip_wrapped(title: &str, detail: &str, tooltip_width: f32) -> (Vec<String>, Vec<String>) {
    tooltip_wrapped_at_scale(title, detail, tooltip_width, text_scale_factor())
}

fn tooltip_wrapped_at_scale(
    title: &str,
    detail: &str,
    tooltip_width: f32,
    scale: f32,
) -> (Vec<String>, Vec<String>) {
    const TOOLTIP_TITLE_LINES: usize = 4;
    const TOOLTIP_DETAIL_LINES: usize = 16;
    let inner = (tooltip_width - SPACE_4).max(40.0);
    let title_chars = chars_for_width_at_scale(inner, TYPE_SMALL * 0.72, scale).max(8);
    let detail_chars = chars_for_width_at_scale(inner, TYPE_CAPTION * 0.72, scale).max(8);
    let title_lines = if title.is_empty() {
        Vec::new()
    } else {
        wrap_lines(title, title_chars, TOOLTIP_TITLE_LINES)
    };
    let detail_lines = if detail.is_empty() {
        Vec::new()
    } else {
        wrap_lines(detail, detail_chars, TOOLTIP_DETAIL_LINES)
    };
    (title_lines, detail_lines)
}

/// Tooltip size from its two lines. Width grows up to 360 DIP and then wraps;
/// height grows with the wrapped line count so nothing is cut off.
pub fn tooltip_size(title: &str, detail: &str) -> (f32, f32) {
    tooltip_size_at_scale(title, detail, text_scale_factor())
}

fn tooltip_size_at_scale(title: &str, detail: &str, scale: f32) -> (f32, f32) {
    let scale = sanitize_text_scale(scale);
    let title_width = estimated_text_width_at_scale(title, TYPE_SMALL, scale);
    let detail_width = estimated_text_width_at_scale(detail, TYPE_CAPTION, scale);
    let width = (title_width.max(detail_width) + SPACE_4).clamp(104.0, 360.0);
    let (title_lines, detail_lines) = tooltip_wrapped_at_scale(title, detail, width, scale);
    let title_height = title_lines.len().max(1) as f32 * 18.0 * scale;
    let detail_height = if detail_lines.is_empty() {
        0.0
    } else {
        2.0 * scale + detail_lines.len() as f32 * 16.0 * scale
    };
    let height = (SPACE_2 + title_height + detail_height).max(32.0 * scale);
    (width, height)
}
/// Places a tooltip near an anchor, flipping and clamping inside `bounds`.
pub fn place_tooltip(bounds: D2D_RECT_F, anchor: chart::Point, size: (f32, f32)) -> D2D_RECT_F {
    let bounds_width = width(bounds);
    let bounds_height = height(bounds);
    if bounds_width <= 0.0 || bounds_height <= 0.0 {
        return rect(bounds.left, bounds.top, bounds.left, bounds.top);
    }
    let tip_width = if size.0.is_finite() {
        size.0.max(0.0).min(bounds_width)
    } else {
        0.0
    };
    let tip_height = if size.1.is_finite() {
        size.1.max(0.0).min(bounds_height)
    } else {
        0.0
    };
    let margin = 4.0_f32.min(bounds_width * 0.5).min(bounds_height * 0.5);
    let gap = 10.0;
    let anchor_x = if anchor.x.is_finite() {
        anchor.x as f32
    } else {
        bounds.left
    };
    let anchor_y = if anchor.y.is_finite() {
        anchor.y as f32
    } else {
        bounds.top
    };
    let mut left = anchor_x + gap;
    if left + tip_width > bounds.right - margin {
        left = anchor_x - gap - tip_width;
    }
    let max_left = (bounds.right - margin - tip_width).max(bounds.left + margin);
    let left = left.clamp(bounds.left + margin, max_left);
    let mut top = anchor_y - tip_height * 0.5;
    if top < bounds.top + margin {
        top = anchor_y + gap;
    }
    if top + tip_height > bounds.bottom - margin {
        top = anchor_y - gap - tip_height;
    }
    let max_top = (bounds.bottom - margin - tip_height).max(bounds.top + margin);
    let top = top.clamp(bounds.top + margin, max_top);
    rect(
        left,
        top,
        (left + tip_width).min(bounds.right),
        (top + tip_height).min(bounds.bottom),
    )
}

fn fill_polygon(canvas: &Canvas<'_>, points: &[chart::Point], brush: &ID2D1Brush) {
    if points.len() < 3 {
        return;
    }
    let Ok(factory) = (unsafe { canvas.target.GetFactory() }) else {
        return;
    };
    let Ok(path) = (unsafe { factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { path.Open() }) else {
        return;
    };
    let first = Vector2 {
        x: points[0].x as f32,
        y: points[0].y as f32,
    };
    let closed = unsafe {
        sink.BeginFigure(first, D2D1_FIGURE_BEGIN_FILLED);
        for point in points.iter().skip(1) {
            sink.AddLine(Vector2 {
                x: point.x as f32,
                y: point.y as f32,
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().is_ok()
    };
    if closed {
        let _ = unsafe {
            canvas
                .target
                .FillGeometry(&path, brush, None::<&ID2D1Brush>)
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_fit(
    canvas: &Canvas<'_>,
    value: &str,
    bounds: D2D_RECT_F,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: TextAlign,
    vertical_center: bool,
    brush: &ID2D1Brush,
) {
    if value.is_empty() || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let fitted = fit_text(value, width(bounds), size);
    let _ = canvas.text(&fitted, bounds, size, weight, align, vertical_center, brush);
}

/// Header width available to an inspection status after reserving room for the
/// chart title. The title keeps its width up to 60% of the header so a long
/// status can never collapse it to nothing; the status truncates instead.
fn status_width_budget(header_width: f32, title_width: f32) -> f32 {
    let header_width = header_width.max(0.0);
    let title_reserve = title_width.clamp(0.0, header_width * 0.6);
    (header_width - title_reserve - SPACE_2).max(0.0)
}

fn draw_header(canvas: &Canvas<'_>, layout: &ChartLayout, input: &ChartInput<'_>) {
    if height(layout.header) <= 0.0 {
        return;
    }
    let badge_top = (layout.header.top + 2.0).min(layout.header.bottom);
    let badge_bottom = (badge_top + 18.0).min(layout.header.bottom);
    let mut right = layout.header.right;
    let provenances = header_provenances(input.series);
    for provenance in provenances {
        let Some((label, tone)) = provenance_badge(provenance) else {
            continue;
        };
        let badge = badge_width(label);
        if right - badge < layout.header.left {
            break;
        }
        let badge_rect = rect(right - badge, badge_top, right, badge_bottom);
        if height(badge_rect) > 0.0 {
            canvas.chip(badge_rect, label, tone);
        }
        right -= badge + SPACE_1;
    }
    if let Some(status) = inspection_status_text(input) {
        let available = (right - layout.header.left).max(0.0);
        let width_text = estimated_text_width_at_scale(&status, TYPE_MICRO, text_scale_factor());
        let title_width =
            estimated_text_width_at_scale(input.title, TYPE_SECTION, text_scale_factor());
        let status_width = width_text
            .min(status_width_budget(available, title_width))
            .max(0.0);
        if status_width > 0.0 {
            let status_bounds = rect(
                (right - status_width).max(layout.header.left),
                layout.header.top + 2.0,
                right,
                layout.header.bottom - 2.0,
            );
            draw_text_fit(
                canvas,
                &status,
                status_bounds,
                TYPE_MICRO,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Trailing,
                true,
                brush_ref(&canvas.brushes.muted),
            );
            right = status_bounds.left - SPACE_2;
        }
    }
    let title_right = (right - SPACE_2).max(layout.header.left);
    let title_bounds = rect(
        layout.header.left,
        layout.header.top,
        title_right,
        layout.header.bottom,
    );
    draw_text_fit(
        canvas,
        input.title,
        title_bounds,
        TYPE_SECTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.ink),
    );
}

fn draw_y_axis(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    domain: chart::Domain,
    unit: MetricUnit,
    grid: bool,
) {
    let plot = pad_d2d(layout.plot);
    if plot.is_empty() || width(layout.y_axis) <= 0.0 {
        return;
    }
    let ticks = chart::nice_ticks(domain, chart::DEFAULT_TICK_TARGET);
    let grid_brush = brush_ref(&canvas.brushes.border);
    for tick in ticks {
        if !domain.contains(tick) {
            continue;
        }
        let y = chart::scale_y(domain, plot, tick) as f32;
        if y < layout.plot.top - 0.5 || y > layout.plot.bottom + 0.5 {
            continue;
        }
        if grid {
            canvas.line(layout.plot.left, y, layout.plot.right, y, 1.0, grid_brush);
        }
        let label_bounds = axis_y_label_rect(layout.y_axis, y, 14.0);
        let label = fit_text(&format_tick(unit, tick), width(label_bounds), TYPE_MICRO);
        if !label.is_empty() {
            let _ = canvas.text(
                &label,
                label_bounds,
                TYPE_MICRO,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Trailing,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        }
    }
}

fn draw_line_x_axis(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    input: &ChartInput<'_>,
    domains: LineDomains,
) {
    if domains.x.is_empty() || width(layout.x_axis) <= 0.0 || height(layout.x_axis) <= 0.0 {
        return;
    }
    let plot = pad_d2d(layout.plot);
    let ticks = chart::nice_ticks(domains.x, 4);
    let mut last_right = layout.x_axis.left;
    for tick in ticks {
        if !domains.x.contains(tick) {
            continue;
        }
        let at = tick.round() as i64;
        if !time_label_is_recorded(at, input.recorded_span) {
            continue;
        }
        let x = chart::scale_x(domains.x, plot, tick) as f32;
        if x < layout.plot.left - 0.5 || x > layout.plot.right + 0.5 {
            continue;
        }
        let bounds = axis_x_label_rect(layout.x_axis, x, 56.0);
        if bounds.left < last_right {
            continue;
        }
        last_right = bounds.right;
        let label = input_time_label(input, at);
        draw_text_fit(
            canvas,
            &label,
            bounds,
            TYPE_MICRO,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Center,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

fn draw_bar_x_axis(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    input: &ChartInput<'_>,
    categories: &[BarCategory],
) {
    let plot = pad_d2d(layout.plot);
    if categories.is_empty()
        || plot.is_empty()
        || width(layout.plot) <= 0.0
        || width(layout.x_axis) <= 0.0
        || height(layout.x_axis) <= 0.0
    {
        return;
    }
    let timeline = input
        .time_window
        .filter(|window| window.duration_seconds() > 0);
    let visible: Vec<&BarCategory> = match timeline {
        Some(window) => categories
            .iter()
            .filter(|category| {
                category.at >= window.start
                    && category.at < window.end
                    && time_label_is_recorded(category.at, input.recorded_span)
            })
            .collect(),
        None => categories.iter().collect(),
    };
    if visible.is_empty() {
        return;
    }
    let indices = category_tick_indices(visible.len(), 5);
    let slot_width = width(layout.plot) / categories.len() as f32;
    let mut last_right = layout.x_axis.left;
    for index in indices {
        let category = visible[index];
        let center_x = match timeline {
            Some(window) => {
                let elapsed = category.at as f64 - window.start as f64;
                let fraction = (elapsed / window.duration_seconds() as f64).clamp(0.0, 1.0);
                plot.x as f32 + fraction as f32 * plot.width as f32
            }
            None => layout.plot.left + slot_width * (index as f32 + 0.5),
        };
        let bounds = axis_x_label_rect(layout.x_axis, center_x, 56.0);
        if bounds.left < last_right {
            continue;
        }
        last_right = bounds.right;
        let label = input_time_label(input, category.at);
        draw_text_fit(
            canvas,
            &label,
            bounds,
            TYPE_MICRO,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Center,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

fn draw_line_body(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    window: ChartWindow,
) {
    let plot_bounds = layout.plot;
    let plot = pad_d2d(plot_bounds);
    if plot.is_empty() {
        return;
    }
    let domains = input_line_domains(input, window);
    if domains.x.is_empty() || domains.y.is_empty() {
        draw_empty_state(canvas, plot_bounds, empty_range_message(input.range));
        return;
    }
    draw_y_axis(canvas, layout, domains.y, input.unit, true);
    draw_line_x_axis(canvas, layout, input, domains);
    let reveal = clamp01(motion.reveal);
    if reveal <= 0.0 {
        return;
    }
    let cutoff_x = plot.x + plot.width * reveal as f64;
    let max_points = (width(plot_bounds) as usize).clamp(2, 1024);
    let area_mode = matches!(input.presentation, ChartPresentation::Area);
    let dotted_mode = matches!(input.presentation, ChartPresentation::Dotted);
    for (series_index, series) in input.series.iter().enumerate() {
        if !series_drawable(series) {
            continue;
        }
        let color = input.series_color(series_index);
        let runs = chart_render_runs(input, series, domains, window, max_points);
        if runs.is_empty() {
            continue;
        }
        let brush = series_brush(canvas, color);
        let mut last_drawn: Option<chart::Point> = None;
        for run in &runs {
            if area_mode {
                let polygon = chart::area_polygon(run, domains.x, domains.y, plot, input.baseline);
                if polygon.len() >= 3 {
                    let clipped = if reveal >= 1.0 {
                        polygon
                    } else {
                        clip_polygon_x(&polygon, cutoff_x)
                    };
                    if clipped.len() >= 3 {
                        let fill = with_alpha(token_color(canvas.tokens, color), 0.18);
                        if let Ok(fill_brush) = canvas.brush(fill) {
                            fill_polygon(canvas, &clipped, brush_ref(&fill_brush));
                        }
                    }
                }
            }
            let line_points = scaled_points(run, domains.x, domains.y, plot);
            let shown = if reveal >= 1.0 {
                line_points.clone()
            } else {
                clip_polyline_x(&line_points, cutoff_x)
            };
            if dotted_mode {
                draw_dotted_polyline(canvas, &shown, brush, 2.1);
            } else {
                for pair in shown.windows(2) {
                    canvas.line(
                        pair[0].x as f32,
                        pair[0].y as f32,
                        pair[1].x as f32,
                        pair[1].y as f32,
                        2.0,
                        brush,
                    );
                }
                last_drawn = line_points.last().copied();
            }
        }
        if !dotted_mode && reveal >= 1.0 {
            if let Some(last) = last_drawn {
                canvas.fill_circle(last.x as f32, last.y as f32, 2.5, brush);
            }
        }
    }
}

fn draw_dotted_polyline(
    canvas: &Canvas<'_>,
    points: &[chart::Point],
    brush: &ID2D1Brush,
    radius: f32,
) {
    if points.is_empty() || !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let spacing = (radius as f64 * 3.0).max(5.0);
    for dot in dotted_points(points, spacing) {
        canvas.fill_circle(dot.x as f32, dot.y as f32, radius, brush);
    }
    if let Some(last) = points.last().filter(|point| point.is_finite()) {
        canvas.fill_circle(last.x as f32, last.y as f32, radius + 0.8, brush);
    }
}

fn draw_rounded_bar(canvas: &Canvas<'_>, grown: chart::Rect, radius: f32, color: SeriesColor) {
    if grown.width <= 0.0 || grown.height <= 0.0 {
        return;
    }
    let bounds = to_d2d(grown);
    canvas.fill_round(bounds, radius, series_brush(canvas, color));
    if grown.width > 4.0 && grown.height > 8.0 {
        let highlight_height = (grown.height as f32 * 0.36)
            .max(2.0)
            .min(grown.height as f32 - 2.0);
        let highlight = rect(
            bounds.left + 1.0,
            bounds.top + 1.0,
            bounds.right - 1.0,
            bounds.top + 1.0 + highlight_height,
        );
        if width(highlight) > 0.0 && height(highlight) > 0.0 {
            let sheen = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.22,
            };
            if let Ok(brush) = canvas.brush(sheen) {
                canvas.fill_round(
                    highlight,
                    (radius - 1.0).max(0.5).min(highlight_height * 0.5),
                    brush_ref(&brush),
                );
            }
        }
    }
}

fn draw_bar_body(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    window: ChartWindow,
) {
    let geometry = bar_geometry_windowed(input, layout.plot, window);
    if geometry.domain.is_empty() || geometry.segments.is_empty() {
        draw_empty_state(canvas, layout.plot, empty_range_message(input.range));
        return;
    }
    draw_y_axis(canvas, layout, geometry.domain, input.unit, true);
    draw_bar_x_axis(canvas, layout, input, &geometry.categories);
    let plot = pad_d2d(layout.plot);
    let baseline_y = chart::scale_y(geometry.domain, plot, 0.0);
    let band_width = if geometry.categories.is_empty() {
        0.0
    } else {
        plot.width / geometry.categories.len() as f64
    };
    let reveal = clamp01(motion.reveal);
    if reveal <= 0.0 {
        return;
    }
    for segment in &geometry.segments {
        let grown = if reveal >= 1.0 {
            segment.rect
        } else {
            grow_bar(segment.rect, baseline_y, reveal)
        };
        if grown.width <= 0.0 || grown.height <= 0.0 {
            continue;
        }
        let color = input.series_color(segment.series);
        let radius = bar_corner_radius(band_width, grown.width, grown.height);
        draw_rounded_bar(canvas, grown, radius, color);
    }
}

fn combo_render_runs(
    series: &Series,
    domains: LineDomains,
    max_points: usize,
) -> Vec<Vec<SeriesPoint>> {
    finite_point_runs(&series.points)
        .into_iter()
        .map(|run| {
            run.into_iter()
                .filter(|point| domains.x.contains(point.at as f64))
                .collect::<Vec<_>>()
        })
        .filter(|run| !run.is_empty())
        .map(|run| {
            if run.len() > max_points {
                chart::downsample(&run, max_points)
            } else {
                run
            }
        })
        .filter(|run| !run.is_empty())
        .collect()
}

fn draw_combo_body(
    canvas: &Canvas<'_>,
    layout: &ChartLayout,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    window: ChartWindow,
) {
    let plot_bounds = layout.plot;
    let plot = pad_d2d(plot_bounds);
    if plot.is_empty() {
        return;
    }
    let domains = input_combo_domains(input, window);
    if domains.x.is_empty() || domains.y.is_empty() {
        draw_empty_state(canvas, plot_bounds, empty_range_message(input.range));
        return;
    }
    draw_y_axis(canvas, layout, domains.y, input.unit, true);
    draw_line_x_axis(canvas, layout, input, domains);
    let reveal = clamp01(motion.reveal);
    if reveal <= 0.0 {
        return;
    }
    let cutoff_x = plot.x + plot.width * reveal as f64;
    let layers = combo_layers(input);
    let max_points = (width(plot_bounds) as usize).clamp(2, 1024);
    // Translucent area fills sit under bars and lines.
    for layer in &layers {
        if layer.style != ComboLayerStyle::Area {
            continue;
        }
        let Some(series) = input.series.get(layer.series) else {
            continue;
        };
        if !series_drawable(series) {
            continue;
        }
        let color = input.series_color(layer.series);
        let runs = combo_render_runs(series, domains, max_points);
        for run in &runs {
            let polygon = chart::area_polygon(run, domains.x, domains.y, plot, input.baseline);
            if polygon.len() < 3 {
                continue;
            }
            let clipped = if reveal >= 1.0 {
                polygon
            } else {
                clip_polygon_x(&polygon, cutoff_x)
            };
            if clipped.len() >= 3 {
                let fill = with_alpha(token_color(canvas.tokens, color), 0.16);
                if let Ok(fill_brush) = canvas.brush(fill) {
                    fill_polygon(canvas, &clipped, brush_ref(&fill_brush));
                }
            }
        }
    }
    // Grouped bars share the same category slots and value domain.
    let geometry = combo_bar_geometry_windowed(input, plot_bounds, window);
    let baseline_y = chart::scale_y(domains.y, plot, 0.0);
    let band_width = if geometry.categories.is_empty() {
        0.0
    } else {
        plot.width / geometry.categories.len() as f64
    };
    for segment in &geometry.segments {
        let grown = if reveal >= 1.0 {
            segment.rect
        } else {
            grow_bar(segment.rect, baseline_y, reveal)
        };
        if grown.width <= 0.0 || grown.height <= 0.0 {
            continue;
        }
        let color = input.series_color(segment.series);
        let radius = bar_corner_radius(band_width, grown.width, grown.height);
        draw_rounded_bar(canvas, grown, radius, color);
    }
    // Lines, dotted paths and point markers sit above the bars and fills.
    for layer in &layers {
        if layer.style == ComboLayerStyle::Bars {
            continue;
        }
        let Some(series) = input.series.get(layer.series) else {
            continue;
        };
        if !series_drawable(series) {
            continue;
        }
        let color = input.series_color(layer.series);
        let runs = combo_render_runs(series, domains, max_points);
        if runs.is_empty() {
            continue;
        }
        let brush = series_brush(canvas, color);
        for run in &runs {
            let line_points = scaled_points(run, domains.x, domains.y, plot);
            let shown = if reveal >= 1.0 {
                line_points.clone()
            } else {
                clip_polyline_x(&line_points, cutoff_x)
            };
            if shown.is_empty() {
                continue;
            }
            match layer.style {
                ComboLayerStyle::Dotted => draw_dotted_polyline(canvas, &shown, brush, 2.1),
                ComboLayerStyle::Dots => {
                    for point in &shown {
                        canvas.fill_circle(point.x as f32, point.y as f32, 2.4, brush);
                    }
                }
                ComboLayerStyle::Line | ComboLayerStyle::Area => {
                    for pair in shown.windows(2) {
                        canvas.line(
                            pair[0].x as f32,
                            pair[0].y as f32,
                            pair[1].x as f32,
                            pair[1].y as f32,
                            2.0,
                            brush,
                        );
                    }
                    for point in &shown {
                        canvas.fill_circle(point.x as f32, point.y as f32, 2.4, brush);
                    }
                }
                ComboLayerStyle::Bars => {}
            }
        }
    }
}

fn draw_ring_arcs(
    canvas: &Canvas<'_>,
    center: chart::Point,
    outer: f64,
    inner: f64,
    fraction: f64,
    brush: &ID2D1Brush,
) {
    let progress = chart::clamp_fraction(fraction);
    if progress <= 0.0 || outer <= 0.0 {
        return;
    }
    let (start, end) = chart::arc_angles(chart::TOP_ANGLE, progress);
    let steps = (160.0 * progress).ceil() as usize;
    let polygon = chart::ring_arc_polygon(center, outer, inner, start, end, steps);
    fill_polygon(canvas, &polygon, brush);
}

/// Draws a ring gauge with a center label and caption.
pub fn draw_ring_chart(canvas: &Canvas<'_>, bounds: D2D_RECT_F, spec: &RingSpec<'_>, reveal: f32) {
    let (center, outer, inner) = ring_geometry(bounds);
    if outer <= 0.0 || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let track = chart::ring_arc_polygon(
        center,
        outer,
        inner,
        chart::TOP_ANGLE,
        chart::TOP_ANGLE + std::f64::consts::TAU,
        160,
    );
    fill_polygon(canvas, &track, brush_ref(&canvas.brushes.track));
    let sweep = chart::clamp_fraction(spec.fraction) * chart::clamp_fraction(reveal as f64);
    if sweep > 0.0 {
        draw_ring_arcs(
            canvas,
            center,
            outer,
            inner,
            sweep,
            series_brush(canvas, spec.color),
        );
    }
    let center_y = center.y as f32;
    let label_bounds = rect(
        bounds.left,
        (center_y - 16.0).max(bounds.top),
        bounds.right,
        (center_y + 4.0).min(bounds.bottom),
    );
    let caption_bounds = rect(
        bounds.left,
        label_bounds.bottom,
        bounds.right,
        (label_bounds.bottom + 16.0).min(bounds.bottom),
    );
    draw_text_fit(
        canvas,
        spec.center_label,
        label_bounds,
        TYPE_SECTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.ink),
    );
    draw_text_fit(
        canvas,
        spec.caption,
        caption_bounds,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.muted),
    );
}

/// Motion context for per-slice donut hover fades.
#[derive(Clone, Copy)]
pub struct DonutHover<'a> {
    pub motion: &'a MotionState,
    pub now_ms: u64,
    pub key: &'a str,
}

fn donut_hit_at(fractions: &[f64], bounds: D2D_RECT_F, x: f32, y: f32) -> Option<usize> {
    if fractions.is_empty() || !x.is_finite() || !y.is_finite() {
        return None;
    }
    if fractions.iter().all(|&fraction| fraction <= 0.0) {
        return None;
    }
    let layout = donut_layout_for(bounds, fractions.len());
    if layout.outer_radius <= 0.0 {
        return None;
    }
    let rows = stacked_slots(layout.legend, fractions.len());
    for (index, row) in rows.iter().enumerate() {
        if x >= row.left && x <= row.right && y >= row.top && y <= row.bottom {
            return Some(index);
        }
    }
    donut_hit(
        fractions,
        layout.center,
        layout.outer_radius,
        layout.inner_radius,
        chart::TOP_ANGLE,
        chart::Point::new(x as f64, y as f64),
    )
}

/// Draws the radial petal ring (the Donut/Petals presentation) with its
/// integrated legend and per-petal hover emphasis.
pub fn draw_donut_chart(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    slices: &[DonutSlice<'_>],
    format: impl Fn(f64) -> String,
    reveal: f32,
    mouse: Option<(f32, f32)>,
    hover: Option<DonutHover<'_>>,
) {
    if slices.is_empty() || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        draw_empty_state(canvas, bounds, "No slices to show.");
        return;
    }
    let values: Vec<f64> = slices.iter().map(|slice| slice.value).collect();
    let fractions = slice_fractions(&values);
    if fractions.iter().all(|&fraction| fraction <= 0.0) {
        draw_empty_state(canvas, bounds, "No slices to show.");
        return;
    }
    let layout = donut_layout_for(bounds, slices.len());
    if layout.outer_radius <= 0.0 {
        return;
    }
    let hovered = mouse.and_then(|(x, y)| donut_hit_at(&fractions, bounds, x, y));
    let weight_for = |index: usize| -> f32 {
        let target = if hovered == Some(index) { 1.0 } else { 0.0 };
        hover.map_or(target, |hover| {
            hover.motion.control_fade_slot(
                hover.key,
                index,
                target,
                hover.now_ms,
                motion::DURATION_QUICK,
                Easing::Decelerate,
            )
        })
    };
    let segments = chart::donut_segments(
        layout.center,
        layout.outer_radius,
        layout.inner_radius,
        chart::TOP_ANGLE,
        &fractions,
        96,
    );
    let progress = chart::clamp_fraction(reveal as f64);
    let cutoff = chart::TOP_ANGLE + std::f64::consts::TAU * progress;
    let max_value = values
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value > 0.0)
        .fold(0.0_f64, f64::max);
    if progress > 0.0 {
        // Muted outer petal tracks span each slice's full angular slot.
        for segment in &segments {
            let Some(slice) = slices.get(segment.index) else {
                continue;
            };
            let full_span = segment.end_angle - segment.start_angle;
            if full_span <= 0.0 || segment.start_angle >= cutoff {
                continue;
            }
            let end = segment.end_angle.min(cutoff);
            if end <= segment.start_angle {
                continue;
            }
            let weight = weight_for(segment.index);
            let track_color = mix_color(
                token_color(canvas.tokens, slice.color),
                canvas.tokens.track,
                0.72,
            );
            if let Ok(brush) = canvas.brush(track_color) {
                let outer = layout.outer_radius + 2.0 * f64::from(weight);
                let gap = petal_gap_angle(full_span);
                let steps = petal_steps(end - segment.start_angle);
                let polygon = petal_sector_polygon(
                    layout.center,
                    layout.inner_radius,
                    outer,
                    segment.start_angle,
                    end,
                    gap,
                    steps,
                );
                fill_polygon(canvas, &polygon, brush_ref(&brush));
            }
        }
        // Lighter inner petals sized to each slice's value relative to the largest.
        for segment in &segments {
            let Some(slice) = slices.get(segment.index) else {
                continue;
            };
            let full_span = segment.end_angle - segment.start_angle;
            if full_span <= 0.0 || segment.start_angle >= cutoff {
                continue;
            }
            let end = segment.end_angle.min(cutoff);
            if end <= segment.start_angle {
                continue;
            }
            let weight = weight_for(segment.index);
            let track_outer = layout.outer_radius + 2.0 * f64::from(weight);
            let fill_outer = (petal_fill_radius(
                layout.inner_radius,
                layout.outer_radius,
                slice.value,
                max_value,
            ) + 2.0 * f64::from(weight))
            .min(track_outer)
            .max(layout.inner_radius);
            let base = token_color(canvas.tokens, slice.color);
            let white = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            };
            let inner_color = mix_color(base, white, 0.42 + 0.12 * weight);
            if let Ok(brush) = canvas.brush(inner_color) {
                let gap = petal_gap_angle(full_span);
                let steps = petal_steps(end - segment.start_angle);
                let polygon = petal_sector_polygon(
                    layout.center,
                    layout.inner_radius,
                    fill_outer,
                    segment.start_angle,
                    end,
                    gap,
                    steps,
                );
                fill_polygon(canvas, &polygon, brush_ref(&brush));
            }
        }
        // In-petal value and label only when the petal chord and depth fit them.
        if progress >= 1.0 {
            for segment in &segments {
                let Some(slice) = slices.get(segment.index) else {
                    continue;
                };
                let full_span = segment.end_angle - segment.start_angle;
                if full_span <= 0.0 {
                    continue;
                }
                let gap = petal_gap_angle(full_span);
                let visible_span = (full_span - gap).max(0.0);
                let fill_outer = petal_fill_radius(
                    layout.inner_radius,
                    layout.outer_radius,
                    slice.value,
                    max_value,
                );
                let value_text = format(slice.value);
                let fit = petal_text_fit(
                    &value_text,
                    slice.label,
                    visible_span,
                    layout.inner_radius,
                    fill_outer,
                );
                if !fit.show_value && !fit.show_label {
                    continue;
                }
                let chord =
                    petal_chord_width(layout.inner_radius, fill_outer, visible_span).min(120.0);
                if chord <= 0.0 {
                    continue;
                }
                let mid_angle = segment.start_angle + full_span * 0.5;
                let mid_radius = layout.inner_radius + (fill_outer - layout.inner_radius) * 0.58;
                let cx = (layout.center.x + mid_radius * mid_angle.cos()) as f32;
                let cy = (layout.center.y + mid_radius * mid_angle.sin()) as f32;
                let half = chord * 0.5;
                let value_height = TYPE_SMALL + 1.0;
                let label_height = TYPE_MICRO + 1.0;
                let total_height = if fit.show_label {
                    value_height + label_height
                } else {
                    value_height
                };
                let top = cy - total_height * 0.5;
                let base = token_color(canvas.tokens, slice.color);
                let white = D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                };
                let inner_fill = mix_color(base, white, 0.42 + 0.12 * weight_for(segment.index));
                let text_color = petal_text_color(inner_fill);
                if let Ok(brush) = canvas.brush(text_color) {
                    if fit.show_value {
                        let value_bounds = rect(cx - half, top, cx + half, top + value_height);
                        draw_text_fit(
                            canvas,
                            &value_text,
                            value_bounds,
                            TYPE_SMALL,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            TextAlign::Center,
                            true,
                            brush_ref(&brush),
                        );
                    }
                    if fit.show_label {
                        let label_top = if fit.show_value {
                            top + value_height
                        } else {
                            top
                        };
                        let label_bounds =
                            rect(cx - half, label_top, cx + half, label_top + label_height);
                        draw_text_fit(
                            canvas,
                            slice.label,
                            label_bounds,
                            TYPE_MICRO,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            TextAlign::Center,
                            true,
                            brush_ref(&brush),
                        );
                    }
                }
            }
        }
    }
    let rows = stacked_slots(layout.legend, slices.len());
    for (index, (row, slice)) in rows.iter().zip(slices.iter()).enumerate() {
        if width(*row) <= 0.0 || height(*row) < 8.0 {
            continue;
        }
        let weight = weight_for(index);
        let row_font = if height(*row) >= 16.0 {
            TYPE_CAPTION
        } else {
            TYPE_MICRO
        };
        let center_y = row.top + height(*row) * 0.5;
        let dot_x = row.left + SPACE_1 + 3.0;
        canvas.fill_circle(
            dot_x,
            center_y,
            3.0 + 1.5 * weight,
            series_brush(canvas, slice.color),
        );
        let text_left = (dot_x + 3.0 + SPACE_2).min(row.right);
        let text_bounds = rect(text_left, row.top, row.right, row.bottom);
        let value = format(slice.value);
        let text = combined_legend_text(slice.label, Some(&value));
        if weight <= 0.001 {
            draw_text_fit(
                canvas,
                &text,
                text_bounds,
                row_font,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        } else if weight >= 0.999 {
            draw_text_fit(
                canvas,
                &text,
                text_bounds,
                row_font,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.ink),
            );
        } else if let Ok(brush) =
            canvas.brush(mix_color(canvas.tokens.muted, canvas.tokens.ink, weight))
        {
            draw_text_fit(
                canvas,
                &text,
                text_bounds,
                row_font,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&brush),
            );
        }
    }
}

/// Draws a line sparkline scaled into `bounds`. Gap markers keep full-window
/// timing and split the line instead of connecting across missing buckets.
pub fn draw_sparkline(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    series: &Series,
    color: SeriesColor,
    reveal: f32,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let progress = clamp01(reveal);
    if progress <= 0.0 {
        return;
    }
    let plot = pad_d2d(bounds);
    let cutoff_x = bounds.left as f64 + width(bounds) as f64 * progress as f64;
    let has_gaps = series.points.iter().any(|point| !point.value.is_finite());
    let runs: Vec<Vec<chart::Point>> = if has_gaps {
        let Some(x_min) = series.points.iter().map(|point| point.at).min() else {
            return;
        };
        let Some(x_max) = series.points.iter().map(|point| point.at).max() else {
            return;
        };
        let mut y_min = f64::INFINITY;
        let mut y_max = f64::NEG_INFINITY;
        for point in &series.points {
            if !point.value.is_finite() {
                continue;
            }
            y_min = y_min.min(point.value);
            y_max = y_max.max(point.value);
        }
        if !y_min.is_finite() || !y_max.is_finite() {
            return;
        }
        let x_domain = chart::Domain::new(x_min as f64, x_max as f64);
        let y_domain = chart::Domain::new(y_min, y_max);
        finite_point_runs(&series.points)
            .into_iter()
            .map(|run| scaled_points(&run, x_domain, y_domain, plot))
            .filter(|run| !run.is_empty())
            .collect()
    } else {
        let max_points = (width(bounds) as usize).clamp(2, 512);
        let points = chart::sparkline_points(&series.points, plot, max_points);
        if points.is_empty() {
            Vec::new()
        } else {
            vec![points]
        }
    };
    if runs.is_empty() {
        return;
    }
    for points in &runs {
        if points.len() >= 2 {
            let baseline = plot.bottom();
            let mut polygon = Vec::with_capacity(points.len() + 2);
            polygon.push(chart::Point::new(points[0].x, baseline));
            polygon.extend_from_slice(points);
            polygon.push(chart::Point::new(points[points.len() - 1].x, baseline));
            let clipped = if progress >= 1.0 {
                polygon
            } else {
                clip_polygon_x(&polygon, cutoff_x)
            };
            if clipped.len() >= 3 {
                let fill = with_alpha(token_color(canvas.tokens, color), 0.15);
                if let Ok(brush) = canvas.brush(fill) {
                    fill_polygon(canvas, &clipped, brush_ref(&brush));
                }
            }
        }
    }
    let brush = series_brush(canvas, color);
    for points in &runs {
        let shown = if progress >= 1.0 {
            points.clone()
        } else {
            clip_polyline_x(points, cutoff_x)
        };
        for pair in shown.windows(2) {
            canvas.line(
                pair[0].x as f32,
                pair[0].y as f32,
                pair[1].x as f32,
                pair[1].y as f32,
                1.5,
                brush,
            );
        }
    }
    if progress >= 1.0 {
        if let Some(last) = runs.iter().rev().find_map(|points| points.last()) {
            canvas.fill_circle(last.x as f32, last.y as f32, 2.0, brush);
        }
    }
}

/// Draws a centered empty state inside the chart body.
pub fn draw_empty_state(canvas: &Canvas<'_>, bounds: D2D_RECT_F, message: &str) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let center_y = bounds.top + height(bounds) * 0.5;
    let dash_bounds = rect(
        bounds.left,
        (center_y - 18.0).max(bounds.top),
        bounds.right,
        center_y.min(bounds.bottom),
    );
    draw_text_fit(
        canvas,
        UNAVAILABLE_TEXT,
        dash_bounds,
        TYPE_SECTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.muted),
    );
    let message_bounds = rect(
        bounds.left,
        center_y.max(bounds.top),
        bounds.right,
        (center_y + 18.0).min(bounds.bottom),
    );
    draw_text_fit(
        canvas,
        message,
        message_bounds,
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.faint),
    );
}

/// Draws the unavailable state with its reason text.
pub fn draw_unavailable_state(canvas: &Canvas<'_>, bounds: D2D_RECT_F, reason: &str) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let scale = text_scale_factor();
    let line_height = (TYPE_SMALL + 5.0) * scale;
    let max_chars = chars_for_width(width(bounds), TYPE_SMALL * 0.62).max(1);
    let available_lines = ((height(bounds) / line_height).floor() as usize).max(1);
    let reason_lines = wrap_lines(reason, max_chars, available_lines.saturating_sub(1).max(1));
    let heading_height = (18.0 * scale).min(height(bounds));
    let total_height = heading_height + reason_lines.len() as f32 * line_height;
    let top = bounds.top + ((height(bounds) - total_height) * 0.5).max(0.0);
    let heading_bounds = rect(
        bounds.left,
        top,
        bounds.right,
        (top + heading_height).min(bounds.bottom),
    );
    draw_text_fit(
        canvas,
        "Unavailable",
        heading_bounds,
        TYPE_SECTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        true,
        brush_ref(&canvas.brushes.ink),
    );
    for (index, line) in reason_lines.iter().enumerate() {
        let y = top + heading_height + index as f32 * line_height;
        if y >= bounds.bottom {
            break;
        }
        let line_bounds = rect(
            bounds.left,
            y,
            bounds.right,
            (y + line_height).min(bounds.bottom),
        );
        draw_text_fit(
            canvas,
            line,
            line_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Center,
            true,
            brush_ref(&canvas.brushes.muted),
        );
    }
}

/// Tooltip heading and detail text for a hit.
pub fn tooltip_lines(hit: &ChartHit) -> (String, String) {
    (
        format!("{}  {}", hit.series_label, hit.value_text),
        hit.time_text.clone(),
    )
}

/// Draws a crosshair at a sample pixel inside the plot.
pub fn draw_crosshair(canvas: &Canvas<'_>, plot: D2D_RECT_F, x: f32, y: f32, alpha: f32) {
    if width(plot) <= 0.0 || height(plot) <= 0.0 {
        return;
    }
    let alpha = clamp01(alpha);
    if alpha <= 0.0 {
        return;
    }
    let cx = x.clamp(plot.left, plot.right);
    let cy = y.clamp(plot.top, plot.bottom);
    let line_color = with_alpha(canvas.tokens.muted, alpha * 0.85);
    if let Ok(brush) = canvas.brush(line_color) {
        canvas.line(cx, plot.top, cx, plot.bottom, 1.0, brush_ref(&brush));
        canvas.line(plot.left, cy, plot.right, cy, 1.0, brush_ref(&brush));
    }
    if let Ok(fill) = canvas.brush(with_alpha(canvas.tokens.card, alpha)) {
        canvas.fill_circle(cx, cy, 4.0, brush_ref(&fill));
    }
    if let Ok(ring) = canvas.brush(with_alpha(canvas.tokens.accent, alpha)) {
        canvas.stroke_circle(cx, cy, 4.0, brush_ref(&ring), 2.0);
    }
}

/// Header height of the multi-series tooltip, in DIPs.
const TOOLTIP_HEADER_HEIGHT: f32 = 17.0;
/// Row height of one series entry in the multi-series tooltip, in DIPs.
const TOOLTIP_ROW_HEIGHT: f32 = 16.0;
/// Radius of the colour swatch before each tooltip row, in DIPs.
const TOOLTIP_SWATCH_RADIUS: f32 = 3.0;
/// Widest the multi-series tooltip grows before labels are truncated.
const TOOLTIP_MAX_WIDTH: f32 = 420.0;
/// Narrowest the multi-series tooltip grows.
const TOOLTIP_MIN_WIDTH: f32 = 140.0;
/// Extra width given to each measured text column so real DirectWrite glyph
/// advances never wrap or end in an ellipsis inside the column.
const TOOLTIP_COLUMN_SLACK: f32 = 10.0;
/// Horizontal gap between the label and value columns, in DIPs.
const TOOLTIP_COLUMN_GAP: f32 = SPACE_3;
/// Extra height of one bucket detail line in the multi-series tooltip.
const TOOLTIP_DETAIL_HEIGHT: f32 = 13.0;

/// Estimated width of one tooltip text column plus its slack.
#[cfg(test)]
fn tooltip_text_width(value: &str, font_size: f32) -> f32 {
    tooltip_text_width_at_scale(value, font_size, text_scale_factor())
}

fn tooltip_text_width_at_scale(value: &str, font_size: f32, scale: f32) -> f32 {
    estimated_text_width_at_scale(value, font_size, scale) + TOOLTIP_COLUMN_SLACK
}

/// Display label of one tooltip row, including the series drawing style.
fn tooltip_entry_label(entry: &ChartHitEntry) -> String {
    match entry.style_text.as_deref() {
        Some(style) if !style.is_empty() => format!("{} · {}", entry.label, style),
        _ => entry.label.clone(),
    }
}

/// Height one tooltip entry needs, including its optional bucket detail line.
fn tooltip_entry_height_at_scale(entry: &ChartHitEntry, scale: f32) -> f32 {
    if entry.detail_text.is_empty() {
        TOOLTIP_ROW_HEIGHT * scale
    } else {
        (TOOLTIP_ROW_HEIGHT + TOOLTIP_DETAIL_HEIGHT) * scale
    }
}

/// Width one entry row needs: swatch, gap, label, gap and full value column.
fn tooltip_row_width_at_scale(entry: &ChartHitEntry, scale: f32) -> f32 {
    let label = tooltip_entry_label(entry);
    let label_width = tooltip_text_width_at_scale(&label, TYPE_CAPTION, scale);
    let detail_width = if entry.detail_text.is_empty() {
        0.0
    } else {
        TOOLTIP_SWATCH_RADIUS * 2.0
            + SPACE_2
            + tooltip_text_width_at_scale(&entry.detail_text, TYPE_MICRO, scale)
    };
    let row_width = TOOLTIP_SWATCH_RADIUS * 2.0
        + SPACE_2
        + label_width
        + TOOLTIP_COLUMN_GAP
        + tooltip_text_width_at_scale(&entry.value_text, TYPE_CAPTION, scale);
    row_width.max(detail_width)
}

/// Label and value bounds for one tooltip row. The value column always gets
/// its full measured width plus slack; only the remaining width goes to the
/// label, so values stay on one line and labels truncate only when space is
/// genuinely insufficient.
#[cfg(test)]
fn tooltip_row_columns(
    inner: D2D_RECT_F,
    top: f32,
    row_bottom: f32,
    entry: &ChartHitEntry,
) -> (D2D_RECT_F, D2D_RECT_F) {
    tooltip_row_columns_at_scale(inner, top, row_bottom, entry, text_scale_factor())
}

fn tooltip_row_columns_at_scale(
    inner: D2D_RECT_F,
    top: f32,
    row_bottom: f32,
    entry: &ChartHitEntry,
    scale: f32,
) -> (D2D_RECT_F, D2D_RECT_F) {
    let text_left = (inner.left + TOOLTIP_SWATCH_RADIUS * 2.0 + SPACE_2).min(inner.right);
    let available = (inner.right - text_left).max(0.0);
    let value_needed = tooltip_text_width_at_scale(&entry.value_text, TYPE_CAPTION, scale);
    let value_width = value_needed.min(available);
    let value_left = (inner.right - value_width).max(text_left);
    let label_right = (value_left - TOOLTIP_COLUMN_GAP).max(text_left);
    (
        rect(text_left, top, label_right, row_bottom),
        rect(value_left, top, inner.right, row_bottom),
    )
}

/// Size of the multi-series tooltip: one shared time header plus one row per
/// series.
///
/// The width grows with the widest label and value pair up to
/// [`TOOLTIP_MAX_WIDTH`] and clamps to the chart bounds; the height grows with
/// the row count and clamps to the bounds so placement never leaves the card.
/// Rows that do not fit are reported by [`tooltip_row_plan`] and drawn as a
/// single "+N more" line instead of being clipped.
#[cfg(test)]
pub fn hit_tooltip_size(hit: &ChartHit, bounds: D2D_RECT_F) -> (f32, f32) {
    hit_tooltip_size_at_scale(hit, bounds, text_scale_factor())
}

fn hit_tooltip_size_at_scale(hit: &ChartHit, bounds: D2D_RECT_F, scale: f32) -> (f32, f32) {
    let scale = sanitize_text_scale(scale);
    let mut content_width = tooltip_text_width_at_scale(&hit.time_text, TYPE_SMALL, scale);
    for entry in &hit.entries {
        content_width = content_width.max(tooltip_row_width_at_scale(entry, scale));
    }
    let bounds_width = width(bounds);
    let max_width = if bounds_width.is_finite() && bounds_width > 0.0 {
        let minimum = bounds_width.min(TOOLTIP_MIN_WIDTH);
        let roomy = (bounds_width - SPACE_2).max(minimum);
        TOOLTIP_MAX_WIDTH.min(roomy).min(bounds_width)
    } else {
        TOOLTIP_MAX_WIDTH
    };
    let min_width = TOOLTIP_MIN_WIDTH.min(max_width);
    let padded = content_width + SPACE_3 * 2.0;
    let width_value = padded.clamp(min_width, max_width);
    let entries_height: f32 = hit
        .entries
        .iter()
        .map(|entry| tooltip_entry_height_at_scale(entry, scale))
        .sum();
    let rows_height = if hit.entries.is_empty() {
        TOOLTIP_ROW_HEIGHT * scale
    } else {
        entries_height
    };
    let header_height = TOOLTIP_HEADER_HEIGHT * scale;
    let desired_height = SPACE_2 + header_height + SPACE_1 + rows_height + SPACE_2;
    let bounds_height = height(bounds);
    let max_height = if bounds_height.is_finite() && bounds_height > 0.0 {
        (bounds_height - SPACE_2).max(0.0)
    } else {
        desired_height
    };
    let height_value = desired_height.min(max_height);
    (width_value, height_value)
}

/// Rows shown and rows hidden for a tooltip inner height.
///
/// The header and padding come out first; when not every series row fits, one
/// slot is reserved for a "+N more" line, so a tooltip never clips a row.
#[cfg(test)]
pub fn tooltip_row_plan(entry_count: usize, inner_height: f32) -> (usize, usize) {
    tooltip_row_plan_at_scale(entry_count, inner_height, text_scale_factor())
}

fn tooltip_row_plan_at_scale(entry_count: usize, inner_height: f32, scale: f32) -> (usize, usize) {
    if entry_count == 0 {
        return (0, 0);
    }
    let scale = sanitize_text_scale(scale);
    let usable = if inner_height.is_finite() {
        (inner_height - TOOLTIP_HEADER_HEIGHT * scale - SPACE_1 * scale).max(0.0)
    } else {
        0.0
    };
    let available = (usable / (TOOLTIP_ROW_HEIGHT * scale)).floor().max(0.0) as usize;
    if entry_count <= available {
        return (entry_count, 0);
    }
    if available == 0 {
        return (0, entry_count);
    }
    let shown = available - 1;
    (shown, entry_count - shown)
}

/// Rows shown and rows hidden for a tooltip that may include bucket detail
/// lines. The plan uses each entry's own height and reserves one standard row
/// for the "+N more" line when not every entry fits.
fn tooltip_entry_plan_at_scale(
    entries: &[ChartHitEntry],
    inner_height: f32,
    scale: f32,
) -> (usize, usize) {
    if entries.is_empty() {
        return (0, 0);
    }
    let scale = sanitize_text_scale(scale);
    let usable = if inner_height.is_finite() {
        (inner_height - TOOLTIP_HEADER_HEIGHT * scale - SPACE_1 * scale).max(0.0)
    } else {
        0.0
    };
    let mut shown = 0usize;
    let mut used = 0.0_f32;
    for entry in entries {
        let step = tooltip_entry_height_at_scale(entry, scale);
        if used + step > usable + 0.001 {
            break;
        }
        used += step;
        shown += 1;
    }
    if shown == entries.len() {
        return (shown, 0);
    }
    if shown == 0 {
        return (0, entries.len());
    }
    let more_height = TOOLTIP_ROW_HEIGHT * scale;
    while shown > 0 && used + more_height > usable + 0.001 {
        shown -= 1;
        used -= tooltip_entry_height_at_scale(&entries[shown], scale);
    }
    if shown == 0 {
        return (0, entries.len());
    }
    (shown, entries.len() - shown)
}

/// Draws the multi-series tooltip: the shared time once, then one colour-coded
/// row per series. Missing samples show a hollow swatch and the unavailable
/// marker instead of a fabricated zero.
pub fn draw_hit_tooltip(canvas: &Canvas<'_>, bounds: D2D_RECT_F, hit: &ChartHit) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    if hit.entries.is_empty() {
        let (title, detail) = tooltip_lines(hit);
        draw_tooltip(canvas, bounds, hit.pixel, &title, &detail);
        return;
    }
    let scale = text_scale_factor();
    let size = hit_tooltip_size_at_scale(hit, bounds, scale);
    let placed = place_tooltip(bounds, hit.pixel, size);
    if width(placed) <= 0.0 || height(placed) <= 0.0 {
        return;
    }
    canvas.fill_round(placed, RADIUS_CHIP, brush_ref(&canvas.brushes.tooltip_bg));
    canvas.stroke_round(
        placed,
        RADIUS_CHIP,
        brush_ref(&canvas.brushes.border_strong),
        1.0,
    );
    let inner = inset(placed, SPACE_3, SPACE_2);
    if width(inner) <= 0.0 || height(inner) <= 0.0 {
        return;
    }
    let header_height = TOOLTIP_HEADER_HEIGHT * scale;
    let header_bottom = (inner.top + header_height).min(inner.bottom);
    draw_text_fit(
        canvas,
        &hit.time_text,
        rect(inner.left, inner.top, inner.right, header_bottom),
        TYPE_SMALL,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Leading,
        true,
        brush_ref(&canvas.brushes.tooltip_ink),
    );
    let mut top = header_bottom + SPACE_1 * scale;
    let (shown, hidden) = tooltip_entry_plan_at_scale(&hit.entries, height(inner), scale);
    for entry in hit.entries.iter().take(shown) {
        let entry_height = tooltip_entry_height_at_scale(entry, scale);
        if top + entry_height > inner.bottom + 0.5 {
            break;
        }
        draw_tooltip_entry_row(canvas, inner, top, entry, scale);
        top += entry_height;
    }
    if hidden > 0 {
        let row_height = TOOLTIP_ROW_HEIGHT * scale;
        let more = format!("+{hidden} more");
        draw_text_fit(
            canvas,
            &more,
            rect(
                inner.left,
                top,
                inner.right,
                (top + row_height).min(inner.bottom),
            ),
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.faint),
        );
    }
}

fn draw_tooltip_entry_row(
    canvas: &Canvas<'_>,
    inner: D2D_RECT_F,
    top: f32,
    entry: &ChartHitEntry,
    scale: f32,
) {
    let row_height = TOOLTIP_ROW_HEIGHT * scale;
    let entry_height = tooltip_entry_height_at_scale(entry, scale);
    let row_bottom = (top + row_height).min(inner.bottom);
    if row_bottom <= top {
        return;
    }
    let center_y = top + row_height * 0.5;
    let dot_x = inner.left + TOOLTIP_SWATCH_RADIUS;
    if entry.is_missing() {
        canvas.stroke_circle(
            dot_x,
            center_y,
            TOOLTIP_SWATCH_RADIUS,
            brush_ref(&canvas.brushes.faint),
            1.2,
        );
    } else {
        canvas.fill_circle(
            dot_x,
            center_y,
            TOOLTIP_SWATCH_RADIUS,
            series_brush(canvas, entry.color),
        );
    }
    let (label_bounds, value_bounds) =
        tooltip_row_columns_at_scale(inner, top, row_bottom, entry, scale);
    let row_brush = if entry.is_missing() {
        brush_ref(&canvas.brushes.faint)
    } else {
        brush_ref(&canvas.brushes.tooltip_ink)
    };
    let label = tooltip_entry_label(entry);
    draw_text_fit(
        canvas,
        &label,
        label_bounds,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Leading,
        true,
        row_brush,
    );
    draw_text_fit(
        canvas,
        &entry.value_text,
        value_bounds,
        TYPE_CAPTION,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Trailing,
        true,
        row_brush,
    );
    if !entry.detail_text.is_empty() {
        let detail_top = row_bottom;
        let detail_bottom = (top + entry_height).min(inner.bottom);
        if detail_bottom > detail_top {
            let detail_bounds = rect(
                inner.left + TOOLTIP_SWATCH_RADIUS * 2.0 + SPACE_2,
                detail_top,
                inner.right,
                detail_bottom,
            );
            draw_text_fit(
                canvas,
                &entry.detail_text,
                detail_bounds,
                TYPE_MICRO,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(&canvas.brushes.muted),
            );
        }
    }
}

/// Marks the hovered point on each non-bar series so every tooltip row is
/// locatable in the plot. Bars are already visible, so they are left alone.
fn draw_hit_emphasis(canvas: &Canvas<'_>, plot: D2D_RECT_F, hit: &ChartHit) {
    let plot_rect = pad_d2d(plot);
    if plot_rect.is_empty() {
        return;
    }
    for entry in &hit.entries {
        if entry.is_bar || entry.value.is_none() {
            continue;
        }
        if !entry.pixel.is_finite() || !plot_rect.contains(entry.pixel) {
            continue;
        }
        canvas.fill_circle(
            entry.pixel.x as f32,
            entry.pixel.y as f32,
            2.6,
            series_brush(canvas, entry.color),
        );
    }
}

/// Draws a tooltip box near an anchor, clamped inside `bounds`.
pub fn draw_tooltip(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    anchor: chart::Point,
    title: &str,
    detail: &str,
) {
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    let scale = text_scale_factor();
    let size = tooltip_size_at_scale(title, detail, scale);
    let placed = place_tooltip(bounds, anchor, size);
    if width(placed) <= 0.0 || height(placed) <= 0.0 {
        return;
    }
    canvas.fill_round(placed, RADIUS_CHIP, brush_ref(&canvas.brushes.tooltip_bg));
    canvas.stroke_round(
        placed,
        RADIUS_CHIP,
        brush_ref(&canvas.brushes.border_strong),
        1.0,
    );
    let inner = inset(placed, SPACE_2, SPACE_1);
    let (title_lines, detail_lines) = tooltip_wrapped_at_scale(title, detail, width(placed), scale);
    let mut top = inner.top;
    for line in &title_lines {
        let line_bottom = (top + 17.0 * scale).min(inner.bottom);
        if line_bottom <= top {
            break;
        }
        draw_text_fit(
            canvas,
            line,
            rect(inner.left, top, inner.right, line_bottom),
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.tooltip_ink),
        );
        top = line_bottom;
    }
    if !detail_lines.is_empty() {
        top += 2.0 * scale;
    }
    for line in &detail_lines {
        let line_bottom = (top + 15.0 * scale).min(inner.bottom);
        if line_bottom <= top {
            break;
        }
        draw_text_fit(
            canvas,
            line,
            rect(inner.left, top, inner.right, line_bottom),
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&canvas.brushes.tooltip_ink),
        );
        top = line_bottom;
    }
}

/// Draws one complete chart card with a settled hover overlay.
pub fn draw_chart(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    hover: Option<&ChartHit>,
) {
    draw_chart_with_hover(canvas, bounds, input, motion, hover, 1.0);
}

/// Draws one complete chart card with a settled-agnostic hover overlay and an
/// optional pointer for donut slice and legend emphasis.
pub fn draw_chart_with_hover(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    hover: Option<&ChartHit>,
    hover_alpha: f32,
) {
    draw_chart_with_hover_at_window(
        canvas,
        bounds,
        input,
        motion,
        hover,
        hover_alpha,
        None,
        None,
        ChartWindow::FULL,
    );
}

/// Draws one complete chart card: header, provenance badges, chosen
/// presentation, axes, legend, empty/unavailable state and a fadeable hover
/// crosshair and tooltip or per-slice donut emphasis.
pub fn draw_chart_with_hover_at(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    hover: Option<&ChartHit>,
    hover_alpha: f32,
    mouse: Option<(f32, f32)>,
    donut_hover: Option<DonutHover<'_>>,
) {
    draw_chart_with_hover_at_window(
        canvas,
        bounds,
        input,
        motion,
        hover,
        hover_alpha,
        mouse,
        donut_hover,
        ChartWindow::FULL,
    );
}

/// Same as [`draw_chart_with_hover_at`] with an explicit zoom window for the
/// x-axis chart presentations; ring, donut and sparkline ignore the window.
#[allow(clippy::too_many_arguments)]
pub fn draw_chart_with_hover_at_window(
    canvas: &Canvas<'_>,
    bounds: D2D_RECT_F,
    input: &ChartInput<'_>,
    motion: ChartMotion,
    hover: Option<&ChartHit>,
    hover_alpha: f32,
    mouse: Option<(f32, f32)>,
    donut_hover: Option<DonutHover<'_>>,
    window: ChartWindow,
) {
    let window = window.normalized();
    if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
        return;
    }
    canvas.card(bounds);
    let show_legend = input.series.len() > 1 && input.presentation.uses_legend();
    let show_axes = input.presentation.uses_axes();
    let layout = chart_layout(bounds, show_legend, show_axes);
    draw_header(canvas, &layout, input);
    let state = chart_state(input);
    let state_bounds = if show_axes {
        rect(
            layout.y_axis.left,
            layout.plot.top,
            layout.plot.right,
            if height(layout.x_axis) > 0.0 {
                layout.x_axis.bottom
            } else {
                layout.plot.bottom
            },
        )
    } else {
        layout.plot
    };
    match state {
        chart::ChartState::Unavailable => {
            draw_unavailable_state(canvas, state_bounds, unavailable_reason(input));
            return;
        }
        chart::ChartState::Empty => {
            draw_empty_state(canvas, state_bounds, empty_range_message(input.range));
            return;
        }
        chart::ChartState::Ready => {}
    }
    match input.presentation {
        ChartPresentation::Line | ChartPresentation::Area | ChartPresentation::Dotted => {
            draw_line_body(canvas, &layout, input, motion, window);
        }
        ChartPresentation::Combo => {
            draw_combo_body(canvas, &layout, input, motion, window);
        }
        ChartPresentation::Bars
        | ChartPresentation::GroupedBars
        | ChartPresentation::StackedBars => {
            draw_bar_body(canvas, &layout, input, motion, window);
        }
        ChartPresentation::Ring => {
            let mut drawn = false;
            for (index, series) in input.series.iter().enumerate() {
                if !series_drawable(series) {
                    continue;
                }
                let Some(value) = latest_value(series) else {
                    continue;
                };
                let fraction = gauge_fraction(value, input.full_scale);
                let label = input.unit.format_value(value);
                let spec = RingSpec {
                    fraction,
                    color: input.series_color(index),
                    center_label: &label,
                    caption: input.series_label(index),
                };
                draw_ring_chart(canvas, layout.plot, &spec, motion.reveal);
                drawn = true;
                break;
            }
            if !drawn {
                draw_empty_state(canvas, layout.plot, empty_range_message(input.range));
            }
        }
        ChartPresentation::Donut if !input.composition => {
            draw_empty_state(
                canvas,
                layout.plot,
                "Petals need parts-of-a-whole data; choose Line, Area, Bars, Dotted, Combo or Spark here.",
            );
        }
        ChartPresentation::Donut => {
            let mut slices = Vec::new();
            for (index, series) in input.series.iter().enumerate() {
                if !series_drawable(series) {
                    continue;
                }
                let Some(value) = latest_value(series) else {
                    continue;
                };
                slices.push(DonutSlice {
                    label: input.series_label(index),
                    value,
                    color: input.series_color(index),
                });
            }
            draw_donut_chart(
                canvas,
                layout.plot,
                &slices,
                |value| input.unit.format_value(value),
                motion.reveal,
                mouse,
                donut_hover,
            );
        }
        ChartPresentation::Sparkline => {
            let mut drawn = false;
            for (index, series) in input.series.iter().enumerate() {
                if !series_drawable(series) {
                    continue;
                }
                draw_sparkline(
                    canvas,
                    layout.plot,
                    series,
                    input.series_color(index),
                    motion.reveal,
                );
                drawn = true;
                break;
            }
            if !drawn {
                draw_empty_state(canvas, layout.plot, empty_range_message(input.range));
            }
        }
    }
    if show_legend {
        let values: Vec<Option<String>> = input
            .series
            .iter()
            .map(|series| latest_value(series).map(|value| input.unit.format_value(value)))
            .collect();
        let entries: Vec<LegendEntry<'_>> = (0..input.series.len())
            .map(|index| LegendEntry {
                label: input.series_label(index),
                color: input.series_color(index),
                value: values.get(index).and_then(|value| value.as_deref()),
            })
            .collect();
        draw_legend(canvas, layout.legend, &entries);
    }
    let hover_alpha = clamp01(hover_alpha);
    if let Some(hit) = hover.filter(|hit| show_axes && display_hit_overlay(input, *hit)) {
        if hover_alpha > 0.0 {
            let _ = crate::host::paint_with_alpha(canvas.target, bounds, hover_alpha, || {
                draw_crosshair(
                    canvas,
                    layout.plot,
                    hit.crosshair.x as f32,
                    hit.crosshair.y as f32,
                    1.0,
                );
                draw_hit_emphasis(canvas, layout.plot, hit);
                draw_hit_tooltip(canvas, bounds, hit);
                Ok(())
            });
        }
    }
}

fn display_hit_overlay(input: &ChartInput<'_>, hit: &ChartHit) -> bool {
    input.presentation.uses_axes() && hit.series_index < input.series.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::metrics::MetricId;
    use norlith_core::motion::Easing;

    fn series(provenance: Provenance, points: &[(i64, f64)]) -> Series {
        Series::new(
            MetricId("test.metric"),
            MetricUnit::Percent,
            provenance,
            points
                .iter()
                .map(|&(at, value)| SeriesPoint { at, value })
                .collect(),
        )
    }

    fn input<'a>(series: &'a [Series], presentation: ChartPresentation) -> ChartInput<'a> {
        ChartInput {
            title: "Test",
            unit: MetricUnit::Percent,
            range: Range::Day,
            series,
            labels: &[],
            colors: &[],
            presentation,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: None,
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn chart_layouts_stay_inside_bounds_and_ordered() {
        let bounds = rect(0.0, 0.0, 400.0, 260.0);
        let layout = chart_layout(bounds, true, true);
        assert!(layout.plot.left >= layout.y_axis.right);
        assert!(layout.x_axis.bottom <= bounds.bottom);
        assert!(layout.legend.bottom <= bounds.bottom);
        assert!(width(layout.plot) > 0.0 && height(layout.plot) > 0.0);
        for region in [
            layout.header,
            layout.plot,
            layout.y_axis,
            layout.x_axis,
            layout.legend,
        ] {
            assert!(region.left >= bounds.left - 0.001);
            assert!(region.top >= bounds.top - 0.001);
            assert!(region.right <= bounds.right + 0.001);
            assert!(region.bottom <= bounds.bottom + 0.001);
            assert!(region.right >= region.left && region.bottom >= region.top);
        }
        let compact = chart_layout(bounds, false, false);
        assert_eq!(height(compact.legend), 0.0);
        assert!(compact.plot.left <= compact.plot.right);
        let tiny = chart_layout(rect(0.0, 0.0, 30.0, 20.0), true, true);
        for region in [
            tiny.header,
            tiny.plot,
            tiny.y_axis,
            tiny.x_axis,
            tiny.legend,
        ] {
            assert!(region.right >= region.left && region.bottom >= region.top);
        }
    }

    #[test]
    fn line_domains_cover_points_and_keep_degenerate_series_drawable() {
        let data = [series(
            Provenance::Live,
            &[(0, 10.0), (10, 20.0), (20, 15.0)],
        )];
        let domains = line_domains(&data);
        close(domains.x.min, 0.0);
        close(domains.x.max, 20.0);
        assert!(domains.y.min <= 10.0 && domains.y.max >= 20.0);
        let flat = [series(Provenance::Live, &[(0, 5.0), (5, 5.0)])];
        let flat_domains = line_domains(&flat);
        assert!(flat_domains.y.is_valid() && flat_domains.y.span() > 0.0);
        let hidden = [series(Provenance::Unavailable, &[(0, 1.0)])];
        assert!(line_domains(&hidden).y.is_empty());
    }

    #[test]
    fn chart_state_marks_unavailable_empty_and_single_point_ready() {
        let live_one = [series(Provenance::Live, &[(0, 1.0)])];
        let mut live_input = input(&live_one, ChartPresentation::Line);
        live_input.range = Range::Live;
        assert_eq!(chart_state(&live_input), chart::ChartState::Ready);

        let preview_one = [series(Provenance::Preview, &[(0, 1.0)])];
        assert_eq!(
            chart_state(&input(&preview_one, ChartPresentation::Line)),
            chart::ChartState::Ready
        );
        let single_history = [series(Provenance::History, &[(0, 1.0)])];
        let mut history_day = input(&single_history, ChartPresentation::Line);
        history_day.range = Range::Day;
        assert_eq!(chart_state(&history_day), chart::ChartState::Ready);
        let mut history_month = input(&single_history, ChartPresentation::Line);
        history_month.range = Range::Month;
        assert_eq!(chart_state(&history_month), chart::ChartState::Ready);
        let mut history_all = input(&single_history, ChartPresentation::Line);
        history_all.range = Range::Lifetime;
        assert_eq!(chart_state(&history_all), chart::ChartState::Ready);
        let preview = [series(Provenance::Preview, &[(0, 1.0), (5, 2.0)])];
        assert_eq!(
            chart_state(&input(&preview, ChartPresentation::Line)),
            chart::ChartState::Ready
        );
        assert_eq!(
            empty_range_message(Range::Day),
            "Not enough history for 1D yet."
        );
        assert_eq!(
            empty_range_message(Range::Week),
            "Not enough history for 1W yet."
        );
        assert_eq!(
            empty_range_message(Range::Month),
            "Not enough history for 1M yet."
        );
        assert_eq!(
            empty_range_message(Range::Lifetime),
            "Not enough history for All yet."
        );
        let hidden = [series(Provenance::Unavailable, &[(0, 1.0)])];
        let hidden_input = input(&hidden, ChartPresentation::Line);
        assert_eq!(chart_state(&hidden_input), chart::ChartState::Unavailable);
        assert_eq!(unavailable_reason(&hidden_input), NO_VALUE_REASON);
        let mut custom = hidden_input;
        custom.unavailable_reason = Some("No GPU counters.");
        assert_eq!(unavailable_reason(&custom), "No GPU counters.");
        let blank = [series(Provenance::Preview, &[])];
        assert_eq!(
            chart_state(&input(&blank, ChartPresentation::Line)),
            chart::ChartState::Empty
        );
        let none: [Series; 0] = [];
        assert_eq!(
            chart_state(&input(&none, ChartPresentation::Line)),
            chart::ChartState::Empty
        );
    }

    #[test]
    fn preview_and_other_provenances_get_visible_badges() {
        let preview = series(Provenance::Preview, &[(0, 1.0)]);
        let live = series(Provenance::Live, &[(0, 2.0)]);
        let entries = [preview, live];
        assert_eq!(
            header_provenances(&entries),
            vec![Provenance::Preview, Provenance::Live]
        );
        assert_eq!(
            provenance_badge(Provenance::Preview),
            Some(("Preview", ChipTone::Warning))
        );
        assert_eq!(
            provenance_badge(Provenance::Estimate),
            Some(("Estimate", ChipTone::Accent))
        );
        assert_eq!(
            provenance_badge(Provenance::History),
            Some(("History", ChipTone::Neutral))
        );
        assert_ne!(
            provenance_badge(Provenance::Preview).unwrap().0,
            Provenance::Live.name()
        );
        assert_eq!(provenance_badge(Provenance::Unavailable), None);
        let only_live = [series(Provenance::Live, &[(0, 1.0)])];
        assert_eq!(header_provenances(&only_live), vec![Provenance::Live]);
        let only_unavailable = [series(Provenance::Unavailable, &[])];
        assert!(header_provenances(&only_unavailable).is_empty());
    }

    #[test]
    fn hit_test_tracks_nearest_line_sample_and_formats_tooltip() {
        let data = [series(
            Provenance::Live,
            &[(3600, 10.0), (7200, 20.0), (10800, 15.0)],
        )];
        let spec = input(&data, ChartPresentation::Line);
        let bounds = rect(0.0, 0.0, 200.0, 120.0);
        let domains = line_domains(&data);
        let plot = pad_d2d(bounds);
        let x = chart::scale_x(domains.x, plot, 7200.0) as f32;
        let y = chart::scale_y(domains.y, plot, 20.0) as f32;
        let hit = hit_test(&spec, bounds, x, y).expect("expected hit");
        assert_eq!(hit.series_index, 0);
        assert_eq!(hit.point_index, Some(1));
        assert_eq!(hit.sample.at, 7200);
        assert_eq!(hit.value_text, "20%");
        assert_eq!(hit.time_text, "02:00");
        assert!(hit_test(&spec, bounds, -5.0, 10.0).is_none());
    }

    #[test]
    fn bar_geometry_and_hits_follow_aligned_categories() {
        let data = [series(Provenance::History, &[(0, 2.0), (60, 4.0)])];
        let spec = input(&data, ChartPresentation::Bars);
        let bounds = rect(0.0, 0.0, 200.0, 120.0);
        let geometry = bar_geometry(&spec, bounds);
        assert_eq!(geometry.categories.len(), 2);
        assert_eq!(geometry.categories[1].at, 60);
        assert!(!geometry.segments.is_empty());
        assert!(geometry.domain.contains(0.0));
        assert!(geometry.domain.max >= 4.0);
        let segment = geometry.segments[0];
        let center = segment.rect.center();
        let hit =
            hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("expected bar hit");
        assert_eq!(hit.series_index, 0);
        assert_eq!(hit.sample.value, 2.0);
        assert_eq!(hit.value_text, "2%");
        assert_eq!(hit.time_text, "00:00");
        assert!(bar_hit(&geometry.segments, chart::Point::new(-10.0, -10.0)).is_none());
        let positive = [series(Provenance::Live, &[(0, 2.0), (60, 8.0)])];
        let positive_domain = bar_domain(&positive);
        assert_eq!(positive_domain.min, 0.0);
        assert!(positive_domain.max >= 8.0);
        let negative = [series(Provenance::Live, &[(0, -2.0), (60, -8.0)])];
        let negative_domain = bar_domain(&negative);
        assert_eq!(negative_domain.max, 0.0);
        assert!(negative_domain.min <= -8.0);
        let mixed = [series(Provenance::Live, &[(0, -3.0), (60, 6.0)])];
        let mixed_domain = bar_domain(&mixed);
        assert!(mixed_domain.contains(0.0));
    }

    #[test]
    fn grow_bar_scales_from_baseline() {
        let positive = chart::Rect::new(10.0, 20.0, 20.0, 30.0);
        let zero = grow_bar(positive, 50.0, 0.0);
        close(zero.height, 0.0);
        close(zero.y, 50.0);
        let half = grow_bar(positive, 50.0, 0.5);
        close(half.y, 35.0);
        close(half.height, 15.0);
        let full = grow_bar(positive, 50.0, 1.0);
        close(full.y, 20.0);
        close(full.height, 30.0);
        let negative = chart::Rect::new(10.0, 60.0, 20.0, 20.0);
        let grown = grow_bar(negative, 50.0, 0.5);
        close(grown.y, 55.0);
        close(grown.height, 10.0);
    }

    #[test]
    fn clip_helpers_keep_reveal_inside_plot() {
        let line = [
            chart::Point::new(0.0, 0.0),
            chart::Point::new(10.0, 10.0),
            chart::Point::new(20.0, 0.0),
        ];
        let clipped = clip_polyline_x(&line, 5.0);
        assert_eq!(clipped.len(), 2);
        close(clipped[1].x, 5.0);
        close(clipped[1].y, 5.0);
        assert!(clip_polyline_x(&line, -1.0).is_empty());
        let square = [
            chart::Point::new(0.0, 0.0),
            chart::Point::new(10.0, 0.0),
            chart::Point::new(10.0, 10.0),
            chart::Point::new(0.0, 10.0),
        ];
        let polygon = clip_polygon_x(&square, 5.0);
        assert_eq!(polygon.len(), 4);
        assert!(polygon.iter().all(|point| point.x <= 5.0 + 1e-9));
        assert!(clip_polygon_x(&square, -1.0).is_empty());
        let points = [
            SeriesPoint { at: 0, value: 0.0 },
            SeriesPoint {
                at: 10,
                value: 10.0,
            },
        ];
        let domain = chart::Domain::new(0.0, 10.0);
        let plot = chart::Rect::new(0.0, 0.0, 100.0, 50.0);
        let scaled = scaled_points(&points, domain, domain, plot);
        assert_eq!(scaled.len(), 2);
        close(scaled[0].x, 0.0);
        close(scaled[0].y, 50.0);
        close(scaled[1].x, 100.0);
        close(scaled[1].y, 0.0);
    }

    #[test]
    fn format_and_truncation_helpers_stay_within_bounds() {
        assert_eq!(format_tick(MetricUnit::Percent, 50.0), "50%");
        assert_eq!(format_tick(MetricUnit::Bytes, 1000.0), "1.0 kB");
        assert_eq!(format_tick(MetricUnit::Percent, f64::NAN), UNAVAILABLE_TEXT);
        assert_eq!(format_time_label(0, Range::Live), "00:00:00");
        assert_eq!(format_time_label(3661, Range::Day), "01:01");
        assert_eq!(format_time_label(0, Range::Week), "01-01");
        assert_eq!(format_time_label(86_400, Range::Week), "01-02");
        assert_eq!(format_time_label(31_536_000, Range::Month), "1971-01");
        assert_eq!(truncate_label("abcdef", 4), "abc…");
        assert_eq!(truncate_label("abc", 3), "abc");
        assert_eq!(truncate_label("abc", 0), "");
        assert_eq!(truncate_label("abc", 1), "…");
        assert_eq!(fit_text("abcdef", 1000.0, 12.0), "abcdef");
        assert!(fit_text("abcdef", 20.0, 12.0).chars().count() <= 3);
        assert_eq!(fit_text("abcdef", 0.0, 12.0), "");
        assert_eq!(fit_text("12.5 GB", 60.0, 12.0), "12.5 GB");
        assert_eq!(fit_text("Memory  75.97%", 120.0, 12.0), "Memory  75.97%");
        let wrapped = wrap_lines("one two three four", 7, 2);
        assert_eq!(wrapped.len(), 2);
        assert_eq!(wrapped[0], "one two");
        assert!(wrapped[1].ends_with('…'));
        assert!(wrap_lines("", 10, 2).is_empty());
        assert_eq!(wrap_lines("short", 10, 2), vec!["short".to_string()]);
    }

    #[test]
    fn range_chips_and_presentations_are_addressable() {
        assert_eq!(range_chip_labels(), ["Live", "1D", "1W", "1M", "All"]);
        assert_eq!(range_chip_index(Range::Week), 2);
        assert_eq!(range_chip_at(2), Some(Range::Week));
        assert_eq!(range_chip_at(5), None);
        let bounds = rect(0.0, 0.0, 250.0, 32.0);
        assert_eq!(range_chip_hit(bounds, 160.0, 16.0), Some(Range::Month));
        assert_eq!(range_chip_hit(bounds, -1.0, 16.0), None);
        for presentation in ChartPresentation::ALL {
            assert_eq!(
                ChartPresentation::from_label(presentation.label()),
                Some(presentation)
            );
            assert_eq!(ChartPresentation::ALL[presentation.index()], presentation);
        }
        assert!(ChartPresentation::Line.uses_axes());
        assert!(!ChartPresentation::Donut.uses_axes());
        assert_eq!(default_series_color(0), SeriesColor::Blue);
        assert_eq!(default_series_color(4), SeriesColor::Blue);
        assert_eq!(default_series_color(1), SeriesColor::Teal);
        let selector = [
            ChartPresentation::Line,
            ChartPresentation::Area,
            ChartPresentation::Bars,
        ];
        let selector_bounds = rect(0.0, 0.0, 150.0, 30.0);
        assert_eq!(
            presentation_selector_hit(selector_bounds, &selector, 60.0, 15.0),
            Some(ChartPresentation::Area)
        );
        assert_eq!(
            presentation_selector_hit(selector_bounds, &selector, 150.0, 15.0),
            Some(ChartPresentation::Bars)
        );
        assert_eq!(
            presentation_selector_hit(selector_bounds, &selector, -1.0, 15.0),
            None
        );
    }

    #[test]
    fn tooltip_placement_and_motion_helpers_settle_safely() {
        let bounds = rect(0.0, 0.0, 300.0, 200.0);
        let long_detail =
            "a very long detail description that should wrap instead of clipping off the tooltip";
        let wrapped = tooltip_size("Memory and committed load", long_detail);
        assert!(wrapped.0 <= 360.0 && wrapped.1 > 50.0);
        let (title_lines, detail_lines) =
            tooltip_wrapped("Memory and committed load", long_detail, wrapped.0);
        assert_eq!(title_lines.join(" "), "Memory and committed load");
        assert_eq!(detail_lines.join(" "), long_detail);
        assert!(detail_lines.len() > 1);
        let normal = place_tooltip(bounds, chart::Point::new(50.0, 50.0), (100.0, 40.0));
        assert!(normal.left >= bounds.left && normal.right <= bounds.right);
        assert!(normal.top >= bounds.top && normal.bottom <= bounds.bottom);
        assert!(normal.left >= 50.0);
        let edge = place_tooltip(bounds, chart::Point::new(295.0, 195.0), (100.0, 40.0));
        assert!(edge.right <= bounds.right && edge.bottom <= bounds.bottom);
        assert!(edge.left < 295.0);
        let size = tooltip_size("CPU 42%", "");
        assert!(size.0 >= 104.0 && size.0 <= 360.0);
        assert!(tooltip_size("CPU 42%", "12:00").1 > size.1);
        let memory = tooltip_size("Memory  75.97%", "18:41:41");
        assert_eq!(
            fit_text("Memory  75.97%", memory.0 - SPACE_4, TYPE_SMALL),
            "Memory  75.97%"
        );
        assert_eq!(
            fit_text("18:41:41", memory.0 - SPACE_4, TYPE_CAPTION),
            "18:41:41"
        );
        let long_word = wrap_lines("abcdefghijklmnop", 6, 3);
        assert_eq!(long_word, vec!["abcdef", "ghijkl", "mnop"]);
        let clipped = wrap_lines("abcdefghijklmnop", 6, 2);
        assert_eq!(clipped, vec!["abcdef", "ghijk…"]);
        assert_eq!(ChartMotion::SETTLED.reveal, 1.0);
        assert_eq!(ChartMotion::from_reveal(f32::NAN).reveal, 0.0);
        assert_eq!(ChartMotion::from_reveal(2.0).reveal, 1.0);
        let reduced = MotionState::new(true);
        assert_eq!(
            ChartMotion::from_state(&reduced, 100, ChartPresentation::Line),
            ChartMotion::SETTLED
        );
        assert_eq!(
            ChartMotion::from_state(&reduced, 100, ChartPresentation::Bars),
            ChartMotion::SETTLED
        );
        let mut animated = MotionState::new(false);
        animated.set(CHART, 0.0);
        animated.retarget(CHART, 1.0, 0, 200, Easing::Linear);
        let mid = ChartMotion::from_state(&animated, 100, ChartPresentation::Line).reveal;
        assert!(mid > 0.0 && mid < 1.0);
        animated.set(BAR, 0.0);
        animated.retarget(BAR, 1.0, 0, 200, Easing::Linear);
        let bar_mid = ChartMotion::from_state(&animated, 100, ChartPresentation::Bars).reveal;
        assert!(bar_mid > 0.0 && bar_mid < 1.0);
    }

    #[test]
    fn page_tooltip_details_wrap_beyond_four_lines_with_matching_height() {
        let detail = "Ask Windows to drop the cached pages it would give up first. Cost: Files that were just read may need to be read again. Windows already treats these pages as the cheapest to lose, so little else changes. Hover copy keeps the whole cost readable even when the pointer describes an operation from this page."; // ~300 chars
        assert!(detail.chars().count() > 250);
        let (width, height) = tooltip_size("Standby list, low priority", detail);
        assert!(width <= 360.0);
        let (title_lines, detail_lines) =
            tooltip_wrapped("Standby list, low priority", detail, width);
        assert!(!title_lines.is_empty());
        assert!(
            detail_lines.len() > 4,
            "detail wrapped to {} lines",
            detail_lines.len()
        );
        assert_eq!(detail_lines.join(" "), detail);
        let minimum = SPACE_2 + 18.0 + 2.0 + detail_lines.len() as f32 * 16.0;
        assert!(height >= minimum, "height {height} below {minimum}");
    }

    #[test]
    fn donut_hit_and_slice_fractions_are_normalized() {
        let fractions = slice_fractions(&[1.0, 3.0]);
        close(fractions[0], 0.25);
        close(fractions[1], 0.75);
        let dirty = slice_fractions(&[f64::NAN, -2.0, 4.0]);
        assert_eq!(dirty[0], 0.0);
        assert_eq!(dirty[1], 0.0);
        close(dirty[2], 1.0);
        assert!(slice_fractions(&[0.0, -1.0])
            .iter()
            .all(|&fraction| fraction == 0.0));
        let halves = [0.5, 0.5];
        let center = chart::Point::new(0.0, 0.0);
        assert_eq!(
            donut_hit(
                &halves,
                center,
                10.0,
                4.0,
                chart::TOP_ANGLE,
                chart::Point::new(7.0, 0.0)
            ),
            Some(0)
        );
        assert_eq!(
            donut_hit(
                &halves,
                center,
                10.0,
                4.0,
                chart::TOP_ANGLE,
                chart::Point::new(-7.0, 0.0)
            ),
            Some(1)
        );
        assert_eq!(
            donut_hit(
                &halves,
                center,
                10.0,
                4.0,
                chart::TOP_ANGLE,
                chart::Point::new(2.0, 0.0)
            ),
            None
        );
        assert_eq!(
            donut_hit(
                &halves,
                center,
                10.0,
                4.0,
                chart::TOP_ANGLE,
                chart::Point::new(12.0, 0.0)
            ),
            None
        );
    }

    #[test]
    fn donut_hit_test_tracks_slices_legend_and_the_centre_hole() {
        let slices = [
            DonutSlice {
                label: "Used",
                value: 60.0,
                color: SeriesColor::Blue,
            },
            DonutSlice {
                label: "Free",
                value: 40.0,
                color: SeriesColor::Mint,
            },
        ];
        let values: Vec<f64> = slices.iter().map(|slice| slice.value).collect();
        let fractions = slice_fractions(&values);
        let bounds = rect(0.0, 0.0, 320.0, 220.0);
        let layout = donut_layout(bounds);
        let midpoint = (layout.inner_radius + layout.outer_radius) * 0.5;
        let point = |share: f64, radius: f64| {
            let angle = chart::TOP_ANGLE + std::f64::consts::TAU * share;
            (
                (layout.center.x + radius * angle.cos()) as f32,
                (layout.center.y + radius * angle.sin()) as f32,
            )
        };
        let (first_x, first_y) = point(0.25, midpoint);
        assert_eq!(donut_hit_at(&fractions, bounds, first_x, first_y), Some(0));
        let (second_x, second_y) = point(0.8, midpoint);
        assert_eq!(
            donut_hit_at(&fractions, bounds, second_x, second_y),
            Some(1)
        );
        assert_eq!(
            donut_hit_at(
                &fractions,
                bounds,
                layout.center.x as f32,
                layout.center.y as f32
            ),
            None
        );
        let (outside_x, outside_y) = point(0.25, layout.outer_radius + 1.0);
        assert_eq!(donut_hit_at(&fractions, bounds, outside_x, outside_y), None);
        let rows = stacked_slots(layout.legend, slices.len());
        let row = rows[1];
        assert_eq!(
            donut_hit_at(
                &fractions,
                bounds,
                row.left + 8.0,
                row.top + height(row) * 0.5
            ),
            Some(1)
        );
        assert_eq!(donut_hit_at(&[0.0, 0.0], bounds, first_x, first_y), None);
    }

    #[test]
    fn donut_layout_ring_geometry_and_slots_stay_bounded() {
        let wide = donut_layout(rect(0.0, 0.0, 400.0, 220.0));
        assert!(wide.outer_radius > wide.inner_radius);
        assert!(wide.ring.right <= 400.0 && wide.legend.left >= wide.ring.right);
        assert!(width(wide.ring) > 0.0 && width(wide.legend) > 0.0);
        let tall = donut_layout(rect(0.0, 0.0, 200.0, 320.0));
        assert!(height(tall.ring) > 0.0 && tall.ring.bottom <= tall.legend.top);
        let tiny = donut_layout(rect(0.0, 0.0, 30.0, 24.0));
        assert!(width(tiny.ring) >= 0.0 && width(tiny.legend) >= 0.0);
        assert!(tiny.outer_radius >= tiny.inner_radius);
        let (center, outer, inner) = ring_geometry(rect(0.0, 0.0, 120.0, 120.0));
        close(center.x, 60.0);
        close(center.y, 60.0);
        assert!(outer > inner && inner > 0.0);
        let (_center, small_outer, small_inner) = ring_geometry(rect(0.0, 0.0, 4.0, 4.0));
        assert_eq!(small_outer, 0.0);
        assert_eq!(small_inner, 0.0);
        let rows = stacked_slots(rect(0.0, 0.0, 100.0, 60.0), 3);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].top, 0.0);
        assert_eq!(rows[2].bottom, 60.0);
        let slots = legend_slots(rect(0.0, 0.0, 300.0, 20.0), 3);
        assert_eq!(slots.len(), 3);
        close(slots[0].left as f64, 0.0);
        close(slots[2].right as f64, 300.0);
        assert!(legend_slots(rect(0.0, 0.0, 10.0, 10.0), 0).is_empty());
        assert!(stacked_slots(rect(0.0, 0.0, 10.0, 10.0), 0).is_empty());
    }

    #[test]
    fn axis_labels_category_ticks_and_gauge_clamp() {
        let axis = rect(0.0, 10.0, 60.0, 80.0);
        let top = axis_y_label_rect(axis, 10.0, 14.0);
        assert_eq!(top.top, 10.0);
        assert!(top.bottom <= axis.bottom);
        let bottom = axis_y_label_rect(axis, 80.0, 14.0);
        assert_eq!(bottom.bottom, 80.0);
        let x_axis = rect(10.0, 0.0, 110.0, 16.0);
        let left = axis_x_label_rect(x_axis, 10.0, 40.0);
        assert_eq!(left.left, 10.0);
        assert!(left.right <= x_axis.right);
        let right = axis_x_label_rect(x_axis, 110.0, 40.0);
        assert_eq!(right.right, 110.0);
        assert!(category_tick_indices(0, 5).is_empty());
        assert_eq!(category_tick_indices(1, 5), vec![0]);
        assert_eq!(category_tick_indices(3, 5), vec![0, 1, 2]);
        let ticks = category_tick_indices(10, 5);
        assert_eq!(ticks.len(), 5);
        assert_eq!(ticks[0], 0);
        assert_eq!(*ticks.last().unwrap(), 9);
        assert_eq!(category_tick_indices(10, 1), vec![0]);
        close(gauge_fraction(42.0, None), 0.42);
        close(gauge_fraction(8.0, Some(16.0)), 0.5);
        close(gauge_fraction(f64::NAN, None), 0.0);
        close(gauge_fraction(-5.0, None), 0.0);
        close(gauge_fraction(150.0, None), 1.0);
        let latest = series(Provenance::Live, &[(0, 1.0), (10, 2.0)]);
        assert_eq!(latest_value(&latest), Some(2.0));
        let blank = series(Provenance::Live, &[]);
        assert_eq!(latest_value(&blank), None);
    }

    #[test]
    fn combo_and_dotted_presentations_are_selectable() {
        assert_eq!(ChartPresentation::Combo.label(), "Combo");
        assert_eq!(ChartPresentation::Dotted.label(), "Dotted");
        assert_eq!(
            ChartPresentation::from_label(" combo "),
            Some(ChartPresentation::Combo)
        );
        assert_eq!(
            ChartPresentation::from_label("dotted"),
            Some(ChartPresentation::Dotted)
        );
        assert!(ChartPresentation::Combo.uses_axes());
        assert!(ChartPresentation::Dotted.uses_axes());
        assert!(ChartPresentation::Combo.uses_legend());
        assert!(ChartPresentation::Dotted.uses_legend());
        assert!(!ChartPresentation::Combo.is_bar());
        assert!(!ChartPresentation::Dotted.is_bar());
        let selector = selector_presentations();
        let expected_order = [
            ChartPresentation::Combo,
            ChartPresentation::Line,
            ChartPresentation::Area,
            ChartPresentation::Bars,
            ChartPresentation::Dotted,
            ChartPresentation::Donut,
            ChartPresentation::Sparkline,
        ];
        assert_eq!(selector, expected_order.as_slice());
        assert_eq!(supported_presentations(), selector);
        assert!(selector.contains(&ChartPresentation::Combo));
        assert!(selector.contains(&ChartPresentation::Dotted));
        assert_eq!(ChartPresentation::Donut.label(), "Petals");
        assert_eq!(
            ChartPresentation::from_label("petals"),
            Some(ChartPresentation::Donut)
        );
        assert_eq!(
            ChartPresentation::from_label("Donut"),
            Some(ChartPresentation::Donut)
        );
        assert_eq!(default_presentation(1), ChartPresentation::Line);
        assert_eq!(default_presentation(2), ChartPresentation::Combo);
    }

    #[test]
    fn petal_layout_reserves_legend_rows_for_crowded_slices() {
        let bounds = rect(0.0, 0.0, 240.0, 260.0);
        let two = donut_layout_for(bounds, 2);
        let eight = donut_layout_for(bounds, 8);
        assert!(height(eight.legend) > height(two.legend));
        let rows = stacked_slots(eight.legend, 8);
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|row| height(*row) >= LEGEND_ROW_MIN - 0.01));
        assert!(eight.outer_radius > eight.inner_radius);
        assert!(eight.inner_radius > 0.0);
        assert!(eight.inner_radius < eight.outer_radius * 0.4);
        let wide = donut_layout_for(rect(0.0, 0.0, 400.0, 220.0), 8);
        assert!(wide.legend.left >= wide.ring.right);
        let tiny = donut_layout_for(rect(0.0, 0.0, 30.0, 24.0), 8);
        assert!(width(tiny.ring) >= 0.0 && width(tiny.legend) >= 0.0);
        assert!(tiny.outer_radius >= tiny.inner_radius);
    }

    #[test]
    fn combo_overlay_hit_reaches_second_series_outside_base_bars() {
        let data = [
            series(Provenance::Live, &[(0, 30.0), (10, 40.0), (20, 35.0)]),
            series(Provenance::Live, &[(0, 10.0), (10, 95.0), (20, 20.0)]),
        ];
        let spec = input(&data, ChartPresentation::Combo);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let plot = pad_d2d(bounds);
        let domains = combo_domains(&data);
        let x = chart::scale_x(domains.x, plot, 10.0) as f32;
        let y = chart::scale_y(domains.y, plot, 95.0) as f32;
        let hit = hit_test(&spec, bounds, x, y).expect("expected overlay hit");
        assert_eq!(hit.series_index, 1);
        assert_eq!(hit.sample.value, 95.0);
    }

    #[test]
    fn combo_geometry_uses_first_series_bars_and_shared_domain() {
        let data = [
            series(Provenance::Live, &[(0, 30.0), (10, 50.0)]),
            series(Provenance::Live, &[(0, 10.0), (10, 20.0)]),
        ];
        let spec = input(&data, ChartPresentation::Combo);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let geometry = combo_bar_geometry(&spec, bounds);
        assert_eq!(geometry.categories.len(), 2);
        assert!(!geometry.segments.is_empty());
        assert!(geometry.segments.iter().all(|segment| segment.series == 0));
        assert!(geometry.domain.contains(0.0));
        assert!(geometry.domain.max >= 50.0);
        let domains = combo_domains(&data);
        assert!(domains.x.min < 0.0 && domains.x.max > 10.0);
        assert!(domains.y.contains(0.0));
        let segment = geometry.segments[0];
        let center = segment.rect.center();
        let hit = hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("combo bar hit");
        assert_eq!(hit.series_index, 0);
        assert_eq!(hit.sample.value, 30.0);
        assert!(hit.value_text.ends_with('%'));
        let single = [series(Provenance::Live, &[(0, 2.0), (60, 4.0)])];
        let single_spec = input(&single, ChartPresentation::Combo);
        assert!(!combo_bar_geometry(&single_spec, bounds).segments.is_empty());
        let line_hit = hit_test(&single_spec, bounds, 120.0, 20.0);
        assert!(line_hit.is_some());
    }

    #[test]
    fn thick_bar_radius_and_dotted_points_stay_bounded() {
        let small = bar_corner_radius(20.0, 15.0, 80.0);
        let large = bar_corner_radius(60.0, 45.0, 80.0);
        assert!(large > small);
        assert!(small >= 0.0 && small <= 7.5);
        assert!(large <= 22.5);
        assert_eq!(bar_corner_radius(0.0, 10.0, 10.0), 0.0);
        assert_eq!(bar_corner_radius(20.0, f64::NAN, 10.0), 0.0);
        assert!(bar_corner_radius(60.0, 45.0, 4.0) <= 2.0);
        let line = [chart::Point::new(0.0, 0.0), chart::Point::new(20.0, 0.0)];
        let dots = dotted_points(&line, 5.0);
        assert_eq!(dots.first(), Some(&chart::Point::new(0.0, 0.0)));
        assert_eq!(dots.last(), Some(&chart::Point::new(20.0, 0.0)));
        assert!(dots.len() >= 5);
        for pair in dots.windows(2) {
            let gap = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
            assert!(gap <= 5.0 + 1e-6);
        }
        assert!(dotted_points(&[], 5.0).is_empty());
        assert!(dotted_points(&line, 0.0).is_empty());
        assert_eq!(dotted_points(&[chart::Point::new(3.0, 4.0)], 6.0).len(), 1);
    }

    #[test]
    fn petal_helpers_size_fill_keep_text_inside_and_avoid_overlap() {
        let inner = 24.0;
        let outer = 100.0;
        close(petal_fill_radius(inner, outer, 12.0, 12.0), outer);
        close(
            petal_fill_radius(inner, outer, 6.0, 12.0),
            inner + (outer - inner) * 0.5,
        );
        close(petal_fill_radius(inner, outer, f64::NAN, 12.0), inner);
        close(petal_fill_radius(inner, outer, 5.0, 0.0), inner);
        let center = chart::Point::new(100.0, 100.0);
        let tau = std::f64::consts::TAU;
        let polygon = petal_sector_polygon(
            center,
            inner,
            outer,
            chart::TOP_ANGLE,
            chart::TOP_ANGLE + tau / 8.0,
            0.05,
            24,
        );
        assert!(polygon.len() > 20);
        for point in &polygon {
            let distance = (point.x - center.x).hypot(point.y - center.y);
            assert!(distance.is_finite());
            assert!(distance <= outer + 1e-6);
            assert!(distance >= inner * 0.85);
        }
        assert!(petal_sector_polygon(center, inner, outer, 1.0, 1.0, 0.05, 12).is_empty());
        assert!(petal_sector_polygon(center, inner, outer, 1.0, 0.5, 0.05, 12).is_empty());
        let roomy = petal_text_fit("4", "Used", 0.7, inner, outer);
        assert!(roomy.show_value);
        assert!(roomy.show_label);
        let crowded = petal_text_fit(
            "123456789",
            "Very long crowded slice label",
            0.02,
            inner,
            26.0,
        );
        assert!(!crowded.show_value);
        assert!(!crowded.show_label);
        assert!(petal_chord_width(inner, outer, 0.7) > petal_chord_width(inner, outer, 0.1));
        let layout = donut_layout(rect(0.0, 0.0, 400.0, 220.0));
        assert!(layout.inner_radius < layout.outer_radius * 0.4);
    }

    fn labelled_input<'a>(
        series: &'a [Series],
        labels: &'a [&'a str],
        colors: &'a [SeriesColor],
        presentation: ChartPresentation,
    ) -> ChartInput<'a> {
        ChartInput {
            title: "Test",
            unit: MetricUnit::Percent,
            range: Range::Day,
            series,
            labels,
            colors,
            presentation,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: None,
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        }
    }

    #[test]
    fn multi_series_line_hover_lists_every_series_value() {
        let data = [
            series(
                Provenance::Live,
                &[(3600, 30.0), (7200, 40.0), (10800, 35.0)],
            ),
            series(
                Provenance::Live,
                &[(3600, 60.0), (7200, 55.0), (10800, 58.0)],
            ),
        ];
        let labels = ["Used", "Available"];
        let colors = [SeriesColor::Blue, SeriesColor::Mint];
        let spec = labelled_input(&data, &labels, &colors, ChartPresentation::Line);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let domains = line_domains(&data);
        let plot = pad_d2d(bounds);
        let shared_x = chart::scale_x(domains.x, plot, 7200.0);
        let y = chart::scale_y(domains.y, plot, 40.0) as f32;
        let hit = hit_test(&spec, bounds, shared_x as f32, y).expect("expected multi-series hit");
        assert_eq!(hit.series_index, 0);
        assert_eq!(hit.point_index, Some(1));
        assert_eq!(hit.at, 7200);
        assert_eq!(hit.time_text, "02:00");
        assert_eq!(hit.entries.len(), 2);
        assert_eq!(hit.entries[0].label, "Used");
        assert_eq!(hit.entries[0].value, Some(40.0));
        assert_eq!(hit.entries[0].value_text, "40%");
        assert_eq!(hit.entries[0].color, SeriesColor::Blue);
        assert!(!hit.entries[0].is_bar);
        assert!(!hit.entries[0].is_missing());
        assert_eq!(hit.entries[1].label, "Available");
        assert_eq!(hit.entries[1].value, Some(55.0));
        assert_eq!(hit.entries[1].value_text, "55%");
        assert_eq!(hit.entries[1].color, SeriesColor::Mint);
        assert_eq!(hit.primary_entry().map(|entry| entry.series_index), Some(0));
        assert_eq!(
            hit.entry(1).map(|entry| entry.label.as_str()),
            Some("Available")
        );
        assert!(hit.entry(9).is_none());
        for entry in &hit.entries {
            assert!(entry.pixel.is_finite());
            close(entry.pixel.x, shared_x);
        }
    }

    #[test]
    fn combo_hover_lists_bar_and_line_series_together() {
        let data = [
            series(Provenance::Live, &[(0, 30.0), (10, 50.0), (20, 40.0)]),
            series(Provenance::Live, &[(0, 10.0), (10, 95.0), (20, 20.0)]),
        ];
        let labels = ["Calls", "Latency"];
        let colors = [SeriesColor::Blue, SeriesColor::Teal];
        let spec = labelled_input(&data, &labels, &colors, ChartPresentation::Combo);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let plot = pad_d2d(bounds);
        let domains = combo_domains(&data);
        let shared_x = chart::scale_x(domains.x, plot, 10.0);
        let y = chart::scale_y(domains.y, plot, 95.0);
        let line_hit =
            hit_test(&spec, bounds, shared_x as f32, y as f32).expect("expected combo line hit");
        assert_eq!(line_hit.series_index, 1);
        assert_eq!(line_hit.at, 10);
        assert_eq!(line_hit.entries.len(), 2);
        assert!(line_hit.entries[0].is_bar);
        assert!(!line_hit.entries[1].is_bar);
        assert_eq!(line_hit.entries[0].value, Some(50.0));
        assert_eq!(line_hit.entries[1].value, Some(95.0));

        let geometry = combo_bar_geometry(&spec, bounds);
        let segment = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 1)
            .copied()
            .expect("expected category 1 bar");
        let center = segment.rect.center();
        let bar_hit =
            hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("expected bar hit");
        assert_eq!(bar_hit.series_index, 0);
        assert_eq!(bar_hit.at, 10);
        assert_eq!(bar_hit.entries.len(), 2);
        assert!(bar_hit.entries[0].is_bar);
        assert_eq!(bar_hit.entries[0].value, Some(50.0));
        assert_eq!(bar_hit.entries[1].value, Some(95.0));
        let slot = plot.width / geometry.categories.len() as f64;
        close(bar_hit.crosshair.x, plot.x + slot * 1.5);
        close(bar_hit.crosshair.y, chart::scale_y(domains.y, plot, 50.0));
    }

    #[test]
    fn missing_series_values_are_marked_not_fabricated() {
        let data = [
            series(Provenance::Live, &[(0, 10.0), (10, 20.0), (20, 30.0)]),
            series(Provenance::Live, &[(0, 5.0), (20, 15.0)]),
        ];
        let labels = ["Used", "Available"];
        let colors = [SeriesColor::Blue, SeriesColor::Mint];
        let spec = labelled_input(&data, &labels, &colors, ChartPresentation::Line);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let domains = line_domains(&data);
        let plot = pad_d2d(bounds);
        let shared_x = chart::scale_x(domains.x, plot, 10.0);
        let y = chart::scale_y(domains.y, plot, 20.0);
        let hit = hit_test(&spec, bounds, shared_x as f32, y as f32).expect("expected hit");
        assert_eq!(hit.at, 10);
        assert_eq!(hit.entries.len(), 2);
        assert_eq!(hit.entries[0].value, Some(20.0));
        assert_eq!(hit.entries[1].value, None);
        assert!(hit.entries[1].is_missing());
        assert_eq!(hit.entries[1].value_text, UNAVAILABLE_TEXT);
        assert!(!hit.entries[1].pixel.is_finite());
        close(hit.entries[1].pixel.x, shared_x);
    }

    #[test]
    fn multi_tooltip_sizes_and_stays_inside_chart_bounds() {
        let data = [
            series(Provenance::Live, &[(0, 10.0), (10, 20.0)]),
            series(Provenance::Live, &[(0, 30.0), (10, 40.0)]),
            series(Provenance::Live, &[(0, 50.0), (10, 60.0)]),
        ];
        let labels = ["Total", "Kernel", "User"];
        let colors = [SeriesColor::Blue, SeriesColor::Teal, SeriesColor::Mauve];
        let spec = labelled_input(&data, &labels, &colors, ChartPresentation::Line);
        let bounds = rect(0.0, 0.0, 260.0, 180.0);
        let domains = line_domains(&data);
        let plot = pad_d2d(bounds);
        let x = chart::scale_x(domains.x, plot, 10.0) as f32;
        let y = chart::scale_y(domains.y, plot, 20.0) as f32;
        let hit = hit_test(&spec, bounds, x, y).expect("expected hit");
        let size = hit_tooltip_size(&hit, bounds);
        assert!(size.0 >= TOOLTIP_MIN_WIDTH && size.0 <= TOOLTIP_MAX_WIDTH);
        assert!(size.1 > TOOLTIP_HEADER_HEIGHT + 2.0 * TOOLTIP_ROW_HEIGHT);
        for anchor in [
            chart::Point::new(5.0, 5.0),
            chart::Point::new(255.0, 175.0),
            chart::Point::new(130.0, 90.0),
        ] {
            let placed = place_tooltip(bounds, anchor, size);
            assert!(placed.left >= bounds.left - 0.01 && placed.right <= bounds.right + 0.01);
            assert!(placed.top >= bounds.top - 0.01 && placed.bottom <= bounds.bottom + 0.01);
            assert!(width(placed) <= width(bounds) && height(placed) <= height(bounds));
        }
        assert_eq!(
            tooltip_row_plan(hit.entries.len(), size.1 - SPACE_2 * 2.0),
            (3, 0)
        );
        let cramped = tooltip_row_plan(
            8,
            TOOLTIP_HEADER_HEIGHT + SPACE_1 + 2.0 * TOOLTIP_ROW_HEIGHT,
        );
        assert_eq!(cramped, (1, 7));
        let narrow = rect(0.0, 0.0, 150.0, 120.0);
        let narrow_size = hit_tooltip_size(&hit, narrow);
        assert!(narrow_size.0 <= width(narrow));
        assert!(narrow_size.1 <= height(narrow));
        let tiny = rect(0.0, 0.0, 90.0, 20.0);
        let tiny_size = hit_tooltip_size(&hit, tiny);
        assert!(tiny_size.0 <= width(tiny));
        assert!(tiny_size.1 <= height(tiny));
        let empty_bounds = hit_tooltip_size(&hit, rect(0.0, 0.0, 0.0, 0.0));
        assert!(empty_bounds.0 >= TOOLTIP_MIN_WIDTH);
        assert_eq!(tooltip_row_plan(0, 100.0), (0, 0));
    }

    #[test]
    fn grouped_bar_hover_lists_all_series_for_the_category() {
        let data = [
            series(Provenance::History, &[(0, 2.0), (60, 4.0)]),
            series(Provenance::History, &[(0, 3.0), (60, 6.0)]),
        ];
        let labels = ["Read", "Write"];
        let colors = [SeriesColor::Blue, SeriesColor::Amber];
        let spec = labelled_input(&data, &labels, &colors, ChartPresentation::GroupedBars);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let geometry = bar_geometry(&spec, bounds);
        let segment = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 1 && segment.series == 0)
            .copied()
            .expect("expected category 1 series 0 bar");
        let center = segment.rect.center();
        let hit = hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("expected hit");
        assert_eq!(hit.series_index, 0);
        assert_eq!(hit.entries.len(), 2);
        assert_eq!(hit.entries[0].value, Some(4.0));
        assert_eq!(hit.entries[1].value, Some(6.0));
        assert!(hit.entries.iter().all(|entry| entry.is_bar));
        assert_eq!(hit.time_text, "00:01");
        let plot = pad_d2d(bounds);
        let slot = plot.width / geometry.categories.len() as f64;
        close(hit.crosshair.x, plot.x + slot * 1.5);
    }

    #[test]
    fn single_series_hit_keeps_primary_fields_and_one_entry() {
        let data = [series(Provenance::Live, &[(3600, 10.0), (7200, 20.0)])];
        let spec = input(&data, ChartPresentation::Area);
        let bounds = rect(0.0, 0.0, 200.0, 120.0);
        let domains = line_domains(&data);
        let plot = pad_d2d(bounds);
        let x = chart::scale_x(domains.x, plot, 7200.0) as f32;
        let y = chart::scale_y(domains.y, plot, 20.0) as f32;
        let hit = hit_test(&spec, bounds, x, y).expect("expected hit");
        assert_eq!(hit.entries.len(), 1);
        assert_eq!(hit.primary_entry().map(|entry| entry.series_index), Some(0));
        assert_eq!(hit.entries[0].value_text, hit.value_text);
        assert_eq!(hit.entries[0].label, hit.series_label);
        assert_eq!(hit.at, 7200);
        close(hit.crosshair.x, hit.pixel.x);
        close(hit.crosshair.y, hit.pixel.y);
        assert_eq!(
            tooltip_lines(&hit),
            ("test.metric  20%".to_string(), "02:00".to_string())
        );
    }

    fn tooltip_entry(label: &str, value_text: &str, value: Option<f64>) -> ChartHitEntry {
        ChartHitEntry {
            series_index: 0,
            label: label.to_string(),
            value_text: value_text.to_string(),
            value,
            color: SeriesColor::Blue,
            pixel: chart::Point::new(100.0, 50.0),
            is_bar: false,
            bucket: None,
            detail_text: String::new(),
            style_text: None,
        }
    }

    fn tooltip_hit(entries: Vec<ChartHitEntry>, time: &str) -> ChartHit {
        let first = entries.first();
        ChartHit {
            series_index: 0,
            point_index: Some(0),
            sample: SeriesPoint {
                at: 0,
                value: first.and_then(|entry| entry.value).unwrap_or(0.0),
            },
            pixel: chart::Point::new(100.0, 50.0),
            series_label: first.map(|entry| entry.label.clone()).unwrap_or_default(),
            value_text: first
                .map(|entry| entry.value_text.clone())
                .unwrap_or_default(),
            time_text: time.to_string(),
            at: 0,
            crosshair: chart::Point::new(100.0, 50.0),
            entries,
            bucket: None,
        }
    }

    #[test]
    fn multi_tooltip_values_never_wrap_or_truncate_and_fit_chart_bounds() {
        let entries = vec![
            tooltip_entry("Total", "5.2%", Some(5.2)),
            tooltip_entry("Committed", "407.3 MB", Some(407.3)),
            tooltip_entry("Cached", "1.8 GB", Some(1.8)),
            tooltip_entry(
                "Very long series label that needs space",
                "12.4%",
                Some(12.4),
            ),
            tooltip_entry("Unavailable series", UNAVAILABLE_TEXT, None),
        ];
        let hit = tooltip_hit(entries, "18:41:41");
        let bounds = rect(0.0, 0.0, 520.0, 260.0);
        let size = hit_tooltip_size(&hit, bounds);
        assert!(size.0 >= TOOLTIP_MIN_WIDTH && size.0 <= TOOLTIP_MAX_WIDTH);
        assert!(size.0 >= 300.0, "wide tooltip grew only to {}", size.0);
        let placed = place_tooltip(bounds, hit.pixel, size);
        assert!(placed.left >= bounds.left - 0.01 && placed.right <= bounds.right + 0.01);
        assert!(placed.top >= bounds.top - 0.01 && placed.bottom <= bounds.bottom + 0.01);
        let inner = inset(placed, SPACE_3, SPACE_2);
        let (shown, hidden) = tooltip_row_plan(hit.entries.len(), height(inner));
        assert_eq!((shown, hidden), (hit.entries.len(), 0));
        for entry in &hit.entries {
            let (_label_bounds, value_bounds) =
                tooltip_row_columns(inner, 0.0, TOOLTIP_ROW_HEIGHT, entry);
            let needed = tooltip_text_width(&entry.value_text, TYPE_CAPTION);
            assert!(
                width(value_bounds) + 1e-4 >= needed,
                "value column {} narrower than needed {} for {}",
                width(value_bounds),
                needed,
                entry.value_text
            );
            assert_eq!(
                fit_text(&entry.value_text, width(value_bounds), TYPE_CAPTION),
                entry.value_text,
                "value {} must not be fit_text-truncated",
                entry.value_text
            );
            assert!(!entry.value_text.contains('\n'));
        }
        assert!(!fit_text(&UNAVAILABLE_TEXT, 30.0, TYPE_CAPTION).is_empty());

        // Even a narrow chart keeps the value column full and truncates only
        // the label; the placed tooltip stays inside its bounds.
        for bounds_width in [170.0_f32, 120.0] {
            let narrow = rect(0.0, 0.0, bounds_width, 260.0);
            let narrow_size = hit_tooltip_size(&hit, narrow);
            assert!(narrow_size.0 <= width(narrow));
            let narrow_placed = place_tooltip(narrow, hit.pixel, narrow_size);
            assert!(narrow_placed.left >= narrow.left - 0.01);
            assert!(narrow_placed.right <= narrow.right + 0.01);
            let narrow_inner = inset(narrow_placed, SPACE_3, SPACE_2);
            for entry in &hit.entries {
                let (label_bounds, value_bounds) =
                    tooltip_row_columns(narrow_inner, 0.0, TOOLTIP_ROW_HEIGHT, entry);
                assert!(width(label_bounds) >= 0.0);
                assert_eq!(
                    fit_text(&entry.value_text, width(value_bounds), TYPE_CAPTION),
                    entry.value_text,
                    "value {} truncated at width {}",
                    entry.value_text,
                    bounds_width
                );
            }
        }
    }

    #[test]
    fn chart_window_zoom_pan_clamps_and_limits_span() {
        let full = ChartWindow::FULL;
        assert!(full.is_full());
        assert_eq!(full.zoom_step(0.5, false), full);

        let zoomed = full.zoom_step(0.25, true);
        close(zoomed.start, 0.05);
        close(zoomed.end, 0.85);
        let right = full.zoom_at(1.0, 0.5);
        close(right.start, 0.5);
        close(right.end, 1.0);
        let left = full.zoom_at(0.0, 0.5);
        close(left.start, 0.0);
        close(left.end, 0.5);
        let inner_left = right.zoom_at(0.0, 0.5);
        close(inner_left.start, 0.5);
        close(inner_left.end, 0.75);

        let mut deep = full;
        for _ in 0..100 {
            deep = deep.zoom_step(0.5, true);
        }
        close(deep.end - deep.start, ChartWindow::MIN_SPAN);
        assert!(deep.zoom_at(0.5, 1e9).is_full());
        let wider = deep.zoom_step(0.5, false);
        assert!(wider.end - wider.start > deep.end - deep.start);

        let mid = full.zoom_at(0.5, 0.5);
        let span = mid.end - mid.start;
        let panned_right = mid.pan(10.0);
        close(panned_right.end, 1.0);
        close(panned_right.end - panned_right.start, span);
        let panned_left = mid.pan(-10.0);
        close(panned_left.start, 0.0);
        close(panned_left.end - panned_left.start, span);
        assert_eq!(ChartWindow::FULL.pan(5.0), ChartWindow::FULL);
        assert!(!mid.pan_notches(0.0).is_full());
        assert!(mid.pan_notches(1000.0).end <= 1.0);

        assert_eq!(
            ChartWindow {
                start: f64::NAN,
                end: 0.5
            }
            .normalized(),
            ChartWindow::FULL
        );
        assert_eq!(
            ChartWindow {
                start: 0.8,
                end: 0.2
            }
            .normalized(),
            ChartWindow::FULL
        );
        assert_eq!(
            ChartWindow {
                start: -1.0,
                end: 2.0
            }
            .normalized(),
            ChartWindow::FULL
        );
        close(
            ChartWindow::pointer_fraction(chart::Rect::new(10.0, 0.0, 100.0, 20.0), 35.0),
            0.25,
        );
    }

    #[test]
    fn zoomed_domains_filter_series_and_bars_and_scale_visible_range() {
        let data = [series(
            Provenance::History,
            &[(0, 10.0), (10, 20.0), (20, 30.0), (30, 40.0), (40, 50.0)],
        )];
        let window = ChartWindow {
            start: 0.25,
            end: 0.75,
        };
        let domains = line_domains_windowed(&data, window);
        close(domains.x.min, 10.0);
        close(domains.x.max, 30.0);
        assert!(domains.y.min <= 20.0 && domains.y.max >= 30.0);
        assert!(domains.y.max <= 50.0);
        let visible = points_in_domain(&data[0].points, domains.x);
        assert_eq!(visible.len(), 3);
        let plot = chart::Rect::new(0.0, 0.0, 100.0, 50.0);
        let scaled = scaled_points(&visible, domains.x, domains.y, plot);
        assert_eq!(scaled.len(), 3);
        for point in &scaled {
            assert!(point.x >= -1e-9 && point.x <= 100.0 + 1e-9);
            assert!(point.y >= -1e-9 && point.y <= 50.0 + 1e-9);
        }

        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let line_spec = input(&data, ChartPresentation::Line);
        let hit_plot = pad_d2d(bounds);
        let x = chart::scale_x(domains.x, hit_plot, 20.0) as f32;
        let y = chart::scale_y(domains.y, hit_plot, 30.0) as f32;
        let hit = hit_test_windowed(&line_spec, bounds, x, y, window).expect("zoomed line hit");
        assert_eq!(hit.at, 20);
        assert_eq!(hit.series_index, 0);

        let bars = [series(
            Provenance::History,
            &[(0, 1.0), (10, 2.0), (20, 3.0), (30, 4.0), (40, 5.0)],
        )];
        let bar_spec = input(&bars, ChartPresentation::Bars);
        let full_geometry = bar_geometry(&bar_spec, bounds);
        assert_eq!(full_geometry.categories.len(), 5);
        let zoomed_geometry = bar_geometry_windowed(&bar_spec, bounds, window);
        assert_eq!(
            zoomed_geometry
                .categories
                .iter()
                .map(|category| category.at)
                .collect::<Vec<_>>(),
            vec![10, 20, 30]
        );
        assert!(zoomed_geometry
            .segments
            .iter()
            .all(|segment| segment.category < 3));
        assert!(zoomed_geometry.domain.max <= 4.0);
        assert_eq!(
            bar_geometry_windowed(&bar_spec, bounds, ChartWindow::FULL)
                .categories
                .len(),
            5
        );
        let full_domains = line_domains_windowed(&data, ChartWindow::FULL);
        assert_eq!(full_domains, line_domains(&data));

        let combo_spec = input(&data, ChartPresentation::Combo);
        let full_combo = combo_domains(&data);
        let zoom_combo = combo_domains_windowed(&data, window);
        assert!(zoom_combo.x.min > full_combo.x.min && zoom_combo.x.max < full_combo.x.max);
        assert!(
            combo_bar_geometry_windowed(&combo_spec, bounds, window)
                .categories
                .len()
                < bar_categories(&data).len()
        );
    }

    #[test]
    fn app_text_scale_helpers_fit_and_measure_at_range_ends() {
        let label = "Memory  75.97%";
        let at_small = fit_text_at_scale(label, 80.0, TYPE_SMALL, 0.8);
        let at_default = fit_text_at_scale(label, 80.0, TYPE_SMALL, 1.0);
        let at_large = fit_text_at_scale(label, 80.0, TYPE_SMALL, 1.25);
        assert!(at_small.chars().count() >= at_default.chars().count());
        assert!(at_default.chars().count() >= at_large.chars().count());
        assert_eq!(fit_text_at_scale(label, 1000.0, TYPE_SMALL, 1.25), label);
        assert_eq!(
            fit_text_at_scale(label, 80.0, TYPE_SMALL, f32::NAN),
            at_default
        );
        assert!(
            fit_text_at_scale("abcdefgh", 30.0, TYPE_SMALL, 1.0)
                .chars()
                .count()
                > fit_text_at_scale("abcdefgh", 30.0, TYPE_SMALL, 1.25)
                    .chars()
                    .count()
        );

        assert!(
            (badge_width_at_scale("Live", 1.25) - badge_width_at_scale("Live", 1.0) * 1.25).abs()
                < 1e-4
        );
        assert_eq!(chars_for_width_at_scale(100.0, 10.0, 1.0), 10);
        assert_eq!(chars_for_width_at_scale(100.0, 10.0, 1.25), 8);
        assert_eq!(chars_for_width_at_scale(100.0, 10.0, 0.8), 12);
        assert_eq!(chars_for_width_at_scale(0.0, 10.0, 1.0), 0);
        assert_eq!(chars_for_width_at_scale(100.0, 0.0, 1.0), 0);
        assert_eq!(chars_for_width_at_scale(100.0, 10.0, f32::NAN), 10);
    }

    #[test]
    fn tooltip_and_petal_measurements_follow_text_scale() {
        let detail = "Ask Windows to drop the cached pages it would give up first. Cost: Files that were just read may need to be read again.";
        let small = tooltip_size_at_scale("Standby list", detail, 0.8);
        let normal = tooltip_size_at_scale("Standby list", detail, 1.0);
        let large = tooltip_size_at_scale("Standby list", detail, 1.25);
        assert!(small.1 <= normal.1);
        assert!(large.1 > normal.1);
        let (normal_lines, _) = tooltip_wrapped_at_scale("Standby list", detail, normal.0, 1.0);
        let (large_lines, _) = tooltip_wrapped_at_scale("Standby list", detail, normal.0, 1.25);
        assert!(large_lines.len() >= normal_lines.len());

        let entries = vec![
            tooltip_entry("Total", "5.2%", Some(5.2)),
            tooltip_entry("Committed", "407.3 MB", Some(407.3)),
            tooltip_entry(
                "Very long series label that needs space",
                "12.4%",
                Some(12.4),
            ),
        ];
        let hit = tooltip_hit(entries, "18:41:41");
        let bounds = rect(0.0, 0.0, 520.0, 260.0);
        let normal_size = hit_tooltip_size_at_scale(&hit, bounds, 1.0);
        let large_size = hit_tooltip_size_at_scale(&hit, bounds, 1.25);
        assert!(large_size.0 > normal_size.0);
        assert!(large_size.1 > normal_size.1);
        let inner = inset(
            rect(0.0, 0.0, normal_size.0, normal_size.1),
            SPACE_3,
            SPACE_2,
        );
        let normal_rows = tooltip_row_plan_at_scale(hit.entries.len(), height(inner), 1.0);
        let large_rows = tooltip_row_plan_at_scale(hit.entries.len(), height(inner), 1.25);
        assert!(large_rows.0 <= normal_rows.0);
        for entry in &hit.entries {
            let (_label_bounds, value_bounds) =
                tooltip_row_columns_at_scale(inner, 0.0, TOOLTIP_ROW_HEIGHT * 1.25, entry, 1.25);
            let needed = tooltip_text_width_at_scale(&entry.value_text, TYPE_CAPTION, 1.25);
            assert!(width(value_bounds) + 1e-4 >= needed);
            assert_eq!(
                fit_text_at_scale(&entry.value_text, width(value_bounds), TYPE_CAPTION, 1.25),
                entry.value_text
            );
        }

        for span in [0.05, 0.1, 0.2, 0.4, 0.7] {
            let smaller = petal_text_fit_at_scale("4", "Used", span, 24.0, 100.0, 0.8);
            let normal = petal_text_fit_at_scale("4", "Used", span, 24.0, 100.0, 1.0);
            let larger = petal_text_fit_at_scale("4", "Used", span, 24.0, 100.0, 1.25);
            if larger.show_value {
                assert!(normal.show_value);
            }
            if larger.show_label {
                assert!(normal.show_label);
            }
            if normal.show_value {
                assert!(smaller.show_value);
            }
            if normal.show_label {
                assert!(smaller.show_label);
            }
        }
    }

    #[test]
    fn duration_time_labels_follow_visible_window_not_range_name() {
        assert_eq!(format_time_label_for_duration(0, 300), "00:00:00");
        assert_eq!(format_time_label_for_duration(3_661, 300), "01:01:01");
        assert_eq!(format_time_label_for_duration(3_661, 2 * 3_600), "01:01:01");
        assert_eq!(format_time_label_for_duration(7_200, 24 * 3_600), "02:00");
        assert_eq!(format_time_label_for_duration(86_400, 7 * 86_400), "01-02");
        assert_eq!(
            format_time_label_for_duration(31_536_000, 365 * 86_400),
            "1971-01"
        );
        assert_eq!(
            format_time_label_for_duration(31_536_000, 2 * 86_400),
            "00:00"
        );
        let window = HistoryWindow::new(86_400, 86_700);
        let spec = ChartInput {
            title: "Test",
            unit: MetricUnit::Percent,
            range: Range::Lifetime,
            series: &[],
            labels: &[],
            colors: &[],
            presentation: ChartPresentation::Line,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: Some(window),
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        };
        assert_eq!(input_time_label(&spec, 86_400), "00:00:00");
        assert_eq!(input_time_duration(&spec), Some(300));
    }

    #[test]
    fn time_window_domain_and_gap_markers_keep_positions_without_stretching() {
        let points = vec![
            SeriesPoint {
                at: 100,
                value: 10.0,
            },
            SeriesPoint {
                at: 200,
                value: f64::NAN,
            },
            SeriesPoint {
                at: 300,
                value: 30.0,
            },
        ];
        let gapped = Series {
            metric: MetricId("test.metric"),
            unit: MetricUnit::Percent,
            provenance: Provenance::History,
            points,
        };
        let window = Some(HistoryWindow::new(0, 600));
        let domains = line_domains_with_time(std::slice::from_ref(&gapped), window);
        close(domains.x.min, 0.0);
        close(domains.x.max, 600.0);
        assert!(domains.y.min <= 10.0 && domains.y.max >= 30.0);
        let runs = finite_point_runs(&gapped.points);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].len(), 1);
        assert_eq!(runs[1].len(), 1);
        let categories = bar_categories(&[gapped.clone()]);
        assert_eq!(categories.len(), 3);
        assert_eq!(categories[1].at, 200);
        assert!(categories[1].values[0].is_none());
        let combo_domains = combo_domains_with_time(std::slice::from_ref(&gapped), window);
        close(combo_domains.x.min, 0.0);
        close(combo_domains.x.max, 600.0);
        assert!(combo_domains.y.contains(0.0));
        let input = ChartInput {
            title: "Test",
            unit: MetricUnit::Percent,
            range: Range::Lifetime,
            series: std::slice::from_ref(&gapped),
            labels: &[],
            colors: &[],
            presentation: ChartPresentation::Line,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: window,
            combo_styles: &[],
            buckets: &[],
            inspecting: false,
            recorded_span: None,
        };
        assert_eq!(chart_state(&input), chart::ChartState::Ready);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let plot = pad_d2d(bounds);
        let x = chart::scale_x(domains.x, plot, 100.0) as f32;
        let y = chart::scale_y(domains.y, plot, 10.0) as f32;
        let hit = hit_test(&input, bounds, x, y).expect("gap chart hit");
        assert_eq!(hit.at, 100);
        assert_eq!(hit.entries[0].value, Some(10.0));
        assert_eq!(hit.time_text, "00:01:40");
    }

    #[test]
    fn combo_default_styles_cover_one_two_three_and_six_series() {
        assert_eq!(
            ComboSeriesStyle::default_for(0, 1),
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: Some(ComboLayerStyle::Line),
            }
        );
        assert_eq!(
            (0..2)
                .map(|index| ComboSeriesStyle::default_for(index, 2).style)
                .collect::<Vec<_>>(),
            vec![ComboLayerStyle::Bars, ComboLayerStyle::Area]
        );
        assert_eq!(
            (0..3)
                .map(|index| ComboSeriesStyle::default_for(index, 3).style)
                .collect::<Vec<_>>(),
            vec![
                ComboLayerStyle::Bars,
                ComboLayerStyle::Area,
                ComboLayerStyle::Dotted
            ]
        );
        assert_eq!(
            (0..6)
                .map(|index| ComboSeriesStyle::default_for(index, 6).style)
                .collect::<Vec<_>>(),
            vec![
                ComboLayerStyle::Bars,
                ComboLayerStyle::Area,
                ComboLayerStyle::Dotted,
                ComboLayerStyle::Line,
                ComboLayerStyle::Dotted,
                ComboLayerStyle::Line
            ]
        );
    }

    #[test]
    fn combo_style_geometry_groups_every_bar_layer_and_honors_gaps() {
        let data = [
            series(Provenance::Live, &[(0, 30.0), (10, 50.0), (20, 20.0)]),
            series(Provenance::Live, &[(0, 10.0), (10, 15.0), (20, 5.0)]),
            series(Provenance::Live, &[(0, 5.0), (10, 8.0), (20, 2.0)]),
        ];
        let styles = [
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Line,
                overlay: None,
            },
        ];
        let mut spec = input(&data, ChartPresentation::Combo);
        spec.combo_styles = &styles;
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let geometry = combo_bar_geometry(&spec, bounds);
        assert_eq!(geometry.categories.len(), 3);
        assert_eq!(geometry.segments.len(), 6);
        assert!(geometry.segments.iter().any(|segment| segment.series == 0));
        assert!(geometry.segments.iter().any(|segment| segment.series == 1));
        assert!(geometry.segments.iter().all(|segment| segment.series != 2));
        let first: Vec<_> = geometry
            .segments
            .iter()
            .filter(|segment| segment.category == 1)
            .map(|segment| segment.rect.x)
            .collect();
        assert_eq!(first.len(), 2);
        assert!((first[0] - first[1]).abs() > 0.5);
        assert!(geometry.domain.contains(0.0));
        assert!(geometry.domain.max >= 50.0);
        let slot = pad_d2d(bounds).width / geometry.categories.len() as f64;
        let center = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 1 && segment.series == 1)
            .expect("second bar")
            .rect
            .center();
        let hit =
            hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("grouped bar hit");
        assert_eq!(hit.series_index, 1);
        let entries = hit.entries;
        assert!(entries[0].is_bar);
        assert!(entries[1].is_bar);
        assert!(!entries[2].is_bar);
        assert!(center.x >= pad_d2d(bounds).x + slot);

        let at = |value: f64| SeriesPoint { at: 10, value };
        let gapped = [
            Series {
                metric: MetricId("test.a"),
                unit: MetricUnit::Percent,
                provenance: Provenance::History,
                points: vec![
                    SeriesPoint { at: 0, value: 60.0 },
                    at(70.0),
                    SeriesPoint {
                        at: 20,
                        value: f64::NAN,
                    },
                    SeriesPoint {
                        at: 30,
                        value: 80.0,
                    },
                ],
            },
            Series {
                metric: MetricId("test.b"),
                unit: MetricUnit::Percent,
                provenance: Provenance::History,
                points: vec![
                    SeriesPoint { at: 0, value: 62.0 },
                    at(74.0),
                    SeriesPoint {
                        at: 20,
                        value: f64::NAN,
                    },
                    SeriesPoint {
                        at: 30,
                        value: 76.0,
                    },
                ],
            },
        ];
        let line_styles = [
            ComboSeriesStyle {
                style: ComboLayerStyle::Line,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Dots,
                overlay: None,
            },
        ];
        let mut line_spec = input(&gapped, ChartPresentation::Combo);
        line_spec.combo_styles = &line_styles;
        let window = Some(HistoryWindow::new(0, 40));
        line_spec.time_window = window;
        let domains = input_combo_domains(&line_spec, ChartWindow::FULL);
        assert!(!domains.y.contains(0.0));
        assert_eq!(domains.x, chart::Domain::new(0.0, 40.0));
        let layers = combo_layers(&line_spec);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[1].style, ComboLayerStyle::Dots);
        let runs = combo_render_runs(&gapped[0], domains, 64);
        assert_eq!(runs.len(), 2, "gap splits the line into two runs");

        let bar_styles = [
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Area,
                overlay: None,
            },
        ];
        let mut bar_spec = input(&gapped, ChartPresentation::Combo);
        bar_spec.combo_styles = &bar_styles;
        bar_spec.time_window = window;
        let bar_domains = input_combo_domains(&bar_spec, ChartWindow::FULL);
        assert!(bar_domains.y.contains(0.0));
        let geometry = combo_bar_geometry(&bar_spec, bounds);
        assert_eq!(geometry.categories.len(), 4);
        assert!(!geometry.segments.is_empty());
        assert!(geometry
            .segments
            .iter()
            .all(|segment| segment.category != 2 || segment.value.is_finite()));

        let six: Vec<Series> = (0..6)
            .map(|index| {
                series(
                    Provenance::Live,
                    &[
                        (0, 10.0 + index as f64),
                        (10, 20.0 + index as f64),
                        (20, 5.0),
                    ],
                )
            })
            .collect();
        let six_styles: Vec<ComboSeriesStyle> = (0..6)
            .map(|index| ComboSeriesStyle {
                style: if index % 2 == 0 {
                    ComboLayerStyle::Bars
                } else {
                    ComboLayerStyle::Dotted
                },
                overlay: None,
            })
            .collect();
        let mut six_spec = input(&six, ChartPresentation::Combo);
        six_spec.combo_styles = &six_styles;
        assert_eq!(combo_layers(&six_spec).len(), 6);
        let six_geometry = combo_bar_geometry(&six_spec, bounds);
        assert_eq!(six_geometry.categories.len(), 3);
        assert_eq!(
            six_geometry
                .segments
                .iter()
                .filter(|segment| segment.category == 0)
                .count(),
            3
        );
    }

    #[test]
    fn single_series_combo_overlay_keeps_one_series_and_one_tooltip_row() {
        let data = [series(Provenance::Live, &[(0, 2.0), (60, 4.0), (120, 3.0)])];
        let styles = [ComboSeriesStyle {
            style: ComboLayerStyle::Bars,
            overlay: Some(ComboLayerStyle::Line),
        }];
        let mut spec = input(&data, ChartPresentation::Combo);
        spec.combo_styles = &styles;
        let layers = combo_layers(&spec);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].style, ComboLayerStyle::Bars);
        assert_eq!(layers[1].style, ComboLayerStyle::Line);
        assert_eq!(layers[0].series, 0);
        assert_eq!(layers[1].series, 0);
        let bounds = rect(0.0, 0.0, 240.0, 140.0);
        let geometry = combo_bar_geometry(&spec, bounds);
        assert!(!geometry.segments.is_empty());
        assert!(geometry.segments.iter().all(|segment| segment.series == 0));
        let domains = input_combo_domains(&spec, ChartWindow::FULL);
        let center = geometry.segments[0].rect.center();
        let hit =
            hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("single combo hit");
        assert_eq!(hit.entries.len(), 1);
        assert_eq!(hit.entries[0].label, "test.metric");
        assert!(domains.y.contains(0.0));
        let custom = [ComboSeriesStyle {
            style: ComboLayerStyle::Line,
            overlay: Some(ComboLayerStyle::Area),
        }];
        let mut custom_spec = input(&data, ChartPresentation::Combo);
        custom_spec.combo_styles = &custom;
        let domains = input_combo_domains(&custom_spec, ChartWindow::FULL);
        assert!(domains.y.contains(0.0));
        assert_eq!(combo_layers(&custom_spec).len(), 2);
    }

    fn bucket_meta(start: i64, end: i64, value: Option<f64>, observations: u64) -> ChartBucketMeta {
        ChartBucketMeta {
            start,
            end,
            average: value,
            min: value,
            max: value,
            observations,
            resolution: HistoryResolution::Minute,
            partial: false,
            current: false,
        }
    }

    fn bucket_series(points: &[(i64, f64)]) -> Series {
        Series {
            metric: MetricId("test.metric"),
            unit: MetricUnit::Percent,
            provenance: Provenance::History,
            points: points
                .iter()
                .map(|&(at, value)| SeriesPoint { at, value })
                .collect(),
        }
    }

    #[test]
    fn bar_bucket_hits_map_first_middle_last_and_short_final_intervals() {
        let data = bucket_series(&[(30, 10.0), (90, 20.0), (150, 30.0), (190, 40.0)]);
        let metas = vec![
            bucket_meta(0, 60, Some(10.0), 4),
            bucket_meta(60, 120, Some(20.0), 5),
            bucket_meta(120, 180, Some(30.0), 6),
            ChartBucketMeta {
                partial: true,
                ..bucket_meta(180, 200, Some(40.0), 1)
            },
        ];
        let rows = vec![metas];
        let mut spec = input(std::slice::from_ref(&data), ChartPresentation::Bars);
        spec.buckets = &rows;
        spec.time_window = Some(HistoryWindow::new(0, 200));
        let bounds = rect(0.0, 0.0, 360.0, 180.0);
        let geometry = bar_geometry(&spec, bounds);
        assert_eq!(geometry.categories.len(), 4);
        let expected = [(0, 60), (60, 120), (120, 180), (180, 200)];
        for (category, (start, end)) in expected.into_iter().enumerate() {
            let segment = geometry
                .segments
                .iter()
                .find(|segment| segment.category == category)
                .copied()
                .expect("painted bar");
            let center = segment.rect.center();
            let meta = bar_bucket_at(&spec, bounds, center.x as f32, center.y as f32)
                .expect("bar bucket hit");
            assert_eq!(meta.start, start);
            assert_eq!(meta.end, end);
        }
        let last = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 3)
            .expect("short final bar");
        let center = last.rect.center();
        let hit =
            hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("short final hit");
        let span = hit.bucket.expect("bucket span");
        assert_eq!((span.start, span.end), (180, 200));
        assert!(span.partial);
        assert!(hit.time_text.contains("00:03:00–00:03:20"));
        assert!(hit.time_text.contains("partial"));
    }

    #[test]
    fn grouped_and_combo_bar_layers_select_the_same_bucket() {
        let first = bucket_series(&[(30, 10.0), (90, 20.0), (150, 30.0)]);
        let second = bucket_series(&[(30, 4.0), (90, 8.0), (150, 12.0)]);
        let rows = vec![
            vec![
                bucket_meta(0, 60, Some(10.0), 3),
                bucket_meta(60, 120, Some(20.0), 3),
                bucket_meta(120, 180, Some(30.0), 3),
            ],
            vec![
                bucket_meta(0, 60, Some(4.0), 3),
                bucket_meta(60, 120, Some(8.0), 3),
                bucket_meta(120, 180, Some(12.0), 3),
            ],
        ];
        let data = [first, second];
        let labels = ["First", "Second"];
        let bounds = rect(0.0, 0.0, 360.0, 180.0);
        let mut grouped = input(&data, ChartPresentation::GroupedBars);
        grouped.buckets = &rows;
        grouped.labels = &labels;
        let geometry = bar_geometry(&grouped, bounds);
        let bucket_one: Vec<_> = geometry
            .segments
            .iter()
            .filter(|segment| segment.category == 1)
            .collect();
        assert_eq!(bucket_one.len(), 2);
        for segment in bucket_one {
            let center = segment.rect.center();
            let meta = bar_bucket_at(&grouped, bounds, center.x as f32, center.y as f32)
                .expect("grouped bar hit");
            assert_eq!((meta.start, meta.end), (60, 120));
        }
        let combo_styles = [
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
        ];
        let mut combo = input(&data, ChartPresentation::Combo);
        combo.buckets = &rows;
        combo.labels = &labels;
        combo.combo_styles = &combo_styles;
        let combo_geometry = combo_bar_geometry(&combo, bounds);
        for segment in combo_geometry
            .segments
            .iter()
            .filter(|segment| segment.category == 1)
        {
            let center = segment.rect.center();
            let meta = bar_bucket_at(&combo, bounds, center.x as f32, center.y as f32)
                .expect("combo bar hit");
            assert_eq!((meta.start, meta.end), (60, 120));
            let hit = hit_test(&combo, bounds, center.x as f32, center.y as f32)
                .expect("combo bar hover");
            assert_eq!(
                hit.bucket.map(|span| (span.start, span.end)),
                Some((60, 120))
            );
            assert_eq!(hit.entries[0].bucket.map(|meta| meta.observations), Some(3));
            assert_eq!(hit.entries[0].style_text.as_deref(), Some("Bars"));
            assert!(hit.entries[0].detail_text.contains("min"));
            assert!(hit.entries[0].detail_text.contains("max"));
            assert!(hit.entries[0].detail_text.contains("readings"));
        }
        let line_styles = [
            ComboSeriesStyle {
                style: ComboLayerStyle::Line,
                overlay: None,
            },
            ComboSeriesStyle {
                style: ComboLayerStyle::Line,
                overlay: None,
            },
        ];
        let mut line_combo = input(&data, ChartPresentation::Combo);
        line_combo.buckets = &rows;
        line_combo.combo_styles = &line_styles;
        let line_geometry = combo_bar_geometry(&line_combo, bounds);
        assert!(line_geometry.segments.is_empty());
        let plot_center = pad_d2d(bounds).center();
        assert!(bar_bucket_at(
            &line_combo,
            bounds,
            plot_center.x as f32,
            plot_center.y as f32
        )
        .is_none());
    }

    #[test]
    fn gap_bucket_tooltip_reports_missing_and_inspection_status_is_honest() {
        let first = bucket_series(&[(30, 10.0), (90, f64::NAN), (150, 30.0)]);
        let second = bucket_series(&[(30, f64::NAN), (90, f64::NAN), (150, 12.0)]);
        let data = [first, second];
        let rows = vec![
            vec![
                bucket_meta(0, 60, Some(10.0), 3),
                bucket_meta(60, 120, None, 0),
                bucket_meta(120, 180, Some(30.0), 3),
            ],
            vec![
                bucket_meta(0, 60, None, 0),
                bucket_meta(60, 120, None, 0),
                bucket_meta(120, 180, Some(12.0), 3),
            ],
        ];
        let labels = ["First", "Second"];
        let mut spec = input(&data, ChartPresentation::GroupedBars);
        spec.buckets = &rows;
        spec.labels = &labels;
        spec.time_window = Some(HistoryWindow::new(0, 180));
        let bounds = rect(0.0, 0.0, 360.0, 180.0);
        let geometry = bar_geometry(&spec, bounds);
        assert!(!geometry
            .segments
            .iter()
            .any(|segment| segment.category == 1));
        let first_segment = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 0)
            .copied()
            .expect("first bucket bar");
        let center = first_segment.rect.center();
        let hit = hit_test(&spec, bounds, center.x as f32, center.y as f32).expect("bucket hover");
        assert_eq!(hit.bucket.map(|span| (span.start, span.end)), Some((0, 60)));
        assert!(hit.entries[1].is_missing());
        assert_eq!(hit.entries[1].value, None);
        assert_eq!(hit.entries[1].value_text, UNAVAILABLE_TEXT);
        assert_eq!(hit.entries[1].detail_text, "No readings in this interval");
        assert_eq!(hit.entries[1].bucket.map(|meta| meta.observations), Some(0));

        let raw_rows = vec![vec![
            ChartBucketMeta {
                resolution: HistoryResolution::Raw,
                ..bucket_meta(0, 60, Some(10.0), 1)
            },
            ChartBucketMeta {
                resolution: HistoryResolution::Raw,
                ..bucket_meta(60, 120, Some(20.0), 1)
            },
        ]];
        let mut inspecting = input(std::slice::from_ref(&data[0]), ChartPresentation::Bars);
        inspecting.buckets = &raw_rows;
        inspecting.time_window = Some(HistoryWindow::new(0, 120));
        inspecting.inspecting = true;
        let status = inspection_status_text(&inspecting).expect("inspection status");
        assert!(status.starts_with("Viewing 00:00:00–00:02:00"));
        assert!(status.contains("raw readings"));

        let day_rows = vec![vec![ChartBucketMeta {
            resolution: HistoryResolution::Day,
            ..bucket_meta(0, 120, Some(10.0), 1)
        }]];
        let mut floor = input(std::slice::from_ref(&data[0]), ChartPresentation::Bars);
        floor.buckets = &day_rows;
        floor.time_window = Some(HistoryWindow::new(0, 120));
        floor.inspecting = true;
        let floor_status = inspection_status_text(&floor).expect("floor status");
        assert!(floor_status.contains("Only daily averages are available for this period."));
    }

    #[test]
    fn short_visible_windows_keep_second_precision_ticks_and_intervals() {
        let window = HistoryWindow::new(0, 120);
        let spec = ChartInput {
            title: "Test",
            unit: MetricUnit::Percent,
            range: Range::Lifetime,
            series: &[],
            labels: &[],
            colors: &[],
            presentation: ChartPresentation::Line,
            baseline: 0.0,
            full_scale: None,
            unavailable_reason: None,
            composition: false,
            time_window: Some(window),
            combo_styles: &[],
            buckets: &[],
            inspecting: true,
            recorded_span: None,
        };
        assert_eq!(input_time_label(&spec, 65), "00:01:05");
        assert_eq!(
            format_bucket_interval_label(0, 120, Some(120)),
            "00:00:00–00:02:00"
        );
        let five = HistoryWindow::new(0, 300);
        assert_eq!(
            format_bucket_interval_label(five.start, five.end, Some(300)),
            "00:00:00–00:05:00"
        );
        assert_eq!(
            format_time_label_for_duration(five.end, five.duration_seconds()),
            "00:05:00"
        );
    }

    #[test]
    fn resolve_fill_window_pins_start_only_for_partial_from_left() {
        let base = HistoryWindow::new(2_000, 2_000 + 3_600);
        let partial = HistoryWindow::new(4_600, 5_601);
        let full = HistoryWindow::new(500, 5_601);
        let reversed = HistoryWindow::new(5_601, 4_600);
        let zero = HistoryWindow::new(4_600, 4_600);
        let skewed = HistoryWindow::new(6_000, 7_000);
        let empty = HistoryWindow::new(300, 300);

        let partial_left =
            resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(partial));
        assert_eq!(partial_left, HistoryWindow::new(4_600, 8_200));
        let full_left = resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(full));
        assert_eq!(full_left, base);
        let partial_right =
            resolve_fill_window(base, ChartFillDirection::FromRight, false, Some(partial));
        assert_eq!(partial_right, base);
        let inspected =
            resolve_fill_window(base, ChartFillDirection::FromLeft, true, Some(partial));
        assert_eq!(inspected, base);
        let missing = resolve_fill_window(base, ChartFillDirection::FromLeft, false, None);
        assert_eq!(missing, base);
        let reversed_window =
            resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(reversed));
        assert_eq!(reversed_window, base);
        let zero_window =
            resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(zero));
        assert_eq!(zero_window, base);
        let skewed_window =
            resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(skewed));
        assert_eq!(skewed_window, base);
        let empty_left =
            resolve_fill_window(empty, ChartFillDirection::FromLeft, false, Some(partial));
        assert_eq!(empty_left, empty);
    }

    #[test]
    fn time_label_is_recorded_covers_span_edges_only() {
        let span = HistoryWindow::new(100, 200);
        assert!(time_label_is_recorded(99, None));
        assert!(!time_label_is_recorded(99, Some(span)));
        assert!(time_label_is_recorded(100, Some(span)));
        assert!(time_label_is_recorded(200, Some(span)));
        assert!(!time_label_is_recorded(201, Some(span)));
        assert!(!time_label_is_recorded(150, Some(HistoryWindow::new(5, 5))));
    }

    #[test]
    fn partial_fill_keeps_fixed_scale_and_leaves_unfilled_side_blank() {
        let duration = 3_600;
        let start = 12_000;
        let newest = 14_600;
        let base = HistoryWindow::ending_at(newest, duration);
        let recorded = HistoryWindow::new(start, newest);
        let partial_series = [series(Provenance::History, &[(start, 1.0), (newest, 3.0)])];
        let plot = chart::Rect::new(0.0, 0.0, 100.0, 50.0);

        let left_window =
            resolve_fill_window(base, ChartFillDirection::FromLeft, false, Some(recorded));
        assert_eq!(left_window, HistoryWindow::new(start, start + duration));
        let left_domains = line_domains_with_time(&partial_series, Some(left_window));
        close(left_domains.x.min, start as f64);
        close(left_domains.x.max, (start + duration) as f64);
        let first_left = chart::scale_x(left_domains.x, plot, start as f64);
        let last_left = chart::scale_x(left_domains.x, plot, newest as f64);
        close(first_left, plot.x);
        let expected_left = (newest - start) as f64 / duration as f64;
        let actual_left = (last_left - plot.x) / plot.width;
        assert!((actual_left - expected_left).abs() < 1e-9);
        assert!(last_left < plot.width);

        let right_window =
            resolve_fill_window(base, ChartFillDirection::FromRight, false, Some(recorded));
        assert_eq!(right_window, base);
        let right_domains = line_domains_with_time(&partial_series, Some(right_window));
        let first_right = chart::scale_x(right_domains.x, plot, start as f64);
        let last_right = chart::scale_x(right_domains.x, plot, newest as f64);
        let expected_right = (start - base.start) as f64 / duration as f64;
        let actual_right = (first_right - plot.x) / plot.width;
        assert!((actual_right - expected_right).abs() < 1e-9);
        close(last_right, plot.width);
        // From left grows right from the left edge; From right grows left from
        // the right edge. Each leaves the same blank width on its opposite side.
        close(plot.width - last_left, first_right - plot.x);
        assert!(last_left > first_left);
        assert!(first_right < last_right);

        let full_recorded = HistoryWindow::new(base.start - 500, newest);
        let full_left = resolve_fill_window(
            base,
            ChartFillDirection::FromLeft,
            false,
            Some(full_recorded),
        );
        let full_right = resolve_fill_window(
            base,
            ChartFillDirection::FromRight,
            false,
            Some(full_recorded),
        );
        assert_eq!(full_left, full_right);
        assert_eq!(full_left, base);

        let gaps = [(start, 1.0), (12_000, f64::NAN), (13_000, 4.0)];
        let gap_series = [series(Provenance::History, &gaps)];
        let gap_domains = line_domains_with_time(&gap_series, Some(left_window));
        assert!(chart::scale_x(gap_domains.x, plot, start as f64) < 1e-9);
        assert!(gap_domains.y.contains(1.0) && gap_domains.y.contains(4.0));
    }

    #[test]
    fn inspection_status_budget_reserves_room_for_the_title() {
        // A short title leaves most of the header to the status, minus the gap.
        assert_eq!(status_width_budget(300.0, 100.0), 300.0 - 100.0 - SPACE_2);
        // A very long title only reserves 60% of the header, never all of it.
        assert_eq!(status_width_budget(300.0, 1000.0), 120.0 - SPACE_2);
        // Degenerate widths clamp to zero instead of negative space.
        assert_eq!(status_width_budget(0.0, 100.0), 0.0);
        assert_eq!(status_width_budget(10.0, 0.0), (10.0 - SPACE_2).max(0.0));
    }

    #[test]
    fn single_percentage_aggregate_keeps_zero_floor_and_positive_ceiling() {
        let one = [series(Provenance::History, &[(60, 42.0)])];
        for presentation in [ChartPresentation::Line, ChartPresentation::Combo] {
            let domains = if presentation == ChartPresentation::Combo {
                input_combo_domains(&input(&one, presentation), ChartWindow::FULL)
            } else {
                input_line_domains(&input(&one, presentation), ChartWindow::FULL)
            };
            assert!(domains.y.min >= 0.0);
            assert!(domains.y.max > 42.0);
        }
        let zero = [series(Provenance::History, &[(60, 0.0)])];
        for presentation in [ChartPresentation::Line, ChartPresentation::Combo] {
            let domains = if presentation == ChartPresentation::Combo {
                input_combo_domains(&input(&zero, presentation), ChartWindow::FULL)
            } else {
                input_line_domains(&input(&zero, presentation), ChartWindow::FULL)
            };
            assert_eq!(domains.y.min, 0.0);
            assert!(domains.y.max > 0.0);
        }
    }

    #[test]
    fn partial_timeline_bucket_bars_are_narrower_than_full_buckets() {
        let data = [series(Provenance::History, &[(30, 2.0), (75, 4.0)])];
        let mut spec = input(&data, ChartPresentation::Bars);
        spec.time_window = Some(HistoryWindow::new(0, 90));
        let meta = |start: i64, end: i64, partial: bool| ChartBucketMeta {
            start,
            end,
            average: Some(1.0),
            min: Some(1.0),
            max: Some(1.0),
            observations: 1,
            resolution: norlith_core::history::HistoryResolution::Minute,
            partial,
            current: partial,
        };
        let buckets = vec![vec![meta(0, 60, false), meta(60, 90, true)]];
        spec.buckets = &buckets;
        let geometry = bar_geometry(&spec, rect(0.0, 0.0, 300.0, 140.0));
        assert_eq!(geometry.segments.len(), 2);
        let full = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 0)
            .expect("full bucket bar");
        let partial = geometry
            .segments
            .iter()
            .find(|segment| segment.category == 1)
            .expect("partial bucket bar");
        assert!(partial.rect.width < full.rect.width);
        assert!((partial.rect.width / full.rect.width - 0.5).abs() < 0.05);
    }
}
