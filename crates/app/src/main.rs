//! Norlith Cleaner.
//!
//! One executable, one process: the window, the rail and the notification-area icon
//! all belong to this program. The rules live in `norlith-core`, the native calls in
//! `norlith-platform`, and this crate draws and drives them.

mod paint;
mod state;
mod theme;

use std::cell::RefCell;
use std::error::Error;

use windows::core::{w, Result};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, UpdateWindow, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetMessageW, LoadIconW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage,
    IDI_APPLICATION, MSG, SW_SHOW, WINDOW_EX_STYLE, WM_DESTROY,
    WM_ERASEBKGND, WM_PAINT, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

const WINDOW_CLASS: windows::core::PCWSTR = w!("NorlithCleanerMainWindow");
const WINDOW_TITLE: windows::core::PCWSTR = w!("Norlith Cleaner");

/// What the window owns while it is open.
struct App {
    window: HWND,
    factory: ID2D1Factory,
    target: ID2D1HwndRenderTarget,
}

impl App {
    fn new(window: HWND, factory: ID2D1Factory, target: ID2D1HwndRenderTarget) -> Self {
        Self {
            window,
            factory,
            target,
        }
    }

    fn resize(&mut self) {
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.window, &mut client) }.is_err() {
            return;
        }
        let width = (client.right - client.left).max(1) as u32;
        let height = (client.bottom - client.top).max(1) as u32;
        let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U { width, height };
        let _ = unsafe { self.target.Resize(&size) };
    }

    fn paint(&mut self) {
        paint::window(&self.factory, &self.target);
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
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
            let display = unsafe { BeginPaint(hwnd, &mut paint) };
            let _ = display;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.paint();
                }
            });
            let _ = unsafe { EndPaint(hwnd, &paint) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DESTROY => {
            APP.with(|state| {
                state.borrow_mut().take();
            });
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn main() -> std::result::Result<(), Box<dyn Error>> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let instance = unsafe { GetModuleHandleW(None)? };

    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: HINSTANCE(instance.0),
        lpszClassName: WINDOW_CLASS,
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default(),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&class) };
    if atom == 0 {
        return Err(windows::core::Error::from_thread().into());
    }

    // The main window is an ordinary resizable window. It is the discovery surface
    // while the rail itself stays hidden until its edge activator is reached.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WINDOW_CLASS,
            WINDOW_TITLE,
            WS_OVERLAPPEDWINDOW,
            140,
            100,
            900,
            680,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )?
    };

    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };

    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client)? };
    let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
        width: (client.right - client.left).max(1) as u32,
        height: (client.bottom - client.top).max(1) as u32,
    };
    let properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: size,
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let target: ID2D1HwndRenderTarget =
        unsafe { factory.CreateHwndRenderTarget(std::ptr::null(), &properties)? };

    APP.with(|state| {
        *state.borrow_mut() = Some(App::new(hwnd, factory, target));
    });

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    Ok(())
}
