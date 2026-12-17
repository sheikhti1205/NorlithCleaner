//! The floating rail window: a hidden edge-activation window drawn through a
//! layered DirectComposition surface.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use norlith_core::rail::{
    Machine, Phase, PointerInput, RailLayout, RailPanel, RectF, FRAME_MS,
    NEAR_EDGE_DIP, POLL_FAR_MS, POLL_NEAR_MS,
};
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{
    HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext, ID2D1Factory,
    ID2D1RenderTarget,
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
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetDC, GetMonitorInfoW, GetPixel, MonitorFromPoint, ReleaseDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetAncestor, GetClassNameW,
    GetCursorPos, GetWindowRect, IsWindowVisible, KillTimer, PostMessageW, RegisterClassW, SetCursorPos, SetTimer, SetWindowPos,
    ShowWindow, WindowFromPoint,
    GA_ROOT, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_NCHITTEST, WM_RBUTTONDOWN, WM_SETTINGCHANGE,
    WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::rail_paint::{draw_scene, Scene};
use crate::sampler::Sampler;
use crate::state::{Page, Shell};
use crate::theme;
use crate::tray::WM_APP_TRAY_EXIT;
use crate::WM_APP_BRING_TO_FRONT;

const RAIL_CLASS: PCWSTR = w!("NorlithCleanerRailWindow");
const RAIL_TITLE: PCWSTR = w!("Norlith Cleaner Rail");
const TIMER_ID: usize = 1;
const CAPTURE_TIMER: usize = 2;
const CAPTURE_DELAY_MS: u32 = 2600;
const ENTRANCE_MS: u64 = 1400;
const SAMPLE_MS: u64 = 500;
const HTTRANSPARENT: isize = -1;
const HTCLIENT: isize = 1;

thread_local! {
    static RAIL: RefCell<Option<RailRuntime>> = const { RefCell::new(None) };
    static CAPTURE_FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}
static CLASS_READY: AtomicBool = AtomicBool::new(false);

/// Creates, updates or removes the rail in step with the saved setting.
pub fn apply_settings(main: HWND, shell: &Arc<Shell>) {
    let enabled = shell.current_settings().rail_enabled;
    let exists = RAIL.with(|state| state.borrow().is_some());
    if !enabled {
        if exists {
            shutdown();
        }
        return;
    }
    if !exists {
        match RailRuntime::create(main, Arc::clone(shell)) {
            Ok(runtime) => RAIL.with(|state| *state.borrow_mut() = Some(runtime)),
            Err(error) => eprintln!("Norlith Cleaner rail: {error}"),
        }
        return;
    }
    RAIL.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            runtime.refresh_layout();
            runtime.redraw_now();
        }
    });
}

/// Drives the real edge activation for CI: parks the pointer on the activator,
/// lets the rail open, photographs the composed screen into `folder` and then
/// closes the main window.
pub fn capture_after_activation(folder: &Path) {
    CAPTURE_FOLDER.with(|state| *state.borrow_mut() = Some(folder.to_path_buf()));
    RAIL.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let x = runtime.layout.activator.left + runtime.layout.activator.width / 2.0;
            let y = runtime.layout.activator.top + runtime.layout.activator.height / 2.0;
            unsafe {
                let _ = SetCursorPos(x as i32, y as i32);
                SetTimer(Some(runtime.hwnd), CAPTURE_TIMER, CAPTURE_DELAY_MS, None);
            }
        } else {
            eprintln!("Norlith Cleaner rail capture: the rail window is not running.");
        }
    });
}

/// Destroys the rail window and releases its composition resources.
pub fn shutdown() {
    RAIL.with(|state| {
        if let Some(runtime) = state.borrow_mut().take() {
            unsafe {
                let _ = KillTimer(Some(runtime.hwnd), TIMER_ID);
                let _ = DestroyWindow(runtime.hwnd);
            }
        }
    });
}

struct Composed {
    _device: ID3D11Device,
    _dxgi: IDXGIDevice,
    _d2d: ID2D1Device,
    composition: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    surface: IDCompositionSurface,
    width: u32,
    height: u32,
}

impl Composed {
    fn new(hwnd: HWND, width: u32, height: u32) -> Result<Composed, String> {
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
            if attempt.is_err() {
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
            }
            attempt.map_err(|error| format!("the graphics device failed: {error}"))?;
            let device = device.ok_or_else(|| "the graphics device was not created".to_string())?;
            let dxgi: IDXGIDevice = device
                .cast()
                .map_err(|error| format!("the DXGI device failed: {error}"))?;
            let d2d: ID2D1Device = D2D1CreateDevice(&dxgi, None)
                .map_err(|error| format!("the drawing device failed: {error}"))?;
            let composition: IDCompositionDevice = DCompositionCreateDevice2(&d2d)
                .map_err(|error| format!("the composition device failed: {error}"))?;
            let target = composition
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|error| format!("the rail composition target failed: {error}"))?;
            let visual = composition
                .CreateVisual()
                .map_err(|error| format!("the rail visual failed: {error}"))?;
            let surface = composition
                .CreateSurface(
                    width.max(1),
                    height.max(1),
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|error| format!("the rail surface failed: {error}"))?;
            visual
                .SetContent(&surface)
                .map_err(|error| format!("the rail surface could not be attached: {error}"))?;
            target
                .SetRoot(&visual)
                .map_err(|error| format!("the rail visual could not be attached: {error}"))?;
            composition
                .Commit()
                .map_err(|error| format!("the rail composition could not be committed: {error}"))?;
            Ok(Composed {
                _device: device,
                _dxgi: dxgi,
                _d2d: d2d,
                composition,
                _target: target,
                visual,
                surface,
                width: width.max(1),
                height: height.max(1),
            })
        }
    }

    /// The drawing factory that owns `d2d`, so objects created with it and the
    /// device context share one factory.
    fn factory(&self) -> Result<ID2D1Factory, String> {
        unsafe { self._d2d.GetFactory() }
            .map_err(|error| format!("the rail drawing factory failed: {error}"))
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return Ok(());
        }
        unsafe {
            let surface = self
                .composition
                .CreateSurface(
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|error| format!("the rail surface could not be resized: {error}"))?;
            self.visual
                .SetContent(&surface)
                .map_err(|error| format!("the resized rail surface could not be attached: {error}"))?;
            self.composition
                .Commit()
                .map_err(|error| format!("the rail resize could not be committed: {error}"))?;
            self.surface = surface;
            self.width = width;
            self.height = height;
        }
        Ok(())
    }

    fn draw(
        &self,
        factory: &ID2D1Factory,
        write: &IDWriteFactory,
        layout: &RailLayout,
        scene: &Scene,
    ) -> Result<(), String> {
        unsafe {
            let mut offset = POINT::default();
            let context: ID2D1DeviceContext = self
                .surface
                .BeginDraw(None, &mut offset)
                .map_err(|error| format!("the rail surface could not be opened: {error}"))?;
            let empty = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            context.Clear(Some(&empty as *const D2D1_COLOR_F));
            let target: &ID2D1RenderTarget = &context;
            let drawn = draw_scene(target, factory, write, layout, scene);
            let ended = self.surface.EndDraw();
            drawn.map_err(|error| format!("the rail could not be drawn: {error}"))?;
            ended.map_err(|error| format!("the rail surface could not be finished: {error}"))?;
            self.composition
                .Commit()
                .map_err(|error| format!("the rail frame could not be committed: {error}"))?;
        }
        Ok(())
    }
}

struct RailRuntime {
    hwnd: HWND,
    main: HWND,
    shell: Arc<Shell>,
    layout: RailLayout,
    work: RectF,
    dpi: f32,
    composed: Composed,
    factory: ID2D1Factory,
    write: IDWriteFactory,
    machine: Machine,
    panel: RailPanel,
    last_panel: RailPanel,
    last_phase: Phase,
    shown: bool,
    values: [f32; 4],
    sampler: Sampler,
    last_sample_ms: u64,
    started: Instant,
    timer_ms: u32,
    dirty: bool,
    reported_error: bool,
}

fn cursor_point() -> POINT {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    point
}

unsafe fn monitor_work(point: POINT) -> (RectF, f32) {
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        RectF::new(
            info.rcWork.left as f32,
            info.rcWork.top as f32,
            (info.rcWork.right - info.rcWork.left).max(1) as f32,
            (info.rcWork.bottom - info.rcWork.top).max(1) as f32,
        )
    } else {
        RectF::new(0.0, 0.0, 1280.0, 720.0)
    };
    let mut dx = 96u32;
    let mut dy = 96u32;
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
        dx = 96;
    }
    (work, dx.max(48) as f32)
}

fn over_taskbar(point: POINT) -> bool {
    unsafe {
        let hwnd = WindowFromPoint(point);
        if hwnd.0.is_null() {
            return false;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        let target = if root.0.is_null() { hwnd } else { root };
        let mut buffer = [0u16; 64];
        let length = GetClassNameW(target, &mut buffer).max(0) as usize;
        let class = String::from_utf16_lossy(&buffer[..length.min(buffer.len())]);
        class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd"
    }
}

fn fullscreen_suppressed() -> bool {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => {
            state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_BUSY
                || state == QUNS_PRESENTATION_MODE
        }
        Err(_) => false,
    }
}

fn left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

fn reduced_motion() -> bool {
    let mut enabled: i32 = 1;
    let query = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    query.is_ok() && enabled == 0
}

impl RailRuntime {
    fn create(main: HWND, shell: Arc<Shell>) -> Result<RailRuntime, String> {
        if !CLASS_READY.load(Ordering::SeqCst) {
            let module = unsafe { GetModuleHandleW(None) }
                .map_err(|error| format!("the rail module could not be loaded: {error}"))?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(rail_window_proc),
                hInstance: HINSTANCE(module.0),
                lpszClassName: RAIL_CLASS,
                ..Default::default()
            };
            if unsafe { RegisterClassW(&class) } == 0 {
                return Err("the rail window class could not be registered".to_string());
            }
            CLASS_READY.store(true, Ordering::SeqCst);
        }

        let settings = shell.current_settings();
        let point = cursor_point();
        let (work, dpi) = unsafe { monitor_work(point) };
        let layout = RailLayout::compute(work, dpi, settings.rail_size_dip, settings.rail_edge);
        let width = layout.window.width.max(1.0) as i32;
        let height = layout.window.height.max(1.0) as i32;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                RAIL_CLASS,
                RAIL_TITLE,
                WS_POPUP,
                layout.window.left as i32,
                layout.window.top as i32,
                width,
                height,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|error| format!("the rail window could not be created: {error}"))?;

        let composed = match Composed::new(hwnd, width as u32, height as u32) {
            Ok(composed) => composed,
            Err(error) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(error);
            }
        };
        let factory: ID2D1Factory = match composed.factory() {
            Ok(factory) => factory,
            Err(error) => {
                drop(composed);
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(error);
            }
        };
        let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
            .map_err(|error| format!("the rail text factory failed: {error}"))?;

        let mut sampler = Sampler::new();
        let values = sampler.sample();
        let mut runtime = RailRuntime {
            hwnd,
            main,
            shell,
            layout,
            work,
            dpi,
            composed,
            factory,
            write,
            machine: Machine::new(),
            panel: RailPanel::None,
            last_panel: RailPanel::None,
            last_phase: Phase::Hidden,
            shown: false,
            values,
            sampler,
            last_sample_ms: 0,
            started: Instant::now(),
            timer_ms: 0,
            dirty: true,
            reported_error: false,
        };
        unsafe {
            SetTimer(Some(hwnd), TIMER_ID, POLL_FAR_MS as u32, None);
        }
        runtime.timer_ms = POLL_FAR_MS as u32;
        runtime.redraw_now();
        Ok(runtime)
    }

    fn refresh_layout(&mut self) {
        let point = cursor_point();
        let (work, dpi) = unsafe { monitor_work(point) };
        if work.left != self.work.left
            || work.top != self.work.top
            || work.width != self.work.width
            || work.height != self.work.height
            || (dpi - self.dpi).abs() > 0.5
        {
            self.work = work;
            self.dpi = dpi;
            self.rebuild_layout();
        }
    }

    fn rebuild_layout(&mut self) {
        let settings = self.shell.current_settings();
        let next = RailLayout::compute(self.work, self.dpi, settings.rail_size_dip, settings.rail_edge);
        if next == self.layout {
            return;
        }
        self.layout = next;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                next.window.left as i32,
                next.window.top as i32,
                next.window.width.max(1.0) as i32,
                next.window.height.max(1.0) as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        if let Err(error) = self.composed.resize(
            next.window.width.max(1.0) as u32,
            next.window.height.max(1.0) as u32,
        ) {
            self.report(error);
        }
        self.dirty = true;
    }

    fn capture(&mut self) {
        let folder = CAPTURE_FOLDER.with(|state| state.borrow_mut().take());
        let Some(folder) = folder else {
            return;
        };
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        let mut line = format!("visible={visible}\n");
        if visible {
            // Commit, let DWM settle, then commit the settled frame again.
            self.dirty = true;
            self.redraw_now();
            unsafe {
                let _ = DwmFlush();
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
            self.redraw_now();
            unsafe {
                let _ = DwmFlush();
            }
            let mut rect = RECT::default();
            let got_rect = unsafe { GetWindowRect(self.hwnd, &mut rect).is_ok() };
            line.push_str(&format!(
                "phase: open={} closing={} hidden={} opened={:?} window-rect-ok={got_rect} rect=({},{},{},{})\n",
                self.machine.phase() == Phase::Open,
                self.machine.phase() == Phase::Closing,
                self.machine.phase() == Phase::Hidden,
                self.machine.opened_at_ms(),
                rect.left,
                rect.top,
                rect.right,
                rect.bottom
            ));
            let sx = (self.work.left + (self.layout.slab.left + 34.0) * self.layout.scale) as i32;
            let sy = (self.work.top + (self.layout.slab.top + 30.0) * self.layout.scale) as i32;
            let (pixel, top_class) = unsafe {
                let dc = GetDC(None);
                let pixel = GetPixel(dc, sx, sy);
                ReleaseDC(None, dc);
                let mut buffer = [0u16; 64];
                let at = WindowFromPoint(POINT { x: sx, y: sy });
                let top_class = if at.0.is_null() {
                    String::new()
                } else {
                    let length = GetClassNameW(at, &mut buffer).max(0) as usize;
                    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
                };
                (pixel, top_class)
            };
            line.push_str(&format!(
                "slab-probe=({sx},{sy}) pixel={:#08x} top-class={top_class}\n",
                pixel.0
            ));
            let area_left = (self.work.left + self.layout.slab.left * self.layout.scale) as i32;
            let area_top = (self.work.top + self.layout.slab.top * self.layout.scale) as i32;
            let area_width = (self.layout.slab.width * self.layout.scale).round().max(1.0) as i32;
            let area_height = (self.layout.slab.height * self.layout.scale).round().max(1.0) as i32;
            let (mut saturated, mut light) = (0i32, 0i32);
            unsafe {
                let dc = GetDC(None);
                for y in (area_top..area_top + area_height).step_by(2) {
                    for x in (area_left..area_left + area_width).step_by(2) {
                        let p = GetPixel(dc, x, y).0;
                        let (r, g, b) = (
                            (p & 0xff) as i32,
                            ((p >> 8) & 0xff) as i32,
                            ((p >> 16) & 0xff) as i32,
                        );
                        let high = r.max(g).max(b);
                        let low = r.min(g).min(b);
                        if high - low > 60 {
                            saturated += 1;
                        }
                        if r > 220 && g > 220 && b > 220 {
                            light += 1;
                        }
                    }
                }
                ReleaseDC(None, dc);
            }
            line.push_str(&format!(
                "slab-screen=({area_left},{area_top},{area_width},{area_height}) saturated={saturated} light={light}\n"
            ));
            // Diagnostic: three probe rectangles straight on the composition
            // surface. Identity magenta at the origin, green through a
            // translation, and cyan at the real slab coordinates through the
            // scene's own base matrix. Where each lands tells whether the window
            // presents, whether SetTransform applies, and whether the mapping is
            // at fault.
            let mut magic_offset = POINT::default();
            let magic_draw: windows::core::Result<ID2D1DeviceContext> =
                unsafe { self.composed.surface.BeginDraw(None, &mut magic_offset) };
            if let Ok(context) = magic_draw {
                let target: &ID2D1RenderTarget = &context;
                let fill = |left: f32, top: f32, right: f32, bottom: f32, color: D2D1_COLOR_F| {
                    if let Ok(brush) = unsafe { target.CreateSolidColorBrush(&color, None) } {
                        let area = D2D_RECT_F {
                            left,
                            top,
                            right,
                            bottom,
                        };
                        unsafe {
                            target.FillRectangle(&area, &brush);
                        }
                    }
                };
                let magenta = D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.0,
                    b: 1.0,
                    a: 1.0,
                };
                let green = D2D1_COLOR_F {
                    r: 0.0,
                    g: 1.0,
                    b: 0.0,
                    a: 1.0,
                };
                let cyan = D2D1_COLOR_F {
                    r: 0.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                };
                let identity = windows::Foundation::Numerics::Matrix3x2::identity();
                unsafe {
                    target.SetTransform(&identity);
                }
                fill(0.0, 0.0, 40.0, 40.0, magenta);
                let shifted = windows::Foundation::Numerics::Matrix3x2 {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    m31: 60.0,
                    m32: 80.0,
                };
                unsafe {
                    target.SetTransform(&shifted);
                }
                fill(0.0, 0.0, 20.0, 20.0, green);
                let base = windows::Foundation::Numerics::Matrix3x2 {
                    m11: self.layout.scale,
                    m12: 0.0,
                    m21: 0.0,
                    m22: self.layout.scale,
                    m31: self.layout.work.left - self.layout.window.left,
                    m32: self.layout.work.top - self.layout.window.top,
                };
                unsafe {
                    target.SetTransform(&base);
                }
                fill(
                    self.layout.slab.left,
                    self.layout.slab.top,
                    self.layout.slab.right(),
                    self.layout.slab.bottom(),
                    cyan,
                );
                let _ = unsafe { self.composed.surface.EndDraw() };
                let _ = unsafe { self.composed.composition.Commit() };
                unsafe {
                    let _ = DwmFlush();
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
                unsafe {
                    let _ = DwmFlush();
                }
            }
            let magic_x = rect.left + 10;
            let magic_y = rect.top + 10;
            let (magic_pixel, inside_class) = unsafe {
                let dc = GetDC(None);
                let pixel = GetPixel(dc, magic_x, magic_y);
                ReleaseDC(None, dc);
                let mut buffer = [0u16; 64];
                let at = WindowFromPoint(POINT { x: magic_x, y: magic_y });
                let class = if at.0.is_null() {
                    String::new()
                } else {
                    let length = GetClassNameW(at, &mut buffer).max(0) as usize;
                    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
                };
                (pixel, class)
            };
            let shifted_pixel = unsafe {
                let dc = GetDC(None);
                let pixel = GetPixel(dc, rect.left + 65, rect.top + 85);
                ReleaseDC(None, dc);
                pixel
            };
            let untransformed_pixel = unsafe {
                let dc = GetDC(None);
                let pixel = GetPixel(dc, rect.left + 5, rect.top + 5);
                ReleaseDC(None, dc);
                pixel
            };
            let (cyan_pixel, cyan_saturated) = unsafe {
                let dc = GetDC(None);
                let pixel = GetPixel(dc, sx, sy);
                let mut saturated = 0i32;
                for y in (area_top..area_top + area_height).step_by(2) {
                    for x in (area_left..area_left + area_width).step_by(2) {
                        let p = GetPixel(dc, x, y).0;
                        let (r, g, b) = (
                            (p & 0xff) as i32,
                            ((p >> 8) & 0xff) as i32,
                            ((p >> 16) & 0xff) as i32,
                        );
                        if r.max(g).max(b) - r.min(g).min(b) > 60 {
                            saturated += 1;
                        }
                    }
                }
                ReleaseDC(None, dc);
                (pixel, saturated)
            };
            line.push_str(&format!(
                "magic-probe=({magic_x},{magic_y}) pixel={:#08x} class={inside_class}\n",
                magic_pixel.0
            ));
            line.push_str(&format!(
                "shifted-probe=({},{}) pixel={:#08x}\n",
                rect.left + 65,
                rect.top + 85,
                shifted_pixel.0
            ));
            line.push_str(&format!(
                "untransformed-probe=({},{}) pixel={:#08x}\n",
                rect.left + 5,
                rect.top + 5,
                untransformed_pixel.0
            ));
            line.push_str(&format!(
                "cyan-probe=({sx},{sy}) pixel={:#08x} slab-saturated={cyan_saturated}\n",
                cyan_pixel.0
            ));
            let path = folder.join("rail-window.png");
            match crate::render::capture_screen(self.work, &path) {
                Ok((colours, bytes)) => line.push_str(&format!(
                    "rail-window=rail-window.png colours={colours} bytes={bytes}\n"
                )),
                Err(error) => {
                    eprintln!("Norlith Cleaner rail capture: {error}");
                    line.push_str(&format!("error={error}\n"));
                }
            }
        }
        let _ = std::fs::write(folder.join("rail-window.txt"), line);
        unsafe {
            let _ = PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn report(&mut self, error: String) {
        if !self.reported_error {
            self.reported_error = true;
            eprintln!("Norlith Cleaner rail: {error}");
        }
    }

    fn redraw_now(&mut self) {
        let now = self.started.elapsed().as_millis() as u64;
        self.values = self.sampler.sample();
        self.last_sample_ms = now;
        self.dirty = true;
        self.draw(now);
        self.dirty = false;
    }

    fn draw(&mut self, now: u64) {
        let settings = self.shell.current_settings();
        let light = theme::is_light(&settings);
        let elapsed = if reduced_motion() {
            u64::MAX
        } else {
            self.machine
                .opened_at_ms()
                .map(|opened| now.saturating_sub(opened))
                .unwrap_or(u64::MAX)
        };
        let scene = Scene {
            light,
            variant: settings.rail_variant,
            elapsed_ms: elapsed,
            panel: self.panel,
            values: self.values,
        };
        if let Err(error) = self.composed.draw(&self.factory, &self.write, &self.layout, &scene) {
            self.report(error);
        }
    }

    fn set_timer(&mut self, interval: u32) {
        if interval != self.timer_ms {
            self.timer_ms = interval;
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_ID, interval, None);
            }
        }
    }

    fn tick(&mut self) {
        let now = self.started.elapsed().as_millis() as u64;
        if now.saturating_sub(self.last_sample_ms) >= SAMPLE_MS {
            self.last_sample_ms = now;
            let sample = self.sampler.sample();
            if sample != self.values {
                self.values = sample;
                self.dirty = true;
            }
        }

        let point = cursor_point();
        let (work, dpi) = unsafe { monitor_work(point) };
        if work.left != self.work.left
            || work.top != self.work.top
            || work.width != self.work.width
            || work.height != self.work.height
            || (dpi - self.dpi).abs() > 0.5
        {
            self.work = work;
            self.dpi = dpi;
            self.rebuild_layout();
        }

        let (cx, cy) = (point.x as f32, point.y as f32);
        let (rx, ry) = self.layout.from_screen(cx, cy);
        let in_zone = self.layout.activator.contains(cx, cy);
        let over_taskbar = over_taskbar(point);
        let suppressed = fullscreen_suppressed();
        let button_down = left_button_down();

        let next_panel = if self.layout.in_slab(rx, ry) {
            self.layout
                .ring_at(rx, ry)
                .map(RailPanel::Card)
                .unwrap_or(RailPanel::None)
        } else if self.layout.in_music_disc(rx, ry) {
            RailPanel::Music
        } else if self.layout.in_settings_disc(rx, ry) {
            RailPanel::Sheet
        } else if !matches!(self.panel, RailPanel::None)
            && self.layout.keeps_open(rx, ry, self.panel)
        {
            self.panel
        } else {
            RailPanel::None
        };
        if next_panel != self.panel {
            self.panel = next_panel;
            self.dirty = true;
        }

        let keep_open = self.layout.keeps_open(rx, ry, self.panel) || in_zone;
        let input = PointerInput {
            in_zone,
            button_down,
            suppressed,
            over_taskbar,
            keep_open,
        };
        let phase = self.machine.tick(now, input);

        match phase {
            Phase::Hidden => {
                if self.shown {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    self.shown = false;
                }
            }
            Phase::Open | Phase::Closing => {
                if !self.shown {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                    self.shown = true;
                    self.dirty = true;
                }
            }
            Phase::Armed => {}
        }

        let opened = self
            .machine
            .opened_at_ms()
            .map(|at| now.saturating_sub(at));
        let animating = match phase {
            Phase::Open => opened.map_or(false, |ms| ms < ENTRANCE_MS),
            Phase::Closing => true,
            _ => false,
        };
        if self.dirty || animating || phase != self.last_phase || self.panel != self.last_panel {
            self.draw(now);
            self.dirty = false;
            self.last_panel = self.panel;
            self.last_phase = phase;
        }

        let near = in_zone || self.layout.distance_to_rail(rx, ry) <= NEAR_EDGE_DIP;
        let interval = match phase {
            Phase::Open => {
                if animating {
                    FRAME_MS as u32
                } else {
                    POLL_NEAR_MS as u32
                }
            }
            Phase::Closing => FRAME_MS as u32,
            Phase::Armed => POLL_NEAR_MS as u32,
            Phase::Hidden => {
                if near {
                    POLL_NEAR_MS as u32
                } else {
                    POLL_FAR_MS as u32
                }
            }
        };
        self.set_timer(interval);
    }

    fn hit_test(&self, x: i32, y: i32) -> isize {
        if !self.shown {
            return HTTRANSPARENT;
        }
        let (rx, ry) = self.layout.from_screen(x as f32, y as f32);
        let over_rail = self.layout.in_slab(rx, ry)
            || self.layout.in_music_disc(rx, ry)
            || self.layout.in_settings_disc(rx, ry);
        let over_panel = match self.panel {
            RailPanel::Card(ring) => self.layout.card_rect(ring).contains(rx, ry),
            RailPanel::Music => self.layout.music_rect().contains(rx, ry),
            RailPanel::Sheet => self.layout.sheet_rect().contains(rx, ry),
            RailPanel::None => false,
        };
        if over_rail || over_panel {
            HTCLIENT
        } else {
            HTTRANSPARENT
        }
    }

    fn pointer_down(&mut self, message: u32) {
        if !self.shown {
            return;
        }
        let point = cursor_point();
        let (rx, ry) = self.layout.from_screen(point.x as f32, point.y as f32);
        match message {
            WM_MBUTTONDOWN => {
                self.shell.start_cleanup();
                self.dirty = true;
            }
            WM_RBUTTONDOWN => {
                self.panel = if self.panel == RailPanel::Sheet {
                    RailPanel::None
                } else {
                    RailPanel::Sheet
                };
                self.dirty = true;
            }
            WM_LBUTTONDOWN => {
                if self.layout.in_slab(rx, ry) {
                    match self.layout.ring_at(rx, ry) {
                        Some(2) => {
                            self.shell.start_cleanup();
                        }
                        Some(ring) => {
                            self.panel = RailPanel::Card(ring);
                        }
                        None => {
                            self.panel = RailPanel::None;
                        }
                    }
                    self.dirty = true;
                } else if self.layout.in_music_disc(rx, ry) {
                    self.panel = if self.panel == RailPanel::Music {
                        RailPanel::None
                    } else {
                        RailPanel::Music
                    };
                    self.dirty = true;
                } else if self.layout.in_settings_disc(rx, ry) {
                    self.panel = if self.panel == RailPanel::Sheet {
                        RailPanel::None
                    } else {
                        RailPanel::Sheet
                    };
                    self.dirty = true;
                } else if self.panel == RailPanel::Sheet {
                    let area = self.layout.sheet_rect();
                    if area.contains(rx, ry) {
                        let row = ((ry - (area.top + 16.0)) / 46.0).floor() as i32;
                        match row {
                            0 | 1 => {
                                self.shell.navigate(Page::Settings);
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(self.main),
                                        WM_APP_BRING_TO_FRONT,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                            2 => unsafe {
                                let _ = PostMessageW(
                                    Some(self.main),
                                    WM_APP_TRAY_EXIT,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            },
                            _ => {}
                        }
                        self.dirty = true;
                    }
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn rail_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => {
            // Take the runtime out while it works so messages dispatched from
            // inside (ShowWindow sends WM_NCHITTEST) never see a live borrow.
            let taken = RAIL.with(|state| state.borrow_mut().take());
            if let Some(mut runtime) = taken {
                if runtime.hwnd == hwnd {
                    if wparam.0 == CAPTURE_TIMER {
                        unsafe {
                            let _ = KillTimer(Some(runtime.hwnd), CAPTURE_TIMER);
                        }
                        runtime.capture();
                    } else {
                        runtime.tick();
                    }
                }
                RAIL.with(|state| {
                    let mut slot = state.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(runtime);
                    }
                });
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let taken = RAIL.with(|state| state.borrow_mut().take());
            if let Some(mut runtime) = taken {
                if runtime.hwnd == hwnd {
                    runtime.refresh_layout();
                    runtime.redraw_now();
                }
                RAIL.with(|state| {
                    let mut slot = state.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(runtime);
                    }
                });
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let taken = RAIL.with(|state| state.borrow_mut().take());
            let result = if let Some(runtime) = taken {
                let result = if runtime.hwnd == hwnd {
                    runtime.hit_test(x, y)
                } else {
                    HTTRANSPARENT
                };
                RAIL.with(|state| {
                    let mut slot = state.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(runtime);
                    }
                });
                result
            } else {
                HTTRANSPARENT
            };
            LRESULT(result)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let taken = RAIL.with(|state| state.borrow_mut().take());
            if let Some(mut runtime) = taken {
                if runtime.hwnd == hwnd {
                    runtime.pointer_down(message);
                }
                RAIL.with(|state| {
                    let mut slot = state.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(runtime);
                    }
                });
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
