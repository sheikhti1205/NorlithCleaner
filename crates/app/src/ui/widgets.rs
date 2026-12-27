//! Shared dashboard components drawn over Direct2D and DirectWrite.
//!
//! Every page composes these primitives instead of drawing its own cards,
//! controls or text. Geometry and hit helpers are pure so they are unit tested
//! without a Windows render target.

use windows::core::{w, Result};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use norlith_core::settings::IconPack;

use crate::ui::icons::{self, Icon};
use crate::ui::tokens::{
    mix_color, Tokens, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_ROW, RADIUS_SMALL, SPACE_1,
    SPACE_2, SPACE_3, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_HEADING, TYPE_MICRO,
    TYPE_SECTION, TYPE_SMALL,
};

/// Corner radius of the pill inside a segmented control, inset from its slot.
pub const SEGMENT_INSET: f32 = 2.0;
/// Smallest scrollbar thumb height in DIPs.
pub const SCROLLBAR_MIN_THUMB: f32 = 24.0;
/// Height of a dropdown field in DIPs.
pub const DROPDOWN_HEIGHT: f32 = 34.0;
/// Height of one dropdown option row in DIPs.
pub const DROPDOWN_OPTION_HEIGHT: f32 = 30.0;
/// Gap between a dropdown field and its open option list in DIPs.
pub const DROPDOWN_GAP: f32 = 2.0;
/// Margin kept between an open dropdown list and the viewport edge in DIPs.
pub const DROPDOWN_MARGIN: f32 = 4.0;

/// Where text sits inside its bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Leading,
    Center,
    Trailing,
}

/// Fill and text intent for a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// Interaction state of a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVisual {
    Rest,
    Hover,
    Pressed,
    Focused,
    Disabled,
}

/// Semantic colour of a compact status chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipTone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Measured dropdown field and its transient option list.
#[derive(Clone, Debug, PartialEq)]
pub struct DropdownLayout {
    pub field: D2D_RECT_F,
    pub list: D2D_RECT_F,
    pub options: Vec<D2D_RECT_F>,
    pub content_height: f32,
    pub scroll_offset: f32,
    pub max_scroll: f32,
    pub opens_above: bool,
}

/// Scrollbar thumb geometry for one position of a scroll container.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarGeometry {
    pub track: D2D_RECT_F,
    pub thumb: D2D_RECT_F,
    pub max_offset: f32,
    pub offset: f32,
}

pub fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

pub fn width(bounds: D2D_RECT_F) -> f32 {
    (bounds.right - bounds.left).max(0.0)
}

pub fn height(bounds: D2D_RECT_F) -> f32 {
    (bounds.bottom - bounds.top).max(0.0)
}

pub fn contains(bounds: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= bounds.left && x <= bounds.right && y >= bounds.top && y <= bounds.bottom
}

pub fn inset(bounds: D2D_RECT_F, dx: f32, dy: f32) -> D2D_RECT_F {
    let left = bounds.left + dx;
    let top = bounds.top + dy;
    let right = (bounds.right - dx).max(left);
    let bottom = (bounds.bottom - dy).max(top);
    rect(left, top, right, bottom)
}

pub fn expand(bounds: D2D_RECT_F, amount: f32) -> D2D_RECT_F {
    inset(bounds, -amount, -amount)
}

pub fn clamp01(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub fn rounded(bounds: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: bounds,
        radiusX: radius,
        radiusY: radius,
    }
}

fn circle(cx: f32, cy: f32, radius: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: Vector2 { x: cx, y: cy },
        radiusX: radius.max(0.0),
        radiusY: radius.max(0.0),
    }
}

pub fn solid(target: &ID2D1RenderTarget, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    unsafe { target.CreateSolidColorBrush(&color, None) }
}

pub fn brush_ref(brush: &ID2D1SolidColorBrush) -> &ID2D1Brush {
    let target: &ID2D1Brush = brush;
    target
}

macro_rules! define_brushes {
    ($($field:ident),+ $(,)?) => {
        /// Brushes created once for every token colour of one paint.
        pub struct Brushes {
            $(pub $field: ID2D1SolidColorBrush,)+
        }

        impl Brushes {
            pub fn new(target: &ID2D1RenderTarget, tokens: &Tokens) -> Result<Self> {
                Ok(Self {
                    $($field: solid(target, tokens.$field)?,)+
                })
            }
        }
    };
}

define_brushes!(
    bg,
    sidebar,
    sidebar_active,
    card,
    card_alt,
    card_hover,
    border,
    border_strong,
    ink,
    muted,
    faint,
    accent,
    accent_soft,
    on_accent,
    track,
    chart_blue,
    chart_teal,
    chart_mauve,
    chart_slate,
    mint,
    amber,
    amber_soft,
    rose,
    success_soft,
    danger_soft,
    veil,
    tooltip_bg,
    tooltip_ink,
    toast_bg,
    toast_ink,
    focus_ring,
    scrollbar,
);

/// One paint target with its text factory, active tokens and token brushes.
pub struct Canvas<'a> {
    pub target: &'a ID2D1RenderTarget,
    pub write: &'a IDWriteFactory,
    pub tokens: &'a Tokens,
    pub brushes: Brushes,
    icon_pack: IconPack,
}

impl<'a> Canvas<'a> {
    pub fn new(
        target: &'a ID2D1RenderTarget,
        write: &'a IDWriteFactory,
        tokens: &'a Tokens,
        icon_pack: IconPack,
    ) -> Result<Self> {
        let brushes = Brushes::new(target, tokens)?;
        Ok(Self {
            target,
            write,
            tokens,
            brushes,
            icon_pack,
        })
    }

    /// The icon style selected in Settings for this paint.
    pub fn icon_pack(&self) -> IconPack {
        self.icon_pack
    }

    pub fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        solid(self.target, color)
    }

    pub fn fill_rect(&self, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = unsafe { self.target.FillRectangle(&bounds, brush) };
    }

    pub fn fill_round(&self, bounds: D2D_RECT_F, radius: f32, brush: &ID2D1Brush) {
        let shape = rounded(bounds, radius);
        let _ = unsafe { self.target.FillRoundedRectangle(&shape, brush) };
    }

    pub fn stroke_round(
        &self,
        bounds: D2D_RECT_F,
        radius: f32,
        brush: &ID2D1Brush,
        stroke_width: f32,
    ) {
        let shape = rounded(bounds, radius);
        let _ = unsafe {
            self.target
                .DrawRoundedRectangle(&shape, brush, stroke_width, None::<&ID2D1StrokeStyle>)
        };
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, brush: &ID2D1Brush) {
        let shape = circle(cx, cy, radius);
        let _ = unsafe { self.target.FillEllipse(&shape, brush) };
    }

    pub fn stroke_circle(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        brush: &ID2D1Brush,
        stroke_width: f32,
    ) {
        let shape = circle(cx, cy, radius);
        let _ = unsafe {
            self.target
                .DrawEllipse(&shape, brush, stroke_width, None::<&ID2D1StrokeStyle>)
        };
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, brush: &ID2D1Brush) {
        let _ = unsafe {
            self.target.DrawLine(
                Vector2 { x: x1, y: y1 },
                Vector2 { x: x2, y: y2 },
                brush,
                width,
                None::<&ID2D1StrokeStyle>,
            )
        };
    }

    /// Low-level text draw. Empty values and empty bounds draw nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &self,
        value: &str,
        bounds: D2D_RECT_F,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: TextAlign,
        vertical_center: bool,
        brush: &ID2D1Brush,
    ) -> Result<()> {
        if value.is_empty() || width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return Ok(());
        }
        let size = size * crate::ui::charts::text_scale_factor();
        let format = text_format(self.write, size, weight, align, vertical_center)?;
        let units: Vec<u16> = value.encode_utf16().collect();
        unsafe {
            self.target.DrawText(
                &units,
                &format,
                &bounds,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    /// Draws text at a partial opacity and restores the brush opacity after.
    #[allow(clippy::too_many_arguments)]
    pub fn text_alpha(
        &self,
        value: &str,
        bounds: D2D_RECT_F,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: TextAlign,
        vertical_center: bool,
        brush: &ID2D1Brush,
        alpha: f32,
    ) -> Result<()> {
        let alpha = clamp01(alpha);
        if alpha <= 0.001 {
            return Ok(());
        }
        let partial = alpha < 0.999;
        if partial {
            unsafe {
                brush.SetOpacity(alpha);
            }
        }
        let result = self.text(value, bounds, size, weight, align, vertical_center, brush);
        if partial {
            unsafe {
                brush.SetOpacity(1.0);
            }
        }
        result
    }

    pub fn text_centered(
        &self,
        value: &str,
        bounds: D2D_RECT_F,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        brush: &ID2D1Brush,
    ) {
        let _ = self.text(value, bounds, size, weight, TextAlign::Center, true, brush);
    }

    pub fn text_display(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_DISPLAY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    pub fn text_heading(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_HEADING,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    pub fn text_section(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_SECTION,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    pub fn text_body(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_BODY,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    pub fn text_small(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    pub fn text_caption(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    /// Caption text vertically centred inside its bounds.
    pub fn text_caption_centered(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush,
        );
    }

    pub fn text_micro(&self, value: &str, bounds: D2D_RECT_F, brush: &ID2D1Brush) {
        let _ = self.text(
            value,
            bounds,
            TYPE_MICRO,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            false,
            brush,
        );
    }

    /// Shared card: token surface, one-DIP border and the shared corner radius.
    pub fn card(&self, bounds: D2D_RECT_F) {
        self.card_state(bounds, false);
    }

    pub fn card_state(&self, bounds: D2D_RECT_F, hovered: bool) {
        let fill = if hovered {
            brush_ref(&self.brushes.card_hover)
        } else {
            brush_ref(&self.brushes.card)
        };
        self.fill_round(bounds, RADIUS_CARD, fill);
        self.stroke_round(bounds, RADIUS_CARD, &self.brushes.border, 1.0);
    }

    /// Shared nested row inside a group card: white/alternate row surface,
    /// hover tint and an optional focus ring on the row bounds.
    pub fn nested_row(&self, bounds: D2D_RECT_F, hovered: bool, focused: bool) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        let fill = if hovered {
            brush_ref(&self.brushes.card_hover)
        } else {
            brush_ref(&self.brushes.card_alt)
        };
        self.fill_round(bounds, RADIUS_ROW, fill);
        if focused {
            self.focus_ring(bounds, RADIUS_ROW);
        }
    }

    /// Shared selectable tile/cell: alternate surface at rest, hover tint,
    /// accent-soft selected state with accent outline and optional focus ring.
    pub fn choice_tile(
        &self,
        bounds: D2D_RECT_F,
        selected: bool,
        hovered: bool,
        focused: bool,
        radius: f32,
        selected_stroke: f32,
    ) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        let fill = if selected {
            brush_ref(&self.brushes.accent_soft)
        } else if hovered {
            brush_ref(&self.brushes.card_hover)
        } else {
            brush_ref(&self.brushes.card_alt)
        };
        self.fill_round(bounds, radius, fill);
        self.stroke_round(
            bounds,
            radius,
            brush_ref(if selected {
                &self.brushes.accent
            } else if hovered {
                &self.brushes.border_strong
            } else {
                &self.brushes.border
            }),
            if selected { selected_stroke } else { 1.0 },
        );
        if focused {
            self.focus_ring(bounds, radius);
        }
    }

    /// Shared text field/input surface: alternate fill, hover outline and an
    /// accent outline while active/editing, with the caller adding a focus ring.
    pub fn field_surface(
        &self,
        bounds: D2D_RECT_F,
        active: bool,
        hovered: bool,
        radius: f32,
        active_stroke: f32,
    ) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        self.fill_round(
            bounds,
            radius,
            brush_ref(if active {
                &self.brushes.card_hover
            } else {
                &self.brushes.card_alt
            }),
        );
        self.stroke_round(
            bounds,
            radius,
            brush_ref(if active {
                &self.brushes.accent
            } else if hovered {
                &self.brushes.border_strong
            } else {
                &self.brushes.border
            }),
            if active { active_stroke } else { 1.0 },
        );
    }

    /// One selectable segment inside a shared segmented track: only the
    /// selected or hovered segment paints a surface, leaving the track visible.
    pub fn segment_choice(&self, bounds: D2D_RECT_F, selected: bool, hovered: bool, radius: f32) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        if selected {
            self.fill_round(bounds, radius, &self.brushes.accent_soft);
            self.stroke_round(bounds, radius, &self.brushes.accent, 1.0);
        } else if hovered {
            self.fill_round(bounds, radius, &self.brushes.card_hover);
        }
    }

    /// Shared inset panel inside a group card: card-toned fill with the soft
    /// border, used for previews and diagrams.
    pub fn inset_panel(&self, bounds: D2D_RECT_F, radius: f32) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        self.fill_round(bounds, radius, &self.brushes.card);
        self.stroke_round(bounds, radius, &self.brushes.border, 1.0);
    }

    pub fn section_header(&self, bounds: D2D_RECT_F, title: &str, subtitle: Option<&str>) {
        let title_bounds = rect(bounds.left, bounds.top, bounds.right, bounds.top + 22.0);
        self.text_section(title, title_bounds, &self.brushes.ink);
        if let Some(subtitle) = subtitle {
            let sub_bounds = rect(bounds.left, bounds.top + 22.0, bounds.right, bounds.bottom);
            self.text_small(subtitle, sub_bounds, &self.brushes.muted);
        }
    }

    pub fn icon(&self, bounds: D2D_RECT_F, icon: Icon, brush: &ID2D1Brush, stroke: f32) {
        icons::draw(self, icon, bounds, brush, stroke);
    }

    /// A compact status chip with an icon instead of wrapped text.
    pub fn icon_chip(&self, bounds: D2D_RECT_F, icon: Icon, tone: ChipTone) {
        let (fill, icon_brush, border) = match tone {
            ChipTone::Neutral => (
                brush_ref(&self.brushes.card_alt),
                brush_ref(&self.brushes.muted),
                Some(brush_ref(&self.brushes.border)),
            ),
            ChipTone::Accent => (
                brush_ref(&self.brushes.accent_soft),
                brush_ref(&self.brushes.accent),
                None,
            ),
            ChipTone::Success => (
                brush_ref(&self.brushes.success_soft),
                brush_ref(&self.brushes.mint),
                None,
            ),
            ChipTone::Warning => (
                brush_ref(&self.brushes.amber_soft),
                brush_ref(&self.brushes.amber),
                None,
            ),
            ChipTone::Danger => (
                brush_ref(&self.brushes.danger_soft),
                brush_ref(&self.brushes.rose),
                None,
            ),
        };
        self.fill_round(bounds, RADIUS_CHIP, fill);
        if let Some(border) = border {
            self.stroke_round(bounds, RADIUS_CHIP, border, 1.0);
        }
        let size = (height(bounds) * 0.62).min(width(bounds) * 0.72);
        let inner = rect(
            bounds.left + (width(bounds) - size) / 2.0,
            bounds.top + (height(bounds) - size) / 2.0,
            bounds.left + (width(bounds) + size) / 2.0,
            bounds.top + (height(bounds) + size) / 2.0,
        );
        icons::draw(self, icon, inner, icon_brush, 1.9);
    }

    pub fn chip(&self, bounds: D2D_RECT_F, label: &str, tone: ChipTone) {
        let (fill, label_brush, border) = match tone {
            ChipTone::Neutral => (
                brush_ref(&self.brushes.card_alt),
                brush_ref(&self.brushes.muted),
                Some(brush_ref(&self.brushes.border)),
            ),
            ChipTone::Accent => (
                brush_ref(&self.brushes.accent_soft),
                brush_ref(&self.brushes.accent),
                None,
            ),
            ChipTone::Success => (
                brush_ref(&self.brushes.success_soft),
                brush_ref(&self.brushes.mint),
                None,
            ),
            ChipTone::Warning => (
                brush_ref(&self.brushes.amber_soft),
                brush_ref(&self.brushes.amber),
                None,
            ),
            ChipTone::Danger => (
                brush_ref(&self.brushes.danger_soft),
                brush_ref(&self.brushes.rose),
                None,
            ),
        };
        self.fill_round(bounds, RADIUS_CHIP, fill);
        if let Some(border) = border {
            self.stroke_round(bounds, RADIUS_CHIP, border, 1.0);
        }
        let label_bounds = inset(bounds, SPACE_2, 0.0);
        self.text_centered(
            label,
            label_bounds,
            TYPE_CAPTION,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            label_brush,
        );
    }

    pub fn button(&self, bounds: D2D_RECT_F, label: &str, kind: ButtonKind, visual: ButtonVisual) {
        let colors = button_colors(self.tokens, kind, visual);
        self.paint_button(bounds, label, colors, visual == ButtonVisual::Focused);
    }

    /// Draws a labelled button with a leading icon in one fixed visual state.
    pub fn button_icon(
        &self,
        bounds: D2D_RECT_F,
        icon: Icon,
        label: &str,
        kind: ButtonKind,
        visual: ButtonVisual,
    ) {
        let colors = button_colors(self.tokens, kind, visual);
        self.paint_button_icon(bounds, icon, label, colors, visual == ButtonVisual::Focused);
    }

    /// Draws a button blending Rest→`hover_visual` by `hover` and then toward
    /// Pressed by `press`, with exact colour endpoints and focus ring state.
    pub fn button_feedback(
        &self,
        bounds: D2D_RECT_F,
        label: &str,
        kind: ButtonKind,
        hover_visual: ButtonVisual,
        hover: f32,
        press: f32,
        focus_ring: bool,
    ) {
        let colors = self.feedback_colors(kind, hover_visual, hover, press);
        self.paint_button(bounds, label, colors, focus_ring);
    }

    pub fn icon_button(
        &self,
        bounds: D2D_RECT_F,
        icon: Icon,
        kind: ButtonKind,
        visual: ButtonVisual,
    ) {
        let colors = button_colors(self.tokens, kind, visual);
        if let Some(fill) = colors.0 {
            if let Some(brush) = self.resolve_button_brush(fill) {
                self.fill_round(bounds, RADIUS_CONTROL, brush.as_brush());
            }
        }
        if let Some(stroke) = colors.2 {
            if let Some(brush) = self.resolve_button_brush(stroke) {
                self.stroke_round(bounds, RADIUS_CONTROL, brush.as_brush(), 1.0);
            }
        }
        if let Some(icon_brush) = self.resolve_button_brush(colors.1) {
            let size = width(bounds).min(height(bounds)) * 0.46;
            let inner = rect(
                bounds.left + (width(bounds) - size) / 2.0,
                bounds.top + (height(bounds) - size) / 2.0,
                bounds.left + (width(bounds) + size) / 2.0,
                bounds.top + (height(bounds) + size) / 2.0,
            );
            icons::draw(self, icon, inner, icon_brush.as_brush(), 2.0);
        }
        if visual == ButtonVisual::Focused {
            self.focus_ring(bounds, RADIUS_CONTROL);
        }
    }

    /// Draws a labelled button with a leading icon and the same Fast feedback.
    pub fn button_feedback_icon(
        &self,
        bounds: D2D_RECT_F,
        icon: Icon,
        label: &str,
        kind: ButtonKind,
        hover_visual: ButtonVisual,
        hover: f32,
        press: f32,
        focus_ring: bool,
    ) {
        let colors = self.feedback_colors(kind, hover_visual, hover, press);
        self.paint_button_icon(bounds, icon, label, colors, focus_ring);
    }

    fn paint_button_icon(
        &self,
        bounds: D2D_RECT_F,
        icon: Icon,
        label: &str,
        colors: ButtonColorSet,
        focus_ring: bool,
    ) {
        if let Some(fill) = colors.0 {
            if let Some(brush) = self.resolve_button_brush(fill) {
                self.fill_round(bounds, RADIUS_CONTROL, brush.as_brush());
            }
        }
        if let Some(stroke) = colors.2 {
            if let Some(brush) = self.resolve_button_brush(stroke) {
                self.stroke_round(bounds, RADIUS_CONTROL, brush.as_brush(), 1.0);
            }
        }
        if let Some(content_brush) = self.resolve_button_brush(colors.1) {
            let icon_size = 16.0_f32.min(height(bounds) * 0.5);
            let text_scale = crate::ui::charts::text_scale_factor();
            let text_width = (label.chars().count() as f32 * TYPE_BODY * 0.56 * text_scale)
                .min(width(bounds) - icon_size - SPACE_2 - SPACE_3);
            let text_width = text_width.max(0.0);
            let total = icon_size + SPACE_2 + text_width;
            let start = bounds.left + ((width(bounds) - total) * 0.5).max(SPACE_2);
            let icon_bounds = rect(
                start,
                bounds.top + (height(bounds) - icon_size) * 0.5,
                start + icon_size,
                bounds.top + (height(bounds) + icon_size) * 0.5,
            );
            icons::draw(self, icon, icon_bounds, content_brush.as_brush(), 1.9);
            let label_bounds = rect(
                icon_bounds.right + SPACE_2,
                bounds.top,
                (icon_bounds.right + SPACE_2 + text_width).min(bounds.right),
                bounds.bottom,
            );
            self.text_centered(
                label,
                label_bounds,
                TYPE_BODY,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                content_brush.as_brush(),
            );
        }
        if focus_ring {
            self.focus_ring(bounds, RADIUS_CONTROL);
        }
    }

    /// Draws an icon-only button with the same Fast hover and press feedback.
    pub fn icon_button_feedback(
        &self,
        bounds: D2D_RECT_F,
        icon: Icon,
        kind: ButtonKind,
        hover_visual: ButtonVisual,
        hover: f32,
        press: f32,
        focus_ring: bool,
    ) {
        let colors = self.feedback_colors(kind, hover_visual, hover, press);
        if let Some(fill) = colors.0 {
            if let Some(brush) = self.resolve_button_brush(fill) {
                self.fill_round(bounds, RADIUS_CONTROL, brush.as_brush());
            }
        }
        if let Some(stroke) = colors.2 {
            if let Some(brush) = self.resolve_button_brush(stroke) {
                self.stroke_round(bounds, RADIUS_CONTROL, brush.as_brush(), 1.0);
            }
        }
        if let Some(icon_brush) = self.resolve_button_brush(colors.1) {
            let size = width(bounds).min(height(bounds)) * 0.46;
            let inner = rect(
                bounds.left + (width(bounds) - size) / 2.0,
                bounds.top + (height(bounds) - size) / 2.0,
                bounds.left + (width(bounds) + size) / 2.0,
                bounds.top + (height(bounds) + size) / 2.0,
            );
            icons::draw(self, icon, inner, icon_brush.as_brush(), 2.0);
        }
        if focus_ring {
            self.focus_ring(bounds, RADIUS_CONTROL);
        }
    }

    fn feedback_colors(
        &self,
        kind: ButtonKind,
        hover_visual: ButtonVisual,
        hover: f32,
        press: f32,
    ) -> ButtonColorSet {
        let rest = button_colors(self.tokens, kind, ButtonVisual::Rest);
        let hovered = button_colors(self.tokens, kind, hover_visual);
        let pressed = button_colors(self.tokens, kind, ButtonVisual::Pressed);
        let hover = clamp01(hover);
        let press = clamp01(press);
        let base = blend_button_colors(rest, hovered, hover);
        blend_button_colors(base, pressed, press)
    }

    fn paint_button(
        &self,
        bounds: D2D_RECT_F,
        label: &str,
        colors: (Option<D2D1_COLOR_F>, D2D1_COLOR_F, Option<D2D1_COLOR_F>),
        focus_ring: bool,
    ) {
        if let Some(fill) = colors.0 {
            if let Some(brush) = self.resolve_button_brush(fill) {
                self.fill_round(bounds, RADIUS_CONTROL, brush.as_brush());
            }
        }
        if let Some(stroke) = colors.2 {
            if let Some(brush) = self.resolve_button_brush(stroke) {
                self.stroke_round(bounds, RADIUS_CONTROL, brush.as_brush(), 1.0);
            }
        }
        if let Some(label_brush) = self.resolve_button_brush(colors.1) {
            let label_bounds = inset(bounds, SPACE_3, 0.0);
            self.text_centered(
                label,
                label_bounds,
                TYPE_BODY,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                label_brush.as_brush(),
            );
        }
        if focus_ring {
            self.focus_ring(bounds, RADIUS_CONTROL);
        }
    }

    fn resolve_button_brush(&self, color: D2D1_COLOR_F) -> Option<ResolvedBrush<'_>> {
        let tokens = self.tokens;
        let candidates: [(D2D1_COLOR_F, &ID2D1SolidColorBrush); 13] = [
            (tokens.track, &self.brushes.track),
            (tokens.faint, &self.brushes.faint),
            (tokens.border, &self.brushes.border),
            (tokens.accent_soft, &self.brushes.accent_soft),
            (tokens.accent, &self.brushes.accent),
            (tokens.on_accent, &self.brushes.on_accent),
            (tokens.card_hover, &self.brushes.card_hover),
            (tokens.ink, &self.brushes.ink),
            (tokens.border_strong, &self.brushes.border_strong),
            (tokens.card, &self.brushes.card),
            (tokens.card_alt, &self.brushes.card_alt),
            (tokens.rose, &self.brushes.rose),
            (tokens.danger_soft, &self.brushes.danger_soft),
        ];
        for (candidate, brush) in candidates {
            if same_color(color, candidate) {
                return Some(ResolvedBrush::Cached(brush_ref(brush)));
            }
        }
        self.brush(color).ok().map(ResolvedBrush::Owned)
    }

    /// A segmented control with an optional animated pill position, in slots.
    pub fn segmented(
        &self,
        bounds: D2D_RECT_F,
        labels: &[&str],
        selected: usize,
        pill_position: Option<f32>,
        hovered: Option<usize>,
    ) {
        self.paint_segmented(bounds, labels, None, selected, pill_position, hovered);
    }

    /// A segmented control whose slots draw a small preview glyph before the
    /// label. Each preview carries its own icon pack so one row can show every
    /// selectable style side by side.
    pub fn segmented_with_icon_previews(
        &self,
        bounds: D2D_RECT_F,
        labels: &[&str],
        previews: &[(Icon, IconPack)],
        selected: usize,
        pill_position: Option<f32>,
        hovered: Option<usize>,
    ) {
        self.paint_segmented(
            bounds,
            labels,
            Some(previews),
            selected,
            pill_position,
            hovered,
        );
    }

    fn paint_segmented(
        &self,
        bounds: D2D_RECT_F,
        labels: &[&str],
        previews: Option<&[(Icon, IconPack)]>,
        selected: usize,
        pill_position: Option<f32>,
        hovered: Option<usize>,
    ) {
        if labels.is_empty() {
            return;
        }
        self.fill_round(bounds, segment_track_radius(bounds), &self.brushes.track);
        let position = pill_position.unwrap_or(selected as f32);
        if let Some(pill) = segment_pill_at(bounds, labels.len(), position) {
            let pill_radius = height(pill) * 0.5;
            self.fill_round(pill, pill_radius, &self.brushes.card);
            self.stroke_round(pill, pill_radius, &self.brushes.border, 1.0);
        }
        for (index, label) in labels.iter().enumerate() {
            let Some(slot) = segment_rect(bounds, index, labels.len()) else {
                continue;
            };
            let label_brush = if index == selected || hovered == Some(index) {
                brush_ref(&self.brushes.ink)
            } else {
                brush_ref(&self.brushes.muted)
            };
            if let Some((icon, pack)) = previews.and_then(|list| list.get(index)).copied() {
                let icon_size = 14.0_f32.min(height(slot) * 0.5);
                let (icon_bounds, label_bounds) = segment_preview_layout(slot, label, icon_size);
                icons::draw_pack(self, pack, icon, icon_bounds, label_brush, 1.7);
                let _ = self.text(
                    label,
                    label_bounds,
                    TYPE_SMALL,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Leading,
                    true,
                    label_brush,
                );
                continue;
            }
            let label_bounds = inset(slot, SPACE_2, 0.0);
            self.text_centered(
                label,
                label_bounds,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                label_brush,
            );
        }
    }

    /// A switch whose thumb is placed by an animation-sampled position 0..=1.
    pub fn toggle(&self, bounds: D2D_RECT_F, on: bool, thumb_t: f32, focused: bool) {
        let radius = height(bounds) / 2.0;
        let fill = if on {
            brush_ref(&self.brushes.accent)
        } else {
            brush_ref(&self.brushes.track)
        };
        self.fill_round(bounds, radius, fill);
        if !on {
            self.stroke_round(bounds, radius, &self.brushes.border_strong, 1.0);
        }
        let thumb = toggle_thumb_rect(bounds, thumb_t);
        let thumb_fill = if on {
            brush_ref(&self.brushes.on_accent)
        } else {
            brush_ref(&self.brushes.muted)
        };
        let thumb_radius = height(thumb) / 2.0;
        self.fill_round(thumb, thumb_radius, thumb_fill);
        if focused {
            self.focus_ring(bounds, radius);
        }
    }

    /// A horizontal slider whose bounds are the interaction rect.
    pub fn slider(&self, bounds: D2D_RECT_F, fraction: f32, focused: bool) {
        let fraction = clamp01(fraction);
        let track_height = 6.0_f32.min(height(bounds)).max(2.0);
        let center_y = bounds.top + height(bounds) / 2.0;
        let track = rect(
            bounds.left,
            center_y - track_height / 2.0,
            bounds.right,
            center_y + track_height / 2.0,
        );
        self.fill_round(track, track_height / 2.0, &self.brushes.track);
        let fill_right = bounds.left + width(bounds) * fraction;
        if fill_right > bounds.left {
            let fill = rect(bounds.left, track.top, fill_right, track.bottom);
            self.fill_round(fill, track_height / 2.0, &self.brushes.accent);
        }
        let knob_radius = if bounds.top < center_y {
            (height(bounds) / 2.0).min(8.0).max(6.0)
        } else {
            6.0
        };
        let cx = slider_knob_x(bounds, fraction);
        let knob = rect(
            cx - knob_radius,
            center_y - knob_radius,
            cx + knob_radius,
            center_y + knob_radius,
        );
        self.fill_round(knob, knob_radius, &self.brushes.card);
        self.stroke_round(knob, knob_radius, &self.brushes.accent, 2.0);
        if focused {
            self.focus_ring(knob, knob_radius + 2.0);
        }
    }

    /// Draws the scrollbar thumb when the content is taller than the viewport.
    pub fn scrollbar(
        &self,
        track: D2D_RECT_F,
        content_height: f32,
        viewport_height: f32,
        offset: f32,
        hovered: bool,
    ) -> Option<ScrollbarGeometry> {
        let geometry = scrollbar_geometry(track, content_height, viewport_height, offset)?;
        let thumb_fill = if hovered {
            brush_ref(&self.brushes.muted)
        } else {
            brush_ref(&self.brushes.scrollbar)
        };
        self.fill_round(geometry.thumb, width(geometry.track) / 2.0, thumb_fill);
        Some(geometry)
    }

    /// Draws a dropdown field with its current label and chevron.
    pub fn dropdown_field(
        &self,
        bounds: D2D_RECT_F,
        label: &str,
        open: bool,
        hovered: bool,
        focused: bool,
    ) {
        if width(bounds) <= 0.0 || height(bounds) <= 0.0 {
            return;
        }
        let fill = if open || hovered {
            &self.brushes.card_hover
        } else {
            &self.brushes.card_alt
        };
        self.fill_round(bounds, RADIUS_CONTROL, brush_ref(fill));
        self.stroke_round(
            bounds,
            RADIUS_CONTROL,
            brush_ref(if open {
                &self.brushes.accent
            } else {
                &self.brushes.border
            }),
            1.0,
        );
        let text_bounds = rect(
            bounds.left + SPACE_2,
            bounds.top,
            (bounds.right - 24.0).max(bounds.left),
            bounds.bottom,
        );
        let fitted = crate::ui::charts::fit_text(label, width(text_bounds), TYPE_SMALL);
        let _ = self.text(
            &fitted,
            text_bounds,
            TYPE_SMALL,
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Leading,
            true,
            brush_ref(&self.brushes.ink),
        );
        let cx = (bounds.right - 14.0).max(bounds.left + 8.0);
        let cy = bounds.top + height(bounds) * 0.5;
        let chevron = if open { -1.0 } else { 1.0 };
        let muted = brush_ref(&self.brushes.muted);
        self.line(
            cx - 4.0,
            cy - 2.0 * chevron,
            cx,
            cy + 2.0 * chevron,
            1.5,
            muted,
        );
        self.line(
            cx,
            cy + 2.0 * chevron,
            cx + 4.0,
            cy - 2.0 * chevron,
            1.5,
            muted,
        );
        if focused {
            self.focus_ring(bounds, RADIUS_CONTROL);
        }
    }

    /// Draws the visible rows of an open dropdown option list, clipped to its
    /// measured list bounds. Disabled rows are muted and ignore selection.
    #[allow(clippy::too_many_arguments)]
    pub fn dropdown_options(
        &self,
        layout: &DropdownLayout,
        labels: &[&str],
        selected: Option<usize>,
        highlighted: Option<usize>,
        hovered: Option<usize>,
        disabled: &[bool],
    ) {
        if width(layout.list) <= 0.0 || height(layout.list) <= 0.0 {
            return;
        }
        unsafe {
            self.target
                .PushAxisAlignedClip(&layout.list, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for (index, bounds) in layout.options.iter().copied().enumerate() {
            let Some(label) = labels.get(index).copied() else {
                continue;
            };
            if bounds.bottom <= layout.list.top || bounds.top >= layout.list.bottom {
                continue;
            }
            let is_disabled = disabled.get(index).copied().unwrap_or(false);
            let is_selected = selected == Some(index);
            let active = hovered == Some(index) || highlighted == Some(index);
            let fill = if is_disabled {
                &self.brushes.track
            } else if is_selected {
                &self.brushes.accent_soft
            } else if active {
                &self.brushes.card_hover
            } else {
                &self.brushes.card
            };
            self.fill_round(bounds, RADIUS_SMALL, brush_ref(fill));
            self.stroke_round(bounds, RADIUS_SMALL, brush_ref(&self.brushes.border), 1.0);
            let text_bounds = rect(
                bounds.left + SPACE_2,
                bounds.top,
                (bounds.right - SPACE_2).max(bounds.left),
                bounds.bottom,
            );
            let text_brush = if is_disabled {
                &self.brushes.faint
            } else if is_selected {
                &self.brushes.accent
            } else {
                &self.brushes.ink
            };
            let _ = self.text(
                label,
                text_bounds,
                TYPE_SMALL,
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Leading,
                true,
                brush_ref(text_brush),
            );
            if active && !is_disabled {
                self.focus_ring(bounds, RADIUS_SMALL);
            }
        }
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }

    pub fn focus_ring(&self, bounds: D2D_RECT_F, radius: f32) {
        let ring = expand(bounds, 2.0);
        self.stroke_round(ring, radius + 2.0, &self.brushes.focus_ring, 2.0);
    }
}

enum ResolvedBrush<'a> {
    Cached(&'a ID2D1Brush),
    Owned(ID2D1SolidColorBrush),
}

impl ResolvedBrush<'_> {
    fn as_brush(&self) -> &ID2D1Brush {
        match self {
            Self::Cached(brush) => brush,
            Self::Owned(brush) => brush_ref(brush),
        }
    }
}

fn same_color(left: D2D1_COLOR_F, right: D2D1_COLOR_F) -> bool {
    left.r == right.r && left.g == right.g && left.b == right.b && left.a == right.a
}

fn with_alpha_local(color: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        a: alpha.clamp(0.0, 1.0),
        ..color
    }
}

type ButtonColorSet = (Option<D2D1_COLOR_F>, D2D1_COLOR_F, Option<D2D1_COLOR_F>);

fn blend_optional_color(
    from: Option<D2D1_COLOR_F>,
    to: Option<D2D1_COLOR_F>,
    progress: f32,
) -> Option<D2D1_COLOR_F> {
    match (from, to) {
        (Some(from), Some(to)) => Some(mix_color(from, to, progress)),
        (None, Some(_)) if progress <= 0.0 => None,
        (None, Some(to)) if progress >= 1.0 => Some(to),
        (None, Some(to)) => Some(with_alpha_local(to, progress)),
        (Some(from), None) if progress <= 0.0 => Some(from),
        (Some(_), None) if progress >= 1.0 => None,
        (Some(from), None) => Some(with_alpha_local(from, 1.0 - progress)),
        (None, None) => None,
    }
}

fn blend_button_colors(from: ButtonColorSet, to: ButtonColorSet, progress: f32) -> ButtonColorSet {
    (
        blend_optional_color(from.0, to.0, progress),
        mix_color(from.1, to.1, progress),
        blend_optional_color(from.2, to.2, progress),
    )
}

/// Fill, label and stroke colours for one button state.
pub fn button_colors(
    tokens: &Tokens,
    kind: ButtonKind,
    visual: ButtonVisual,
) -> (Option<D2D1_COLOR_F>, D2D1_COLOR_F, Option<D2D1_COLOR_F>) {
    if visual == ButtonVisual::Disabled {
        // Keep the disabled surface recessed with a muted border, but use the
        // stronger muted ink for label and icon so they stay readable in every
        // theme while still reading clearly different from enabled controls.
        return (Some(tokens.track), tokens.muted, Some(tokens.border));
    }
    match (kind, visual) {
        (ButtonKind::Primary, ButtonVisual::Pressed) => {
            (Some(tokens.accent_soft), tokens.accent, Some(tokens.accent))
        }
        (ButtonKind::Primary, _) => (Some(tokens.accent), tokens.on_accent, Some(tokens.accent)),
        (ButtonKind::Secondary, ButtonVisual::Hover | ButtonVisual::Focused) => (
            Some(tokens.card_hover),
            tokens.ink,
            Some(tokens.border_strong),
        ),
        (ButtonKind::Secondary, ButtonVisual::Pressed) => {
            (Some(tokens.card), tokens.ink, Some(tokens.border_strong))
        }
        (ButtonKind::Secondary, _) => (Some(tokens.card_alt), tokens.ink, Some(tokens.border)),
        (ButtonKind::Ghost, ButtonVisual::Hover | ButtonVisual::Focused) => {
            (Some(tokens.card_hover), tokens.ink, None)
        }
        (ButtonKind::Ghost, ButtonVisual::Pressed) => {
            (Some(tokens.card_alt), tokens.ink, Some(tokens.border))
        }
        (ButtonKind::Ghost, _) => (None, tokens.ink, None),
        (ButtonKind::Danger, ButtonVisual::Hover) => (Some(tokens.rose), tokens.on_accent, None),
        (ButtonKind::Danger, _) => (Some(tokens.danger_soft), tokens.rose, Some(tokens.rose)),
    }
}

fn text_format(
    write: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: TextAlign,
    vertical_center: bool,
) -> Result<IDWriteTextFormat> {
    let alignment: DWRITE_TEXT_ALIGNMENT = match align {
        TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
        TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
    };
    let paragraph = if vertical_center {
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER
    } else {
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR
    };
    unsafe {
        let format = write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetTextAlignment(alignment)?;
        format.SetParagraphAlignment(paragraph)?;
        Ok(format)
    }
}

/// The slot for one segment of a segmented control.
pub fn segment_rect(bounds: D2D_RECT_F, index: usize, count: usize) -> Option<D2D_RECT_F> {
    if count == 0 || index >= count {
        return None;
    }
    let slot = width(bounds) / count as f32;
    let left = bounds.left + slot * index as f32;
    let right = if index + 1 == count {
        bounds.right
    } else {
        left + slot
    };
    Some(rect(left, bounds.top, right, bounds.bottom))
}

/// Icon and label placement inside one segment slot, centred as one group and
/// clamped so both bounds stay inside the slot even at narrow widths.
fn segment_preview_layout(
    slot: D2D_RECT_F,
    label: &str,
    icon_size: f32,
) -> (D2D_RECT_F, D2D_RECT_F) {
    let available = (width(slot) - SPACE_1 * 2.0).max(0.0);
    let icon_size = icon_size.clamp(0.0, available);
    let gap = if icon_size > 0.0 { SPACE_1 } else { 0.0 };
    let max_text = (available - icon_size - gap).max(0.0);
    let text_scale = crate::ui::charts::text_scale_factor();
    let text_width = (label.chars().count() as f32 * TYPE_SMALL * 0.56 * text_scale).min(max_text);
    let total = icon_size + gap + text_width;
    let start = slot.left + (width(slot) - total) * 0.5;
    let icon = rect(
        start,
        slot.top + (height(slot) - icon_size) * 0.5,
        start + icon_size,
        slot.top + (height(slot) + icon_size) * 0.5,
    );
    let label_left = icon.right + gap;
    let label = rect(
        label_left,
        slot.top,
        (label_left + text_width)
            .min(slot.right - SPACE_1)
            .max(label_left),
        slot.bottom,
    );
    (icon, label)
}

/// The animated pill of a segmented control, positioned in fractional slots.
pub fn segment_pill_at(bounds: D2D_RECT_F, count: usize, position: f32) -> Option<D2D_RECT_F> {
    if count == 0 || !position.is_finite() {
        return None;
    }
    let slot = width(bounds) / count as f32;
    let max_position = (count - 1) as f32;
    let position = position.clamp(0.0, max_position);
    let left = bounds.left + slot * position + SEGMENT_INSET;
    let right = left + (slot - SEGMENT_INSET * 2.0).max(0.0);
    let top = bounds.top + SEGMENT_INSET;
    let bottom = (bounds.bottom - SEGMENT_INSET).max(top);
    Some(rect(left, top, right, bottom))
}

/// Capsule radius of a segmented track: half its height.
pub fn segment_track_radius(bounds: D2D_RECT_F) -> f32 {
    height(bounds) * 0.5
}

/// Which segment a pointer falls on.
pub fn segment_hit(bounds: D2D_RECT_F, count: usize, x: f32, y: f32) -> Option<usize> {
    if count == 0 || !contains(bounds, x, y) {
        return None;
    }
    let slot = width(bounds) / count as f32;
    if slot <= 0.0 {
        return None;
    }
    let index = ((x - bounds.left) / slot).floor().max(0.0) as usize;
    Some(index.min(count - 1))
}

pub fn slider_fraction(bounds: D2D_RECT_F, x: f32) -> f32 {
    let width = width(bounds);
    if width <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    ((x - bounds.left) / width).clamp(0.0, 1.0)
}

pub fn slider_knob_x(bounds: D2D_RECT_F, fraction: f32) -> f32 {
    bounds.left + width(bounds) * clamp01(fraction)
}

pub fn slider_value(bounds: D2D_RECT_F, x: f32, min: f32, max: f32) -> f32 {
    let min = if min.is_finite() { min } else { 0.0 };
    let max = if max.is_finite() { max } else { min };
    if max <= min {
        return min;
    }
    min + (max - min) * slider_fraction(bounds, x)
}

/// The switch thumb rectangle for an animation-sampled position 0..=1.
pub fn toggle_thumb_rect(bounds: D2D_RECT_F, thumb_t: f32) -> D2D_RECT_F {
    let height = height(bounds);
    let pad = 3.0_f32.min(height * 0.15);
    let diameter = (height - pad * 2.0).max(0.0);
    let travel = (width(bounds) - diameter - pad * 2.0).max(0.0);
    let t = clamp01(thumb_t);
    let left = bounds.left + pad + travel * t;
    rect(left, bounds.top + pad, left + diameter, bounds.bottom - pad)
}

/// Lays out a dropdown option list below its field when it fits, otherwise
/// above it, clamped inside `viewport` and scrollable when the list overflows.
pub fn dropdown_layout(
    field: D2D_RECT_F,
    option_count: usize,
    viewport: D2D_RECT_F,
    scroll_offset: f32,
) -> DropdownLayout {
    let count = option_count;
    let content_height = count as f32 * DROPDOWN_OPTION_HEIGHT;
    let empty = DropdownLayout {
        field,
        list: rect(
            field.left,
            field.bottom + DROPDOWN_GAP,
            field.right,
            field.bottom + DROPDOWN_GAP,
        ),
        options: vec![
            rect(
                field.left,
                field.bottom + DROPDOWN_GAP,
                field.right,
                field.bottom + DROPDOWN_GAP
            );
            count
        ],
        content_height,
        scroll_offset: 0.0,
        max_scroll: 0.0,
        opens_above: false,
    };
    if count == 0 || width(field) <= 0.0 || width(viewport) <= 0.0 || height(viewport) <= 0.0 {
        return empty;
    }
    let below_top = field.bottom + DROPDOWN_GAP;
    let below_space = ((viewport.bottom - DROPDOWN_MARGIN) - below_top).max(0.0);
    let above_bottom = field.top - DROPDOWN_GAP;
    let above_space = (above_bottom - (viewport.top + DROPDOWN_MARGIN)).max(0.0);
    let opens_above = content_height > below_space && above_space > below_space;
    let available = if opens_above {
        above_space
    } else {
        below_space
    };
    let list_height = content_height.min(available).max(0.0);
    let list_top = if opens_above {
        above_bottom - list_height
    } else {
        below_top
    };
    let min_top = viewport.top + DROPDOWN_MARGIN;
    let max_top = (viewport.bottom - DROPDOWN_MARGIN - list_height).max(min_top);
    let top = if list_height > 0.0 {
        list_top.clamp(min_top, max_top)
    } else {
        below_top.clamp(min_top, (viewport.bottom - DROPDOWN_MARGIN).max(min_top))
    };
    let max_list_width = (width(viewport) - DROPDOWN_MARGIN * 2.0).max(0.0);
    let list_width = width(field).min(max_list_width);
    let list_left = field
        .left
        .min(viewport.right - DROPDOWN_MARGIN - list_width)
        .max(viewport.left + DROPDOWN_MARGIN);
    let list = rect(list_left, top, list_left + list_width, top + list_height);
    let max_scroll = (content_height - list_height).max(0.0);
    let scroll = clamp_scroll_offset(scroll_offset, content_height, list_height);
    let mut options = Vec::with_capacity(count);
    for index in 0..count {
        let option_top = list.top + index as f32 * DROPDOWN_OPTION_HEIGHT - scroll;
        options.push(rect(
            list.left,
            option_top,
            list.right,
            option_top + DROPDOWN_OPTION_HEIGHT,
        ));
    }
    DropdownLayout {
        field,
        list,
        options,
        content_height,
        scroll_offset: scroll,
        max_scroll,
        opens_above,
    }
}

/// Which option a pointer lands on inside an open dropdown list.
pub fn dropdown_hit(layout: &DropdownLayout, x: f32, y: f32) -> Option<usize> {
    if !contains(layout.list, x, y) {
        return None;
    }
    layout
        .options
        .iter()
        .position(|option| contains(*option, x, y))
}

/// Clamps a scroll offset into the scrollable range of its content.
pub fn clamp_scroll_offset(offset: f32, content_height: f32, viewport_height: f32) -> f32 {
    if !offset.is_finite() || !content_height.is_finite() || !viewport_height.is_finite() {
        return 0.0;
    }
    let max = (content_height - viewport_height).max(0.0);
    offset.clamp(0.0, max)
}

/// Scrollbar thumb geometry, or `None` when everything fits vertically.
pub fn scrollbar_geometry(
    track: D2D_RECT_F,
    content_height: f32,
    viewport_height: f32,
    offset: f32,
) -> Option<ScrollbarGeometry> {
    let track_height = height(track);
    if track_height <= 0.0
        || width(track) <= 0.0
        || !content_height.is_finite()
        || !viewport_height.is_finite()
        || viewport_height <= 0.0
        || content_height <= viewport_height
    {
        return None;
    }
    let max_offset = (content_height - viewport_height).max(0.0);
    let offset = clamp_scroll_offset(offset, content_height, viewport_height);
    let visible = (viewport_height / content_height).clamp(0.0, 1.0);
    let minimum = SCROLLBAR_MIN_THUMB.min(track_height);
    let thumb_height = (track_height * visible).clamp(minimum, track_height);
    let travel = (track_height - thumb_height).max(0.0);
    let progress = if max_offset > 0.0 {
        offset / max_offset
    } else {
        0.0
    };
    let thumb_top = track.top + travel * progress;
    let thumb = rect(track.left, thumb_top, track.right, thumb_top + thumb_height);
    Some(ScrollbarGeometry {
        track,
        thumb,
        max_offset,
        offset,
    })
}

/// Maps a pointer y on the scrollbar track to a scroll offset, keeping the
/// pointer at the centre of the thumb.
pub fn scrollbar_offset_at(
    track: D2D_RECT_F,
    content_height: f32,
    viewport_height: f32,
    y: f32,
) -> f32 {
    let Some(base) = scrollbar_geometry(track, content_height, viewport_height, 0.0) else {
        return 0.0;
    };
    if !y.is_finite() {
        return 0.0;
    }
    let thumb_center = base.thumb.top + height(base.thumb) / 2.0;
    let travel = (height(track) - height(base.thumb)).max(0.0);
    if travel <= 0.0 {
        return 0.0;
    }
    let progress = ((y - thumb_center) / travel).clamp(0.0, 1.0);
    base.max_offset * progress
}

/// Whether a point lands on the current scrollbar thumb.
pub fn scrollbar_thumb_hit(geometry: &ScrollbarGeometry, x: f32, y: f32) -> bool {
    contains(geometry.thumb, x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn geometry_helpers_clamp_and_invert() {
        let bounds = rect(10.0, 20.0, 110.0, 60.0);
        let shrunk = inset(bounds, 4.0, 6.0);
        assert_eq!(shrunk.left, 14.0);
        assert_eq!(shrunk.top, 26.0);
        assert_eq!(shrunk.right, 106.0);
        assert_eq!(shrunk.bottom, 54.0);
        assert_eq!(expand(shrunk, 4.0).left, 10.0);
        assert!(contains(bounds, 10.0, 20.0));
        assert!(contains(bounds, 110.0, 60.0));
        assert!(!contains(bounds, 10.0, 60.5));
        close(width(bounds), 100.0);
        close(height(bounds), 40.0);
        assert_eq!(clamp01(-1.0), 0.0);
        assert_eq!(clamp01(2.0), 1.0);
        assert_eq!(clamp01(f32::NAN), 0.0);
    }

    #[test]
    fn segments_partition_the_bounds_and_hit_their_slot() {
        let bounds = rect(0.0, 10.0, 300.0, 40.0);
        let first = segment_rect(bounds, 0, 3).unwrap();
        let second = segment_rect(bounds, 1, 3).unwrap();
        let third = segment_rect(bounds, 2, 3).unwrap();
        close(first.left, 0.0);
        close(first.right, 100.0);
        close(second.left, 100.0);
        close(third.right, 300.0);
        assert!(segment_rect(bounds, 3, 3).is_none());
        assert_eq!(segment_hit(bounds, 3, 50.0, 20.0), Some(0));
        assert_eq!(segment_hit(bounds, 3, 100.0, 20.0), Some(1));
        assert_eq!(segment_hit(bounds, 3, 299.0, 20.0), Some(2));
        assert_eq!(segment_hit(bounds, 3, 300.0, 20.0), Some(2));
        assert_eq!(segment_hit(bounds, 3, -1.0, 20.0), None);
        assert_eq!(segment_hit(bounds, 0, 10.0, 20.0), None);
    }

    #[test]
    fn animated_segment_pill_stays_inside_its_slot() {
        let bounds = rect(0.0, 0.0, 200.0, 32.0);
        let green = segment_pill_at(bounds, 2, 0.0).unwrap();
        let half = segment_pill_at(bounds, 2, 0.5).unwrap();
        let red = segment_pill_at(bounds, 2, 1.0).unwrap();
        close(green.left, SEGMENT_INSET);
        close(half.left, 50.0 + SEGMENT_INSET);
        assert!(half.left > green.left && half.left < red.left);
        close(red.right, 200.0 - SEGMENT_INSET);
        assert!(segment_pill_at(bounds, 0, 0.0).is_none());
        assert!(segment_pill_at(bounds, 2, f32::NAN).is_none());
        // Track and selected pill use capsule radii derived from their height.
        close(segment_track_radius(bounds), 16.0);
        let pill = segment_pill_at(bounds, 2, 0.0).unwrap();
        close(height(pill) * 0.5, 14.0);
    }

    #[test]
    fn slider_math_clamps_and_maps_to_the_range() {
        let bounds = rect(40.0, 0.0, 240.0, 24.0);
        close(slider_fraction(bounds, 40.0), 0.0);
        close(slider_fraction(bounds, 140.0), 0.5);
        close(slider_fraction(bounds, 340.0), 1.0);
        close(slider_knob_x(bounds, 0.25), 90.0);
        close(slider_value(bounds, 140.0, 34.0, 68.0), 51.0);
        close(slider_value(bounds, 400.0, 34.0, 68.0), 68.0);
        close(slider_value(bounds, 40.0, 10.0, 10.0), 10.0);
    }

    #[test]
    fn toggle_thumb_travels_inside_the_track() {
        let bounds = rect(0.0, 0.0, 40.0, 22.0);
        let off = toggle_thumb_rect(bounds, 0.0);
        let on = toggle_thumb_rect(bounds, 1.0);
        assert!(off.left >= bounds.left);
        assert!(on.right <= bounds.right);
        close(off.top, bounds.top + 3.0);
        close(on.bottom, bounds.bottom - 3.0);
        let middle = toggle_thumb_rect(bounds, 0.5);
        assert!(middle.left > off.left && middle.right < on.right);
        let clamped_off = toggle_thumb_rect(bounds, -4.0);
        assert_eq!(clamped_off.left, off.left);
        assert_eq!(clamped_off.right, off.right);
        let clamped_on = toggle_thumb_rect(bounds, 4.0);
        assert_eq!(clamped_on.left, on.left);
        assert_eq!(clamped_on.right, on.right);
    }

    #[test]
    fn scrollbar_geometry_follows_content_and_hides_when_it_fits() {
        let track = rect(0.0, 0.0, 8.0, 200.0);
        assert!(scrollbar_geometry(track, 400.0, 400.0, 0.0).is_none());
        let top = scrollbar_geometry(track, 1000.0, 400.0, 0.0).unwrap();
        close(top.max_offset, 600.0);
        close(height(top.thumb), 80.0);
        close(top.thumb.top, 0.0);
        let bottom = scrollbar_geometry(track, 1000.0, 400.0, 600.0).unwrap();
        close(bottom.thumb.top, 120.0);
        let clamped = scrollbar_geometry(track, 1000.0, 400.0, 5000.0).unwrap();
        close(clamped.offset, 600.0);
        assert!(scrollbar_thumb_hit(&bottom, 4.0, 160.0));
        assert!(!scrollbar_thumb_hit(&bottom, 4.0, 20.0));
        close(clamp_scroll_offset(-10.0, 1000.0, 400.0), 0.0);
        close(clamp_scroll_offset(f32::NAN, 1000.0, 400.0), 0.0);
    }

    #[test]
    fn scrollbar_pointer_mapping_reaches_the_last_offset() {
        let track = rect(0.0, 0.0, 8.0, 200.0);
        close(scrollbar_offset_at(track, 1000.0, 400.0, 40.0), 0.0);
        close(scrollbar_offset_at(track, 1000.0, 400.0, 160.0), 600.0);
        close(scrollbar_offset_at(track, 1000.0, 400.0, 100.0), 300.0);
        close(scrollbar_offset_at(track, 1000.0, 400.0, -100.0), 0.0);
        assert_eq!(scrollbar_offset_at(track, 400.0, 400.0, 100.0), 0.0);
    }

    #[test]
    fn disabled_button_colors_stay_readable_but_distinct_in_every_theme() {
        use crate::ui::tokens::{amoled, contrast_ratio, dark, light};
        let themes = [("light", light()), ("dark", dark()), ("amoled", amoled())];
        for (name, tokens) in themes {
            let (fill, content, stroke) =
                button_colors(&tokens, ButtonKind::Secondary, ButtonVisual::Disabled);
            let fill = fill.expect("disabled buttons have a surface fill");
            assert!(
                contrast_ratio(content, fill) >= 4.5,
                "{name} disabled button label/icon contrast {:.2} is below 4.5",
                contrast_ratio(content, fill)
            );
            assert!(stroke.is_some(), "{name} disabled button keeps a border");
            for kind in [
                ButtonKind::Primary,
                ButtonKind::Secondary,
                ButtonKind::Ghost,
                ButtonKind::Danger,
            ] {
                let (_, rest_content, _) = button_colors(&tokens, kind, ButtonVisual::Rest);
                let (_, disabled_content, _) = button_colors(&tokens, kind, ButtonVisual::Disabled);
                assert_ne!(
                    disabled_content, rest_content,
                    "{name} {kind:?} disabled content must differ from enabled content"
                );
                assert!(
                    contrast_ratio(rest_content, disabled_content) > 1.0,
                    "{name} {kind:?} disabled content should be quieter than enabled content"
                );
            }
        }
    }

    #[test]
    fn dropdown_layout_opens_above_or_below_and_hits_visible_options() {
        let viewport = rect(0.0, 0.0, 400.0, 300.0);
        let field = rect(20.0, 40.0, 180.0, 74.0);
        let below = dropdown_layout(field, 5, viewport, 0.0);
        assert!(!below.opens_above);
        close(below.list.top, field.bottom + DROPDOWN_GAP);
        close(height(below.list), 5.0 * DROPDOWN_OPTION_HEIGHT);
        assert_eq!(
            dropdown_hit(&below, 60.0, below.options[2].top + 4.0),
            Some(2)
        );
        assert_eq!(dropdown_hit(&below, 5.0, 20.0), None);

        let low_field = rect(20.0, 250.0, 180.0, 284.0);
        let above = dropdown_layout(low_field, 5, viewport, 0.0);
        assert!(above.opens_above);
        assert!(above.list.bottom <= low_field.top - DROPDOWN_GAP + 0.001);
        assert!(above.list.top >= viewport.top + DROPDOWN_MARGIN - 0.001);

        let tight = rect(0.0, 0.0, 400.0, 110.0);
        let overflow = dropdown_layout(rect(20.0, 40.0, 180.0, 74.0), 7, tight, 60.0);
        assert!(overflow.max_scroll > 0.0);
        assert!(height(overflow.list) <= height(tight));
        assert!(overflow.list.top >= tight.top + DROPDOWN_MARGIN - 0.001);
        assert!(overflow.list.bottom <= tight.bottom - DROPDOWN_MARGIN + 0.001);
        let visible = (0..overflow.options.len())
            .filter(|index| {
                contains(
                    overflow.list,
                    overflow.options[*index].left + 1.0,
                    overflow.options[*index].top + 1.0,
                )
            })
            .count();
        assert!(visible < 7);
    }

    #[test]
    fn segment_preview_icon_and_label_stay_inside_their_slot() {
        let bounds = rect(0.0, 0.0, 300.0, 32.0);
        for index in 0..3 {
            let slot = segment_rect(bounds, index, 3).unwrap();
            for label in ["Lucide", "Tabler", "Classic", "Very long segment label"] {
                let (icon, text) = segment_preview_layout(slot, label, 14.0);
                assert!(icon.left >= slot.left && icon.right <= slot.right);
                assert!(text.left >= slot.left && text.right <= slot.right + 1e-3);
                assert!(icon.right <= text.left + 1e-3);
                assert!(height(icon) <= height(slot));
                assert!(height(text) <= height(slot));
            }
        }
    }
}
