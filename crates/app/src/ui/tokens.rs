//! Colour roles, spacing, type scale and chart tokens for the dashboard.
//!
//! The values follow the 2026-12-18 visual reference. AMOLED is an explicit
//! theme with a true-black canvas and sidebar; it never replaces System.

use norlith_core::settings::AppTheme;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

/// Card, dialog, control and chip corner radii in DIPs.
pub const RADIUS_CARD: f32 = 24.0;
pub const RADIUS_DIALOG: f32 = 24.0;
pub const RADIUS_CONTROL: f32 = 12.0;
/// Nested row surface inside a group card.
pub const RADIUS_ROW: f32 = 16.0;
pub const RADIUS_CHIP: f32 = 8.0;
pub const RADIUS_SMALL: f32 = 8.0;

/// Shared spacing steps in DIPs.
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 20.0;
pub const SPACE_6: f32 = 24.0;
pub const SPACE_8: f32 = 32.0;

/// Type scale in DIPs.
pub const TYPE_DISPLAY: f32 = 32.0;
pub const TYPE_HEADING: f32 = 24.0;
pub const TYPE_SECTION: f32 = 18.0;
pub const TYPE_BODY: f32 = 15.0;
pub const TYPE_SMALL: f32 = 13.0;
pub const TYPE_CAPTION: f32 = 12.0;
pub const TYPE_MICRO: f32 = 11.0;

/// Shell geometry in DIPs.
pub const SIDEBAR_EXPANDED: f32 = 190.0;
pub const SIDEBAR_COLLAPSED: f32 = 58.0;
pub const TOPBAR_HEIGHT: f32 = 56.0;
pub const PAGE_PADDING: f32 = 24.0;
/// Smallest supported client area: keeps the sidebar entries and a readable
/// page column visible while the main window is resized.
pub const MIN_CLIENT_WIDTH_DIP: f32 = 680.0;
pub const MIN_CLIENT_HEIGHT_DIP: f32 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub bg: D2D1_COLOR_F,
    pub sidebar: D2D1_COLOR_F,
    pub sidebar_active: D2D1_COLOR_F,
    pub card: D2D1_COLOR_F,
    pub card_alt: D2D1_COLOR_F,
    pub card_hover: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub border_strong: D2D1_COLOR_F,
    pub ink: D2D1_COLOR_F,
    pub muted: D2D1_COLOR_F,
    pub faint: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_soft: D2D1_COLOR_F,
    pub on_accent: D2D1_COLOR_F,
    pub track: D2D1_COLOR_F,
    pub chart_blue: D2D1_COLOR_F,
    pub chart_teal: D2D1_COLOR_F,
    pub chart_mauve: D2D1_COLOR_F,
    pub chart_slate: D2D1_COLOR_F,
    pub mint: D2D1_COLOR_F,
    pub amber: D2D1_COLOR_F,
    pub amber_soft: D2D1_COLOR_F,
    pub rose: D2D1_COLOR_F,
    pub success_soft: D2D1_COLOR_F,
    pub danger_soft: D2D1_COLOR_F,
    pub veil: D2D1_COLOR_F,
    pub tooltip_bg: D2D1_COLOR_F,
    pub tooltip_ink: D2D1_COLOR_F,
    pub toast_bg: D2D1_COLOR_F,
    pub toast_ink: D2D1_COLOR_F,
    pub focus_ring: D2D1_COLOR_F,
    pub scrollbar: D2D1_COLOR_F,
}

pub fn color(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

/// Mixes two colours channel by channel with exact endpoints.
pub fn mix_color(from: D2D1_COLOR_F, to: D2D1_COLOR_F, progress: f32) -> D2D1_COLOR_F {
    if progress <= 0.0 {
        return from;
    }
    if progress >= 1.0 {
        return to;
    }
    D2D1_COLOR_F {
        r: from.r + (to.r - from.r) * progress,
        g: from.g + (to.g - from.g) * progress,
        b: from.b + (to.b - from.b) * progress,
        a: from.a + (to.a - from.a) * progress,
    }
}

/// Blends two token palettes so theme changes cross-fade real colours.
pub fn blend(from: Tokens, to: Tokens, progress: f32) -> Tokens {
    let t = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    let mix = |a, b| mix_color(a, b, t);
    Tokens {
        bg: mix(from.bg, to.bg),
        sidebar: mix(from.sidebar, to.sidebar),
        sidebar_active: mix(from.sidebar_active, to.sidebar_active),
        card: mix(from.card, to.card),
        card_alt: mix(from.card_alt, to.card_alt),
        card_hover: mix(from.card_hover, to.card_hover),
        border: mix(from.border, to.border),
        border_strong: mix(from.border_strong, to.border_strong),
        ink: mix(from.ink, to.ink),
        muted: mix(from.muted, to.muted),
        faint: mix(from.faint, to.faint),
        accent: mix(from.accent, to.accent),
        accent_soft: mix(from.accent_soft, to.accent_soft),
        on_accent: mix(from.on_accent, to.on_accent),
        track: mix(from.track, to.track),
        chart_blue: mix(from.chart_blue, to.chart_blue),
        chart_teal: mix(from.chart_teal, to.chart_teal),
        chart_mauve: mix(from.chart_mauve, to.chart_mauve),
        chart_slate: mix(from.chart_slate, to.chart_slate),
        mint: mix(from.mint, to.mint),
        amber: mix(from.amber, to.amber),
        amber_soft: mix(from.amber_soft, to.amber_soft),
        rose: mix(from.rose, to.rose),
        success_soft: mix(from.success_soft, to.success_soft),
        danger_soft: mix(from.danger_soft, to.danger_soft),
        veil: mix(from.veil, to.veil),
        tooltip_bg: mix(from.tooltip_bg, to.tooltip_bg),
        tooltip_ink: mix(from.tooltip_ink, to.tooltip_ink),
        toast_bg: mix(from.toast_bg, to.toast_bg),
        toast_ink: mix(from.toast_ink, to.toast_ink),
        focus_ring: mix(from.focus_ring, to.focus_ring),
        scrollbar: mix(from.scrollbar, to.scrollbar),
    }
}

pub fn with_alpha(color: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        a: alpha.clamp(0.0, 1.0),
        ..color
    }
}

pub fn for_theme(theme: AppTheme, system_light: bool) -> Tokens {
    match theme {
        AppTheme::Light => light(),
        AppTheme::Dark => dark(),
        AppTheme::Amoled => amoled(),
        AppTheme::System => {
            if system_light {
                light()
            } else {
                dark()
            }
        }
    }
}

/// Resolves saved settings, including the chosen AMOLED style for System dark.
pub fn for_settings(
    settings: &norlith_core::settings::CleanerSettings,
    system_light: bool,
) -> Tokens {
    let theme = crate::theme::resolved_theme(settings, system_light);
    for_theme(theme, system_light)
}

pub fn light() -> Tokens {
    let row = color(0xffffff);
    Tokens {
        bg: color(0xf3f5f8),
        sidebar: color(0xe9edf2),
        sidebar_active: row,
        card: color(0xe9eef5),
        card_alt: row,
        card_hover: color(0xeff3f8),
        border: color(0xccd6e2),
        border_strong: color(0xb9c5d4),
        ink: color(0x161c24),
        muted: color(0x5e6875),
        faint: color(0x5f6b79),
        accent: color(0x2a65df),
        accent_soft: color(0xeaf1ff),
        on_accent: row,
        track: color(0xe6ebf1),
        chart_blue: color(0x3b82f6),
        chart_teal: color(0x16ad8e),
        chart_mauve: color(0x8c7bb3),
        chart_slate: color(0x93a3b8),
        mint: color(0x0a7c5f),
        amber: color(0x956317),
        amber_soft: color(0xfbf3e3),
        rose: color(0xb83e53),
        success_soft: color(0xe8f7f1),
        danger_soft: color(0xfcecef),
        veil: with_alpha(color(0x0b1017), 0.42),
        tooltip_bg: color(0x1d2633),
        tooltip_ink: row,
        toast_bg: color(0x1d2633),
        toast_ink: row,
        focus_ring: color(0x2a65df),
        scrollbar: color(0xc1cad6),
    }
}

pub fn dark() -> Tokens {
    Tokens {
        bg: color(0x11161c),
        sidebar: color(0x151b22),
        sidebar_active: color(0x1f2731),
        card: color(0x1a212a),
        card_alt: color(0x202832),
        card_hover: color(0x222b36),
        border: color(0x2a323d),
        border_strong: color(0x3b4756),
        ink: color(0xeff3f7),
        muted: color(0xa6b0bd),
        faint: color(0x8e9aa9),
        accent: color(0x72a7ff),
        accent_soft: color(0x1d2b42),
        on_accent: color(0x0d1622),
        track: color(0x2a3441),
        chart_blue: color(0x6ea5ff),
        chart_teal: color(0x46d3b1),
        chart_mauve: color(0xb39ddb),
        chart_slate: color(0x8fa0b6),
        mint: color(0x4bd6ad),
        amber: color(0xf0b45c),
        amber_soft: color(0x2c261b),
        rose: color(0xf08d9d),
        success_soft: color(0x18332b),
        danger_soft: color(0x3a2027),
        veil: with_alpha(color(0x02050a), 0.62),
        tooltip_bg: color(0x2a3441),
        tooltip_ink: color(0xeff3f7),
        toast_bg: color(0xeff3f7),
        toast_ink: color(0x131a22),
        focus_ring: color(0x8db9ff),
        scrollbar: color(0x3a4655),
    }
}

pub fn amoled() -> Tokens {
    Tokens {
        bg: color(0x000000),
        sidebar: color(0x000000),
        sidebar_active: color(0x121820),
        card: color(0x07090c),
        card_alt: color(0x0b0e12),
        card_hover: color(0x11151b),
        border: color(0x1c232c),
        border_strong: color(0x2e3845),
        ink: color(0xf3f6fa),
        muted: color(0xa4afbd),
        faint: color(0x7f8b9a),
        accent: color(0x7ab0ff),
        accent_soft: color(0x10213a),
        on_accent: color(0x07111f),
        track: color(0x1a2028),
        chart_blue: color(0x6ea5ff),
        chart_teal: color(0x46d3b1),
        chart_mauve: color(0xb39ddb),
        chart_slate: color(0x8fa0b6),
        mint: color(0x4bd6ad),
        amber: color(0xf0b45c),
        amber_soft: color(0x241b10),
        rose: color(0xf08d9d),
        success_soft: color(0x0d2a22),
        danger_soft: color(0x32171d),
        veil: with_alpha(color(0x000000), 0.72),
        tooltip_bg: color(0x1a232f),
        tooltip_ink: color(0xf3f6fa),
        toast_bg: color(0xeff3f7),
        toast_ink: color(0x131a22),
        focus_ring: color(0x9cc2ff),
        scrollbar: color(0x2b3745),
    }
}

/// WCAG relative luminance for a solid token colour.
pub fn luminance(color: D2D1_COLOR_F) -> f32 {
    fn channel(value: f32) -> f32 {
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG contrast ratio between two opaque colours.
pub fn contrast_ratio(a: D2D1_COLOR_F, b: D2D1_COLOR_F) -> f32 {
    let la = luminance(a);
    let lb = luminance(b);
    let (bright, dark) = if la >= lb { (la, lb) } else { (lb, la) };
    (bright + 0.05) / (dark + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_contrast(name: &str, foreground: D2D1_COLOR_F, background: D2D1_COLOR_F, min: f32) {
        let ratio = contrast_ratio(foreground, background);
        assert!(ratio >= min, "{name} contrast {ratio:.2} is below {min:.1}");
    }

    #[test]
    fn palette_blend_endpoints_are_exact_and_midpoint_mixes_channels() {
        let light = light();
        let amoled = amoled();
        assert_eq!(blend(light, amoled, 0.0), light);
        assert_eq!(blend(light, amoled, 1.0), amoled);
        let mid = blend(light, amoled, 0.5);
        assert!((mid.bg.r - (light.bg.r + amoled.bg.r) * 0.5).abs() < 1e-6);
        assert!((mid.ink.g - (light.ink.g + amoled.ink.g) * 0.5).abs() < 1e-6);
        assert_eq!(blend(light, amoled, f32::NAN), amoled);
    }

    #[test]
    fn light_text_pairs_meet_wcag_aa() {
        let t = light();
        assert_contrast("light ink on bg", t.ink, t.bg, 4.5);
        assert_contrast("light ink on card", t.ink, t.card, 4.5);
        assert_contrast("light muted on bg", t.muted, t.bg, 4.5);
        assert_contrast("light muted on card", t.muted, t.card, 4.5);
        assert_contrast("light faint on card", t.faint, t.card, 4.5);
        assert_contrast("light on_accent on accent", t.on_accent, t.accent, 4.5);
    }

    #[test]
    fn dark_text_pairs_meet_wcag_aa() {
        let t = dark();
        assert_contrast("dark ink on bg", t.ink, t.bg, 4.5);
        assert_contrast("dark ink on card", t.ink, t.card, 4.5);
        assert_contrast("dark muted on bg", t.muted, t.bg, 4.5);
        assert_contrast("dark muted on card", t.muted, t.card, 4.5);
        assert_contrast("dark faint on card", t.faint, t.card, 4.5);
        assert_contrast("dark on_accent on accent", t.on_accent, t.accent, 4.5);
    }

    #[test]
    fn amoled_text_pairs_meet_wcag_aa() {
        let t = amoled();
        assert_contrast("amoled ink on bg", t.ink, t.bg, 4.5);
        assert_contrast("amoled ink on card", t.ink, t.card, 4.5);
        assert_contrast("amoled muted on bg", t.muted, t.bg, 4.5);
        assert_contrast("amoled muted on card", t.muted, t.card, 4.5);
        assert_contrast("amoled faint on card", t.faint, t.card, 4.5);
        assert_contrast("amoled on_accent on accent", t.on_accent, t.accent, 4.5);
    }

    #[test]
    fn amoled_is_explicit_and_true_black() {
        let t = amoled();
        assert_eq!(t.bg.r, 0.0);
        assert_eq!(t.bg.g, 0.0);
        assert_eq!(t.bg.b, 0.0);
        assert_eq!(t.sidebar.r, 0.0);
        assert_eq!(t.sidebar.g, 0.0);
        assert_eq!(t.sidebar.b, 0.0);
        assert!(t.card.r > 0.0 && t.card.r < 0.05);
        let dark_system = for_theme(AppTheme::System, false);
        assert_eq!(dark_system, dark());
        assert_ne!(dark_system, amoled());
        let system_light = for_theme(AppTheme::System, true);
        assert_eq!(system_light, light());
        assert_eq!(for_theme(AppTheme::Amoled, true), amoled());
    }

    #[test]
    fn hex_colors_and_alpha_are_exact() {
        let c = color(0x2f6fed);
        assert!((c.r - 0x2f as f32 / 255.0).abs() < 1e-6);
        assert!((c.g - 0x6f as f32 / 255.0).abs() < 1e-6);
        assert!((c.b - 0xed as f32 / 255.0).abs() < 1e-6);
        assert_eq!(c.a, 1.0);
        assert_eq!(with_alpha(c, 2.0).a, 1.0);
        assert_eq!(with_alpha(c, -1.0).a, 0.0);
    }

    #[test]
    fn contrast_ratio_is_symmetric_and_black_white_is_maximum() {
        let black = color(0x000000);
        let white = color(0xffffff);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(white, black) - contrast_ratio(black, white)).abs() < 1e-6);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-6);
    }

    fn themes() -> [(&'static str, Tokens); 3] {
        [("light", light()), ("dark", dark()), ("amoled", amoled())]
    }

    /// Contrast check whose failure names the theme, the pair and the ratio.
    fn assert_pair(theme: &str, pair: &str, fg: D2D1_COLOR_F, bg: D2D1_COLOR_F, min: f32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= min,
            "{theme} {pair} contrast {ratio:.2} is below {min:.1}"
        );
    }

    #[test]
    fn body_muted_and_faint_text_meet_wcag_aa_on_every_surface() {
        for (theme, t) in themes() {
            for (surface_name, surface) in [
                ("bg", t.bg),
                ("sidebar", t.sidebar),
                ("card", t.card),
                ("card_alt", t.card_alt),
                ("card_hover", t.card_hover),
                ("sidebar_active", t.sidebar_active),
            ] {
                let ink = format!("ink/{surface_name}");
                assert_pair(theme, &ink, t.ink, surface, 4.5);
                let muted = format!("muted/{surface_name}");
                assert_pair(theme, &muted, t.muted, surface, 4.5);
                let faint = format!("faint/{surface_name}");
                assert_pair(theme, &faint, t.faint, surface, 4.5);
            }
        }
    }

    #[test]
    fn chip_labels_meet_wcag_aa_on_their_soft_fills() {
        for (theme, t) in themes() {
            assert_pair(theme, "accent/accent_soft", t.accent, t.accent_soft, 4.5);
            assert_pair(theme, "mint/success_soft", t.mint, t.success_soft, 4.5);
            assert_pair(theme, "amber/amber_soft", t.amber, t.amber_soft, 4.5);
            assert_pair(theme, "rose/danger_soft", t.rose, t.danger_soft, 4.5);
            assert_pair(theme, "muted/card_alt", t.muted, t.card_alt, 4.5);
            assert_pair(theme, "on_accent/accent", t.on_accent, t.accent, 4.5);
            assert_pair(theme, "on_accent/rose", t.on_accent, t.rose, 4.5);
        }
    }

    #[test]
    fn dialog_tooltip_and_toast_surfaces_meet_wcag_aa() {
        for (theme, t) in themes() {
            assert_pair(
                theme,
                "tooltip_ink/tooltip_bg",
                t.tooltip_ink,
                t.tooltip_bg,
                4.5,
            );
            assert_pair(theme, "toast_ink/toast_bg", t.toast_ink, t.toast_bg, 4.5);
            assert_pair(theme, "ink/dialog_card", t.ink, t.card, 4.5);
            assert_pair(theme, "muted/dialog_card_alt", t.muted, t.card_alt, 4.5);
            assert_pair(theme, "ink/dialog_card_alt", t.ink, t.card_alt, 4.5);
        }
    }

    #[test]
    fn semantic_and_chart_accents_meet_non_text_contrast_on_cards() {
        for (theme, t) in themes() {
            let accents = [
                ("accent", t.accent),
                ("mint", t.mint),
                ("amber", t.amber),
                ("rose", t.rose),
            ];
            for (name, accent) in accents {
                let pair = format!("{name}/card");
                assert_pair(theme, &pair, accent, t.card, 3.0);
            }
        }
    }

    #[test]
    fn borders_are_distinct_and_focus_ring_meets_non_text_contrast() {
        for (theme, t) in themes() {
            // Subtle card outlines only need to separate surfaces; the focus ring
            // is the essential interactive indicator and meets WCAG 1.4.11.
            assert_pair(theme, "border/card", t.border, t.card, 1.2);
            assert_pair(theme, "border/bg", t.border, t.bg, 1.15);
            assert_pair(theme, "border_strong/card", t.border_strong, t.card, 1.4);
            assert_pair(theme, "border_strong/bg", t.border_strong, t.bg, 1.3);
            assert_pair(theme, "focus_ring/card", t.focus_ring, t.card, 3.0);
            assert_pair(theme, "focus_ring/bg", t.focus_ring, t.bg, 3.0);
            assert_pair(theme, "focus_ring/sidebar", t.focus_ring, t.sidebar, 3.0);
        }
    }
}
