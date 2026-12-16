//! The first spike for the Rust port.
//!
//! It proves the one unknown the port rests on: a layered window whose content is
//! a DirectComposition visual holding a Direct2D surface, drawn with the rail's
//! own geometry and DirectWrite text, and photographed so CI can show the result.
//!
//! Nothing here is the product. The geometry is the rail's, from
//! `docs/` and the review mock, so the picture is recognisable and the shapes can
//! be compared with the mock. The window has no input, no tray, no sampler.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{w, Interface};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Brush, ID2D1Device, ID2D1DeviceContext, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionSurface,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HGDIOBJ,
    ROP_CODE, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowRect, PeekMessageW,
    PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOW,
    WM_DESTROY, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

/* ── The rail's geometry, in DIPs, as the mock has it ─────────────────────── */

const WIDTH: i32 = 68;
const HEIGHT: i32 = 459;
const CORNER: f32 = 30.0;
const FIRST_RING: f32 = 68.0;
const PITCH: f32 = 101.0;
const RING_RADIUS: f32 = 21.5;
const RING_STROKE: f32 = 5.5;
const PERCENT_BELOW: f32 = 40.0;
const PERCENT_SIZE: f32 = 15.0;

/// CPU, GPU, memory, disk, as the rail orders them.
const READINGS: [f32; 4] = [0.42, 0.18, 0.71, 0.09];

fn main() -> AnyResult<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "rail.png".to_owned());

    println!("norlith spike: creating the window");
    let hwnd = create_window()?;

    println!("norlith spike: drawing through DirectComposition");
    let _composition = draw_rail(hwnd)?;

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    // Let the window manager place the visual and the compositor settle before
    // the photograph, so the shot is of a finished frame and not of a blank one.
    pump_for(900);
    unsafe { DwmFlush()? };
    pump_for(200);

    println!("norlith spike: photographing to {path}");
    capture(hwnd, &path)?;
    println!("norlith spike: wrote {path}");

    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

/* ── Window ───────────────────────────────────────────────────────────────── */

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn create_window() -> AnyResult<HWND> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = w!("NorlithRailSpike");

    let description = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE(instance.0),
        lpszClassName: class,
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&description) };
    if atom == 0 {
        return Err(windows::core::Error::from_thread().into());
    }

    // No redirection bitmap: the window has no pixels of its own, only the
    // composition visual. No activation and no taskbar entry, as the rail has.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("Norlith rail spike"),
            WS_POPUP,
            40,
            40,
            WIDTH,
            HEIGHT,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )?
    };

    Ok(hwnd)
}

fn pump_for(milliseconds: u64) {
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    let mut message = MSG::default();

    while Instant::now() < deadline {
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/* ── Composition and drawing ──────────────────────────────────────────────── */

/// Names the call that failed. A bare HRESULT says nothing about which step of a
/// composition setup went wrong, and the next run is always cheaper than a guess.
fn stage<T>(what: &str, result: Result<T, windows::core::Error>) -> AnyResult<T> {
    // `windows::core::Error`'s own Display already carries the HRESULT, so the
    // message only has to name the call.
    result.map_err(|error| format!("{what} failed: {error}").into())
}

fn draw_rail(hwnd: HWND) -> AnyResult<IDCompositionDevice> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut attempt = D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE(std::ptr::null_mut()),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0][..]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        );

        // A build machine may have no hardware adapter, so fall back to the
        // software rasteriser rather than failing the run.
        let driver = if attempt.is_err() {
            println!("norlith spike: no hardware adapter, using WARP");
            attempt = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE(std::ptr::null_mut()),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0][..]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            );
            "WARP"
        } else {
            "hardware"
        };
        stage("D3D11CreateDevice", attempt)?;
        println!("norlith spike: {driver} Direct3D device");

        let device = device.ok_or("D3D11 created no device")?;
        let dxgi: IDXGIDevice = stage("QueryInterface IDXGIDevice", device.cast())?;

        // DirectComposition hands out a Direct2D device context from
        // BeginDraw only when the composition device was built from a Direct2D
        // device. Built from the DXGI device it hands out a DXGI surface
        // instead, and asking for ID2D1DeviceContext fails with E_NOINTERFACE.
        let d2d: ID2D1Device = stage("D2D1CreateDevice", D2D1CreateDevice(&dxgi, None))?;
        let composition: IDCompositionDevice =
            stage("DCompositionCreateDevice2", DCompositionCreateDevice2(&d2d))?;
        let target = stage(
            "CreateTargetForHwnd",
            composition.CreateTargetForHwnd(hwnd, true),
        )?;
        let visual = stage("CreateVisual", composition.CreateVisual())?;

        let surface: IDCompositionSurface = stage(
            "CreateSurface",
            composition.CreateSurface(
                WIDTH as u32,
                HEIGHT as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            ),
        )?;

        let context: ID2D1DeviceContext = stage(
            "BeginDraw",
            surface.BeginDraw(None, &mut POINT::default()),
        )?;
        println!("norlith spike: surface acquired, drawing");
        let drawn = draw(&context);
        let closed = stage("EndDraw", surface.EndDraw());
        drawn?;
        closed?;

        stage("SetContent", visual.SetContent(&surface))?;
        stage("SetRoot", target.SetRoot(&visual))?;
        stage("Commit", composition.Commit())?;

        Ok(composition)
    }
}

fn draw(context: &ID2D1DeviceContext) -> AnyResult<()> {
    let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

    unsafe {
        // Clear to nothing so the desktop shows through the corners; the capsule
        // is then the only thing painted. A black clear would make the rounded
        // silhouette indistinguishable from a plain rectangle.
        let empty = rgba(0.0, 0.0, 0.0, 0.0);
        context.Clear(Some(&empty as *const D2D1_COLOR_F));

        let background = rgba(0.0, 0.0, 0.0, 1.0);
        let surface_brush: ID2D1Brush = context
            .CreateSolidColorBrush(&background, None)?
            .cast()?;
        let slab = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: WIDTH as f32,
                bottom: HEIGHT as f32,
            },
            radiusX: CORNER,
            radiusY: CORNER,
        };
        context.FillRoundedRectangle(&slab, &surface_brush);

        let track: ID2D1Brush = context
            .CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.14), None)?
            .cast()?;
        let ink: ID2D1Brush = context
            .CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?
            .cast()?;

        let style = text_format(&write)?;

        for (index, share) in READINGS.iter().enumerate() {
            let centre = Vector2::new(
                WIDTH as f32 / 2.0,
                FIRST_RING + (PITCH * index as f32),
            );

            let ring = D2D1_ELLIPSE {
                point: centre,
                radiusX: RING_RADIUS,
                radiusY: RING_RADIUS,
            };
            context.DrawEllipse(&ring, &track, RING_STROKE, None);

            let load = context
                .CreateSolidColorBrush(&ramp(*share), None)?
                .cast()?;
            arc(context, &load, centre, *share);

            let label = format!("{}%", (share * 100.0).round() as i32);
            let units: Vec<u16> = label.encode_utf16().collect();
            let frame = D2D_RECT_F {
                left: 0.0,
                top: centre.y + PERCENT_BELOW - (PERCENT_SIZE / 2.0),
                right: WIDTH as f32,
                bottom: centre.y + PERCENT_BELOW + (PERCENT_SIZE / 2.0) + 4.0,
            };
            context.DrawText(
                &units,
                &style,
                &frame,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    Ok(())
}

/// The arc is drawn as short chords from 12 o'clock, clockwise. A path geometry
/// would be exact; forty-eight chords on a 43 DIP ring are not distinguishable
/// from an arc, and they keep this spike to the smallest surface that proves the
/// pipeline. The real rail uses a geometry sink with round caps.
fn arc(context: &ID2D1DeviceContext, brush: &ID2D1Brush, centre: Vector2, share: f32) {
    const STEPS: i32 = 48;
    let start = -90.0f32;
    let sweep = 360.0 * share.clamp(0.0, 1.0);
    if sweep <= 0.0 {
        return;
    }

    let mut previous = point_on(centre, start);
    for step in 1..=STEPS {
        let angle = start + (sweep * (step as f32 / STEPS as f32));
        let next = point_on(centre, angle);
        unsafe {
            let _ = context.DrawLine(previous, next, brush, RING_STROKE, None);
        }
        previous = next;
    }
}

fn point_on(centre: Vector2, degrees: f32) -> Vector2 {
    let radians = degrees * std::f32::consts::PI / 180.0;
    Vector2::new(
        centre.x + (RING_RADIUS * radians.cos()),
        centre.y + (RING_RADIUS * radians.sin()),
    )
}

fn text_format(write: &IDWriteFactory) -> AnyResult<IDWriteTextFormat> {
    let format = unsafe {
        write.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            PERCENT_SIZE,
            w!("en-us"),
        )?
    };
    unsafe {
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    }
    Ok(format)
}

/* ── Colour ───────────────────────────────────────────────────────────────── */

fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

/// Green at idle, amber at half, red at full, as the rail's rings read.
fn ramp(share: f32) -> D2D1_COLOR_F {
    const GREEN: [f32; 3] = [0.373, 0.827, 0.604];
    const AMBER: [f32; 3] = [1.0, 0.761, 0.302];
    const RED: [f32; 3] = [1.0, 0.42, 0.369];

    let share = share.clamp(0.0, 1.0);
    let (from, to, t) = if share <= 0.5 {
        (GREEN, AMBER, share * 2.0)
    } else {
        (AMBER, RED, (share - 0.5) * 2.0)
    };

    rgba(
        from[0] + ((to[0] - from[0]) * t),
        from[1] + ((to[1] - from[1]) * t),
        from[2] + ((to[2] - from[2]) * t),
        1.0,
    )
}

/* ── Photograph ───────────────────────────────────────────────────────────── */

fn capture(hwnd: HWND, path: &str) -> AnyResult<()> {
    unsafe {
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds)?;
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;

        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));

        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;

        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let previous: HGDIOBJ = SelectObject(memory, HGDIOBJ(bitmap.0));

        BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            bounds.left,
            bounds.top,
            // CAPTUREBLT is what makes the copy include layered and composed
            // windows. Without it the copy is the desktop underneath them, which
            // is how the first run photographed the console instead of the rail.
            ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
        )?;

        let pixels = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
        let mut rgba = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            rgba.push(pixel[2]);
            rgba.push(pixel[1]);
            rgba.push(pixel[0]);
            rgba.push(255);
        }

        write_png(path, width as u32, height as u32, &rgba)?;

        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);

        // A GDI copy of the desktop is how the product itself photographs the
        // rail, so this is the same route CI has used before. If the visual never
        // reached the screen the copy is wallpaper or black, and saying so here
        // is worth more than a PNG nobody can read.
        let strip = rail_strip(&rgba, width, height);
        println!(
            "norlith spike: capture {width}x{height}, rail column {:.1}% opaque black, {} saturated pixels",
            strip.black_share * 100.0,
            strip.coloured
        );
        if strip.black_share < 0.6 || strip.coloured < 200 {
            return Err(format!(
                "the rail is not in the photograph: {:.1}% of its column is black, {} saturated pixels. \
                 The layered window did not reach the screen.",
                strip.black_share * 100.0,
                strip.coloured
            )
            .into());
        }
    }

    Ok(())
}

struct Strip {
    black_share: f32,
    coloured: usize,
}

/// Reads the middle column of the window, where the capsule's surface runs from
/// the first ring to the last label with only ink and stroke drawn over it.
fn rail_strip(rgba: &[u8], width: i32, height: i32) -> Strip {
    let mut sampled = 0usize;
    let mut black = 0usize;
    let mut coloured = 0usize;

    for y in 24..height - 24 {
        for x in (width / 2 - 4)..(width / 2 + 4) {
            let at = ((y * width) + x) as usize * 4;
            let (r, g, b) = (rgba[at], rgba[at + 1], rgba[at + 2]);
            sampled += 1;

            if r < 24 && g < 24 && b < 24 {
                black += 1;
            }
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            if high - low > 60 {
                coloured += 1;
            }
        }
    }

    Strip {
        black_share: black as f32 / sampled.max(1) as f32,
        coloured,
    }
}

fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> AnyResult<()> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}
