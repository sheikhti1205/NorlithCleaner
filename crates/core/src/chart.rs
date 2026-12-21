//! Pure chart geometry and scaling math for the dashboard's canvas renderer.
//!
//! Coordinates are DIPs in the renderer's local pixel space. Inputs that are not finite
//! collapse to an empty domain, empty point list, or a finite point inside the supplied
//! rectangle instead of leaking NaN or infinity into drawing calls. Angles are radians,
//! zero points right and positive sweeps clockwise on screen because y grows downward.
//! No code here draws, reads the clock, or touches Windows.

use std::collections::BTreeSet;

use crate::metrics::{Provenance, Range, Series, SeriesPoint};

/// The angle at the top of a circle for the screen angle convention used here.
pub const TOP_ANGLE: f64 = -std::f64::consts::FRAC_PI_2;

/// Default number of ticks requested by axis layout.
pub const DEFAULT_TICK_TARGET: usize = 5;

const TAU: f64 = std::f64::consts::TAU;
const MAX_TICK_TARGET: usize = 12;

fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn finite_non_negative(value: f64) -> f64 {
    let value = finite_or_zero(value);
    if value > 0.0 {
        value
    } else {
        0.0
    }
}

fn clean_zero(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

fn finite_add(left: f64, right: f64) -> f64 {
    let sum = left + right;
    if sum.is_finite() {
        sum
    } else if sum.is_nan() {
        0.0
    } else if sum.is_sign_positive() {
        f64::MAX
    } else {
        -f64::MAX
    }
}

/// A point in local chart pixel space, measured in DIPs from the plot's parent origin.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal coordinate, increasing right.
    pub x: f64,
    /// Vertical coordinate, increasing down.
    pub y: f64,
}

impl Point {
    /// Builds a finite point; non-finite coordinates become zero.
    pub fn new(x: f64, y: f64) -> Self {
        Self {
            x: finite_or_zero(x),
            y: finite_or_zero(y),
        }
    }

    /// True when both coordinates are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// Euclidean distance in DIPs, saturated to a finite maximum on overflow.
    pub fn distance_to(self, other: Point) -> f64 {
        let first = self.sanitized();
        let second = other.sanitized();
        let distance = (first.x - second.x).hypot(first.y - second.y);
        if distance.is_finite() {
            distance
        } else {
            f64::MAX
        }
    }

    fn sanitized(self) -> Self {
        Self::new(self.x, self.y)
    }
}

/// An axis-aligned rectangle in local chart pixel space, measured in DIPs.
///
/// Width and height are finite and non-negative when built with [`Rect::new`] or
/// [`Rect::from_ltrb`]. Negative sizes collapse to zero instead of flipping the rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width, never negative after construction.
    pub width: f64,
    /// Height, never negative after construction.
    pub height: f64,
}

impl Rect {
    /// Builds a finite rectangle and clamps invalid or overflowing sizes safely.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        let x = finite_or_zero(x);
        let y = finite_or_zero(y);
        let mut width = finite_non_negative(width);
        let mut height = finite_non_negative(height);
        if !(x + width).is_finite() {
            width = (f64::MAX - x).max(0.0);
        }
        if !(y + height).is_finite() {
            height = (f64::MAX - y).max(0.0);
        }
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Builds a rectangle from left, top, right and bottom edges, ordering reversed input.
    pub fn from_ltrb(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        let left = finite_or_zero(left);
        let top = finite_or_zero(top);
        let right = finite_or_zero(right);
        let bottom = finite_or_zero(bottom);
        let (left, right) = if left <= right {
            (left, right)
        } else {
            (right, left)
        };
        let (top, bottom) = if top <= bottom {
            (top, bottom)
        } else {
            (bottom, top)
        };
        let width = right - left;
        let height = bottom - top;
        let width = if width.is_finite() { width } else { f64::MAX };
        let height = if height.is_finite() { height } else { f64::MAX };
        Self::new(left, top, width, height)
    }

    /// Left edge in DIPs.
    pub fn left(self) -> f64 {
        self.sanitized().x
    }

    /// Top edge in DIPs.
    pub fn top(self) -> f64 {
        self.sanitized().y
    }

    /// Right edge in DIPs.
    pub fn right(self) -> f64 {
        let rect = self.sanitized();
        rect.x + rect.width
    }

    /// Bottom edge in DIPs.
    pub fn bottom(self) -> f64 {
        let rect = self.sanitized();
        rect.y + rect.height
    }

    /// Center point in DIPs.
    pub fn center(self) -> Point {
        let rect = self.sanitized();
        let right = rect.x + rect.width;
        let bottom = rect.y + rect.height;
        // Halving before adding avoids overflow for very large finite coordinates.
        Point::new(rect.x * 0.5 + right * 0.5, rect.y * 0.5 + bottom * 0.5)
    }

    /// True when either side has zero or negative length.
    pub fn is_empty(self) -> bool {
        let rect = self.sanitized();
        rect.width <= 0.0 || rect.height <= 0.0
    }

    /// True when a finite point lies inside or on the rectangle's edges.
    pub fn contains(self, point: Point) -> bool {
        let rect = self.sanitized();
        point.is_finite()
            && point.x >= rect.x
            && point.x <= rect.x + rect.width
            && point.y >= rect.y
            && point.y <= rect.y + rect.height
    }

    /// Clamps a point into the rectangle; a non-finite coordinate falls back to the center.
    pub fn clamp_point(self, point: Point) -> Point {
        let rect = self.sanitized();
        let right = rect.x + rect.width;
        let bottom = rect.y + rect.height;
        let center = rect.center();
        let x = if point.x.is_finite() {
            point.x
        } else {
            center.x
        };
        let y = if point.y.is_finite() {
            point.y
        } else {
            center.y
        };
        Point::new(x.clamp(rect.x, right), y.clamp(rect.y, bottom))
    }

    fn sanitized(self) -> Self {
        Self::new(self.x, self.y, self.width, self.height)
    }
}

/// A finite closed value interval with an inverted sentinel for empty or invalid input.
///
/// [`Domain::empty`] is `{ min: 0.0, max: -1.0 }`, so every method can test validity without
/// storing NaN. A zero-span domain such as `{ min: 5.0, max: 5.0 }` is valid and degenerate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Domain {
    /// Lower value bound.
    pub min: f64,
    /// Upper value bound.
    pub max: f64,
}

impl Domain {
    /// The safe empty domain: finite values with `min > max`.
    pub const fn empty() -> Self {
        Self {
            min: 0.0,
            max: -1.0,
        }
    }

    /// Builds a domain when both bounds are finite and `min <= max`; otherwise empty.
    pub fn new(min: f64, max: f64) -> Self {
        if min.is_finite() && max.is_finite() && min <= max {
            Self { min, max }
        } else {
            Self::empty()
        }
    }

    /// True when both bounds are finite and ordered.
    pub fn is_valid(self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min <= self.max
    }

    /// True when the domain is invalid or missing.
    pub fn is_empty(self) -> bool {
        !self.is_valid()
    }

    /// True for a valid domain whose bounds are equal.
    pub fn is_degenerate(self) -> bool {
        self.is_valid() && self.min == self.max
    }

    /// Width of the domain, or zero when empty; overflow saturates at `f64::MAX`.
    pub fn span(self) -> f64 {
        if self.is_valid() {
            let span = self.max - self.min;
            if span.is_finite() {
                clean_zero(span)
            } else {
                f64::MAX
            }
        } else {
            0.0
        }
    }

    /// True when a finite value lies within the inclusive bounds.
    pub fn contains(self, value: f64) -> bool {
        self.is_valid() && value.is_finite() && value >= self.min && value <= self.max
    }

    /// Expands a valid domain on both sides by a fraction of its span.
    ///
    /// The fraction is clamped to `0.0..=1.0`; non-finite fractions add no padding. A
    /// zero-span domain expands around its value (ten percent, at least `1e-12`; `[-1, 1]`
    /// around zero) so a flat series still has drawable extent.
    pub fn padded(self, fraction: f64) -> Self {
        if self.is_empty() {
            return Self::empty();
        }
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let span = self.max - self.min;
        if !span.is_finite() {
            return Self::empty();
        }
        if span == 0.0 {
            let center = self.min;
            let half = if center == 0.0 {
                1.0
            } else {
                (center.abs() * 0.1).max(1e-12)
            };
            let min = center - half;
            let max = center + half;
            return if min.is_finite() && max.is_finite() && min < max {
                Self { min, max }
            } else {
                Self::empty()
            };
        }
        let pad = span * fraction;
        let min = self.min - pad;
        let max = self.max + pad;
        if min.is_finite() && max.is_finite() && min < max && (max - min).is_finite() {
            Self {
                min: clean_zero(min),
                max: clean_zero(max),
            }
        } else {
            Self::empty()
        }
    }
}

fn domain_midpoint(domain: Domain) -> f64 {
    if domain.is_empty() {
        0.0
    } else {
        // Halving first keeps extreme opposite bounds from overflowing.
        domain.min * 0.5 + domain.max * 0.5
    }
}

/// Picks a 1, 2 or 5 times a power of ten step for a span and desired tick count.
///
/// `span` is in value units, `target_ticks` is clamped to `2..=12`, and the result is a
/// finite positive value or zero when the input cannot produce one.
pub fn nice_step(span: f64, target_ticks: usize) -> f64 {
    if !span.is_finite() || span <= 0.0 {
        return 0.0;
    }
    let target = target_ticks.clamp(2, MAX_TICK_TARGET) as f64;
    let raw = span / (target - 1.0);
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    let exponent = raw.log10().floor();
    if !exponent.is_finite() {
        return 0.0;
    }
    let base = 10.0_f64.powf(exponent);
    if !base.is_finite() || base <= 0.0 {
        return raw;
    }
    let fraction = raw / base;
    let nice = if fraction < 1.5 {
        1.0
    } else if fraction < 3.0 {
        2.0
    } else if fraction < 7.0 {
        5.0
    } else {
        10.0
    };
    let step = nice * base;
    if step.is_finite() && step > 0.0 {
        step
    } else {
        raw
    }
}

/// Rounds a domain outward and returns the step used, or zero when no step applies.
fn nice_domain_and_step(domain: Domain, target_ticks: usize) -> (Domain, f64) {
    if domain.is_empty() {
        return (Domain::empty(), 0.0);
    }
    let raw_span = domain.max - domain.min;
    if !raw_span.is_finite() {
        return (Domain::empty(), 0.0);
    }
    let base = if raw_span == 0.0 {
        domain.padded(0.1)
    } else {
        domain
    };
    if base.is_empty() {
        return (Domain::empty(), 0.0);
    }
    let span = base.max - base.min;
    if !span.is_finite() || span <= 0.0 {
        return (Domain::empty(), 0.0);
    }
    let step = nice_step(span, target_ticks);
    if !step.is_finite() || step <= 0.0 {
        return (base, 0.0);
    }
    let low_index = (base.min / step).floor();
    let high_index = (base.max / step).ceil();
    if !low_index.is_finite() || !high_index.is_finite() {
        return (base, 0.0);
    }
    let min = clean_zero(low_index * step);
    let max = clean_zero(high_index * step);
    if min.is_finite() && max.is_finite() && min < max && (max - min).is_finite() {
        (Domain::new(min, max), step)
    } else {
        (base, 0.0)
    }
}

/// Rounds a domain outward to nice tick boundaries.
///
/// Invalid input returns [`Domain::empty`]. A zero-span domain is expanded before rounding.
/// Overflowing bounds fall back to the finite input or empty rather than infinity.
pub fn nice_domain(domain: Domain, target_ticks: usize) -> Domain {
    nice_domain_and_step(domain, target_ticks).0
}

/// Generates ascending tick values in value units across a nice domain.
///
/// The result is deterministic and finite. Typical spans produce about four to seven ticks;
/// a fixed tick-count limit and fallback endpoints keep malformed or extreme inputs bounded.
pub fn nice_ticks(domain: Domain, target_ticks: usize) -> Vec<f64> {
    let (nice, step) = nice_domain_and_step(domain, target_ticks);
    if nice.is_empty() {
        return Vec::new();
    }
    let span = nice.max - nice.min;
    if !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    if !step.is_finite() || step <= 0.0 {
        return vec![nice.min, nice.max];
    }
    // Snap near-integer ratios back to the exact index so tiny or huge steps do not
    // lose an endpoint to a single rounding bit.
    let first_raw = nice.min / step;
    let last_raw = nice.max / step;
    let first_rounded = first_raw.round();
    let last_rounded = last_raw.round();
    let first_index = if (first_raw - first_rounded).abs() <= first_rounded.abs().max(1.0) * 1e-9 {
        first_rounded
    } else {
        first_raw.ceil()
    };
    let last_index = if (last_raw - last_rounded).abs() <= last_rounded.abs().max(1.0) * 1e-9 {
        last_rounded
    } else {
        last_raw.floor()
    };
    if !first_index.is_finite() || !last_index.is_finite() || last_index < first_index {
        return vec![nice.min, nice.max];
    }
    let count = last_index - first_index + 1.0;
    if !count.is_finite() || count < 1.0 || count > 1000.0 {
        return vec![nice.min, nice.max];
    }
    let count = count as usize;
    let mut ticks = Vec::with_capacity(count);
    for index in 0..count {
        let value = clean_zero((first_index + index as f64) * step);
        if value.is_finite() {
            ticks.push(value);
        }
    }
    if ticks.len() < 2 && nice.min < nice.max {
        return vec![nice.min, nice.max];
    }
    ticks
}

fn normalized_position(domain: Domain, value: f64) -> f64 {
    if domain.is_empty() || !value.is_finite() {
        return 0.5;
    }
    let span = domain.max - domain.min;
    if !span.is_finite() || span <= 0.0 {
        return 0.5;
    }
    let offset = value - domain.min;
    let position = offset / span;
    if position.is_finite() {
        position.clamp(0.0, 1.0)
    } else if offset.is_sign_positive() {
        1.0
    } else {
        0.0
    }
}

/// Maps a value to a horizontal pixel inside `plot`, clamping outside values to its edges.
///
/// A zero-span or empty domain maps every value to the horizontal midpoint of `plot`.
pub fn scale_x(domain: Domain, plot: Rect, value: f64) -> f64 {
    let plot = plot.sanitized();
    let position = normalized_position(domain, value);
    let x = plot.x + plot.width * position;
    if x.is_finite() {
        x
    } else {
        plot.center().x
    }
}

/// Maps a value to a vertical pixel inside `plot` with an inverted Y axis (maximum at top).
///
/// A zero-span or empty domain maps every value to the vertical midpoint of `plot`.
pub fn scale_y(domain: Domain, plot: Rect, value: f64) -> f64 {
    let plot = plot.sanitized();
    let position = normalized_position(domain, value);
    let y = plot.y + plot.height * (1.0 - position);
    if y.is_finite() {
        y
    } else {
        plot.center().y
    }
}

/// Maps a horizontal pixel back to a value in `domain`, clamping outside pixels to its range.
///
/// Non-finite pixels or a zero-width plot return the domain midpoint; an empty domain returns
/// `0.0`. A zero-span domain returns its single value.
pub fn unscale_x(domain: Domain, plot: Rect, pixel: f64) -> f64 {
    let plot = plot.sanitized();
    if domain.is_empty() {
        return 0.0;
    }
    let span = domain.max - domain.min;
    if !span.is_finite() || span <= 0.0 || !pixel.is_finite() || plot.width <= 0.0 {
        return domain_midpoint(domain);
    }
    let position = ((pixel - plot.x) / plot.width).clamp(0.0, 1.0);
    let value = domain.min + span * position;
    if value.is_finite() {
        value
    } else {
        domain_midpoint(domain)
    }
}

/// Maps a vertical pixel back to a value in `domain`, accounting for the inverted Y axis.
///
/// Non-finite pixels or a zero-height plot return the domain midpoint; an empty domain
/// returns `0.0`. A zero-span domain returns its single value.
pub fn unscale_y(domain: Domain, plot: Rect, pixel: f64) -> f64 {
    let plot = plot.sanitized();
    if domain.is_empty() {
        return 0.0;
    }
    let span = domain.max - domain.min;
    if !span.is_finite() || span <= 0.0 || !pixel.is_finite() || plot.height <= 0.0 {
        return domain_midpoint(domain);
    }
    let bottom = plot.y + plot.height;
    let position = ((bottom - pixel) / plot.height).clamp(0.0, 1.0);
    let value = domain.min + span * position;
    if value.is_finite() {
        value
    } else {
        domain_midpoint(domain)
    }
}

/// Fixed duration in seconds for a range chip that has a fixed window.
///
/// `Live` and `Lifetime` depend on tracking start and live refresh rather than a fixed
/// duration, so they return `None`. `Month` is a layout-friendly thirty-day window.
pub fn range_duration_seconds(range: Range) -> Option<i64> {
    match range {
        Range::Live | Range::Lifetime => None,
        Range::Day => Some(24 * 60 * 60),
        Range::Week => Some(7 * 24 * 60 * 60),
        Range::Month => Some(30 * 24 * 60 * 60),
    }
}

/// Time span covered by a set of samples, in seconds on the caller's clock.
///
/// Non-finite values are ignored. Returns [`Domain::empty`] when no finite sample exists; a
/// single timestamp is a valid degenerate domain.
pub fn time_domain(points: &[SeriesPoint]) -> Domain {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for point in points {
        if !point.value.is_finite() {
            continue;
        }
        let at = point.at as f64;
        if at < min {
            min = at;
        }
        if at > max {
            max = at;
        }
    }
    if min.is_finite() && max.is_finite() {
        Domain::new(min, max)
    } else {
        Domain::empty()
    }
}

/// Keeps the visual shape of a long series within a target point budget.
///
/// Min/max bucket decimation preserves first and last samples and the lowest and highest
/// value in each interior bucket, returning points in ascending timestamp order. Non-finite
/// values are dropped, duplicate timestamps keep their input order, and fewer points than
/// `target_points` are returned sorted and unchanged. The result is deterministic and never
/// exceeds `target_points`; zero returns an empty list, one keeps the first sample, and two
/// keep the endpoints.
pub fn downsample(points: &[SeriesPoint], target_points: usize) -> Vec<SeriesPoint> {
    let mut filtered: Vec<SeriesPoint> = points
        .iter()
        .copied()
        .filter(|point| point.value.is_finite())
        .collect();
    if filtered.is_empty() || target_points == 0 {
        return Vec::new();
    }
    filtered.sort_by_key(|point| point.at);
    if target_points >= filtered.len() {
        return filtered;
    }
    let first = filtered[0];
    let last = *filtered.last().expect("non-empty filtered series");
    if target_points == 1 {
        return vec![first];
    }
    if target_points == 2 {
        return vec![first, last];
    }

    let interior_count = filtered.len() - 2;
    let budget = target_points - 2;
    let mut selected_indices = Vec::with_capacity(target_points);
    selected_indices.push(0usize);

    if budget == 1 {
        // One remaining slot goes to the point that departs most from the endpoint trend.
        let midpoint = first.value * 0.5 + last.value * 0.5;
        let mut best_index = 1usize;
        let mut best_deviation = -1.0_f64;
        for index in 1..filtered.len() - 1 {
            let deviation = (filtered[index].value - midpoint).abs();
            if deviation > best_deviation {
                best_deviation = deviation;
                best_index = index;
            }
        }
        selected_indices.push(best_index);
    } else {
        let buckets = budget / 2;
        for bucket in 0..buckets {
            let start = 1 + bucket * interior_count / buckets;
            let end = 1 + (bucket + 1) * interior_count / buckets;
            if start >= end {
                continue;
            }
            let mut min_index = start;
            let mut max_index = start;
            for index in (start + 1)..end {
                if filtered[index].value < filtered[min_index].value {
                    min_index = index;
                }
                if filtered[index].value > filtered[max_index].value {
                    max_index = index;
                }
            }
            let (low, high) = if min_index <= max_index {
                (min_index, max_index)
            } else {
                (max_index, min_index)
            };
            selected_indices.push(low);
            if high != low {
                selected_indices.push(high);
            }
        }
    }
    selected_indices.push(filtered.len() - 1);
    selected_indices.sort_unstable();
    selected_indices.dedup();
    selected_indices
        .into_iter()
        .map(|index| filtered[index])
        .collect()
}

/// Convenience wrapper that decimates a [`Series`] in place of its point slice.
pub fn downsample_series(series: &Series, target_points: usize) -> Vec<SeriesPoint> {
    downsample(&series.points, target_points)
}

/// Minimum and maximum finite sample values in a point slice.
///
/// Returns `None` when no finite value exists. The result is an unpadded value domain.
pub fn points_extent(points: &[SeriesPoint]) -> Option<Domain> {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut found = false;
    for point in points {
        if !point.value.is_finite() {
            continue;
        }
        found = true;
        if point.value < min {
            min = point.value;
        }
        if point.value > max {
            max = point.value;
        }
    }
    if found {
        Some(Domain::new(min, max))
    } else {
        None
    }
}

/// Minimum and maximum finite sample values in one series.
pub fn series_extent(series: &Series) -> Option<Domain> {
    points_extent(&series.points)
}

/// Minimum and maximum finite values across several overlapping series.
///
/// This is the union extent used when multiple lines share one axis. An empty slice or a
/// set with no finite samples returns `None`.
pub fn overlap_extent(series: &[Series]) -> Option<Domain> {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut found = false;
    for item in series {
        for point in &item.points {
            if !point.value.is_finite() {
                continue;
            }
            found = true;
            if point.value < min {
                min = point.value;
            }
            if point.value > max {
                max = point.value;
            }
        }
    }
    if found {
        Some(Domain::new(min, max))
    } else {
        None
    }
}

/// Samples aligned on the union of timestamps across several series.
///
/// `timestamps` is ascending and `values[series_index][timestamp_index]` is `None` where a
/// series has no finite sample at that time. A repeated timestamp inside one series keeps
/// its last finite value. Non-finite values are omitted.
#[derive(Debug, Clone, PartialEq)]
pub struct AlignedSeries {
    /// Sorted union of timestamps in caller clock seconds.
    pub timestamps: Vec<i64>,
    /// Per-series values in the same order as the input series and timestamps.
    pub values: Vec<Vec<Option<f64>>>,
}

impl AlignedSeries {
    /// True when no finite sample exists at any timestamp.
    pub fn is_empty(&self) -> bool {
        self.timestamps.is_empty()
    }
}

/// Aligns several series onto one ascending timestamp axis.
///
/// Missing samples are `None`; duplicate timestamps within a series keep the last finite
/// value. Input series count is preserved even when some of them are empty.
pub fn align_series(series: &[Series]) -> AlignedSeries {
    let mut timestamp_set = BTreeSet::new();
    for item in series {
        for point in &item.points {
            if point.value.is_finite() {
                timestamp_set.insert(point.at);
            }
        }
    }
    let timestamps: Vec<i64> = timestamp_set.into_iter().collect();
    let mut values: Vec<Vec<Option<f64>>> = vec![vec![None; timestamps.len()]; series.len()];
    for (series_index, item) in series.iter().enumerate() {
        for point in &item.points {
            if !point.value.is_finite() {
                continue;
            }
            if let Ok(index) = timestamps.binary_search(&point.at) {
                values[series_index][index] = Some(point.value);
            }
        }
    }
    AlignedSeries { timestamps, values }
}

/// Cumulative positive and negative stack totals at one aligned timestamp.
///
/// `positive` is the sum of non-negative contributions and is at least zero. `negative` is
/// the sum of negative contributions and is at most zero. Units match the input values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackSample {
    /// Timestamp on the caller's clock, in seconds.
    pub at: i64,
    /// Total positive contribution, `>= 0.0`.
    pub positive: f64,
    /// Total negative contribution, `<= 0.0`.
    pub negative: f64,
}

/// Builds stacked totals for every timestamp present in any series.
///
/// Series are aligned with [`align_series`], so missing samples contribute zero. Positive
/// values stack separately from negative values, allowing one baseline at zero to serve
/// mixed-sign data. Returns an empty list when no finite sample exists.
pub fn stacked_samples(series: &[Series]) -> Vec<StackSample> {
    let aligned = align_series(series);
    let mut samples = Vec::new();
    for (timestamp_index, &at) in aligned.timestamps.iter().enumerate() {
        let mut positive = 0.0_f64;
        let mut negative = 0.0_f64;
        let mut present = false;
        for values in &aligned.values {
            if let Some(value) = values[timestamp_index] {
                present = true;
                if value > 0.0 {
                    positive = finite_add(positive, value);
                } else if value < 0.0 {
                    negative = finite_add(negative, value);
                }
            }
        }
        if present {
            samples.push(StackSample {
                at,
                positive,
                negative,
            });
        }
    }
    samples
}

/// Extent for stacked area or stacked bars, always including the zero baseline.
///
/// Positive stacks set the upper bound and negative stacks set the lower bound; both are
/// cumulative per aligned timestamp. Returns `None` when no finite samples exist. A stack
/// of only zeros returns the valid degenerate domain `[0, 0]`.
pub fn stacked_extent(series: &[Series]) -> Option<Domain> {
    let samples = stacked_samples(series);
    if samples.is_empty() {
        return None;
    }
    let mut min = 0.0_f64;
    let mut max = 0.0_f64;
    for sample in &samples {
        if sample.negative < min {
            min = sample.negative;
        }
        if sample.positive > max {
            max = sample.positive;
        }
    }
    Some(Domain::new(min, max))
}

/// Polygon vertices for the area between a baseline and a scaled line.
///
/// The result starts at the baseline under the first finite sample, follows every finite
/// sample left to right across `points`, and ends at the baseline under the last one. All
/// vertices are finite and clamped inside `plot`; an empty input or zero-size plot returns an
/// empty list. The baseline is in value units and non-finite baselines fall back to zero.
pub fn area_polygon(
    points: &[SeriesPoint],
    x_domain: Domain,
    y_domain: Domain,
    plot: Rect,
    baseline: f64,
) -> Vec<Point> {
    let plot = plot.sanitized();
    if plot.is_empty() {
        return Vec::new();
    }
    let baseline = if baseline.is_finite() { baseline } else { 0.0 };
    let line: Vec<Point> = points
        .iter()
        .filter(|point| point.value.is_finite())
        .map(|point| {
            Point::new(
                scale_x(x_domain, plot, point.at as f64),
                scale_y(y_domain, plot, point.value),
            )
        })
        .collect();
    if line.is_empty() {
        return Vec::new();
    }
    let baseline_y = scale_y(y_domain, plot, baseline);
    let mut polygon = Vec::with_capacity(line.len() + 2);
    polygon.push(Point::new(line[0].x, baseline_y));
    polygon.extend_from_slice(&line);
    polygon.push(Point::new(line[line.len() - 1].x, baseline_y));
    polygon
}

/// One scaled bar rectangle and the source sample that produced it.
///
/// `rect` is in plot pixel space, `value` is the raw contribution in value units, and
/// `series`/`category` identify the input slot for tooltips and color lookup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarSegment {
    /// Scaled rectangle inside the chart plot, in DIPs.
    pub rect: Rect,
    /// Raw value from the input slice.
    pub value: f64,
    /// Zero-based series index.
    pub series: usize,
    /// Zero-based category index.
    pub category: usize,
}

fn sanitize_group_padding(padding: f64) -> f64 {
    if padding.is_finite() {
        padding.clamp(0.0, 0.9)
    } else {
        0.0
    }
}

/// Maximum drawn width of one bar column in DIPs.
///
/// Live charts start with one or two samples and gain categories as data arrives. Sizing a
/// column from the full category slot made the first bars fill most of the plot and then
/// visibly thin out with every new sample. Capping the column keeps a lone bar the same thin
/// width it has in a full chart, while slots narrower than the cap still shrink the bar so it
/// stays inside the plot. Five DIPs reads as a thin column overlaid by chart lines instead of
/// a slab, while leaving room for rounded corners and staying visible at dense live ranges.
const MAX_BAR_WIDTH: f64 = 5.0;

fn sanitize_bar_gap(gap: f64) -> f64 {
    if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        0.0
    }
}

/// Lays out grouped vertical bars for series-shaped input inside a plot.
///
/// Each category gets an equal horizontal slot. `group_padding` is the fraction of each slot
/// reserved as spacing around the bar group (clamped to `0.0..=0.9`), and `bar_gap` is the
/// gap in DIPs between bars in a group (shrunk when needed so bars remain inside the group).
/// `domain` is the vertical value domain; zero is mapped to the shared baseline and positive
/// or negative values extend to the correct side. Each bar column is capped at a thin fixed
/// maximum width and the resulting group is centered inside its slot, shrinking further
/// only when the slot is too narrow. Non-finite values are skipped while their slot and group
/// position are preserved. Bars never overlap and stay inside `plot`.
pub fn grouped_bars(
    plot: Rect,
    domain: Domain,
    series_values: &[&[f64]],
    group_padding: f64,
    bar_gap: f64,
) -> Vec<BarSegment> {
    let plot = plot.sanitized();
    let series_count = series_values.len();
    if series_count == 0 || plot.is_empty() || domain.is_empty() {
        return Vec::new();
    }
    let categories = series_values
        .iter()
        .map(|values| values.len())
        .max()
        .unwrap_or(0);
    if categories == 0 {
        return Vec::new();
    }

    let slot_width = plot.width / categories as f64;
    let padding = sanitize_group_padding(group_padding);
    let pad_width = slot_width * padding;
    let group_width = (slot_width - pad_width).max(0.0);
    let gap = if series_count > 1 {
        sanitize_bar_gap(bar_gap).min(group_width / (series_count as f64 * 2.0))
    } else {
        0.0
    };
    let bar_width = (((group_width - gap * (series_count as f64 - 1.0)) / series_count as f64)
        .max(0.0))
    .min(MAX_BAR_WIDTH);
    let drawn_group_width =
        (bar_width * series_count as f64 + gap * (series_count as f64 - 1.0)).min(group_width);
    let zero_y = scale_y(domain, plot, 0.0);
    let mut bars = Vec::new();

    for category in 0..categories {
        let slot_x = plot.x + category as f64 * slot_width;
        // Center the (possibly capped) group inside its slot so every category lines up.
        let group_x = slot_x + (slot_width - drawn_group_width) * 0.5;
        for (series, values) in series_values.iter().enumerate() {
            let value = match values.get(category) {
                Some(&value) if value.is_finite() => value,
                _ => continue,
            };
            let x = group_x + series as f64 * (bar_width + gap);
            let value_y = scale_y(domain, plot, value);
            let top = value_y.min(zero_y);
            let bottom = value_y.max(zero_y);
            bars.push(BarSegment {
                rect: Rect::new(x, top, bar_width, (bottom - top).max(0.0)),
                value,
                series,
                category,
            });
        }
    }
    bars
}

/// Lays out stacked vertical bars for series-shaped input inside a plot.
///
/// One bar per category uses the slot width minus `group_padding` (clamped to `0.0..=0.9`),
/// capped at a thin fixed maximum width and centered inside the slot; it shrinks below the
/// cap only when the slot is too narrow. Within each category, positive values stack upward
/// from zero and negative values stack downward from zero, each in input series order.
/// `domain` is the vertical value domain. Non-finite values are skipped without advancing the
/// stack. Segments share the category's x and width and never overlap across categories.
pub fn stacked_bars(
    plot: Rect,
    domain: Domain,
    series_values: &[&[f64]],
    group_padding: f64,
) -> Vec<BarSegment> {
    let plot = plot.sanitized();
    let series_count = series_values.len();
    if series_count == 0 || plot.is_empty() || domain.is_empty() {
        return Vec::new();
    }
    let categories = series_values
        .iter()
        .map(|values| values.len())
        .max()
        .unwrap_or(0);
    if categories == 0 {
        return Vec::new();
    }

    let slot_width = plot.width / categories as f64;
    let padding = sanitize_group_padding(group_padding);
    let pad_width = slot_width * padding;
    let bar_width = (slot_width - pad_width).max(0.0).min(MAX_BAR_WIDTH);
    let mut bars = Vec::new();

    for category in 0..categories {
        let slot_x = plot.x + category as f64 * slot_width;
        // Center the (possibly capped) bar inside its slot so every category lines up.
        let x = slot_x + (slot_width - bar_width) * 0.5;
        let mut positive = 0.0_f64;
        let mut negative = 0.0_f64;
        for (series, values) in series_values.iter().enumerate() {
            let value = match values.get(category) {
                Some(&value) if value.is_finite() => value,
                _ => continue,
            };
            let (start, end) = if value >= 0.0 {
                let start = positive;
                let end = finite_add(positive, value);
                positive = end;
                (start, end)
            } else {
                let start = negative;
                let end = finite_add(negative, value);
                negative = end;
                (start, end)
            };
            let start_y = scale_y(domain, plot, start);
            let end_y = scale_y(domain, plot, end);
            let top = start_y.min(end_y);
            let bottom = start_y.max(end_y);
            bars.push(BarSegment {
                rect: Rect::new(x, top, bar_width, (bottom - top).max(0.0)),
                value,
                series,
                category,
            });
        }
    }
    bars
}

/// Samples a series into a scaled sparkline inside `plot`, keeping at most `max_points`.
///
/// X uses the sample time extent and Y uses the value extent, each mapped to fill the plot
/// rect. The line is decimated with [`downsample`] before scaling. Empty input, zero
/// `max_points`, or a zero-size plot returns an empty list; all returned points are finite
/// and inside `plot`.
pub fn sparkline_points(points: &[SeriesPoint], plot: Rect, max_points: usize) -> Vec<Point> {
    let plot = plot.sanitized();
    if plot.is_empty() || points.is_empty() || max_points == 0 {
        return Vec::new();
    }
    let sampled = downsample(points, max_points);
    if sampled.is_empty() {
        return Vec::new();
    }
    let x_domain = time_domain(&sampled);
    let y_domain = match points_extent(&sampled) {
        Some(domain) => domain,
        None => return Vec::new(),
    };
    sampled
        .iter()
        .map(|point| {
            Point::new(
                scale_x(x_domain, plot, point.at as f64),
                scale_y(y_domain, plot, point.value),
            )
        })
        .collect()
}

/// Clamps a fraction to `0.0..=1.0`; NaN and infinities become zero.
pub fn clamp_fraction(fraction: f64) -> f64 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// A point on a circle using the screen angle convention (zero right, positive clockwise).
///
/// Coordinates and radius are in DIPs. Non-finite or negative radius collapses to zero;
/// non-finite coordinates and angles become zero so the result is always finite.
pub fn arc_point(center: Point, radius: f64, angle: f64) -> Point {
    let center = center.sanitized();
    let radius = finite_non_negative(radius);
    let angle = finite_or_zero(angle);
    Point::new(
        center.x + radius * angle.cos(),
        center.y + radius * angle.sin(),
    )
}

/// Computes start and end angles for a fraction of an arbitrary signed sweep.
///
/// `sweep_angle` is in radians and clamped to `-TAU..=TAU`; non-finite sweep or start angles
/// collapse to zero. `fraction` is clamped to `0.0..=1.0`. Returned angles are finite and
/// ordered when the sweep is positive.
pub fn sweep_angles(start_angle: f64, sweep_angle: f64, fraction: f64) -> (f64, f64) {
    let start = finite_or_zero(start_angle);
    let sweep = if sweep_angle.is_finite() {
        sweep_angle.clamp(-TAU, TAU)
    } else {
        0.0
    };
    let end = start + sweep * clamp_fraction(fraction);
    if end.is_finite() {
        (start, end)
    } else {
        (start, start)
    }
}

/// Computes start and end angles for a fraction of a full turn.
///
/// Uses the screen angle convention; pass [`TOP_ANGLE`] to start at twelve o'clock.
pub fn arc_angles(start_angle: f64, fraction: f64) -> (f64, f64) {
    sweep_angles(start_angle, TAU, fraction)
}

/// Builds a closed ring-arc polygon between an outer and inner radius.
///
/// Vertices walk the outer radius from `start_angle` to `end_angle`, then the inner radius
/// back to the start, using `segments` intervals per arc (clamped to `2..=720`). Angles are
/// radians with zero right and positive clockwise. Sweeps beyond one turn are clamped to one
/// turn; the result is empty for zero sweep, invalid radii, non-finite input, or outer radius
/// zero. `inner_radius` is clamped to `0.0..=outer_radius`. All vertices are finite DIPs.
pub fn ring_arc_polygon(
    center: Point,
    outer_radius: f64,
    inner_radius: f64,
    start_angle: f64,
    end_angle: f64,
    segments: usize,
) -> Vec<Point> {
    if !center.is_finite()
        || !outer_radius.is_finite()
        || !inner_radius.is_finite()
        || !start_angle.is_finite()
        || !end_angle.is_finite()
        || outer_radius <= 0.0
        || inner_radius < 0.0
    {
        return Vec::new();
    }
    let raw_sweep = end_angle - start_angle;
    if !raw_sweep.is_finite() {
        return Vec::new();
    }
    let sweep = raw_sweep.clamp(-TAU, TAU);
    if sweep == 0.0 {
        return Vec::new();
    }
    let outer = outer_radius;
    let inner = inner_radius.min(outer);
    let steps = segments.clamp(2, 720);
    let center = center.sanitized();
    let mut points = Vec::with_capacity((steps + 1) * 2);
    for index in 0..=steps {
        let angle = start_angle + sweep * (index as f64 / steps as f64);
        points.push(arc_point(center, outer, angle));
    }
    for index in (0..=steps).rev() {
        let angle = start_angle + sweep * (index as f64 / steps as f64);
        points.push(arc_point(center, inner, angle));
    }
    points
}

/// One donut slice laid out around the ring, with a filled polygon for that slice.
///
/// `index` refers to the input fraction position, `fraction` is the normalized share that
/// fills the circle, and angles use the screen convention in radians.
#[derive(Debug, Clone, PartialEq)]
pub struct DonutSegment {
    /// Original position in the caller's fraction list.
    pub index: usize,
    /// Normalized share of the full turn actually drawn, in `0.0..=1.0`.
    pub fraction: f64,
    /// Start angle in radians.
    pub start_angle: f64,
    /// End angle in radians.
    pub end_angle: f64,
    /// Closed ring-wedge polygon in local DIPs.
    pub polygon: Vec<Point>,
}

/// Lays out multiple donut slices from fractions, filling the full turn exactly.
///
/// Each input fraction is clamped to `0.0..=1.0`, non-finite values become zero, and zero
/// slices are skipped. Positive fractions are normalized by their total so a donut always
/// closes; the last positive slice receives the exact rounding remainder and ends at
/// `start_angle + TAU`. `segments_per_turn` is clamped to `4..=720` and smaller slices still
/// use at least two intervals. Invalid center or radii, or no positive fraction, returns an
/// empty list.
pub fn donut_segments(
    center: Point,
    outer_radius: f64,
    inner_radius: f64,
    start_angle: f64,
    fractions: &[f64],
    segments_per_turn: usize,
) -> Vec<DonutSegment> {
    if !center.is_finite()
        || !outer_radius.is_finite()
        || !inner_radius.is_finite()
        || !start_angle.is_finite()
        || outer_radius <= 0.0
        || inner_radius < 0.0
        || fractions.is_empty()
    {
        return Vec::new();
    }
    let clamped: Vec<f64> = fractions
        .iter()
        .map(|&fraction| clamp_fraction(fraction))
        .collect();
    let total = clamped.iter().copied().fold(0.0_f64, finite_add);
    if !total.is_finite() || total <= 0.0 {
        return Vec::new();
    }
    let last_positive = clamped
        .iter()
        .rposition(|&fraction| fraction > 0.0)
        .unwrap_or(0);
    let steps_cap = segments_per_turn.clamp(4, 720);
    let mut segments = Vec::new();
    let mut running = 0.0_f64;

    for (index, &fraction) in clamped.iter().enumerate() {
        if fraction <= 0.0 {
            continue;
        }
        let normalized_start = (running / total).clamp(0.0, 1.0);
        let start = start_angle + TAU * normalized_start;
        let is_last = index == last_positive;
        let (end, actual) = if is_last {
            (start_angle + TAU, 1.0 - normalized_start)
        } else {
            running += fraction;
            let normalized_end = (running / total).clamp(0.0, 1.0);
            (
                start_angle + TAU * normalized_end,
                normalized_end - normalized_start,
            )
        };
        if !actual.is_finite()
            || actual <= 0.0
            || !start.is_finite()
            || !end.is_finite()
            || end <= start
        {
            continue;
        }
        let sweep = end - start;
        let step_count = (steps_cap as f64 * (sweep / TAU)).ceil();
        let steps = if step_count.is_finite() {
            (step_count as usize).clamp(2, 720)
        } else {
            steps_cap
        };
        let polygon = ring_arc_polygon(center, outer_radius, inner_radius, start, end, steps);
        segments.push(DonutSegment {
            index,
            fraction: actual,
            start_angle: start,
            end_angle: end,
            polygon,
        });
    }
    segments
}

/// A nearest sample hit in pixel space for crosshair and tooltip placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearestHit {
    /// Index into the caller's point slice, preserving gaps from skipped non-finite values.
    pub index: usize,
    /// The matched input sample.
    pub sample: SeriesPoint,
    /// Scaled sample position in DIPs.
    pub pixel: Point,
    /// Euclidean pixel distance from the cursor, in DIPs.
    pub distance: f64,
}

/// Finds the nearest scaled sample to a cursor inside a tolerance radius.
///
/// `x_domain` and `y_domain` must match the domains used to draw the series. Non-finite
/// samples are skipped, ties pick the lower index, and `tolerance` is in DIPs (negative,
/// NaN or infinite tolerance collapses to zero, matching only an exact hit). Returns `None`
/// for an invalid cursor, no finite samples, or a nearest sample outside the tolerance.
pub fn nearest_point(
    points: &[SeriesPoint],
    x_domain: Domain,
    y_domain: Domain,
    plot: Rect,
    cursor: Point,
    tolerance: f64,
) -> Option<NearestHit> {
    if !cursor.is_finite() {
        return None;
    }
    let cursor = cursor.sanitized();
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.0
    };
    let plot = plot.sanitized();
    let mut best: Option<NearestHit> = None;

    for (index, sample) in points.iter().enumerate() {
        if !sample.value.is_finite() {
            continue;
        }
        let pixel = Point::new(
            scale_x(x_domain, plot, sample.at as f64),
            scale_y(y_domain, plot, sample.value),
        );
        let distance = pixel.distance_to(cursor);
        let replace = match best {
            None => true,
            Some(hit) => distance < hit.distance,
        };
        if replace {
            best = Some(NearestHit {
                index,
                sample: *sample,
                pixel,
                distance,
            });
        }
    }

    match best {
        Some(hit) if hit.distance <= tolerance => Some(hit),
        _ => None,
    }
}

/// Finds the sample nearest to a cursor's horizontal pixel position.
///
/// Useful for a vertical crosshair when only X drives the highlighted sample. Non-finite
/// samples and pixels are ignored, ties pick the lower index, and the same domain and plot
/// used for drawing must be supplied.
pub fn nearest_x_index(
    points: &[SeriesPoint],
    x_domain: Domain,
    plot: Rect,
    cursor_x: f64,
) -> Option<usize> {
    if !cursor_x.is_finite() {
        return None;
    }
    let plot = plot.sanitized();
    let mut best: Option<(usize, f64)> = None;
    for (index, sample) in points.iter().enumerate() {
        if !sample.value.is_finite() {
            continue;
        }
        let x = scale_x(x_domain, plot, sample.at as f64);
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

/// UI state selected for a series before the renderer chooses an empty or unavailable view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartState {
    /// Provenance is unavailable; the caller should show the unavailable state.
    Unavailable,
    /// Provenance is usable but no finite sample exists; the caller should show empty state.
    Empty,
    /// At least one finite sample can be drawn.
    Ready,
}

impl ChartState {
    /// True only when the series has drawable finite samples.
    pub fn is_ready(self) -> bool {
        matches!(self, ChartState::Ready)
    }
}

/// Classifies a series for chart presentation from provenance and finite sample presence.
///
/// Unavailable provenance takes precedence even if stray points were attached. Any other
/// provenance with at least one finite value is ready, including preview and estimate data;
/// no provenance wording is rendered here.
pub fn classify_series(series: &Series) -> ChartState {
    if matches!(series.provenance, Provenance::Unavailable) {
        ChartState::Unavailable
    } else if series.points.iter().any(|point| point.value.is_finite()) {
        ChartState::Ready
    } else {
        ChartState::Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{MetricId, MetricUnit};

    fn approx(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn approx_within(actual: f64, expected: f64, epsilon: f64) {
        assert!(
            (actual - expected).abs() <= epsilon,
            "expected {expected} +/- {epsilon}, got {actual}"
        );
    }

    fn build_series(values: &[(i64, f64)], provenance: Provenance) -> Series {
        let points = values
            .iter()
            .map(|&(at, value)| SeriesPoint { at, value })
            .collect();
        Series::new(
            MetricId("test.metric"),
            MetricUnit::Count,
            provenance,
            points,
        )
    }

    #[test]
    fn geometry_sanitizes_bad_input_and_clamps_points() {
        let bad = Point::new(f64::NAN, f64::INFINITY);
        assert!(bad.is_finite());
        assert_eq!(bad, Point { x: 0.0, y: 0.0 });
        approx(Point::new(0.0, 0.0).distance_to(Point::new(3.0, 4.0)), 5.0);

        let rect = Rect::new(10.0, 20.0, 100.0, 50.0);
        approx(rect.left(), 10.0);
        approx(rect.top(), 20.0);
        approx(rect.right(), 110.0);
        approx(rect.bottom(), 70.0);
        let center = rect.center();
        approx(center.x, 60.0);
        approx(center.y, 45.0);
        assert!(rect.contains(Point { x: 10.0, y: 70.0 }));
        assert!(!rect.contains(Point { x: 9.999, y: 45.0 }));

        let clamped = rect.clamp_point(Point { x: -5.0, y: 200.0 });
        approx(clamped.x, 10.0);
        approx(clamped.y, 70.0);
        let fallback = rect.clamp_point(Point {
            x: f64::NAN,
            y: f64::INFINITY,
        });
        approx(fallback.x, 60.0);
        approx(fallback.y, 45.0);

        let reversed = Rect::from_ltrb(110.0, 70.0, 10.0, 20.0);
        assert_eq!(reversed, rect);
        let broken = Rect::new(f64::NAN, f64::INFINITY, -10.0, f64::NAN);
        assert_eq!(
            broken,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0
            }
        );
        assert!(broken.is_empty());
        assert!(broken.right().is_finite());
        assert!(broken.bottom().is_finite());
    }

    #[test]
    fn domains_handle_empty_degenerate_padding_and_containment() {
        let empty = Domain::empty();
        assert!(empty.is_empty());
        assert!(!empty.is_valid());
        assert_eq!(empty.span(), 0.0);
        assert!(Domain::new(f64::NAN, 1.0).is_empty());
        assert!(Domain::new(0.0, f64::INFINITY).is_empty());
        assert!(Domain::new(5.0, 4.0).is_empty());
        assert!(Domain::new(5.0, 5.0).is_valid());
        assert!(Domain::new(5.0, 5.0).is_degenerate());

        let domain = Domain::new(-10.0, 10.0);
        approx(domain.span(), 20.0);
        assert!(domain.contains(-10.0));
        assert!(domain.contains(10.0));
        assert!(!domain.contains(10.01));
        assert!(!domain.contains(f64::NAN));

        let padded = Domain::new(0.0, 100.0).padded(0.1);
        approx(padded.min, -10.0);
        approx(padded.max, 110.0);
        assert_eq!(
            Domain::new(0.0, 100.0).padded(f64::NAN),
            Domain::new(0.0, 100.0)
        );
        assert!(empty.padded(0.1).is_empty());

        let zero_span = Domain::new(5.0, 5.0).padded(0.1);
        approx(zero_span.min, 4.5);
        approx(zero_span.max, 5.5);
        let zero = Domain::new(0.0, 0.0).padded(0.1);
        approx(zero.min, -1.0);
        approx(zero.max, 1.0);
    }

    #[test]
    fn nice_ticks_cover_typical_negative_tiny_and_huge_ranges() {
        let typical = nice_domain(Domain::new(0.0, 100.0), DEFAULT_TICK_TARGET);
        approx(typical.min, 0.0);
        approx(typical.max, 100.0);
        let ticks = nice_ticks(Domain::new(0.0, 100.0), DEFAULT_TICK_TARGET);
        assert_eq!(ticks.len(), 6);
        for (index, tick) in ticks.iter().enumerate() {
            approx(*tick, index as f64 * 20.0);
        }

        let negative_ticks = nice_ticks(Domain::new(-50.0, 50.0), DEFAULT_TICK_TARGET);
        assert!(negative_ticks.len() >= 4 && negative_ticks.len() <= 8);
        assert!(negative_ticks.iter().any(|value| value.abs() < 1e-9));
        assert!(*negative_ticks.first().unwrap() <= -50.0);
        assert!(*negative_ticks.last().unwrap() >= 50.0);
        assert!(negative_ticks.windows(2).all(|pair| pair[1] > pair[0]));

        let zero_span = nice_domain(Domain::new(0.0, 0.0), DEFAULT_TICK_TARGET);
        assert!(!zero_span.is_empty());
        assert!(zero_span.min < 0.0 && zero_span.max > 0.0);
        let zero_ticks = nice_ticks(Domain::new(0.0, 0.0), DEFAULT_TICK_TARGET);
        assert!(zero_ticks.len() >= 4);
        assert!(zero_ticks.iter().all(|value| value.is_finite()));
        assert!(zero_ticks.iter().any(|value| value.abs() < 1e-12));

        let centered = nice_domain(Domain::new(5.0, 5.0), DEFAULT_TICK_TARGET);
        assert!(centered.min <= 5.0 && centered.max >= 5.0);
        assert!(centered.min.is_finite() && centered.max.is_finite());

        let tiny = nice_ticks(Domain::new(0.0, 0.0001), DEFAULT_TICK_TARGET);
        assert!(tiny.len() >= 4 && tiny.len() <= 8);
        assert!(tiny.iter().all(|value| value.is_finite()));
        assert!(tiny.windows(2).all(|pair| pair[1] > pair[0]));
        approx_within(*tiny.first().unwrap(), 0.0, 1e-15);
        assert!(*tiny.last().unwrap() >= 0.0001 * (1.0 - 1e-9));

        let huge = nice_ticks(Domain::new(0.0, 1.0e300), DEFAULT_TICK_TARGET);
        assert!(huge.len() >= 4 && huge.len() <= 8);
        assert!(huge.iter().all(|value| value.is_finite()));
        assert!(huge.windows(2).all(|pair| pair[1] > pair[0]));
        assert!(*huge.first().unwrap() <= 1.0);
        let huge_last = *huge.last().unwrap();
        assert!(huge_last >= 1.0e300 * (1.0 - 1e-9));
        assert!(huge_last <= 1.5e300);

        assert!(nice_ticks(Domain::empty(), DEFAULT_TICK_TARGET).is_empty());
        assert!(nice_domain(Domain::empty(), 0).is_empty());
        let single = nice_ticks(Domain::new(0.0, 100.0), 0);
        assert_eq!(single.len(), 2);
        approx(single[0], 0.0);
        approx(single[1], 100.0);
    }

    #[test]
    fn scales_are_linear_inverted_clamped_and_guard_zero_span() {
        let plot = Rect::new(10.0, 20.0, 100.0, 50.0);
        let domain = Domain::new(0.0, 100.0);
        approx(scale_x(domain, plot, 0.0), 10.0);
        approx(scale_x(domain, plot, 50.0), 60.0);
        approx(scale_x(domain, plot, 100.0), 110.0);
        approx(scale_x(domain, plot, -20.0), 10.0);
        approx(scale_x(domain, plot, 120.0), 110.0);

        approx(scale_y(domain, plot, 0.0), 70.0);
        approx(scale_y(domain, plot, 50.0), 45.0);
        approx(scale_y(domain, plot, 100.0), 20.0);
        approx(scale_y(domain, plot, -10.0), 70.0);
        approx(scale_y(domain, plot, 110.0), 20.0);

        approx(unscale_x(domain, plot, 60.0), 50.0);
        approx(unscale_y(domain, plot, 45.0), 50.0);
        approx(unscale_y(domain, plot, 70.0), 0.0);
        approx(unscale_y(domain, plot, 20.0), 100.0);
        approx(unscale_x(domain, plot, -100.0), 0.0);
        approx(unscale_x(domain, plot, 500.0), 100.0);

        let zero_span = Domain::new(5.0, 5.0);
        approx(scale_x(zero_span, plot, 100.0), 60.0);
        approx(scale_y(zero_span, plot, 100.0), 45.0);
        approx(unscale_x(zero_span, plot, 0.0), 5.0);
        approx(unscale_y(zero_span, plot, 0.0), 5.0);

        approx(scale_x(Domain::empty(), plot, 1.0), 60.0);
        approx(scale_y(Domain::empty(), plot, 1.0), 45.0);
        approx(unscale_x(Domain::empty(), plot, 50.0), 0.0);
        approx(unscale_y(Domain::empty(), plot, 50.0), 0.0);
        approx(scale_x(domain, plot, f64::NAN), 60.0);
        approx(unscale_x(domain, plot, f64::NAN), 50.0);

        let flat = Rect::new(10.0, 20.0, 0.0, 0.0);
        assert!(scale_x(domain, flat, 50.0).is_finite());
        assert!(scale_y(domain, flat, 50.0).is_finite());
        approx(unscale_x(domain, flat, 10.0), 50.0);
        approx(unscale_y(domain, flat, 20.0), 50.0);
    }

    #[test]
    fn time_helpers_use_range_durations_and_finite_samples() {
        assert_eq!(range_duration_seconds(Range::Live), None);
        assert_eq!(range_duration_seconds(Range::Lifetime), None);
        assert_eq!(range_duration_seconds(Range::Day), Some(86_400));
        assert_eq!(range_duration_seconds(Range::Week), Some(604_800));
        assert_eq!(range_duration_seconds(Range::Month), Some(2_592_000));

        let points = [
            SeriesPoint { at: 30, value: 2.0 },
            SeriesPoint { at: 10, value: 1.0 },
            SeriesPoint {
                at: 20,
                value: f64::NAN,
            },
        ];
        let domain = time_domain(&points);
        approx(domain.min, 10.0);
        approx(domain.max, 30.0);
        let single = time_domain(&[SeriesPoint { at: 5, value: 1.0 }]);
        assert!(single.is_valid());
        assert!(single.is_degenerate());
        approx(single.min, 5.0);
        assert!(time_domain(&[]).is_empty());
        assert!(time_domain(&[SeriesPoint {
            at: 1,
            value: f64::NAN
        }])
        .is_empty());
    }

    #[test]
    fn downsample_preserves_extrema_endpoints_and_is_deterministic() {
        let mut points = Vec::new();
        for at in 0..1000_i64 {
            let value = ((at * 37) % 101) as f64;
            points.push(SeriesPoint { at, value });
        }
        points[500].value = 10_000.0;
        points[700].value = -10_000.0;

        let first = downsample(&points, 20);
        let second = downsample(&points, 20);
        assert_eq!(first, second);
        assert!(first.len() <= 20);
        assert_eq!(first[0], points[0]);
        assert_eq!(*first.last().unwrap(), *points.last().unwrap());
        assert!(first.iter().any(|p| p.at == 500 && p.value == 10_000.0));
        assert!(first.iter().any(|p| p.at == 700 && p.value == -10_000.0));
        assert!(first.windows(2).all(|pair| pair[0].at <= pair[1].at));

        let few: Vec<SeriesPoint> = (0..5)
            .map(|at| SeriesPoint {
                at,
                value: at as f64,
            })
            .collect();
        assert_eq!(downsample(&few, 10), few);
        assert_eq!(downsample(&few, 2), vec![few[0], few[4]]);
        assert_eq!(downsample(&few, 1), vec![few[0]]);
        assert!(downsample(&[], 10).is_empty());
        assert!(downsample(&few, 0).is_empty());

        let one = [SeriesPoint { at: 7, value: 3.0 }];
        assert_eq!(downsample(&one, 10), one);
        assert_eq!(downsample(&one, 1), one);

        let three = downsample(
            &[
                SeriesPoint { at: 0, value: 0.0 },
                SeriesPoint {
                    at: 1,
                    value: 100.0,
                },
                SeriesPoint {
                    at: 2,
                    value: -50.0,
                },
                SeriesPoint { at: 3, value: 10.0 },
            ],
            3,
        );
        assert_eq!(three.len(), 3);
        assert_eq!(three[0], SeriesPoint { at: 0, value: 0.0 });
        assert_eq!(
            three[1],
            SeriesPoint {
                at: 1,
                value: 100.0
            }
        );
        assert_eq!(three[2], SeriesPoint { at: 3, value: 10.0 });
    }

    #[test]
    fn downsample_handles_duplicates_nonfinite_and_series_wrapper() {
        let points = [
            SeriesPoint { at: 2, value: 2.0 },
            SeriesPoint { at: 1, value: 1.0 },
            SeriesPoint { at: 2, value: 3.0 },
            SeriesPoint {
                at: 3,
                value: f64::NAN,
            },
            SeriesPoint { at: 4, value: 4.0 },
        ];
        let result = downsample(&points, 10);
        assert_eq!(
            result,
            vec![
                SeriesPoint { at: 1, value: 1.0 },
                SeriesPoint { at: 2, value: 2.0 },
                SeriesPoint { at: 2, value: 3.0 },
                SeriesPoint { at: 4, value: 4.0 },
            ]
        );
        assert!(downsample(
            &[SeriesPoint {
                at: 1,
                value: f64::NAN
            }],
            5
        )
        .is_empty());

        let series = build_series(&[(0, 1.0), (1, 2.0), (2, 3.0)], Provenance::Live);
        assert_eq!(downsample_series(&series, 2).len(), 2);
    }

    #[test]
    fn extents_alignment_stacking_and_area_polygon_are_consistent() {
        assert_eq!(points_extent(&[]), None);
        assert_eq!(
            points_extent(&[
                SeriesPoint {
                    at: 0,
                    value: f64::NAN
                },
                SeriesPoint {
                    at: 1,
                    value: f64::INFINITY
                },
            ]),
            None
        );
        let extent = points_extent(&[
            SeriesPoint { at: 0, value: -2.0 },
            SeriesPoint { at: 1, value: 5.0 },
            SeriesPoint {
                at: 2,
                value: f64::NAN,
            },
        ])
        .unwrap();
        approx(extent.min, -2.0);
        approx(extent.max, 5.0);

        let s1 = build_series(&[(1, 10.0), (2, 20.0), (3, 30.0)], Provenance::Live);
        let s2 = build_series(&[(2, 5.0), (4, 7.0)], Provenance::History);
        assert_eq!(series_extent(&s1), Some(Domain::new(10.0, 30.0)));
        let overlap = overlap_extent(&[s1.clone(), s2.clone()]).unwrap();
        approx(overlap.min, 5.0);
        approx(overlap.max, 30.0);
        let negative = build_series(&[(1, -10.0)], Provenance::Live);
        let negative_overlap = overlap_extent(&[s2.clone(), negative]).unwrap();
        approx(negative_overlap.min, -10.0);
        approx(negative_overlap.max, 7.0);
        assert_eq!(overlap_extent(&[]), None);
        let empty_series = build_series(&[], Provenance::Live);
        assert_eq!(overlap_extent(&[empty_series.clone()]), None);

        let aligned = align_series(&[s1.clone(), s2.clone()]);
        assert_eq!(aligned.timestamps, vec![1, 2, 3, 4]);
        assert_eq!(
            aligned.values,
            vec![
                vec![Some(10.0), Some(20.0), Some(30.0), None],
                vec![None, Some(5.0), None, Some(7.0)],
            ]
        );
        assert!(!aligned.is_empty());
        assert!(align_series(&[empty_series]).is_empty());

        let duplicate = build_series(&[(1, 0.0), (1, 1.0)], Provenance::Live);
        let duplicate_aligned = align_series(&[duplicate]);
        assert_eq!(duplicate_aligned.timestamps, vec![1]);
        assert_eq!(duplicate_aligned.values, vec![vec![Some(1.0)]]);

        let a = build_series(&[(1, 10.0), (2, -4.0)], Provenance::Live);
        let b = build_series(&[(1, 5.0), (2, 3.0)], Provenance::Live);
        let samples = stacked_samples(&[a.clone(), b.clone()]);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].at, 1);
        approx(samples[0].positive, 15.0);
        approx(samples[0].negative, 0.0);
        assert_eq!(samples[1].at, 2);
        approx(samples[1].positive, 3.0);
        approx(samples[1].negative, -4.0);

        let stacked = stacked_extent(&[a, b]).unwrap();
        approx(stacked.min, -4.0);
        approx(stacked.max, 15.0);

        let all_negative = stacked_extent(&[
            build_series(&[(1, -2.0)], Provenance::Live),
            build_series(&[(1, -3.0)], Provenance::Live),
        ])
        .unwrap();
        approx(all_negative.min, -5.0);
        approx(all_negative.max, 0.0);
        let all_positive = stacked_extent(&[
            build_series(&[(1, 3.0)], Provenance::Live),
            build_series(&[(1, 4.0)], Provenance::Live),
        ])
        .unwrap();
        approx(all_positive.min, 0.0);
        approx(all_positive.max, 7.0);
        let all_zero = stacked_extent(&[build_series(&[(1, 0.0)], Provenance::Live)]).unwrap();
        approx(all_zero.min, 0.0);
        approx(all_zero.max, 0.0);
        assert_eq!(stacked_extent(&[]), None);

        let plot = Rect::new(0.0, 0.0, 100.0, 100.0);
        let polygon = area_polygon(
            &[
                SeriesPoint { at: 0, value: 0.0 },
                SeriesPoint { at: 1, value: 10.0 },
                SeriesPoint { at: 2, value: 5.0 },
                SeriesPoint {
                    at: 3,
                    value: f64::NAN,
                },
            ],
            Domain::new(0.0, 2.0),
            Domain::new(0.0, 10.0),
            plot,
            0.0,
        );
        assert_eq!(
            polygon,
            vec![
                Point { x: 0.0, y: 100.0 },
                Point { x: 0.0, y: 100.0 },
                Point { x: 50.0, y: 0.0 },
                Point { x: 100.0, y: 50.0 },
                Point { x: 100.0, y: 100.0 },
            ]
        );
        assert!(polygon.iter().all(|point| point.is_finite()));
        assert!(
            area_polygon(&[], Domain::new(0.0, 1.0), Domain::new(0.0, 1.0), plot, 0.0).is_empty()
        );
        assert!(area_polygon(
            &[SeriesPoint { at: 0, value: 1.0 }],
            Domain::new(0.0, 1.0),
            Domain::new(0.0, 1.0),
            Rect::new(0.0, 0.0, 0.0, 10.0),
            0.0,
        )
        .is_empty());
    }

    #[test]
    fn grouped_bars_share_equal_slots_without_overlap_and_respect_zero() {
        let plot = Rect::new(0.0, 0.0, 300.0, 100.0);
        let domain = Domain::new(-5.0, 10.0);
        let s1 = [5.0, -5.0, 10.0, f64::NAN];
        let s2 = [2.0, 0.0, 4.0, 8.0];
        let bars = grouped_bars(plot, domain, &[&s1, &s2], 0.2, 4.0);
        assert_eq!(bars.len(), 7);
        let zero_y = scale_y(domain, plot, 0.0);
        for bar in &bars {
            assert!(bar.rect.left() >= -1e-9 && bar.rect.right() <= 300.0 + 1e-9);
            assert!(bar.rect.top() >= -1e-9 && bar.rect.bottom() <= 100.0 + 1e-9);
            assert!(bar.rect.width > 0.0);
            assert!(bar.rect.height >= 0.0);
            assert!(bar.rect.left().is_finite() && bar.rect.bottom().is_finite());
        }

        let first = bars
            .iter()
            .find(|bar| bar.series == 0 && bar.category == 0)
            .unwrap();
        let second = bars
            .iter()
            .find(|bar| bar.series == 1 && bar.category == 0)
            .unwrap();
        approx(first.rect.x, 30.5);
        approx(first.rect.width, MAX_BAR_WIDTH);
        approx(second.rect.x, 39.5);
        approx(second.rect.width, MAX_BAR_WIDTH);
        // The capped pair stays centered in the category slot.
        approx((first.rect.left() + second.rect.right()) * 0.5, 37.5);
        approx(first.rect.bottom(), zero_y);
        assert!(first.rect.top() < zero_y);

        let negative = bars
            .iter()
            .find(|bar| bar.series == 0 && bar.category == 1)
            .unwrap();
        approx(negative.rect.top(), zero_y);
        assert!(negative.rect.bottom() > zero_y);
        let zero = bars
            .iter()
            .find(|bar| bar.series == 1 && bar.category == 1)
            .unwrap();
        approx(zero.rect.top(), zero_y);
        approx(zero.rect.bottom(), zero_y);
        approx(zero.rect.height, 0.0);

        let mut groups: Vec<Vec<Rect>> = Vec::new();
        for category in 0..4 {
            let mut rects: Vec<Rect> = bars
                .iter()
                .filter(|bar| bar.category == category)
                .map(|bar| bar.rect)
                .collect();
            rects.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
            for pair in rects.windows(2) {
                assert!(pair[0].right() <= pair[1].left() + 1e-9);
            }
            groups.push(rects);
        }
        let max_first = groups[0].iter().map(|r| r.right()).fold(0.0_f64, f64::max);
        let min_second = groups[1].iter().map(|r| r.left()).fold(f64::MAX, f64::min);
        assert!(max_first <= min_second + 1e-9);

        let wide_gap = grouped_bars(plot, domain, &[&s1, &s2], 0.2, 10_000.0);
        assert_eq!(wide_gap.len(), 7);
        for category in 0..4 {
            let mut rects: Vec<Rect> = wide_gap
                .iter()
                .filter(|bar| bar.category == category)
                .map(|bar| bar.rect)
                .collect();
            rects.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
            for pair in rects.windows(2) {
                assert!(pair[0].right() <= pair[1].left() + 1e-9);
            }
        }
        assert!(grouped_bars(plot, Domain::empty(), &[&s1], 0.2, 4.0).is_empty());
        assert!(grouped_bars(Rect::new(0.0, 0.0, 0.0, 100.0), domain, &[&s1], 0.2, 4.0).is_empty());
        assert!(grouped_bars(plot, domain, &[], 0.2, 4.0).is_empty());
    }

    #[test]
    fn stacked_bars_split_positive_and_negative_and_skip_bad_values() {
        let plot = Rect::new(0.0, 0.0, 300.0, 100.0);
        let domain = Domain::new(-5.0, 10.0);
        let s0 = [3.0, -2.0];
        let s1 = [4.0, -1.0];
        let s2 = [2.0, -2.0];
        let s3 = [f64::NAN, f64::INFINITY];
        let bars = stacked_bars(plot, domain, &[&s0, &s1, &s2, &s3], 0.2);
        assert_eq!(bars.len(), 6);
        let zero_y = scale_y(domain, plot, 0.0);
        let y = |value: f64| scale_y(domain, plot, value);
        for bar in &bars {
            assert!(bar.rect.left() >= -1e-9 && bar.rect.right() <= 300.0 + 1e-9);
            assert!(bar.rect.top() >= -1e-9 && bar.rect.bottom() <= 100.0 + 1e-9);
            approx(bar.rect.width, MAX_BAR_WIDTH);
        }

        approx(bars[0].rect.x, 72.5);
        approx(bars[0].rect.top(), y(3.0));
        approx(bars[0].rect.bottom(), zero_y);
        approx(bars[1].rect.top(), y(7.0));
        approx(bars[1].rect.bottom(), y(3.0));
        approx(bars[2].rect.top(), y(9.0));
        approx(bars[2].rect.bottom(), y(7.0));

        approx(bars[3].rect.x, 222.5);
        approx(bars[3].rect.top(), zero_y);
        approx(bars[3].rect.bottom(), y(-2.0));
        approx(bars[4].rect.top(), y(-2.0));
        approx(bars[4].rect.bottom(), y(-3.0));
        approx(bars[5].rect.top(), y(-3.0));
        approx(bars[5].rect.bottom(), y(-5.0));

        assert!(stacked_bars(plot, Domain::empty(), &[&s0], 0.2).is_empty());
        assert!(stacked_bars(Rect::new(0.0, 0.0, 10.0, 0.0), domain, &[&s0], 0.2).is_empty());
        assert!(stacked_bars(plot, domain, &[], 0.2).is_empty());
    }

    #[test]
    fn bar_columns_are_capped_and_centered_inside_slots() {
        let plot = Rect::new(0.0, 0.0, 300.0, 100.0);
        let domain = Domain::new(0.0, 10.0);
        let single = [4.0];

        // One live sample must not fill the plot: the column stays at the cap and centered.
        let grouped = grouped_bars(plot, domain, &[&single], 0.2, 4.0);
        assert_eq!(grouped.len(), 1);
        approx(grouped[0].rect.width, MAX_BAR_WIDTH);
        approx(grouped[0].rect.center().x, plot.center().x);
        let stacked = stacked_bars(plot, domain, &[&single], 0.2);
        assert_eq!(stacked.len(), 1);
        approx(stacked[0].rect.width, MAX_BAR_WIDTH);
        approx(stacked[0].rect.center().x, plot.center().x);

        // Two series keep the gap between capped columns and stay centered as a group.
        let first = [4.0];
        let second = [6.0];
        let pair = grouped_bars(plot, domain, &[&first, &second], 0.2, 4.0);
        assert_eq!(pair.len(), 2);
        approx(pair[0].rect.width, MAX_BAR_WIDTH);
        approx(pair[1].rect.width, MAX_BAR_WIDTH);
        approx(pair[1].rect.left() - pair[0].rect.right(), 4.0);
        approx(
            (pair[0].rect.left() + pair[1].rect.right()) * 0.5,
            plot.center().x,
        );

        // Narrow slots shrink the column below the cap and still center it in the slot.
        let many = [5.0_f64; 60];
        let slot_width = plot.width / 60.0;
        let dense = grouped_bars(plot, domain, &[&many], 0.2, 4.0);
        assert_eq!(dense.len(), 60);
        for (index, bar) in dense.iter().enumerate() {
            approx(bar.rect.width, slot_width * 0.8);
            assert!(bar.rect.width < MAX_BAR_WIDTH);
            approx(bar.rect.center().x, (index as f64 + 0.5) * slot_width);
            assert!(bar.rect.left() >= -1e-9 && bar.rect.right() <= plot.right() + 1e-9);
        }
        let dense_stack = stacked_bars(plot, domain, &[&many], 0.2);
        assert_eq!(dense_stack.len(), 60);
        for (index, bar) in dense_stack.iter().enumerate() {
            approx(bar.rect.width, slot_width * 0.8);
            approx(bar.rect.center().x, (index as f64 + 0.5) * slot_width);
            assert!(bar.rect.left() >= -1e-9 && bar.rect.right() <= plot.right() + 1e-9);
        }

        // A group that cannot fit the cap keeps every series inside its own slot.
        let narrow = Rect::new(0.0, 0.0, 30.0, 100.0);
        let values = [1.0, 2.0, 3.0];
        let narrow_group = grouped_bars(narrow, domain, &[&values, &values, &values], 0.2, 4.0);
        assert_eq!(narrow_group.len(), 9);
        for bar in &narrow_group {
            assert!(bar.rect.width > 0.0);
            assert!(bar.rect.width < MAX_BAR_WIDTH);
            assert!(bar.rect.left() >= -1e-9 && bar.rect.right() <= narrow.right() + 1e-9);
        }
    }

    #[test]
    fn dense_bars_stay_positive_and_centered_without_vanishing() {
        assert!(MAX_BAR_WIDTH >= 4.0 && MAX_BAR_WIDTH <= 5.0);
        let plot = Rect::new(0.0, 0.0, 240.0, 100.0);
        let domain = Domain::new(0.0, 10.0);
        // More categories than pixels: each slot is sub-pixel but every bar stays positive
        // and centered in its slot instead of disappearing.
        let many = [5.0_f64; 480];
        let grouped = grouped_bars(plot, domain, &[&many], 0.2, 4.0);
        assert_eq!(grouped.len(), many.len());
        let slot_width = plot.width / many.len() as f64;
        for (index, bar) in grouped.iter().enumerate() {
            assert!(bar.rect.width > 0.0);
            assert!(bar.rect.width.is_finite());
            approx(bar.rect.width, slot_width * 0.8);
            approx(bar.rect.center().x, (index as f64 + 0.5) * slot_width);
        }
        let stacked = stacked_bars(plot, domain, &[&many], 0.2);
        assert_eq!(stacked.len(), many.len());
        for bar in &stacked {
            assert!(bar.rect.width > 0.0);
            assert!(bar.rect.width.is_finite());
            approx(bar.rect.width, slot_width * 0.8);
        }
    }

    #[test]
    fn sparkline_scales_points_into_plot_and_respects_budget() {
        let points: Vec<SeriesPoint> = (0..10)
            .map(|index| SeriesPoint {
                at: index * 10,
                value: index as f64,
            })
            .collect();
        let plot = Rect::new(0.0, 0.0, 100.0, 50.0);
        let spark = sparkline_points(&points, plot, 5);
        assert!(spark.len() <= 5);
        assert!(spark.len() >= 2);
        assert!(spark.iter().all(|point| point.is_finite()));
        assert!(spark.iter().all(|point| plot.contains(*point)));
        approx(spark[0].x, 0.0);
        approx(spark[0].y, 50.0);
        approx(spark.last().unwrap().x, 100.0);
        approx(spark.last().unwrap().y, 0.0);

        assert!(sparkline_points(&[], plot, 5).is_empty());
        assert!(sparkline_points(&points, plot, 0).is_empty());
        assert!(sparkline_points(
            &[SeriesPoint {
                at: 0,
                value: f64::NAN
            }],
            plot,
            5
        )
        .is_empty());
        assert!(sparkline_points(&points, Rect::new(0.0, 0.0, 100.0, 0.0), 5).is_empty());
    }

    #[test]
    fn arcs_follow_screen_angles_and_clamp_invalid_input() {
        let center = Point::new(10.0, 20.0);
        let top = arc_point(center, 10.0, TOP_ANGLE);
        approx(top.x, 10.0);
        approx(top.y, 10.0);
        let right = arc_point(center, 10.0, 0.0);
        approx(right.x, 20.0);
        approx(right.y, 20.0);
        let bottom = arc_point(center, 10.0, std::f64::consts::FRAC_PI_2);
        approx(bottom.x, 10.0);
        approx(bottom.y, 30.0);
        let bad_center = Point {
            x: f64::NAN,
            y: f64::INFINITY,
        };
        let bad = arc_point(bad_center, f64::NAN, f64::NAN);
        assert!(bad.is_finite());
        assert_eq!(bad, Point { x: 0.0, y: 0.0 });

        approx(clamp_fraction(f64::NAN), 0.0);
        approx(clamp_fraction(-2.0), 0.0);
        approx(clamp_fraction(2.0), 1.0);
        approx(clamp_fraction(0.25), 0.25);

        let (start, end) = arc_angles(TOP_ANGLE, 0.25);
        approx(start, TOP_ANGLE);
        approx_within(end, 0.0, 1e-12);
        let (start, end) = sweep_angles(0.0, std::f64::consts::PI, 0.5);
        approx(start, 0.0);
        approx(end, std::f64::consts::FRAC_PI_2);
        let (start, end) = sweep_angles(f64::NAN, f64::INFINITY, 2.0);
        approx(start, 0.0);
        approx(end, 0.0);
        let (start, end) = arc_angles(TOP_ANGLE, 0.0);
        approx(start, TOP_ANGLE);
        approx(end, TOP_ANGLE);

        let polygon = ring_arc_polygon(center, 10.0, 5.0, 0.0, std::f64::consts::FRAC_PI_2, 2);
        assert_eq!(polygon.len(), 6);
        approx(polygon[0].x, 20.0);
        approx(polygon[0].y, 20.0);
        approx(polygon[2].x, 10.0);
        approx(polygon[2].y, 30.0);
        approx(polygon[3].x, 10.0);
        approx(polygon[3].y, 25.0);
        approx(polygon[5].x, 15.0);
        approx(polygon[5].y, 20.0);
        assert!(polygon.iter().all(|point| point.is_finite()));

        assert!(ring_arc_polygon(center, 10.0, 5.0, 1.0, 1.0, 8).is_empty());
        assert!(ring_arc_polygon(center, 0.0, 0.0, 0.0, 1.0, 8).is_empty());
        assert!(ring_arc_polygon(center, f64::NAN, 5.0, 0.0, 1.0, 8).is_empty());
        let bad_center = Point {
            x: f64::NAN,
            y: 0.0,
        };
        assert!(ring_arc_polygon(bad_center, 10.0, 5.0, 0.0, 1.0, 8).is_empty());

        let clamped_steps = ring_arc_polygon(center, 10.0, 5.0, 0.0, 1.0, 0);
        assert_eq!(clamped_steps.len(), 6);
        let clamped_inner = ring_arc_polygon(center, 10.0, 20.0, 0.0, 1.0, 4);
        assert_eq!(clamped_inner.len(), 10);
        assert!(clamped_inner
            .iter()
            .all(|point| point.distance_to(center) <= 10.0 + 1e-9));
    }

    #[test]
    fn donut_segments_close_the_circle_and_handle_bad_fractions() {
        let center = Point::new(50.0, 50.0);
        let fractions = [0.2, 0.3, 0.5];
        let segments = donut_segments(center, 20.0, 10.0, TOP_ANGLE, &fractions, 64);
        assert_eq!(segments.len(), 3);
        let mut total_fraction = 0.0_f64;
        for (position, segment) in segments.iter().enumerate() {
            assert_eq!(segment.index, position);
            assert!(segment.fraction > 0.0);
            assert!(!segment.polygon.is_empty());
            assert!(segment.polygon.iter().all(|point| point.is_finite()));
            total_fraction += segment.fraction;
            if position > 0 {
                approx_within(segment.start_angle, segments[position - 1].end_angle, 1e-12);
            }
        }
        approx(total_fraction, 1.0);
        approx(segments[0].start_angle, TOP_ANGLE);
        approx(segments[0].fraction, 0.2);
        approx(segments[1].fraction, 0.3);
        approx(segments[2].fraction, 0.5);
        approx_within(segments[2].end_angle, TOP_ANGLE + TAU, 1e-12);

        let normalized = donut_segments(center, 20.0, 10.0, TOP_ANGLE, &[0.1, 0.2], 64);
        assert_eq!(normalized.len(), 2);
        approx(normalized[0].fraction, 1.0 / 3.0);
        approx(normalized[1].fraction, 2.0 / 3.0);
        approx_within(normalized[1].end_angle, TOP_ANGLE + TAU, 1e-12);

        let filtered = donut_segments(
            center,
            20.0,
            10.0,
            TOP_ANGLE,
            &[f64::NAN, 0.0, -0.5, 0.5, 0.5],
            64,
        );
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].index, 3);
        assert_eq!(filtered[1].index, 4);
        approx(filtered[0].fraction, 0.5);
        approx(filtered[1].fraction, 0.5);
        approx_within(filtered[1].end_angle, TOP_ANGLE + TAU, 1e-12);

        assert!(donut_segments(center, 20.0, 10.0, TOP_ANGLE, &[], 64).is_empty());
        assert!(donut_segments(center, 20.0, 10.0, TOP_ANGLE, &[0.0, f64::NAN], 64).is_empty());
        assert!(donut_segments(center, 0.0, 0.0, TOP_ANGLE, &[1.0], 64).is_empty());
        let bad_center = Point {
            x: f64::NAN,
            y: 0.0,
        };
        assert!(donut_segments(bad_center, 20.0, 10.0, TOP_ANGLE, &[1.0], 64).is_empty());
    }

    #[test]
    fn nearest_lookup_respects_tolerance_ties_and_missing_values() {
        let plot = Rect::new(0.0, 0.0, 100.0, 100.0);
        let x_domain = Domain::new(0.0, 2.0);
        let y_domain = Domain::new(0.0, 10.0);
        let points = [
            SeriesPoint { at: 0, value: 0.0 },
            SeriesPoint { at: 1, value: 5.0 },
            SeriesPoint { at: 2, value: 10.0 },
        ];
        let hit = nearest_point(
            &points,
            x_domain,
            y_domain,
            plot,
            Point::new(51.0, 51.0),
            2.0,
        )
        .unwrap();
        assert_eq!(hit.index, 1);
        assert_eq!(hit.sample, points[1]);
        approx(hit.pixel.x, 50.0);
        approx(hit.pixel.y, 50.0);
        approx_within(hit.distance, 2.0_f64.sqrt(), 1e-12);
        let miss = nearest_point(
            &points,
            x_domain,
            y_domain,
            plot,
            Point::new(51.0, 51.0),
            1.0,
        );
        assert!(miss.is_none());

        let tie = nearest_point(
            &points,
            x_domain,
            y_domain,
            plot,
            Point::new(25.0, 75.0),
            100.0,
        )
        .unwrap();
        assert_eq!(tie.index, 0);
        let exact = nearest_point(
            &points,
            x_domain,
            y_domain,
            plot,
            Point::new(50.0, 50.0),
            -1.0,
        )
        .unwrap();
        assert_eq!(exact.index, 1);

        let single = [SeriesPoint { at: 0, value: 0.0 }];
        let single_hit = nearest_point(
            &single,
            x_domain,
            y_domain,
            plot,
            Point::new(0.0, 100.0),
            0.0,
        )
        .unwrap();
        assert_eq!(single_hit.index, 0);
        assert_eq!(
            nearest_point(&[], x_domain, y_domain, plot, Point::new(0.0, 0.0), 10.0,),
            None
        );
        let bad_cursor = Point {
            x: f64::NAN,
            y: 0.0,
        };
        assert_eq!(
            nearest_point(&points, x_domain, y_domain, plot, bad_cursor, 10.0),
            None
        );
        let gap = [
            SeriesPoint {
                at: 0,
                value: f64::NAN,
            },
            SeriesPoint { at: 1, value: 5.0 },
        ];
        let gap_hit =
            nearest_point(&gap, x_domain, y_domain, plot, Point::new(50.0, 50.0), 1.0).unwrap();
        assert_eq!(gap_hit.index, 1);

        assert_eq!(nearest_x_index(&points, x_domain, plot, 49.0), Some(1));
        assert_eq!(nearest_x_index(&points, x_domain, plot, 25.0), Some(0));
        assert_eq!(nearest_x_index(&points, x_domain, plot, f64::NAN), None);
        assert_eq!(nearest_x_index(&[], x_domain, plot, 0.0), None);
        assert_eq!(nearest_x_index(&gap, x_domain, plot, 0.0), Some(1));
        assert_eq!(nearest_x_index(&single, x_domain, plot, 100.0), Some(0));
    }

    #[test]
    fn chart_state_uses_provenance_and_finite_samples() {
        let empty_live = build_series(&[], Provenance::Live);
        assert_eq!(classify_series(&empty_live), ChartState::Empty);
        assert!(!ChartState::Empty.is_ready());

        let unavailable = Series::unavailable(MetricId("test.metric"), MetricUnit::Count);
        assert_eq!(classify_series(&unavailable), ChartState::Unavailable);
        assert!(!ChartState::Unavailable.is_ready());

        let ready = build_series(&[(0, 1.0)], Provenance::History);
        assert_eq!(classify_series(&ready), ChartState::Ready);
        assert!(ChartState::Ready.is_ready());

        let preview = build_series(&[(0, 1.0)], Provenance::Preview);
        assert_eq!(classify_series(&preview), ChartState::Ready);

        let nonfinite_only = Series {
            metric: MetricId("test.metric"),
            unit: MetricUnit::Count,
            provenance: Provenance::Live,
            points: vec![SeriesPoint {
                at: 0,
                value: f64::NAN,
            }],
        };
        assert_eq!(classify_series(&nonfinite_only), ChartState::Empty);

        let unavailable_with_points = Series {
            metric: MetricId("test.metric"),
            unit: MetricUnit::Count,
            provenance: Provenance::Unavailable,
            points: vec![SeriesPoint { at: 0, value: 1.0 }],
        };
        assert_eq!(
            classify_series(&unavailable_with_points),
            ChartState::Unavailable
        );
    }

    #[test]
    fn malformed_inputs_never_leak_non_finite_geometry() {
        let invalid_literal = Domain {
            min: f64::NAN,
            max: f64::INFINITY,
        };
        assert!(invalid_literal.is_empty());
        assert_eq!(invalid_literal.span(), 0.0);
        let plot = Rect {
            x: f64::NAN,
            y: f64::INFINITY,
            width: -5.0,
            height: f64::NAN,
        };
        assert!(plot.left().is_finite());
        assert!(plot.top().is_finite());
        assert!(plot.right().is_finite());
        assert!(plot.bottom().is_finite());
        assert!(plot.center().is_finite());

        let domain = Domain::new(0.0, 10.0);
        let values = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
        let grouped = grouped_bars(
            Rect::new(0.0, 0.0, 100.0, 50.0),
            domain,
            &[&values[..]],
            0.1,
            1.0,
        );
        assert!(grouped.is_empty());
        let stacked = stacked_bars(
            Rect::new(0.0, 0.0, 100.0, 50.0),
            domain,
            &[&values[..]],
            0.1,
        );
        assert!(stacked.is_empty());

        let huge = arc_point(Point::new(f64::MAX, f64::MAX), f64::MAX, 1.0);
        assert!(huge.is_finite());
        let (start, end) = sweep_angles(f64::MAX, f64::MAX, 0.5);
        assert!(start.is_finite() && end.is_finite());
        let (start, end) = sweep_angles(0.0, TAU, f64::INFINITY);
        approx(start, 0.0);
        approx(end, 0.0);
        let clamped_sweep = ring_arc_polygon(Point::new(0.0, 0.0), 10.0, 5.0, 0.0, f64::MAX, 8);
        assert_eq!(clamped_sweep.len(), 18);
        assert!(clamped_sweep.iter().all(|point| point.is_finite()));
        assert!(
            ring_arc_polygon(Point::new(0.0, 0.0), 10.0, 5.0, 0.0, f64::INFINITY, 8,).is_empty()
        );
    }
}
