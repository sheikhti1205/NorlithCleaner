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

/// Whether the chosen theme resolves to light right now.
pub fn is_light(settings: &CleanerSettings) -> bool {
    match settings.theme {
        AppTheme::Light => true,
        AppTheme::Dark | AppTheme::Amoled => false,
        AppTheme::System => system_is_light(),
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
