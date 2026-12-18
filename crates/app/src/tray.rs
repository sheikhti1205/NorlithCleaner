//! The notification-area icon, its hidden window and its popup menu.
//!
//! The icon is the one part of the program that stays alive when the window is
//! closed, so it owns its own top-level window. That window carries no pixels:
//! it exists to receive the icon's mouse messages and Explorer's `TaskbarCreated`
//! broadcast after a shell restart.

use std::cell::RefCell;
use std::mem::size_of;

use norlith_core::memory::MemoryDisplay;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    ExtractIconExW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, LoadCursorW,
    LoadIconW, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SendMessageW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, UnregisterClassW, MF_SEPARATOR,
    MF_STRING, MSG, MSGFLT_ALLOW, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSEXW, WS_POPUP,
};

/// The notification-area window class, title and menu strings one executable uses.
///
/// The product keeps its existing strings exactly; the diagnostic uses its own.
#[derive(Clone, Copy)]
pub struct TrayIdentity {
    pub class: PCWSTR,
    pub title: PCWSTR,
    pub menu_open: PCWSTR,
    pub menu_clean: PCWSTR,
    pub menu_exit: PCWSTR,
}

const ICON_MESSAGE: u32 = WM_APP + 1;

pub const WM_APP_TRAY_ACTIVATED: u32 = WM_APP + 10;
pub const WM_APP_TRAY_CLEAN: u32 = WM_APP + 11;
pub const WM_APP_TRAY_EXIT: u32 = WM_APP + 12;
pub const WM_APP_TRAY_RECOVERY_FAILED: u32 = WM_APP + 13;

struct TrayState {
    hwnd: HWND,
    main_hwnd: HWND,
    identity: TrayIdentity,
    icon: isize,
    icon_owned: bool,
    added: bool,
    class_owned: bool,
    taskbar_created: u32,
    setup_failure: Option<String>,
    last_failure: Option<String>,
    tip: String,
}

thread_local! {
    static TRAY: RefCell<Option<TrayState>> = const { RefCell::new(None) };
}

/// Owns the notification-area icon and removes it when dropped.
pub struct Tray {
    hwnd: HWND,
}

fn post(main: HWND, message: u32) {
    unsafe {
        let _ = PostMessageW(Some(main), message, WPARAM(0), LPARAM(0));
    }
}

fn copy_tip(target: &mut [u16; 128], text: &str) {
    target.fill(0);
    for (index, unit) in text.encode_utf16().take(127).enumerate() {
        target[index] = unit;
    }
}

fn notify_data(hwnd: HWND, flags: u32, icon: isize, message: u32, tip: &str) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    data.uFlags = windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS(flags);
    data.uCallbackMessage = message;
    data.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(icon as *mut std::ffi::c_void);
    copy_tip(&mut data.szTip, tip);
    data
}

fn add_icon() -> bool {
    let (hwnd, icon, tip, main) = TRAY.with(|cell| {
        let borrow = cell.borrow();
        let Some(state) = borrow.as_ref() else {
            return (HWND::default(), 0, String::new(), HWND::default());
        };
        (state.hwnd, state.icon, state.tip.clone(), state.main_hwnd)
    });
    if hwnd.0.is_null() {
        return false;
    }
    let flags = NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0;
    let data = notify_data(hwnd, flags, icon, ICON_MESSAGE, &tip);
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
    TRAY.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.added = added;
            if added {
                state.last_failure = None;
            } else {
                state.last_failure =
                    Some("The notification-area icon could not be added.".to_string());
            }
        }
    });
    if !added {
        post(main, WM_APP_TRAY_RECOVERY_FAILED);
    }
    added
}

fn remove_icon() -> bool {
    TRAY.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return true;
        };
        if !state.added {
            return true;
        }
        let data = notify_data(state.hwnd, 0, 0, 0, "");
        let removed = unsafe { Shell_NotifyIconW(NIM_DELETE, &data).as_bool() };
        if removed {
            state.added = false;
        }
        removed
    })
}

fn update_tip(text: &str) {
    let (changed, hwnd, icon, main) = TRAY.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return (false, HWND::default(), 0, HWND::default());
        };
        if state.tip == text {
            return (false, state.hwnd, state.icon, state.main_hwnd);
        }
        state.tip = text.to_string();
        (true, state.hwnd, state.icon, state.main_hwnd)
    });
    if !changed {
        return;
    }
    let added = TRAY.with(|cell| cell.borrow().as_ref().map_or(false, |state| state.added));
    if !added {
        return;
    }
    let data = notify_data(hwnd, NIF_TIP.0, icon, ICON_MESSAGE, text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    let _ = main;
}

fn show_menu(hwnd: HWND) {
    let identity = TRAY.with(|cell| cell.borrow().as_ref().map(|state| state.identity));
    let Some(identity) = identity else {
        return;
    };
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, 1, identity.menu_open);
        let _ = AppendMenuW(menu, MF_STRING, 2, identity.menu_clean);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 3, identity.menu_exit);
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            point.x,
            point.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let main = TRAY.with(|cell| cell.borrow().as_ref().map(|state| state.main_hwnd));
        if let Some(main) = main {
            match command.0 {
                1 => post(main, WM_APP_TRAY_ACTIVATED),
                2 => post(main, WM_APP_TRAY_CLEAN),
                3 => post(main, WM_APP_TRAY_EXIT),
                _ => {}
            }
        }
    }
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == ICON_MESSAGE {
        let low = (lparam.0 & 0xFFFF) as u32;
        let main = TRAY.with(|cell| cell.borrow().as_ref().map(|state| state.main_hwnd));
        if let Some(main) = main {
            if low == WM_LBUTTONUP {
                post(main, WM_APP_TRAY_ACTIVATED);
            } else if low == WM_RBUTTONUP {
                show_menu(hwnd);
            }
        }
        return LRESULT(0);
    }

    let taskbar = TRAY.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|state| state.taskbar_created)
            .unwrap_or(0)
    });
    if taskbar != 0 && message == taskbar {
        TRAY.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.added = false;
            }
        });
        add_icon();
        return LRESULT(0);
    }

    if message == windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE {
        update_tip(&current_tooltip());
        return LRESULT(0);
    }

    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn current_tooltip() -> String {
    // The presenter replaces the tooltip from the memory reading; until then the
    // title is the truthful thing to show.
    TRAY.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|state| state.tip.clone())
            .unwrap_or_else(|| "Norlith Cleaner".to_string())
    })
}

impl Tray {
    /// Creates the hidden notification-area window and adds the icon.
    pub fn create(main_hwnd: HWND, identity: TrayIdentity, tooltip: &str) -> Result<Tray, String> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|error| error.to_string())?;
            let cursor = LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)
                .map_err(|error| error.to_string())?;

            let description = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_proc),
                hInstance: HINSTANCE(instance.0),
                hCursor: cursor,
                lpszClassName: identity.class,
                ..Default::default()
            };

            let atom = RegisterClassExW(&description);
            let class_owned = atom != 0;
            if atom == 0 {
                let code = GetLastError();
                if code.0 != 1410 {
                    return Err(format!(
                        "The notification-area window class could not be registered. Windows error {}.",
                        code.0
                    ));
                }
            }

            let hwnd = match CreateWindowExW(
                windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
                identity.class,
                identity.title,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(HINSTANCE(instance.0)),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    if class_owned {
                        let _ = UnregisterClassW(identity.class, Some(HINSTANCE(instance.0)));
                    }
                    return Err(format!(
                        "The notification-area window could not be created. {error}"
                    ));
                }
            };

            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if taskbar_created == 0 {
                let _ = DestroyWindow(hwnd);
                if class_owned {
                    let _ = UnregisterClassW(identity.class, Some(HINSTANCE(instance.0)));
                }
                return Err("The Explorer-restart message could not be registered.".to_string());
            }

            let setup_failure = ChangeWindowMessageFilterEx(
                hwnd,
                taskbar_created,
                MSGFLT_ALLOW,
                None,
            )
            .err()
            .map(|_| {
                "The Explorer-restart message could not be allowed through the integrity filter."
                    .to_string()
            });

            let (icon, icon_owned) = match extract_icon() {
                Some((icon, owned)) => (icon, owned),
                None => match LoadIconW(
                    None,
                    windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
                ) {
                    Ok(fallback) => (fallback.0 as isize, false),
                    Err(_) => (0, false),
                },
            };

            TRAY.with(|cell| {
                *cell.borrow_mut() = Some(TrayState {
                    hwnd,
                    main_hwnd,
                    identity,
                    icon,
                    icon_owned,
                    added: false,
                    class_owned,
                    taskbar_created,
                    setup_failure,
                    last_failure: None,
                    tip: tooltip.to_string(),
                });
            });

            add_icon();
            Ok(Tray { hwnd })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Adds the icon if it is not already in the notification area.
    pub fn show(&self) {
        let added = TRAY.with(|cell| cell.borrow().as_ref().map_or(false, |state| state.added));
        if !added {
            add_icon();
        }
    }

    /// Removes the icon. Returns whether the shell accepted the change.
    pub fn remove(&self) -> bool {
        remove_icon()
    }

    pub fn update_tooltip(&self, text: &str) {
        update_tip(text);
    }

    pub fn set_tooltip_template(&self, used: u64, total: u64, time: &str) {
        let text = format!(
            "Norlith Cleaner — {} in use of {} at {}",
            MemoryDisplay::format_bytes(used),
            MemoryDisplay::format_bytes(total),
            time
        );
        update_tip(&text);
    }

    pub fn is_showing(&self) -> bool {
        TRAY.with(|cell| cell.borrow().as_ref().map_or(false, |state| state.added))
    }

    pub fn setup_failure(&self) -> Option<String> {
        TRAY.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|state| state.setup_failure.clone())
        })
    }

    pub fn last_failure(&self) -> Option<String> {
        TRAY.with(|cell| {
            cell.borrow()
                .as_ref()
                .and_then(|state| state.last_failure.clone())
        })
    }

    /// Simulates Explorer's restart broadcast and reports whether the icon came back.
    pub fn restore_after_shell_restart(&self) -> bool {
        if !remove_icon() {
            return false;
        }
        let setup_failed = self.setup_failure().is_some();
        if setup_failed {
            return false;
        }
        TRAY.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.last_failure = None;
            }
        });
        let taskbar = TRAY.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|state| state.taskbar_created)
                .unwrap_or(0)
        });
        unsafe {
            let _ = SendMessageW(self.hwnd, taskbar, Some(WPARAM(0)), Some(LPARAM(0)));
        }
        self.is_showing() && self.last_failure().is_none()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = remove_icon();
        let identity = TRAY.with(|cell| cell.borrow().as_ref().map(|state| state.identity));
        let details = TRAY.with(|cell| {
            cell.borrow_mut()
                .take()
                .map(|state| (state.icon, state.icon_owned, state.hwnd, state.class_owned))
        });
        if let Some((icon, icon_owned, hwnd, class_owned)) = details {
            unsafe {
                if icon_owned && icon != 0 {
                    let _ = DestroyIcon(windows::Win32::UI::WindowsAndMessaging::HICON(
                        icon as *mut std::ffi::c_void,
                    ));
                }
                let _ = DestroyWindow(hwnd);
                if class_owned {
                    if let Ok(instance) = GetModuleHandleW(None) {
                        if let Some(identity) = identity {
                            let _ = UnregisterClassW(identity.class, Some(HINSTANCE(instance.0)));
                        }
                    }
                }
            }
        }
    }
}

fn extract_icon() -> Option<(isize, bool)> {
    let path = std::env::current_exe().ok()?;
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut large = windows::Win32::UI::WindowsAndMessaging::HICON::default();
        let mut small = windows::Win32::UI::WindowsAndMessaging::HICON::default();
        let count = ExtractIconExW(
            PCWSTR::from_raw(wide.as_ptr()),
            0,
            Some(&mut large as *mut _),
            Some(&mut small as *mut _),
            1,
        );
        if count == 0 {
            return None;
        }
        let chosen = if !small.0.is_null() {
            if !large.0.is_null() {
                let _ = DestroyIcon(large);
            }
            small
        } else {
            large
        };
        if chosen.0.is_null() {
            None
        } else {
            Some((chosen.0 as isize, true))
        }
    }
}

/// Lets the tray window answer its own messages while the page render settles.
pub fn pump_for(milliseconds: u64) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    let mut message = MSG::default();
    while Instant::now() < deadline {
        unsafe {
            while windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                &mut message,
                None,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
            )
            .as_bool()
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
