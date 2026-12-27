//! Metric identities, units, provenance and value formatting shared by the dashboard, its
//! charts and its exported reports.
//!
//! Nothing here touches Windows and nothing here draws: a source reads a number, a metric
//! names it, and the interface decides how to show it. Provenance travels with every value,
//! so a preview series cannot be presented as a live reading by accident.
//!
//! Byte values step by 1000 (1 kB = 1000 B) and show one decimal once scaled, which matches
//! the decimal figures Windows reports for drive capacity. Memory totals elsewhere in the app
//! still format in binary steps, so the same byte count can read smaller here than through
//! `MemoryDisplay`.

use std::fmt;

/// What a value shows when it has no number to show.
pub const UNAVAILABLE_TEXT: &str = "--";

/// The reason recorded when an unavailable value was given none.
pub const NO_VALUE_REASON: &str = "No value is available.";

/// A metric's stable name, written in lower case with dots, such as `cpu.total` or
/// `memory.used`. It is a borrowed static string, so an id is cheap to copy and compare and
/// can be a constant at the call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MetricId(pub &'static str);

impl MetricId {
    pub fn as_str(&self) -> &'static str {
        self.0
    }
}

/// Friendly visible label for a stored metric id. Known metrics use plain
/// names; unknown ids fall back to capitalised words instead of raw dotted ids.
pub fn metric_display_label(id: &str) -> String {
    match id.trim() {
        "cpu.total" => "CPU total".to_string(),
        "cpu.kernel" => "CPU system".to_string(),
        "cpu.user" => "CPU apps".to_string(),
        "memory.used" => "Memory used".to_string(),
        "memory.available" => "Memory available".to_string(),
        "memory.utilization" => "Memory load".to_string(),
        "gpu.engine.max" => "GPU busiest engine".to_string(),
        "gpu.engine" => "GPU engine".to_string(),
        "gpu.vram.used" => "GPU memory used".to_string(),
        "npu.utilization" => "NPU activity".to_string(),
        "disk.activity" => "Disk activity".to_string(),
        "disk.read" => "Disk read".to_string(),
        "disk.write" => "Disk write".to_string(),
        "battery.percent" => "Battery charge".to_string(),
        "battery.rate" => "Battery power".to_string(),
        "network.receive_rate" => "Download rate".to_string(),
        "network.send_rate" => "Upload rate".to_string(),
        other => {
            let words: Vec<String> = other
                .split(|c: char| matches!(c, '.' | '_' | '-'))
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                })
                .collect();
            if words.is_empty() {
                "Reading".to_string()
            } else {
                words.join(" ")
            }
        }
    }
}

impl fmt::Display for MetricId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

/// The stretch of time a chart or a summary covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Range {
    Live,
    Day,
    Week,
    Month,
    Lifetime,
}

impl Range {
    /// Every range, in the order the selector offers them.
    pub const ALL: [Range; 5] = [
        Range::Live,
        Range::Day,
        Range::Week,
        Range::Month,
        Range::Lifetime,
    ];

    pub fn all() -> &'static [Range] {
        &Range::ALL
    }

    pub fn name(self) -> &'static str {
        match self {
            Range::Live => "Live",
            Range::Day => "Day",
            Range::Week => "Week",
            Range::Month => "Month",
            Range::Lifetime => "Lifetime",
        }
    }

    /// The compact form the range chips show.
    pub fn short_label(self) -> &'static str {
        match self {
            Range::Live => "Live",
            Range::Day => "1D",
            Range::Week => "1W",
            Range::Month => "1M",
            Range::Lifetime => "All",
        }
    }

    /// Matches a name without regard to case or surrounding space. An unknown name is
    /// rejected rather than guessed, so a bad stored value cannot silently become Live.
    pub fn parse(value: &str) -> Option<Range> {
        let trimmed = value.trim();
        Range::ALL
            .iter()
            .copied()
            .find(|range| trimmed.eq_ignore_ascii_case(range.name()))
    }

    pub fn as_str(self) -> &'static str {
        self.name()
    }
}

impl fmt::Display for Range {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Where a value came from. Every metric carries one, and the interface shows it beside the
/// value, so sample data is never mistaken for a measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// Read from the machine just now.
    Live,
    /// A stored sample, measured earlier.
    History,
    /// Derived from live values, such as a remaining-time forecast.
    Estimate,
    /// Generated sample data for a section that has no real source yet.
    Preview,
    /// No value exists; the reason travels with the metric.
    Unavailable,
}

impl Provenance {
    /// Every provenance, in the order the legend lists them.
    pub const ALL: [Provenance; 5] = [
        Provenance::Live,
        Provenance::History,
        Provenance::Estimate,
        Provenance::Preview,
        Provenance::Unavailable,
    ];

    /// The exact text shown to a person. Preview keeps its own word so nothing can render
    /// sample data as Live.
    pub fn name(self) -> &'static str {
        match self {
            Provenance::Live => "Live",
            Provenance::History => "History",
            Provenance::Estimate => "Estimate",
            Provenance::Preview => "Preview",
            Provenance::Unavailable => "Unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Provenance> {
        let trimmed = value.trim();
        Provenance::ALL
            .iter()
            .copied()
            .find(|provenance| trimmed.eq_ignore_ascii_case(provenance.name()))
    }

    pub fn is_live(self) -> bool {
        matches!(self, Provenance::Live)
    }

    /// True for values that were measured, which is Live and History. An estimate is derived
    /// and a preview is generated, so neither counts as real.
    pub fn is_real(self) -> bool {
        matches!(self, Provenance::Live | Provenance::History)
    }

    pub fn is_preview(self) -> bool {
        matches!(self, Provenance::Preview)
    }

    pub fn as_str(self) -> &'static str {
        self.name()
    }
}

impl fmt::Display for Provenance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// How a reading is measured, which also decides how it is written out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetricUnit {
    Percent,
    Bytes,
    BytesPerSecond,
    Hertz,
    Celsius,
    Watts,
    Seconds,
    Minutes,
    Count,
    /// A reading that is a word rather than a number, such as an adapter name. Its text is
    /// carried by `MetricValue::label`.
    Text,
}

impl MetricUnit {
    /// Writes a value for display. Precision is fixed per unit so a number never changes
    /// width as it moves, and anything that is not a finite number shows as unavailable.
    pub fn format_value(self, value: f64) -> String {
        if matches!(self, MetricUnit::Text) || !value.is_finite() {
            return UNAVAILABLE_TEXT.to_string();
        }

        // A negative zero is the same reading as zero; without this it would print as "-0".
        let value = if value == 0.0 { 0.0 } else { value };

        match self {
            MetricUnit::Percent => format!("{value:.0}%"),
            MetricUnit::Bytes => format_decimal_units(value, false),
            MetricUnit::BytesPerSecond => format_decimal_units(value, true),
            MetricUnit::Hertz => format_hertz(value),
            MetricUnit::Celsius => format!("{value:.1} °C"),
            MetricUnit::Watts => format!("{value:.1} W"),
            MetricUnit::Seconds => format!("{value:.1} s"),
            MetricUnit::Minutes => format!("{value:.1} min"),
            MetricUnit::Count => format!("{value:.0}"),
            MetricUnit::Text => UNAVAILABLE_TEXT.to_string(),
        }
    }
}

/// Byte figures step by 1000, as the SI prefixes say.
const DECIMAL_UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
const HERTZ_UNITS: [&str; 4] = ["Hz", "kHz", "MHz", "GHz"];

/// Divides down to the unit that keeps the number below 1000.
fn scale_by_thousands(value: f64, steps: usize) -> (f64, usize) {
    let mut scaled = value;
    let mut index = 0;

    while scaled.abs() >= 1000.0 && index + 1 < steps {
        scaled /= 1000.0;
        index += 1;
    }

    // A value that rounds up to 1000 at this scale belongs one step higher.
    if (scaled * 10.0).round().abs() >= 10_000.0 && index + 1 < steps {
        scaled /= 1000.0;
        index += 1;
    }

    (scaled, index)
}

fn format_decimal_units(value: f64, per_second: bool) -> String {
    let (scaled, index) = scale_by_thousands(value, DECIMAL_UNITS.len());
    let unit = DECIMAL_UNITS[index];
    let number = if index == 0 {
        format!("{scaled:.0}")
    } else {
        format!("{scaled:.1}")
    };

    if per_second {
        format!("{number} {unit}/s")
    } else {
        format!("{number} {unit}")
    }
}

fn format_hertz(value: f64) -> String {
    let (scaled, index) = scale_by_thousands(value, HERTZ_UNITS.len());
    let unit = HERTZ_UNITS[index];

    if index == 0 {
        format!("{scaled:.0} {unit}")
    } else {
        format!("{scaled:.1} {unit}")
    }
}

/// One reading with the provenance that says where it came from.
///
/// An unavailable value holds no number, so comparing two of them as whole values is not
/// meaningful; compare the id and the reason instead.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricValue {
    pub id: MetricId,
    pub value: f64,
    pub unit: MetricUnit,
    pub provenance: Provenance,
    /// Why there is no value. Always set when the provenance is `Unavailable`.
    pub unavailable_reason: Option<String>,
    /// The word a `Text` unit shows.
    pub label: Option<String>,
}

impl MetricValue {
    /// A measured, estimated or preview reading. Unavailable is routed to
    /// `MetricValue::unavailable` so the invariant that it carries a reason always holds.
    pub fn new(id: MetricId, value: f64, unit: MetricUnit, provenance: Provenance) -> Self {
        if matches!(provenance, Provenance::Unavailable) {
            return Self::unavailable(id, unit, NO_VALUE_REASON);
        }

        Self {
            id,
            value,
            unit,
            provenance,
            unavailable_reason: None,
            label: None,
        }
    }

    /// Generated sample data. The provenance is fixed here, so a preview cannot be built as
    /// anything else through this path.
    pub fn preview(id: MetricId, value: f64, unit: MetricUnit) -> Self {
        Self::new(id, value, unit, Provenance::Preview)
    }

    /// No value, with the reason it is missing. An empty reason falls back to the default so
    /// the invariant still holds.
    pub fn unavailable(id: MetricId, unit: MetricUnit, reason: impl Into<String>) -> Self {
        let reason = reason.into();
        let reason = if reason.trim().is_empty() {
            NO_VALUE_REASON.to_string()
        } else {
            reason
        };

        Self {
            id,
            value: f64::NAN,
            unit,
            provenance: Provenance::Unavailable,
            unavailable_reason: Some(reason),
            label: None,
        }
    }

    /// A reading whose value is a word rather than a number. Unavailable is routed to
    /// `MetricValue::unavailable`, as it is in `new`.
    pub fn text(id: MetricId, label: impl Into<String>, provenance: Provenance) -> Self {
        if matches!(provenance, Provenance::Unavailable) {
            return Self::unavailable(id, MetricUnit::Text, NO_VALUE_REASON);
        }

        Self {
            id,
            value: 0.0,
            unit: MetricUnit::Text,
            provenance,
            unavailable_reason: None,
            label: Some(label.into()),
        }
    }

    /// True when there is a value to show.
    pub fn is_available(&self) -> bool {
        !matches!(self.provenance, Provenance::Unavailable) && self.value.is_finite()
    }

    pub fn reason(&self) -> Option<&str> {
        self.unavailable_reason.as_deref()
    }

    /// The value as the interface writes it, with no provenance wording attached.
    pub fn display_value(&self) -> String {
        if matches!(self.provenance, Provenance::Unavailable) {
            return UNAVAILABLE_TEXT.to_string();
        }

        if matches!(self.unit, MetricUnit::Text) {
            return self
                .label
                .clone()
                .unwrap_or_else(|| UNAVAILABLE_TEXT.to_string());
        }

        self.unit.format_value(self.value)
    }
}

/// One sample in a series.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeriesPoint {
    /// Seconds on the caller's clock: Unix seconds for history, or an offset for a preview.
    pub at: i64,
    pub value: f64,
}

/// A run of samples for one metric. Timestamps are held in ascending order, which every
/// chart and every rollup relies on.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub metric: MetricId,
    pub unit: MetricUnit,
    pub provenance: Provenance,
    pub points: Vec<SeriesPoint>,
}

impl Series {
    /// Keeps the finite samples, in time order. A sample that is not a finite number is
    /// dropped rather than drawn as a gap, and out-of-order input is sorted.
    pub fn new(
        metric: MetricId,
        unit: MetricUnit,
        provenance: Provenance,
        points: Vec<SeriesPoint>,
    ) -> Self {
        let mut points: Vec<SeriesPoint> = points
            .into_iter()
            .filter(|point| point.value.is_finite())
            .collect();
        points.sort_by_key(|point| point.at);

        Self {
            metric,
            unit,
            provenance,
            points,
        }
    }

    /// A generated series, always marked Preview.
    pub fn preview(metric: MetricId, unit: MetricUnit, points: Vec<SeriesPoint>) -> Self {
        Self::new(metric, unit, Provenance::Preview, points)
    }

    /// No samples, because there is no source for this metric.
    pub fn unavailable(metric: MetricId, unit: MetricUnit) -> Self {
        Self::new(metric, unit, Provenance::Unavailable, Vec::new())
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn first(&self) -> Option<&SeriesPoint> {
        self.points.first()
    }

    pub fn last(&self) -> Option<&SeriesPoint> {
        self.points.last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_round_trip_through_their_names() {
        for range in Range::ALL {
            assert_eq!(Range::parse(range.name()), Some(range));
            assert_eq!(Range::parse(&range.name().to_lowercase()), Some(range));
            assert_eq!(range.to_string(), range.name());
            assert_eq!(range.as_str(), range.name());
        }
    }

    #[test]
    fn a_range_name_is_matched_without_regard_to_case_or_spacing() {
        assert_eq!(Range::parse("  week "), Some(Range::Week));
        assert_eq!(Range::parse("LIFETIME"), Some(Range::Lifetime));
        assert_eq!(Range::parse("Year"), None);
        assert_eq!(Range::parse(""), None);
    }

    #[test]
    fn every_range_is_listed_in_display_order_with_a_short_label() {
        assert_eq!(Range::all().len(), 5);
        assert_eq!(Range::all()[0], Range::Live);
        assert_eq!(Range::all()[4], Range::Lifetime);
        assert_eq!(Range::Live.short_label(), "Live");
        assert_eq!(Range::Day.short_label(), "1D");
        assert_eq!(Range::Week.short_label(), "1W");
        assert_eq!(Range::Month.short_label(), "1M");
        assert_eq!(Range::Lifetime.short_label(), "All");
    }

    #[test]
    fn provenance_names_are_exact_and_parse_back() {
        assert_eq!(Provenance::Live.name(), "Live");
        assert_eq!(Provenance::History.name(), "History");
        assert_eq!(Provenance::Estimate.name(), "Estimate");
        assert_eq!(Provenance::Preview.name(), "Preview");
        assert_eq!(Provenance::Unavailable.name(), "Unavailable");

        for provenance in Provenance::ALL {
            assert_eq!(Provenance::parse(provenance.name()), Some(provenance));
            assert_eq!(provenance.to_string(), provenance.name());
            assert_eq!(provenance.as_str(), provenance.name());
        }

        assert_eq!(Provenance::parse("live"), Some(Provenance::Live));
        assert_eq!(Provenance::parse("Measured"), None);
    }

    #[test]
    fn a_preview_is_never_live_or_real() {
        assert!(Provenance::Live.is_live());
        assert!(!Provenance::Preview.is_live());
        assert!(Provenance::History.is_real());
        assert!(!Provenance::Estimate.is_real());
        assert!(Provenance::Preview.is_preview());
        assert!(!Provenance::Preview.is_real());
        assert!(!Provenance::Unavailable.is_real());
        assert_eq!(Provenance::Preview.to_string(), "Preview");
    }

    #[test]
    fn each_unit_formats_its_value() {
        assert_eq!(MetricUnit::Percent.format_value(42.0), "42%");
        assert_eq!(MetricUnit::Bytes.format_value(1_500.0), "1.5 kB");
        assert_eq!(
            MetricUnit::BytesPerSecond.format_value(2_000_000.0),
            "2.0 MB/s"
        );
        assert_eq!(MetricUnit::Hertz.format_value(3_600_000_000.0), "3.6 GHz");
        assert_eq!(MetricUnit::Celsius.format_value(45.5), "45.5 °C");
        assert_eq!(MetricUnit::Watts.format_value(7.0), "7.0 W");
        assert_eq!(MetricUnit::Seconds.format_value(30.0), "30.0 s");
        assert_eq!(MetricUnit::Minutes.format_value(5.0), "5.0 min");
        assert_eq!(MetricUnit::Count.format_value(128.0), "128");
        assert_eq!(MetricUnit::Text.format_value(0.0), UNAVAILABLE_TEXT);
    }

    #[test]
    fn bytes_step_by_a_thousand_and_keep_one_decimal() {
        assert_eq!(MetricUnit::Bytes.format_value(0.0), "0 B");
        assert_eq!(MetricUnit::Bytes.format_value(999.0), "999 B");
        assert_eq!(MetricUnit::Bytes.format_value(1000.0), "1.0 kB");
        assert_eq!(MetricUnit::Bytes.format_value(1_000_000.0), "1.0 MB");
        assert_eq!(MetricUnit::Bytes.format_value(31_800_000_000.0), "31.8 GB");
        assert_eq!(MetricUnit::Bytes.format_value(-1_500.0), "-1.5 kB");
    }

    #[test]
    fn a_value_that_is_not_a_number_shows_as_unavailable() {
        assert_eq!(MetricUnit::Percent.format_value(f64::NAN), UNAVAILABLE_TEXT);
        assert_eq!(
            MetricUnit::Bytes.format_value(f64::INFINITY),
            UNAVAILABLE_TEXT
        );
        assert_eq!(
            MetricUnit::Seconds.format_value(f64::NEG_INFINITY),
            UNAVAILABLE_TEXT
        );
        assert_eq!(MetricUnit::Percent.format_value(-0.0), "0%");
    }

    #[test]
    fn a_preview_value_keeps_its_provenance_and_shows_its_number() {
        let value = MetricValue::preview(MetricId("cpu.total"), 12.0, MetricUnit::Percent);
        assert_eq!(value.provenance, Provenance::Preview);
        assert_eq!(value.provenance.to_string(), "Preview");
        assert_eq!(value.display_value(), "12%");
        assert!(value.is_available());
        assert_eq!(value.reason(), None);
    }

    #[test]
    fn an_unavailable_value_keeps_the_reason_it_was_given() {
        let value = MetricValue::unavailable(
            MetricId("gpu.engine"),
            MetricUnit::Percent,
            "No GPU counters are present.",
        );
        assert_eq!(value.provenance, Provenance::Unavailable);
        assert_eq!(value.reason(), Some("No GPU counters are present."));
        assert_eq!(value.display_value(), UNAVAILABLE_TEXT);
        assert!(!value.is_available());
    }

    #[test]
    fn an_unavailable_value_without_a_reason_still_carries_one() {
        let blank = MetricValue::unavailable(MetricId("gpu.engine"), MetricUnit::Percent, "   ");
        assert_eq!(blank.reason(), Some(NO_VALUE_REASON));

        let built = MetricValue::new(
            MetricId("gpu.engine"),
            1.0,
            MetricUnit::Percent,
            Provenance::Unavailable,
        );
        assert_eq!(built.provenance, Provenance::Unavailable);
        assert_eq!(built.reason(), Some(NO_VALUE_REASON));
    }

    #[test]
    fn a_text_metric_shows_its_label() {
        let value = MetricValue::text(MetricId("gpu.adapter"), "Intel Arc", Provenance::Live);
        assert_eq!(value.unit, MetricUnit::Text);
        assert_eq!(value.display_value(), "Intel Arc");
        assert!(value.is_available());
    }

    #[test]
    fn a_series_drops_bad_points_and_orders_the_rest_by_time() {
        let series = Series::new(
            MetricId("disk.read"),
            MetricUnit::BytesPerSecond,
            Provenance::Live,
            vec![
                SeriesPoint { at: 30, value: 3.0 },
                SeriesPoint { at: 10, value: 1.0 },
                SeriesPoint {
                    at: 20,
                    value: f64::NAN,
                },
                SeriesPoint { at: 40, value: 4.0 },
            ],
        );

        assert_eq!(series.len(), 3);
        assert!(!series.is_empty());
        assert_eq!(
            series
                .points
                .iter()
                .map(|point| point.at)
                .collect::<Vec<i64>>(),
            vec![10, 30, 40]
        );
        assert_eq!(series.first().map(|point| point.at), Some(10));
        assert_eq!(series.last().map(|point| point.at), Some(40));
    }

    #[test]
    fn a_preview_series_is_marked_preview_whatever_the_points() {
        let series = Series::preview(
            MetricId("gpu.usage"),
            MetricUnit::Percent,
            vec![SeriesPoint { at: 0, value: 40.0 }],
        );

        assert_eq!(series.provenance, Provenance::Preview);
        assert_ne!(series.provenance, Provenance::Live);
    }

    #[test]
    fn an_unavailable_series_is_empty() {
        let series = Series::unavailable(MetricId("battery.health"), MetricUnit::Percent);
        assert_eq!(series.provenance, Provenance::Unavailable);
        assert!(series.is_empty());
        assert_eq!(series.len(), 0);
        assert!(series.first().is_none());
    }

    #[test]
    fn a_metric_id_is_its_name() {
        let id = MetricId("memory.used");
        assert_eq!(id.as_str(), "memory.used");
        assert_eq!(id.to_string(), "memory.used");
        assert_eq!(id, MetricId("memory.used"));
        assert_ne!(id, MetricId("memory.available"));
    }
}
