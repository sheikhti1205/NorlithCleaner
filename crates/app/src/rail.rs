//! The floating rail window: a hidden edge-activation window drawn through a
//! layered DirectComposition surface.

use std::cell::RefCell;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use norlith_core::rail::{
    Machine, Phase, PointerInput, RailLayout, RailMetric, RailPanel, RailTiming, RailVariant,
    RailVisualStyle, RectF, DISC_DIAMETER_DIP, DISC_GAP_SLAB_DIP, FRAME_MS, NEAR_EDGE_DIP,
    POLL_FAR_MS, POLL_NEAR_MS, RING_COUNT, SLAB_HEIGHT_DIP, STACK_HEIGHT_DIP,
};
use norlith_core::settings::{AppTheme, CleanerSettings, RailAccent, RailEdge, RailTheme};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext, ID2D1Factory, ID2D1RenderTarget,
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
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetAncestor, GetClassNameW, GetCursorPos,
    GetWindowRect, IsWindowVisible, KillTimer, PostMessageW, RegisterClassW, SetCursorPos,
    SetTimer, SetWindowPos, ShowWindow, WindowFromPoint, GA_ROOT, SWP_NOACTIVATE, SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONDOWN, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::host::{WM_APP_BRING_TO_FRONT, WM_APP_OPEN_RAIL_CONTROLS};
use crate::media::{Media, MediaInfo};
use crate::rail_paint::{draw_scene, CardMetric, Scene, TREND_POINTS};
use crate::sampler::{Readings, Sampler};
use crate::state::{Page, Shell};
use crate::theme;
use crate::tray::WM_APP_TRAY_EXIT;

/// The rail's window class, title and whether it may send media transport commands.
///
/// The product keeps its existing strings and transport; the diagnostic uses its
/// own strings and only ever reads the media preview.
#[derive(Clone, Copy)]
pub struct RailIdentity {
    pub class: PCWSTR,
    pub title: PCWSTR,
    pub allow_media_transport: bool,
}

const TIMER_ID: usize = 1;
const CAPTURE_DELAY_MS: u64 = 2600;
const CAPTURE_TRACE_FILE: &str = "rail-window-timing.txt";
const CAPTURE_TRACE_MAX_LINES: usize = 256;
const ENTRANCE_MS: u64 = 1400;

const HTTRANSPARENT: isize = -1;
const HTCLIENT: isize = 1;

thread_local! {
    static RAIL: RefCell<Option<RailRuntime>> = const { RefCell::new(None) };
}
static CLASS_READY: AtomicBool = AtomicBool::new(false);
static PROCESS_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// Keeps the display on while the CI photograph is prepared. A display that
/// sleeps stops desktop composition, which stalls the capture.
pub fn keep_display_awake(enable: bool) {
    let flags = if enable {
        ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        let _ = SetThreadExecutionState(flags);
    }
}

/// Marks when `main` began, so the rail photograph can report its own timings.
pub fn mark_process_start() {
    let _ = PROCESS_START.set(Instant::now());
}

/// Creates, updates or removes the rail in step with the saved setting.
pub fn apply_settings(main: HWND, shell: &Arc<Shell>, identity: RailIdentity) {
    let enabled = shell.current_settings().rail_enabled;
    let exists = RAIL.with(|state| state.borrow().is_some());
    if !enabled {
        if exists {
            shutdown();
        }
        return;
    }
    if !exists {
        match RailRuntime::create(main, Arc::clone(shell), identity) {
            Ok(runtime) => RAIL.with(|state| *state.borrow_mut() = Some(runtime)),
            Err(error) => eprintln!("Norlith Cleaner rail: {error}"),
        }
        return;
    }
    RAIL.with(|state| {
        // Take the runtime out while layout/redraw dispatch window messages so
        // a reentrant WM_NCHITTEST or settings message cannot borrow the state
        // again while this call still owns it.
        let taken = state.borrow_mut().take();
        if let Some(mut runtime) = taken {
            runtime.refresh_layout();
            runtime.redraw_now();
            let mut slot = state.borrow_mut();
            if slot.is_none() {
                *slot = Some(runtime);
            }
        }
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SettingsKey {
    rail_size_dip: u32,
    rail_position_percent: u8,
    rail_edge: RailEdge,
    rail_variant: RailVariant,
    rail_visual_style: RailVisualStyle,
    resolved_theme: AppTheme,
    rail_items: Vec<RailMetric>,
    rail_music_autohide: bool,
    rail_theme: RailTheme,
    rail_gradient_rings: bool,
    rail_metric_accents: [RailAccent; RailMetric::COUNT],
    rail_music_accent: RailAccent,
    rail_settings_accent: RailAccent,
}

fn settings_key(settings: &CleanerSettings) -> SettingsKey {
    SettingsKey {
        rail_size_dip: settings.rail_size_dip,
        rail_position_percent: settings.rail_position_percent,
        rail_edge: settings.rail_edge,
        rail_variant: settings.rail_variant,
        rail_visual_style: settings.rail_visual_style,
        resolved_theme: theme::resolved_theme(settings, theme::system_is_light()),
        rail_items: settings.rail_items.clone(),
        rail_music_autohide: settings.rail_music_autohide,
        rail_theme: settings.rail_theme,
        rail_gradient_rings: settings.rail_gradient_rings,
        rail_metric_accents: settings.rail_metric_accents,
        rail_music_accent: settings.rail_music_accent,
        rail_settings_accent: settings.rail_settings_accent,
    }
}

pub(crate) fn music_disc_visible(settings: &CleanerSettings, media: &MediaInfo) -> bool {
    !settings.rail_music_autohide || media.has_rail_media()
}

/// Drives the real edge activation for CI: parks the pointer on the activator,
/// lets the rail open, photographs the composed screen into `folder` and then
/// closes the main window.
pub fn capture_after_activation(folder: &Path) {
    RAIL.with(|state| {
        if let Some(runtime) = state.borrow_mut().as_mut() {
            let x = runtime.layout.activator.left + runtime.layout.activator.width / 2.0;
            let y = runtime.layout.activator.top + runtime.layout.activator.height / 2.0;
            unsafe {
                let _ = SetCursorPos(x as i32, y as i32);
            }
            let trace_path = folder.join(CAPTURE_TRACE_FILE);
            let trace = match TimingTrace::create(&trace_path) {
                Ok(trace) => Some(trace),
                Err(error) => {
                    eprintln!(
                        "Norlith Cleaner rail capture timing: {} could not be created: {error}; this capture has no timing trace",
                        trace_path.display()
                    );
                    None
                }
            };
            let mut capture = Capture {
                folder: folder.to_path_buf(),
                armed: Instant::now(),
                due: Instant::now() + Duration::from_millis(CAPTURE_DELAY_MS),
                stage: 0,
                drawn_at: None,
                attempts: 0,
                traced_due: None,
                trace,
            };
            capture.mark(&format!("capture armed delay={CAPTURE_DELAY_MS}ms"));
            runtime.capture = Some(capture);
        } else {
            eprintln!("Norlith Cleaner rail capture: the rail window is not running.");
        }
    });
}

/// Destroys the rail window and releases its composition resources.
pub fn shutdown() {
    RAIL.with(|state| {
        if let Some(runtime) = state.borrow_mut().take() {
            runtime.shell.set_music_playing(false);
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
    driver: &'static str,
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
            let mut driver = "hardware";
            if attempt.is_err() {
                driver = "warp";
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
                driver,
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
            self.visual.SetContent(&surface).map_err(|error| {
                format!("the resized rail surface could not be attached: {error}")
            })?;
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
    identity: RailIdentity,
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
    readings: Readings,
    media: Media,
    sampler: Sampler,
    last_sample_ms: u64,
    started: Instant,
    timer_ms: u32,
    dirty: bool,
    reported_error: bool,
    last_draw: String,
    capture: Option<Capture>,
    resize_probe: Option<String>,
    resize_state: Option<ResizeProbeState>,
    dragging_rail: bool,
    drag_grab_offset: f32,
    drag_percent: u8,
    scroll_offset: usize,
    scroll_anim_started: Option<Instant>,
    sheet_hover: Option<usize>,
    trends: [[f32; TREND_POINTS]; 6],
    settings_key: SettingsKey,
}

struct ResizeProbeState {
    original: u32,
    alternate: u32,
    before_visible: bool,
    before_rect_ok: bool,
    before_width: i32,
    before_layout_width: f32,
    before_scale: f32,
    after_visible: bool,
    after_rect_ok: bool,
    after_width: i32,
    after_layout_width: f32,
    after_scale: f32,
}

struct Capture {
    folder: PathBuf,
    armed: Instant,
    due: Instant,
    stage: u8,
    drawn_at: Option<Instant>,
    attempts: u8,
    traced_due: Option<Instant>,
    trace: Option<TimingTrace>,
}

impl Capture {
    /// One line per boundary, stamped on the capture's `armed` clock.
    fn mark(&mut self, marker: &str) {
        let elapsed = self.armed.elapsed().as_millis();
        let stage = self.stage;
        let attempts = self.attempts;
        if let Some(trace) = self.trace.as_mut() {
            trace.write(&format!(
                "armed+{elapsed}ms stage={stage} attempts={attempts} {marker}"
            ));
        }
    }
}

/// Append-only CI capture trace. Each line is written and flushed as it
/// happens, so a host timeout still leaves the last marker on disk.
struct TimingTrace {
    file: std::fs::File,
    lines: usize,
    capped: bool,
    failed: bool,
}

impl TimingTrace {
    fn create(path: &Path) -> std::io::Result<TimingTrace> {
        use std::io::Write;
        let mut file = std::fs::File::create(path)?;
        writeln!(
            &mut file,
            "# rail capture timing: elapsed is ms since capture armed on one clock; lines are flushed as written"
        )?;
        file.flush()?;
        Ok(TimingTrace {
            file,
            lines: 0,
            capped: false,
            failed: false,
        })
    }

    fn write(&mut self, line: &str) {
        use std::io::Write;
        if self.failed || self.capped {
            return;
        }
        if self.lines >= CAPTURE_TRACE_MAX_LINES {
            self.capped = true;
            if let Err(error) = writeln!(
                &mut self.file,
                "# trace cap reached at {CAPTURE_TRACE_MAX_LINES} markers; later markers suppressed"
            )
            .and_then(|()| self.file.flush())
            {
                self.failed = true;
                eprintln!("Norlith Cleaner rail capture timing: {error}");
            }
            return;
        }
        if let Err(error) = writeln!(&mut self.file, "{line}").and_then(|()| self.file.flush()) {
            self.failed = true;
            eprintln!("Norlith Cleaner rail capture timing: {error}");
        } else {
            self.lines += 1;
        }
    }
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

pub(crate) fn fullscreen_suppressed() -> bool {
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

impl RailRuntime {
    fn create(
        main: HWND,
        shell: Arc<Shell>,
        identity: RailIdentity,
    ) -> Result<RailRuntime, String> {
        if !CLASS_READY.load(Ordering::SeqCst) {
            let module = unsafe { GetModuleHandleW(None) }
                .map_err(|error| format!("the rail module could not be loaded: {error}"))?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(rail_window_proc),
                hInstance: HINSTANCE(module.0),
                lpszClassName: identity.class,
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
        let mut media = Media::new();
        let _ = media.refresh();
        shell.set_music_playing(media.info().has_rail_media());
        let layout = RailLayout::compute_at_with_music(
            work,
            dpi,
            settings.rail_size_dip,
            settings.rail_edge,
            settings.rail_position_percent,
            music_disc_visible(&settings, media.info()),
        );
        let width = layout.window.width.max(1.0) as i32;
        let height = layout.window.height.max(1.0) as i32;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                identity.class,
                identity.title,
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
        let readings = sampler.sample();
        let mut runtime = RailRuntime {
            hwnd,
            main,
            shell,
            identity,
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
            readings,
            media,
            sampler,
            last_sample_ms: 0,
            started: Instant::now(),
            timer_ms: 0,
            dirty: true,
            reported_error: false,
            last_draw: "none".to_string(),
            capture: None,
            resize_probe: None,
            resize_state: None,
            dragging_rail: false,
            drag_grab_offset: 0.0,
            drag_percent: settings.rail_position_percent,
            scroll_offset: 0,
            scroll_anim_started: None,
            sheet_hover: None,
            trends: [[f32::NAN; TREND_POINTS]; 6],
            settings_key: settings_key(&settings),
        };
        unsafe {
            SetTimer(Some(hwnd), TIMER_ID, POLL_FAR_MS as u32, None);
        }
        runtime.timer_ms = POLL_FAR_MS as u32;
        runtime.redraw_now();
        Ok(runtime)
    }

    fn sync_settings(&mut self) {
        let settings = self.shell.current_settings();
        let key = settings_key(&settings);
        if key == self.settings_key {
            return;
        }
        let layout_changed = key.rail_size_dip != self.settings_key.rail_size_dip
            || key.rail_position_percent != self.settings_key.rail_position_percent
            || key.rail_edge != self.settings_key.rail_edge
            || key.rail_music_autohide != self.settings_key.rail_music_autohide;
        let items_changed = key.rail_items != self.settings_key.rail_items;
        self.settings_key = key;
        if items_changed {
            let limit = settings.rail_items.len().saturating_sub(RING_COUNT);
            if self.scroll_offset > limit {
                self.scroll_offset = limit;
            }
            if matches!(self.panel, RailPanel::Card(_)) {
                self.panel = RailPanel::None;
            }
        }
        if layout_changed {
            self.rebuild_layout();
        }
        self.dirty = true;
    }

    fn scroll_limit(settings: &CleanerSettings) -> usize {
        settings.rail_items.len().saturating_sub(RING_COUNT)
    }

    fn effective_scroll(&self, settings: &CleanerSettings) -> usize {
        self.scroll_offset.min(Self::scroll_limit(settings))
    }

    fn visible_metric(&self, settings: &CleanerSettings, slot: usize) -> Option<RailMetric> {
        if slot >= RING_COUNT {
            return None;
        }
        let index = self.effective_scroll(settings) + slot;
        settings.rail_items.get(index).copied()
    }

    fn scroll_by(&mut self, delta: i32) {
        let settings = self.shell.current_settings();
        let limit = Self::scroll_limit(&settings);
        if limit == 0 {
            return;
        }
        let current = self.effective_scroll(&settings);
        let next = (current as i32 + delta).clamp(0, limit as i32) as usize;
        if next == current {
            return;
        }
        self.scroll_offset = next;
        if matches!(self.panel, RailPanel::Card(_)) {
            self.panel = RailPanel::None;
        }
        self.scroll_anim_started = Some(Instant::now());
        self.dirty = true;
    }

    fn record_trends(&mut self, readings: &Readings) {
        for (index, value) in readings.values.iter().enumerate() {
            let entry = &mut self.trends[index.min(5)];
            entry.rotate_left(1);
            entry[TREND_POINTS - 1] = value.unwrap_or(f32::NAN);
        }
    }

    fn refresh_layout(&mut self) {
        self.sync_settings();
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
        let next = RailLayout::compute_at_with_music(
            self.work,
            self.dpi,
            settings.rail_size_dip,
            settings.rail_edge,
            settings.rail_position_percent,
            music_disc_visible(&settings, self.media.info()),
        );
        if next == self.layout {
            return;
        }
        self.panel = RailPanel::None;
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

    fn slab_screen_rect(&self) -> (i32, i32, i32, i32) {
        let left = (self.work.left + self.layout.slab.left * self.layout.scale) as i32;
        let top = (self.work.top + self.layout.slab.top * self.layout.scale) as i32;
        let width = (self.layout.slab.width * self.layout.scale)
            .round()
            .max(1.0) as i32;
        let height = (self.layout.slab.height * self.layout.scale)
            .round()
            .max(1.0) as i32;
        (left, top, width, height)
    }

    /// Reads the slab's screen pixels: the probe colour, and counts of
    /// saturated (ring colour) and near-white (text or light slab) samples.
    fn screen_slab(&self) -> Result<(u32, i32, i32), String> {
        let (area_left, area_top, area_width, area_height) = self.slab_screen_rect();
        let sx = (self.work.left + (self.layout.slab.left + 34.0) * self.layout.scale) as i32;
        let sy = (self.work.top + (self.layout.slab.top + 30.0) * self.layout.scale) as i32;
        let mut dib = crate::render::Dib::new(area_width, area_height)?;
        dib.copy_from_screen(area_left, area_top)?;
        let pixels = dib.pixels();
        let probe_x = sx - area_left;
        let probe_y = sy - area_top;
        if probe_x < 0 || probe_y < 0 || probe_x >= area_width || probe_y >= area_height {
            return Err(format!(
                "the rail slab probe ({sx},{sy}) is outside the copied slab ({area_left},{area_top},{area_width},{area_height})"
            ));
        }
        let probe = ((probe_y as usize) * (area_width as usize) + (probe_x as usize)) * 4;
        let pixel = (pixels[probe + 2] as u32)
            | ((pixels[probe + 1] as u32) << 8)
            | ((pixels[probe] as u32) << 16);
        let (mut saturated, mut light) = (0i32, 0i32);
        for y in (0..area_height).step_by(2) {
            for x in (0..area_width).step_by(2) {
                let offset = ((y as usize) * (area_width as usize) + (x as usize)) * 4;
                let (b, g, r) = (
                    pixels[offset] as i32,
                    pixels[offset + 1] as i32,
                    pixels[offset + 2] as i32,
                );
                if r.max(g).max(b) - r.min(g).min(b) > 60 {
                    saturated += 1;
                }
                if r > 220 && g > 220 && b > 220 {
                    light += 1;
                }
            }
        }
        Ok((pixel, saturated, light))
    }

    /// Whether the slab is showing on screen: a light slab fills the area with
    /// near-white samples; a dark slab and its coloured rings bring saturated
    /// samples. Plain desktop underneath has neither in these numbers.
    fn rail_on_screen(&self) -> Result<bool, String> {
        let (_, saturated, light) = self.screen_slab()?;
        Ok(light > 500 || saturated > 10)
    }

    fn photograph(&self, capture: &mut Capture) {
        let folder = capture.folder.clone();
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        capture.mark(&format!("photograph visible={visible}"));
        let mut line = format!("visible={visible}\n");
        if visible {
            let process_ms = PROCESS_START
                .get()
                .map(|start| start.elapsed().as_millis())
                .unwrap_or(0);
            let runtime_ms = self.started.elapsed().as_millis();
            let armed_ms = capture.armed.elapsed().as_millis();
            let drawn_ago_ms = capture
                .drawn_at
                .map(|at| at.elapsed().as_millis())
                .unwrap_or(0);
            line.push_str(&format!(
                "elapsed: process={process_ms}ms runtime={runtime_ms}ms armed-ago={armed_ms}ms drawn-ago={drawn_ago_ms}ms opened-at={:?}ms\n",
                self.machine.opened_at_ms()
            ));
            let mut rect = RECT::default();
            let got_rect = unsafe { GetWindowRect(self.hwnd, &mut rect).is_ok() };
            line.push_str(&format!(
                "phase: open={} closing={} hidden={} window-rect-ok={got_rect} rect=({},{},{},{})\n",
                self.machine.phase() == Phase::Open,
                self.machine.phase() == Phase::Closing,
                self.machine.phase() == Phase::Hidden,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom
            ));
            line.push_str(&format!("last-draw={}\n", self.last_draw));
            line.push_str(&format!("driver={}\n", self.composed.driver));
            if let Some(probe) = &self.resize_probe {
                line.push_str(probe);
                line.push('\n');
            }
            let (area_left, area_top, area_width, area_height) = self.slab_screen_rect();
            let sx = (self.work.left + (self.layout.slab.left + 34.0) * self.layout.scale) as i32;
            let sy = (self.work.top + (self.layout.slab.top + 30.0) * self.layout.scale) as i32;
            capture.mark("photograph screen_slab begin");
            match self.screen_slab() {
                Ok((pixel, saturated, light)) => {
                    capture.mark(&format!(
                        "photograph screen_slab end saturated={saturated} light={light}"
                    ));
                    line.push_str(&format!("slab-probe=({sx},{sy}) pixel={pixel:#08x}\n"));
                    line.push_str(&format!(
                        "slab-screen=({area_left},{area_top},{area_width},{area_height}) saturated={saturated} light={light}\n"
                    ));
                }
                Err(error) => {
                    capture.mark("photograph screen_slab end ok=false");
                    eprintln!("Norlith Cleaner rail capture: {error}");
                    line.push_str(&format!("error={error}\n"));
                }
            }
            let path = folder.join("rail-window.png");
            capture.mark("photograph capture_screen begin");
            let captured = crate::render::capture_screen(self.work, &path);
            capture.mark(&format!(
                "photograph capture_screen end ok={}",
                captured.is_ok()
            ));
            match captured {
                Ok((colours, bytes)) => line.push_str(&format!(
                    "rail-window=rail-window.png colours={colours} bytes={bytes}\n"
                )),
                Err(error) => {
                    eprintln!("Norlith Cleaner rail capture: {error}");
                    line.push_str(&format!("error={error}\n"));
                }
            }
        }
        capture.mark("rail-window.txt write begin");
        let written = std::fs::write(folder.join("rail-window.txt"), line);
        capture.mark(&format!("rail-window.txt write end ok={}", written.is_ok()));
    }
    fn report(&mut self, error: String) {
        if !self.reported_error {
            self.reported_error = true;
            eprintln!("Norlith Cleaner rail: {error}");
        }
    }

    /// Writes a timing marker only while a CI capture is armed.
    fn mark_capture(&mut self, marker: &str) {
        if let Some(capture) = self.capture.as_mut() {
            capture.mark(marker);
        }
    }

    /// Records the first timer tick at or after the capture due time, before
    /// the tick does any potentially blocking work.
    fn trace_due_tick(&mut self) {
        let due = match self.capture.as_ref() {
            Some(capture) => capture.due,
            None => return,
        };
        let now = Instant::now();
        if now < due {
            return;
        }
        let late = now.duration_since(due).as_millis();
        let timer_ms = self.timer_ms;
        if let Some(capture) = self.capture.as_mut() {
            if capture.traced_due == Some(due) {
                return;
            }
            capture.traced_due = Some(due);
            capture.mark(&format!(
                "tick enter at/after due late={late}ms timer={timer_ms}ms"
            ));
        }
    }

    /// Captures the rail window's visible flag, rect validity, physical width
    /// and layout width for the resize probe.
    fn resize_snapshot(&self) -> (bool, bool, i32, f32, f32) {
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        let mut rect = RECT::default();
        let rect_ok = unsafe { GetWindowRect(self.hwnd, &mut rect).is_ok() };
        let width = rect.right - rect.left;
        (
            visible,
            rect_ok,
            width,
            self.layout.window.width,
            self.layout.scale,
        )
    }

    /// Records the current rail geometry and requests an alternate size through
    /// the real Settings path. The posted settings message is handled by the
    /// main loop after this timer tick returns the runtime to the rail cell.
    fn begin_live_resize_probe(&mut self) {
        use norlith_core::settings::{RAIL_SIZE_MAX_DIP, RAIL_SIZE_MIN_DIP};

        let original = self.shell.current_settings().rail_size_dip;
        let alternate = if original == RAIL_SIZE_MIN_DIP {
            RAIL_SIZE_MAX_DIP
        } else {
            RAIL_SIZE_MIN_DIP
        };
        let (visible, rect_ok, width, layout_width, scale) = self.resize_snapshot();
        self.resize_state = Some(ResizeProbeState {
            original,
            alternate,
            before_visible: visible,
            before_rect_ok: rect_ok,
            before_width: width,
            before_layout_width: layout_width,
            before_scale: scale,
            after_visible: false,
            after_rect_ok: false,
            after_width: 0,
            after_layout_width: 0.0,
            after_scale: 0.0,
        });
        self.shell.set_rail_size(alternate);
    }

    /// Records geometry after the alternate size has been applied and requests
    /// the original size through the same asynchronous path.
    fn finish_live_resize_after(&mut self) {
        let (visible, rect_ok, width, layout_width, scale) = self.resize_snapshot();
        let original = if let Some(state) = self.resize_state.as_mut() {
            state.after_visible = visible;
            state.after_rect_ok = rect_ok;
            state.after_width = width;
            state.after_layout_width = layout_width;
            state.after_scale = scale;
            Some(state.original)
        } else {
            None
        };
        if let Some(original) = original {
            self.shell.set_rail_size(original);
        }
    }

    /// Records the final restored geometry and composes the report line.
    fn complete_live_resize_probe(&mut self) {
        let Some(state) = self.resize_state.take() else {
            return;
        };
        let (visible_restored, rect_ok_restored, width_restored, layout_restored, scale_restored) =
            self.resize_snapshot();
        let changed = (state.after_scale - state.before_scale).abs() > 0.0001;
        let restored = (layout_restored - state.before_layout_width).abs() <= 0.01
            && width_restored == state.before_width
            && (scale_restored - state.before_scale).abs() <= 0.0001;
        self.resize_probe = Some(format!(
            "live-resize: original={} alternate={} visible={}/{}/{} rect-ok={}/{}/{} width-changed={} width-restored={} draw={}",
            state.original,
            state.alternate,
            state.before_visible,
            state.after_visible,
            visible_restored,
            state.before_rect_ok,
            state.after_rect_ok,
            rect_ok_restored,
            changed,
            restored,
            self.last_draw
        ));
    }

    /// Moves the rail vertically while the drag grip is held, clamped to the
    /// available travel above the taskbar. Persisted when the button is released.
    fn update_rail_drag(&mut self, point: POINT) {
        let settings = self.shell.current_settings();
        let scale = self.layout.scale.max(0.01);
        let pointer_y = (point.y as f32 - self.work.top) / scale;
        let desired_top = pointer_y - self.drag_grab_offset;
        let music_visible = music_disc_visible(&settings, self.media.info());
        let stack_height = if music_visible {
            STACK_HEIGHT_DIP
        } else {
            SLAB_HEIGHT_DIP + DISC_GAP_SLAB_DIP + DISC_DIAMETER_DIP
        };
        let fit = self.layout.work_height_rail - stack_height;
        let percent = if fit > 0.0 {
            (((desired_top / fit) * 100.0).round() as i32).clamp(0, 100) as u8
        } else {
            settings.rail_position_percent
        };
        if percent == self.drag_percent {
            return;
        }
        self.drag_percent = percent;
        let next = RailLayout::compute_at_with_music(
            self.work,
            self.dpi,
            settings.rail_size_dip,
            settings.rail_edge,
            percent,
            music_visible,
        );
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

    fn redraw_now(&mut self) {
        self.mark_capture("redraw_now begin");
        let now = self.started.elapsed().as_millis() as u64;
        self.mark_capture("redraw_now sampler begin");
        let sample = self.sampler.sample();
        self.record_trends(&sample);
        self.readings = sample;
        self.mark_capture("redraw_now sampler end");
        self.last_sample_ms = now;
        self.dirty = true;
        self.mark_capture("redraw_now draw begin");
        self.draw(now);
        self.mark_capture("redraw_now draw end");
        self.dirty = false;
        self.mark_capture("redraw_now end");
    }

    fn draw(&mut self, now: u64) {
        let settings = self.shell.current_settings();
        let system_light = theme::system_is_light();
        let resolved = theme::resolved_theme(&settings, system_light);
        let elapsed = if crate::ui::motion::system_reduced_motion() {
            u64::MAX
        } else {
            self.machine
                .opened_at_ms()
                .map(|opened| now.saturating_sub(opened))
                .unwrap_or(u64::MAX)
        };
        let visible_slots = settings.rail_items.len().min(RING_COUNT);
        let scroll_offset = self.effective_scroll(&settings);
        let mut values = [None; RING_COUNT];
        let mut cards: [CardMetric; RING_COUNT] =
            std::array::from_fn(|_| self.readings.cards[0].clone());
        let mut items = [RailMetric::Cpu; RING_COUNT];
        let mut trends = [[0.0_f32; TREND_POINTS]; RING_COUNT];
        for slot in 0..visible_slots {
            let metric = settings.rail_items[scroll_offset + slot];
            let index = metric.index();
            items[slot] = metric;
            values[slot] = self.readings.values[index];
            cards[slot] = self.readings.cards[index].clone();
            trends[slot] = self.trends[index];
        }
        let scroll_progress = self
            .scroll_anim_started
            .map(|started| (started.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let scene = Scene {
            theme: resolved,
            look: crate::rail_paint::RailLook::from_settings(&settings),
            variant: settings.rail_variant,
            elapsed_ms: elapsed,
            panel: self.panel,
            style: settings.rail_visual_style,
            values,
            cards,
            items,
            trends,
            visible_slots,
            item_count: settings.rail_items.len(),
            scroll_offset,
            scroll_progress,
            sheet_hover: self.sheet_hover,
            music: self.media.info().clone(),
        };
        match self
            .composed
            .draw(&self.factory, &self.write, &self.layout, &scene)
        {
            Ok(()) => self.last_draw = "ok".to_string(),
            Err(error) => {
                self.last_draw = error.clone();
                self.report(error);
            }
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
        self.sync_settings();
        self.trace_due_tick();
        let now = self.started.elapsed().as_millis() as u64;
        let sample_ms = u64::from(
            self.shell
                .current_settings()
                .update_latency_ms
                .max(norlith_core::settings::UPDATE_LATENCY_MIN_MS),
        );
        if now.saturating_sub(self.last_sample_ms) >= sample_ms {
            self.last_sample_ms = now;
            let tracing = self
                .capture
                .as_ref()
                .map_or(false, |capture| capture.trace.is_some());
            if tracing {
                self.mark_capture("tick sample begin");
            }
            let sample = self.sampler.sample();
            self.record_trends(&sample);
            if tracing {
                self.mark_capture("tick sample end");
                self.mark_capture("tick media refresh begin");
            }
            let media_changed = self.media.refresh();
            self.shell
                .set_music_playing(self.media.info().has_rail_media());
            if tracing {
                self.mark_capture(&format!("tick media refresh end changed={media_changed}"));
            }
            let graph_style =
                self.shell.current_settings().rail_visual_style == RailVisualStyle::Graph;
            if sample != self.readings || media_changed || graph_style {
                self.readings = sample;
                self.dirty = true;
            }
            if media_changed {
                let show = music_disc_visible(&self.shell.current_settings(), self.media.info());
                if show != self.layout.music_visible {
                    self.rebuild_layout();
                }
            }
        }

        let scroll_animating = self
            .scroll_anim_started
            .map(|started| started.elapsed() < Duration::from_millis(180))
            .unwrap_or(false);
        if self.scroll_anim_started.is_some() && !scroll_animating {
            self.scroll_anim_started = None;
            self.dirty = true;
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
        let suppressed = fullscreen_suppressed() || self.shell.quiet_for_rail();
        let button_down = left_button_down();

        if self.dragging_rail {
            if button_down {
                self.update_rail_drag(point);
            } else {
                self.dragging_rail = false;
                self.shell.set_rail_position_percent(self.drag_percent);
            }
        }

        let next_sheet_hover = if self.panel == RailPanel::Sheet {
            let area = self.layout.sheet_rect();
            let (px, py) = self.layout.to_panel_point(rx, ry);
            if area.contains(px, py) {
                let row = ((py - (area.top + 6.0)) / 34.0).floor() as i32;
                (0..=2).contains(&row).then_some(row as usize)
            } else {
                None
            }
        } else {
            None
        };
        if next_sheet_hover != self.sheet_hover {
            self.sheet_hover = next_sheet_hover;
            self.dirty = true;
        }

        let next_panel = if self.dragging_rail {
            RailPanel::None
        } else if self.layout.in_slab(rx, ry) {
            let settings = self.shell.current_settings();
            self.layout
                .ring_at(rx, ry)
                .and_then(|slot| {
                    self.visible_metric(&settings, slot)
                        .map(|_| RailPanel::Card(slot))
                })
                .unwrap_or(RailPanel::None)
        } else if self.layout.music_visible && self.layout.in_music_disc(rx, ry) {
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

        let keep_open = self.dragging_rail || self.layout.keeps_open(rx, ry, self.panel) || in_zone;
        let input = PointerInput {
            in_zone,
            button_down,
            suppressed,
            over_taskbar,
            keep_open,
        };
        let timing_settings = self.shell.current_settings();
        let timing = RailTiming {
            dwell_ms: u64::from(timing_settings.rail_dwell_ms),
            close_grace_ms: u64::from(timing_settings.rail_close_grace_ms),
            retract_ms: u64::from(timing_settings.rail_retract_ms),
        };
        let phase = self.machine.tick_with_timing(now, input, timing);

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

        let opened = self.machine.opened_at_ms().map(|at| now.saturating_sub(at));
        let animating = match phase {
            Phase::Open => opened.map_or(false, |ms| ms < ENTRANCE_MS),
            Phase::Closing => true,
            _ => false,
        } || scroll_animating;
        if self.dirty || animating || phase != self.last_phase || self.panel != self.last_panel {
            let tracing_draw = self.capture.as_ref().map_or(false, |capture| {
                capture.stage != 0 && capture.trace.is_some()
            });
            if tracing_draw {
                let marker = format!(
                    "tick draw begin dirty={} animating={animating} phase_changed={} panel_changed={}",
                    self.dirty,
                    phase != self.last_phase,
                    self.panel != self.last_panel
                );
                self.mark_capture(&marker);
            }
            self.draw(now);
            if tracing_draw {
                self.mark_capture("tick draw end");
            }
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
        self.service_capture();
    }

    /// Advances the CI photograph from normal timer ticks, so the message pump
    /// keeps running between drawing the settled frame and reading the screen.
    fn service_capture(&mut self) {
        let (due, stage) = match &self.capture {
            Some(capture) => (capture.due, capture.stage),
            None => return,
        };
        if Instant::now() < due {
            return;
        }
        if stage == 0 {
            self.redraw_now();
            self.begin_live_resize_probe();
            if let Some(capture) = self.capture.as_mut() {
                capture.stage = 1;
                capture.drawn_at = Some(Instant::now());
                capture.due = Instant::now() + Duration::from_millis(180);
                capture.mark("stage0 live resize requested; next in 180ms");
            }
            return;
        }
        if stage == 1 {
            self.finish_live_resize_after();
            if let Some(capture) = self.capture.as_mut() {
                capture.stage = 2;
                capture.drawn_at = Some(Instant::now());
                capture.due = Instant::now() + Duration::from_millis(180);
                capture.mark("stage1 restore requested; next in 180ms");
            }
            return;
        }
        if stage == 2 {
            self.complete_live_resize_probe();
            if let Some(capture) = self.capture.as_mut() {
                capture.stage = 3;
                capture.drawn_at = Some(Instant::now());
            }
        }
        // If the composed surface is not on screen yet (DWM can lag, and a
        // display wake can drop the committed frame), draw the settled frame
        // again before giving up.
        self.mark_capture("rail_on_screen begin");
        let checked = self.rail_on_screen();
        let on_screen = match checked {
            Ok(on_screen) => on_screen,
            Err(error) => {
                eprintln!("Norlith Cleaner rail capture: the rail on-screen check failed: {error}");
                false
            }
        };
        self.mark_capture(&format!("rail_on_screen end on_screen={on_screen}"));
        let (needs_retry, retries_left) = match &self.capture {
            Some(capture) => (!on_screen, capture.attempts < 8),
            None => (false, false),
        };
        if needs_retry && retries_left {
            self.redraw_now();
            if let Some(capture) = self.capture.as_mut() {
                capture.attempts += 1;
                capture.drawn_at = Some(Instant::now());
                capture.due = Instant::now() + Duration::from_millis(180);
                capture.mark("retry scheduled next in 180ms");
            }
            return;
        }
        if let Some(mut capture) = self.capture.take() {
            capture.mark("photograph begin");
            self.photograph(&mut capture);
            capture.mark("photograph end");
            capture.mark("close post begin");
            let posted = unsafe { PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            capture.mark(&format!("close post end ok={}", posted.is_ok()));
        }
    }

    fn hit_test(&self, x: i32, y: i32) -> isize {
        if !self.shown {
            return HTTRANSPARENT;
        }
        let (rx, ry) = self.layout.from_screen(x as f32, y as f32);
        let (px, py) = self.layout.to_panel_point(rx, ry);
        let over_rail = self.layout.in_slab(rx, ry)
            || self.layout.in_music_disc(rx, ry)
            || self.layout.in_settings_disc(rx, ry);
        let over_panel = match self.panel {
            RailPanel::Card(ring) => self.layout.card_rect(ring).contains(px, py),
            RailPanel::Music => self.layout.music_rect().contains(px, py),
            RailPanel::Sheet => self.layout.sheet_rect().contains(px, py),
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
        let (px, py) = self.layout.to_panel_point(rx, ry);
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
                if self.layout.in_grip(rx, ry) {
                    let point = cursor_point();
                    let scale = self.layout.scale.max(0.01);
                    let pointer_y = (point.y as f32 - self.work.top) / scale;
                    self.drag_grab_offset = pointer_y - self.layout.slab.top;
                    self.drag_percent = self.shell.current_settings().rail_position_percent;
                    self.dragging_rail = true;
                    self.panel = RailPanel::None;
                    self.dirty = true;
                    return;
                }
                if self.layout.in_scroll_strip(rx, ry) {
                    let centre = self.layout.slab.left + self.layout.slab.width / 2.0;
                    self.scroll_by(if rx < centre { -1 } else { 1 });
                    self.dirty = true;
                    return;
                }
                if self.layout.in_slab(rx, ry) {
                    let settings = self.shell.current_settings();
                    match self.layout.ring_at(rx, ry).and_then(|slot| {
                        self.visible_metric(&settings, slot)
                            .map(|metric| (slot, metric))
                    }) {
                        Some((_, RailMetric::Memory)) => {
                            self.shell.start_cleanup();
                        }
                        Some((slot, _)) => {
                            self.panel = RailPanel::Card(slot);
                        }
                        None => {
                            self.panel = RailPanel::None;
                        }
                    }
                    self.dirty = true;
                } else if self.layout.music_visible && self.layout.in_music_disc(rx, ry) {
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
                    if area.contains(px, py) {
                        let row = ((py - (area.top + 6.0)) / 34.0).floor() as i32;
                        match row {
                            0 => {
                                self.shell.navigate(Page::Settings);
                                self.panel = RailPanel::None;
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(self.main),
                                        WM_APP_BRING_TO_FRONT,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                            1 => {
                                self.panel = RailPanel::None;
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(self.main),
                                        WM_APP_OPEN_RAIL_CONTROLS,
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
                } else if self.panel == RailPanel::Music {
                    let area = self.layout.music_rect();
                    if self.identity.allow_media_transport
                        && self.media.info().has_session
                        && area.contains(px, py)
                        && py >= area.top + 170.0
                        && py <= area.top + 204.0
                    {
                        let cx = area.centre_x();
                        if (px - (cx - 49.5)).abs() <= 16.0 {
                            self.media.previous();
                            self.dirty = true;
                        } else if (px - cx).abs() <= 16.0 {
                            self.media.toggle_play_pause();
                            self.dirty = true;
                        } else if (px - (cx + 49.5)).abs() <= 16.0 {
                            self.media.next();
                            self.dirty = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn mouse_wheel(&mut self, delta: i16, point: POINT) {
        if !self.shown || delta == 0 {
            return;
        }
        let (rx, ry) = self.layout.from_screen(point.x as f32, point.y as f32);
        if !self.layout.in_slab(rx, ry) && self.panel == RailPanel::None {
            return;
        }
        let steps = if delta > 0 { -1 } else { 1 };
        self.scroll_by(steps);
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
                    runtime.tick();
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
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xffff) as i16;
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let taken = RAIL.with(|state| state.borrow_mut().take());
            if let Some(mut runtime) = taken {
                if runtime.hwnd == hwnd {
                    runtime.mouse_wheel(delta, POINT { x, y });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_hide_hides_the_music_disc_until_real_media_exists() {
        let mut settings = CleanerSettings::default_settings();
        let empty = MediaInfo::default();
        assert!(settings.rail_music_autohide);
        assert!(!music_disc_visible(&settings, &empty));

        let playing = MediaInfo {
            has_session: true,
            playing: true,
            title: "Track".to_string(),
            ..MediaInfo::default()
        };
        assert!(music_disc_visible(&settings, &playing));

        let paused = MediaInfo {
            playing: false,
            ..playing
        };
        assert!(!music_disc_visible(&settings, &paused));

        let session_without_metadata = MediaInfo {
            has_session: true,
            ..MediaInfo::default()
        };
        assert!(!music_disc_visible(&settings, &session_without_metadata));

        settings.rail_music_autohide = false;
        assert!(music_disc_visible(&settings, &empty));
    }
}
