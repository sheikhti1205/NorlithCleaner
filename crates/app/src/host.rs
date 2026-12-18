//! The live desktop host: the main window, its drawing target, the
//! notification-area icon and the edge rail.
//!
//! The product and the diagnostic executable run the same host. They differ only
//! in the identity they pass (window classes and titles, tray strings, whether the
//! rail may send media transport commands) and in a few product-only hooks: the
//! single-instance activation listener, the rail capture and the product
//! self-check. The diagnostic passes the defaults for every hook.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;

use windows::core::PCWSTR;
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
    IsIconic, IsWindowVisible, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, ShowWindow, SystemParametersInfoW, TranslateMessage,
    IDC_ARROW, IDI_APPLICATION, MSG, SPI_GETWORKAREA, SW_HIDE, SW_RESTORE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_SETTINGCHANGE, WM_SIZE, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use crate::paint;
use crate::rail::{self, RailIdentity};
use crate::state::{Page, Shell, WM_APP_CLEAN_DONE, WM_APP_SETTINGS_CHANGED};
use crate::tray::{
    Tray, TrayIdentity, WM_APP_TRAY_ACTIVATED, WM_APP_TRAY_CLEAN, WM_APP_TRAY_EXIT,
    WM_APP_TRAY_RECOVERY_FAILED,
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

/// The message a later launch posts to bring the first window forward.
pub const WM_APP_BRING_TO_FRONT: u32 = WM_APP + 20;

/// The window classes, titles and tray strings one executable uses.
///
/// The product keeps its existing strings exactly; the diagnostic uses its own so
/// the two programs can never be mistaken for each other.
#[derive(Clone, Copy)]
pub struct HostIdentity {
    /// The name used in start-up and tray error lines.
    pub name: &'static str,
    pub main_class: PCWSTR,
    pub main_title: PCWSTR,
    pub rail: RailIdentity,
    pub tray: TrayIdentity,
}

/// What the tray did, as far as the host can tell. The product self-check reports it.
pub struct TrayReport {
    pub created: bool,
    pub restart: Option<bool>,
    pub setup_failure: Option<String>,
}

/// The product-only work a binary adds to the shared host.
pub struct HostOptions {
    /// Where the real edge-activation capture writes its files.
    pub rail_capture: Option<PathBuf>,
    /// Called with the main window once it exists, before it is shown.
    pub on_ready: Option<Box<dyn Fn(HWND)>>,
    /// The product self-check, run once the window and rail are live.
    pub self_check: Option<Box<dyn Fn(&Arc<Shell>, &TrayReport) -> u8>>,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            rail_capture: None,
            on_ready: None,
            self_check: None,
        }
    }
}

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
    rail_identity: RailIdentity,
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
                    rail::apply_settings(hwnd, &app.shell, app.rail_identity);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_APP_CLEAN_DONE | WM_APP_SETTINGS_CHANGED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.refresh_tooltip();
                    rail::apply_settings(hwnd, &app.shell, app.rail_identity);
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

/// Runs the live desktop host and returns the process exit code.
pub fn run(shell: Arc<Shell>, identity: HostIdentity, options: HostOptions) -> u8 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let instance_handle = unsafe { GetModuleHandleW(None) };
    let instance_module = match instance_handle {
        Ok(module) => module,
        Err(error) => {
            eprintln!("{} could not start: {error}", identity.name);
            return 1;
        }
    };

    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE(instance_module.0),
        lpszClassName: identity.main_class,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        eprintln!(
            "{} could not start: the window class could not be registered.",
            identity.name
        );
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
    let _ = unsafe { AdjustWindowRectExForDpi(&mut outer as *mut RECT, style.0, 0, 0, dpi) };
    let window_width = (outer.right - outer.left).max(320);
    let window_height = (outer.bottom - outer.top).max(240);
    let window_x = work.left + ((work_width - window_width as f32) / 2.0).max(0.0) as i32;
    let window_y = work.top + ((work_height - window_height as f32) / 2.0).max(0.0) as i32;

    let window = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            identity.main_class,
            identity.main_title,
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
            eprintln!(
                "{} could not start: the window could not be created: {error}",
                identity.name
            );
            return 1;
        }
    };

    shell.set_hwnd(window);

    let factory: ID2D1Factory =
        match unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) } {
            Ok(factory) => factory,
            Err(error) => {
                eprintln!(
                    "{} could not start: the drawing factory failed: {error}",
                    identity.name
                );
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
                eprintln!(
                    "{} could not start: the window target failed: {error}",
                    identity.name
                );
                unsafe {
                    let _ = DestroyWindow(window);
                }
                return 1;
            }
        };

    // The icon exists before the window appears, so closing the window never
    // finds itself without a place to go.
    let tray = match Tray::create(window, identity.tray, &shell.tray_tooltip()) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("{}: {error}", identity.name);
            None
        }
    };
    let tray_created = tray.as_ref().map_or(false, |tray| tray.is_showing());
    let tray_setup_failure = tray.as_ref().and_then(|tray| tray.setup_failure());
    shell.set_tray_present(tray_created);

    let tray_restart = if options.self_check.is_some() {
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
            rail_identity: identity.rail,
        });
    });

    if let Some(on_ready) = &options.on_ready {
        on_ready(window);
    }

    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
    }

    rail::apply_settings(window, &shell, identity.rail);

    if let Some(folder) = &options.rail_capture {
        rail::capture_after_activation(folder);
    }

    let mut exit_code = 0u8;
    if let Some(run_self_check) = &options.self_check {
        let report = TrayReport {
            created: tray_created,
            restart: tray_restart,
            setup_failure: tray_setup_failure,
        };
        exit_code = run_self_check(&shell, &report);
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
