//! Drawing for the window, in device-independent pixels.

use windows::core::{w, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    D2D1_DRAW_TEXT_OPTIONS_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};

/// Colours for the dark system theme; light is added when the theme read lands.
const BACKGROUND: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.125,
    g: 0.129,
    b: 0.141,
    a: 1.0,
};
const SURFACE: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.169,
    g: 0.173,
    b: 0.188,
    a: 1.0,
};
const INK: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.949,
    g: 0.953,
    b: 0.961,
    a: 1.0,
};
const SECONDARY: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.66,
    g: 0.68,
    b: 0.72,
    a: 1.0,
};
const ACCENT: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.373,
    g: 0.827,
    b: 0.604,
    a: 1.0,
};

pub fn window(_factory: &ID2D1Factory, target: &ID2D1HwndRenderTarget) {
    if let Err(error) = draw_window(target) {
        let _ = error;
    }
}

fn draw_window(target: &ID2D1HwndRenderTarget) -> Result<()> {
    let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

    unsafe {
        target.Clear(Some(&BACKGROUND));

        let panel = target.CreateSolidColorBrush(&SURFACE, None)?;
        let ink = target.CreateSolidColorBrush(&INK, None)?;
        let secondary = target.CreateSolidColorBrush(&SECONDARY, None)?;
        let accent = target.CreateSolidColorBrush(&ACCENT, None)?;

        let size = target.GetSize();

        // Sidebar, as the main window's navigation strip.
        let sidebar = rounded(16.0, 16.0, 216.0, (size.height - 32.0).max(120.0), 14.0);
        target.FillRoundedRectangle(&sidebar, &panel);

        let title = text(&write, 24.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        draw_text(
            target,
            "Norlith Cleaner",
            &title,
            rect(36.0, 36.0, 200.0, 44.0),
            &ink,
        );
        let caption = text(&write, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        draw_text(
            target,
            "Memory, with care.",
            &caption,
            rect(36.0, 64.0, 200.0, 24.0),
            &secondary,
        );

        // The current page's heading. Pages arrive on top of this shell.
        let heading = text(&write, 28.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        draw_text(
            target,
            "Overview",
            &heading,
            rect(264.0, 40.0, 420.0, 44.0),
            &ink,
        );
        let body = text(&write, 14.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        draw_text(
            target,
            "Your PC's memory at a glance.",
            &body,
            rect(264.0, 88.0, 520.0, 28.0),
            &secondary,
        );

        let card = rounded(264.0, 140.0, (size.width - 304.0).max(260.0), 172.0, 14.0);
        target.FillRoundedRectangle(&card, &panel);
        let label = text(&write, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        draw_text(
            target,
            "PHYSICAL MEMORY",
            &label,
            rect(288.0, 164.0, 320.0, 22.0),
            &secondary,
        );
        let figure = text(&write, 40.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        draw_text(
            target,
            "Reading the machine",
            &figure,
            rect(288.0, 198.0, 420.0, 54.0),
            &ink,
        );
        let note = text(&write, 13.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        draw_text(
            target,
            "The memory reading is taken when this page opens.",
            &note,
            rect(288.0, 260.0, 460.0, 24.0),
            &secondary,
        );

        let bar = rounded(288.0, 292.0, 240.0, 4.0, 2.0);
        target.FillRoundedRectangle(&bar, &accent);
    }

    target.EndDraw(None, None)?;
    Ok(())
}

fn text(write: &IDWriteFactory, size: f32, weight: i32) -> Result<IDWriteTextFormat> {
    unsafe {
        let format = write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT(weight),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        Ok(format)
    }
}

fn draw_text(
    target: &ID2D1RenderTarget,
    value: &str,
    format: &IDWriteTextFormat,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
) {
    let units: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        target.DrawText(
            &units,
            format,
            &bounds,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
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

fn rounded(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
    windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        radiusX: radius,
        radiusY: radius,
    }
}
