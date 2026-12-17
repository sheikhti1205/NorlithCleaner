//! Norlith Cleaner.
//!
//! One executable, one process: the window, the notification-area icon and the
//! edge rail all belong to this program. The rules live in `norlith-core`, the
//! native calls in `norlith-platform`, and this crate draws and drives them.

#![windows_subsystem = "windows"]

mod clock;
mod paint;
mod rail;
mod rail_paint;
mod render;
mod sampler;
mod state;
mod theme;
mod tray;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::ffi::c_void;
use std::sync::Arc;

use norlith_core::rail::{RailLayout, RailPanel, RailVariant, RectF};
use norlith_core::settings::RailEdge;
use norlith_core::startup::is_supported_windows_build;
use norlith_platform::diagnostics::windows_version;
use norlith_platform::settings_location;
use norlith_platform::single_instance::{SingleInstanceGuard, DEFAULT_NAME as INSTANCE_NAME};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_F5, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsIconic, IsWindowVisible, LoadCursorW, LoadIconW, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, ShowWindow, SystemParametersInfoW, TranslateMessage,
    IDC_ARROW, IDI_APPLICATION, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MSG, SPI_GETWORKAREA,
    SW_HIDE, SW_RESTORE, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_SETTINGCHANGE, WM_SIZE, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU,
};

#[link(name = "user32")]
extern "system" {
    fn AdjustWindowRectExForDpi(
        rect: *mut RECT,
        style: u32,
        menu: i32,
        ex_style: u32,
        dpi: u32,
    ) -> i32;
}

use crate::state::{Page, Shell, WM_APP_CLEAN_DONE, WM_APP_SETTINGS_CHANGED};
use crate::tray::{
    Tray, WM_APP_TRAY_ACTIVATED, WM_APP_TRAY_CLEAN, WM_APP_TRAY_EXIT, WM_APP_TRAY_RECOVERY_FAILED,
};

const WINDOW_CLASS: PCWSTR = w!("NorlithCleanerMainWindow");
const WINDOW_TITLE: PCWSTR = w!("Norlith Cleaner");
const WM_APP_BRING_TO_FRONT: u32 = WM_APP + 20;

const SELF_CHECK_WIDTH: u32 = 760;
const SELF_CHECK_HEIGHT: u32 = 620;

/// What the window owns while it is open.
struct App {
    window: HWND,
    shell: Arc<Shell>,
    tray: Option<Tray>,
    factory: ID2D1Factory,
    target: ID2D1HwndRenderTarget,
    ui_scale: f32,
    exit_requested: bool,
    dragging_slider: bool,
}

impl App {
    fn resize(&mut self) {
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.window, &mut client) }.is_err() {
            return;
        }
        let width = (client.right - client.left).max(1) as u32;
        let height = (client.bottom - client.top).max(1) as u32;
        let size = D2D_SIZE_U { width, height };
        let _ = unsafe { self.target.Resize(&size) };
    }

    fn paint(&mut self) {
        unsafe {
            self.target.BeginDraw();
        }
        paint::draw_scaled(&self.target, &self.shell, self.ui_scale);
        unsafe {
            let _ = self.target.EndDraw(None, None);
        }
    }

    fn refresh_tooltip(&self) {
        if let Some(tray) = &self.tray {
            tray.update_tooltip(&self.shell.tray_tooltip());
        }
    }

    fn bring_to_front(&self) {
        unsafe {
            if IsIconic(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_RESTORE);
            }
            let _ = ShowWindow(self.window, SW_SHOW);
            let _ = SetForegroundWindow(self.window);
        }
    }

    fn show_if_hidden(&self) {
        unsafe {
            if !IsWindowVisible(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_SHOW);
                let _ = SetForegroundWindow(self.window);
            }
        }
    }

    fn apply(&mut self, action: paint::Action) -> bool {
        match action {
            paint::Action::Navigate(page) => {
                self.shell.navigate(page);
            }
            paint::Action::Clean => {
                self.shell.navigate(Page::Overview);
                self.shell.start_cleanup();
                self.refresh_tooltip();
            }
            paint::Action::Refresh => {
                self.shell.refresh_memory();
                self.refresh_tooltip();
            }
            paint::Action::ToggleOperation(operation) => self.shell.toggle_operation(operation),
            paint::Action::ApplyPreset(preset) => self.shell.apply_preset(preset),
            paint::Action::SetTheme(theme) => {
                self.shell.set_theme(theme);
                return true;
            }
            paint::Action::ToggleAutoStart => self.shell.toggle_auto_start(),
            paint::Action::ImportLegacy => self.shell.import_legacy(),
            paint::Action::ToggleCloseToTray => self.shell.toggle_close_to_tray(),
            paint::Action::ToggleRail => self.shell.toggle_rail_enabled(),
            paint::Action::SetRailEdge(edge) => self.shell.set_rail_edge(edge),
            paint::Action::SetRailSize(dip) => self.shell.set_rail_size(dip),
            paint::Action::CopyDiagnostics => self.shell.copy_diagnostics(),
        }
        true
    }

    fn click(&mut self, x: f32, y: f32) {
        let x = x / self.ui_scale;
        let y = y / self.ui_scale;
        let width = paint::WIDTH;

        if self.shell.current_page() == Page::Settings && paint::on_slider(width, x, y) {
            self.dragging_slider = true;
            unsafe {
                let _ = SetCapture(self.window);
            }
            self.shell
                .set_slider_preview(Some(paint::slider_value_at(width, x)));
            unsafe {
                let _ = InvalidateRect(Some(self.window), None, false);
            }
            return;
        }

        if let Some(action) = paint::hit(&self.shell, width, x, y) {
            if self.apply(action) {
                unsafe {
                    let _ = InvalidateRect(Some(self.window), None, false);
                }
            }
        }
    }

    fn drag(&mut self, x: f32) {
        if !self.dragging_slider {
            return;
        }
        let x = x / self.ui_scale;
        let width = paint::WIDTH;
        self.shell
            .set_slider_preview(Some(paint::slider_value_at(width, x)));
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    fn release_slider(&mut self, x: f32) {
        if !self.dragging_slider {
            return;
        }
        self.dragging_slider = false;
        unsafe {
            let _ = ReleaseCapture();
        }
        let x = x / self.ui_scale;
        let width = paint::WIDTH;
        let value = paint::slider_value_at(width, x);
        self.shell.set_slider_preview(None);
        self.shell.set_rail_size(value);
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn x_from_lparam(lparam: LPARAM) -> f32 {
    ((lparam.0 & 0xFFFF) as i16) as f32
}

fn y_from_lparam(lparam: LPARAM) -> f32 {
    (((lparam.0 >> 16) & 0xFFFF) as i16) as f32
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_SIZE => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.resize();
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let _display = BeginPaint(hwnd, &mut paint);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.paint();
                }
            });
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_LBUTTONDOWN => {
            let x = x_from_lparam(lparam);
            let y = y_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.click(x, y);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = x_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.drag(x);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = x_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.release_slider(x);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if key == VK_F5.0 || (ctrl && key == b'R' as u16) {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.apply(paint::Action::Refresh);
                        invalidate(hwnd);
                    }
                });
            } else if ctrl && key == VK_RETURN.0 {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.apply(paint::Action::Clean);
                        invalidate(hwnd);
                    }
                });
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            APP.with(|state| {
                if let Some(app) = state.borrow().as_ref() {
                    rail::apply_settings(hwnd, &app.shell);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_APP_CLEAN_DONE | WM_APP_SETTINGS_CHANGED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.refresh_tooltip();
                    rail::apply_settings(hwnd, &app.shell);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_APP_BRING_TO_FRONT | WM_APP_TRAY_ACTIVATED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.bring_to_front();
                }
            });
            LRESULT(0)
        }
        WM_APP_TRAY_CLEAN => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.bring_to_front();
                    app.shell.navigate(Page::Overview);
                    app.shell.start_cleanup();
                    app.refresh_tooltip();
                    invalidate(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_APP_TRAY_EXIT => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.exit_requested = true;
                }
            });
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_APP_TRAY_RECOVERY_FAILED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.shell.set_tray_present(false);
                    app.show_if_hidden();
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let mut handled = false;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    let tray_live = app.tray.as_ref().map_or(false, |tray| tray.is_showing());
                    let close_to_tray = app.shell.current_settings().close_to_tray;
                    if !app.exit_requested && tray_live && close_to_tray {
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                        handled = true;
                    }
                }
            });
            if handled {
                LRESULT(0)
            } else {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            rail::shutdown();
            APP.with(|state| {
                state.borrow_mut().take();
            });
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn folder_from(arguments: &[String]) -> Option<PathBuf> {
    named_folder(arguments, "--self-check")
}

fn named_folder(arguments: &[String], flag: &str) -> Option<PathBuf> {
    for index in 0..arguments.len().saturating_sub(1) {
        if arguments[index] == flag && !arguments[index + 1].trim().is_empty() {
            return Some(PathBuf::from(&arguments[index + 1]));
        }
    }
    None
}

/// Renders the rail, its panels and both themes into PNGs for CI inspection.
fn run_rail_render(folder: &Path) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Norlith Cleaner rail render: the folder could not be created: {error}");
        return 2;
    }
    let work = RectF::new(0.0, 0.0, 1280.0, 720.0);
    let cases = [
        (
            "rail-68-dark",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            rail_paint::Scene {
                light: false,
                variant: RailVariant::Balloon,
                elapsed_ms: u64::MAX,
                panel: RailPanel::Card(0),
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
        (
            "rail-51-dark",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            rail_paint::Scene {
                light: false,
                variant: RailVariant::Balloon,
                elapsed_ms: u64::MAX,
                panel: RailPanel::Music,
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
        (
            "rail-51-light",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            rail_paint::Scene {
                light: true,
                variant: RailVariant::Fade,
                elapsed_ms: u64::MAX,
                panel: RailPanel::Sheet,
                values: [0.52, 0.66, 0.79, 0.23],
            },
        ),
        (
            "rail-balloon-260",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            rail_paint::Scene {
                light: false,
                variant: RailVariant::Balloon,
                elapsed_ms: 260,
                panel: RailPanel::None,
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
        (
            "rail-balloon-540",
            RailLayout::compute(work, 96.0, 68, RailEdge::Right),
            rail_paint::Scene {
                light: false,
                variant: RailVariant::Balloon,
                elapsed_ms: 540,
                panel: RailPanel::None,
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
        (
            "rail-slide-110",
            RailLayout::compute(work, 96.0, 51, RailEdge::Right),
            rail_paint::Scene {
                light: false,
                variant: RailVariant::Slide,
                elapsed_ms: 110,
                panel: RailPanel::None,
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
        (
            "rail-glow-140",
            RailLayout::compute(work, 96.0, 51, RailEdge::Left),
            rail_paint::Scene {
                light: true,
                variant: RailVariant::GlowOnly,
                elapsed_ms: 140,
                panel: RailPanel::None,
                values: [0.34, 0.18, 0.62, 0.41],
            },
        ),
    ];

    let mut failed = false;
    let mut lines = String::new();
    for (name, layout, scene) in &cases {
        let path = folder.join(format!("{name}.png"));
        match render::capture_rail(layout, scene, &path, 1280, 720) {
            Ok((colours, bytes)) => {
                let line = format!("rail={name}.png colours={colours} bytes={bytes}\n");
                print!("{line}");
                lines.push_str(&line);
            }
            Err(error) => {
                eprintln!("Norlith Cleaner rail render: {name}: {error}");
                failed = true;
            }
        }
    }
    let _ = std::fs::write(folder.join("rail-summary.txt"), &lines);
    if failed {
        2
    } else {
        0
    }
}

fn run() -> u8 {
    crate::rail::mark_process_start();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let (_, _, build) = windows_version();
    if !is_supported_windows_build(build as i32) {
        unsafe {
            let _ = MessageBoxW(
                None,
                w!("Norlith Cleaner needs Windows 11 (build 22000 or later). This copy of Windows is older, so the program will not start."),
                w!("Norlith Cleaner"),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
            );
        }
        return 1;
    }

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(folder) = named_folder(&arguments, "--rail-render") {
        return run_rail_render(&folder);
    }
    let self_check = folder_from(&arguments);
    let rail_capture = named_folder(&arguments, "--rail-show");
    if rail_capture.is_some() {
        rail::keep_display_awake(true);
    }
    if let Some(folder) = &rail_capture {
        if let Err(error) = std::fs::create_dir_all(folder) {
            eprintln!("Norlith Cleaner rail capture: the folder could not be created: {error}");
            return 2;
        }
    }

    let mut instance = match SingleInstanceGuard::new(INSTANCE_NAME) {
        Ok(instance) => instance,
        Err(error) => {
            eprintln!("Norlith Cleaner could not start: {error}");
            return 1;
        }
    };

    if !instance.is_first_instance() {
        instance.signal_owner();
        return 0;
    }

    let instance_handle = unsafe { GetModuleHandleW(None) };
    let instance_module = match instance_handle {
        Ok(module) => module,
        Err(error) => {
            eprintln!("Norlith Cleaner could not start: {error}");
            return 1;
        }
    };

    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE(instance_module.0),
        lpszClassName: WINDOW_CLASS,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        eprintln!("Norlith Cleaner could not start: the window class could not be registered.");
        return 1;
    }

    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut work = RECT::default();
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    let work_width = (work.right - work.left).max(320) as f32;
    let work_height = (work.bottom - work.top).max(240) as f32;
    let ui_scale = (dpi as f32 / 96.0 * 1.4)
        .min((work_width - 24.0) / paint::WIDTH)
        .min((work_height - 24.0) / paint::HEIGHT)
        .max(0.6);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut outer = RECT {
        left: 0,
        top: 0,
        right: (paint::WIDTH * ui_scale).round() as i32,
        bottom: (paint::HEIGHT * ui_scale).round() as i32,
    };
    let _ = unsafe {
        AdjustWindowRectExForDpi(&mut outer as *mut RECT, style.0, 0, 0, dpi)
    };
    let window_width = (outer.right - outer.left).max(320);
    let window_height = (outer.bottom - outer.top).max(240);
    let window_x = work.left + ((work_width - window_width as f32) / 2.0).max(0.0) as i32;
    let window_y = work.top + ((work_height - window_height as f32) / 2.0).max(0.0) as i32;

    let window = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WINDOW_CLASS,
            WINDOW_TITLE,
            style,
            window_x,
            window_y,
            window_width,
            window_height,
            None,
            None,
            Some(HINSTANCE(instance_module.0)),
            None,
        )
    } {
        Ok(window) => window,
        Err(error) => {
            eprintln!("Norlith Cleaner could not start: the window could not be created: {error}");
            return 1;
        }
    };

    let shell = Shell::new(settings_location::default_path());
    shell.set_hwnd(window);

    let factory: ID2D1Factory =
        match unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) } {
            Ok(factory) => factory,
            Err(error) => {
                eprintln!("Norlith Cleaner could not start: the drawing factory failed: {error}");
                unsafe {
                    let _ = DestroyWindow(window);
                }
                return 1;
            }
        };

    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut client) };
    let size = D2D_SIZE_U {
        width: (client.right - client.left).max(1) as u32,
        height: (client.bottom - client.top).max(1) as u32,
    };
    let properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd: window,
        pixelSize: size,
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let render_properties = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_UNKNOWN,
            alphaMode: D2D1_ALPHA_MODE_UNKNOWN,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    let target: ID2D1HwndRenderTarget =
        match unsafe { factory.CreateHwndRenderTarget(&render_properties, &properties) } {
            Ok(target) => target,
            Err(error) => {
                eprintln!("Norlith Cleaner could not start: the window target failed: {error}");
                unsafe {
                    let _ = DestroyWindow(window);
                }
                return 1;
            }
        };

    // The icon exists before the window appears, so closing the window never
    // finds itself without a place to go.
    let tray = match Tray::create(window, &shell.tray_tooltip()) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("Norlith Cleaner: {error}");
            None
        }
    };
    let tray_created = tray.as_ref().map_or(false, |tray| tray.is_showing());
    let tray_setup_failure = tray.as_ref().and_then(|tray| tray.setup_failure());
    shell.set_tray_present(tray_created);

    let tray_restart = if self_check.is_some() {
        tray.as_ref().map(|tray| tray.restore_after_shell_restart())
    } else {
        None
    };
    if let Some(true) = tray_restart {
        shell.set_tray_present(true);
    }

    APP.with(|state| {
        *state.borrow_mut() = Some(App {
            window,
            shell: Arc::clone(&shell),
            tray,
            factory,
            target,
            ui_scale,
            exit_requested: false,
            dragging_slider: false,
        });
    });

    // A second launch posts this message to bring the first window forward.
    let raw_window = window.0 as isize;
    if let Err(error) = instance.listen(move || unsafe {
        let target = HWND(raw_window as *mut std::ffi::c_void);
        let _ = PostMessageW(Some(target), WM_APP_BRING_TO_FRONT, WPARAM(0), LPARAM(0));
    }) {
        eprintln!("Norlith Cleaner: the activation listener could not start: {error}");
    }

    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
    }

    rail::apply_settings(window, &shell);

    if let Some(folder) = &rail_capture {
        rail::capture_after_activation(folder);
    }

    let mut exit_code = 0u8;
    if let Some(folder) = self_check {
        exit_code = run_self_check(
            &shell,
            &folder,
            tray_created,
            tray_restart,
            tray_setup_failure.as_deref(),
        );
        APP.with(|state| {
            if let Some(app) = state.borrow_mut().as_mut() {
                app.exit_requested = true;
            }
        });
        unsafe {
            let _ = DestroyWindow(window);
        }
    }

    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    exit_code
}

fn run_self_check(
    shell: &Arc<Shell>,
    folder: &Path,
    tray_created: bool,
    tray_restart: Option<bool>,
    tray_setup_failure: Option<&str>,
) -> u8 {
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("Norlith Cleaner self-check: the folder could not be created: {error}");
        return 2;
    }

    let mut summary = String::new();
    let mut failures = 0u32;

    summary.push_str("Norlith Cleaner self-check\n");
    summary.push_str(&format!("Generated: {}\n", clock::timestamp_line()));

    let restart = match tray_restart {
        None => "not-run",
        Some(true) => "ok",
        Some(false) => "failed",
    };
    summary.push_str(&format!(
        "tray={}\n",
        if tray_created { "added" } else { "unavailable" }
    ));
    summary.push_str(&format!("tray-restart={restart}\n"));
    if let Some(message) = tray_setup_failure {
        summary.push_str(&format!("tray-setup={message}\n"));
    }
    let program = std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    summary.push_str(&format!("program={program}\n"));

    if tray_created && tray_restart != Some(true) {
        summary
            .push_str("problem=tray the icon did not come back after the Explorer-restart message");
        if let Some(message) = tray_setup_failure {
            summary.push_str(&format!(" ({message})"));
        }
        summary.push('\n');
        failures += 1;
    }

    for (name, page) in [
        ("overview", Page::Overview),
        ("cleanup", Page::Cleanup),
        ("settings", Page::Settings),
    ] {
        shell.navigate(page);
        tray::pump_for(600);
        let path = folder.join(format!("{name}.png"));
        match render::capture_page(shell, &path, SELF_CHECK_WIDTH, SELF_CHECK_HEIGHT) {
            Ok((colours, bytes)) => {
                summary.push_str(&format!(
                    "page={name} width={SELF_CHECK_WIDTH} height={SELF_CHECK_HEIGHT} colours={colours} bytes={bytes}\n"
                ));
                if colours < 8 {
                    summary.push_str(&format!(
                        "problem={name} rendered only {colours} colours at {SELF_CHECK_WIDTH}x{SELF_CHECK_HEIGHT}\n"
                    ));
                    failures += 1;
                }
            }
            Err(error) => {
                summary.push_str(&format!("problem={name} {error}\n"));
                failures += 1;
            }
        }
    }

    if failures == 0 {
        summary.push_str("result=ok\n");
    } else {
        summary.push_str(&format!("result={failures} page(s) failed\n"));
    }

    if let Err(error) = std::fs::write(folder.join("summary.txt"), summary) {
        eprintln!("Norlith Cleaner self-check: the summary could not be written: {error}");
        return 2;
    }

    if failures == 0 {
        0
    } else {
        2
    }
}

fn main() -> ExitCode {
    let code = run();
    ExitCode::from(code)
}
