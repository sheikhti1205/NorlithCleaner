//! The first spike for the Rust port.
//!
//! It proves the one unknown the port rests on: drawing the rail's silhouette
//! with Direct2D and its percentages with DirectWrite, then getting that drawing
//! onto the screen through a layered DirectComposition window, and photographing
//! it so CI can show the result.
//!
//! Three modes, one program:
//!
//! * `drawing` renders the rail into a DIB and writes it. No window, no desktop,
//!   so this always produces a picture of the drawing itself.
//! * `gdi` puts the same drawing into a plain window with a copy, then
//!   photographs the screen. This is the control: if the rail is missing from
//!   this shot, the fault is in the window or the photograph, not in
//!   DirectComposition.
//! * `dcomp` composes the drawing through a layered DirectComposition window and
//!   photographs the screen the same way.
//!
//! Nothing here is the product. The geometry is the rail's, so the picture can be
//! compared with the review mock. There is no input, no tray and no sampler.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{w, Interface};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, D2D1CreateFactory, ID2D1Brush, ID2D1DCRenderTarget, ID2D1Device,
    ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmIsCompositionEnabled};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC, HGDIOBJ,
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
    let mode = std::env::args().nth(1).unwrap_or_else(|| "drawing".to_owned());

    match mode.as_str() {
        // The drawing on its own. This is the picture that must always be right:
        // it is the one the port can rely on in CI.
        "drawing" => {
            let path = "rail-drawing.png";
            let strip = photograph_drawing(path)?;
            report(path, &strip, true)?;
        }

        "gdi" => {
            let path = "rail-gdi.png";
            let strip = photograph_window(false, path)?;
            report(path, &strip, false)?;
        }

        "dcomp" => {
            let path = "rail-dcomp.png";
            let strip = photograph_window(true, path)?;
            report(path, &strip, false)?;
        }

        other => return Err(format!("unknown mode {other}: use drawing, gdi or dcomp").into()),
    }

    Ok(())
}

/// Says what the picture contains, and fails when the picture is supposed to be
/// the proof and is not.
fn report(path: &str, strip: &Strip, required: bool) -> AnyResult<()> {
    println!(
        "norlith spike: {path}: rail column {:.1}% black, {} saturated pixels",
        strip.black_share * 100.0,
        strip.coloured
    );

    if strip.is_rail() {
        return Ok(());
    }

    let message = format!(
        "{path} does not show the rail: {:.1}% of its column is black and {} pixels are saturated",
        strip.black_share * 100.0,
        strip.coloured
    );

    if required {
        return Err(message.into());
    }

    println!("norlith spike: FINDING {message}");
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

fn create_window(layered: bool) -> AnyResult<HWND> {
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

    // No activation, no taskbar entry, always on top, as the rail has. The
    // composition window also carries no redirection bitmap: it has no pixels of
    // its own, only the composition visual.
    let mut extended = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    if layered {
        extended = extended | WS_EX_NOREDIRECTIONBITMAP;
    }

    let hwnd = unsafe {
        CreateWindowExW(
            extended,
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

/* ── Composition ──────────────────────────────────────────────────────────── */

/// Names the call that failed. A bare HRESULT says nothing about which step of a
/// composition setup went wrong, and the next run is always cheaper than a guess.
fn stage<T>(what: &str, result: Result<T, windows::core::Error>) -> AnyResult<T> {
    // `windows::core::Error`'s own Display already carries the HRESULT, so the
    // message only has to name the call.
    result.map_err(|error| format!("{what} failed: {error}").into())
}

/// Every interface the composition rests on, held until the photograph is
/// taken. Releasing the Direct2D or Direct3D device while the visual is on
/// screen is the kind of lifetime mistake that shows as a window that simply
/// never appears, and holding them costs a few handles.
struct Composed {
    _device: ID3D11Device,
    _dxgi: IDXGIDevice,
    _d2d: ID2D1Device,
    device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    _surface: IDCompositionSurface,
}

fn draw_rail(hwnd: HWND) -> AnyResult<Composed> {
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

        // DirectComposition hands out a Direct2D device context from BeginDraw
        // only when the composition device was built from a Direct2D device.
        // Built from the DXGI device it hands out a DXGI surface instead, and
        // asking for ID2D1DeviceContext fails with E_NOINTERFACE.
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

        Ok(Composed {
            _device: device,
            _dxgi: dxgi,
            _d2d: d2d,
            device: composition,
            _target: target,
            _visual: visual,
            _surface: surface,
        })
    }
}

/* ── Drawing ──────────────────────────────────────────────────────────────── */

/// The rail, drawn on any render target: a device context for composition, or a
/// device-context render target for a DIB. Both are render targets underneath, so
/// the same code draws the window and the photograph in CI.
fn draw(target: &ID2D1RenderTarget) -> AnyResult<()> {
    let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

    unsafe {
        // Clear to nothing so the desktop shows through the corners; the capsule
        // is then the only thing painted. A black clear would make the rounded
        // silhouette indistinguishable from a plain rectangle.
        let empty = rgba(0.0, 0.0, 0.0, 0.0);
        target.Clear(Some(&empty as *const D2D1_COLOR_F));

        let background = rgba(0.0, 0.0, 0.0, 1.0);
        let surface_brush: ID2D1Brush = target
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
        target.FillRoundedRectangle(&slab, &surface_brush);

        let track: ID2D1Brush = target
            .CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.14), None)?
            .cast()?;
        let ink: ID2D1Brush = target
            .CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?
            .cast()?;

        let style = text_format(&write)?;

        for (index, share) in READINGS.iter().enumerate() {
            let centre = Vector2::new(WIDTH as f32 / 2.0, FIRST_RING + (PITCH * index as f32));

            let ring = D2D1_ELLIPSE {
                point: centre,
                radiusX: RING_RADIUS,
                radiusY: RING_RADIUS,
            };
            target.DrawEllipse(&ring, &track, RING_STROKE, None);

            let load = target
                .CreateSolidColorBrush(&ramp(*share), None)?
                .cast()?;
            arc(target, &load, centre, *share)?;

            let label = format!("{}%", (share * 100.0).round() as i32);
            let units: Vec<u16> = label.encode_utf16().collect();
            let frame = D2D_RECT_F {
                left: 0.0,
                top: centre.y + PERCENT_BELOW - (PERCENT_SIZE / 2.0),
                right: WIDTH as f32,
                bottom: centre.y + PERCENT_BELOW + (PERCENT_SIZE / 2.0) + 4.0,
            };
            target.DrawText(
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

/// The load arc: a path geometry starting at 12 o'clock and running clockwise,
/// cut into pieces of at most a quarter turn so each is a small arc. This is the
/// geometry the product keeps; the first version drew short chords and the
/// antialiased seams read as hatching.
fn arc(
    target: &ID2D1RenderTarget,
    brush: &ID2D1Brush,
    centre: Vector2,
    share: f32,
) -> AnyResult<()> {
    let sweep = 360.0 * share.clamp(0.0, 1.0);
    if sweep <= 0.0 {
        return Ok(());
    }

    let factory: ID2D1Factory = unsafe { target.GetFactory()? };
    let path: ID2D1PathGeometry = unsafe { factory.CreatePathGeometry()? };
    let sink = unsafe { path.Open()? };

    unsafe {
        sink.BeginFigure(point_on(centre, -90.0), D2D1_FIGURE_BEGIN_HOLLOW);

        let mut angle = -90.0f32;
        let mut remaining = sweep;
        while remaining > 0.0 {
            let step = remaining.min(90.0);
            angle += step;
            let arc = D2D1_ARC_SEGMENT {
                point: point_on(centre, angle),
                size: D2D_SIZE_F {
                    width: RING_RADIUS,
                    height: RING_RADIUS,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            };
            sink.AddArc(&arc);
            remaining -= step;
        }

        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        target.DrawGeometry(&path, brush, RING_STROKE, None)?;
    }

    Ok(())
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

/* ── A drawing surface CI can photograph ──────────────────────────────────── */

/// A top-down 32-bit bitmap with a memory DC selected into it. Dropping it puts
/// the surface back the way it was, so no path has to remember to tidy up.
struct Dib {
    memory: HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    previous: HGDIOBJ,
    bits: *mut c_void,
}

impl Dib {
    fn new(width: i32, height: i32) -> AnyResult<Dib> {
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));

            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            // A negative height asks for rows top down, which is the order the
            // PNG encoder wants.
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;

            let mut bits: *mut c_void = std::ptr::null_mut();
            let created =
                CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            ReleaseDC(None, screen);

            let bitmap = created?;
            let previous = SelectObject(memory, HGDIOBJ(bitmap.0));

            Ok(Dib {
                memory,
                bitmap,
                previous,
                bits,
            })
        }
    }

    /// The bitmap as straight RGBA. A copy of the screen carries no alpha, so its
    /// byte is overwritten rather than trusted.
    fn rgba(&self, width: i32, height: i32, keep_alpha: bool) -> Vec<u8> {
        let pixels =
            unsafe { std::slice::from_raw_parts(self.bits as *const u8, (width * height * 4) as usize) };

        let mut out = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            out.push(pixel[2]);
            out.push(pixel[1]);
            out.push(pixel[0]);
            out.push(if keep_alpha { pixel[3] } else { 255 });
        }
        out
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memory, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.memory);
        }
    }
}

fn dc_properties() -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    }
}

/// Draws the rail into a memory DC through a Direct2D render target on the DIB.
fn render_into(memory: HDC) -> AnyResult<()> {
    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target: ID2D1DCRenderTarget = factory.CreateDCRenderTarget(&dc_properties())?;

        let bounds = RECT {
            left: 0,
            top: 0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        target.BindDC(memory, &bounds)?;

        target.BeginDraw();
        let drawn = draw(&target);
        let closed: Result<(), windows::core::Error> = target.EndDraw(None, None);
        drawn?;
        closed?;
    }

    Ok(())
}

/// The rail as drawn, with no window and no desktop in the way.
fn photograph_drawing(path: &str) -> AnyResult<Strip> {
    let dib = Dib::new(WIDTH, HEIGHT)?;
    render_into(dib.memory)?;

    let pixels = dib.rgba(WIDTH, HEIGHT, true);
    write_png(path, WIDTH as u32, HEIGHT as u32, &pixels)?;
    Ok(rail_strip(&pixels, WIDTH, HEIGHT))
}

/// The same drawing copied into a plain window, as the control.
fn present_gdi(hwnd: HWND) -> AnyResult<()> {
    let dib = Dib::new(WIDTH, HEIGHT)?;
    render_into(dib.memory)?;

    unsafe {
        let window = GetDC(Some(hwnd));
        let copied = BitBlt(window, 0, 0, WIDTH, HEIGHT, Some(dib.memory), 0, 0, SRCCOPY);
        ReleaseDC(Some(hwnd), window);
        copied?;
    }

    Ok(())
}

/* ── The photograph ───────────────────────────────────────────────────────── */

fn photograph_window(layered: bool, path: &str) -> AnyResult<Strip> {
    let hwnd = create_window(layered)?;

    // The composition has to exist before the window is shown, and be committed
    // again once it is: the window manager only has somewhere to put the visual
    // after that.
    let composition = if layered {
        Some(draw_rail(hwnd)?)
    } else {
        None
    };

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    pump_for(600);

    match &composition {
        Some(composition) => stage("Commit", unsafe { composition.device.Commit() })?,
        None => present_gdi(hwnd)?,
    }

    pump_for(600);
    unsafe { DwmFlush()? };
    pump_for(300);

    match unsafe { DwmIsCompositionEnabled() } {
        Ok(enabled) => println!(
            "norlith spike: desktop composition enabled: {}",
            enabled.as_bool()
        ),
        Err(error) => println!("norlith spike: desktop composition state failed: {error}"),
    }

    let mut bounds = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut bounds)? };
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    println!(
        "norlith spike: {} window {width}x{height} at {},{}",
        if layered { "composed" } else { "plain" },
        bounds.left,
        bounds.top
    );

    let strip = photograph_screen(bounds.left, bounds.top, width, height, path)?;

    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    Ok(strip)
}

fn photograph_screen(
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    path: &str,
) -> AnyResult<Strip> {
    let dib = Dib::new(width, height)?;

    unsafe {
        let screen = GetDC(None);
        // CAPTUREBLT is what makes the copy include layered and composed
        // windows. Without it the copy is the desktop underneath them.
        let copied = BitBlt(
            dib.memory,
            0,
            0,
            width,
            height,
            Some(screen),
            left,
            top,
            ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
        );
        ReleaseDC(None, screen);
        copied?;
    }

    let pixels = dib.rgba(width, height, false);
    write_png(path, width as u32, height as u32, &pixels)?;
    Ok(rail_strip(&pixels, width, height))
}

struct Strip {
    black_share: f32,
    coloured: usize,
}

impl Strip {
    /// The capsule is opaque black at its middle, and its rings put strong colour
    /// on the column. Both together are hard to get by accident: the desktop
    /// underneath had none of the colour, and the column only meets each arc at
    /// its top or bottom, so a count in the tens is already the rings.
    fn is_rail(&self) -> bool {
        self.black_share >= 0.6 && self.coloured >= 40
    }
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
