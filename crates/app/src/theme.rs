//! Colours that follow the Windows theme, and the load ramp the memory figures use.

use norlith_core::settings::{AppTheme, CleanerSettings};
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

/// Whether Windows is set to light app surfaces. Dark is the fallback.
pub fn system_is_light() -> bool {
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;

    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR::from_raw(subkey.as_ptr()),
            PCWSTR::from_raw(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut std::ffi::c_void),
            Some(&mut size),
        )
    };

    status == ERROR_SUCCESS && data != 0
}

/// Resolves the saved theme to the concrete appearance on screen right now.
pub fn resolved_theme(settings: &CleanerSettings, system_light: bool) -> AppTheme {
    match settings.theme {
        AppTheme::System if system_light => AppTheme::Light,
        AppTheme::System if settings.system_dark_amoled => AppTheme::Amoled,
        AppTheme::System => AppTheme::Dark,
        theme => theme,
    }
}

/// Whether the chosen theme resolves to light right now.
pub fn is_light(settings: &CleanerSettings) -> bool {
    matches!(resolved_theme(settings, system_is_light()), AppTheme::Light)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_theme_resolves_light_dark_and_chosen_amoled() {
        let mut settings = CleanerSettings::default();
        settings.theme = AppTheme::System;
        settings.system_dark_amoled = false;
        assert_eq!(resolved_theme(&settings, true), AppTheme::Light);
        assert_eq!(resolved_theme(&settings, false), AppTheme::Dark);
        settings.system_dark_amoled = true;
        assert_eq!(resolved_theme(&settings, true), AppTheme::Light);
        assert_eq!(resolved_theme(&settings, false), AppTheme::Amoled);
        settings.theme = AppTheme::Dark;
        assert_eq!(resolved_theme(&settings, true), AppTheme::Dark);
        settings.theme = AppTheme::Light;
        assert_eq!(resolved_theme(&settings, false), AppTheme::Light);
        settings.theme = AppTheme::Amoled;
        assert_eq!(resolved_theme(&settings, true), AppTheme::Amoled);
    }
}

pub struct Palette {
    pub bg: D2D1_COLOR_F,
    pub sidebar: D2D1_COLOR_F,
    pub panel: D2D1_COLOR_F,
    pub panel_alt: D2D1_COLOR_F,
    pub ink: D2D1_COLOR_F,
    pub secondary: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub on_accent: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub hover: D2D1_COLOR_F,
    pub track: D2D1_COLOR_F,
}

fn color(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

pub fn palette(light: bool) -> Palette {
    if light {
        Palette {
            bg: color(0xf3, 0xf3, 0xf1),
            sidebar: color(0xe9, 0xe9, 0xe7),
            panel: color(0xff, 0xff, 0xff),
            panel_alt: color(0xee, 0xee, 0xf0),
            ink: color(0x1b, 0x1b, 0x1d),
            secondary: color(0x5b, 0x5e, 0x66),
            accent: color(0x1f, 0x9d, 0x6b),
            on_accent: color(0xff, 0xff, 0xff),
            border: color(0xd8, 0xd9, 0xdd),
            hover: color(0xe2, 0xe2, 0xe4),
            track: color(0xd4, 0xd6, 0xdb),
        }
    } else {
        Palette {
            bg: color(0x14, 0x14, 0x15),
            sidebar: color(0x1a, 0x1a, 0x1c),
            panel: color(0x20, 0x20, 0x22),
            panel_alt: color(0x2a, 0x2a, 0x2d),
            ink: color(0xf3, 0xf3, 0xf3),
            secondary: color(0xa6, 0xa7, 0xab),
            accent: color(0x5f, 0xd3, 0x9a),
            on_accent: color(0x06, 0x20, 0x14),
            border: color(0x34, 0x36, 0x3a),
            hover: color(0x30, 0x30, 0x34),
            track: color(0x39, 0x3b, 0x40),
        }
    }
}

/// Dashboard palette for a chosen theme, built from the shared `ui::tokens`
/// values so the shell, widgets and pages agree on every colour role.
pub fn palette_for(theme: AppTheme, system_light: bool) -> Palette {
    match theme {
        AppTheme::Light => palette_tokens_light(),
        AppTheme::Dark => palette_tokens_dark(),
        AppTheme::Amoled => palette_tokens_amoled(),
        AppTheme::System => {
            if system_light {
                palette_tokens_light()
            } else {
                palette_tokens_dark()
            }
        }
    }
}

fn palette_tokens_light() -> Palette {
    Palette {
        bg: color(0xf3, 0xf5, 0xf8),
        sidebar: color(0xe9, 0xed, 0xf2),
        panel: color(0xff, 0xff, 0xff),
        panel_alt: color(0xf4, 0xf6, 0xf9),
        ink: color(0x16, 0x1c, 0x24),
        secondary: color(0x5e, 0x68, 0x75),
        accent: color(0x2a, 0x65, 0xdf),
        on_accent: color(0xff, 0xff, 0xff),
        border: color(0xe0, 0xe5, 0xeb),
        hover: color(0xf7, 0xf9, 0xfc),
        track: color(0xe6, 0xeb, 0xf1),
    }
}

fn palette_tokens_dark() -> Palette {
    Palette {
        bg: color(0x11, 0x16, 0x1c),
        sidebar: color(0x15, 0x1b, 0x22),
        panel: color(0x1a, 0x21, 0x2a),
        panel_alt: color(0x20, 0x28, 0x32),
        ink: color(0xef, 0xf3, 0xf7),
        secondary: color(0xa6, 0xb0, 0xbd),
        accent: color(0x72, 0xa7, 0xff),
        on_accent: color(0x0d, 0x16, 0x22),
        border: color(0x2a, 0x32, 0x3d),
        hover: color(0x22, 0x2b, 0x36),
        track: color(0x2a, 0x34, 0x41),
    }
}

fn palette_tokens_amoled() -> Palette {
    Palette {
        bg: color(0x00, 0x00, 0x00),
        sidebar: color(0x00, 0x00, 0x00),
        panel: color(0x07, 0x09, 0x0c),
        panel_alt: color(0x0b, 0x0e, 0x12),
        ink: color(0xf3, 0xf6, 0xfa),
        secondary: color(0xa4, 0xaf, 0xbd),
        accent: color(0x7a, 0xb0, 0xff),
        on_accent: color(0x07, 0x11, 0x1f),
        border: color(0x1c, 0x23, 0x2c),
        hover: color(0x11, 0x15, 0x1b),
        track: color(0x1a, 0x20, 0x28),
    }
}

/// Green at idle, amber at half, red at full, as the reference ramp defines.
pub fn ramp(share: f32) -> D2D1_COLOR_F {
    const GREEN: [f32; 3] = [
        0x5f as f32 / 255.0,
        0xd3 as f32 / 255.0,
        0x9a as f32 / 255.0,
    ];
    const AMBER: [f32; 3] = [
        0xff as f32 / 255.0,
        0xc2 as f32 / 255.0,
        0x4d as f32 / 255.0,
    ];
    const RED: [f32; 3] = [
        0xff as f32 / 255.0,
        0x6b as f32 / 255.0,
        0x5e as f32 / 255.0,
    ];

    let share = share.clamp(0.0, 1.0);
    let (from, to, t) = if share <= 0.5 {
        (GREEN, AMBER, share * 2.0)
    } else {
        (AMBER, RED, (share - 0.5) * 2.0)
    };

    D2D1_COLOR_F {
        r: from[0] + ((to[0] - from[0]) * t),
        g: from[1] + ((to[1] - from[1]) * t),
        b: from[2] + ((to[2] - from[2]) * t),
        a: 1.0,
    }
}

/// The rail's own surface colour: opaque black in dark, `#f8f8f8` in light.
pub fn rail_surface(light: bool) -> D2D1_COLOR_F {
    if light {
        color(0xf8, 0xf8, 0xf8)
    } else {
        color(0x00, 0x00, 0x00)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_color(actual: D2D1_COLOR_F, expected: D2D1_COLOR_F) {
        assert!((actual.r - expected.r).abs() < 1e-6);
        assert!((actual.g - expected.g).abs() < 1e-6);
        assert!((actual.b - expected.b).abs() < 1e-6);
        assert!((actual.a - expected.a).abs() < 1e-6);
    }

    #[test]
    fn legacy_palette_and_rail_surface_stay_unchanged() {
        let light = palette(true);
        assert_color(light.bg, color(0xf3, 0xf3, 0xf1));
        assert_color(light.sidebar, color(0xe9, 0xe9, 0xe7));
        assert_color(light.panel, color(0xff, 0xff, 0xff));
        assert_color(light.accent, color(0x1f, 0x9d, 0x6b));
        let dark = palette(false);
        assert_color(dark.bg, color(0x14, 0x14, 0x15));
        assert_color(dark.accent, color(0x5f, 0xd3, 0x9a));
        assert_color(rail_surface(true), color(0xf8, 0xf8, 0xf8));
        assert_color(rail_surface(false), color(0x00, 0x00, 0x00));
    }

    #[test]
    fn amoled_palette_is_true_black_with_shared_ink_and_accent() {
        let amoled = palette_for(AppTheme::Amoled, true);
        assert_color(amoled.bg, color(0x00, 0x00, 0x00));
        assert_color(amoled.sidebar, color(0x00, 0x00, 0x00));
        assert_color(amoled.panel, color(0x07, 0x09, 0x0c));
        assert_color(amoled.ink, color(0xf3, 0xf6, 0xfa));
        assert_color(amoled.accent, color(0x7a, 0xb0, 0xff));
    }

    #[test]
    fn palette_for_maps_every_theme_and_system_follows_the_flag() {
        assert_color(
            palette_for(AppTheme::Light, false).bg,
            color(0xf3, 0xf5, 0xf8),
        );
        assert_color(
            palette_for(AppTheme::Dark, true).bg,
            color(0x11, 0x16, 0x1c),
        );
        assert_color(
            palette_for(AppTheme::System, true).bg,
            color(0xf3, 0xf5, 0xf8),
        );
        assert_color(
            palette_for(AppTheme::System, false).bg,
            color(0x11, 0x16, 0x1c),
        );
        assert_color(
            palette_for(AppTheme::Dark, true).accent,
            color(0x72, 0xa7, 0xff),
        );
    }
}
