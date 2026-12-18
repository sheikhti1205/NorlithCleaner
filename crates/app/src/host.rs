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
use std::time::Instant;

use norlith_core::motion::Easing;
use norlith_core::settings::RailEdge;
use windows::core::{PCWSTR, Result};
use windows::Win32::Foundation::{HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
    VK_F5, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsIconic, IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, SystemParametersInfoW,
    TranslateMessage, IDC_ARROW, IDI_APPLICATION, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WINDOW_EX_STYLE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CAPTION,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use crate::rail::{self, RailIdentity};
use crate::state::{Page, Shell, WM_APP_CLEAN_DONE, WM_APP_SETTINGS_CHANGED};
use crate::theme;
use crate::tray::{
    Tray, TrayIdentity, WM_APP_TRAY_ACTIVATED, WM_APP_TRAY_CLEAN, WM_APP_TRAY_EXIT,
    WM_APP_TRAY_RECOVERY_FAILED,
};
use crate::ui::dialogs::{self, Dialog, DialogCloseReason, DialogHit};
use crate::ui::focus::{FocusId, FocusState, OverlayKind};
use crate::ui::motion::{self, MotionState};
use crate::ui::search::{self, SearchAction, SearchIndex, SearchItem, SearchModel, SettingsRow};
use crate::ui::widgets::Canvas;
use crate::ui::{self, ScrollContainer, ShellFrame, ShellLayout};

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

/// Timer id used for the short-lived motion animation ticks.
const MOTION_TIMER_ID: usize = 1;
/// Frame interval while a motion channel has not settled.
const MOTION_FRAME_MS: u32 = 16;
/// Initial client size in DIPs; clamped to the work area on creation.
const INITIAL_CLIENT_WIDTH_DIP: f32 = 1024.0;
const INITIAL_CLIENT_HEIGHT_DIP: f32 = 700.0;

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

/// What a modal dialog's primary action does once confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogAction {
    None,
    StartCleanup,
}

/// One open modal plus the action its confirm button runs.
struct OpenDialog {
    dialog: Dialog,
    action: DialogAction,
}

/// Pointer hover state so repaints only happen when it changes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct HoverState {
    page: Option<Page>,
    brand: bool,
    search: bool,
    scrollbar: bool,
    search_close: bool,
    result: Option<usize>,
    dialog: Option<DialogHit>,
}

/// What the window owns while it is open.
struct App {
    window: HWND,
    shell: Arc<Shell>,
    tray: Option<Tray>,
    factory: ID2D1Factory,
    target: ID2D1HwndRenderTarget,
    write: IDWriteFactory,
    dpi: u32,
    layout: ShellLayout,
    exit_requested: bool,
    dragging_scrollbar: bool,
    rail_identity: RailIdentity,
    focus: FocusState,
    motion: MotionState,
    timer_on: bool,
    started: Instant,
    search_index: SearchIndex,
    search_caret: usize,
    dialog: Option<OpenDialog>,
    hover: HoverState,
}

impl App {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn current_dpi(&self) -> u32 {
        let dpi = unsafe { GetDpiForWindow(self.window) };
        if dpi == 0 {
            96
        } else {
            dpi
        }
    }

    fn relayout(&mut self) {
        self.dpi = self.current_dpi().max(96);
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.window, &mut client) }.is_err() {
            return;
        }
        let width = (client.right - client.left).max(1) as u32;
        let height = (client.bottom - client.top).max(1) as u32;
        let size = D2D_SIZE_U { width, height };
        let _ = unsafe { self.target.Resize(&size) };
        let _ = unsafe { self.target.SetDpi(self.dpi as f32, self.dpi as f32) };
        let scale = 96.0 / self.dpi as f32;
        self.layout = ui::shell_layout(
            width as f32 * scale,
            height as f32 * scale,
            self.shell.sidebar_collapsed(),
        );
    }

    fn dip_point(&self, x: f32, y: f32) -> (f32, f32) {
        let scale = 96.0 / self.dpi.max(1) as f32;
        (x * scale, y * scale)
    }

    fn paint(&mut self) {
        let layout = self.layout;
        let page = self.shell.current_page();
        let query = self.shell.search_query();
        let search_open = self.shell.search_open();
        let search_results: Vec<SearchItem> = if search_open {
            self.search_index.filter(&query)
        } else {
            Vec::new()
        };
        let viewport = ui::content_viewport(&layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let mut scroll = ScrollContainer::new(viewport_height);
        scroll.set_content_height(ui::placeholder_content_height(&layout));
        let stored_offset = self.shell.scroll_offset(page);
        scroll.set_offset(stored_offset);
        if scroll.offset != stored_offset {
            self.shell.set_scroll_offset(page, scroll.offset);
        }
        let active = self.focus.active();
        let brand_id = FocusId::new("sidebar-brand");
        let search_button_id = FocusId::new("topbar-search");
        let focused_page = ui::PAGE_REGISTRY
            .iter()
            .find(|entry| Some(entry.focus) == active)
            .map(|entry| entry.page);
        let overlay_active = self.dialog.is_some() || search_open;
        let frame = ShellFrame {
            page,
            search_open,
            search_query: &query,
            hovered_page: if overlay_active { None } else { self.hover.page },
            focused_page,
            brand_hovered: !overlay_active && self.hover.brand,
            brand_focused: active == Some(brand_id),
            search_hovered: !overlay_active && self.hover.search,
            search_focused: active == Some(search_button_id),
            scrollbar_hovered: !overlay_active && self.hover.scrollbar,
            scroll,
            search_results: &search_results,
            search_selection: self.shell.search_selection(),
            hovered_result: self.hover.result,
            search_field_focused: active == Some(search::SEARCH_INPUT_ID),
            search_close_focused: active == Some(search::SEARCH_CLOSE_ID),
            search_close_hovered: self.hover.search_close,
        };
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_theme(self.shell.current_theme(), system_light);

        unsafe {
            self.target.BeginDraw();
        }
        let paint_result: Result<()> = (|| {
            let canvas = Canvas::new(&self.target, &self.write, &tokens)?;
            ui::paint_shell(&canvas, &layout, &frame)?;
            ui::paint_placeholder_page_scrolled(&canvas, &layout, page, frame.scroll.offset);
            ui::paint_scrollbar(&canvas, &layout, &frame);
            if search_open {
                ui::paint_search_overlay(&canvas, &layout, &frame)?;
            }
            if let Some(open) = &self.dialog {
                ui::paint_dialog_overlay(
                    &canvas,
                    &layout,
                    &open.dialog,
                    active,
                    self.hover.dialog,
                )?;
            }
            Ok(())
        })();
        let _ = paint_result;
        let _ = unsafe { self.target.EndDraw(None, None) };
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

    fn sync_focus(&self) {
        let active = self.focus.active().map(|id| id.as_str().to_string());
        self.shell.set_focused_control(active);
    }

    fn ensure_timer(&mut self) {
        let now = self.now_ms();
        if self.motion.is_settled(now) {
            if self.timer_on {
                unsafe {
                    let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
                }
                self.timer_on = false;
            }
        } else if !self.timer_on {
            let id = unsafe {
                SetTimer(
                    Some(self.window),
                    MOTION_TIMER_ID,
                    MOTION_FRAME_MS,
                    None,
                )
            };
            self.timer_on = id != 0;
        }
    }

    fn start_motion(
        &mut self,
        name: &'static str,
        to: f32,
        duration_ms: u32,
        easing: Easing,
    ) {
        let now = self.now_ms();
        let current = self.motion.sample(name, now);
        if current.map_or(false, |value| (value - to).abs() < f32::EPSILON) {
            self.motion.set(name, to);
        } else {
            self.motion.retarget(name, to, now, duration_ms, easing);
        }
        self.ensure_timer();
    }

    fn on_timer(&mut self) {
        let now = self.now_ms();
        self.motion.tick(now);
        let settled = self.motion.is_settled(now);
        if settled && self.timer_on {
            unsafe {
                let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
            }
            self.timer_on = false;
        } else if !settled && !self.timer_on {
            let id = unsafe {
                SetTimer(
                    Some(self.window),
                    MOTION_TIMER_ID,
                    MOTION_FRAME_MS,
                    None,
                )
            };
            self.timer_on = id != 0;
        }
        self.shell.set_motion_reduced(self.motion.reduced());
        invalidate(self.window);
    }

    fn refresh_system_settings(&mut self) {
        let now = self.now_ms();
        self.motion.refresh_reduced(now);
        self.shell.set_motion_reduced(self.motion.reduced());
        self.ensure_timer();
    }

    fn scroll_container(&self) -> ScrollContainer {
        let page = self.shell.current_page();
        let viewport = ui::content_viewport(&self.layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let mut scroll = ScrollContainer::new(viewport_height);
        scroll.set_content_height(ui::placeholder_content_height(&self.layout));
        scroll.set_offset(self.shell.scroll_offset(page));
        scroll
    }

    fn scrollbar_hit(&self, x: f32, y: f32) -> bool {
        let scroll = self.scroll_container();
        scroll
            .scrollbar(self.layout.scrollbar_track)
            .map_or(false, |geometry| {
                ui::widgets::contains(geometry.track, x, y)
            })
    }

    fn begin_scroll_drag(&mut self, y: f32) {
        let scroll = self.scroll_container();
        if scroll.scrollbar(self.layout.scrollbar_track).is_none() {
            return;
        }
        self.dragging_scrollbar = true;
        unsafe {
            let _ = SetCapture(self.window);
        }
        self.drag_scrollbar_to(y);
    }

    fn drag_scrollbar_to(&mut self, y: f32) {
        if !self.dragging_scrollbar {
            return;
        }
        let page = self.shell.current_page();
        let scroll = self.scroll_container();
        let offset = scroll.scrollbar_drag_offset(self.layout.scrollbar_track, y);
        let before = self.shell.scroll_offset(page);
        if (before - offset).abs() > f32::EPSILON {
            self.shell.set_scroll_offset(page, offset);
            invalidate(self.window);
        }
    }

    fn release_drag(&mut self) {
        if self.dragging_scrollbar {
            self.dragging_scrollbar = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            invalidate(self.window);
        }
    }

    fn wheel(&mut self, delta: i32) {
        if self.dialog.is_some() || self.shell.search_open() {
            return;
        }
        let page = self.shell.current_page();
        let mut scroll = self.scroll_container();
        let notches = -(delta as f32) / 120.0;
        scroll.scroll_wheel(notches);
        let before = self.shell.scroll_offset(page);
        if (before - scroll.offset).abs() > f32::EPSILON {
            self.shell.set_scroll_offset(page, scroll.offset);
            invalidate(self.window);
        }
    }

    fn navigate(&mut self, page: Page) {
        self.shell.navigate(page);
        self.focus.focus(ui::page_entry(page).focus);
        self.sync_focus();
        self.motion.set(motion::PAGE, 0.0);
        self.start_motion(
            motion::PAGE,
            1.0,
            motion::DURATION_QUICK,
            Easing::Decelerate,
        );
        invalidate(self.window);
    }

    fn toggle_sidebar(&mut self) {
        let collapsed = self.shell.toggle_sidebar();
        self.relayout();
        self.hover = HoverState::default();
        self.motion
            .set(motion::SIDEBAR, if collapsed { 1.0 } else { 0.0 });
        self.start_motion(
            motion::SIDEBAR,
            if collapsed { 0.0 } else { 1.0 },
            motion::DURATION_STANDARD,
            Easing::Standard,
        );
        invalidate(self.window);
    }

    fn open_search(&mut self) {
        if self.dialog.is_some() || self.shell.search_open() {
            return;
        }
        self.shell.open_search();
        self.search_caret = 0;
        if !self
            .focus
            .open_overlay(OverlayKind::Search, search::focus_order())
        {
            self.shell.close_search();
            return;
        }
        self.focus.focus(search::SEARCH_INPUT_ID);
        self.sync_focus();
        self.hover = HoverState::default();
        self.motion.set(motion::SEARCH, 0.0);
        self.start_motion(
            motion::SEARCH,
            1.0,
            motion::DURATION_QUICK,
            Easing::Decelerate,
        );
        invalidate(self.window);
    }

    fn close_search(&mut self) {
        if !self.shell.search_open() {
            return;
        }
        self.shell.close_search();
        self.search_caret = 0;
        let _ = self.focus.close_overlay_of(OverlayKind::Search);
        self.sync_focus();
        self.hover = HoverState::default();
        self.start_motion(
            motion::SEARCH,
            0.0,
            motion::DURATION_FAST,
            Easing::Decelerate,
        );
        invalidate(self.window);
    }

    fn open_dialog(&mut self, dialog: Dialog, action: DialogAction) {
        if self.dialog.is_some() {
            return;
        }
        if self.shell.search_open() {
            self.close_search();
        }
        while self.focus.overlay_depth() > 0 {
            let _ = self.focus.close_overlay();
        }
        if !dialogs::open_focus(&mut self.focus, &dialog) {
            return;
        }
        self.dialog = Some(OpenDialog { dialog, action });
        self.hover = HoverState::default();
        self.sync_focus();
        self.start_motion(
            motion::DIALOG,
            1.0,
            motion::DURATION_EMPHASIZED,
            Easing::Standard,
        );
        invalidate(self.window);
    }

    fn confirm_dialog(&mut self) {
        let Some(open) = self.dialog.take() else {
            return;
        };
        let _ = self.focus.close_overlay_of(OverlayKind::Dialog);
        self.sync_focus();
        self.start_motion(
            motion::DIALOG,
            0.0,
            motion::DURATION_FAST,
            Easing::Decelerate,
        );
        match open.action {
            DialogAction::None => {}
            DialogAction::StartCleanup => {
                self.shell.navigate(Page::Overview);
                self.focus.focus(ui::page_entry(Page::Overview).focus);
                self.sync_focus();
                self.shell.start_cleanup();
                self.refresh_tooltip();
            }
        }
        invalidate(self.window);
    }

    fn cancel_dialog(&mut self) {
        self.dismiss_dialog(DialogCloseReason::CloseButton);
    }

    fn dismiss_dialog(&mut self, reason: DialogCloseReason) {
        let Some(open) = self.dialog.take() else {
            return;
        };
        let _choice = dialogs::close_choice(&open.dialog, reason);
        let _ = self.focus.close_overlay_of(OverlayKind::Dialog);
        self.sync_focus();
        self.start_motion(
            motion::DIALOG,
            0.0,
            motion::DURATION_FAST,
            Easing::Decelerate,
        );
        invalidate(self.window);
    }

    fn activate_dialog_focus(&mut self) {
        let Some(active) = self.focus.active() else {
            return;
        };
        if active == dialogs::DIALOG_CONFIRM_ID {
            if self
                .dialog
                .as_ref()
                .map_or(false, |open| open.dialog.has_confirm())
            {
                self.confirm_dialog();
            }
        } else if active == dialogs::DIALOG_CANCEL_ID {
            if self
                .dialog
                .as_ref()
                .map_or(false, |open| open.dialog.has_cancel())
            {
                self.cancel_dialog();
            }
        } else if active == dialogs::DIALOG_CLOSE_ID {
            self.dismiss_dialog(DialogCloseReason::CloseButton);
        }
    }

    fn activate_base_focus(&mut self) {
        let Some(active) = self.focus.active() else {
            return;
        };
        if active == FocusId::new("sidebar-brand") {
            self.toggle_sidebar();
        } else if active == FocusId::new("topbar-search") {
            self.open_search();
        } else if let Some(entry) = ui::PAGE_REGISTRY
            .iter()
            .find(|entry| entry.focus == active)
        {
            self.navigate(entry.page);
        }
    }

    fn move_focus(&mut self, delta: i32) {
        let next = if delta >= 0 {
            self.focus.focus_next()
        } else {
            self.focus.focus_previous()
        };
        if next.is_some() {
            self.sync_focus();
            invalidate(self.window);
        }
    }

    fn move_search_selection(&mut self, delta: i32) {
        let query = self.shell.search_query();
        let results = self.search_index.filter(&query);
        let mut model = SearchModel {
            open: true,
            query,
            selection: self.shell.search_selection(),
        };
        model.move_selection(delta, results.len());
        if model.selection != self.shell.search_selection() {
            self.shell.set_search_selection(model.selection);
            invalidate(self.window);
        }
    }

    fn activate_search_selection(&mut self) {
        let query = self.shell.search_query();
        let results = self.search_index.filter(&query);
        let Some(index) = search::selected_index(self.shell.search_selection(), results.len())
        else {
            return;
        };
        let Some(item) = results.get(index).copied() else {
            return;
        };
        self.shell.set_search_selection(index);
        self.activate_search(item.action);
    }

    fn activate_search(&mut self, action: SearchAction) {
        self.close_search();
        match action {
            SearchAction::Navigate(page) => self.navigate(page),
            SearchAction::OpenSettingsRow(row) => self.open_settings_row(row),
            SearchAction::SetTheme(theme_name) => {
                self.shell.set_theme(theme_name);
                self.motion.set(motion::THEME, 0.0);
                self.start_motion(
                    motion::THEME,
                    1.0,
                    motion::DURATION_STANDARD,
                    Easing::Standard,
                );
                invalidate(self.window);
            }
            SearchAction::ToggleSidebar => self.toggle_sidebar(),
            SearchAction::ToggleAutoStart => {
                self.shell.toggle_auto_start();
                self.refresh_tooltip();
                invalidate(self.window);
            }
            SearchAction::ToggleCloseToTray => {
                self.shell.toggle_close_to_tray();
                invalidate(self.window);
            }
            SearchAction::ToggleRail => {
                self.shell.toggle_rail_enabled();
                rail::apply_settings(self.window, &self.shell, self.rail_identity);
                invalidate(self.window);
            }
            SearchAction::SetRailEdgeLeft => {
                self.shell.set_rail_edge(RailEdge::Left);
                rail::apply_settings(self.window, &self.shell, self.rail_identity);
                invalidate(self.window);
            }
            SearchAction::SetRailEdgeRight => {
                self.shell.set_rail_edge(RailEdge::Right);
                rail::apply_settings(self.window, &self.shell, self.rail_identity);
                invalidate(self.window);
            }
            SearchAction::RefreshMemory => {
                self.shell.refresh_memory();
                self.refresh_tooltip();
                invalidate(self.window);
            }
            SearchAction::CopyDiagnostics => {
                self.shell.copy_diagnostics();
                invalidate(self.window);
            }
            SearchAction::ImportLegacy => {
                self.shell.import_legacy();
                self.refresh_tooltip();
                invalidate(self.window);
            }
            SearchAction::StartCleanup => {
                let dialog = Dialog::confirmation(
                    "Start cleanup?",
                    "Clean the selected memory operations now?",
                    "Clean",
                    true,
                );
                self.open_dialog(dialog, DialogAction::StartCleanup);
            }
        }
    }

    fn open_settings_row(&mut self, row: SettingsRow) {
        self.navigate(Page::Settings);
        self.shell
            .set_focused_control(Some(row.target_id().to_string()));
        let index = SettingsRow::ALL
            .iter()
            .position(|item| *item == row)
            .unwrap_or(0);
        self.shell
            .set_scroll_offset(Page::Settings, index as f32 * 72.0);
        invalidate(self.window);
    }

    fn insert_search_text(&mut self, text: &str) {
        let filtered: String = text
            .chars()
            .map(|value| if value.is_control() { ' ' } else { value })
            .collect();
        if filtered.is_empty() {
            return;
        }
        let mut query = self.shell.search_query();
        if !query.is_char_boundary(self.search_caret) {
            self.search_caret = query.len();
        }
        let at = self.search_caret.min(query.len());
        query.insert_str(at, &filtered);
        self.search_caret = at + filtered.len();
        self.shell.set_search_query(query);
        invalidate(self.window);
    }

    fn backspace_search(&mut self) {
        let query = self.shell.search_query();
        let caret = self.search_caret.min(query.len());
        if caret == 0 {
            return;
        }
        let start = prev_char_boundary(&query, caret);
        let mut updated = query;
        updated.replace_range(start..caret, "");
        self.search_caret = start;
        self.shell.set_search_query(updated);
        invalidate(self.window);
    }

    fn delete_search(&mut self) {
        let query = self.shell.search_query();
        let len = query.len();
        let caret = self.search_caret.min(len);
        if caret >= len {
            return;
        }
        let end = next_char_boundary(&query, caret);
        let mut updated = query;
        updated.replace_range(caret..end, "");
        self.shell.set_search_query(updated);
        invalidate(self.window);
    }

    fn move_search_caret(&mut self, delta: i32) {
        let query = self.shell.search_query();
        let caret = self.search_caret.min(query.len());
        let next = if delta < 0 {
            prev_char_boundary(&query, caret)
        } else {
            next_char_boundary(&query, caret)
        };
        self.search_caret = next;
    }

    fn paste_clipboard(&mut self) {
        if let Some(text) = clipboard_text(self.window) {
            self.insert_search_text(&text);
        }
    }

    fn char_input(&mut self, code: u32) {
        if self.dialog.is_some() || !self.shell.search_open() {
            return;
        }
        let Some(value) = char::from_u32(code) else {
            return;
        };
        if value.is_control() {
            return;
        }
        let mut text = String::new();
        text.push(value);
        self.insert_search_text(&text);
    }

    fn key_down(&mut self, key: u16, ctrl: bool, shift: bool) {
        if key == VK_F5.0 || (ctrl && key == b'R' as u16) {
            self.shell.refresh_memory();
            self.refresh_tooltip();
            invalidate(self.window);
            return;
        }
        if ctrl && key == VK_RETURN.0 {
            self.shell.navigate(Page::Overview);
            self.shell.start_cleanup();
            self.refresh_tooltip();
            invalidate(self.window);
            return;
        }
        if ctrl && key == b'K' as u16 {
            if self.dialog.is_none() && !self.shell.search_open() {
                self.open_search();
            }
            return;
        }
        if self.dialog.is_some() {
            if key == VK_ESCAPE.0 {
                self.dismiss_dialog(DialogCloseReason::Escape);
            } else if key == VK_TAB.0 {
                self.move_focus(if shift { -1 } else { 1 });
            } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
                self.activate_dialog_focus();
            }
            return;
        }
        if self.shell.search_open() {
            if key == VK_ESCAPE.0 {
                self.close_search();
            } else if key == VK_UP.0 {
                self.move_search_selection(-1);
            } else if key == VK_DOWN.0 {
                self.move_search_selection(1);
            } else if key == VK_RETURN.0 {
                self.activate_search_selection();
            } else if key == VK_TAB.0 {
                self.move_focus(if shift { -1 } else { 1 });
            } else if key == VK_BACK.0 {
                self.backspace_search();
            } else if key == VK_DELETE.0 {
                self.delete_search();
            } else if key == VK_LEFT.0 {
                self.move_search_caret(-1);
            } else if key == VK_RIGHT.0 {
                self.move_search_caret(1);
            } else if ctrl && key == b'V' as u16 {
                self.paste_clipboard();
            }
            return;
        }
        if key == VK_TAB.0 {
            self.move_focus(if shift { -1 } else { 1 });
        } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
            self.activate_base_focus();
        }
    }

    fn click(&mut self, px: f32, py: f32) {
        let (x, y) = self.dip_point(px, py);
        if self.dialog.is_some() {
            let (hit, has_confirm, has_cancel) = {
                let Some(open) = self.dialog.as_ref() else {
                    return;
                };
                let measured = ui::dialog_layout(&self.layout, &open.dialog);
                (
                    measured.hit(x, y),
                    open.dialog.has_confirm(),
                    open.dialog.has_cancel(),
                )
            };
            match hit {
                DialogHit::Confirm if has_confirm => self.confirm_dialog(),
                DialogHit::Cancel if has_cancel => self.cancel_dialog(),
                DialogHit::Close => self.dismiss_dialog(DialogCloseReason::CloseButton),
                DialogHit::Outside => self.dismiss_dialog(DialogCloseReason::Outside),
                _ => {}
            }
            return;
        }
        if self.shell.search_open() {
            if ui::search_close_hit(&self.layout, x, y) {
                self.close_search();
                return;
            }
            if ui::widgets::contains(ui::search_field_bounds(&self.layout), x, y) {
                if self.focus.active() != Some(search::SEARCH_INPUT_ID) {
                    self.focus.focus(search::SEARCH_INPUT_ID);
                    self.sync_focus();
                    invalidate(self.window);
                }
                return;
            }
            if ui::search_palette_hit(&self.layout, x, y) {
                if let Some(slot) = ui::search_row_slot_at(&self.layout, x, y) {
                    let query = self.shell.search_query();
                    let results = self.search_index.filter(&query);
                    let capacity = ui::search_result_capacity(&self.layout);
                    let (start, visible) = search::visible_result_range(
                        results.len(),
                        self.shell.search_selection(),
                        capacity,
                    );
                    if slot < visible {
                        let index = start + slot;
                        if let Some(item) = results.get(index).copied() {
                            self.shell.set_search_selection(index);
                            self.activate_search(item.action);
                        }
                    }
                }
            } else {
                self.close_search();
            }
            return;
        }
        if ui::brand_hit(&self.layout, x, y) {
            self.focus.focus(FocusId::new("sidebar-brand"));
            self.sync_focus();
            self.toggle_sidebar();
            return;
        }
        if ui::search_button_hit(&self.layout, x, y) {
            self.focus.focus(FocusId::new("topbar-search"));
            self.sync_focus();
            self.open_search();
            return;
        }
        if let Some(page) = ui::sidebar_hit(&self.layout, x, y) {
            self.focus.focus(ui::page_entry(page).focus);
            self.sync_focus();
            self.navigate(page);
            return;
        }
        if self.scrollbar_hit(x, y) {
            self.begin_scroll_drag(y);
        }
    }

    fn mouse_move(&mut self, px: f32, py: f32) {
        let (x, y) = self.dip_point(px, py);
        if self.dragging_scrollbar {
            self.drag_scrollbar_to(y);
        }
        let previous = self.hover;
        let mut next = HoverState::default();
        if self.dialog.is_some() {
            if let Some(open) = self.dialog.as_ref() {
                let measured = ui::dialog_layout(&self.layout, &open.dialog);
                next.dialog = Some(measured.hit(x, y));
            }
        } else if self.shell.search_open() {
            let query = self.shell.search_query();
            let results = self.search_index.filter(&query);
            let capacity = ui::search_result_capacity(&self.layout);
            let (start, visible) = search::visible_result_range(
                results.len(),
                self.shell.search_selection(),
                capacity,
            );
            next.search_close = ui::search_close_hit(&self.layout, x, y);
            if let Some(slot) = ui::search_row_slot_at(&self.layout, x, y) {
                if slot < visible {
                    let index = start + slot;
                    if index < results.len() {
                        next.result = Some(index);
                    }
                }
            }
        } else {
            next.page = ui::sidebar_hit(&self.layout, x, y);
            next.brand = ui::brand_hit(&self.layout, x, y);
            next.search = ui::search_button_hit(&self.layout, x, y);
            next.scrollbar = self.dragging_scrollbar || self.scrollbar_hit(x, y);
        }
        if previous != next {
            self.hover = next;
            invalidate(self.window);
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

fn prev_char_boundary(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    if !text.is_char_boundary(index) {
        return index;
    }
    text[..index]
        .char_indices()
        .next_back()
        .map(|(position, _)| position)
        .unwrap_or(0)
}

fn next_char_boundary(text: &str, index: usize) -> usize {
    let index = index.min(text.len());
    if !text.is_char_boundary(index) {
        return index;
    }
    text[index..]
        .chars()
        .next()
        .map(|value| index + value.len_utf8())
        .unwrap_or(index)
}

fn clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let handle = match GetClipboardData(CF_UNICODETEXT.0 as u32) {
            Ok(handle) if !handle.0.is_null() => handle,
            _ => {
                let _ = CloseClipboard();
                return None;
            }
        };
        let global = HGLOBAL(handle.0);
        let pointer = GlobalLock(global);
        if pointer.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let mut units = Vec::new();
        let utf16 = pointer as *const u16;
        for index in 0..4096 {
            let value = *utf16.add(index);
            if value == 0 {
                break;
            }
            units.push(value);
        }
        let _ = GlobalUnlock(global);
        let _ = CloseClipboard();
        Some(String::from_utf16_lossy(&units))
    }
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
                    app.relayout();
                }
            });
            invalidate(hwnd);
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
            let y = y_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.mouse_move(x, y);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.release_drag();
                }
            });
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.dragging_scrollbar = false;
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.wheel(delta);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.key_down(key, ctrl, shift);
                }
            });
            LRESULT(0)
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.char_input(code);
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == MOTION_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_timer();
                    }
                });
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = lparam.0 as *const RECT;
            if !suggested.is_null() {
                let bounds = unsafe { *suggested };
                let width = (bounds.right - bounds.left).max(1);
                let height = (bounds.bottom - bounds.top).max(1);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        bounds.left,
                        bounds.top,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.dpi = new_dpi.max(96);
                    app.relayout();
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.relayout();
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.refresh_system_settings();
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
                    app.navigate(Page::Overview);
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
            APP.with(|state| {
                let taken = state.borrow_mut().take();
                if let Some(app) = taken {
                    if app.timer_on {
                        unsafe {
                            let _ = KillTimer(Some(app.window), MOTION_TIMER_ID);
                        }
                    }
                }
            });
            rail::shutdown();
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
    let dpi_scale = dpi as f32 / 96.0;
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
    let work_width_dip = work_width / dpi_scale;
    let work_height_dip = work_height / dpi_scale;
    let client_width_dip = INITIAL_CLIENT_WIDTH_DIP.min((work_width_dip - 24.0).max(320.0));
    let client_height_dip = INITIAL_CLIENT_HEIGHT_DIP.min((work_height_dip - 24.0).max(240.0));
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut outer = RECT {
        left: 0,
        top: 0,
        right: (client_width_dip * dpi_scale).round() as i32,
        bottom: (client_height_dip * dpi_scale).round() as i32,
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

    let write: IDWriteFactory = match unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) } {
        Ok(write) => write,
        Err(error) => {
            eprintln!(
                "{} could not start: the text factory failed: {error}",
                identity.name
            );
            unsafe {
                let _ = DestroyWindow(window);
            }
            return 1;
        }
    };

    let window_dpi = unsafe { GetDpiForWindow(window) }.max(96);
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut client) };
    let client_width = (client.right - client.left).max(1) as u32;
    let client_height = (client.bottom - client.top).max(1) as u32;
    let size = D2D_SIZE_U {
        width: client_width,
        height: client_height,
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
        dpiX: window_dpi as f32,
        dpiY: window_dpi as f32,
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

    let mut focus = FocusState::new();
    focus.set_order(ui::shell_focus_order());
    let initial_focus = focus.active().map(|id| id.as_str().to_string());
    shell.set_focused_control(initial_focus);
    let reduced = motion::system_reduced_motion();
    shell.set_motion_reduced(reduced);
    let search_index = SearchIndex::build(shell.diagnostic, shell.import_preview.is_some());
    let scale = 96.0 / window_dpi as f32;
    let layout = ui::shell_layout(
        client_width as f32 * scale,
        client_height as f32 * scale,
        shell.sidebar_collapsed(),
    );

    APP.with(|state| {
        *state.borrow_mut() = Some(App {
            window,
            shell: Arc::clone(&shell),
            tray,
            factory,
            target,
            write,
            dpi: window_dpi,
            layout,
            exit_requested: false,
            dragging_scrollbar: false,
            rail_identity: identity.rail,
            focus,
            motion: MotionState::new(reduced),
            timer_on: false,
            started: Instant::now(),
            search_index,
            search_caret: 0,
            dialog: None,
            hover: HoverState::default(),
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
