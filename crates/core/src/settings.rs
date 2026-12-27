//! Settings remembered between launches, the JSON file that holds them, and the session
//! that applies changes one at a time.

use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::alerts::{AlertConfig, QuietWindow};
use crate::metrics::Range;
use crate::operations::{CleanupPresetCatalog, MemoryOperation, MemoryOperationCatalog};
use crate::rail::{RailMetric, RailVariant, RailVisualStyle};
use crate::schedule::{CleanupSchedule, ScheduleTrigger};

/// Which colour scheme the window uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTheme {
    System,
    Light,
    Dark,
    Amoled,
}

impl AppTheme {
    pub fn name(self) -> &'static str {
        match self {
            AppTheme::System => "System",
            AppTheme::Light => "Light",
            AppTheme::Dark => "Dark",
            AppTheme::Amoled => "AMOLED",
        }
    }

    pub fn parse(value: &str) -> AppTheme {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("Light") {
            AppTheme::Light
        } else if trimmed.eq_ignore_ascii_case("Dark") {
            AppTheme::Dark
        } else if trimmed.eq_ignore_ascii_case("AMOLED") {
            AppTheme::Amoled
        } else {
            AppTheme::System
        }
    }
}

impl fmt::Display for AppTheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Bundled vector icon style used across the app shell and pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconPack {
    Lucide,
    Tabler,
    Classic,
}

impl IconPack {
    pub const ALL: [IconPack; 3] = [IconPack::Lucide, IconPack::Tabler, IconPack::Classic];

    pub fn name(self) -> &'static str {
        match self {
            IconPack::Lucide => "Lucide",
            IconPack::Tabler => "Tabler",
            IconPack::Classic => "Classic",
        }
    }

    pub fn parse(value: &str) -> IconPack {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("Tabler") || trimmed.eq_ignore_ascii_case("tabler-icons") {
            IconPack::Tabler
        } else if trimmed.eq_ignore_ascii_case("Classic")
            || trimmed.eq_ignore_ascii_case("Original")
            || trimmed.eq_ignore_ascii_case("Legacy")
        {
            IconPack::Classic
        } else {
            IconPack::Lucide
        }
    }
}

impl Default for IconPack {
    fn default() -> Self {
        IconPack::Lucide
    }
}

impl fmt::Display for IconPack {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Which side of the screen the rail sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailEdge {
    Left,
    Right,
}

impl RailEdge {
    pub fn name(self) -> &'static str {
        match self {
            RailEdge::Left => "Left",
            RailEdge::Right => "Right",
        }
    }

    pub fn parse(value: &str) -> RailEdge {
        if value.trim().eq_ignore_ascii_case("Left") {
            RailEdge::Left
        } else {
            RailEdge::Right
        }
    }
}

impl fmt::Display for RailEdge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// The rail slab's width at its reviewed size, in DIPs.
pub const RAIL_WIDTH_DIP: u32 = 68;
/// The smallest rail size the slider offers, in DIPs.
pub const RAIL_SIZE_MIN_DIP: u32 = 34;
/// The largest rail size the slider offers, in DIPs.
pub const RAIL_SIZE_MAX_DIP: u32 = 68;
/// The rail size a fresh install uses, in DIPs (0.75 of the reviewed size).
pub const RAIL_SIZE_DEFAULT_DIP: u32 = 51;
/// Vertical rail position as a percentage of the available travel: 0 top, 50
/// centred, 100 bottom.
pub const RAIL_POSITION_DEFAULT_PERCENT: u8 = 50;

/// Selectable telemetry update intervals in milliseconds.
pub const UPDATE_LATENCY_OPTIONS_MS: [u32; 5] = [500, 1000, 2000, 5000, 10000];
/// Default and limits for the global telemetry update interval.
pub const UPDATE_LATENCY_DEFAULT_MS: u32 = 1000;
pub const UPDATE_LATENCY_MIN_MS: u32 = 500;
pub const UPDATE_LATENCY_MAX_MS: u32 = 10000;

/// Clamps a persisted or requested update interval to the supported range.
pub fn clamp_update_latency_ms(value: u32) -> u32 {
    value.clamp(UPDATE_LATENCY_MIN_MS, UPDATE_LATENCY_MAX_MS)
}

/// Preset accent themes for the rail's rings and circular indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailTheme {
    System,
    Aurora,
    Sunset,
    Ocean,
    Neon,
    Mono,
    /// Red, yellow and green status spectrum.
    Signal,
    /// Red, green and blue primary spectrum.
    Rainbow,
    /// Lime, pine and deep teal.
    Forest,
    /// Gold, orange and crimson.
    Ember,
}

impl RailTheme {
    pub const ALL: [RailTheme; 10] = [
        RailTheme::System,
        RailTheme::Aurora,
        RailTheme::Sunset,
        RailTheme::Ocean,
        RailTheme::Neon,
        RailTheme::Mono,
        RailTheme::Signal,
        RailTheme::Rainbow,
        RailTheme::Forest,
        RailTheme::Ember,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RailTheme::System => "System",
            RailTheme::Aurora => "Aurora",
            RailTheme::Sunset => "Sunset",
            RailTheme::Ocean => "Ocean",
            RailTheme::Neon => "Neon",
            RailTheme::Mono => "Mono",
            RailTheme::Signal => "Signal",
            RailTheme::Rainbow => "Rainbow",
            RailTheme::Forest => "Forest",
            RailTheme::Ember => "Ember",
        }
    }

    pub fn parse(value: &str) -> RailTheme {
        match value.trim().to_ascii_lowercase().as_str() {
            "aurora" => RailTheme::Aurora,
            "sunset" => RailTheme::Sunset,
            "ocean" => RailTheme::Ocean,
            "neon" => RailTheme::Neon,
            "mono" | "monochrome" => RailTheme::Mono,
            "signal" | "traffic" | "status" | "spectrum" => RailTheme::Signal,
            "rainbow" | "prism" | "rgb" => RailTheme::Rainbow,
            "forest" => RailTheme::Forest,
            "ember" => RailTheme::Ember,
            _ => RailTheme::System,
        }
    }
}

impl fmt::Display for RailTheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Accent colour choices for one rail ring or disc. `Theme` follows the
/// selected rail theme; the rest are fixed, readable accents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailAccent {
    Theme,
    Mint,
    Cyan,
    Sky,
    Blue,
    Violet,
    Pink,
    Amber,
    Rose,
    Mono,
}

impl RailAccent {
    pub const ALL: [RailAccent; 10] = [
        RailAccent::Theme,
        RailAccent::Mint,
        RailAccent::Cyan,
        RailAccent::Sky,
        RailAccent::Blue,
        RailAccent::Violet,
        RailAccent::Pink,
        RailAccent::Amber,
        RailAccent::Rose,
        RailAccent::Mono,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RailAccent::Theme => "Theme",
            RailAccent::Mint => "Mint",
            RailAccent::Cyan => "Cyan",
            RailAccent::Sky => "Sky",
            RailAccent::Blue => "Blue",
            RailAccent::Violet => "Violet",
            RailAccent::Pink => "Pink",
            RailAccent::Amber => "Amber",
            RailAccent::Rose => "Rose",
            RailAccent::Mono => "Mono",
        }
    }

    pub fn parse(value: &str) -> RailAccent {
        match value.trim().to_ascii_lowercase().as_str() {
            "mint" => RailAccent::Mint,
            "cyan" => RailAccent::Cyan,
            "sky" => RailAccent::Sky,
            "blue" => RailAccent::Blue,
            "violet" => RailAccent::Violet,
            "pink" => RailAccent::Pink,
            "amber" => RailAccent::Amber,
            "rose" => RailAccent::Rose,
            "mono" | "monochrome" => RailAccent::Mono,
            _ => RailAccent::Theme,
        }
    }

    /// RGB for a fixed accent; `None` means follow the rail theme.
    pub fn rgb(self) -> Option<(u8, u8, u8)> {
        match self {
            RailAccent::Theme => None,
            RailAccent::Mint => Some((0x5f, 0xd3, 0x9a)),
            RailAccent::Cyan => Some((0x35, 0xc8, 0xff)),
            RailAccent::Sky => Some((0x5a, 0xa9, 0xff)),
            RailAccent::Blue => Some((0x4f, 0x7d, 0xff)),
            RailAccent::Violet => Some((0xa7, 0x7b, 0xff)),
            RailAccent::Pink => Some((0xff, 0x7a, 0xc8)),
            RailAccent::Amber => Some((0xff, 0xc2, 0x4d)),
            RailAccent::Rose => Some((0xff, 0x6b, 0x5e)),
            RailAccent::Mono => Some((0xd7, 0xdc, 0xe3)),
        }
    }

    pub fn next(self) -> RailAccent {
        let index = Self::ALL
            .iter()
            .position(|accent| *accent == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> RailAccent {
        let index = Self::ALL
            .iter()
            .position(|accent| *accent == self)
            .unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

impl fmt::Display for RailAccent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// A circular rail element whose accent colour can be overridden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailAccentSlot {
    Metric(RailMetric),
    Music,
    Settings,
}

impl RailAccentSlot {
    pub const ALL: [RailAccentSlot; RailMetric::COUNT + 2] = [
        RailAccentSlot::Metric(RailMetric::Cpu),
        RailAccentSlot::Metric(RailMetric::Gpu),
        RailAccentSlot::Metric(RailMetric::Memory),
        RailAccentSlot::Metric(RailMetric::Disk),
        RailAccentSlot::Metric(RailMetric::Battery),
        RailAccentSlot::Metric(RailMetric::Network),
        RailAccentSlot::Music,
        RailAccentSlot::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RailAccentSlot::Metric(RailMetric::Cpu) => "CPU ring color",
            RailAccentSlot::Metric(RailMetric::Gpu) => "GPU ring color",
            RailAccentSlot::Metric(RailMetric::Memory) => "Memory ring color",
            RailAccentSlot::Metric(RailMetric::Disk) => "Disk ring color",
            RailAccentSlot::Metric(RailMetric::Battery) => "Battery ring color",
            RailAccentSlot::Metric(RailMetric::Network) => "Network ring color",
            RailAccentSlot::Music => "Music disc color",
            RailAccentSlot::Settings => "Settings disc color",
        }
    }
}

/// Bounded rail timing values, in milliseconds.
pub const RAIL_DWELL_MIN_MS: u32 = 0;
pub const RAIL_DWELL_MAX_MS: u32 = 500;
pub const RAIL_DWELL_DEFAULT_MS: u32 = 80;
pub const RAIL_CLOSE_GRACE_MIN_MS: u32 = 0;
pub const RAIL_CLOSE_GRACE_MAX_MS: u32 = 1500;
pub const RAIL_CLOSE_GRACE_DEFAULT_MS: u32 = 350;
pub const RAIL_RETRACT_MIN_MS: u32 = 0;
pub const RAIL_RETRACT_MAX_MS: u32 = 800;
pub const RAIL_RETRACT_DEFAULT_MS: u32 = 140;
pub const TOAST_DURATION_MIN_MS: u32 = 500;
pub const TOAST_DURATION_MAX_MS: u32 = 8000;
pub const TOAST_DURATION_DEFAULT_MS: u32 = 2400;

pub fn clamp_rail_dwell_ms(value: u32) -> u32 {
    value.clamp(RAIL_DWELL_MIN_MS, RAIL_DWELL_MAX_MS)
}

pub fn clamp_rail_close_grace_ms(value: u32) -> u32 {
    value.clamp(RAIL_CLOSE_GRACE_MIN_MS, RAIL_CLOSE_GRACE_MAX_MS)
}

pub fn clamp_rail_retract_ms(value: u32) -> u32 {
    value.clamp(RAIL_RETRACT_MIN_MS, RAIL_RETRACT_MAX_MS)
}

pub fn clamp_toast_duration_ms(value: u32) -> u32 {
    value.clamp(TOAST_DURATION_MIN_MS, TOAST_DURATION_MAX_MS)
}

/// Clamps a rail vertical position to the supported percentage range.
pub fn clamp_rail_position_percent(value: u32) -> u8 {
    value.min(100) as u8
}

/// App UI layout and rendering scale bounds, in percent.
pub const APP_UI_SCALE_MIN_PERCENT: u32 = 80;
pub const APP_UI_SCALE_MAX_PERCENT: u32 = 150;
pub const APP_UI_SCALE_DEFAULT_PERCENT: u32 = 100;
pub const APP_UI_SCALE_STEP_PERCENT: u32 = 5;

/// Main app text scale bounds, in percent.
pub const APP_TEXT_SCALE_MIN_PERCENT: u32 = 80;
pub const APP_TEXT_SCALE_MAX_PERCENT: u32 = 125;
pub const APP_TEXT_SCALE_DEFAULT_PERCENT: u32 = 100;
pub const APP_TEXT_SCALE_STEP_PERCENT: u32 = 5;

/// Rail surface text scale bounds, in percent.
pub const RAIL_TEXT_SCALE_MIN_PERCENT: u32 = 80;
pub const RAIL_TEXT_SCALE_MAX_PERCENT: u32 = 140;
pub const RAIL_TEXT_SCALE_DEFAULT_PERCENT: u32 = 100;
pub const RAIL_TEXT_SCALE_STEP_PERCENT: u32 = 5;

pub fn clamp_app_ui_scale_percent(value: u32) -> u32 {
    value.clamp(APP_UI_SCALE_MIN_PERCENT, APP_UI_SCALE_MAX_PERCENT)
}

pub fn clamp_app_text_scale_percent(value: u32) -> u32 {
    value.clamp(APP_TEXT_SCALE_MIN_PERCENT, APP_TEXT_SCALE_MAX_PERCENT)
}

pub fn clamp_rail_text_scale_percent(value: u32) -> u32 {
    value.clamp(RAIL_TEXT_SCALE_MIN_PERCENT, RAIL_TEXT_SCALE_MAX_PERCENT)
}

/// Number of dashboard pages whose chart view state is remembered.
pub const CHART_PAGE_COUNT: usize = 15;
/// Number of Usage history and Activity sections whose presentation is remembered.
pub const DATA_CHART_SECTION_COUNT: usize = 11;

/// Timeline chart card height bounds, default and button step, in DIPs.
pub const CHART_HEIGHT_MIN_DIP: u32 = 278;
pub const CHART_HEIGHT_MAX_DIP: u32 = 640;
pub const CHART_HEIGHT_DEFAULT_DIP: u32 = 320;
pub const CHART_HEIGHT_STEP_DIP: u32 = 20;

/// Clamps a persisted or requested timeline chart height to the supported range.
pub fn clamp_chart_height_dip(value: u32) -> u32 {
    value.clamp(CHART_HEIGHT_MIN_DIP, CHART_HEIGHT_MAX_DIP)
}

/// Live timeline window bounds and default, in seconds.
pub const CHART_LIVE_WINDOW_MIN_SECONDS: u32 = 60;
pub const CHART_LIVE_WINDOW_MAX_SECONDS: u32 = 86_400;
pub const CHART_LIVE_WINDOW_DEFAULT_SECONDS: u32 = 60;

/// Clamps a persisted or requested Live timeline window to the supported range.
pub fn clamp_chart_live_window_seconds(value: u32) -> u32 {
    value.clamp(CHART_LIVE_WINDOW_MIN_SECONDS, CHART_LIVE_WINDOW_MAX_SECONDS)
}

/// How a not-yet-full timeline chart places its trace on the fixed time scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChartFillDirection {
    /// Recording starts at the left edge and the trace grows right; the future stays blank.
    #[default]
    FromLeft,
    /// The elapsed span is centred in the fixed window; any odd spare slot sits on the right.
    Center,
    /// Keeps the newest reading at the right edge; the past stays blank.
    FromRight,
}

impl ChartFillDirection {
    pub const ALL: [Self; 3] = [Self::FromLeft, Self::Center, Self::FromRight];

    pub fn name(self) -> &'static str {
        match self {
            ChartFillDirection::FromLeft => "Left",
            ChartFillDirection::Center => "Center",
            ChartFillDirection::FromRight => "Right",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ChartFillDirection::FromLeft => "left",
            ChartFillDirection::Center => "center",
            ChartFillDirection::FromRight => "right",
        }
    }

    /// Reads a persisted or requested fill direction; unknown values fall back to Left.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "right" | "from-right" | "from right" | "right-to-left" | "rtl" => {
                ChartFillDirection::FromRight
            }
            "center" | "centre" | "middle" | "centered" | "centred" | "from-center" => {
                ChartFillDirection::Center
            }
            _ => ChartFillDirection::FromLeft,
        }
    }
}

/// How long stored reading history is kept before the user's chosen policy
/// trims older entries. Keeping everything is the default; nothing is ever
/// deleted silently, only the policy the user selected is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RetentionMode {
    /// Keep all recorded history.
    #[default]
    KeepAll,
    /// Keep the last 365 days.
    Year,
    /// Keep the last 180 days.
    HalfYear,
    /// Keep the last 90 days.
    Quarter,
}

impl RetentionMode {
    pub const ALL: [Self; 4] = [Self::KeepAll, Self::Year, Self::HalfYear, Self::Quarter];

    pub fn label(self) -> &'static str {
        match self {
            RetentionMode::KeepAll => "All",
            RetentionMode::Year => "1 year",
            RetentionMode::HalfYear => "6 months",
            RetentionMode::Quarter => "3 months",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            RetentionMode::KeepAll => "All history",
            RetentionMode::Year => "1 year",
            RetentionMode::HalfYear => "6 months",
            RetentionMode::Quarter => "3 months",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            RetentionMode::KeepAll => "all",
            RetentionMode::Year => "year",
            RetentionMode::HalfYear => "half-year",
            RetentionMode::Quarter => "quarter",
        }
    }

    /// How many days of history this mode keeps, or `None` to keep everything.
    pub fn retention_days(self) -> Option<i64> {
        match self {
            RetentionMode::KeepAll => None,
            RetentionMode::Year => Some(365),
            RetentionMode::HalfYear => Some(180),
            RetentionMode::Quarter => Some(90),
        }
    }

    /// Reads a persisted or requested retention policy; unknown values keep everything.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "year" | "1y" | "365" | "12 months" => RetentionMode::Year,
            "half-year" | "half year" | "6 months" | "180" => RetentionMode::HalfYear,
            "quarter" | "3 months" | "90" => RetentionMode::Quarter,
            _ => RetentionMode::KeepAll,
        }
    }
}

/// Saved range and presentation for one dashboard page's chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartSelectionSetting {
    pub range: Range,
    /// Presentation label as the chart selector shows it, or `None` when the
    /// page's default presentation applies.
    pub presentation: Option<String>,
}

/// Drawing style of one layer inside a Combo timeline chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComboLayerStyle {
    Bars,
    Line,
    Area,
    Dots,
    Dotted,
}

impl ComboLayerStyle {
    pub const ALL: [ComboLayerStyle; 5] = [
        ComboLayerStyle::Bars,
        ComboLayerStyle::Line,
        ComboLayerStyle::Area,
        ComboLayerStyle::Dots,
        ComboLayerStyle::Dotted,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ComboLayerStyle::Bars => "Bars",
            ComboLayerStyle::Line => "Line",
            ComboLayerStyle::Area => "Area",
            ComboLayerStyle::Dots => "Dots",
            ComboLayerStyle::Dotted => "Dotted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|style| trimmed.eq_ignore_ascii_case(style.label()))
    }
}

/// Saved Combo layer style for one series, keyed by its stable metric id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartComboStyleSetting {
    pub metric: String,
    pub style: ComboLayerStyle,
    pub overlay: Option<ComboLayerStyle>,
}

impl Default for ChartSelectionSetting {
    fn default() -> Self {
        Self {
            range: Range::Live,
            presentation: None,
        }
    }
}

/// Saved horizontal zoom window for one page's chart, as fractions of the full
/// range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartWindowSetting {
    pub start: f64,
    pub end: f64,
}

/// Smallest zoom span kept, matching the chart's `ChartWindow::MIN_SPAN`.
const CHART_WINDOW_MIN_SPAN: f64 = 0.06;

impl ChartWindowSetting {
    /// Rejects non-finite or out-of-range windows; a window covering the full
    /// range normalizes to `None` because it is not a zoom, and a smaller span
    /// is clamped up to the minimum readable span.
    pub fn normalized(self) -> Option<Self> {
        if !self.start.is_finite() || !self.end.is_finite() {
            return None;
        }
        if self.start < 0.0 || self.end > 1.0 || self.start >= self.end {
            return None;
        }
        if self.start <= 0.0 && self.end >= 1.0 {
            return None;
        }
        if self.end - self.start < CHART_WINDOW_MIN_SPAN {
            let center = (self.start + self.end) / 2.0;
            let start =
                (center - CHART_WINDOW_MIN_SPAN / 2.0).clamp(0.0, 1.0 - CHART_WINDOW_MIN_SPAN);
            return Some(Self {
                start,
                end: start + CHART_WINDOW_MIN_SPAN,
            });
        }
        Some(self)
    }
}

/// Canonical name for a dashboard chart presentation label, matched without
/// regard to case; accepts the older `Donut` spelling for `Petals`.
pub fn normalize_chart_presentation_name(value: &str) -> Option<&'static str> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("Donut") {
        return Some("Petals");
    }
    const NAMES: [&str; 10] = [
        "Line", "Area", "Dotted", "Combo", "Bars", "Grouped", "Stacked", "Ring", "Petals", "Spark",
    ];
    NAMES
        .iter()
        .copied()
        .find(|name| trimmed.eq_ignore_ascii_case(*name))
}

/// Canonical name for a Usage history or Activity data chart mode label,
/// matched without regard to case.
pub fn normalize_data_chart_mode_name(value: &str) -> Option<&'static str> {
    let trimmed = value.trim();
    const NAMES: [&str; 8] = [
        "List", "Bars", "Line", "Area", "Dotted", "Petals", "Spark", "Combo",
    ];
    NAMES
        .iter()
        .copied()
        .find(|name| trimmed.eq_ignore_ascii_case(*name))
}

/// Thresholds, cooldown and quiet mode for the health alerts. Defaults match
/// `core::alerts::AlertConfig`; tray notifications stay off until enabled.
#[derive(Debug, Clone, PartialEq)]
pub struct HealthAlertSettings {
    pub enabled: bool,
    pub memory_used_threshold_percent: f32,
    pub disk_free_threshold_percent: f32,
    pub battery_low_threshold_percent: f32,
    pub battery_health_threshold_percent: f32,
    pub memory_used_hysteresis: f32,
    pub disk_free_hysteresis: f32,
    pub battery_low_hysteresis: f32,
    pub battery_health_hysteresis: f32,
    pub cooldown_minutes: u32,
    pub tray_notifications: bool,
    pub quiet_mode_manual: bool,
    pub quiet_window: Option<QuietWindow>,
}

impl HealthAlertSettings {
    pub fn default_settings() -> Self {
        let config = AlertConfig::default();
        Self {
            enabled: true,
            memory_used_threshold_percent: config.memory_used_threshold_percent,
            disk_free_threshold_percent: config.disk_free_threshold_percent,
            battery_low_threshold_percent: config.battery_low_threshold_percent,
            battery_health_threshold_percent: config.battery_health_threshold_percent,
            memory_used_hysteresis: config.memory_used_hysteresis,
            disk_free_hysteresis: config.disk_free_hysteresis,
            battery_low_hysteresis: config.battery_low_hysteresis,
            battery_health_hysteresis: config.battery_health_hysteresis,
            cooldown_minutes: (config.cooldown_ms / 60_000) as u32,
            tray_notifications: false,
            quiet_mode_manual: config.quiet_mode,
            quiet_window: config.quiet_window,
        }
    }

    /// The evaluator configuration these settings describe.
    pub fn alert_config(&self) -> AlertConfig {
        AlertConfig {
            memory_used_threshold_percent: self.memory_used_threshold_percent,
            memory_used_hysteresis: self.memory_used_hysteresis,
            disk_free_threshold_percent: self.disk_free_threshold_percent,
            disk_free_hysteresis: self.disk_free_hysteresis,
            battery_low_threshold_percent: self.battery_low_threshold_percent,
            battery_low_hysteresis: self.battery_low_hysteresis,
            battery_health_threshold_percent: self.battery_health_threshold_percent,
            battery_health_hysteresis: self.battery_health_hysteresis,
            cooldown_ms: self.cooldown_ms(),
            quiet_mode: self.quiet_mode_manual,
            quiet_window: self.quiet_window,
        }
    }

    /// The notification cooldown in milliseconds, saturating for huge values.
    pub fn cooldown_ms(&self) -> u64 {
        u64::from(self.cooldown_minutes).saturating_mul(60_000)
    }

    /// Whether tray notifications are suppressed at this local minute of day.
    pub fn is_quiet_at(&self, local_minute_of_day: u16) -> bool {
        self.quiet_mode_manual
            || self
                .quiet_window
                .is_some_and(|window| window.contains(local_minute_of_day))
    }
}

impl Default for HealthAlertSettings {
    fn default() -> Self {
        HealthAlertSettings::default_settings()
    }
}

/// What the program remembers between launches. A valid instance is always usable.
#[derive(Debug, Clone, PartialEq)]
pub struct CleanerSettings {
    pub operations: Vec<MemoryOperation>,
    pub run_at_logon: bool,
    pub theme: AppTheme,
    /// Use the AMOLED palette when System is dark.
    pub system_dark_amoled: bool,
    pub close_to_tray: bool,
    pub rail_enabled: bool,
    pub rail_edge: RailEdge,
    pub rail_size_dip: u32,
    /// Vertical position of the rail stack within its available travel.
    pub rail_position_percent: u8,
    pub rail_variant: RailVariant,
    /// How the rail draws each reading: ring, bar or trend graph.
    pub rail_visual_style: RailVisualStyle,
    /// Enabled rail readings in their display order. The rail shows four
    /// slots at a time and scrolls through longer lists.
    pub rail_items: Vec<RailMetric>,
    /// Hide the music disc until a real media session has a track or is playing.
    pub rail_music_autohide: bool,
    /// Preset accent theme for the rail rings and circular indicators.
    pub rail_theme: RailTheme,
    /// Paint ring arcs and progress as a gradient using the theme stops.
    pub rail_gradient_rings: bool,
    /// Optional per-metric ring color overrides, in `RailMetric::ALL` order.
    pub rail_metric_accents: [RailAccent; RailMetric::COUNT],
    /// Optional accent override for the music disc.
    pub rail_music_accent: RailAccent,
    /// Optional accent override for the Settings disc.
    pub rail_settings_accent: RailAccent,
    /// How long the pointer must stay in the activation zone, in milliseconds.
    pub rail_dwell_ms: u32,
    /// How long the pointer may leave the rail before retracting starts.
    pub rail_close_grace_ms: u32,
    /// How long the retract animation runs before the rail hides.
    pub rail_retract_ms: u32,
    /// How long a status toast stays readable, in milliseconds.
    pub toast_duration_ms: u32,
    /// Global telemetry interval, in milliseconds, shared by the main window
    /// and the rail.
    pub update_latency_ms: u32,
    /// Whether the first-launch onboarding has been acknowledged.
    pub onboarding_seen: bool,
    /// Identifier of the latest what's-new notice the user has seen.
    pub whats_new_seen: String,
    /// User-chosen policy for how long stored reading history is kept.
    pub retention_mode: RetentionMode,
    /// Explicit opt-in for the optional pre-sign-in machine boot recorder.
    /// Off by default; registration and removal are always separate admin actions.
    pub boot_recorder_enabled: bool,
    pub health_alerts: HealthAlertSettings,
    /// Cleanup schedules, persisted with their last run so cooldowns survive a restart.
    pub schedules: Vec<CleanupSchedule>,
    /// Process names never trimmed by scheduled runs, matched by `core::schedule`.
    pub protected_process_names: Vec<String>,
    /// Per-page chart range and presentation, in `Page::ALL` order.
    pub chart_selections: [ChartSelectionSetting; CHART_PAGE_COUNT],
    /// Per-page Combo layer styles keyed by metric id, in `Page::ALL` order.
    pub chart_combo_styles: [Vec<ChartComboStyleSetting>; CHART_PAGE_COUNT],
    /// Per-page chart zoom windows, in `Page::ALL` order; `None` is unzoomed.
    pub chart_zooms: [Option<ChartWindowSetting>; CHART_PAGE_COUNT],
    /// Per-page remembered Live window length in seconds, in `Page::ALL` order.
    pub chart_live_window_seconds: [u32; CHART_PAGE_COUNT],
    /// Height of the main timeline chart card, in DIPs.
    pub chart_height_dip: u32,
    /// How a not-yet-full timeline chart fills its fixed time scale.
    pub chart_fill_direction: ChartFillDirection,
    /// Per-section Usage history and Activity presentation, in
    /// `DataChartSection::ALL` order; `None` uses the section default.
    pub data_chart_modes: [Option<String>; DATA_CHART_SECTION_COUNT],
    /// Vector icon style used across the shell and pages.
    pub icon_pack: IconPack,
    /// Main app UI layout and rendering scale, in percent.
    pub app_ui_scale_percent: u32,
    /// Main app text scale, in percent.
    pub app_text_scale_percent: u32,
    /// Rail surface text scale, in percent.
    pub rail_text_scale_percent: u32,
}

impl CleanerSettings {
    pub fn default_settings() -> Self {
        Self {
            operations: MemoryOperationCatalog::default_selection(),
            run_at_logon: false,
            theme: AppTheme::System,
            system_dark_amoled: false,
            close_to_tray: false,
            rail_enabled: true,
            rail_edge: RailEdge::Right,
            rail_size_dip: RAIL_SIZE_DEFAULT_DIP,
            rail_position_percent: RAIL_POSITION_DEFAULT_PERCENT,
            rail_variant: RailVariant::Balloon,
            rail_visual_style: RailVisualStyle::Ring,
            rail_items: RailMetric::ALL.to_vec(),
            rail_music_autohide: true,
            rail_theme: RailTheme::System,
            rail_gradient_rings: false,
            rail_metric_accents: [RailAccent::Theme; RailMetric::COUNT],
            rail_music_accent: RailAccent::Theme,
            rail_settings_accent: RailAccent::Theme,
            rail_dwell_ms: RAIL_DWELL_DEFAULT_MS,
            rail_close_grace_ms: RAIL_CLOSE_GRACE_DEFAULT_MS,
            rail_retract_ms: RAIL_RETRACT_DEFAULT_MS,
            toast_duration_ms: TOAST_DURATION_DEFAULT_MS,
            update_latency_ms: UPDATE_LATENCY_DEFAULT_MS,
            onboarding_seen: false,
            whats_new_seen: String::new(),
            retention_mode: RetentionMode::KeepAll,
            boot_recorder_enabled: false,
            health_alerts: HealthAlertSettings::default_settings(),
            schedules: Vec::new(),
            protected_process_names: Vec::new(),
            chart_selections: std::array::from_fn(|_| ChartSelectionSetting::default()),
            chart_combo_styles: std::array::from_fn(|_| Vec::new()),
            chart_zooms: [None; CHART_PAGE_COUNT],
            chart_live_window_seconds: [CHART_LIVE_WINDOW_DEFAULT_SECONDS; CHART_PAGE_COUNT],
            chart_height_dip: CHART_HEIGHT_DEFAULT_DIP,
            chart_fill_direction: ChartFillDirection::FromLeft,
            data_chart_modes: std::array::from_fn(|_| None),
            icon_pack: IconPack::Lucide,
            app_ui_scale_percent: APP_UI_SCALE_DEFAULT_PERCENT,
            app_text_scale_percent: APP_TEXT_SCALE_DEFAULT_PERCENT,
            rail_text_scale_percent: RAIL_TEXT_SCALE_DEFAULT_PERCENT,
        }
    }

    /// The single scale factor the rail is drawn through.
    pub fn rail_scale(&self) -> f32 {
        self.rail_size_dip
            .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP) as f32
            / RAIL_WIDTH_DIP as f32
    }

    /// Main app UI scale as a multiplier.
    pub fn app_ui_scale(&self) -> f32 {
        clamp_app_ui_scale_percent(self.app_ui_scale_percent) as f32 / 100.0
    }

    /// Main app text scale as a multiplier.
    pub fn app_text_scale(&self) -> f32 {
        clamp_app_text_scale_percent(self.app_text_scale_percent) as f32 / 100.0
    }

    /// Rail text scale as a multiplier.
    pub fn rail_text_scale(&self) -> f32 {
        clamp_rail_text_scale_percent(self.rail_text_scale_percent) as f32 / 100.0
    }
}

impl Default for CleanerSettings {
    fn default() -> Self {
        CleanerSettings::default_settings()
    }
}

/// The result of reading the settings file.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsLoadResult {
    pub settings: CleanerSettings,
    pub warning: Option<String>,
}

/// Why a settings write could not be completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStoreError {
    pub message: String,
}

impl SettingsStoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for SettingsStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SettingsStoreError {}

/// Reads and writes the settings the program remembers.
pub trait SettingsStore: Send + Sync {
    /// Reads the settings, falling back to the defaults for any bad file.
    fn load(&self) -> SettingsLoadResult;

    /// Writes the settings so that they survive a crash part-way through.
    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError>;
}

/// A shared store can be handed to a session like an owned one.
impl<T: SettingsStore + ?Sized> SettingsStore for std::sync::Arc<T> {
    fn load(&self) -> SettingsLoadResult {
        (**self).load()
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        (**self).save(settings)
    }
}

/// Stores the settings as JSON in one file.
pub struct JsonSettingsStore {
    path: PathBuf,
    read_only: std::sync::Mutex<Option<String>>,
}

impl JsonSettingsStore {
    /// The version written in the file, so a future format can be recognised.
    pub const CURRENT_VERSION: i64 = 1;

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            read_only: std::sync::Mutex::new(None),
        }
    }

    pub fn file_path(&self) -> &PathBuf {
        &self.path
    }

    fn fallback(&self, warning: impl Into<String>) -> SettingsLoadResult {
        let message = warning.into();
        *self.read_only.lock().unwrap() = Some(message.clone());
        SettingsLoadResult {
            settings: CleanerSettings::default_settings(),
            warning: Some(message),
        }
    }
}

impl SettingsStore for JsonSettingsStore {
    fn load(&self) -> SettingsLoadResult {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                *self.read_only.lock().unwrap() = None;
                return SettingsLoadResult {
                    settings: CleanerSettings::default_settings(),
                    warning: None,
                };
            }
            Err(error) => {
                return self.fallback(format!("The settings file could not be read: {error}"))
            }
        };

        if text.trim().is_empty() {
            *self.read_only.lock().unwrap() = None;
            return SettingsLoadResult {
                settings: CleanerSettings::default_settings(),
                warning: None,
            };
        }

        let cleaned = strip_comments_and_trailing_commas(&text);
        let document: Value = match serde_json::from_str(&cleaned) {
            Ok(value) => value,
            Err(error) => {
                return self.fallback(format!("The settings file is not valid JSON: {error}"))
            }
        };

        if document.is_null() {
            return self.fallback("The settings file was empty.");
        }

        if !document.is_object() {
            return self.fallback("The settings file was not a JSON object.");
        }

        let mut warnings: Vec<String> = Vec::new();

        let version = get_ci(&document, "version")
            .and_then(Value::as_i64)
            .unwrap_or(JsonSettingsStore::CURRENT_VERSION);

        if version > JsonSettingsStore::CURRENT_VERSION {
            let message = format!(
                "The settings file was written by a newer version of the program (format {version}) and is read-only so it is not overwritten."
            );
            *self.read_only.lock().unwrap() = Some(message.clone());
            warnings.push(message);
        } else if version < 0 {
            let message = format!(
                "The settings file has an invalid format version ({version}) and is read-only."
            );
            *self.read_only.lock().unwrap() = Some(message.clone());
            warnings.push(message);
        } else {
            *self.read_only.lock().unwrap() = None;
        }

        let mut operations: Vec<MemoryOperation> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();

        if let Some(Value::Array(items)) = get_ci(&document, "operations") {
            for item in items {
                let Some(name) = item.as_str() else {
                    continue;
                };
                if name.trim().is_empty() {
                    continue;
                }
                if let Some(operation) = MemoryOperation::parse(name) {
                    if !operations.contains(&operation) {
                        operations.push(operation);
                    }
                } else {
                    dropped.push(name.to_string());
                }
            }
        }

        if !dropped.is_empty() {
            warnings.push(format!(
                "These operations in the settings file are not recognised and were ignored: {}.",
                dropped.join(", ")
            ));
        }

        let selected = if operations.is_empty() {
            warnings.push("The default selection is in use.".to_string());
            MemoryOperationCatalog::default_selection()
        } else {
            MemoryOperationCatalog::in_execution_order(&operations)
        };

        let theme = get_ci(&document, "theme")
            .and_then(Value::as_str)
            .map(AppTheme::parse)
            .unwrap_or(AppTheme::System);

        let system_dark_amoled = get_ci(&document, "systemDarkAmoled")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let run_at_logon = get_ci(&document, "runAtLogon")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let close_to_tray = get_ci(&document, "closeToTray")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let rail_enabled = get_ci(&document, "railEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let rail_edge = get_ci(&document, "railEdge")
            .and_then(Value::as_str)
            .map(RailEdge::parse)
            .unwrap_or(RailEdge::Right);

        let rail_size_dip = get_ci(&document, "railSizeDip")
            .and_then(Value::as_u64)
            .map(|value| value as u32)
            .unwrap_or(RAIL_SIZE_DEFAULT_DIP)
            .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP);

        let rail_position_percent = get_ci(&document, "railPositionPercent")
            .and_then(Value::as_u64)
            .map(|value| clamp_rail_position_percent(value as u32))
            .unwrap_or(RAIL_POSITION_DEFAULT_PERCENT);

        let rail_variant = get_ci(&document, "railVariant")
            .and_then(Value::as_str)
            .map(RailVariant::parse)
            .unwrap_or(RailVariant::Balloon);

        let rail_visual_style = get_ci(&document, "railVisualStyle")
            .and_then(Value::as_str)
            .map(RailVisualStyle::parse)
            .unwrap_or(RailVisualStyle::Ring);

        let rail_items = parse_rail_items(&document);

        let rail_music_autohide = get_ci(&document, "railMusicAutohide")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let rail_theme = get_ci(&document, "railTheme")
            .and_then(Value::as_str)
            .map(RailTheme::parse)
            .unwrap_or(RailTheme::System);
        let rail_gradient_rings = get_ci(&document, "railGradientRings")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut rail_metric_accents = [RailAccent::Theme; RailMetric::COUNT];
        if let Some(entries) = get_ci(&document, "railMetricAccents").and_then(Value::as_array) {
            for (index, accent) in rail_metric_accents.iter_mut().enumerate() {
                if let Some(name) = entries.get(index).and_then(Value::as_str) {
                    *accent = RailAccent::parse(name);
                }
            }
        }
        let rail_music_accent = get_ci(&document, "railMusicAccent")
            .and_then(Value::as_str)
            .map(RailAccent::parse)
            .unwrap_or(RailAccent::Theme);
        let rail_settings_accent = get_ci(&document, "railSettingsAccent")
            .and_then(Value::as_str)
            .map(RailAccent::parse)
            .unwrap_or(RailAccent::Theme);
        let rail_dwell_ms = get_ci(&document, "railDwellMs")
            .and_then(Value::as_u64)
            .map(|value| clamp_rail_dwell_ms(value.min(u64::from(RAIL_DWELL_MAX_MS)) as u32))
            .unwrap_or(RAIL_DWELL_DEFAULT_MS);
        let rail_close_grace_ms = get_ci(&document, "railCloseGraceMs")
            .and_then(Value::as_u64)
            .map(|value| {
                clamp_rail_close_grace_ms(value.min(u64::from(RAIL_CLOSE_GRACE_MAX_MS)) as u32)
            })
            .unwrap_or(RAIL_CLOSE_GRACE_DEFAULT_MS);
        let rail_retract_ms = get_ci(&document, "railRetractMs")
            .and_then(Value::as_u64)
            .map(|value| clamp_rail_retract_ms(value.min(u64::from(RAIL_RETRACT_MAX_MS)) as u32))
            .unwrap_or(RAIL_RETRACT_DEFAULT_MS);
        let toast_duration_ms = get_ci(&document, "toastDurationMs")
            .and_then(Value::as_u64)
            .map(
                |value| clamp_toast_duration_ms(value.min(u64::from(TOAST_DURATION_MAX_MS)) as u32),
            )
            .unwrap_or(TOAST_DURATION_DEFAULT_MS);

        let update_latency_ms = get_ci(&document, "updateLatencyMs")
            .and_then(Value::as_u64)
            .map(
                |value| clamp_update_latency_ms(value.min(u64::from(UPDATE_LATENCY_MAX_MS)) as u32),
            )
            .unwrap_or(UPDATE_LATENCY_DEFAULT_MS);

        let health_alerts = parse_health_alerts(&document, &mut warnings);
        let schedules = parse_schedules(&document, &mut warnings);
        let protected_process_names = parse_protected_names(
            &document,
            "protectedProcessNames",
            &mut warnings,
            "protected process names",
        );
        let chart_selections = parse_chart_selections(&document);
        let chart_combo_styles = parse_chart_combo_styles(&document);
        let chart_zooms = parse_chart_zooms(&document);
        let chart_live_window_seconds = parse_chart_live_windows(&document);
        let chart_height_dip = get_ci(&document, "chartHeightDip")
            .and_then(Value::as_u64)
            .map(|value| clamp_chart_height_dip(value.min(u64::from(CHART_HEIGHT_MAX_DIP)) as u32))
            .unwrap_or(CHART_HEIGHT_DEFAULT_DIP);
        let chart_fill_direction = get_ci(&document, "chartFillDirection")
            .and_then(Value::as_str)
            .map(ChartFillDirection::parse)
            .unwrap_or(ChartFillDirection::FromLeft);
        let onboarding_seen = get_ci(&document, "onboardingSeen")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let whats_new_seen = get_ci(&document, "whatsNewSeen")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let retention_mode = get_ci(&document, "retentionMode")
            .and_then(Value::as_str)
            .map(RetentionMode::parse)
            .unwrap_or(RetentionMode::KeepAll);
        let boot_recorder_enabled = get_ci(&document, "bootRecorderEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let data_chart_modes = parse_data_chart_modes(&document);
        let icon_pack = get_ci(&document, "iconPack")
            .and_then(Value::as_str)
            .map(IconPack::parse)
            .unwrap_or(IconPack::Lucide);

        let app_ui_scale_percent = get_ci(&document, "appUiScalePercent")
            .and_then(Value::as_u64)
            .map(|value| {
                clamp_app_ui_scale_percent(value.min(u64::from(APP_UI_SCALE_MAX_PERCENT)) as u32)
            })
            .unwrap_or(APP_UI_SCALE_DEFAULT_PERCENT);
        let app_text_scale_percent =
            get_ci(&document, "appTextScalePercent")
                .and_then(Value::as_u64)
                .map(|value| {
                    clamp_app_text_scale_percent(
                        value.min(u64::from(APP_TEXT_SCALE_MAX_PERCENT)) as u32
                    )
                })
                .unwrap_or(APP_TEXT_SCALE_DEFAULT_PERCENT);
        let rail_text_scale_percent = get_ci(&document, "railTextScalePercent")
            .and_then(Value::as_u64)
            .map(|value| {
                clamp_rail_text_scale_percent(
                    value.min(u64::from(RAIL_TEXT_SCALE_MAX_PERCENT)) as u32
                )
            })
            .unwrap_or(RAIL_TEXT_SCALE_DEFAULT_PERCENT);

        SettingsLoadResult {
            settings: CleanerSettings {
                operations: selected,
                run_at_logon,
                theme,
                system_dark_amoled,
                close_to_tray,
                rail_enabled,
                rail_edge,
                rail_size_dip,
                rail_position_percent,
                rail_variant,
                rail_visual_style,
                rail_items,
                rail_music_autohide,
                rail_theme,
                rail_gradient_rings,
                rail_metric_accents,
                rail_music_accent,
                rail_settings_accent,
                rail_dwell_ms,
                rail_close_grace_ms,
                rail_retract_ms,
                toast_duration_ms,
                update_latency_ms,
                health_alerts,
                schedules,
                protected_process_names,
                chart_selections,
                chart_combo_styles,
                chart_zooms,
                chart_live_window_seconds,
                chart_height_dip,
                chart_fill_direction,
                onboarding_seen,
                whats_new_seen,
                retention_mode,
                boot_recorder_enabled,
                data_chart_modes,
                icon_pack,
                app_ui_scale_percent,
                app_text_scale_percent,
                rail_text_scale_percent,
            },
            warning: if warnings.is_empty() {
                None
            } else {
                Some(warnings.join(" "))
            },
        }
    }

    fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
        if let Some(message) = self.read_only.lock().unwrap().clone() {
            return Err(SettingsStoreError::new(message));
        }
        let mut document = Map::new();
        document.insert(
            "version".to_string(),
            json!(JsonSettingsStore::CURRENT_VERSION),
        );
        document.insert(
            "operations".to_string(),
            Value::Array(
                settings
                    .operations
                    .iter()
                    .map(|operation| Value::String(operation.name().to_string()))
                    .collect(),
            ),
        );
        document.insert("runAtLogon".to_string(), json!(settings.run_at_logon));
        document.insert("theme".to_string(), json!(settings.theme.name()));
        document.insert(
            "systemDarkAmoled".to_string(),
            json!(settings.system_dark_amoled),
        );
        document.insert("closeToTray".to_string(), json!(settings.close_to_tray));
        document.insert("railEnabled".to_string(), json!(settings.rail_enabled));
        document.insert(
            "appUiScalePercent".to_string(),
            json!(clamp_app_ui_scale_percent(settings.app_ui_scale_percent)),
        );
        document.insert(
            "appTextScalePercent".to_string(),
            json!(clamp_app_text_scale_percent(
                settings.app_text_scale_percent
            )),
        );
        document.insert(
            "railTextScalePercent".to_string(),
            json!(clamp_rail_text_scale_percent(
                settings.rail_text_scale_percent
            )),
        );
        document.insert("railEdge".to_string(), json!(settings.rail_edge.name()));
        document.insert(
            "railSizeDip".to_string(),
            json!(settings
                .rail_size_dip
                .clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP)),
        );
        document.insert(
            "railPositionPercent".to_string(),
            json!(clamp_rail_position_percent(u32::from(
                settings.rail_position_percent
            ))),
        );
        document.insert(
            "railVariant".to_string(),
            json!(settings.rail_variant.name()),
        );
        document.insert(
            "railVisualStyle".to_string(),
            json!(settings.rail_visual_style.name()),
        );
        document.insert(
            "railItems".to_string(),
            Value::Array(
                normalize_rail_items(&settings.rail_items)
                    .into_iter()
                    .map(|metric| Value::String(metric.name().to_string()))
                    .collect(),
            ),
        );
        document.insert(
            "railMusicAutohide".to_string(),
            json!(settings.rail_music_autohide),
        );
        document.insert("railTheme".to_string(), json!(settings.rail_theme.name()));
        document.insert(
            "railGradientRings".to_string(),
            json!(settings.rail_gradient_rings),
        );
        document.insert(
            "railMetricAccents".to_string(),
            Value::Array(
                settings
                    .rail_metric_accents
                    .iter()
                    .map(|accent| Value::String(accent.name().to_string()))
                    .collect(),
            ),
        );
        document.insert(
            "railMusicAccent".to_string(),
            json!(settings.rail_music_accent.name()),
        );
        document.insert(
            "railSettingsAccent".to_string(),
            json!(settings.rail_settings_accent.name()),
        );
        document.insert(
            "railDwellMs".to_string(),
            json!(clamp_rail_dwell_ms(settings.rail_dwell_ms)),
        );
        document.insert(
            "railCloseGraceMs".to_string(),
            json!(clamp_rail_close_grace_ms(settings.rail_close_grace_ms)),
        );
        document.insert(
            "railRetractMs".to_string(),
            json!(clamp_rail_retract_ms(settings.rail_retract_ms)),
        );
        document.insert(
            "toastDurationMs".to_string(),
            json!(clamp_toast_duration_ms(settings.toast_duration_ms)),
        );
        document.insert(
            "updateLatencyMs".to_string(),
            json!(clamp_update_latency_ms(settings.update_latency_ms)),
        );
        document.insert("iconPack".to_string(), json!(settings.icon_pack.name()));
        document.insert(
            "healthAlerts".to_string(),
            health_alerts_to_value(&settings.health_alerts),
        );
        document.insert(
            "schedules".to_string(),
            Value::Array(settings.schedules.iter().map(schedule_to_value).collect()),
        );
        document.insert(
            "protectedProcessNames".to_string(),
            Value::Array(
                settings
                    .protected_process_names
                    .iter()
                    .map(|name| Value::String(name.clone()))
                    .collect(),
            ),
        );
        document.insert(
            "chartSelections".to_string(),
            Value::Array(
                settings
                    .chart_selections
                    .iter()
                    .map(chart_selection_to_value)
                    .collect(),
            ),
        );
        document.insert(
            "chartComboStyles".to_string(),
            Value::Array(
                settings
                    .chart_combo_styles
                    .iter()
                    .map(|styles| chart_combo_styles_to_value(styles))
                    .collect(),
            ),
        );
        document.insert(
            "chartZooms".to_string(),
            Value::Array(
                settings
                    .chart_zooms
                    .iter()
                    .map(|window| chart_window_to_value(*window))
                    .collect(),
            ),
        );
        document.insert(
            "chartLiveWindowSeconds".to_string(),
            Value::Array(
                settings
                    .chart_live_window_seconds
                    .iter()
                    .map(|seconds| json!(clamp_chart_live_window_seconds(*seconds)))
                    .collect(),
            ),
        );
        document.insert(
            "chartHeightDip".to_string(),
            json!(clamp_chart_height_dip(settings.chart_height_dip)),
        );
        document.insert(
            "chartFillDirection".to_string(),
            json!(settings.chart_fill_direction.key()),
        );
        document.insert(
            "onboardingSeen".to_string(),
            json!(settings.onboarding_seen),
        );
        document.insert("whatsNewSeen".to_string(), json!(settings.whats_new_seen));
        document.insert(
            "retentionMode".to_string(),
            json!(settings.retention_mode.key()),
        );
        document.insert(
            "bootRecorderEnabled".to_string(),
            json!(settings.boot_recorder_enabled),
        );
        document.insert(
            "dataChartModes".to_string(),
            Value::Array(
                settings
                    .data_chart_modes
                    .iter()
                    .map(
                        |mode| match mode.as_deref().and_then(normalize_data_chart_mode_name) {
                            Some(name) => Value::String(name.to_string()),
                            None => Value::Null,
                        },
                    )
                    .collect(),
            ),
        );

        let json_text = serde_json::to_string_pretty(&Value::Object(document))
            .map_err(|error| SettingsStoreError::new(error.to_string()))?;

        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|error| SettingsStoreError::new(error.to_string()))?;
            }
        }

        let temporary = self.path.with_file_name(format!(
            "{}.tmp",
            self.path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "settings.json".to_string())
        ));

        fs::write(&temporary, json_text).map_err(|error| {
            SettingsStoreError::new(format!("The settings file could not be written: {error}"))
        })?;

        fs::rename(&temporary, &self.path).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            SettingsStoreError::new(format!("The settings file could not be replaced: {error}"))
        })
    }
}

fn parse_bool_field(
    value: &Value,
    key: &str,
    default: bool,
    warnings: &mut Vec<String>,
    label: &str,
) -> bool {
    match get_ci(value, key) {
        None => default,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            warnings.push(format!(
                "The {label} is not true or false; the default is in use."
            ));
            default
        }
    }
}

fn parse_percent_field(
    value: &Value,
    key: &str,
    default: f32,
    warnings: &mut Vec<String>,
    label: &str,
) -> f32 {
    match get_ci(value, key) {
        None => default,
        Some(field) => match field.as_f64() {
            Some(number) if number.is_finite() && (0.0..=100.0).contains(&number) => number as f32,
            _ => {
                warnings.push(format!(
                    "The {label} is not a percentage from 0 to 100; the default is in use."
                ));
                default
            }
        },
    }
}

fn parse_cooldown_minutes(
    value: &Value,
    key: &str,
    default: u32,
    warnings: &mut Vec<String>,
    label: &str,
) -> u32 {
    let minutes = match get_ci(value, key) {
        None => return default,
        Some(field) => field.as_u64(),
    };
    match minutes.and_then(|number| u32::try_from(number).ok()) {
        Some(minutes) => minutes,
        None => {
            warnings.push(format!(
                "The {label} is not a whole number of minutes; the default is in use."
            ));
            default
        }
    }
}

fn parse_quiet_window(value: &Value, warnings: &mut Vec<String>) -> Option<QuietWindow> {
    let Some(field) = get_ci(value, "quietWindow") else {
        return None;
    };
    if field.is_null() {
        return None;
    }
    if !field.is_object() {
        warnings.push(
            "The quiet window in the settings file is not an object and was ignored.".to_string(),
        );
        return None;
    }

    let minute = |key: &str| -> Option<u16> {
        let number = get_ci(field, key)?.as_u64()?;
        let minute = u16::try_from(number).ok()?;
        (minute < QuietWindow::MINUTES_PER_DAY).then_some(minute)
    };

    match (minute("startMinute"), minute("endMinute")) {
        (Some(start_minute), Some(end_minute)) => Some(QuietWindow {
            start_minute,
            end_minute,
        }),
        _ => {
            warnings
                .push("The quiet window needs a start and end minute and was ignored.".to_string());
            None
        }
    }
}

fn parse_health_alerts(document: &Value, warnings: &mut Vec<String>) -> HealthAlertSettings {
    let defaults = HealthAlertSettings::default_settings();
    let Some(value) = get_ci(document, "healthAlerts") else {
        return defaults;
    };
    if !value.is_object() {
        warnings.push(
            "The health alert settings are not an object; the defaults are in use.".to_string(),
        );
        return defaults;
    }

    HealthAlertSettings {
        enabled: parse_bool_field(
            value,
            "enabled",
            defaults.enabled,
            warnings,
            "health alerts enabled flag",
        ),
        memory_used_threshold_percent: parse_percent_field(
            value,
            "memoryUsedThresholdPercent",
            defaults.memory_used_threshold_percent,
            warnings,
            "memory pressure threshold",
        ),
        disk_free_threshold_percent: parse_percent_field(
            value,
            "diskFreeThresholdPercent",
            defaults.disk_free_threshold_percent,
            warnings,
            "low disk threshold",
        ),
        battery_low_threshold_percent: parse_percent_field(
            value,
            "batteryLowThresholdPercent",
            defaults.battery_low_threshold_percent,
            warnings,
            "battery low threshold",
        ),
        battery_health_threshold_percent: parse_percent_field(
            value,
            "batteryHealthThresholdPercent",
            defaults.battery_health_threshold_percent,
            warnings,
            "battery health threshold",
        ),
        memory_used_hysteresis: parse_percent_field(
            value,
            "memoryUsedHysteresis",
            defaults.memory_used_hysteresis,
            warnings,
            "memory pressure hysteresis",
        ),
        disk_free_hysteresis: parse_percent_field(
            value,
            "diskFreeHysteresis",
            defaults.disk_free_hysteresis,
            warnings,
            "low disk hysteresis",
        ),
        battery_low_hysteresis: parse_percent_field(
            value,
            "batteryLowHysteresis",
            defaults.battery_low_hysteresis,
            warnings,
            "battery low hysteresis",
        ),
        battery_health_hysteresis: parse_percent_field(
            value,
            "batteryHealthHysteresis",
            defaults.battery_health_hysteresis,
            warnings,
            "battery health hysteresis",
        ),
        cooldown_minutes: parse_cooldown_minutes(
            value,
            "cooldownMinutes",
            defaults.cooldown_minutes,
            warnings,
            "alert cooldown",
        ),
        tray_notifications: parse_bool_field(
            value,
            "trayNotifications",
            defaults.tray_notifications,
            warnings,
            "tray notifications flag",
        ),
        quiet_mode_manual: parse_bool_field(
            value,
            "quietModeManual",
            defaults.quiet_mode_manual,
            warnings,
            "quiet mode setting",
        ),
        quiet_window: parse_quiet_window(value, warnings),
    }
}

fn health_alerts_to_value(settings: &HealthAlertSettings) -> Value {
    let mut object = Map::new();
    object.insert("enabled".to_string(), json!(settings.enabled));
    object.insert(
        "memoryUsedThresholdPercent".to_string(),
        json!(settings.memory_used_threshold_percent),
    );
    object.insert(
        "diskFreeThresholdPercent".to_string(),
        json!(settings.disk_free_threshold_percent),
    );
    object.insert(
        "batteryLowThresholdPercent".to_string(),
        json!(settings.battery_low_threshold_percent),
    );
    object.insert(
        "batteryHealthThresholdPercent".to_string(),
        json!(settings.battery_health_threshold_percent),
    );
    object.insert(
        "memoryUsedHysteresis".to_string(),
        json!(settings.memory_used_hysteresis),
    );
    object.insert(
        "diskFreeHysteresis".to_string(),
        json!(settings.disk_free_hysteresis),
    );
    object.insert(
        "batteryLowHysteresis".to_string(),
        json!(settings.battery_low_hysteresis),
    );
    object.insert(
        "batteryHealthHysteresis".to_string(),
        json!(settings.battery_health_hysteresis),
    );
    object.insert(
        "cooldownMinutes".to_string(),
        json!(settings.cooldown_minutes),
    );
    object.insert(
        "trayNotifications".to_string(),
        json!(settings.tray_notifications),
    );
    object.insert(
        "quietModeManual".to_string(),
        json!(settings.quiet_mode_manual),
    );
    let quiet_window = match settings.quiet_window {
        Some(window) => {
            let mut quiet = Map::new();
            quiet.insert("startMinute".to_string(), json!(window.start_minute));
            quiet.insert("endMinute".to_string(), json!(window.end_minute));
            Value::Object(quiet)
        }
        None => Value::Null,
    };
    object.insert("quietWindow".to_string(), quiet_window);
    Value::Object(object)
}

fn parse_protected_names(
    value: &Value,
    key: &str,
    warnings: &mut Vec<String>,
    label: &str,
) -> Vec<String> {
    let Some(field) = get_ci(value, key) else {
        return Vec::new();
    };
    let Some(items) = field.as_array() else {
        warnings.push(format!("The {label} are not a list and were ignored."));
        return Vec::new();
    };

    let mut names: Vec<String> = Vec::new();
    let mut ignored = false;
    for item in items {
        match item.as_str() {
            Some(name) if !name.trim().is_empty() => names.push(name.to_string()),
            _ => ignored = true,
        }
    }
    if ignored {
        warnings.push(format!(
            "Some {label} are not valid names and were ignored."
        ));
    }
    names
}

fn parse_schedule_trigger(value: &Value) -> Option<ScheduleTrigger> {
    let trigger = get_ci(value, "trigger")?;
    if !trigger.is_object() {
        return None;
    }
    let kind = get_ci(trigger, "kind").and_then(Value::as_str)?;
    let normalized: String = kind
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "signin" => Some(ScheduleTrigger::SignIn),
        "interval" => {
            let minutes = get_ci(trigger, "minutes").and_then(Value::as_u64)?;
            let minutes = u32::try_from(minutes).ok()?;
            if minutes == 0 {
                return None;
            }
            Some(ScheduleTrigger::Interval { minutes })
        }
        "lowmemory" => {
            let percent = get_ci(trigger, "thresholdPercent").and_then(Value::as_f64)?;
            if !percent.is_finite() || percent <= 0.0 || percent > 100.0 {
                return None;
            }
            Some(ScheduleTrigger::LowMemory {
                threshold_percent: percent as f32,
            })
        }
        _ => None,
    }
}

fn schedule_trigger_to_value(trigger: ScheduleTrigger) -> Value {
    let mut object = Map::new();
    match trigger {
        ScheduleTrigger::SignIn => {
            object.insert("kind".to_string(), json!("sign-in"));
        }
        ScheduleTrigger::Interval { minutes } => {
            object.insert("kind".to_string(), json!("interval"));
            object.insert("minutes".to_string(), json!(minutes));
        }
        ScheduleTrigger::LowMemory { threshold_percent } => {
            object.insert("kind".to_string(), json!("low-memory"));
            object.insert("thresholdPercent".to_string(), json!(threshold_percent));
        }
    }
    Value::Object(object)
}

fn parse_schedule_operations(
    value: &Value,
    warnings: &mut Vec<String>,
    id: &str,
) -> Vec<MemoryOperation> {
    let Some(field) = get_ci(value, "operations") else {
        warnings.push(format!(
            "The cleanup schedule {id} has no operations list and was ignored."
        ));
        return Vec::new();
    };
    let Some(items) = field.as_array() else {
        warnings.push(format!(
            "The operations for cleanup schedule {id} are not a list and were ignored."
        ));
        return Vec::new();
    };

    let mut operations: Vec<MemoryOperation> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    for item in items {
        let Some(name) = item.as_str() else {
            continue;
        };
        if name.trim().is_empty() {
            continue;
        }
        if let Some(operation) = MemoryOperation::parse(name) {
            if !operations.contains(&operation) {
                operations.push(operation);
            }
        } else {
            dropped.push(name.to_string());
        }
    }
    if !dropped.is_empty() {
        warnings.push(format!(
            "Cleanup schedule {id} has unrecognised operations that were ignored: {}.",
            dropped.join(", ")
        ));
    }
    MemoryOperationCatalog::in_execution_order(&operations)
}

fn parse_last_run_ms(value: &Value, warnings: &mut Vec<String>, id: &str) -> Option<u64> {
    match get_ci(value, "lastRunMs") {
        None | Some(Value::Null) => None,
        Some(field) => match field.as_u64() {
            Some(ms) => Some(ms),
            None => {
                warnings.push(format!(
                    "The last run time for cleanup schedule {id} is not valid and was ignored."
                ));
                None
            }
        },
    }
}

fn parse_schedule(value: &Value, warnings: &mut Vec<String>) -> Option<CleanupSchedule> {
    if !value.is_object() {
        warnings.push("A cleanup schedule entry is not an object and was ignored.".to_string());
        return None;
    }

    let id = match get_ci(value, "id").and_then(Value::as_str) {
        Some(id) if !id.trim().is_empty() => id.to_string(),
        _ => {
            warnings.push("A cleanup schedule has no id and was ignored.".to_string());
            return None;
        }
    };

    let name = match get_ci(value, "name").and_then(Value::as_str) {
        Some(name) if !name.trim().is_empty() => name.to_string(),
        _ => {
            warnings.push(format!(
                "The cleanup schedule {id} has no name and was ignored."
            ));
            return None;
        }
    };

    let Some(trigger) = parse_schedule_trigger(value) else {
        warnings.push(format!(
            "The cleanup schedule {id} has no usable trigger and was ignored."
        ));
        return None;
    };

    let operations = parse_schedule_operations(value, warnings, &id);
    let enabled = parse_bool_field(
        value,
        "enabled",
        false,
        warnings,
        "cleanup schedule enabled flag",
    );
    let protected_process_names = parse_protected_names(
        value,
        "protectedProcessNames",
        warnings,
        "protected process names",
    );
    let cooldown_minutes =
        parse_cooldown_minutes(value, "cooldownMinutes", 0, warnings, "schedule cooldown");
    let last_run_ms = parse_last_run_ms(value, warnings, &id);

    Some(CleanupSchedule {
        id,
        name,
        operations,
        trigger,
        enabled,
        protected_process_names,
        cooldown_minutes,
        last_run_ms,
    })
}

fn parse_schedules(document: &Value, warnings: &mut Vec<String>) -> Vec<CleanupSchedule> {
    let Some(field) = get_ci(document, "schedules") else {
        return Vec::new();
    };
    let Some(items) = field.as_array() else {
        warnings.push("The cleanup schedules are not a list and were ignored.".to_string());
        return Vec::new();
    };

    let mut schedules: Vec<CleanupSchedule> = Vec::new();
    for item in items {
        let Some(schedule) = parse_schedule(item, warnings) else {
            continue;
        };
        if schedules.iter().any(|existing| existing.id == schedule.id) {
            warnings.push(format!(
                "A cleanup schedule {} appears more than once; the duplicate was ignored.",
                schedule.id
            ));
        } else {
            schedules.push(schedule);
        }
    }
    schedules
}

fn schedule_to_value(schedule: &CleanupSchedule) -> Value {
    let mut object = Map::new();
    object.insert("id".to_string(), json!(schedule.id.as_str()));
    object.insert("name".to_string(), json!(schedule.name.as_str()));
    object.insert(
        "operations".to_string(),
        Value::Array(
            schedule
                .operations
                .iter()
                .map(|operation| Value::String(operation.name().to_string()))
                .collect(),
        ),
    );
    object.insert(
        "trigger".to_string(),
        schedule_trigger_to_value(schedule.trigger),
    );
    object.insert("enabled".to_string(), json!(schedule.enabled));
    object.insert(
        "protectedProcessNames".to_string(),
        Value::Array(
            schedule
                .protected_process_names
                .iter()
                .map(|name| Value::String(name.clone()))
                .collect(),
        ),
    );
    object.insert(
        "cooldownMinutes".to_string(),
        json!(schedule.cooldown_minutes),
    );
    object.insert(
        "lastRunMs".to_string(),
        match schedule.last_run_ms {
            Some(value) => json!(value),
            None => Value::Null,
        },
    );
    Value::Object(object)
}

/// Finds a property name without regard to case, matching the original reader.
/// Drops unknown or duplicate rail items while keeping the caller's order;
/// an empty list falls back to every item so the rail is never empty.
fn normalize_rail_items(items: &[RailMetric]) -> Vec<RailMetric> {
    let mut normalized = Vec::with_capacity(RailMetric::COUNT);
    for metric in items {
        if !normalized.contains(metric) {
            normalized.push(*metric);
        }
    }
    if normalized.is_empty() {
        normalized.extend(RailMetric::ALL);
    }
    normalized
}

fn parse_chart_selections(document: &Value) -> [ChartSelectionSetting; CHART_PAGE_COUNT] {
    let Some(entries) = get_ci(document, "chartSelections").and_then(Value::as_array) else {
        return std::array::from_fn(|_| ChartSelectionSetting::default());
    };
    std::array::from_fn(|index| {
        let Some(entry) = entries.get(index).filter(|entry| entry.is_object()) else {
            return ChartSelectionSetting::default();
        };
        let range = get_ci(entry, "range")
            .and_then(Value::as_str)
            .and_then(Range::parse)
            .unwrap_or(Range::Live);
        let presentation = get_ci(entry, "presentation")
            .and_then(Value::as_str)
            .and_then(normalize_chart_presentation_name)
            .map(str::to_string);
        ChartSelectionSetting {
            range,
            presentation,
        }
    })
}

fn parse_chart_combo_styles(document: &Value) -> [Vec<ChartComboStyleSetting>; CHART_PAGE_COUNT] {
    let mut styles: [Vec<ChartComboStyleSetting>; CHART_PAGE_COUNT] =
        std::array::from_fn(|_| Vec::new());
    let Some(entries) = get_ci(document, "chartComboStyles").and_then(Value::as_array) else {
        return styles;
    };
    for (index, slot) in styles.iter_mut().enumerate() {
        let Some(page_entries) = entries.get(index).and_then(Value::as_array) else {
            continue;
        };
        for entry in page_entries {
            let Some(metric) = get_ci(entry, "metric").and_then(Value::as_str) else {
                continue;
            };
            let metric = metric.trim();
            if metric.is_empty() {
                continue;
            }
            let Some(style) = get_ci(entry, "style")
                .and_then(Value::as_str)
                .and_then(ComboLayerStyle::parse)
            else {
                continue;
            };
            let overlay = match get_ci(entry, "overlay") {
                None | Some(Value::Null) => None,
                Some(Value::String(value)) => match ComboLayerStyle::parse(value) {
                    Some(overlay) if overlay != style => Some(overlay),
                    _ => continue,
                },
                Some(_) => continue,
            };
            if let Some(existing) = slot
                .iter_mut()
                .find(|item| item.metric.eq_ignore_ascii_case(metric))
            {
                existing.style = style;
                existing.overlay = overlay;
            } else {
                slot.push(ChartComboStyleSetting {
                    metric: metric.to_string(),
                    style,
                    overlay,
                });
            }
        }
    }
    styles
}

fn chart_combo_styles_to_value(styles: &[ChartComboStyleSetting]) -> Value {
    Value::Array(
        styles
            .iter()
            .map(|entry| {
                let mut object = Map::new();
                let metric = entry.metric.trim();
                if metric.is_empty() {
                    return Value::Null;
                }
                object.insert("metric".to_string(), json!(metric));
                object.insert("style".to_string(), json!(entry.style.label()));
                object.insert(
                    "overlay".to_string(),
                    match entry.overlay.filter(|overlay| *overlay != entry.style) {
                        Some(style) => json!(style.label()),
                        None => Value::Null,
                    },
                );
                Value::Object(object)
            })
            .filter(|value| !value.is_null())
            .collect(),
    )
}

fn parse_chart_zooms(document: &Value) -> [Option<ChartWindowSetting>; CHART_PAGE_COUNT] {
    let mut zooms = [None; CHART_PAGE_COUNT];
    let Some(entries) = get_ci(document, "chartZooms").and_then(Value::as_array) else {
        return zooms;
    };
    for (index, slot) in zooms.iter_mut().enumerate() {
        if let Some(entry) = entries.get(index) {
            *slot = parse_chart_window(entry);
        }
    }
    zooms
}

fn parse_chart_live_windows(document: &Value) -> [u32; CHART_PAGE_COUNT] {
    let mut windows = [CHART_LIVE_WINDOW_DEFAULT_SECONDS; CHART_PAGE_COUNT];
    let Some(entries) = get_ci(document, "chartLiveWindowSeconds").and_then(Value::as_array) else {
        return windows;
    };
    for (index, slot) in windows.iter_mut().enumerate() {
        if let Some(value) = entries.get(index).and_then(Value::as_u64) {
            let seconds = value.min(u64::from(CHART_LIVE_WINDOW_MAX_SECONDS)) as u32;
            *slot = clamp_chart_live_window_seconds(seconds);
        }
    }
    windows
}

fn parse_chart_window(value: &Value) -> Option<ChartWindowSetting> {
    if !value.is_object() {
        return None;
    }
    let start = get_ci(value, "start")?.as_f64()?;
    let end = get_ci(value, "end")?.as_f64()?;
    ChartWindowSetting { start, end }.normalized()
}

fn parse_data_chart_modes(document: &Value) -> [Option<String>; DATA_CHART_SECTION_COUNT] {
    let mut modes = std::array::from_fn(|_| None);
    let Some(entries) = get_ci(document, "dataChartModes").and_then(Value::as_array) else {
        return modes;
    };
    for (index, slot) in modes.iter_mut().enumerate() {
        *slot = entries
            .get(index)
            .and_then(Value::as_str)
            .and_then(normalize_data_chart_mode_name)
            .map(str::to_string);
    }
    modes
}

fn chart_selection_to_value(setting: &ChartSelectionSetting) -> Value {
    let mut object = Map::new();
    object.insert("range".to_string(), json!(setting.range.name()));
    let presentation = setting
        .presentation
        .as_deref()
        .and_then(normalize_chart_presentation_name);
    object.insert(
        "presentation".to_string(),
        match presentation {
            Some(name) => Value::String(name.to_string()),
            None => Value::Null,
        },
    );
    Value::Object(object)
}

fn chart_window_to_value(window: Option<ChartWindowSetting>) -> Value {
    match window.and_then(ChartWindowSetting::normalized) {
        Some(window) => {
            let mut object = Map::new();
            object.insert("start".to_string(), json!(window.start));
            object.insert("end".to_string(), json!(window.end));
            Value::Object(object)
        }
        None => Value::Null,
    }
}

/// Reads the saved rail item order, falling back to all items when absent.
fn parse_rail_items(document: &Value) -> Vec<RailMetric> {
    let Some(value) = get_ci(document, "railItems") else {
        return RailMetric::ALL.to_vec();
    };
    let Some(entries) = value.as_array() else {
        return RailMetric::ALL.to_vec();
    };
    let items: Vec<RailMetric> = entries
        .iter()
        .filter_map(Value::as_str)
        .filter_map(RailMetric::parse)
        .collect();
    normalize_rail_items(&items)
}

/// Finds a property name without regard to case, matching the original reader.
fn get_ci<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    let object = value.as_object()?;
    for (key, item) in object {
        if key.eq_ignore_ascii_case(name) {
            return Some(item);
        }
    }
    None
}

/// Removes `//` and `/* */` comments and trailing commas outside string literals so a
/// hand-edited settings file still reads.
fn strip_comments_and_trailing_commas(text: &str) -> String {
    let source: Vec<char> = text.chars().collect();
    let mut without_comments = String::with_capacity(text.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;

    while index < source.len() {
        let current = source[index];
        if in_string {
            without_comments.push(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if current == '"' {
            in_string = true;
            without_comments.push(current);
            index += 1;
            continue;
        }

        if current == '/' && index + 1 < source.len() && source[index + 1] == '/' {
            index += 2;
            while index < source.len() && source[index] != '\n' {
                index += 1;
            }
            continue;
        }

        if current == '/' && index + 1 < source.len() && source[index + 1] == '*' {
            index += 2;
            while index + 1 < source.len() && !(source[index] == '*' && source[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(source.len());
            continue;
        }

        without_comments.push(current);
        index += 1;
    }

    let cleaned: Vec<char> = without_comments.chars().collect();
    let mut result = String::with_capacity(cleaned.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;

    while index < cleaned.len() {
        let current = cleaned[index];

        if in_string {
            result.push(current);
            if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if current == '"' {
            in_string = true;
            result.push(current);
            index += 1;
            continue;
        }

        if current == ',' {
            let mut look = index + 1;
            while look < cleaned.len() && cleaned[look].is_whitespace() {
                look += 1;
            }
            if look < cleaned.len() && (cleaned[look] == '}' || cleaned[look] == ']') {
                index += 1;
                continue;
            }
        }

        result.push(current);
        index += 1;
    }

    result
}

/// The settings in force, and the one place that writes them.
pub struct SettingsSession {
    store: Box<dyn SettingsStore>,
    state: Mutex<SessionState>,
    subscribers: Mutex<Vec<Box<dyn Fn(&CleanerSettings) + Send + Sync>>>,
}

struct SessionState {
    current: CleanerSettings,
    load_warning: Option<String>,
}

impl SettingsSession {
    pub fn new(store: Box<dyn SettingsStore>) -> Self {
        Self {
            store,
            state: Mutex::new(SessionState {
                current: CleanerSettings::default_settings(),
                load_warning: None,
            }),
            subscribers: Mutex::new(Vec::new()),
        }
    }

    /// The settings in force.
    pub fn current(&self) -> CleanerSettings {
        self.state.lock().unwrap().current.clone()
    }

    /// The persisted timeline fill direction under the current settings.
    pub fn chart_fill_direction(&self) -> ChartFillDirection {
        self.state.lock().unwrap().current.chart_fill_direction
    }

    /// What was wrong with the stored settings, shown once at startup.
    pub fn load_warning(&self) -> Option<String> {
        self.state.lock().unwrap().load_warning.clone()
    }

    /// Reads the stored settings. Never fails for a bad file.
    pub fn load(&self) {
        let loaded = self.store.load();
        let mut state = self.state.lock().unwrap();
        state.current = loaded.settings;
        state.load_warning = loaded.warning;
    }

    /// Registers a handler run after a change has been written and applied.
    pub fn subscribe(&self, handler: impl Fn(&CleanerSettings) + Send + Sync + 'static) {
        self.subscribers.lock().unwrap().push(Box::new(handler));
    }

    /// Applies a change to the current settings and writes the result. A change that
    /// cannot be written is not applied.
    pub fn change(
        &self,
        change: impl FnOnce(&CleanerSettings) -> CleanerSettings,
    ) -> Result<(), SettingsStoreError> {
        let next = {
            let mut state = self.state.lock().unwrap();
            let next = change(&state.current);
            self.store.save(&next)?;
            state.current = next.clone();
            next
        };

        let subscribers = self.subscribers.lock().unwrap();
        for handler in subscribers.iter() {
            handler(&next);
        }

        Ok(())
    }
}

/// The current selection named as the preset it matches, if any.
pub fn current_preset(settings: &CleanerSettings) -> crate::operations::CleanupPreset {
    CleanupPresetCatalog::name_for(&settings.operations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "norlith-tests-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn file(&self) -> PathBuf {
            self.path.join("settings.json")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn a_missing_file_gives_the_defaults_without_a_warning() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(!result.settings.run_at_logon);
        assert!(result.warning.is_none());
    }

    #[test]
    fn settings_survive_a_save_and_a_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                operations: vec![
                    MemoryOperation::WorkingSets,
                    MemoryOperation::LowPriorityStandbyList,
                ],
                run_at_logon: true,
                theme: AppTheme::Dark,
                close_to_tray: true,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![
                MemoryOperation::LowPriorityStandbyList,
                MemoryOperation::WorkingSets
            ]
        );
        assert!(result.settings.run_at_logon);
        assert_eq!(result.settings.theme, AppTheme::Dark);
        assert!(result.settings.close_to_tray);
        assert!(result.warning.is_none());
    }

    #[test]
    fn chart_view_and_data_chart_modes_survive_a_save_and_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let mut saved = CleanerSettings::default_settings();
        saved.chart_selections[0] = ChartSelectionSetting {
            range: Range::Week,
            presentation: Some("Bars".to_string()),
        };
        saved.chart_selections[2] = ChartSelectionSetting {
            range: Range::Day,
            presentation: Some("Petals".to_string()),
        };
        saved.chart_zooms[0] = Some(ChartWindowSetting {
            start: 0.25,
            end: 0.75,
        });
        saved.chart_zooms[2] = Some(ChartWindowSetting {
            start: 0.0,
            end: 0.5,
        });
        saved.data_chart_modes[2] = Some("Petals".to_string());
        saved.data_chart_modes[9] = Some("List".to_string());
        store.save(&saved).unwrap();

        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.chart_selections, saved.chart_selections);
        assert_eq!(result.settings.chart_zooms, saved.chart_zooms);
        assert_eq!(result.settings.data_chart_modes, saved.data_chart_modes);
    }

    #[test]
    fn missing_or_invalid_chart_view_settings_fall_back_without_warnings() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "operations": ["StandbyList"],
                "chartSelections": [
                    {"range": "day", "presentation": "bars"},
                    {"range": "Bogus", "presentation": "Nope"},
                    "not an object"
                ],
                "chartZooms": [
                    {"start": 0.2, "end": 0.8},
                    {"start": 0.8, "end": 0.2},
                    {"start": -0.5, "end": 0.5},
                    {"start": 1.5, "end": 2.0},
                    {"start": "bad", "end": 0.5}
                ],
                "dataChartModes": ["line", "Bogus", null, 42]
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(
            result.settings.chart_selections[0],
            ChartSelectionSetting {
                range: Range::Day,
                presentation: Some("Bars".to_string()),
            }
        );
        assert_eq!(
            result.settings.chart_selections[1],
            ChartSelectionSetting::default()
        );
        assert_eq!(
            result.settings.chart_selections[2],
            ChartSelectionSetting::default()
        );
        assert_eq!(
            result.settings.chart_zooms[0],
            Some(ChartWindowSetting {
                start: 0.2,
                end: 0.8,
            })
        );
        assert_eq!(result.settings.chart_zooms[1], None);
        assert_eq!(result.settings.chart_zooms[2], None);
        assert_eq!(result.settings.chart_zooms[3], None);
        assert_eq!(result.settings.chart_zooms[4], None);
        assert_eq!(
            result.settings.data_chart_modes[0],
            Some("Line".to_string())
        );
        assert_eq!(result.settings.data_chart_modes[1], None);
        assert_eq!(result.settings.data_chart_modes[2], None);
        assert_eq!(result.settings.data_chart_modes[3], None);
    }

    #[test]
    fn chart_combo_styles_round_trip_and_invalid_entries_fall_back() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let mut saved = CleanerSettings::default_settings();
        saved.chart_combo_styles[1] = vec![
            ChartComboStyleSetting {
                metric: "cpu.total".to_string(),
                style: ComboLayerStyle::Bars,
                overlay: None,
            },
            ChartComboStyleSetting {
                metric: "cpu.kernel".to_string(),
                style: ComboLayerStyle::Area,
                overlay: None,
            },
        ];
        saved.chart_combo_styles[5] = vec![ChartComboStyleSetting {
            metric: "npu.utilization".to_string(),
            style: ComboLayerStyle::Bars,
            overlay: Some(ComboLayerStyle::Line),
        }];
        store.save(&saved).unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartComboStyles\""));
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.chart_combo_styles, saved.chart_combo_styles);

        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "chartComboStyles": [
                [{"metric": "cpu.total", "style": "Bars", "overlay": null}],
                [
                    {"metric": "cpu.total", "style": "Bars"},
                    {"metric": "cpu.kernel", "style": "Bogus"},
                    {"metric": "cpu.user", "style": "Line", "overlay": "Line"},
                    {"metric": "", "style": "Area"}
                ],
                "bad"
            ] }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert!(result.warning.is_none());
        let loaded = result.settings.chart_combo_styles;
        assert_eq!(loaded[0].len(), 1);
        assert_eq!(loaded[0][0].metric, "cpu.total");
        assert_eq!(loaded[0][0].style, ComboLayerStyle::Bars);
        assert_eq!(loaded[0][0].overlay, None);
        assert_eq!(loaded[1].len(), 1);
        assert_eq!(loaded[1][0].metric, "cpu.total");
        assert!(loaded[2].is_empty());
        assert!(loaded[3].is_empty());
    }

    #[test]
    fn chart_combo_styles_are_independent_per_metric_and_page() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let mut saved = CleanerSettings::default_settings();
        saved.chart_combo_styles[2] = vec![
            ChartComboStyleSetting {
                metric: "memory.used".to_string(),
                style: ComboLayerStyle::Line,
                overlay: None,
            },
            ChartComboStyleSetting {
                metric: "memory.available".to_string(),
                style: ComboLayerStyle::Dots,
                overlay: None,
            },
        ];
        saved.chart_combo_styles[3] = vec![ChartComboStyleSetting {
            metric: "gpu.engine.max".to_string(),
            style: ComboLayerStyle::Dotted,
            overlay: None,
        }];
        store.save(&saved).unwrap();
        let loaded = store.load().settings;
        assert_eq!(loaded.chart_combo_styles[2][0].style, ComboLayerStyle::Line);
        assert_eq!(loaded.chart_combo_styles[2][1].style, ComboLayerStyle::Dots);
        assert_eq!(
            loaded.chart_combo_styles[3][0].style,
            ComboLayerStyle::Dotted
        );
        assert!(loaded.chart_combo_styles[1].is_empty());
        assert_eq!(ComboLayerStyle::parse("bars"), Some(ComboLayerStyle::Bars));
        assert_eq!(
            ComboLayerStyle::parse("dotted"),
            Some(ComboLayerStyle::Dotted)
        );
        assert_eq!(ComboLayerStyle::parse("dots"), Some(ComboLayerStyle::Dots));
        assert_eq!(ComboLayerStyle::parse("Nope"), None);
    }

    #[test]
    fn chart_names_normalize_and_zoom_windows_reject_invalid_numbers() {
        assert_eq!(normalize_chart_presentation_name("bars"), Some("Bars"));
        assert_eq!(normalize_chart_presentation_name(" donut "), Some("Petals"));
        assert_eq!(normalize_chart_presentation_name("nope"), None);
        assert_eq!(normalize_data_chart_mode_name("line"), Some("Line"));
        assert_eq!(normalize_data_chart_mode_name("petals"), Some("Petals"));
        assert_eq!(normalize_data_chart_mode_name("Chart"), None);
        assert_eq!(Range::parse("week").map(Range::name), Some("Week"));
        assert_eq!(
            ChartWindowSetting {
                start: f64::NAN,
                end: 0.5,
            }
            .normalized(),
            None
        );
        assert_eq!(
            ChartWindowSetting {
                start: 0.2,
                end: f64::INFINITY,
            }
            .normalized(),
            None
        );
        assert_eq!(
            ChartWindowSetting {
                start: 0.0,
                end: 1.0,
            }
            .normalized(),
            None
        );
        assert_eq!(
            ChartWindowSetting {
                start: 0.25,
                end: 0.75,
            }
            .normalized(),
            Some(ChartWindowSetting {
                start: 0.25,
                end: 0.75,
            })
        );
        let tiny = ChartWindowSetting {
            start: 0.5,
            end: 0.51,
        }
        .normalized()
        .expect("tiny window clamps to the minimum span");
        assert!((tiny.end - tiny.start - CHART_WINDOW_MIN_SPAN).abs() < 1e-9);
        assert!(tiny.start >= 0.0 && tiny.end <= 1.0);
    }

    #[test]
    fn chart_fill_direction_parse_round_trip_and_legacy_default() {
        assert_eq!(
            ChartFillDirection::parse("from-left"),
            ChartFillDirection::FromLeft
        );
        assert_eq!(
            ChartFillDirection::parse(" From Left "),
            ChartFillDirection::FromLeft
        );
        assert_eq!(
            ChartFillDirection::parse("left"),
            ChartFillDirection::FromLeft
        );
        assert_eq!(
            ChartFillDirection::parse("from-right"),
            ChartFillDirection::FromRight
        );
        assert_eq!(
            ChartFillDirection::parse("FROM RIGHT"),
            ChartFillDirection::FromRight
        );
        assert_eq!(
            ChartFillDirection::parse("right"),
            ChartFillDirection::FromRight
        );
        assert_eq!(
            ChartFillDirection::parse("center"),
            ChartFillDirection::Center
        );
        assert_eq!(
            ChartFillDirection::parse("centre"),
            ChartFillDirection::Center
        );
        assert_eq!(
            ChartFillDirection::parse("sideways"),
            ChartFillDirection::FromLeft
        );

        let defaults = CleanerSettings::default_settings();
        assert_eq!(defaults.chart_fill_direction, ChartFillDirection::FromLeft);
        assert_eq!(ChartFillDirection::FromLeft.key(), "left");
        assert_eq!(ChartFillDirection::Center.key(), "center");
        assert_eq!(ChartFillDirection::FromRight.key(), "right");
        assert_eq!(ChartFillDirection::FromLeft.name(), "Left");
        assert_eq!(ChartFillDirection::Center.name(), "Center");
        assert_eq!(ChartFillDirection::FromRight.name(), "Right");

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                chart_fill_direction: ChartFillDirection::FromRight,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartFillDirection\": \"right\""));
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(
            loaded.settings.chart_fill_direction,
            ChartFillDirection::FromRight
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartHeightDip": 420 }"#,
        )
        .unwrap();
        let legacy = store.load();
        assert!(legacy.warning.is_none());
        assert_eq!(
            legacy.settings.chart_fill_direction,
            ChartFillDirection::FromLeft
        );
        assert_eq!(legacy.settings.chart_height_dip, 420);

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartFillDirection": "diagonal" }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_fill_direction,
            ChartFillDirection::FromLeft
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartFillDirection": 12 }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_fill_direction,
            ChartFillDirection::FromLeft
        );
    }

    #[test]
    fn chart_height_defaults_to_320_and_round_trips() {
        let defaults = CleanerSettings::default_settings();
        assert_eq!(defaults.chart_height_dip, CHART_HEIGHT_DEFAULT_DIP);
        assert_eq!(CHART_HEIGHT_DEFAULT_DIP, 320);
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                chart_height_dip: 460,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.chart_height_dip, 460);
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartHeightDip\": 460"));
    }

    #[test]
    fn chart_height_clamps_and_missing_or_invalid_values_use_the_default() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                chart_height_dip: 9999,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartHeightDip\": 640"));
        let saved_clamped = store.load();
        assert_eq!(
            saved_clamped.settings.chart_height_dip,
            CHART_HEIGHT_MAX_DIP
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartHeightDip": 10 }"#,
        )
        .unwrap();
        assert_eq!(store.load().settings.chart_height_dip, CHART_HEIGHT_MIN_DIP);

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartHeightDip": 9999 }"#,
        )
        .unwrap();
        assert_eq!(store.load().settings.chart_height_dip, CHART_HEIGHT_MAX_DIP);

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartHeightDip": "tall" }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_height_dip,
            CHART_HEIGHT_DEFAULT_DIP
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"] }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_height_dip,
            CHART_HEIGHT_DEFAULT_DIP
        );
    }

    #[test]
    fn chart_live_window_seconds_round_trip_clamp_and_fallback() {
        let defaults = CleanerSettings::default_settings();
        assert_eq!(
            defaults.chart_live_window_seconds,
            [CHART_LIVE_WINDOW_DEFAULT_SECONDS; CHART_PAGE_COUNT]
        );
        assert_eq!(CHART_LIVE_WINDOW_DEFAULT_SECONDS, 60);
        assert_eq!(CHART_LIVE_WINDOW_MIN_SECONDS, 60);
        assert_eq!(CHART_LIVE_WINDOW_MAX_SECONDS, 86_400);

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let mut saved = CleanerSettings::default_settings();
        saved.chart_live_window_seconds[0] = 3_600;
        saved.chart_live_window_seconds[2] = 86_400;
        saved.chart_live_window_seconds[7] = 60;
        store.save(&saved).unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartLiveWindowSeconds\": [\n    3600,\n    60,\n    86400"));
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(
            loaded.settings.chart_live_window_seconds,
            saved.chart_live_window_seconds
        );

        store
            .save(&CleanerSettings {
                chart_live_window_seconds: [999_999; CHART_PAGE_COUNT],
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"chartLiveWindowSeconds\""));
        assert!(json.contains("86400"));
        assert_eq!(
            store.load().settings.chart_live_window_seconds,
            [CHART_LIVE_WINDOW_MAX_SECONDS; CHART_PAGE_COUNT]
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartLiveWindowSeconds": [10, -5, "bad", 120, 999999] }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(
            loaded.settings.chart_live_window_seconds[0],
            CHART_LIVE_WINDOW_MIN_SECONDS
        );
        assert_eq!(
            loaded.settings.chart_live_window_seconds[1],
            CHART_LIVE_WINDOW_DEFAULT_SECONDS
        );
        assert_eq!(
            loaded.settings.chart_live_window_seconds[2],
            CHART_LIVE_WINDOW_DEFAULT_SECONDS
        );
        assert_eq!(loaded.settings.chart_live_window_seconds[3], 120);
        assert_eq!(
            loaded.settings.chart_live_window_seconds[4],
            CHART_LIVE_WINDOW_MAX_SECONDS
        );
        assert_eq!(
            loaded.settings.chart_live_window_seconds[5],
            CHART_LIVE_WINDOW_DEFAULT_SECONDS
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"] }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_live_window_seconds,
            [CHART_LIVE_WINDOW_DEFAULT_SECONDS; CHART_PAGE_COUNT]
        );
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "chartLiveWindowSeconds": "bad" }"#,
        )
        .unwrap();
        assert_eq!(
            store.load().settings.chart_live_window_seconds,
            [CHART_LIVE_WINDOW_DEFAULT_SECONDS; CHART_PAGE_COUNT]
        );
    }

    #[test]
    fn operations_are_written_by_name() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                operations: vec![MemoryOperation::LowPriorityStandbyList],
                run_at_logon: false,
                theme: AppTheme::System,
                close_to_tray: false,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"LowPriorityStandbyList\""));
        assert!(!json.contains("\"0\""));
    }

    #[test]
    fn a_save_leaves_no_temporary_file_behind() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store.save(&CleanerSettings::default_settings()).unwrap();

        assert!(dir.file().exists());
        assert!(!dir.path.join("settings.json.tmp").exists());
    }

    #[test]
    fn a_broken_file_gives_the_defaults_and_a_warning() {
        let dir = TempDir::new();
        fs::write(dir.file(), "{ this is not json").unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.warning.is_some());
    }

    #[test]
    fn an_unknown_operation_is_ignored_and_the_rest_are_kept() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "version": 1, "operations": ["WorkingSets", "PurgeEverything", "SystemFileCache"], "runAtLogon": false }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            vec![
                MemoryOperation::WorkingSets,
                MemoryOperation::SystemFileCache
            ]
        );
        let warning = result.warning.unwrap();
        assert!(warning.contains("PurgeEverything"));
    }

    #[test]
    fn a_file_with_no_usable_operations_falls_back_to_the_default_selection() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "version": 1, "operations": [], "runAtLogon": true }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.settings.run_at_logon);
        assert!(result.warning.is_some());
    }

    #[test]
    fn app_theme_names_and_parsing_include_amoled() {
        assert_eq!(AppTheme::System.name(), "System");
        assert_eq!(AppTheme::Light.name(), "Light");
        assert_eq!(AppTheme::Dark.name(), "Dark");
        assert_eq!(AppTheme::Amoled.name(), "AMOLED");
        assert_eq!(AppTheme::parse("amoled"), AppTheme::Amoled);
        assert_eq!(AppTheme::parse(" AMOLED "), AppTheme::Amoled);
        assert_eq!(AppTheme::parse("dark"), AppTheme::Dark);
        assert_eq!(AppTheme::parse("Light"), AppTheme::Light);
        assert_eq!(AppTheme::parse("Midnight"), AppTheme::System);
        assert_eq!(AppTheme::Amoled.to_string(), "AMOLED");
    }

    #[test]
    fn amoled_survives_a_save_and_a_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                theme: AppTheme::Amoled,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"theme\": \"AMOLED\""));
        let result = store.load();
        assert_eq!(result.settings.theme, AppTheme::Amoled);
        assert!(result.warning.is_none());
    }

    #[test]
    fn rail_appearance_colors_and_timing_survive_a_save_and_load() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let saved = CleanerSettings {
            rail_theme: RailTheme::Neon,
            rail_gradient_rings: true,
            rail_metric_accents: [
                RailAccent::Mint,
                RailAccent::Cyan,
                RailAccent::Sky,
                RailAccent::Blue,
                RailAccent::Violet,
                RailAccent::Amber,
            ],
            rail_music_accent: RailAccent::Pink,
            rail_settings_accent: RailAccent::Mono,
            rail_dwell_ms: 160,
            rail_close_grace_ms: 500,
            rail_retract_ms: 300,
            toast_duration_ms: 4000,
            ..CleanerSettings::default_settings()
        };
        store.save(&saved).unwrap();
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.rail_theme, RailTheme::Neon);
        assert!(result.settings.rail_gradient_rings);
        assert_eq!(
            result.settings.rail_metric_accents,
            saved.rail_metric_accents
        );
        assert_eq!(result.settings.rail_music_accent, RailAccent::Pink);
        assert_eq!(result.settings.rail_settings_accent, RailAccent::Mono);
        assert_eq!(result.settings.rail_dwell_ms, 160);
        assert_eq!(result.settings.rail_close_grace_ms, 500);
        assert_eq!(result.settings.rail_retract_ms, 300);
        assert_eq!(result.settings.toast_duration_ms, 4000);
    }

    #[test]
    fn out_of_range_rail_timing_values_are_clamped_on_load() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "operations": ["StandbyList"],
                "railTheme": "Ocean",
                "railGradientRings": true,
                "railMetricAccents": ["Mint", "Bogus", "Cyan"],
                "railMusicAccent": "Amber",
                "railSettingsAccent": "Mono",
                "railDwellMs": 4294967296,
                "railCloseGraceMs": 18446744073709551615,
                "railRetractMs": 4294967295,
                "toastDurationMs": 99999,
                "updateLatencyMs": 18446744073709551615
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_theme, RailTheme::Ocean);
        assert_eq!(result.settings.rail_metric_accents[0], RailAccent::Mint);
        assert_eq!(result.settings.rail_metric_accents[1], RailAccent::Theme);
        assert_eq!(result.settings.rail_metric_accents[2], RailAccent::Cyan);
        assert_eq!(result.settings.rail_music_accent, RailAccent::Amber);
        assert_eq!(result.settings.rail_dwell_ms, RAIL_DWELL_MAX_MS);
        assert_eq!(result.settings.rail_close_grace_ms, RAIL_CLOSE_GRACE_MAX_MS);
        assert_eq!(result.settings.rail_retract_ms, RAIL_RETRACT_MAX_MS);
        assert_eq!(result.settings.toast_duration_ms, TOAST_DURATION_MAX_MS);
        assert_eq!(result.settings.update_latency_ms, UPDATE_LATENCY_MAX_MS);
    }

    #[test]
    fn rail_theme_names_round_trip_and_aliases_stay_parseable() {
        assert_eq!(RailTheme::ALL.len(), 10);
        for theme in RailTheme::ALL {
            assert_eq!(RailTheme::parse(theme.name()), theme);
            assert_eq!(RailTheme::parse(&theme.name().to_ascii_lowercase()), theme);
        }
        assert_eq!(RailTheme::parse("monochrome"), RailTheme::Mono);
        assert_eq!(RailTheme::parse("traffic"), RailTheme::Signal);
        assert_eq!(RailTheme::parse("status"), RailTheme::Signal);
        assert_eq!(RailTheme::parse("spectrum"), RailTheme::Signal);
        assert_eq!(RailTheme::parse("prism"), RailTheme::Rainbow);
        assert_eq!(RailTheme::parse("rgb"), RailTheme::Rainbow);
        assert_eq!(RailTheme::parse("Ultraviolet"), RailTheme::System);
        assert_eq!(RailTheme::Signal.name(), "Signal");
        assert_eq!(RailTheme::Signal.to_string(), "Signal");
        assert_eq!(RailTheme::Rainbow.name(), "Rainbow");
        assert_eq!(RailTheme::Forest.name(), "Forest");
        assert_eq!(RailTheme::Ember.name(), "Ember");
    }

    #[test]
    fn new_rail_themes_survive_a_save_and_load() {
        for theme in [
            RailTheme::Signal,
            RailTheme::Rainbow,
            RailTheme::Forest,
            RailTheme::Ember,
        ] {
            let dir = TempDir::new();
            let store = JsonSettingsStore::new(dir.file());
            store
                .save(&CleanerSettings {
                    rail_theme: theme,
                    ..CleanerSettings::default_settings()
                })
                .unwrap();
            let json = fs::read_to_string(dir.file()).unwrap();
            assert!(json.contains(&format!("\"railTheme\": \"{}\"", theme.name())));
            let result = store.load();
            assert!(result.warning.is_none());
            assert_eq!(result.settings.rail_theme, theme);
        }
    }

    #[test]
    fn an_unknown_rail_theme_falls_back_to_system() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "railTheme": "Ultraviolet" }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_theme, RailTheme::System);
        assert!(result.warning.is_none());
    }

    #[test]
    fn an_unknown_theme_falls_back_to_following_the_system() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "theme": "Midnight" }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.theme, AppTheme::System);
    }

    #[test]
    fn a_hand_edited_file_may_carry_comments_and_trailing_commas() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            "{\n  // Which operations the button runs.\n  \"operations\": [\"StandbyList\",],\n  \"runAtLogon\": false,\n}\n",
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![MemoryOperation::StandbyList]
        );
        assert!(result.warning.is_none());
    }

    #[test]
    fn a_repeated_operation_is_stored_once() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList", "StandbyList"], "runAtLogon": false }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            vec![MemoryOperation::StandbyList]
        );
    }

    #[test]
    fn an_empty_file_gives_the_defaults_without_a_warning() {
        let dir = TempDir::new();
        fs::write(dir.file(), "   ").unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.operations,
            CleanerSettings::default_settings().operations
        );
        assert!(result.warning.is_none());
    }

    struct RecordingStore {
        saves: Mutex<Vec<CleanerSettings>>,
        save_failure: Option<String>,
        hold_first: AtomicUsize,
        first_started: Arc<(Mutex<bool>, std::sync::Condvar)>,
        release: Arc<(Mutex<bool>, std::sync::Condvar)>,
    }

    impl RecordingStore {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: None,
                hold_first: AtomicUsize::new(usize::MAX),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            })
        }

        fn failing(message: &str) -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: Some(message.to_string()),
                hold_first: AtomicUsize::new(usize::MAX),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(true), std::sync::Condvar::new())),
            })
        }

        fn holding_first() -> Arc<Self> {
            Arc::new(Self {
                saves: Mutex::new(Vec::new()),
                save_failure: None,
                hold_first: AtomicUsize::new(1),
                first_started: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
                release: Arc::new((Mutex::new(false), std::sync::Condvar::new())),
            })
        }

        fn releases(&self) {
            let (lock, cv) = &*self.release;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
    }

    impl SettingsStore for RecordingStore {
        fn load(&self) -> SettingsLoadResult {
            SettingsLoadResult {
                settings: CleanerSettings::default_settings(),
                warning: None,
            }
        }

        fn save(&self, settings: &CleanerSettings) -> Result<(), SettingsStoreError> {
            if let Some(message) = &self.save_failure {
                return Err(SettingsStoreError::new(message.clone()));
            }

            if self.hold_first.fetch_sub(1, Ordering::SeqCst) == 1 {
                let (lock, cv) = &*self.first_started;
                *lock.lock().unwrap() = true;
                cv.notify_all();

                let (lock, cv) = &*self.release;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = cv.wait(released).unwrap();
                }
            }

            self.saves.lock().unwrap().push(settings.clone());
            Ok(())
        }
    }

    #[test]
    fn two_changes_at_once_both_survive() {
        let store = RecordingStore::holding_first();
        let session = Arc::new(SettingsSession::new(Box::new(Arc::clone(&store))));

        let first = {
            let session = Arc::clone(&session);
            std::thread::spawn(move || {
                session.change(|settings| CleanerSettings {
                    theme: AppTheme::Dark,
                    ..settings.clone()
                })
            })
        };

        {
            let (lock, cv) = &*store.first_started;
            let mut started = lock.lock().unwrap();
            while !*started {
                started = cv.wait(started).unwrap();
            }
        }

        let second = {
            let session = Arc::clone(&session);
            std::thread::spawn(move || {
                session.change(|settings| CleanerSettings {
                    close_to_tray: true,
                    ..settings.clone()
                })
            })
        };

        store.releases();
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();

        assert_eq!(session.current().theme, AppTheme::Dark);
        assert!(session.current().close_to_tray);
        let last = store.saves.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.theme, AppTheme::Dark);
        assert!(last.close_to_tray);
    }

    #[test]
    fn a_change_that_cannot_be_written_is_not_applied() {
        let store = RecordingStore::failing("The disk is full.");
        let session = SettingsSession::new(Box::new(store));
        let raised = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&raised);
        session.subscribe(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });

        let result = session.change(|settings| CleanerSettings {
            theme: AppTheme::Dark,
            ..settings.clone()
        });

        assert!(result.is_err());
        assert_eq!(session.current().theme, AppTheme::System);
        assert_eq!(raised.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_change_is_current_by_the_time_it_is_announced() {
        let store = RecordingStore::new();
        let session = Arc::new(SettingsSession::new(Box::new(store)));
        let observed = Arc::new(Mutex::new(AppTheme::System));
        {
            let session_ref = Arc::clone(&session);
            let observed_ref = Arc::clone(&observed);
            session.subscribe(move |_| {
                *observed_ref.lock().unwrap() = session_ref.current().theme;
            });
        }

        session
            .change(|settings| CleanerSettings {
                theme: AppTheme::Light,
                ..settings.clone()
            })
            .unwrap();

        assert_eq!(*observed.lock().unwrap(), AppTheme::Light);
    }

    #[test]
    fn the_selection_survives_a_change_that_only_touches_the_theme() {
        let store = RecordingStore::new();
        let session = SettingsSession::new(Box::new(store));

        session
            .change(|settings| CleanerSettings {
                operations: vec![MemoryOperation::WorkingSets],
                ..settings.clone()
            })
            .unwrap();
        session
            .change(|settings| CleanerSettings {
                theme: AppTheme::Dark,
                ..settings.clone()
            })
            .unwrap();

        assert_eq!(
            session.current().operations,
            vec![MemoryOperation::WorkingSets]
        );
        assert_eq!(session.current().theme, AppTheme::Dark);
    }

    #[test]
    fn the_rail_opens_at_the_product_default_and_keeps_its_size_and_edge() {
        let defaults = CleanerSettings::default_settings();
        assert!(defaults.rail_enabled);
        assert_eq!(defaults.rail_edge, RailEdge::Right);
        assert_eq!(defaults.rail_size_dip, RAIL_SIZE_DEFAULT_DIP);
        assert!((defaults.rail_scale() - 0.75).abs() < 0.0001);

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                rail_enabled: false,
                rail_edge: RailEdge::Left,
                rail_size_dip: 68,
                ..CleanerSettings::default_settings()
            })
            .unwrap();

        let result = store.load();
        assert!(!result.settings.rail_enabled);
        assert_eq!(result.settings.rail_edge, RailEdge::Left);
        assert_eq!(result.settings.rail_size_dip, 68);
        assert!((result.settings.rail_scale() - 1.0).abs() < 0.0001);
    }

    #[test]
    fn the_rail_variant_defaults_to_balloon_and_survives_a_round_trip() {
        assert_eq!(
            CleanerSettings::default_settings().rail_variant,
            RailVariant::Balloon
        );
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        store
            .save(&CleanerSettings {
                rail_variant: RailVariant::GlowOnly,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let result = store.load();
        assert_eq!(result.settings.rail_variant, RailVariant::GlowOnly);
    }

    #[test]
    fn an_unknown_rail_variant_falls_back_to_balloon() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railVariant": "Comet" }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_variant, RailVariant::Balloon);
    }

    #[test]
    fn rail_style_and_item_order_survive_a_round_trip() {
        let defaults = CleanerSettings::default_settings();
        assert_eq!(defaults.rail_visual_style, RailVisualStyle::Ring);
        assert_eq!(defaults.rail_items, RailMetric::ALL.to_vec());
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let items = vec![
            RailMetric::Memory,
            RailMetric::Battery,
            RailMetric::Cpu,
            RailMetric::Network,
        ];
        store
            .save(&CleanerSettings {
                rail_visual_style: RailVisualStyle::Graph,
                rail_items: items.clone(),
                rail_music_autohide: false,
                ..CleanerSettings::default_settings()
            })
            .unwrap();
        let result = store.load();
        assert_eq!(result.settings.rail_visual_style, RailVisualStyle::Graph);
        assert_eq!(result.settings.rail_items, items);
        assert!(!result.settings.rail_music_autohide);
    }

    #[test]
    fn unknown_duplicate_or_empty_rail_items_are_cleaned_up() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railItems": ["battery", "Battery", "gpu", "unknown", "disk"] }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.rail_items,
            vec![RailMetric::Battery, RailMetric::Gpu, RailMetric::Disk]
        );

        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railItems": [] }"#,
        )
        .unwrap();
        let empty = store.load();
        assert_eq!(empty.settings.rail_items, RailMetric::ALL.to_vec());
    }

    #[test]
    fn a_rail_size_outside_the_slider_is_clamped() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "railSizeDip": 900 }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.rail_size_dip, RAIL_SIZE_MAX_DIP);
    }

    #[test]
    fn scale_settings_default_to_one_hundred_percent() {
        let settings = CleanerSettings::default_settings();
        assert_eq!(settings.app_ui_scale_percent, 100);
        assert_eq!(settings.app_text_scale_percent, 100);
        assert_eq!(settings.rail_text_scale_percent, 100);
        assert_eq!(settings.app_ui_scale(), 1.0);
        assert_eq!(settings.app_text_scale(), 1.0);
        assert_eq!(settings.rail_text_scale(), 1.0);
    }

    #[test]
    fn scale_settings_survive_a_round_trip() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let saved = CleanerSettings {
            app_ui_scale_percent: 130,
            app_text_scale_percent: 115,
            rail_text_scale_percent: 125,
            ..CleanerSettings::default_settings()
        };
        store.save(&saved).unwrap();
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.app_ui_scale_percent, 130);
        assert_eq!(result.settings.app_text_scale_percent, 115);
        assert_eq!(result.settings.rail_text_scale_percent, 125);
    }

    #[test]
    fn scale_settings_outside_their_ranges_are_clamped() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "appUiScalePercent": 999, "appTextScalePercent": 10, "railTextScalePercent": 500 }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(
            result.settings.app_ui_scale_percent,
            APP_UI_SCALE_MAX_PERCENT
        );
        assert_eq!(
            result.settings.app_text_scale_percent,
            APP_TEXT_SCALE_MIN_PERCENT
        );
        assert_eq!(
            result.settings.rail_text_scale_percent,
            RAIL_TEXT_SCALE_MAX_PERCENT
        );
    }

    #[test]
    fn missing_scale_settings_default_to_one_hundred_percent() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"] }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.app_ui_scale_percent, 100);
        assert_eq!(result.settings.app_text_scale_percent, 100);
        assert_eq!(result.settings.rail_text_scale_percent, 100);
    }

    #[test]
    fn invalid_scale_settings_default_to_one_hundred_percent() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["LowPriorityStandbyList"], "appUiScalePercent": "large", "appTextScalePercent": null, "railTextScalePercent": -5 }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();
        assert_eq!(result.settings.app_ui_scale_percent, 100);
        assert_eq!(result.settings.app_text_scale_percent, 100);
        assert_eq!(result.settings.rail_text_scale_percent, 100);
    }

    #[test]
    fn health_alert_defaults_match_the_evaluator_and_start_enabled_without_notifications() {
        let settings = CleanerSettings::default_settings();
        let alerts = &settings.health_alerts;
        let defaults = AlertConfig::default();
        assert!(alerts.enabled);
        assert_eq!(alerts.memory_used_threshold_percent, 85.0);
        assert_eq!(alerts.disk_free_threshold_percent, 10.0);
        assert_eq!(alerts.battery_low_threshold_percent, 20.0);
        assert_eq!(alerts.battery_health_threshold_percent, 80.0);
        assert_eq!(
            alerts.memory_used_hysteresis,
            defaults.memory_used_hysteresis
        );
        assert_eq!(alerts.disk_free_hysteresis, defaults.disk_free_hysteresis);
        assert_eq!(
            alerts.battery_low_hysteresis,
            defaults.battery_low_hysteresis
        );
        assert_eq!(
            alerts.battery_health_hysteresis,
            defaults.battery_health_hysteresis
        );
        assert_eq!(alerts.cooldown_minutes, 15);
        assert_eq!(alerts.cooldown_ms(), defaults.cooldown_ms);
        assert!(!alerts.tray_notifications);
        assert!(!alerts.quiet_mode_manual);
        assert!(alerts.quiet_window.is_none());
        assert_eq!(alerts.alert_config(), defaults);
        assert!(settings.schedules.is_empty());
        assert!(settings.protected_process_names.is_empty());
    }

    #[test]
    fn health_alert_settings_round_trip() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let quiet_window = QuietWindow {
            start_minute: 22 * 60,
            end_minute: 6 * 60,
        };
        let original = CleanerSettings {
            health_alerts: HealthAlertSettings {
                enabled: false,
                memory_used_threshold_percent: 90.5,
                disk_free_threshold_percent: 12.5,
                battery_low_threshold_percent: 25.0,
                battery_health_threshold_percent: 75.0,
                memory_used_hysteresis: 4.0,
                disk_free_hysteresis: 2.0,
                battery_low_hysteresis: 6.0,
                battery_health_hysteresis: 7.0,
                cooldown_minutes: 20,
                tray_notifications: true,
                quiet_mode_manual: true,
                quiet_window: Some(quiet_window),
            },
            ..CleanerSettings::default_settings()
        };
        store.save(&original).unwrap();

        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"healthAlerts\""));
        assert!(json.contains("\"quietWindow\""));
        assert!(json.contains("\"startMinute\": 1320"));
        assert!(json.contains("\"endMinute\": 360"));

        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings, original);
        let config = result.settings.health_alerts.alert_config();
        assert_eq!(config.memory_used_threshold_percent, 90.5);
        assert_eq!(config.cooldown_ms, 20 * 60_000);
        assert!(config.quiet_mode);
        assert_eq!(config.quiet_window, Some(quiet_window));
        assert!(result.settings.health_alerts.is_quiet_at(12 * 60));
        let mut window_only = result.settings.health_alerts.clone();
        window_only.quiet_mode_manual = false;
        assert!(window_only.is_quiet_at(23 * 60));
        assert!(window_only.is_quiet_at(5 * 60 + 59));
        assert!(!window_only.is_quiet_at(12 * 60));
    }

    #[test]
    fn corrupt_health_alert_fields_fall_back_to_defaults_with_warnings() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "operations": ["StandbyList"],
                "healthAlerts": {
                    "enabled": "yes",
                    "memoryUsedThresholdPercent": 150,
                    "diskFreeThresholdPercent": "low",
                    "batteryLowThresholdPercent": 15.0,
                    "batteryHealthThresholdPercent": null,
                    "memoryUsedHysteresis": -1,
                    "diskFreeHysteresis": 2.5,
                    "batteryLowHysteresis": "big",
                    "batteryHealthHysteresis": 101,
                    "cooldownMinutes": -5,
                    "trayNotifications": 1,
                    "quietModeManual": "on",
                    "quietWindow": { "startMinute": 2000, "endMinute": 60 }
                }
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert!(result.warning.is_some());
        let alerts = result.settings.health_alerts;
        let defaults = HealthAlertSettings::default_settings();
        assert!(alerts.enabled);
        assert_eq!(
            alerts.memory_used_threshold_percent,
            defaults.memory_used_threshold_percent
        );
        assert_eq!(
            alerts.disk_free_threshold_percent,
            defaults.disk_free_threshold_percent
        );
        assert_eq!(alerts.battery_low_threshold_percent, 15.0);
        assert_eq!(
            alerts.battery_health_threshold_percent,
            defaults.battery_health_threshold_percent
        );
        assert_eq!(
            alerts.memory_used_hysteresis,
            defaults.memory_used_hysteresis
        );
        assert_eq!(alerts.disk_free_hysteresis, 2.5);
        assert_eq!(
            alerts.battery_low_hysteresis,
            defaults.battery_low_hysteresis
        );
        assert_eq!(
            alerts.battery_health_hysteresis,
            defaults.battery_health_hysteresis
        );
        assert_eq!(alerts.cooldown_minutes, defaults.cooldown_minutes);
        assert!(!alerts.tray_notifications);
        assert!(!alerts.quiet_mode_manual);
        assert!(alerts.quiet_window.is_none());
    }

    #[test]
    fn a_non_object_health_alert_section_falls_back_with_a_warning() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "healthAlerts": [] }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(
            result.settings.health_alerts,
            HealthAlertSettings::default_settings()
        );
        assert!(result.warning.is_some());
    }

    #[test]
    fn cleanup_schedules_round_trip_with_triggers_protected_names_and_last_run() {
        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());

        let mut sign_in = CleanupSchedule::new(
            "sign-in",
            "At sign in",
            ScheduleTrigger::SignIn,
            vec![MemoryOperation::LowPriorityStandbyList],
        );
        sign_in.enabled = true;
        sign_in.protected_process_names = vec!["chrome.exe".to_string()];
        sign_in.cooldown_minutes = 5;
        sign_in.last_run_ms = Some(1_700_000_000_000);

        let hourly = CleanupSchedule::new(
            "hourly",
            "Hourly cleanup",
            ScheduleTrigger::Interval { minutes: 60 },
            vec![MemoryOperation::StandbyList, MemoryOperation::WorkingSets],
        );
        assert!(!hourly.enabled);

        let mut low_memory = CleanupSchedule::new(
            "low-memory",
            "Low memory",
            ScheduleTrigger::LowMemory {
                threshold_percent: 88.5,
            },
            vec![MemoryOperation::SystemFileCache],
        );
        low_memory.enabled = true;
        low_memory.cooldown_minutes = 30;
        low_memory.last_run_ms = Some(42);

        let original = CleanerSettings {
            schedules: vec![sign_in, hourly, low_memory],
            protected_process_names: vec!["chrome.exe".to_string(), "game.exe".to_string()],
            ..CleanerSettings::default_settings()
        };
        store.save(&original).unwrap();

        let json = fs::read_to_string(dir.file()).unwrap();
        assert!(json.contains("\"trigger\""));
        assert!(json.contains("\"kind\": \"sign-in\""));
        assert!(json.contains("\"kind\": \"interval\""));
        assert!(json.contains("\"kind\": \"low-memory\""));
        assert!(json.contains("\"lastRunMs\": null"));
        assert!(json.contains("\"protectedProcessNames\""));

        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings, original);
        assert!(!result.settings.schedules[1].enabled);
        assert!(result.settings.schedules[1].last_run_ms.is_none());
    }

    #[test]
    fn an_old_settings_file_without_new_keys_gets_the_new_defaults_without_warnings() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "version": 1,
                "operations": ["WorkingSets"],
                "runAtLogon": true,
                "theme": "AMOLED"
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert!(result.warning.is_none());
        assert_eq!(
            result.settings.operations,
            vec![MemoryOperation::WorkingSets]
        );
        assert!(result.settings.run_at_logon);
        assert_eq!(result.settings.theme, AppTheme::Amoled);
        assert_eq!(
            result.settings.health_alerts,
            HealthAlertSettings::default_settings()
        );
        assert!(result.settings.schedules.is_empty());
        assert!(result.settings.protected_process_names.is_empty());
    }

    #[test]
    fn new_settings_read_from_a_hand_edited_file_with_comments_trailing_commas_and_unknown_keys() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
  // Dashboard settings.
  "operations": ["StandbyList",],
  "theme": "AMOLED",
  "unknownTopLevel": { "keep": true },
  "protectedProcessNames": ["chrome.exe",],
  "healthAlerts": {
    /* custom threshold */
    "memoryUsedThresholdPercent": 90.0,
    "unknownAlertKey": 7,
  },
  "schedules": [
    {
      "id": "low-mem",
      "name": "Low memory",
      "operations": ["LowPriorityStandbyList",],
      "trigger": { "kind": "low-memory", "thresholdPercent": 80.0, },
      "enabled": true,
      "unknownScheduleKey": "x",
    },
  ],
}"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert!(result.warning.is_none());
        assert_eq!(result.settings.theme, AppTheme::Amoled);
        assert_eq!(
            result.settings.health_alerts.memory_used_threshold_percent,
            90.0
        );
        assert_eq!(
            result.settings.health_alerts.disk_free_threshold_percent,
            10.0
        );
        assert_eq!(
            result.settings.protected_process_names,
            vec!["chrome.exe".to_string()]
        );
        assert_eq!(result.settings.schedules.len(), 1);
        let schedule = &result.settings.schedules[0];
        assert_eq!(schedule.id, "low-mem");
        assert_eq!(schedule.name, "Low memory");
        assert_eq!(
            schedule.operations,
            vec![MemoryOperation::LowPriorityStandbyList]
        );
        match schedule.trigger {
            ScheduleTrigger::LowMemory { threshold_percent } => {
                assert_eq!(threshold_percent, 80.0);
            }
            other => panic!("expected a low-memory trigger, got {other:?}"),
        }
        assert!(schedule.enabled);
        assert_eq!(schedule.cooldown_minutes, 0);
        assert!(schedule.protected_process_names.is_empty());
        assert!(schedule.last_run_ms.is_none());
    }

    #[test]
    fn a_schedule_without_enabled_defaults_to_disabled_and_unknown_operation_is_dropped() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "operations": ["StandbyList"],
                "schedules": [
                    {
                        "id": "nightly",
                        "name": "Nightly",
                        "operations": ["WorkingSets", "PurgeEverything"],
                        "trigger": { "kind": "SignIn" }
                    }
                ]
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert_eq!(result.settings.schedules.len(), 1);
        let schedule = &result.settings.schedules[0];
        assert!(!schedule.enabled);
        assert_eq!(schedule.operations, vec![MemoryOperation::WorkingSets]);
        let warning = result.warning.unwrap();
        assert!(warning.contains("PurgeEverything"));
    }

    #[test]
    fn corrupt_schedule_and_protected_process_fields_fall_back_safely() {
        let dir = TempDir::new();
        fs::write(
            dir.file(),
            r#"{
                "operations": ["StandbyList"],
                "protectedProcessNames": 42,
                "schedules": [
                    "not a schedule",
                    { "id": "no-trigger", "name": "No trigger", "operations": ["StandbyList"] },
                    { "id": "bad-trigger", "name": "Bad", "trigger": { "kind": "solar" } },
                    {
                        "id": "bad-interval",
                        "name": "Bad",
                        "trigger": { "kind": "interval", "minutes": 0 }
                    },
                    {
                        "id": "bad-fields",
                        "name": "Bad fields",
                        "operations": ["StandbyList"],
                        "trigger": { "kind": "sign-in" },
                        "enabled": "maybe",
                        "protectedProcessNames": ["chrome.exe", 4],
                        "cooldownMinutes": -3,
                        "lastRunMs": "yesterday"
                    }
                ]
            }"#,
        )
        .unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let result = store.load();

        assert!(result.warning.is_some());
        assert!(result.settings.protected_process_names.is_empty());
        assert_eq!(result.settings.schedules.len(), 1);
        let schedule = &result.settings.schedules[0];
        assert_eq!(schedule.id, "bad-fields");
        assert!(!schedule.enabled);
        assert_eq!(
            schedule.protected_process_names,
            vec!["chrome.exe".to_string()]
        );
        assert_eq!(schedule.cooldown_minutes, 0);
        assert!(schedule.last_run_ms.is_none());
        assert_eq!(schedule.trigger, ScheduleTrigger::SignIn);
    }

    #[test]
    fn icon_pack_defaults_to_lucide_and_round_trips() {
        assert_eq!(IconPack::default(), IconPack::Lucide);
        for pack in IconPack::ALL {
            assert_eq!(IconPack::parse(pack.name()), pack);
        }
        assert_eq!(IconPack::parse("tabler-icons"), IconPack::Tabler);
        assert_eq!(IconPack::parse("original"), IconPack::Classic);
        assert_eq!(IconPack::parse("unknown"), IconPack::Lucide);
        assert_eq!(
            IconPack::ALL.map(IconPack::name),
            ["Lucide", "Tabler", "Classic"]
        );

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let saved = CleanerSettings {
            icon_pack: IconPack::Tabler,
            ..CleanerSettings::default_settings()
        };
        store.save(&saved).unwrap();
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.icon_pack, IconPack::Tabler);

        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "iconPack": "astral" }"#,
        )
        .unwrap();
        let result = store.load();
        assert!(result.warning.is_none());
        assert_eq!(result.settings.icon_pack, IconPack::Lucide);
    }

    #[test]
    fn retention_mode_defaults_to_all_and_round_trips() {
        assert_eq!(RetentionMode::default(), RetentionMode::KeepAll);
        assert_eq!(
            CleanerSettings::default_settings().retention_mode,
            RetentionMode::KeepAll
        );
        for mode in RetentionMode::ALL {
            assert_eq!(RetentionMode::parse(mode.key()), mode);
        }
        assert_eq!(RetentionMode::parse("3 months"), RetentionMode::Quarter);
        assert_eq!(RetentionMode::parse("1y"), RetentionMode::Year);
        assert_eq!(RetentionMode::parse("nonsense"), RetentionMode::KeepAll);
        assert_eq!(RetentionMode::KeepAll.retention_days(), None);
        assert_eq!(RetentionMode::Year.retention_days(), Some(365));
        assert_eq!(RetentionMode::HalfYear.retention_days(), Some(180));
        assert_eq!(RetentionMode::Quarter.retention_days(), Some(90));

        let dir = TempDir::new();
        let store = JsonSettingsStore::new(dir.file());
        let saved = CleanerSettings {
            retention_mode: RetentionMode::HalfYear,
            ..CleanerSettings::default_settings()
        };
        store.save(&saved).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.settings.retention_mode, RetentionMode::HalfYear);

        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "retentionMode": "eternal" }"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.settings.retention_mode, RetentionMode::KeepAll);
    }

    #[test]
    fn boot_recorder_defaults_off_and_round_trips_opt_in() {
        assert!(!CleanerSettings::default_settings().boot_recorder_enabled);
        let dir = TempDir::new();
        fs::write(dir.file(), r#"{ "operations": ["StandbyList"] }"#).unwrap();
        let store = JsonSettingsStore::new(dir.file());
        assert!(!store.load().settings.boot_recorder_enabled);
        let saved = CleanerSettings {
            boot_recorder_enabled: true,
            ..CleanerSettings::default_settings()
        };
        store.save(&saved).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert!(loaded.settings.boot_recorder_enabled);
        fs::write(
            dir.file(),
            r#"{ "operations": ["StandbyList"], "bootRecorderEnabled": "yes" }"#,
        )
        .unwrap();
        assert!(!store.load().settings.boot_recorder_enabled);
    }

    #[test]
    fn newer_or_damaged_settings_file_is_read_only_and_unchanged() {
        let dir = TempDir::new();
        let original = r#"{ "version": 99, "theme": "Dark" }"#;
        fs::write(dir.file(), original).unwrap();
        let store = JsonSettingsStore::new(dir.file());
        let loaded = store.load();
        let warning = loaded.warning.expect("newer version warning");
        assert!(warning.contains("read-only"));
        let error = store
            .save(&CleanerSettings::default_settings())
            .unwrap_err();
        assert!(error.to_string().contains("read-only"));
        assert_eq!(fs::read_to_string(dir.file()).unwrap(), original);

        let broken = "{ not json";
        fs::write(dir.file(), broken).unwrap();
        let store = JsonSettingsStore::new(dir.file());
        assert!(store.load().warning.is_some());
        assert!(store.save(&CleanerSettings::default_settings()).is_err());
        assert_eq!(fs::read_to_string(dir.file()).unwrap(), broken);

        // A later clean load clears the read-only state.
        fs::write(dir.file(), r#"{ "version": 1, "theme": "Dark" }"#).unwrap();
        let warning = store.load().warning.unwrap_or_default();
        assert!(!warning.contains("read-only"));
        assert!(store.save(&CleanerSettings::default_settings()).is_ok());
    }
}
