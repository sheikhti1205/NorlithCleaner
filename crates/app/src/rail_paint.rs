//! Drawing the rail, its rings, discs and flyout panels.
//!
//! Every shape is placed in the work-area rail-DIP coordinates `norlith-core`'s
//! layout uses and mapped through the layout's single scale factor, so the whole
//! rail stays in one proportional system. The same draw function feeds both the
//! layered DirectComposition window and the CI picture.

use norlith_core::rail::{
    clamp01, ease_out, lerp, RailLayout, RailMetric, RailPanel, RailVariant, RailVisualStyle,
    RectF, GLYPH_SIZE_DIP, REVEAL_MS, RING_COUNT, RING_PITCH_DIP, RING_RADIUS_DIP, RING_STROKE_DIP,
    SLAB_WIDTH_DIP,
};
use norlith_core::settings::{AppTheme, RailAccent, RailEdge, RailTheme};

use crate::media::MediaInfo;

use windows::core::{w, Result};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1Factory, ID2D1GeometrySink, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_INTERSECT, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING,
};

/// One row of a ring's card: label and meta on the top line, a thin bar and
/// the reading under it.
#[derive(Clone, PartialEq)]
pub struct CardRow {
    pub label: &'static str,
    pub meta: String,
    pub share: f32,
    pub figure: String,
}

/// The two rows a ring's card shows.
#[derive(Clone, PartialEq)]
pub struct CardMetric {
    pub title: &'static str,
    pub rows: [CardRow; 2],
}

/// Number of real samples kept for the rail's Graph style trend line.
pub const TREND_POINTS: usize = 12;

/// The rail's accent choices: the preset theme, whether ring arcs are painted
/// as a gradient, and any per-ring or per-disc colour overrides. It is a copy
/// of the matching settings fields, so painting never touches the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RailLook {
    pub rail_theme: RailTheme,
    pub gradient_rings: bool,
    pub metric_accents: [RailAccent; RailMetric::COUNT],
    pub music_accent: RailAccent,
    pub settings_accent: RailAccent,
}

impl Default for RailLook {
    fn default() -> Self {
        RailLook {
            rail_theme: RailTheme::System,
            gradient_rings: false,
            metric_accents: [RailAccent::Theme; RailMetric::COUNT],
            music_accent: RailAccent::Theme,
            settings_accent: RailAccent::Theme,
        }
    }
}

impl RailLook {
    /// Reads the rail's accent choices from the saved settings.
    pub fn from_settings(settings: &norlith_core::settings::CleanerSettings) -> Self {
        RailLook {
            rail_theme: settings.rail_theme,
            gradient_rings: settings.rail_gradient_rings,
            metric_accents: settings.rail_metric_accents,
            music_accent: settings.rail_music_accent,
            settings_accent: settings.rail_settings_accent,
        }
    }
}

/// How one ring or card paints its accent: a flat colour, or a gradient the
/// caller may split into short arcs. The Settings preview uses the same
/// resolution so its sample matches the rail exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RingAccentPaint {
    pub solid: D2D1_COLOR_F,
    pub stops: [D2D1_COLOR_F; 3],
    pub gradient: bool,
}

static RAIL_TEXT_SCALE_PERCENT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(100);

/// Sets the ambient rail text scale used by rail text drawing and clipping.
pub fn set_rail_text_scale_percent(percent: u32) {
    let percent = norlith_core::settings::clamp_rail_text_scale_percent(percent);
    RAIL_TEXT_SCALE_PERCENT.store(percent, std::sync::atomic::Ordering::Relaxed);
}

/// The ambient rail text scale as a multiplier.
pub fn rail_text_scale_factor() -> f32 {
    RAIL_TEXT_SCALE_PERCENT.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0
}

fn sanitize_rail_text_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Scales one rail text size by a text scale multiplier.
fn scaled_rail_text_size(size: f32, scale: f32) -> f32 {
    size * sanitize_rail_text_scale(scale)
}

/// What the rail shows at one instant. Slots are the three visible rail ring
/// positions; the app maps the configured item order and scroll offset into
/// them before painting.
#[allow(dead_code)]
pub struct Scene {
    pub theme: AppTheme,
    /// Accent theme, gradient flag and per-ring overrides in force.
    pub look: RailLook,
    pub variant: RailVariant,
    /// Rail text scale in percent.
    pub rail_text_scale_percent: u32,
    /// Milliseconds since the opening began; `u64::MAX` means settled.
    pub elapsed_ms: u64,
    pub entry_fraction: f32,
    pub armed: bool,
    pub panel: RailPanel,
    pub style: RailVisualStyle,
    /// Visible slot shares, each 0..=1, or `None` when unavailable.
    pub values: [Option<f32>; RING_COUNT],
    pub cards: [CardMetric; RING_COUNT],
    /// Which metric each visible slot shows, for its glyph and cleanup action.
    pub items: [RailMetric; RING_COUNT],
    /// Recent real readings per visible slot for the Graph style.
    pub trends: [[f32; TREND_POINTS]; RING_COUNT],
    pub visible_slots: usize,
    pub item_count: usize,
    pub scroll_offset: usize,
    /// 0..1 settle progress after a wheel/click scroll; 1 is settled.
    pub scroll_progress: f32,
    /// Hovered row in the rail controls sheet, when open.
    pub sheet_hover: Option<usize>,
    pub music: MediaInfo,
}

impl Scene {
    /// Whether a slot is drawn and clickable for the current item list.
    pub fn slot_visible(&self, slot: usize) -> bool {
        slot < self.visible_slots.min(RING_COUNT)
    }
}
struct RailPalette {
    island: D2D1_COLOR_F,
    face: D2D1_COLOR_F,
    ink: D2D1_COLOR_F,
    ink2: D2D1_COLOR_F,
    ink3: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    bar_track: D2D1_COLOR_F,
    light: D2D1_COLOR_F,
    panel: D2D1_COLOR_F,
    music: D2D1_COLOR_F,
    music_dim: D2D1_COLOR_F,
    music_card: D2D1_COLOR_F,
    island_line: D2D1_COLOR_F,
    face_line: D2D1_COLOR_F,
    on_music: D2D1_COLOR_F,
    time_ink: D2D1_COLOR_F,
    time_tab: D2D1_COLOR_F,
    /// Whether the palette sits on a light rail surface, for Mono contrast.
    light_surface: bool,
    rail_theme: RailTheme,
    gradient_rings: bool,
    metric_accents: [RailAccent; RailMetric::COUNT],
    music_accent: RailAccent,
    settings_accent: RailAccent,
}

fn color(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn faded(color: D2D1_COLOR_F, opacity: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        a: color.a * opacity.clamp(0.0, 1.0),
        ..color
    }
}

impl RailPalette {
    fn for_theme(theme: AppTheme) -> RailPalette {
        match theme {
            AppTheme::Light => RailPalette::new(true),
            AppTheme::Amoled => RailPalette::new(false).amoled(),
            AppTheme::Dark | AppTheme::System => RailPalette::new(false),
        }
    }

    /// The theme's colours plus the accent look the rail paints with.
    fn for_look(theme: AppTheme, look: RailLook) -> RailPalette {
        let mut palette = RailPalette::for_theme(theme);
        palette.rail_theme = look.rail_theme;
        palette.gradient_rings = look.gradient_rings;
        palette.metric_accents = look.metric_accents;
        palette.music_accent = look.music_accent;
        palette.settings_accent = look.settings_accent;
        palette
    }

    fn new(light: bool) -> RailPalette {
        if light {
            RailPalette {
                island: color(0xff, 0xff, 0xff, 1.0),
                face: color(0xec, 0xec, 0xec, 1.0),
                ink: color(0x00, 0x00, 0x00, 1.0),
                ink2: color(0x00, 0x00, 0x00, 0.62),
                ink3: color(0x00, 0x00, 0x00, 0.40),
                track: color(0xd8, 0xda, 0xdf, 1.0),
                bar_track: color(0x00, 0x00, 0x00, 0.12),
                light: color(0x2b, 0x2b, 0x2b, 1.0),
                panel: color(0xfa, 0xfa, 0xfa, 1.0),
                music: color(0x08, 0x7b, 0x36, 1.0),
                music_dim: color(0x3d, 0x8a, 0x5f, 1.0),
                music_card: color(0xff, 0xff, 0xff, 1.0),
                island_line: color(0x00, 0x00, 0x00, 0.10),
                face_line: color(0x00, 0x00, 0x00, 0.07),
                on_music: color(0xff, 0xff, 0xff, 1.0),
                time_ink: color(0x00, 0x00, 0x00, 1.0),
                time_tab: color(0x39, 0xdf, 0x78, 1.0),
                light_surface: true,
                rail_theme: RailTheme::System,
                gradient_rings: false,
                metric_accents: [RailAccent::Theme; RailMetric::COUNT],
                music_accent: RailAccent::Theme,
                settings_accent: RailAccent::Theme,
            }
        } else {
            RailPalette {
                island: color(0x10, 0x10, 0x12, 1.0),
                face: color(0x12, 0x12, 0x12, 1.0),
                ink: color(0xff, 0xff, 0xff, 1.0),
                ink2: color(0xff, 0xff, 0xff, 0.64),
                ink3: color(0xff, 0xff, 0xff, 0.40),
                track: color(0x35, 0x35, 0x38, 1.0),
                bar_track: color(0xff, 0xff, 0xff, 0.14),
                light: color(0xff, 0xff, 0xff, 1.0),
                panel: color(0x13, 0x13, 0x13, 1.0),
                music: color(0x1e, 0xd7, 0x60, 1.0),
                music_dim: color(0x37, 0xa0, 0x5a, 1.0),
                music_card: color(0x18, 0x18, 0x18, 1.0),
                island_line: color(0xff, 0xff, 0xff, 0.10),
                face_line: color(0xff, 0xff, 0xff, 0.07),
                on_music: color(0x06, 0x21, 0x0f, 1.0),
                time_ink: color(0x00, 0x00, 0x00, 1.0),
                time_tab: color(0x1e, 0xd7, 0x60, 1.0),
                light_surface: false,
                rail_theme: RailTheme::System,
                gradient_rings: false,
                metric_accents: [RailAccent::Theme; RailMetric::COUNT],
                music_accent: RailAccent::Theme,
                settings_accent: RailAccent::Theme,
            }
        }
    }

    fn amoled(mut self) -> RailPalette {
        self.island = color(0x00, 0x00, 0x00, 1.0);
        self.track = color(0x30, 0x30, 0x33, 1.0);
        self.face = color(0x00, 0x00, 0x00, 1.0);
        self.panel = color(0x04, 0x06, 0x09, 1.0);
        self.music_card = color(0x07, 0x09, 0x0c, 1.0);
        self.face_line = color(0xff, 0xff, 0xff, 0.05);
        self
    }

    fn faded(&self, opacity: f32) -> RailPalette {
        RailPalette {
            island: faded(self.island, opacity),
            face: faded(self.face, opacity),
            ink: faded(self.ink, opacity),
            ink2: faded(self.ink2, opacity),
            ink3: faded(self.ink3, opacity),
            track: faded(self.track, opacity),
            bar_track: faded(self.bar_track, opacity),
            light: faded(self.light, opacity),
            panel: faded(self.panel, opacity),
            music: faded(self.music, opacity),
            music_dim: faded(self.music_dim, opacity),
            music_card: faded(self.music_card, opacity),
            island_line: faded(self.island_line, opacity),
            face_line: faded(self.face_line, opacity),
            on_music: faded(self.on_music, opacity),
            time_ink: faded(self.time_ink, opacity),
            time_tab: faded(self.time_tab, opacity),
            light_surface: self.light_surface,
            rail_theme: self.rail_theme,
            gradient_rings: self.gradient_rings,
            metric_accents: self.metric_accents,
            music_accent: self.music_accent,
            settings_accent: self.settings_accent,
        }
    }

    /// The accent a ring or card paints with. An explicit per-metric override
    /// is always solid; otherwise the rail theme decides, with the System
    /// theme keeping the good-to-bad ramp.
    fn ring_accent(&self, metric: RailMetric, share: Option<f32>) -> RingAccentPaint {
        let Some(value) = share.map(|reading| reading.clamp(0.0, 1.0)) else {
            return RingAccentPaint {
                solid: self.track,
                stops: [self.track; 3],
                gradient: false,
            };
        };
        if let Some(solid) = accent_solid(self.metric_accents[metric.index()], self.light_surface) {
            return RingAccentPaint {
                solid,
                stops: [solid; 3],
                gradient: false,
            };
        }
        let stops = theme_stops(self.rail_theme, self.light_surface);
        let solid = if self.rail_theme == RailTheme::System {
            stops_at(&stops, ((value - 0.21) / 0.55).clamp(0.0, 1.0))
        } else {
            stops[1]
        };
        RingAccentPaint {
            solid,
            stops,
            gradient: self.gradient_rings,
        }
    }
}

#[cfg(test)]
pub(crate) fn preview_ring_accent(
    theme: AppTheme,
    look: &RailLook,
    metric: RailMetric,
    share: f32,
) -> RingAccentPaint {
    let palette = RailPalette::for_look(theme, *look);
    palette.ring_accent(metric, Some(share))
}

/// A fixed accent override as a paint colour, darkened for Mono on a light
/// surface so it stays visible. `None` means follow the rail theme.
fn accent_solid(accent: RailAccent, light_surface: bool) -> Option<D2D1_COLOR_F> {
    let (r, g, b) = accent.rgb()?;
    if accent == RailAccent::Mono && light_surface {
        return Some(color(0x2f, 0x36, 0x40, 1.0));
    }
    Some(color(r, g, b, 1.0))
}

/// Three colour stops for a rail theme on a dark or light rail surface.
fn theme_stops(theme: RailTheme, light_surface: bool) -> [D2D1_COLOR_F; 3] {
    match theme {
        RailTheme::System if light_surface => [
            color(0x00, 0x87, 0x5c, 1.0),
            color(0x96, 0x76, 0x00, 1.0),
            color(0xc6, 0x47, 0x16, 1.0),
        ],
        RailTheme::System => [
            color(0x17, 0xe5, 0x9a, 1.0),
            color(0xf4, 0xee, 0x32, 1.0),
            color(0xff, 0x63, 0x2d, 1.0),
        ],
        RailTheme::Aurora => [
            color(0x5f, 0xd3, 0x9a, 1.0),
            color(0x35, 0xc8, 0xff, 1.0),
            color(0x7a, 0x7b, 0xff, 1.0),
        ],
        RailTheme::Sunset => [
            color(0xff, 0xc2, 0x4d, 1.0),
            color(0xff, 0x6b, 0x8a, 1.0),
            color(0x9b, 0x5b, 0xff, 1.0),
        ],
        RailTheme::Ocean => [
            color(0x2e, 0xd4, 0xb5, 1.0),
            color(0x3f, 0xa9, 0xff, 1.0),
            color(0x45, 0x5c, 0xe8, 1.0),
        ],
        RailTheme::Neon => [
            color(0xff, 0x3d, 0xc8, 1.0),
            color(0x9b, 0x4d, 0xff, 1.0),
            color(0x2f, 0xe6, 0xff, 1.0),
        ],
        RailTheme::Mono => {
            if light_surface {
                [
                    color(0x1f, 0x1f, 0x1f, 1.0),
                    color(0x45, 0x45, 0x45, 1.0),
                    color(0x6b, 0x6b, 0x6b, 1.0),
                ]
            } else {
                [
                    color(0xff, 0xff, 0xff, 1.0),
                    color(0xc9, 0xc9, 0xc9, 1.0),
                    color(0x8a, 0x8a, 0x8a, 1.0),
                ]
            }
        }
        // Red, yellow, green: the status spectrum, low to high.
        RailTheme::Signal => [
            color(0xff, 0x4d, 0x4f, 1.0),
            color(0xff, 0xd1, 0x3d, 1.0),
            color(0x34, 0xd3, 0x7a, 1.0),
        ],
        // Red, green, blue: the primary spectrum.
        RailTheme::Rainbow => [
            color(0xff, 0x3d, 0x6e, 1.0),
            color(0x3d, 0xdc, 0x6a, 1.0),
            color(0x4d, 0x8d, 0xff, 1.0),
        ],
        // Lime, pine and deep teal.
        RailTheme::Forest => [
            color(0xb7, 0xe8, 0x5a, 1.0),
            color(0x1f, 0xae, 0x74, 1.0),
            color(0x0b, 0x72, 0x85, 1.0),
        ],
        // Gold, orange and crimson.
        RailTheme::Ember => [
            color(0xff, 0xe0, 0x66, 1.0),
            color(0xff, 0x7a, 0x29, 1.0),
            color(0xc9, 0x18, 0x4a, 1.0),
        ],
    }
}

/// The three stops a rail theme paints with under the given app theme, using
/// the same light/dark rule as the rail so Settings swatches match it.
pub(crate) fn preview_theme_stops(theme: RailTheme, app_theme: AppTheme) -> [D2D1_COLOR_F; 3] {
    theme_stops(theme, matches!(app_theme, AppTheme::Light))
}

/// Blends two colours; amounts outside 0..=1 clamp.
fn mix(from: D2D1_COLOR_F, to: D2D1_COLOR_F, amount: f32) -> D2D1_COLOR_F {
    let t = amount.clamp(0.0, 1.0);
    D2D1_COLOR_F {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

/// The colour at `t` along three stops, 0 at the first and 1 at the last.
fn stops_at(stops: &[D2D1_COLOR_F; 3], t: f32) -> D2D1_COLOR_F {
    let value = t.clamp(0.0, 1.0);
    if value <= 0.5 {
        mix(stops[0], stops[1], value * 2.0)
    } else {
        mix(stops[1], stops[2], value * 2.0 - 1.0)
    }
}

/// Maps work-area rail-DIPs onto the rail window's own pixels.
pub fn work_transform(layout: &RailLayout) -> Matrix3x2 {
    Matrix3x2 {
        m11: layout.scale,
        m12: 0.0,
        m21: 0.0,
        m22: layout.scale,
        m31: layout.work.left - layout.window.left,
        m32: layout.work.top - layout.window.top,
    }
}

/// Transform for popup panels, which keep a readable minimum scale even when
/// the rail slab is shrunk to its smallest size.
fn panel_work_transform(layout: &RailLayout) -> Matrix3x2 {
    Matrix3x2 {
        m11: layout.panel_scale,
        m12: 0.0,
        m21: 0.0,
        m22: layout.panel_scale,
        m31: layout.work.left - layout.window.left,
        m32: layout.work.top - layout.window.top,
    }
}

fn identity() -> Matrix3x2 {
    Matrix3x2::identity()
}

/// Multiplies two row-vector matrices: the first is applied, then the second.
fn multiply(first: Matrix3x2, second: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: first.m11 * second.m11 + first.m12 * second.m21,
        m12: first.m11 * second.m12 + first.m12 * second.m22,
        m21: first.m21 * second.m11 + first.m22 * second.m21,
        m22: first.m21 * second.m12 + first.m22 * second.m22,
        m31: first.m31 * second.m11 + first.m32 * second.m21 + second.m31,
        m32: first.m31 * second.m12 + first.m32 * second.m22 + second.m32,
    }
}

fn translated(dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        m31: dx,
        m32: dy,
    }
}

/// Scales about `(cx, cy)`, then translates by `(dx, dy)`.
fn scaled_about(cx: f32, cy: f32, dx: f32, dy: f32, scale: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: scale,
        m12: 0.0,
        m21: 0.0,
        m22: scale,
        m31: cx * (1.0 - scale) + dx,
        m32: cy * (1.0 - scale) + dy,
    }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn rounded_rect(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(r.left, r.top, r.right(), r.bottom()),
        radiusX: radius,
        radiusY: radius,
    }
}

fn rr(left: f32, top: f32, width: f32, height: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(left, top, left + width, top + height),
        radiusX: radius,
        radiusY: radius,
    }
}

fn brush(target: &ID2D1RenderTarget, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    unsafe { target.CreateSolidColorBrush(&color, None) }
}

fn fill_rr(target: &ID2D1RenderTarget, shape: &D2D1_ROUNDED_RECT, fill: &ID2D1Brush) {
    let _ = unsafe { target.FillRoundedRectangle(shape, fill) };
}

fn stroke_rr(
    target: &ID2D1RenderTarget,
    shape: &D2D1_ROUNDED_RECT,
    stroke: &ID2D1Brush,
    width: f32,
) {
    let _ = unsafe { target.DrawRoundedRectangle(shape, stroke, width, None::<&ID2D1StrokeStyle>) };
}

fn fill_rect(
    target: &ID2D1RenderTarget,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    fill: &ID2D1Brush,
) {
    let shape = rect(left, top, left + width, top + height);
    let _ = unsafe { target.FillRectangle(&shape, fill) };
}

fn circle(target: &ID2D1RenderTarget, cx: f32, cy: f32, radius: f32, fill: &ID2D1Brush) {
    let shape = D2D1_ELLIPSE {
        point: Vector2 { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    let _ = unsafe { target.FillEllipse(&shape, fill) };
}

fn ring_ellipse(
    target: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    width: f32,
    stroke: &ID2D1Brush,
) {
    let shape = D2D1_ELLIPSE {
        point: Vector2 { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    let _ = unsafe { target.DrawEllipse(&shape, stroke, width, None::<&ID2D1StrokeStyle>) };
}

fn line(
    target: &ID2D1RenderTarget,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    stroke_brush: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) {
    let _ = unsafe {
        target.DrawLine(
            Vector2 { x: x1, y: y1 },
            Vector2 { x: x2, y: y2 },
            stroke_brush,
            width,
            Some(style),
        )
    };
}

#[allow(clippy::too_many_arguments)]
fn arc(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    radius: f32,
    start_deg: f32,
    sweep_deg: f32,
    width: f32,
    stroke_brush: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    if sweep_deg <= 0.01 {
        return Ok(());
    }
    let sweep = sweep_deg.min(359.99);
    let start = start_deg.to_radians();
    let end = (start_deg + sweep).to_radians();
    let path: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    unsafe {
        sink.BeginFigure(
            Vector2 {
                x: cx + radius * start.cos(),
                y: cy + radius * start.sin(),
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 {
                x: cx + radius * end.cos(),
                y: cy + radius * end.sin(),
            },
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep > 180.0 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
    }
    unsafe { target.DrawGeometry(&path, stroke_brush, width, Some(style)) };
    Ok(())
}

/// Draws a ring arc in the theme's three stops as short solid arcs whose
/// colour reaches the first stop at the start and the last stop at the end.
#[allow(clippy::too_many_arguments)]
fn gradient_arc(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    radius: f32,
    sweep_deg: f32,
    width: f32,
    stops: &[D2D1_COLOR_F; 3],
    opacity: f32,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let sweep = sweep_deg.clamp(0.0, 360.0);
    if sweep <= 0.5 {
        return Ok(());
    }
    let segments = ((sweep / 6.0).ceil() as usize).clamp(12, 60);
    let step = sweep / segments as f32;
    let overlap = (step * 0.15).min(1.5);
    let last_index = segments.saturating_sub(1).max(1);
    for index in 0..segments {
        let offset = index as f32 * step;
        let progress = if segments > 1 {
            (index as f32 / last_index as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let segment = brush(target, faded(stops_at(stops, progress), opacity))?;
        let draw_sweep = if index + 1 < segments {
            step + overlap
        } else {
            step
        };
        arc(
            target,
            factory,
            cx,
            cy,
            radius,
            -90.0 + offset,
            draw_sweep,
            width,
            &segment,
            style,
        )?;
    }
    Ok(())
}

fn text(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    value: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    bounds: D2D_RECT_F,
    fill: &ID2D1Brush,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<()> {
    let units: Vec<u16> = value.encode_utf16().collect();
    let size = scaled_rail_text_size(size, rail_text_scale_factor());
    let format: IDWriteTextFormat = unsafe {
        write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?
    };
    unsafe {
        format.SetTextAlignment(align)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
    }
    unsafe {
        target.DrawText(
            &units,
            &format,
            &bounds,
            fill,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

fn stroke_style(factory: &ID2D1Factory) -> Result<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 1.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    unsafe { factory.CreateStrokeStyle(&props, None) }
}

/// A reading's colour on the good-to-bad ramp: green under half load, amber
/// near it and red at full load, matching the reference's ring colours.

fn polyline(
    target: &ID2D1RenderTarget,
    points: &[(f32, f32)],
    width: f32,
    brush: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) {
    for pair in points.windows(2) {
        line(
            target, pair[0].0, pair[0].1, pair[1].0, pair[1].1, width, brush, style,
        );
    }
}

fn fill_polygon(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    points: &[Vector2],
    fill: &ID2D1Brush,
) -> Result<()> {
    let path: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    unsafe {
        if let Some(first) = points.first() {
            sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_FILLED);
            for point in points.iter().skip(1) {
                sink.AddLine(*point);
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }
    }
    let _ = unsafe { target.FillGeometry(&path, fill, None::<&ID2D1Brush>) };
    Ok(())
}

/// A 24-unit line icon drawn into a `size` box at `(cx, cy)`: processor,
/// graphics card, memory module, disk, battery and network, traced from the
/// reference mock and extended for the two added readings.
#[allow(clippy::too_many_arguments)]
fn mark(
    target: &ID2D1RenderTarget,
    metric: RailMetric,
    cx: f32,
    cy: f32,
    size: f32,
    ink: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) {
    let u = size / 24.0;
    let stroke = (1.55 * u).max(0.9);
    let px = |x: f32| cx + (x - 12.0) * u;
    let py = |y: f32| cy + (y - 12.0) * u;
    let shape = |left: f32, top: f32, width: f32, height: f32, radius: f32| {
        rr(px(left), py(top), width * u, height * u, radius * u)
    };
    match metric.index() {
        0 => {
            stroke_rr(target, &shape(5.0, 5.0, 14.0, 14.0, 3.0), ink, stroke);
            stroke_rr(target, &shape(9.0, 9.0, 6.0, 6.0, 1.0), ink, stroke);
            for offset in [9.0_f32, 15.0] {
                line(
                    target,
                    px(offset),
                    py(2.5),
                    px(offset),
                    py(5.0),
                    stroke,
                    ink,
                    style,
                );
                line(
                    target,
                    px(offset),
                    py(19.0),
                    px(offset),
                    py(21.5),
                    stroke,
                    ink,
                    style,
                );
                line(
                    target,
                    px(2.5),
                    py(offset),
                    px(5.0),
                    py(offset),
                    stroke,
                    ink,
                    style,
                );
                line(
                    target,
                    px(19.0),
                    py(offset),
                    px(21.5),
                    py(offset),
                    stroke,
                    ink,
                    style,
                );
            }
        }
        1 => {
            polyline(
                target,
                &[(px(2.0), py(5.0)), (px(4.0), py(5.0)), (px(4.0), py(19.0))],
                stroke,
                ink,
                style,
            );
            polyline(
                target,
                &[
                    (px(4.0), py(7.0)),
                    (px(20.0), py(7.0)),
                    (px(21.0), py(8.0)),
                    (px(21.0), py(16.0)),
                    (px(4.0), py(16.0)),
                ],
                stroke,
                ink,
                style,
            );
            polyline(
                target,
                &[
                    (px(7.0), py(16.0)),
                    (px(7.0), py(18.0)),
                    (px(14.0), py(18.0)),
                    (px(14.0), py(16.0)),
                ],
                stroke,
                ink,
                style,
            );
            line(
                target,
                px(17.0),
                py(10.0),
                px(18.0),
                py(10.0),
                stroke,
                ink,
                style,
            );
            line(
                target,
                px(17.0),
                py(13.0),
                px(18.0),
                py(13.0),
                stroke,
                ink,
                style,
            );
            ring_ellipse(target, px(10.0), py(11.5), 3.0 * u, stroke, ink);
            circle(target, px(10.0), py(11.5), 0.75 * u, ink);
        }
        2 => {
            stroke_rr(target, &shape(2.5, 6.0, 19.0, 10.0, 1.5), ink, stroke);
            for x in [6.0_f32, 10.0, 14.0, 18.0] {
                line(target, px(x), py(9.5), px(x), py(12.5), stroke, ink, style);
            }
            for x in [5.0_f32, 8.0, 11.0, 16.0, 19.0] {
                line(target, px(x), py(16.0), px(x), py(18.0), stroke, ink, style);
            }
        }
        3 => {
            polyline(
                target,
                &[
                    (px(3.0), py(14.0)),
                    (px(5.7), py(6.3)),
                    (px(6.8), py(5.0)),
                    (px(17.2), py(5.0)),
                    (px(18.3), py(6.3)),
                    (px(21.0), py(14.0)),
                ],
                stroke,
                ink,
                style,
            );
            stroke_rr(target, &shape(3.0, 13.0, 18.0, 6.0, 2.0), ink, stroke);
            line(
                target,
                px(6.0),
                py(16.0),
                px(7.6),
                py(16.0),
                stroke,
                ink,
                style,
            );
            line(
                target,
                px(10.0),
                py(16.0),
                px(11.6),
                py(16.0),
                stroke,
                ink,
                style,
            );
        }
        4 => {
            stroke_rr(target, &shape(3.0, 7.0, 15.0, 10.0, 2.0), ink, stroke);
            line(
                target,
                px(18.0),
                py(10.5),
                px(21.0),
                py(10.5),
                stroke,
                ink,
                style,
            );
            line(
                target,
                px(21.0),
                py(10.5),
                px(21.0),
                py(13.5),
                stroke,
                ink,
                style,
            );
            for offset in [7.0_f32, 10.5, 14.0] {
                line(
                    target,
                    px(6.0),
                    py(offset + 1.5),
                    px(10.0),
                    py(offset + 1.5),
                    stroke,
                    ink,
                    style,
                );
            }
        }
        5 => {
            for (x, top) in [(4.0_f32, 13.0_f32), (10.0, 9.0), (16.0, 4.5)] {
                line(target, px(x), py(19.0), px(x), py(top), stroke, ink, style);
            }
            polyline(
                target,
                &[(px(3.0), py(20.0)), (px(21.0), py(20.0))],
                stroke,
                ink,
                style,
            );
        }
        _ => {}
    }
}

/// The eight-toothed cog for the settings disc, 24 units across.
fn gear(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    unit: f32,
    fill: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let u = unit / 24.0;
    let teeth = 8.0_f32;
    let step = 360.0 / teeth;
    let outer = 9.2_f32;
    let inner = 6.4_f32;
    let half = 8.0_f32;
    let at = |angle: f32, radius: f32| -> Vector2 {
        let a = (angle - 90.0).to_radians();
        Vector2 {
            x: cx + a.cos() * radius * u,
            y: cy + a.sin() * radius * u,
        }
    };
    let path: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };
    unsafe {
        for tooth in 0..8 {
            let base = tooth as f32 * step;
            let corners = [
                (base - half, outer),
                (base + half, outer),
                (base + half + 4.0, inner),
                (base + step - half - 4.0, inner),
            ];
            for (corner, (angle, radius)) in corners.iter().enumerate() {
                let point = at(*angle, *radius);
                if tooth == 0 && corner == 0 {
                    sink.BeginFigure(point, D2D1_FIGURE_BEGIN_HOLLOW);
                } else {
                    sink.AddLine(point);
                }
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
    }
    unsafe {
        target.DrawGeometry(&path, fill, 1.7 * u, Some(style));
    }
    ring_ellipse(target, cx, cy, 2.6 * u, 1.7 * u, fill);
    Ok(())
}

fn ellipse_fill(target: &ID2D1RenderTarget, cx: f32, cy: f32, rx: f32, ry: f32, fill: &ID2D1Brush) {
    let shape = D2D1_ELLIPSE {
        point: Vector2 { x: cx, y: cy },
        radiusX: rx,
        radiusY: ry,
    };
    let _ = unsafe { target.FillEllipse(&shape, fill) };
}

/// A beamed music note drawn into a `size` box at `(cx, cy)`.
fn music_note(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    cx: f32,
    cy: f32,
    size: f32,
    fill: &ID2D1Brush,
) -> Result<()> {
    let u = size / 24.0;
    let px = |x: f32| cx + (x - 12.0) * u;
    let py = |y: f32| cy + (y - 12.0) * u;
    ellipse_fill(target, px(8.4), py(17.4), 2.9 * u, 2.2 * u, fill);
    ellipse_fill(target, px(17.2), py(15.6), 2.9 * u, 2.2 * u, fill);
    fill_rr(
        target,
        &rr(px(9.9), py(6.4), 2.0 * u, 11.2 * u, 0.7 * u),
        fill,
    );
    fill_rr(
        target,
        &rr(px(18.7), py(4.6), 2.0 * u, 11.2 * u, 0.7 * u),
        fill,
    );
    fill_polygon(
        target,
        factory,
        &[
            Vector2 {
                x: px(9.9),
                y: py(6.4),
            },
            Vector2 {
                x: px(20.7),
                y: py(4.6),
            },
            Vector2 {
                x: px(20.7),
                y: py(7.2),
            },
            Vector2 {
                x: px(9.9),
                y: py(9.0),
            },
        ],
        fill,
    )?;
    Ok(())
}

fn clip_text_at_scale(value: &str, limit: usize, scale: f32) -> String {
    let scale = sanitize_rail_text_scale(scale);
    let scaled = ((limit as f32) / scale).floor() as usize;
    let limit = scaled.max(1);
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= limit {
        value.to_string()
    } else {
        let mut out: String = chars.into_iter().take(limit.saturating_sub(1)).collect();
        out.push('\u{2026}');
        out
    }
}

fn clip_text(value: &str, limit: usize) -> String {
    clip_text_at_scale(value, limit, rail_text_scale_factor())
}

#[allow(clippy::too_many_arguments)]
fn draw_ring(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    palette: &RailPalette,
    layout: &RailLayout,
    index: usize,
    metric: RailMetric,
    value: Option<f32>,
    active: bool,
    style: &ID2D1StrokeStyle,
    opacity: f32,
    kind: RailVisualStyle,
    trend: &[f32; TREND_POINTS],
) -> Result<()> {
    let palette = palette.faded(opacity);
    let (cx, cy) = layout.ring_centres[index];
    let available = value.map(|reading| reading.clamp(0.0, 1.0));
    let share = available.unwrap_or(0.0);
    let track = brush(target, palette.track)?;
    let bar_track = brush(target, palette.bar_track)?;
    let accent_paint = palette.ring_accent(metric, available);
    let accent = brush(target, faded(accent_paint.solid, opacity))?;
    let ink = brush(target, palette.ink)?;

    let centre_y = match kind {
        RailVisualStyle::Ring => cy,
        RailVisualStyle::Bar | RailVisualStyle::Graph => cy - 10.0,
    };
    if active {
        if let Ok(face) = brush(target, palette.face) {
            circle(
                target,
                cx,
                centre_y,
                if kind == RailVisualStyle::Ring {
                    14.5
                } else {
                    12.5
                },
                &face,
            );
        }
    }

    match kind {
        RailVisualStyle::Ring => {
            ring_ellipse(target, cx, cy, RING_RADIUS_DIP, RING_STROKE_DIP, &track);
            if let Some(share) = available {
                if share > 0.004 {
                    let sweep = 360.0 * share;
                    if accent_paint.gradient && sweep > 0.5 {
                        gradient_arc(
                            target,
                            factory,
                            cx,
                            cy,
                            RING_RADIUS_DIP,
                            sweep,
                            RING_STROKE_DIP,
                            &accent_paint.stops,
                            opacity,
                            style,
                        )?;
                    } else {
                        arc(
                            target,
                            factory,
                            cx,
                            cy,
                            RING_RADIUS_DIP,
                            -90.0,
                            sweep,
                            RING_STROKE_DIP,
                            &accent,
                            style,
                        )?;
                    }
                }
            }
            mark(target, metric, cx, cy, GLYPH_SIZE_DIP, &ink, style);
        }
        RailVisualStyle::Bar => {
            let bar_width = 38.0_f32;
            let left = cx - bar_width / 2.0;
            fill_rr(target, &rr(left, cy + 7.0, bar_width, 8.0, 4.0), &bar_track);
            if let Some(share) = available {
                if share > 0.004 {
                    fill_rr(
                        target,
                        &rr(left, cy + 7.0, (bar_width * share).max(8.0), 8.0, 4.0),
                        &accent,
                    );
                }
            }
            mark(target, metric, cx, cy - 9.0, 15.0, &ink, style);
        }
        RailVisualStyle::Graph => {
            mark(target, metric, cx, cy - 11.0, 14.0, &ink, style);
            let left = cx - 20.0;
            let right = cx + 20.0;
            let top = cy + 1.0;
            let bottom = cy + 22.0;
            fill_rr(
                target,
                &rr(left, bottom, right - left, 1.5, 0.75),
                &bar_track,
            );
            if let Some(share) = available {
                let peak = trend
                    .iter()
                    .filter(|sample| sample.is_finite())
                    .fold(share, |current, sample| current.max(*sample))
                    .max(0.05);
                let step = (right - left) / (TREND_POINTS.saturating_sub(1).max(1)) as f32;
                let points: Vec<Option<(f32, f32)>> = trend
                    .iter()
                    .enumerate()
                    .map(|(sample, value)| {
                        value.is_finite().then(|| {
                            let y = bottom
                                - (value.clamp(0.0, 1.0) / peak).clamp(0.0, 1.0) * (bottom - top);
                            (left + sample as f32 * step, y)
                        })
                    })
                    .collect();
                for pair in points.windows(2) {
                    if let (Some(start), Some(end)) = (pair[0], pair[1]) {
                        line(target, start.0, start.1, end.0, end.1, 1.8, &accent, style);
                    }
                }
                if let Some(last) = points.last().copied().flatten() {
                    circle(target, last.0, last.1, 2.3, &accent);
                }
            }
        }
    }

    let label = match available {
        Some(share) => format!("{:.0}%", share * 100.0),
        None => "n/a".to_string(),
    };
    text(
        target,
        write,
        &label,
        if available.is_some() { 15.0 } else { 13.0 },
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(cx - 30.0, cy + 26.0, cx + 30.0, cy + 48.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    Ok(())
}
fn draw_slab(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    palette: &RailPalette,
    layout: &RailLayout,
    opacity: f32,
) -> Result<()> {
    let points = layout.contour().map(|(x, y)| Vector2 { x, y });
    let island = brush(target, faded(palette.island, opacity))?;
    fill_polygon(target, factory, &points, &island)
}

/// Dots at the foot of the slab showing which group of rail items is visible.
fn draw_scroll_hint(
    target: &ID2D1RenderTarget,
    palette: &RailPalette,
    layout: &RailLayout,
    item_count: usize,
    scroll_offset: usize,
) {
    if item_count <= RING_COUNT {
        return;
    }
    let pages = (item_count - RING_COUNT + 1).min(5);
    let active = scroll_offset.min(pages.saturating_sub(1));
    let Ok(ink) = brush(target, palette.ink2) else {
        return;
    };
    let Ok(track) = brush(target, palette.track) else {
        return;
    };
    let centre_x = layout.slab.left + SLAB_WIDTH_DIP / 2.0;
    let y = layout.slab.bottom() - 11.0;
    for page in 0..pages {
        let x = centre_x + (page as f32 - (pages as f32 - 1.0) / 2.0) * 7.5;
        if page == active {
            circle(target, x, y, 2.2, &ink);
        } else {
            circle(target, x, y, 1.5, &track);
        }
    }
}
fn draw_discs(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    palette: &RailPalette,
    layout: &RailLayout,
    media: &MediaInfo,
    style: &ID2D1StrokeStyle,
    opacity: f32,
) -> Result<()> {
    let palette = palette.faded(opacity);
    let settings = layout.settings_disc;
    let circle_brush = brush(target, palette.island)?;
    let grip = layout.grip_rect();
    let dots = brush(target, palette.ink)?;
    circle(
        target,
        grip.centre_x(),
        grip.centre_y(),
        grip.width / 2.0,
        &circle_brush,
    );
    for dx in [-4.0, 4.0] {
        for dy in [-7.0, 0.0, 7.0] {
            circle(
                target,
                grip.centre_x() + dx,
                grip.centre_y() + dy,
                1.8,
                &dots,
            );
        }
    }
    let border = brush(target, palette.island_line)?;
    let ink = brush(target, palette.ink)?;
    let music_tint = accent_solid(palette.music_accent, palette.light_surface);
    let settings_tint = accent_solid(palette.settings_accent, palette.light_surface);
    if layout.music_visible {
        let x = layout.music_disc.centre_x();
        let y = layout.music_disc.centre_y();
        let track = brush(target, palette.track)?;
        circle(target, x, y, 27.0, &circle_brush);
        match music_tint {
            // A chosen disc colour shows on the outer ring even with no
            // timeline, so the selection is visible without faking progress.
            Some(tint) => {
                let outer = brush(target, faded(tint, opacity))?;
                ring_ellipse(target, x, y, 26.5, 1.0, &outer);
            }
            None => ring_ellipse(target, x, y, 26.5, 1.0, &border),
        }
        music_note(target, factory, x, y, 22.0, &ink)?;
        ring_ellipse(target, x, y, 22.75, 1.75, &track);
        if media.has_session && media.has_timeline {
            let fg = match music_tint {
                Some(tint) => brush(target, faded(tint, opacity))?,
                None => brush(target, palette.music)?,
            };
            let sweep = 360.0 * media.position.clamp(0.0, 1.0);
            arc(target, factory, x, y, 22.75, -90.0, sweep, 1.75, &fg, style)?;
        }
    }

    // Settings disc: a circle with the cog mark.
    circle(
        target,
        settings.centre_x(),
        settings.centre_y(),
        27.0,
        &circle_brush,
    );
    match settings_tint {
        Some(tint) => {
            let outer = brush(target, faded(tint, opacity))?;
            ring_ellipse(
                target,
                settings.centre_x(),
                settings.centre_y(),
                26.5,
                1.0,
                &outer,
            );
        }
        None => ring_ellipse(
            target,
            settings.centre_x(),
            settings.centre_y(),
            26.5,
            1.0,
            &border,
        ),
    }
    gear(
        target,
        factory,
        settings.centre_x(),
        settings.centre_y(),
        24.0,
        &ink,
        style,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_card(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &RailPalette,
    area: RectF,
    metric: RailMetric,
    card: &CardMetric,
    value: Option<f32>,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let background = brush(target, palette.island)?;
    let border = brush(target, palette.island_line)?;
    let shape = rounded_rect(area, 14.0);
    fill_rr(target, &shape, &background);
    stroke_rr(target, &shape, &border, 1.0);

    let accent = brush(target, palette.ring_accent(metric, value).solid)?;
    let ink = brush(target, palette.ink)?;
    let ink2 = brush(target, palette.ink2)?;
    let bar_track = brush(target, palette.bar_track)?;

    mark(
        target,
        metric,
        area.left + 21.0,
        area.top + 21.0,
        14.0,
        &accent,
        style,
    );
    text(
        target,
        write,
        card.title,
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(
            area.left + 36.0,
            area.top + 12.0,
            area.right() - 12.0,
            area.top + 31.0,
        ),
        &ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    for (row, data) in card.rows.iter().enumerate() {
        let top = area.top + 40.0 + row as f32 * 47.0;
        text(
            target,
            write,
            data.label,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(area.left + 14.0, top, area.left + 110.0, top + 15.0),
            &ink,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        text(
            target,
            write,
            &data.meta,
            10.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(area.left + 82.0, top + 2.0, area.right() - 14.0, top + 15.0),
            &ink2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        let track = rr(area.left + 14.0, top + 18.0, area.width - 28.0, 3.0, 1.5);
        fill_rr(target, &track, &bar_track);
        let share = data.share.clamp(0.0, 1.0);
        if share > 0.002 {
            let fill = rr(
                area.left + 14.0,
                top + 18.0,
                ((area.width - 28.0) * share).max(3.0),
                3.0,
                1.5,
            );
            fill_rr(target, &fill, &accent);
        }
        text(
            target,
            write,
            &data.figure,
            10.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(
                area.left + 14.0,
                top + 25.0,
                area.right() - 14.0,
                top + 37.0,
            ),
            &ink2,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }
    Ok(())
}
fn curve_to(
    sink: &ID2D1GeometrySink,
    from: Vector2,
    control1: Vector2,
    control2: Vector2,
    to: Vector2,
) {
    for point in curve_points(from, control1, control2, to) {
        let _ = unsafe { sink.AddLine(point) };
    }
}

fn curve_points(from: Vector2, control1: Vector2, control2: Vector2, to: Vector2) -> [Vector2; 14] {
    std::array::from_fn(|step| {
        let t = (step + 1) as f32 / 14.0;
        let u = 1.0 - t;
        Vector2 {
            x: u * u * u * from.x
                + 3.0 * u * u * t * control1.x
                + 3.0 * u * t * t * control2.x
                + t * t * t * to.x,
            y: u * u * u * from.y
                + 3.0 * u * u * t * control1.y
                + 3.0 * u * t * t * control2.y
                + t * t * t * to.y,
        }
    })
}

/// Outside boundary of the media body and clock tab, excluding their shared seam.
pub(crate) fn music_outline(area: RectF) -> Vec<Vector2> {
    let p = |x: f32, y: f32| Vector2 {
        x: area.left + x,
        y: area.top + y,
    };
    let mut path = Vec::with_capacity(90);
    path.extend([p(28.0, 0.0), p(138.0, 0.0)]);
    path.extend(curve_points(
        p(138.0, 0.0),
        p(150.0, 0.0),
        p(156.0, 7.0),
        p(161.0, 17.0),
    ));
    path.push(p(219.0, 17.0));
    path.extend(curve_points(
        p(219.0, 17.0),
        p(234.0, 17.0),
        p(246.0, 29.0),
        p(246.0, 46.0),
    ));
    path.extend(curve_points(
        p(243.0, 45.0),
        p(255.0, 45.0),
        p(264.0, 54.0),
        p(264.0, 66.0),
    ));
    path.push(p(264.0, 177.0));
    path.extend(curve_points(
        p(264.0, 177.0),
        p(264.0, 194.0),
        p(250.0, 205.0),
        p(232.0, 205.0),
    ));
    path.push(p(32.0, 205.0));
    path.extend(curve_points(
        p(32.0, 205.0),
        p(14.0, 205.0),
        p(0.0, 194.0),
        p(0.0, 177.0),
    ));
    path.push(p(0.0, 28.0));
    path.extend(curve_points(
        p(0.0, 28.0),
        p(0.0, 12.0),
        p(14.0, 0.0),
        p(28.0, 0.0),
    ));
    path
}

fn music_source_label(music: &MediaInfo) -> &str {
    let app = music.app.trim();
    if !music.has_session || app.is_empty() {
        return "Media";
    }
    let id = app.to_ascii_lowercase();
    if id.contains("spotify") {
        "Spotify"
    } else if id.contains("youtube music") || id.contains("youtubemusic") {
        "YouTube Music"
    } else if id.contains("youtube") {
        "YouTube"
    } else if id.contains("applemusic") || id.contains("apple music") {
        "Apple Music"
    } else if id.contains("vlc") {
        "VLC"
    } else if id == "edge"
        || id.contains("msedge")
        || id.contains("microsoftedge")
        || id.contains("microsoft edge")
    {
        "Edge"
    } else if id.contains("chrome") {
        "Chrome"
    } else if id.contains("firefox") {
        "Firefox"
    } else {
        app
    }
}

fn provider_mark(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    style: &ID2D1StrokeStyle,
    source: &str,
    tile: RectF,
    base: &ID2D1Brush,
    glyph: &ID2D1Brush,
) -> Result<()> {
    let x = tile.centre_x();
    let y = tile.centre_y();
    let u = tile.width / 24.0;
    let point = |dx: f32, dy: f32| Vector2 {
        x: x + dx * u,
        y: y + dy * u,
    };
    let square = rr(tile.left, tile.top, tile.width, tile.height, 6.0 * u);
    match source {
        "Spotify" => {
            circle(target, x, y, 12.0 * u, base);
            let waves = [(13.0, 48.0, 2.0), (16.7, 42.0, 1.7), (20.0, 36.0, 1.5)];
            for (dy, sweep, weight) in waves {
                arc(
                    target,
                    factory,
                    x - 2.0 * u,
                    y + dy * u,
                    17.0 * u,
                    277.0 - sweep / 2.0,
                    sweep,
                    weight * u,
                    glyph,
                    style,
                )?;
            }
        }
        "YouTube" | "YouTube Music" => {
            let video = rr(tile.left, y - 8.5 * u, tile.width, 17.0 * u, 5.0 * u);
            fill_rr(target, &video, base);
            let play = [point(-3.0, -4.5), point(5.0, 0.0), point(-3.0, 4.5)];
            fill_polygon(target, factory, &play, glyph)?;
        }
        "VLC" => {
            fill_rr(target, &square, base);
            let cone = [point(0.0, -9.0), point(-6.5, 6.0), point(6.5, 6.0)];
            fill_polygon(target, factory, &cone, glyph)?;
            for (dy, half) in [(-3.5, 3.5), (1.0, 5.5)] {
                let w = half * u;
                fill_rect(target, x - w, y + dy * u, 2.0 * w, 1.6 * u, base);
            }
            let foot = rr(x - 8.0 * u, y + 5.0 * u, 16.0 * u, 2.5 * u, u);
            fill_rr(target, &foot, glyph);
        }
        "Edge" | "Chrome" | "Firefox" | "Browser" => {
            circle(target, x, y, 12.0 * u, base);
            ring_ellipse(target, x, y, 7.5 * u, 1.4 * u, glyph);
            ellipse_fill(target, x, y, 4.0 * u, 7.5 * u, glyph);
            ellipse_fill(target, x, y, 2.6 * u, 6.8 * u, base);
            let r = 7.5 * u;
            line(target, x - r, y, x + r, y, 1.4 * u, glyph, style);
        }
        "Apple Music" => {
            fill_rr(target, &square, base);
            music_note(target, factory, x - u, y, tile.width, glyph)?;
        }
        _ => {
            circle(target, x, y, 12.0 * u, base);
            music_note(target, factory, x - u, y, 20.0 * u, glyph)?;
        }
    }
    Ok(())
}

fn music_status_label(music: &MediaInfo) -> &'static str {
    if !music.has_session {
        "NO MEDIA"
    } else if music.playing {
        "NOW PLAYING"
    } else {
        "PAUSED"
    }
}

fn music_context_label(music: &MediaInfo) -> &str {
    if !music.has_session {
        "No active session"
    } else if !music.album.trim().is_empty() {
        music.album.trim()
    } else {
        music_artist_label(music)
    }
}

fn music_title_label(music: &MediaInfo) -> &str {
    if !music.has_session {
        "Nothing playing"
    } else if !music.title.trim().is_empty() {
        music.title.trim()
    } else {
        "Untitled"
    }
}

fn music_artist_label(music: &MediaInfo) -> &str {
    if !music.has_session {
        "Play music in a media app"
    } else if !music.artist.trim().is_empty() {
        music.artist.trim()
    } else if !music.app.trim().is_empty() {
        music_source_label(music)
    } else {
        "Media session"
    }
}

/// Keep the clock at the right of the 264 by 205 panel on either rail edge.
fn draw_music(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    palette: &RailPalette,
    style: &ID2D1StrokeStyle,
    area: RectF,
    music_state: &MediaInfo,
) -> Result<()> {
    let point = |x: f32, y: f32| Vector2 {
        x: area.left + x,
        y: area.top + y,
    };

    // The body silhouette.
    let body: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    {
        let sink = unsafe { body.Open()? };
        unsafe {
            sink.BeginFigure(point(28.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(point(138.0, 0.0));
            curve_to(
                &sink,
                point(138.0, 0.0),
                point(150.0, 0.0),
                point(156.0, 7.0),
                point(161.0, 17.0),
            );
            curve_to(
                &sink,
                point(161.0, 17.0),
                point(170.0, 35.0),
                point(181.0, 45.0),
                point(198.0, 45.0),
            );
            sink.AddLine(point(243.0, 45.0));
            curve_to(
                &sink,
                point(243.0, 45.0),
                point(255.0, 45.0),
                point(264.0, 54.0),
                point(264.0, 66.0),
            );
            sink.AddLine(point(264.0, 177.0));
            curve_to(
                &sink,
                point(264.0, 177.0),
                point(264.0, 194.0),
                point(250.0, 205.0),
                point(232.0, 205.0),
            );
            sink.AddLine(point(32.0, 205.0));
            curve_to(
                &sink,
                point(32.0, 205.0),
                point(14.0, 205.0),
                point(0.0, 194.0),
                point(0.0, 177.0),
            );
            sink.AddLine(point(0.0, 28.0));
            curve_to(
                &sink,
                point(0.0, 28.0),
                point(0.0, 12.0),
                point(14.0, 0.0),
                point(28.0, 0.0),
            );
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }
    }
    let background = brush(target, palette.island)?;
    let border = brush(target, palette.island_line)?;
    let _ = unsafe { target.FillGeometry(&body, &background, None::<&ID2D1Brush>) };
    let _ = unsafe { target.DrawGeometry(&body, &border, 1.0, None::<&ID2D1StrokeStyle>) };

    // The green clock flare.
    let tab: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    {
        let sink = unsafe { tab.Open()? };
        unsafe {
            sink.BeginFigure(point(160.0, 17.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(point(219.0, 17.0));
            curve_to(
                &sink,
                point(219.0, 17.0),
                point(234.0, 17.0),
                point(246.0, 29.0),
                point(246.0, 46.0),
            );
            sink.AddLine(point(198.0, 46.0));
            curve_to(
                &sink,
                point(198.0, 46.0),
                point(180.0, 46.0),
                point(169.0, 35.0),
                point(160.0, 17.0),
            );
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
        }
    }
    // Clip the clock flare to the body silhouette so it can never protrude
    // past the music panel edge.
    let tab_clipped: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    {
        let sink = unsafe { tab_clipped.Open()? };
        unsafe {
            body.CombineWithGeometry(&tab, D2D1_COMBINE_MODE_INTERSECT, None, 0.25, &sink)?;
            sink.Close()?;
        }
    }
    let tab_fill = brush(target, palette.time_tab)?;
    let _ = unsafe { target.FillGeometry(&tab_clipped, &tab_fill, None::<&ID2D1Brush>) };

    let ink = brush(target, palette.ink)?;
    let ink2 = brush(target, palette.ink2)?;
    let ink3 = brush(target, palette.ink3)?;
    let green = brush(target, palette.music)?;
    let time_ink = brush(target, palette.time_ink)?;
    let on_music = brush(target, palette.on_music)?;
    let card = brush(target, palette.music_card)?;
    let face = brush(target, palette.face)?;
    let bar_track = brush(target, palette.bar_track)?;
    let soft_line = brush(target, palette.face_line)?;

    let x = area.left;
    let y = area.top;
    let playing = music_state.has_session && music_state.playing;
    let source = music_source_label(music_state);
    let tint = brush(target, faded(palette.music, 0.10))?;
    let clock = crate::clock::local_hhmm_ampm();
    text(
        target,
        write,
        &clock,
        10.5,
        DWRITE_FONT_WEIGHT_BOLD,
        rect(x + 184.0, y + 23.0, x + 239.0, y + 41.0),
        &time_ink,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    let compact = source.chars().count() > 8;
    let start = x + if compact { 15.0 } else { 34.0 };
    provider_mark(
        target,
        factory,
        style,
        source,
        RectF::new(start, y + 11.0, 25.0, 25.0),
        &green,
        &on_music,
    )?;
    text(
        target,
        write,
        &clip_text(source, 14),
        if compact { 14.0 } else { 17.0 },
        DWRITE_FONT_WEIGHT_BOLD,
        rect(start + 30.0, y + 12.0, x + 160.0, y + 37.0),
        &green,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let band = rr(x + 0.5, y + 45.0, area.width - 1.0, 71.0, 21.0);
    fill_rr(target, &band, &card);
    stroke_rr(target, &band, &soft_line, 1.0);
    let art = rr(x + 25.0, y + 53.5, 54.0, 54.0, 10.0);
    fill_rr(target, &art, &face);
    if music_state.has_session {
        fill_rr(target, &art, &tint);
    }
    stroke_rr(target, &art, &border, 1.0);
    provider_mark(
        target,
        factory,
        style,
        source,
        RectF::new(x + 36.0, y + 64.5, 32.0, 32.0),
        if music_state.has_session {
            &green
        } else {
            &ink3
        },
        &on_music,
    )?;

    circle(target, x + 94.0, y + 60.0, 1.6, &ink);
    text(
        target,
        write,
        music_status_label(music_state),
        10.0,
        DWRITE_FONT_WEIGHT_BOLD,
        rect(x + 99.0, y + 53.0, x + 219.0, y + 68.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let bx = x + 230.0;
    let by = y + 60.0;
    if playing {
        circle(target, bx, by, 5.8, &green);
        polyline(
            target,
            &[(bx - 2.5, by), (bx - 0.5, by + 2.0), (bx + 2.6, by - 1.5)],
            1.4,
            &on_music,
            style,
        );
    } else {
        ring_ellipse(target, bx, by, 5.2, 1.2, &ink3);
        for dx in [-1.5, 1.5] {
            let px = bx + dx;
            line(target, px, by - 2.0, px, by + 2.0, 1.4, &ink2, style);
        }
    }
    let context_fill = if music_state.has_session {
        &tint
    } else {
        &soft_line
    };
    fill_rr(
        target,
        &rr(x + 91.0, y + 71.0, 151.0, 20.0, 6.0),
        context_fill,
    );
    let context_ink = if music_state.has_session {
        &green
    } else {
        &ink2
    };
    text(
        target,
        write,
        &clip_text(music_context_label(music_state), 22),
        11.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(x + 97.0, y + 73.0, x + 237.0, y + 90.0),
        context_ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let artist = music_artist_label(music_state);
    let secondary = if music_state.has_session && !music_state.album.trim().is_empty() {
        artist
    } else {
        source
    };
    text(
        target,
        write,
        &clip_text(secondary, 25),
        10.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(x + 97.0, y + 93.0, x + 237.0, y + 109.0),
        &ink2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text(
        target,
        write,
        &clip_text(music_title_label(music_state), 28),
        14.0,
        DWRITE_FONT_WEIGHT_BOLD,
        rect(x + 12.0, y + 118.0, area.right() - 12.0, y + 138.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    text(
        target,
        write,
        &clip_text(artist, 34),
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(x + 12.0, y + 136.0, area.right() - 12.0, y + 153.0),
        &ink2,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;

    // Timeline bar and times only when the player reports a real timeline.
    let bar_left = area.left + 28.0;
    let bar_right = area.right() - 28.0;
    if music_state.has_session && music_state.has_timeline {
        fill_rr(
            target,
            &rr(bar_left, y + 155.0, bar_right - bar_left, 3.0, 1.5),
            &bar_track,
        );
        let share = music_state.position.clamp(0.0, 1.0);
        let fill_width = (bar_right - bar_left) * share;
        if fill_width > 0.5 {
            let progress = rr(bar_left, y + 155.0, fill_width, 3.0, 1.5);
            fill_rr(target, &progress, &green);
        }
        circle(target, bar_left + fill_width, y + 156.5, 3.0, &green);
        let middle = (bar_left + bar_right) / 2.0;
        text(
            target,
            write,
            &music_state.elapsed,
            9.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(bar_left, y + 160.0, middle, y + 174.0),
            &ink2,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        text(
            target,
            write,
            &music_state.total,
            9.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(middle, y + 160.0, bar_right, y + 174.0),
            &ink2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
    }

    // Transport controls, wired to the media session.
    let cy = area.top + 184.0;
    let cx = area.centre_x();
    let u = 26.0 / 24.0;
    let prev = cx - 49.5;
    let next = cx + 49.5;
    let icon = |bx: f32, by: f32, centre: f32| Vector2 {
        x: centre + (bx - 12.0) * u,
        y: cy + (by - 12.0) * u,
    };
    let control_brush = if music_state.has_session {
        &ink2
    } else {
        &ink3
    };
    fill_polygon(
        target,
        factory,
        &[
            icon(18.5, 6.2, prev),
            icon(18.5, 17.8, prev),
            icon(9.8, 12.0, prev),
        ],
        control_brush,
    )?;
    fill_rr(
        target,
        &rr(
            prev + (5.6 - 12.0) * u,
            cy + (5.4 - 12.0) * u,
            2.4 * u,
            13.2 * u,
            1.2 * u,
        ),
        control_brush,
    );
    fill_polygon(
        target,
        factory,
        &[
            icon(5.5, 6.2, next),
            icon(5.5, 17.8, next),
            icon(14.2, 12.0, next),
        ],
        control_brush,
    )?;
    fill_rr(
        target,
        &rr(
            next + (16.0 - 12.0) * u,
            cy + (5.4 - 12.0) * u,
            2.4 * u,
            13.2 * u,
            1.2 * u,
        ),
        control_brush,
    );
    let transport_fill = if music_state.has_session {
        &green
    } else {
        &soft_line
    };
    let transport_ink = if music_state.has_session {
        &on_music
    } else {
        &ink2
    };
    circle(target, cx, cy, 13.0, transport_fill);
    let p = 16.0 / 24.0;
    if playing {
        for bx in [6.0_f32, 14.0] {
            fill_rr(
                target,
                &rr(
                    cx + (bx - 12.0) * p,
                    cy + (4.0 - 12.0) * p,
                    4.0 * p,
                    16.0 * p,
                    1.5 * p,
                ),
                transport_ink,
            );
        }
    } else {
        fill_polygon(
            target,
            factory,
            &[
                Vector2 {
                    x: cx + (9.0 - 12.0) * p,
                    y: cy + (5.6 - 12.0) * p,
                },
                Vector2 {
                    x: cx + (9.0 - 12.0) * p,
                    y: cy + (18.4 - 12.0) * p,
                },
                Vector2 {
                    x: cx + (19.0 - 12.0) * p,
                    y: cy,
                },
            ],
            transport_ink,
        )?;
    }
    Ok(())
}

fn draw_sheet(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &RailPalette,
    area: RectF,
    hovered: Option<usize>,
) -> Result<()> {
    let background = brush(target, palette.island)?;
    let border = brush(target, palette.island_line)?;
    let shape = rounded_rect(area, 14.0);
    fill_rr(target, &shape, &background);
    stroke_rr(target, &shape, &border, 1.0);

    let ink = brush(target, palette.ink)?;
    let hover_brush = brush(target, palette.face)?;
    for (index, row) in ["Settings", "Show rail controls", "Exit"]
        .iter()
        .enumerate()
    {
        let top = area.top + 6.0 + index as f32 * 34.0;
        if hovered == Some(index) {
            fill_rr(
                target,
                &rr(area.left + 6.0, top, area.width - 12.0, 30.0, 8.0),
                &hover_brush,
            );
        }
        text(
            target,
            write,
            row,
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(area.left + 16.0, top + 7.0, area.right() - 16.0, top + 27.0),
            &ink,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }
    Ok(())
}

fn set_transform(target: &ID2D1RenderTarget, matrix: Matrix3x2) {
    unsafe {
        target.SetTransform(&matrix);
    }
}

/// The light on the screen edge at the pointer's row.
fn draw_cue(
    target: &ID2D1RenderTarget,
    palette: &RailPalette,
    layout: &RailLayout,
    height: f32,
    opacity: f32,
    origin_y: f32,
) {
    let centre_x = match layout.edge {
        RailEdge::Right => layout.work_width_rail,
        RailEdge::Left => 0.0,
    };
    let half = 3.0_f32;
    if let Ok(glow) = brush(target, faded(palette.light, 0.24 * opacity)) {
        let halo = rr(
            centre_x - half - 4.0,
            origin_y - height / 2.0 - 6.0,
            half * 2.0 + 8.0,
            height + 12.0,
            (half + 4.0).min(7.0),
        );
        fill_rr(target, &halo, &glow);
    }
    if let Ok(core) = brush(target, faded(palette.light, opacity)) {
        let bar = rr(
            centre_x - half,
            origin_y - height / 2.0,
            half * 2.0,
            height,
            half.min(3.0),
        );
        fill_rr(target, &bar, &core);
    }
}

pub(crate) fn draw_preview(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    layout: &RailLayout,
    settings: &norlith_core::settings::CleanerSettings,
    theme: AppTheme,
    reveal: f32,
    readings: &crate::rail::PreviewReadings,
) -> Result<()> {
    let mut saved = identity();
    set_rail_text_scale_percent(settings.rail_text_scale_percent);
    // SAFETY: the host keeps the canvas alive; restore its page transform on
    // both success and drawing failure. Geometry must use this target's factory.
    let factory = unsafe {
        target.GetTransform(&mut saved);
        target.GetFactory()?
    };
    let palette = RailPalette::for_look(theme, RailLook::from_settings(settings));
    let style = stroke_style(&factory)?;
    let items = &settings.rail_items;
    let offset = readings.offset.min(items.len().saturating_sub(RING_COUNT));
    let anchor = if layout.edge == RailEdge::Left {
        layout.slab.left
    } else {
        layout.slab.right()
    };
    let entrance = scaled_about(
        anchor,
        layout.slab.centre_y(),
        0.0,
        0.0,
        0.1 + 0.9 * clamp01(reveal),
    );
    set_transform(
        target,
        multiply(multiply(entrance, work_transform(layout)), saved),
    );
    let result = (|| {
        draw_slab(target, &factory, &palette, layout, 1.0)?;
        for (slot, metric) in items
            .iter()
            .skip(offset)
            .take(RING_COUNT)
            .copied()
            .enumerate()
        {
            draw_ring(
                target,
                &factory,
                write,
                &palette,
                layout,
                slot,
                metric,
                readings.values[metric.index()],
                false,
                &style,
                1.0,
                settings.rail_visual_style,
                &readings.trends[metric.index()],
            )?;
        }
        draw_scroll_hint(target, &palette, layout, items.len(), offset);
        draw_discs(
            target,
            &factory,
            &palette,
            layout,
            &readings.media,
            &style,
            1.0,
        )
    })();
    set_transform(target, saved);
    result
}

/// Draws the full rail scene at `scene.elapsed_ms` into the current target.
pub fn draw_scene(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    layout: &RailLayout,
    scene: &Scene,
) -> Result<()> {
    let palette = RailPalette::for_look(scene.theme, scene.look);
    set_rail_text_scale_percent(scene.rail_text_scale_percent);
    let style = stroke_style(factory)?;
    let base = work_transform(layout);
    let dir = match layout.edge {
        RailEdge::Right => 1.0_f32,
        RailEdge::Left => -1.0_f32,
    };
    let u = scene.elapsed_ms.min(REVEAL_MS) as f32;
    let origin_y = layout.slab.top + layout.slab.height * scene.entry_fraction.clamp(0.1, 0.9);
    set_transform(target, base);
    if scene.armed || (scene.variant == RailVariant::GlowOnly && u < 95.0) {
        draw_cue(target, &palette, layout, 56.0, 0.75, origin_y);
        set_transform(target, identity());
        return Ok(());
    }
    let grow = ease_out(clamp01(u / 260.0));
    let edge = if dir > 0.0 {
        layout.slab.right()
    } else {
        layout.slab.left
    };
    let mut local = identity();
    let mut opacity = 1.0;
    match scene.variant {
        RailVariant::Balloon => {
            local.m11 = lerp(0.05, 1.0, grow);
            local.m22 = lerp(0.15, 1.0, grow);
            local.m31 = edge * (1.0 - local.m11);
            local.m32 = origin_y * (1.0 - local.m22);
        }
        RailVariant::Slide => local = translated(dir * (1.0 - grow) * SLAB_WIDTH_DIP, 0.0),
        RailVariant::Fade => opacity = ease_out(clamp01(u / 170.0)),
        RailVariant::GlowOnly => {}
    }
    let discs_opacity = ease_out(clamp01((u - 190.0) / 160.0));
    let scroll = ease_out(clamp01(scene.scroll_progress));
    {
        let slab_matrix = multiply(local, base);
        set_transform(target, slab_matrix);
        draw_slab(target, factory, &palette, layout, opacity)?;
        for index in 0..scene.visible_slots.min(RING_COUNT) {
            let (cx, cy) = layout.ring_centres[index];
            let stagger = (cy - origin_y).abs() / RING_PITCH_DIP * 20.0;
            let enter = ease_out(clamp01((u - 114.0 - stagger) / 155.0)) * scroll;
            if enter <= 0.001 {
                continue;
            }
            let dx = if scene.variant == RailVariant::Fade {
                0.0
            } else {
                dir * 5.0 * (1.0 - enter)
            };
            let local = scaled_about(cx, cy, dx, 6.0 * (1.0 - scroll), 0.96 + 0.04 * enter);
            set_transform(target, multiply(local, slab_matrix));
            draw_ring(
                target,
                factory,
                write,
                &palette,
                layout,
                index,
                scene.items[index],
                scene.values[index],
                matches!(scene.panel, RailPanel::Card(active) if active == index),
                &style,
                enter,
                scene.style,
                &scene.trends[index],
            )?;
            set_transform(target, slab_matrix);
        }
        if discs_opacity > 0.0 {
            draw_scroll_hint(
                target,
                &palette.faded(discs_opacity),
                layout,
                scene.item_count,
                scene.scroll_offset,
            );
        }
        set_transform(target, base);
    }

    if discs_opacity > 0.001 {
        if scene.variant != RailVariant::Fade {
            set_transform(
                target,
                multiply(translated(dir * 5.0 * (1.0 - discs_opacity), 0.0), base),
            );
        }
        draw_discs(
            target,
            factory,
            &palette,
            layout,
            &scene.music,
            &style,
            discs_opacity,
        )?;
    }

    if scene.elapsed_ms < REVEAL_MS || scroll < 1.0 {
        set_transform(target, identity());
        return Ok(());
    }
    set_transform(target, panel_work_transform(layout));
    match scene.panel {
        RailPanel::Card(ring) => {
            let index = ring.min(RING_COUNT - 1);
            if scene.slot_visible(index) {
                let area = layout.card_rect(index);
                draw_card(
                    target,
                    write,
                    &palette,
                    area,
                    scene.items[index],
                    &scene.cards[index],
                    scene.values[index],
                    &style,
                )?;
            }
        }
        RailPanel::Music => {
            let area = layout.music_rect();
            draw_music(target, factory, write, &palette, &style, area, &scene.music)?;
        }
        RailPanel::Sheet => {
            let area = layout.sheet_rect();
            draw_sheet(target, write, &palette, area, scene.sheet_hover)?;
        }
        RailPanel::None => {}
    }
    set_transform(target, identity());
    Ok(())
}

pub fn panel_hit(layout: &RailLayout, panel: RailPanel, x: f32, y: f32) -> bool {
    let Some(area) = panel_bounds(layout, panel).filter(|area| area.contains(x, y)) else {
        return false;
    };
    if panel == RailPanel::Music {
        return music_outline(area).windows(2).fold(false, |inside, edge| {
            let (a, b) = (edge[0], edge[1]);
            inside ^ ((a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x)
        });
    }
    let dx = x - x.clamp(area.left + 14.0, area.right() - 14.0);
    let dy = y - y.clamp(area.top + 14.0, area.bottom() - 14.0);
    dx.hypot(dy) <= 14.0
}

pub fn panel_bounds(layout: &RailLayout, panel: RailPanel) -> Option<RectF> {
    match panel {
        RailPanel::None => None,
        RailPanel::Card(ring) => Some(layout.card_rect(ring)),
        RailPanel::Music => Some(layout.music_rect()),
        RailPanel::Sheet => Some(layout.sheet_rect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_corners_and_clock_cutout_are_not_clickable() {
        let layout = RailLayout::compute(
            RectF::new(0.0, 0.0, 1280.0, 720.0),
            120.0,
            51,
            RailEdge::Right,
        );
        for panel in [RailPanel::Card(0), RailPanel::Music, RailPanel::Sheet] {
            let area = panel_bounds(&layout, panel).unwrap();
            assert!(!panel_hit(&layout, panel, area.left, area.top));
            assert!(panel_hit(&layout, panel, area.centre_x(), area.centre_y()));
        }
        let music = layout.music_rect();
        assert!(!panel_hit(
            &layout,
            RailPanel::Music,
            music.left + 200.0,
            music.top + 8.0
        ));
        assert!(panel_hit(
            &layout,
            RailPanel::Music,
            music.left + 200.0,
            music.top + 25.0
        ));
    }

    #[test]
    fn rail_palette_distinguishes_light_dark_and_amoled() {
        let light = RailPalette::for_theme(AppTheme::Light);
        let dark = RailPalette::for_theme(AppTheme::Dark);
        let system_dark = RailPalette::for_theme(AppTheme::System);
        let amoled = RailPalette::for_theme(AppTheme::Amoled);

        assert!(light.island.r > 0.9);
        assert!(dark.island.r < 0.1 && dark.island.r > amoled.island.r);
        assert!(dark.face.r > amoled.face.r);
        assert_eq!(amoled.face.r, 0.0);
        assert!(dark.panel.r > amoled.panel.r);
        assert!(dark.music_card.r > amoled.music_card.r);
        assert_eq!(system_dark.face.r, dark.face.r);
    }

    #[test]
    fn media_sources_recognize_app_ids_and_preserve_unknown_names() {
        let mut info = MediaInfo {
            has_session: true,
            ..MediaInfo::default()
        };
        for (app, label) in [
            ("SpotifyAB.SpotifyMusic_xyz!Spotify", "Spotify"),
            ("YouTube Music", "YouTube Music"),
            ("YOUTUBE", "YouTube"),
            ("AppleInc.AppleMusic_xyz!App", "Apple Music"),
            ("vlc.exe", "VLC"),
            ("MSEdge.exe", "Edge"),
            ("  My Player  ", "My Player"),
        ] {
            info.app = app.into();
            assert_eq!(music_source_label(&info), label);
        }
    }

    #[test]
    fn music_labels_use_real_session_or_honest_empty_state() {
        let mut info = MediaInfo::default();
        assert_eq!(music_source_label(&info), "Media");
        assert_eq!(music_status_label(&info), "NO MEDIA");
        assert_eq!(music_title_label(&info), "Nothing playing");

        info.has_session = true;
        info.app = "Spotify".into();
        info.title = "Track".into();
        info.artist = "Artist".into();
        info.album = "Album".into();
        info.playing = true;
        assert_eq!(music_source_label(&info), "Spotify");
        assert_eq!(music_status_label(&info), "NOW PLAYING");
        assert_eq!(music_context_label(&info), "Album");
        assert_eq!(music_title_label(&info), "Track");
        assert_eq!(music_artist_label(&info), "Artist");

        info.playing = false;
        assert_eq!(music_status_label(&info), "PAUSED");
        info.album.clear();
        assert_eq!(music_context_label(&info), "Artist");
        info.artist.clear();
        assert_eq!(music_context_label(&info), "Spotify");
        info.app.clear();
        assert_eq!(music_source_label(&info), "Media");
        assert_eq!(music_context_label(&info), "Media session");
        info.title.clear();
        assert_eq!(music_title_label(&info), "Untitled");
        assert_eq!(music_artist_label(&info), "Media session");

        info.has_session = false;
        info.app = "Spotify".into();
        info.album = "Stale album".into();
        info.artist = "Stale artist".into();
        assert_eq!(music_source_label(&info), "Media");
        assert_eq!(music_context_label(&info), "No active session");
        assert_eq!(music_artist_label(&info), "Play music in a media app");
    }

    fn same_color(left: D2D1_COLOR_F, right: D2D1_COLOR_F) -> bool {
        (left.r - right.r).abs() < 1e-6
            && (left.g - right.g).abs() < 1e-6
            && (left.b - right.b).abs() < 1e-6
            && (left.a - right.a).abs() < 1e-6
    }

    fn look(theme: RailTheme, gradient: bool) -> RailLook {
        RailLook {
            rail_theme: theme,
            gradient_rings: gradient,
            ..RailLook::default()
        }
    }

    fn dark_accent(theme: RailTheme, gradient: bool, share: f32) -> RingAccentPaint {
        let accent_look = look(theme, gradient);
        preview_ring_accent(AppTheme::Dark, &accent_look, RailMetric::Cpu, share)
    }

    fn luminance(value: D2D1_COLOR_F) -> f32 {
        0.2126 * value.r + 0.7152 * value.g + 0.0722 * value.b
    }

    #[test]
    fn rail_text_scale_fits_labels_at_range_ends() {
        let sample = "A very long track title indeed";
        let small = clip_text_at_scale(sample, 14, 0.8);
        let large = clip_text_at_scale(sample, 14, 1.4);
        assert_eq!(small.chars().count(), 17);
        assert_eq!(large.chars().count(), 10);
        assert!(large.ends_with('\u{2026}'));
        assert_eq!(clip_text_at_scale("short", 14, 1.4), "short");
        assert_eq!(clip_text_at_scale(sample, 1, 1.4).chars().count(), 1);

        let scaled = |scale: f32| scaled_rail_text_size(12.0, scale);
        assert!((scaled(0.8) - 9.6).abs() < 1e-4);
        assert!((scaled(1.0) - 12.0).abs() < 1e-4);
        assert!((scaled(1.4) - 16.8).abs() < 1e-4);
        assert!((scaled(f32::NAN) - 12.0).abs() < 1e-4);
        assert!((scaled(-1.0) - 12.0).abs() < 1e-4);
    }

    #[test]
    fn default_look_matches_the_default_settings() {
        let settings = norlith_core::settings::CleanerSettings::default_settings();
        assert_eq!(RailLook::from_settings(&settings), RailLook::default());
        let default = RailLook::default();
        assert_eq!(default.rail_theme, RailTheme::System);
        assert!(!default.gradient_rings);
        for accent in default.metric_accents {
            assert_eq!(accent, RailAccent::Theme);
        }
        assert_eq!(default.music_accent, RailAccent::Theme);
        assert_eq!(default.settings_accent, RailAccent::Theme);

        let mut custom = norlith_core::settings::CleanerSettings::default_settings();
        custom.rail_theme = RailTheme::Neon;
        custom.rail_gradient_rings = true;
        custom.rail_metric_accents[RailMetric::Disk.index()] = RailAccent::Rose;
        custom.rail_music_accent = RailAccent::Cyan;
        custom.rail_settings_accent = RailAccent::Violet;
        let mapped = RailLook::from_settings(&custom);
        assert_eq!(mapped.rail_theme, RailTheme::Neon);
        assert!(mapped.gradient_rings);
        assert_eq!(
            mapped.metric_accents[RailMetric::Disk.index()],
            RailAccent::Rose
        );
        assert_eq!(mapped.music_accent, RailAccent::Cyan);
        assert_eq!(mapped.settings_accent, RailAccent::Violet);
    }

    #[test]
    fn preset_themes_supply_distinct_stops_and_follow_the_gradient_flag() {
        let system_flat = dark_accent(RailTheme::System, false, 0.25);
        assert!(!system_flat.gradient);
        assert!(system_flat.solid.g > system_flat.solid.r);
        assert!(same_color(
            system_flat.stops[0],
            color(0x17, 0xe5, 0x9a, 1.0)
        ));
        assert!(same_color(
            system_flat.stops[2],
            color(0xff, 0x63, 0x2d, 1.0)
        ));

        let system_gradient = dark_accent(RailTheme::System, true, 0.25);
        assert!(system_gradient.gradient);
        assert!(same_color(system_gradient.solid, system_flat.solid));

        let mut seen: Vec<D2D1_COLOR_F> = Vec::new();
        for theme in RailTheme::ALL
            .iter()
            .copied()
            .filter(|theme| *theme != RailTheme::System)
        {
            let flat = dark_accent(theme, false, 0.9);
            assert!(!flat.gradient);
            assert!(same_color(flat.solid, flat.stops[1]));

            let gradient = dark_accent(theme, true, 0.9);
            assert!(gradient.gradient);
            assert!(same_color(gradient.solid, gradient.stops[1]));
            assert!(!same_color(gradient.stops[0], gradient.stops[1]));
            assert!(!same_color(gradient.stops[1], gradient.stops[2]));
            assert!(!same_color(gradient.stops[0], gradient.stops[2]));

            // A preset keeps its colour whatever the reading.
            let low = dark_accent(theme, false, 0.05);
            assert!(same_color(flat.solid, low.solid));

            assert!(!seen.iter().any(|middle| same_color(*middle, flat.solid)));
            seen.push(flat.solid);
        }
    }

    #[test]
    fn every_theme_has_three_distinct_stops_and_signal_is_red_yellow_green() {
        for theme in RailTheme::ALL {
            let stops = preview_theme_stops(theme, AppTheme::Dark);
            assert!(!same_color(stops[0], stops[1]), "{theme:?}");
            assert!(!same_color(stops[1], stops[2]), "{theme:?}");
            assert!(!same_color(stops[0], stops[2]), "{theme:?}");
        }

        let signal = preview_theme_stops(RailTheme::Signal, AppTheme::Dark);
        assert!(same_color(signal[0], color(0xff, 0x4d, 0x4f, 1.0)));
        assert!(same_color(signal[1], color(0xff, 0xd1, 0x3d, 1.0)));
        assert!(same_color(signal[2], color(0x34, 0xd3, 0x7a, 1.0)));
        // Red leads, yellow sits between, green closes.
        assert!(signal[0].r > signal[0].g && signal[0].r > signal[0].b);
        assert!(signal[1].r > signal[1].g && signal[1].g > signal[1].b);
        assert!(signal[2].g > signal[2].r && signal[2].g > signal[2].b);

        // The gradient paint uses the same stops the picker previews.
        let gradient = dark_accent(RailTheme::Signal, true, 0.6);
        for (painted, previewed) in gradient.stops.iter().zip(signal.iter()) {
            assert!(same_color(*painted, *previewed));
        }
        // Light surfaces adapt Mono but keep colour themes unchanged.
        let mono_light = preview_theme_stops(RailTheme::Mono, AppTheme::Light);
        assert!(mono_light.iter().all(|stop| luminance(*stop) < 0.45));
        let signal_light = preview_theme_stops(RailTheme::Signal, AppTheme::Light);
        for (dark_stop, light_stop) in signal.iter().zip(signal_light.iter()) {
            assert!(same_color(*dark_stop, *light_stop));
        }
    }

    #[test]
    fn per_metric_accent_overrides_are_solid_and_match_their_rgb() {
        let mut look = RailLook {
            rail_theme: RailTheme::Aurora,
            gradient_rings: true,
            ..RailLook::default()
        };
        look.metric_accents[RailMetric::Gpu.index()] = RailAccent::Pink;
        let paint = preview_ring_accent(AppTheme::Dark, &look, RailMetric::Gpu, 0.8);
        assert!(!paint.gradient);
        let (r, g, b) = RailAccent::Pink.rgb().expect("Pink is a fixed accent");
        assert!(same_color(paint.solid, color(r, g, b, 1.0)));
        for stop in paint.stops {
            assert!(same_color(stop, paint.solid));
        }

        // Other metrics keep the theme.
        let other = preview_ring_accent(AppTheme::Dark, &look, RailMetric::Cpu, 0.8);
        assert!(other.gradient);
        assert!(same_color(other.solid, other.stops[1]));

        // An override beats the System ramp and its gradient flag too.
        let system = RailLook {
            gradient_rings: true,
            metric_accents: [RailAccent::Cyan; RailMetric::COUNT],
            ..RailLook::default()
        };
        let cyan = preview_ring_accent(AppTheme::Dark, &system, RailMetric::Memory, 0.3);
        assert!(!cyan.gradient);
        let (r, g, b) = RailAccent::Cyan.rgb().expect("Cyan is a fixed accent");
        assert!(same_color(cyan.solid, color(r, g, b, 1.0)));
    }

    #[test]
    fn mono_theme_stays_visible_on_a_light_rail() {
        let light = preview_ring_accent(
            AppTheme::Light,
            &look(RailTheme::Mono, false),
            RailMetric::Cpu,
            0.5,
        );
        let dark = preview_ring_accent(
            AppTheme::Dark,
            &look(RailTheme::Mono, false),
            RailMetric::Cpu,
            0.5,
        );
        assert!(light.stops.iter().all(|stop| luminance(*stop) < 0.45));
        assert!(dark.stops.iter().all(|stop| luminance(*stop) > 0.5));
        assert!(!same_color(light.stops[1], dark.stops[1]));

        // An explicit Mono accent follows the same rule.
        let mut mono = RailLook::default();
        mono.metric_accents[RailMetric::Cpu.index()] = RailAccent::Mono;
        let on_light = preview_ring_accent(AppTheme::Light, &mono, RailMetric::Cpu, 0.5);
        let on_dark = preview_ring_accent(AppTheme::Dark, &mono, RailMetric::Cpu, 0.5);
        assert!(luminance(on_light.solid) < 0.45);
        assert!(luminance(on_dark.solid) > 0.5);
    }
}
