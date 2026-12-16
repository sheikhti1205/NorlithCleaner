//! Drawing the rail, its rings, discs and flyout panels.
//!
//! Every shape is placed in the work-area rail-DIP coordinates `norlith-core`'s
//! layout uses and mapped through the layout's single scale factor, so the whole
//! rail stays in one proportional system. The same draw function feeds both the
//! layered DirectComposition window and the CI picture.

use norlith_core::rail::{
    RailLayout, RailPanel, RailVariant, RectF, RING_COUNT, RING_RADIUS_DIP, RING_STROKE_DIP,
    SLAB_CORNER_DIP,
};
use norlith_core::settings::RailEdge;

use windows::core::{w, Result};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};

/// What the rail shows at one instant.
#[allow(dead_code)]
pub struct Scene {
    pub light: bool,
    pub variant: RailVariant,
    /// Milliseconds since the opening began; `u64::MAX` means settled.
    pub elapsed_ms: u64,
    pub panel: RailPanel,
    /// CPU, GPU, memory and disk share, each 0..=1.
    pub values: [f32; 4],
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
}

fn color(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

impl RailPalette {
    fn new(light: bool) -> RailPalette {
        if light {
            RailPalette {
                island: color(0xf8, 0xf8, 0xf8, 1.0),
                face: color(0xec, 0xec, 0xec, 1.0),
                ink: color(0x00, 0x00, 0x00, 1.0),
                ink2: color(0x00, 0x00, 0x00, 0.62),
                ink3: color(0x00, 0x00, 0x00, 0.40),
                track: color(0x00, 0x00, 0x00, 0.14),
                bar_track: color(0x00, 0x00, 0x00, 0.12),
                light: color(0x2b, 0x2b, 0x2b, 1.0),
                panel: color(0xfa, 0xfa, 0xfa, 1.0),
                music: color(0x08, 0x7b, 0x36, 1.0),
                music_dim: color(0x3d, 0x8a, 0x5f, 1.0),
                music_card: color(0xff, 0xff, 0xff, 1.0),
                island_line: color(0x00, 0x00, 0x00, 0.10),
                face_line: color(0x00, 0x00, 0x00, 0.07),
            }
        } else {
            RailPalette {
                island: color(0x00, 0x00, 0x00, 1.0),
                face: color(0x12, 0x12, 0x12, 1.0),
                ink: color(0xff, 0xff, 0xff, 1.0),
                ink2: color(0xff, 0xff, 0xff, 0.64),
                ink3: color(0xff, 0xff, 0xff, 0.40),
                track: color(0xff, 0xff, 0xff, 0.17),
                bar_track: color(0xff, 0xff, 0xff, 0.14),
                light: color(0xff, 0xff, 0xff, 1.0),
                panel: color(0x13, 0x13, 0x13, 1.0),
                music: color(0x1e, 0xd7, 0x60, 1.0),
                music_dim: color(0x37, 0xa0, 0x5a, 1.0),
                music_card: color(0x18, 0x18, 0x18, 1.0),
                island_line: color(0xff, 0xff, 0xff, 0.10),
                face_line: color(0xff, 0xff, 0xff, 0.07),
            }
        }
    }
}

/// Maps work-area rail-DIPs onto the rail window's own pixels.
pub fn work_transform(layout: &RailLayout) -> Matrix3x2 {
    Matrix3x2 {
        M11: layout.scale,
        M12: 0.0,
        M21: 0.0,
        M22: layout.scale,
        M31: layout.work.left - layout.window.left,
        M32: layout.work.top - layout.window.top,
    }
}

fn identity() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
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
    let _ = unsafe {
        target.DrawRoundedRectangle(shape, stroke, width, None::<&ID2D1StrokeStyle>)
    };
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
        point: Vector2 { X: cx, Y: cy },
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
        point: Vector2 { X: cx, Y: cy },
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
            Vector2 { X: x1, Y: y1 },
            Vector2 { X: x2, Y: y2 },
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
                X: cx + radius * start.cos(),
                Y: cy + radius * start.sin(),
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 {
                X: cx + radius * end.cos(),
                Y: cy + radius * end.sin(),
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
    unsafe { target.DrawGeometry(&path, stroke_brush, width, Some(style)) }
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

fn mark(
    target: &ID2D1RenderTarget,
    index: usize,
    cx: f32,
    cy: f32,
    glyph: &ID2D1Brush,
    hole: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) {
    match index {
        0 => {
            fill_rr(target, &rr(cx - 6.5, cy - 6.5, 13.0, 13.0, 2.5), glyph);
            fill_rr(target, &rr(cx - 4.0, cy - 4.0, 8.0, 8.0, 1.4), hole);
            for offset in [-3.5_f32, 0.0, 3.5] {
                line(target, cx - 9.5, cy + offset, cx - 6.5, cy + offset, 1.5, glyph, style);
                line(target, cx + 6.5, cy + offset, cx + 9.5, cy + offset, 1.5, glyph, style);
                line(target, cx + offset, cy - 9.5, cx + offset, cy - 6.5, 1.5, glyph, style);
                line(target, cx + offset, cy + 6.5, cx + offset, cy + 9.5, 1.5, glyph, style);
            }
        }
        1 => {
            stroke_rr(target, &rr(cx - 8.0, cy - 6.0, 16.0, 10.0, 2.5), glyph, 1.6);
            ring_ellipse(target, cx + 1.0, cy - 1.0, 3.0, 1.5, glyph);
            circle(target, cx + 1.0, cy - 1.0, 1.0, glyph);
            line(target, cx - 5.5, cy - 6.0, cx - 5.5, cy + 6.5, 1.6, glyph, style);
            line(target, cx - 5.5, cy + 6.5, cx - 2.0, cy + 6.5, 1.6, glyph, style);
        }
        2 => {
            stroke_rr(target, &rr(cx - 8.5, cy - 5.5, 17.0, 10.0, 2.2), glyph, 1.6);
            for x in [-4.2_f32, 0.0, 4.2] {
                fill_rr(target, &rr(cx + x - 1.5, cy - 3.0, 3.0, 4.2, 0.8), glyph);
            }
            line(target, cx - 6.0, cy + 6.0, cx - 6.0, cy + 8.0, 1.6, glyph, style);
            line(target, cx + 6.0, cy + 6.0, cx + 6.0, cy + 8.0, 1.6, glyph, style);
        }
        _ => {
            ring_ellipse(target, cx, cy + 0.5, 7.4, 1.6, glyph);
            ring_ellipse(target, cx, cy + 0.5, 2.2, 1.5, glyph);
            line(target, cx + 5.6, cy - 4.8, cx + 1.2, cy - 0.8, 1.8, glyph, style);
            circle(target, cx + 5.8, cy - 5.0, 1.2, glyph);
        }
    }
}

fn gear(
    target: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    fill: &ID2D1Brush,
    style: &ID2D1StrokeStyle,
) {
    ring_ellipse(target, cx, cy, 7.2, 2.0, fill);
    circle(target, cx, cy, 2.1, fill);
    for index in 0..8 {
        let angle = (index as f32) * 45.0_f32.to_radians();
        let (sin, cos) = angle.sin_cos();
        line(
            target,
            cx + cos * 7.4,
            cy + sin * 7.4,
            cx + cos * 10.2,
            cy + sin * 10.2,
            2.2,
            fill,
            style,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ring(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    palette: &RailPalette,
    layout: &RailLayout,
    index: usize,
    value: f32,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let (cx, cy) = layout.ring_centres[index];
    let track = brush(target, palette.track)?;
    let light = brush(target, palette.light)?;

    ring_ellipse(target, cx, cy, RING_RADIUS_DIP, RING_STROKE_DIP, &track);
    let share = value.clamp(0.0, 1.0);
    if share > 0.004 {
        arc(
            target,
            factory,
            cx,
            cy,
            RING_RADIUS_DIP,
            -90.0,
            360.0 * share,
            RING_STROKE_DIP,
            &light,
            style,
        )?;
    }

    let hole = brush(target, palette.island)?;
    mark(target, index, cx, cy, &light, &hole, style);
    let label = format!("{:.0}%", share * 100.0);
    text(
        target,
        write,
        &label,
        15.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(cx - 30.0, cy + 21.0, cx + 30.0, cy + 43.0),
        &light,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_slab(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    palette: &RailPalette,
    layout: &RailLayout,
    values: [f32; 4],
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let slab = rounded_rect(layout.slab, SLAB_CORNER_DIP);
    let island = brush(target, palette.island)?;
    let line_brush = brush(target, palette.island_line)?;
    fill_rr(target, &slab, &island);
    stroke_rr(target, &slab, &line_brush, 1.0);
    for index in 0..RING_COUNT {
        draw_ring(
            target,
            factory,
            write,
            palette,
            layout,
            index,
            values[index],
            style,
        )?;
    }
    Ok(())
}

fn draw_discs(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    palette: &RailPalette,
    layout: &RailLayout,
    style: &ID2D1StrokeStyle,
) -> Result<()> {
    let music = layout.music_disc;
    let settings = layout.settings_disc;

    let face = brush(target, palette.face)?;
    let edge = brush(target, palette.face_line)?;
    let card = brush(target, palette.music_card)?;
    let green = brush(target, palette.music)?;

    // Music disc: album art inside a green progress ring.
    circle(target, music.centre_x(), music.centre_y(), 27.0, &face);
    let art = RectF::new(
        music.left + 10.0,
        music.top + 10.0,
        music.width - 20.0,
        music.height - 20.0,
    );
    let art_shape = rounded_rect(art, 13.0);
    fill_rr(target, &art_shape, &card);
    let purple = brush(target, color(0x7b, 0x4b, 0xd8, 1.0))?;
    let orange = brush(target, color(0xe8, 0x87, 0x3c, 1.0))?;
    circle(target, music.centre_x() - 3.0, music.centre_y() - 3.0, 11.0, &purple);
    circle(target, music.centre_x() + 3.0, music.centre_y() + 3.0, 8.0, &orange);
    ring_ellipse(
        target,
        music.centre_x(),
        music.centre_y(),
        25.6,
        2.0,
        &edge,
    );
    arc(
        target,
        factory,
        music.centre_x(),
        music.centre_y(),
        25.6,
        -90.0,
        360.0 * (74.0 / 202.0),
        2.0,
        &green,
        style,
    )?;

    // Settings disc: face with a gear.
    circle(target, settings.centre_x(), settings.centre_y(), 27.0, &face);
    ring_ellipse(
        target,
        settings.centre_x(),
        settings.centre_y(),
        25.6,
        2.0,
        &edge,
    );
    let gear_brush = brush(target, palette.ink2)?;
    gear(target, settings.centre_x(), settings.centre_y(), &gear_brush, style);
    Ok(())
}

fn draw_card(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &RailPalette,
    area: RectF,
    ring: usize,
    value: f32,
) -> Result<()> {
    let panel = brush(target, palette.panel)?;
    let border = brush(target, palette.island_line)?;
    let shape = rounded_rect(area, 14.0);
    fill_rr(target, &shape, &panel);
    stroke_rr(target, &shape, &border, 1.0);

    let title = ["CPU", "GPU", "Memory", "Disk"][ring.min(3)];
    let ink = brush(target, palette.ink)?;
    let ink2 = brush(target, palette.ink2)?;
    let ink3 = brush(target, palette.ink3)?;
    text(
        target,
        write,
        title,
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(area.left + 16.0, area.top + 14.0, area.right() - 16.0, area.top + 34.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    let big = format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0);
    text(
        target,
        write,
        &big,
        26.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(area.left + 16.0, area.top + 38.0, area.right() - 16.0, area.top + 74.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text(
        target,
        write,
        "Live, over the last second",
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(area.left + 16.0, area.top + 74.0, area.right() - 16.0, area.top + 92.0),
        &ink2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let row_track = brush(target, palette.bar_track)?;
    let row_fill = brush(target, palette.light)?;
    for row in 0..2 {
        let top = area.top + 106.0 + row as f32 * 30.0;
        let label = if row == 0 { "Usage" } else { "Peak" };
        text(
            target,
            write,
            label,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            rect(area.left + 16.0, top, area.left + 90.0, top + 16.0),
            &ink3,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let track = rounded_rect(
            RectF::new(area.left + 16.0, top + 20.0, area.width - 32.0, 6.0),
            3.0,
        );
        fill_rr(target, &track, &row_track);
        let share = if row == 0 { value } else { (value * 1.08).min(1.0) };
        let fill = rounded_rect(
            RectF::new(
                area.left + 16.0,
                top + 20.0,
                (area.width - 32.0) * share.clamp(0.02, 1.0),
                6.0,
            ),
            3.0,
        );
        fill_rr(target, &fill, &row_fill);
    }
    Ok(())
}

fn draw_music(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &RailPalette,
    layout: &RailLayout,
    area: RectF,
) -> Result<()> {
    let panel = brush(target, palette.music_card)?;
    let edge = brush(target, palette.face_line)?;
    let shape = rounded_rect(area, 14.0);
    fill_rr(target, &shape, &panel);
    stroke_rr(target, &shape, &edge, 1.0);

    // Green time tab tucked into the inboard edge.
    let tab_x = match layout.edge {
        RailEdge::Right => area.right() - 2.0,
        RailEdge::Left => area.left - 8.0,
    };
    let tab = rr(tab_x, area.top + 18.0, 10.0, 44.0, 4.0);
    let green = brush(target, palette.music)?;
    fill_rr(target, &tab, &green);

    let art_rect = RectF::new(area.left + 16.0, area.top + 18.0, 64.0, 64.0);
    let art = brush(target, palette.music_dim)?;
    let art_shape = rounded_rect(art_rect, 10.0);
    fill_rr(target, &art_shape, &art);
    let purple = brush(target, color(0x7b, 0x4b, 0xd8, 1.0))?;
    let orange = brush(target, color(0xe8, 0x87, 0x3c, 1.0))?;
    circle(target, art_rect.left + 24.0, art_rect.top + 24.0, 20.0, &purple);
    circle(target, art_rect.left + 34.0, art_rect.top + 32.0, 14.0, &orange);

    let ink = brush(target, palette.ink)?;
    let ink2 = brush(target, palette.ink2)?;
    let ink3 = brush(target, palette.ink3)?;
    text(
        target,
        write,
        "Slow Motion",
        15.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rect(area.left + 94.0, area.top + 20.0, area.right() - 22.0, area.top + 40.0),
        &ink,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text(
        target,
        write,
        "Norlith focus mix",
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(area.left + 94.0, area.top + 41.0, area.right() - 22.0, area.top + 58.0),
        &ink2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;
    text(
        target,
        write,
        "1:12 / 3:24",
        10.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect(area.left + 94.0, area.top + 62.0, area.right() - 22.0, area.top + 78.0),
        &ink3,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    )?;

    let track = rounded_rect(
        RectF::new(area.left + 16.0, area.top + 100.0, area.width - 32.0, 4.0),
        2.0,
    );
    let bar_track = brush(target, palette.bar_track)?;
    fill_rr(target, &track, &bar_track);
    let progress = rounded_rect(
        RectF::new(
            area.left + 16.0,
            area.top + 100.0,
            (area.width - 32.0) * 0.36,
            4.0,
        ),
        2.0,
    );
    fill_rr(target, &progress, &green);

    // Transport controls: previous, play, next.
    let cy = area.top + 142.0;
    let cx = area.centre_x();
    circle(target, cx, cy, 17.0, &ink);
    let play_mark = brush(target, palette.music_card)?;
    let tri = rr(cx - 3.0, cy - 6.0, 10.0, 12.0, 2.0);
    fill_rr(target, &tri, &play_mark);
    let prev = rr(cx - 44.0, cy - 6.0, 10.0, 12.0, 2.0);
    let next = rr(cx + 34.0, cy - 6.0, 10.0, 12.0, 2.0);
    fill_rr(target, &prev, &ink2);
    fill_rr(target, &next, &ink2);
    Ok(())
}

fn draw_sheet(
    target: &ID2D1RenderTarget,
    write: &IDWriteFactory,
    palette: &RailPalette,
    area: RectF,
) -> Result<()> {
    let panel = brush(target, palette.panel)?;
    let border = brush(target, palette.island_line)?;
    let shape = rounded_rect(area, 14.0);
    fill_rr(target, &shape, &panel);
    stroke_rr(target, &shape, &border, 1.0);

    let ink = brush(target, palette.ink)?;
    let ink2 = brush(target, palette.ink2)?;
    let separator = brush(target, palette.face_line)?;
    let rows = ["Settings", "Show rail controls", "Exit"];
    for (index, row) in rows.iter().enumerate() {
        let top = area.top + 16.0 + index as f32 * 46.0;
        if index > 0 {
            fill_rect(target, area.left + 14.0, top - 6.0, area.width - 28.0, 1.0, &separator);
        }
        text(
            target,
            write,
            row,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rect(area.left + 16.0, top + 8.0, area.right() - 16.0, top + 30.0),
            if index == 0 { &ink } else { &ink2 },
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
    }
    Ok(())
}

/// Draws the full rail scene at `scene.elapsed_ms` into the current target.
pub fn draw_scene(
    target: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    write: &IDWriteFactory,
    layout: &RailLayout,
    scene: &Scene,
) -> Result<()> {
    let palette = RailPalette::new(scene.light);
    let style = stroke_style(factory)?;
    unsafe {
        target.SetTransform(&work_transform(layout))?;
    }

    let _ = (scene.variant, scene.elapsed_ms);
    draw_slab(target, factory, write, &palette, layout, scene.values, &style)?;
    draw_discs(target, factory, &palette, layout, &style)?;

    match scene.panel {
        RailPanel::Card(ring) => {
            let area = layout.card_rect(ring);
            draw_card(
                target,
                write,
                &palette,
                area,
                ring,
                scene.values[ring.min(RING_COUNT - 1)],
            )?;
        }
        RailPanel::Music => {
            let area = layout.music_rect();
            draw_music(target, write, &palette, layout, area)?;
        }
        RailPanel::Sheet => {
            let area = layout.sheet_rect();
            draw_sheet(target, write, &palette, area)?;
        }
        RailPanel::None => {}
    }
    unsafe {
        target.SetTransform(&identity())?;
    }
    Ok(())
}

/// The rounded panel geometry exposed for hit-testing documentation.
#[allow(dead_code)]
pub fn panel_bounds(layout: &RailLayout, panel: RailPanel) -> Option<RectF> {
    match panel {
        RailPanel::None => None,
        RailPanel::Card(ring) => Some(layout.card_rect(ring)),
        RailPanel::Music => Some(layout.music_rect()),
        RailPanel::Sheet => Some(layout.sheet_rect()),
    }
}
