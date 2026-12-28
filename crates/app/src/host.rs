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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use norlith_core::metrics::{MetricUnit, Provenance, Range};
use norlith_core::motion::Easing;
use norlith_core::settings::{ChartFillDirection, CleanerSettings, RailEdge};
use norlith_core::usage::BatterySessionKind;
use windows::core::{Result, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, InvalidateRect, UpdateWindow, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, GetKeyState, ReleaseCapture, SetCapture, VK_ADD, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_HOME, VK_LEFT, VK_NUMPAD0, VK_OEM_MINUS,
    VK_OEM_PLUS, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsChild, IsIconic, IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, WindowFromPoint, CS_DBLCLKS, IDC_ARROW,
    IDI_APPLICATION, MINMAXINFO, MSG, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETTINGCHANGE, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_THICKFRAME,
};

#[cfg(feature = "product")]
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::alerts::{
    deliver_notifications, local_minute_of_day, AlertStatus, NotificationRequest,
    TrayBalloonNotifier,
};
use crate::history_store::HistoryStore;
#[cfg(feature = "product")]
use crate::process_audit::{self, AuditLog, AuditRecord, AuditResult};
use crate::rail::{self, RailIdentity};
use crate::sampler::telemetry::{TelemetryBundle, TelemetryCollector};
use crate::sampler::Sampler;
use crate::state::{
    normalize_protected_process_name, Page, PageCommand, RecorderServiceState, RecorderSummary,
    RecorderView, Shell, UpdateStatus, WM_APP_CLEAN_DONE, WM_APP_SETTINGS_CHANGED,
    WM_APP_UPDATE_RESULT,
};
use crate::theme;
use crate::tray::{
    Tray, TrayIdentity, WM_APP_TRAY_ACTIVATED, WM_APP_TRAY_CLEAN, WM_APP_TRAY_EXIT,
    WM_APP_TRAY_RECOVERY_FAILED,
};
use crate::ui::a11y::{self, A11yAction, A11yBounds, A11yNode, A11yRole, A11yTree, PendingAction};
use crate::ui::dialogs::{self, Dialog, DialogChoice, DialogCloseReason, DialogHit, DialogKind};
use crate::ui::focus::{FocusId, FocusState, OverlayKind};
use crate::ui::motion::{self, MotionFrame, MotionState};
use crate::ui::pages::{self, Action, PageContext, PageViewState};
use crate::ui::search::{self, SearchAction, SearchIndex, SearchItem, SearchModel, SettingsRow};
use crate::ui::tokens::Tokens;
use crate::ui::widgets::{dropdown_hit, Canvas, DropdownLayout, DROPDOWN_OPTION_HEIGHT};
use crate::ui::{self, ScrollContainer, ShellFrame, ShellLayout};
use crate::usage_store::UsageStore;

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

/// Opens the Windows screen-snipping overlay from this elevated process so
/// Print Screen still reaches a usable capture flow while the window is focused.
fn open_screen_clip() -> std::result::Result<(), String> {
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let uri: Vec<u16> = "ms-screenclip:\0".encode_utf16().collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(verb.as_ptr()),
            PCWSTR::from_raw(uri.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "Screen snipping could not be opened (ShellExecute returned {code})."
        ))
    }
}

/// Brings the first window forward when a later launch asks for it.
pub const WM_APP_BRING_TO_FRONT: u32 = WM_APP + 20;
/// Posted by the rail sheet to open Settings straight at its rail controls.
pub const WM_APP_OPEN_RAIL_CONTROLS: u32 = WM_APP + 23;
/// Probe query for paint counters and motion state. Selectors live in the probe.
const WM_APP_PROBE_STATS: u32 = WM_APP + 21;
/// Posted to the window when a worker process action has finished.
const WM_APP_PROCESS_ACTION_DONE: u32 = WM_APP + 22;

/// Timer id used for the short-lived motion animation ticks.
const MOTION_TIMER_ID: usize = 1;
/// Frame interval while a motion channel has not settled.
const MOTION_FRAME_MS: u32 = 16;
/// Slow timer id for telemetry refresh and local history recording.
const TELEMETRY_TIMER_ID: usize = 2;
/// One-shot timer that starts a toast's exit motion.
const TOAST_TIMER_ID: usize = 3;
/// Timer id for the short live-value tween after a telemetry refresh.
const VALUE_TIMER_ID: usize = 4;
const RAIL_EDIT_TIMER_ID: usize = 5;
/// One-shot delay before committing a single timeline-bar click, so a
/// double-click reset can cancel it first.
const CHART_DRILL_TIMER_ID: usize = 6;
const UPDATE_CLEANUP_DRAIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Pointer movement beyond this DIP distance cancels a pending bar click.
const CHART_DRILL_MOVE_TOLERANCE_DIP: f32 = 4.0;
/// Telemetry cadence defaults to one second and follows the saved update
/// latency setting.
/// Number of telemetry ticks between periodic history flushes; five ticks
/// keeps the worst case near fifty seconds at the slowest latency setting.
const HISTORY_FLUSH_TICKS: u32 = 5;
/// Ticks between storage-pressure checks of the serialized reading history.
const STORAGE_WARNING_CHECK_TICKS: u32 = 60;
/// Seconds without user input after which foreground sessions stop accruing.
const IDLE_FOREGROUND_CUTOFF_SECONDS: u64 = 300;
/// Longest single sample gap credited to a foreground app.
const MAX_USAGE_SAMPLE_GAP_MS: i64 = 60_000;
/// Vertical breathing room kept around a Settings row targeted by search.
const SETTINGS_ROW_SCROLL_MARGIN: f32 = 12.0;
/// Initial client size in DIPs; clamped to the work area on creation.
const INITIAL_CLIENT_WIDTH_DIP: f32 = 1024.0;
const INITIAL_CLIENT_HEIGHT_DIP: f32 = 700.0;
/// Alpha at or below this value skips painting that motion layer.
const MOTION_ALPHA_EPSILON: f32 = 0.001;

/// Standard resizable main-window frame: caption, system menu, minimise,
/// maximise and a drag-resizable border.
fn main_window_style() -> WINDOW_STYLE {
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME
}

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
    Onboarding,
    OnboardingRetention,
    WhatsNew,
    StartCleanup,
    ClearActivity,
    ClearHistory,
    ClearUsage,
    Export {
        range: Range,
        json: bool,
    },
    AcknowledgeAlerts,
    StorageWarning,
    EnableRecorder,
    RemoveRecorder,
    DeleteRecorderData,
    #[cfg(feature = "product")]
    Process,
}

/// In-process foreground and battery tracking state for the usage archive.
#[derive(Default)]
struct UsageTracker {
    foreground: Option<norlith_platform::usage::ForegroundApp>,
    last_foreground_at_ms: Option<i64>,
    battery_kind: Option<BatterySessionKind>,
    last_battery_percent: Option<f64>,
    last_battery_watts: Option<f64>,
    last_battery_capacity_mwh: Option<f64>,
}

/// What closing a modal actually runs after its choice is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialogEffect {
    None,
    Onboarding,
    OnboardingSkipped,
    OnboardingRetention {
        open_settings: bool,
    },
    WhatsNew,
    WhatsNewOpenSettings,
    StartCleanup,
    ClearActivity,
    ClearHistory,
    ClearUsage,
    Export {
        range: Range,
        json: bool,
    },
    AcknowledgeAlerts,
    StorageWarning,
    EnableRecorder,
    RemoveRecorder,
    DeleteRecorderData,
    #[cfg(feature = "product")]
    Process,
}

/// One open modal plus the action its confirm button runs.
struct OpenDialog {
    dialog: Dialog,
    action: DialogAction,
}

/// The last live search overlay frame kept while its exit animation paints.
struct SearchCloseSnapshot {
    query: String,
    results: Vec<SearchItem>,
    selection: usize,
    hovered_result: Option<usize>,
    field_focused: bool,
    close_focused: bool,
    close_hovered: bool,
}

/// One sampled frame of the motion channels the paint path consumes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MotionAlphas {
    pub(crate) page: f32,
    pub(crate) search: f32,
    pub(crate) dialog: f32,
    pub(crate) theme: f32,
}

/// What a sampled alpha means for a paint layer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AlphaDraw {
    Skip,
    Direct,
    Fade(f32),
}

/// One frame's UI state used to build the accessibility tree.
struct A11yFrame<'a> {
    page: Page,
    layout: &'a ShellLayout,
    sidebar_pages: &'a ui::SidebarPages,
    sidebar_collapsed: bool,
    sidebar_scroll: f32,
    active: Option<FocusId>,
    page_hits: &'a [pages::HitRegion],
    search: Option<A11ySearch<'a>>,
    dialog: Option<A11yDialog<'a>>,
    schedule_popup: Option<A11ySchedulePopup>,
    schedule_name: Option<String>,
    chart_controls: Option<A11yChartControls>,
    chart_menu: Option<A11yChartMenu>,
    combo_popup: Option<A11yComboPopup>,
    chart_fill_direction: ChartFillDirection,
}

/// Current chart selector values mirrored into the accessibility tree.
struct A11yChartControls {
    range_value: String,
    presentation_value: String,
    open_menu: Option<pages::ChartMenuKind>,
    inspection: Option<String>,
}

/// One open chart option list mirrored into the accessibility tree.
struct A11yChartMenu {
    layout: DropdownLayout,
    menu: pages::ChartMenuState,
    options: Vec<A11yChartMenuOption>,
}

struct A11yChartMenuOption {
    id: String,
    label: String,
    selected: bool,
}

/// Open Customize Combo popup mirrored into the accessibility tree.
struct A11yComboPopup {
    layout: pages::ComboPopupLayout,
    draft: pages::ComboCustomizeDraft,
}

/// Open Schedule draft popup mirrored into the accessibility tree.
struct A11ySchedulePopup {
    layout: pages::schedule::SchedulePopupLayout,
    draft: crate::state::ScheduleDraft,
    name: String,
}

/// Search overlay state mirrored into the accessibility tree.
struct A11ySearch<'a> {
    query: &'a str,
    results: &'a [SearchItem],
    selection: usize,
}

/// Open modal state mirrored into the accessibility tree.
struct A11yDialog<'a> {
    dialog: &'a Dialog,
    layout: dialogs::DialogLayout,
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
    page_action: Option<pages::Action>,
    schedule_popup: Option<pages::Action>,
    combo_popup: Option<pages::ComboPopupHover>,
}

/// One pending single-click drill-down on a timeline bar, held until the
/// double-click interval has passed without a second press.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PendingChartDrill {
    page: Page,
    start: i64,
    end: i64,
    newest_at: i64,
    earliest_at: Option<i64>,
    down_x: f32,
    down_y: f32,
    released: bool,
}

impl PendingChartDrill {
    fn moved_away(self, x: f32, y: f32) -> bool {
        let dx = x - self.down_x;
        let dy = y - self.down_y;
        !dx.is_finite() || !dy.is_finite() || dx.hypot(dy) > CHART_DRILL_MOVE_TOLERANCE_DIP
    }
}

/// Whether overlays, controls or an active drag block bar drill-down.
fn chart_drill_blocked(overlay_open: bool, control_target: bool, dragging: bool) -> bool {
    overlay_open || control_target || dragging
}

/// Transient pointer drag on a timeline chart's bottom resize handle.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ChartResizeDrag {
    page: Page,
    start_y: f32,
    start_height_dip: u32,
    current_height_dip: u32,
}

impl ChartResizeDrag {
    fn begin(page: Page, start_y: f32, height_dip: u32) -> Self {
        let height_dip = norlith_core::settings::clamp_chart_height_dip(height_dip);
        Self {
            page,
            start_y,
            start_height_dip: height_dip,
            current_height_dip: height_dip,
        }
    }

    fn advance(&mut self, y: f32, view: &mut PageViewState) -> bool {
        let delta_y = if self.start_y.is_finite() && y.is_finite() {
            y - self.start_y
        } else {
            0.0
        };
        let next = pages::chart_height_for_drag(self.start_height_dip, delta_y);
        let drag_changed = next != self.current_height_dip;
        self.current_height_dip = next;
        view.set_chart_height_dip(next) || drag_changed
    }
}

/// Whether a page hit region is a timeline chart's resize drag handle.
#[cfg(feature = "product")]
fn blocked_update_version(
    check: &norlith_core::update::UpdateCheck,
) -> Option<norlith_core::update::ReleaseVersion> {
    let norlith_core::update::UpdateCheck::NewerAvailable { version, .. } = check else {
        return None;
    };
    let program_data = std::env::var_os("PROGRAMDATA")?;
    let root =
        norlith_platform::update::update_root_from_programdata(&program_data.to_string_lossy())?;
    norlith_platform::update_swap::is_update_blocked(&root, *version)
        .ok()
        .filter(|blocked| *blocked)
        .map(|_| *version)
}

#[cfg(not(feature = "product"))]
fn blocked_update_version(
    _check: &norlith_core::update::UpdateCheck,
) -> Option<norlith_core::update::ReleaseVersion> {
    None
}

fn chart_resize_handle_region(page: Page, region: &pages::HitRegion) -> bool {
    pages::chart_height_handle_focus_id(page).is_some_and(|id| region.focus == Some(id))
}

/// Action for one chart selector menu option index.
fn chart_menu_action_at(menu: pages::ChartMenuState, index: usize) -> Option<pages::Action> {
    match menu.kind {
        pages::ChartMenuKind::Range => pages::CHART_RANGE_CHOICES
            .get(index)
            .copied()
            .map(|range| pages::Action::SetRange(menu.page, range)),
        pages::ChartMenuKind::Presentation => pages::presentations_for_page(menu.page)
            .get(index)
            .copied()
            .map(|presentation| pages::Action::SetPresentation(menu.page, presentation)),
    }
}

/// Keyboard result for a chart option list that is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChartMenuKeyOutcome {
    Cancel,
    Tab,
    Highlight(usize),
    Commit(usize),
}

fn chart_menu_key_outcome(key: u16, len: usize, highlighted: usize) -> Option<ChartMenuKeyOutcome> {
    if len == 0 {
        return None;
    }
    let current = highlighted.min(len - 1);
    if key == VK_ESCAPE.0 {
        Some(ChartMenuKeyOutcome::Cancel)
    } else if key == VK_TAB.0 {
        Some(ChartMenuKeyOutcome::Tab)
    } else if key == VK_UP.0 {
        Some(ChartMenuKeyOutcome::Highlight((current + len - 1) % len))
    } else if key == VK_DOWN.0 {
        Some(ChartMenuKeyOutcome::Highlight((current + 1) % len))
    } else if key == VK_HOME.0 {
        Some(ChartMenuKeyOutcome::Highlight(0))
    } else if key == VK_END.0 {
        Some(ChartMenuKeyOutcome::Highlight(len - 1))
    } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
        Some(ChartMenuKeyOutcome::Commit(current))
    } else {
        None
    }
}

/// Finishes an in-progress chart resize drag and returns the page and whether
/// the released height differs from the persisted setting and needs a save.
fn finish_chart_resize(
    drag: &mut Option<ChartResizeDrag>,
    view: &mut PageViewState,
    persisted_height_dip: u32,
) -> Option<(Page, bool)> {
    let drag = drag.take()?;
    let clamped = norlith_core::settings::clamp_chart_height_dip(drag.current_height_dip);
    view.set_chart_height_dip(clamped);
    Some((
        drag.page,
        clamped != norlith_core::settings::clamp_chart_height_dip(persisted_height_dip),
    ))
}

/// Cancels an in-progress chart resize drag after lost capture, reverting the
/// preview to the persisted height; returns the page whose drag was cancelled.
fn cancel_chart_resize(
    drag: &mut Option<ChartResizeDrag>,
    view: &mut PageViewState,
    persisted_height_dip: u32,
) -> Option<Page> {
    let drag = drag.take()?;
    let persisted = norlith_core::settings::clamp_chart_height_dip(persisted_height_dip);
    view.set_chart_height_dip(persisted);
    Some(drag.page)
}

/// Process action requested from a process table row.
#[cfg(feature = "product")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostProcessAction {
    Start,
    Stop,
    Restart,
    RestartExplorer,
}

#[cfg(feature = "product")]
impl HostProcessAction {
    fn platform(self) -> norlith_platform::process::ProcessAction {
        match self {
            HostProcessAction::Start => norlith_platform::process::ProcessAction::Start,
            HostProcessAction::Stop => norlith_platform::process::ProcessAction::Stop,
            HostProcessAction::Restart => norlith_platform::process::ProcessAction::Restart,
            HostProcessAction::RestartExplorer => {
                norlith_platform::process::ProcessAction::RestartExplorer
            }
        }
    }

    fn audit_name(self) -> &'static str {
        match self {
            HostProcessAction::Start => "start",
            HostProcessAction::Stop => "stop",
            HostProcessAction::Restart => "restart",
            HostProcessAction::RestartExplorer => "restart_explorer",
        }
    }

    fn progress_label(self) -> &'static str {
        match self {
            HostProcessAction::Start => "Starting",
            HostProcessAction::Stop => "Stopping",
            HostProcessAction::Restart => "Restarting",
            HostProcessAction::RestartExplorer => "Restarting",
        }
    }

    fn failure_label(self) -> &'static str {
        match self {
            HostProcessAction::Start => "Start",
            HostProcessAction::Stop => "Stop",
            HostProcessAction::Restart => "Restart",
            HostProcessAction::RestartExplorer => "Restart Explorer",
        }
    }
}

/// Facts confirmed by the user, rechecked when the modal is accepted.
#[cfg(feature = "product")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingProcessAction {
    action: HostProcessAction,
    action_id: String,
    pid: u32,
    process_name: String,
    executable_path: String,
    creation_time_100ns: u64,
}

/// What the window owns while it is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScaleSlider {
    AppUi,
    AppText,
    RailText,
}

struct App {
    window: HWND,
    shell: Arc<Shell>,
    tray: Option<Tray>,
    factory: ID2D1Factory,
    target: ID2D1HwndRenderTarget,
    write: IDWriteFactory,
    dpi: u32,
    ui_scale: f32,
    layout: ShellLayout,
    exit_requested: bool,
    dragging_scrollbar: bool,
    chart_menu_scroll_drag: bool,
    dragging_rail_size: bool,
    dragging_rail_position: bool,
    dragging_app_ui_scale: bool,
    dragging_app_text_scale: bool,
    dragging_rail_text_scale: bool,
    chart_resize_drag: Option<ChartResizeDrag>,
    pending_chart_drill: Option<PendingChartDrill>,
    rail_preview_grab: f32,
    rail_identity: RailIdentity,
    focus: FocusState,
    motion: MotionState,
    a11y: a11y::A11yProvider,
    timer_on: bool,
    window_shown: bool,
    started: Instant,
    search_index: SearchIndex,
    search_caret: usize,
    dialog: Option<OpenDialog>,
    closing_dialog: Option<Dialog>,
    closing_search: Option<SearchCloseSnapshot>,
    hover: HoverState,
    mouse: Option<(f32, f32)>,
    pressed_action: Option<Action>,
    sampler: Sampler,
    telemetry_collector: TelemetryCollector,
    telemetry: TelemetryBundle,
    history: HistoryStore,
    usage: UsageStore,
    usage_dirty: bool,
    usage_tracker: UsageTracker,
    page_view: PageViewState,
    telemetry_timer_on: bool,
    telemetry_ticks: u32,
    history_dirty: bool,
    history_flush_in_flight: Arc<AtomicBool>,
    history_flush_thread: Option<JoinHandle<()>>,
    rail_edit_pending: bool,
    preview_enabled: Option<bool>,
    alert_motion_key: String,
    cleanup_was_running: bool,
    search_selection_seen: Option<usize>,
    previous_telemetry: Option<TelemetryBundle>,
    value_tween_started: Option<u64>,
    value_timer_on: bool,
    theme_blend_from: Option<Tokens>,
    last_status_seen: String,
    toast_text: String,
    toast_exiting: bool,
    storage_warning_shown: bool,
    paint_count: usize,
    telemetry_paint_count: usize,
    animation_paint_count: usize,
    telemetry_paint_pending: bool,
    #[cfg(feature = "product")]
    process_audit: AuditLog,
    #[cfg(feature = "product")]
    pending_process_action: Option<PendingProcessAction>,
}

impl App {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Current sidebar visibility and runtime discrete adapter label.
    fn sidebar_pages(&self) -> ui::SidebarPages {
        ui::SidebarPages::from_discrete_name(self.telemetry.discrete_gpu.primary_name())
    }

    /// Search results for the current visible pages and runtime labels.
    fn filter_search(&self, query: &str) -> Vec<SearchItem> {
        let pages = self.sidebar_pages();
        self.search_index.filter_for(query, &pages)
    }

    fn current_dpi(&self) -> u32 {
        let dpi = unsafe { GetDpiForWindow(self.window) };
        if dpi == 0 {
            96
        } else {
            dpi
        }
    }

    /// Whether motion may paint now: visible, not minimized, and not fully
    /// covered by another window at the client centre.
    fn window_motion_allowed(&self) -> bool {
        unsafe {
            if !IsWindowVisible(self.window).as_bool() || IsIconic(self.window).as_bool() {
                return false;
            }
            let mut client = RECT::default();
            if GetClientRect(self.window, &mut client).is_err() {
                return false;
            }
            let mut center = POINT {
                x: (client.right - client.left) / 2,
                y: (client.bottom - client.top) / 2,
            };
            if !ClientToScreen(self.window, &mut center).as_bool() {
                return true;
            }
            let hit = WindowFromPoint(center);
            hit.0.is_null() || hit == self.window || IsChild(self.window, hit).as_bool()
        }
    }

    fn cancel_value_tween(&mut self) {
        self.previous_telemetry = None;
        self.value_tween_started = None;
        self.motion.set(motion::VALUE, 1.0);
        if self.value_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.window), VALUE_TIMER_ID);
            }
        }
        self.value_timer_on = false;
    }

    fn page_context<'a>(
        &'a self,
        page: Page,
        tokens: &'a Tokens,
        layout: &'a ShellLayout,
        viewport: D2D_RECT_F,
        scroll_offset: f32,
    ) -> PageContext<'a> {
        let overlay_active = self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some();
        let viewport_width = (viewport.right - viewport.left).max(0.0);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        PageContext {
            page,
            shell: self.shell.as_ref(),
            telemetry: &self.telemetry,
            previous_telemetry: self.previous_telemetry.as_ref(),
            value_tween: self.value_tween_factor(self.now_ms()),
            history: &self.history,
            tokens,
            layout,
            viewport,
            viewport_width,
            viewport_height,
            content_width: pages::page_content_width(viewport),
            scroll_offset,
            motion: &self.motion,
            now_ms: self.now_ms(),
            hover: if overlay_active {
                None
            } else {
                self.hover.page_action
            },
            mouse: if overlay_active { None } else { self.mouse },
            pressed_action: if overlay_active {
                None
            } else {
                self.pressed_action
            },
            focused: self.focus.active(),
            view: &self.page_view,
        }
    }

    /// Writes the per-page chart selections, Live durations and height to settings.
    fn persist_chart_view(&self) {
        let chart_selections = self.page_view.chart_selections();
        let chart_combo_styles = self.page_view.chart_combo_styles();
        let chart_zooms = self.page_view.chart_zooms();
        let chart_live_window_seconds = self.page_view.chart_live_windows();
        let chart_height_dip = self.page_view.chart_height_dip();
        if let Err(error) = self.shell.settings.change(|settings| CleanerSettings {
            chart_selections,
            chart_combo_styles,
            chart_zooms,
            chart_live_window_seconds,
            chart_height_dip,
            ..settings.clone()
        }) {
            self.shell
                .set_status(format!("The change could not be saved: {error}"));
        }
    }

    fn chart_menu_layout_current(&self, menu: &pages::ChartMenuState) -> Option<DropdownLayout> {
        let page = self.shell.current_page();
        if menu.page != page || !pages::has_timeline_chart(page) {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let offset = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(page),
            content_height,
            viewport_height,
        );
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        let controls = pages::chart_controls_for_context(&context)?;
        Some(pages::chart_menu_layout_for(&context, &controls, menu))
    }

    fn chart_menu_option_at(&self, menu: &pages::ChartMenuState, x: f32, y: f32) -> Option<usize> {
        let layout = self.chart_menu_layout_current(menu)?;
        dropdown_hit(&layout, x, y)
    }

    fn chart_menu_scrollbar_at(&self, menu: &pages::ChartMenuState, x: f32, y: f32) -> bool {
        let Some(layout) = self.chart_menu_layout_current(menu) else {
            return false;
        };
        let Some(geometry) = pages::chart_menu_scrollbar(&layout) else {
            return false;
        };
        crate::ui::widgets::contains(geometry.track, x, y)
    }

    fn begin_chart_menu_scroll_drag(&mut self, y: f32) {
        let Some(menu) = self.shell.chart_menu() else {
            return;
        };
        let Some(layout) = self.chart_menu_layout_current(&menu) else {
            return;
        };
        if pages::chart_menu_scrollbar(&layout).is_none() {
            return;
        }
        self.chart_menu_scroll_drag = true;
        unsafe {
            let _ = SetCapture(self.window);
        }
        self.drag_chart_menu_scroll_to(y);
    }

    fn drag_chart_menu_scroll_to(&mut self, y: f32) {
        if !self.chart_menu_scroll_drag {
            return;
        }
        let Some(menu) = self.shell.chart_menu() else {
            return;
        };
        let Some(layout) = self.chart_menu_layout_current(&menu) else {
            return;
        };
        let start = pages::chart_menu_scroll_start_at(&layout, y);
        if start != menu.scroll_start {
            let mut next = menu;
            next.scroll_start = start;
            self.shell.set_chart_menu(Some(next));
            invalidate(self.window);
        }
    }

    fn ensure_chart_menu_highlight_visible(&mut self) {
        let Some(menu) = self.shell.chart_menu() else {
            return;
        };
        let Some(layout) = self.chart_menu_layout_current(&menu) else {
            return;
        };
        let visible = (crate::ui::widgets::height(layout.list) / DROPDOWN_OPTION_HEIGHT)
            .floor()
            .max(1.0) as usize;
        let mut menu = menu;
        if menu.highlighted < menu.scroll_start {
            menu.scroll_start = menu.highlighted;
        } else if menu.highlighted >= menu.scroll_start + visible {
            menu.scroll_start = menu.highlighted + 1 - visible;
        }
        self.shell.set_chart_menu(Some(menu));
    }

    fn restore_chart_field_focus(&mut self, page: Page, kind: pages::ChartMenuKind) {
        let focus = match kind {
            pages::ChartMenuKind::Range => pages::range_focus_id(page),
            pages::ChartMenuKind::Presentation => pages::presentation_focus_id(page),
        };
        if let Some(focus) = focus {
            if self.focus.focus(focus) {
                self.sync_focus();
                return;
            }
        }
        self.sync_a11y();
    }

    fn open_chart_menu(&mut self, page: Page, kind: pages::ChartMenuKind) {
        self.cancel_pending_chart_drill();
        if page != self.shell.current_page()
            || self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some()
        {
            return;
        }
        let selected = pages::chart_menu_selected_index(&self.page_view, page, kind);
        let next = pages::open_chart_menu_state(self.shell.chart_menu(), page, kind, selected);
        self.shell.set_chart_menu(next);
        self.hover.page_action = None;
        if next.is_some() {
            self.ensure_chart_menu_highlight_visible();
            self.restore_chart_field_focus(page, kind);
        } else {
            self.sync_a11y();
        }
        invalidate(self.window);
    }

    fn close_chart_menu(&mut self) {
        if self.shell.chart_menu().is_some() {
            self.shell.set_chart_menu(None);
            self.hover.page_action = None;
            self.sync_a11y();
            invalidate(self.window);
        }
    }

    fn set_chart_menu_highlight(&mut self, menu: pages::ChartMenuState) {
        self.shell.set_chart_menu(Some(menu));
        self.ensure_chart_menu_highlight_visible();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn commit_chart_menu_highlight(&mut self) {
        let Some(menu) = self.shell.chart_menu() else {
            return;
        };
        if let Some(action) = chart_menu_action_at(menu, menu.highlighted) {
            self.activate_page_action(action);
        } else {
            self.close_chart_menu();
        }
    }

    fn combo_popup_layout_current(
        &self,
    ) -> Option<(pages::ComboCustomizeDraft, pages::ComboPopupLayout)> {
        let draft = self.shell.combo_customize()?;
        let layout = pages::combo_popup_layout(ui::window_bounds(&self.layout), &draft);
        Some((draft, layout))
    }

    fn store_combo_draft(&mut self, draft: pages::ComboCustomizeDraft) {
        self.shell.set_combo_customize(Some(draft));
        self.sync_a11y();
        invalidate(self.window);
    }

    fn restore_presentation_focus(&mut self, page: Page) {
        let _ = self.focus.close_overlay_of(OverlayKind::Dialog);
        self.refresh_chart_focus_order();
        if let Some(focus) = pages::presentation_focus_id(page) {
            self.focus.focus(focus);
        }
        self.sync_focus();
    }

    fn open_combo_customize(&mut self, page: Page) {
        self.cancel_pending_chart_drill();
        if page != self.shell.current_page()
            || self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
        {
            return;
        }
        let previous = self.page_view.presentation(page);
        let styles = self.page_view.combo_styles(page).to_vec();
        let Some(draft) = pages::ComboCustomizeDraft::new(page, &styles, previous) else {
            return;
        };
        self.shell.set_chart_menu(None);
        self.page_view
            .set_presentation(page, crate::ui::charts::ChartPresentation::Combo);
        while self.focus.overlay_depth() > 0 {
            let _ = self.focus.close_overlay();
        }
        if !self.focus.open_overlay(
            OverlayKind::Dialog,
            pages::combo_popup_focus_order(draft.rows.len()),
        ) {
            self.page_view.set_presentation(page, previous);
            return;
        }
        if let Some(first) = pages::combo_row_focus_id(0) {
            self.focus.focus(first);
        }
        self.shell.set_combo_customize(Some(draft));
        self.hover = HoverState::default();
        self.pressed_action = None;
        self.restart_chart_motion();
        self.sync_focus();
        invalidate(self.window);
    }

    fn open_combo_row(&mut self, row: usize) {
        let Some(mut draft) = self.shell.combo_customize() else {
            return;
        };
        draft.open_row(row);
        pages::combo_popup_ensure_row_visible(ui::window_bounds(&self.layout), &mut draft, row);
        self.store_combo_draft(draft);
    }

    fn reset_combo_customize(&mut self) {
        let Some(mut draft) = self.shell.combo_customize() else {
            return;
        };
        draft.reset_to_default();
        self.store_combo_draft(draft);
    }

    fn commit_combo_choice(&mut self, row: usize, index: usize) {
        let Some(mut draft) = self.shell.combo_customize() else {
            return;
        };
        if draft.commit_choice(row, index) {
            self.store_combo_draft(draft);
        }
    }

    fn cancel_combo_customize(&mut self) {
        let Some(draft) = self.shell.combo_customize() else {
            return;
        };
        pages::cancel_combo_customize(&mut self.page_view, &draft);
        self.shell.set_combo_customize(None);
        self.restore_presentation_focus(draft.page);
        self.hover = HoverState::default();
        self.pressed_action = None;
        self.restart_chart_motion();
        invalidate(self.window);
    }

    fn apply_combo_customize(&mut self) {
        let Some(draft) = self.shell.combo_customize() else {
            return;
        };
        if !pages::apply_combo_customize(&mut self.page_view, &draft) {
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        self.shell.set_combo_customize(None);
        self.persist_chart_view();
        self.restore_presentation_focus(draft.page);
        self.hover = HoverState::default();
        self.pressed_action = None;
        self.restart_chart_motion();
        invalidate(self.window);
    }

    fn scroll_combo_focus_row_into_view(&mut self) {
        let Some(active) = self.focus.active() else {
            return;
        };
        let Some(row) = pages::combo_row_index_for_focus(active.as_str()) else {
            return;
        };
        let Some(mut draft) = self.shell.combo_customize() else {
            return;
        };
        pages::combo_popup_ensure_row_visible(ui::window_bounds(&self.layout), &mut draft, row);
        self.shell.set_combo_customize(Some(draft));
        self.sync_a11y();
    }

    fn activate_combo_popup_focus(&mut self) {
        let Some(active) = self.focus.active() else {
            return;
        };
        if active == pages::COMBO_RESET_FOCUS {
            self.reset_combo_customize();
        } else if active == pages::COMBO_CANCEL_FOCUS {
            self.cancel_combo_customize();
        } else if active == pages::COMBO_APPLY_FOCUS {
            self.apply_combo_customize();
        } else if let Some(row) = pages::combo_row_index_for_focus(active.as_str()) {
            self.open_combo_row(row);
        }
    }

    fn combo_popup_key_down(&mut self, key: u16, ctrl: bool, shift: bool) {
        let Some(draft) = self.shell.combo_customize() else {
            return;
        };
        if !ctrl && key == VK_ESCAPE.0 {
            let mut draft = draft;
            if draft.escape() {
                self.store_combo_draft(draft);
            } else {
                self.cancel_combo_customize();
            }
            return;
        }
        if let Some(row) = draft.active_row {
            if !ctrl && (key == VK_UP.0 || key == VK_DOWN.0) {
                let mut draft = draft;
                draft.move_layer_highlight(if key == VK_UP.0 { -1 } else { 1 });
                self.store_combo_draft(draft);
                return;
            }
            if !ctrl && (key == VK_RETURN.0 || key == VK_SPACE.0) {
                let mut draft = draft;
                if draft.commit_layer_highlight() {
                    self.store_combo_draft(draft);
                }
                return;
            }
            if key == VK_TAB.0 {
                let mut draft = draft;
                draft.close_row_list();
                self.store_combo_draft(draft);
                self.move_focus(if shift { -1 } else { 1 });
                self.scroll_combo_focus_row_into_view();
                return;
            }
            return;
        }
        if key == VK_TAB.0 {
            self.move_focus(if shift { -1 } else { 1 });
            self.scroll_combo_focus_row_into_view();
        } else if !ctrl && (key == VK_RETURN.0 || key == VK_SPACE.0) {
            self.activate_combo_popup_focus();
        }
    }

    fn apply_combo_popup_a11y(&mut self, id: &str, action: A11yAction) {
        if let Some((row, option)) = pages::parse_combo_style_option_id(id) {
            match action {
                A11yAction::Invoke | A11yAction::Select => {
                    if let Some(focus) = pages::combo_row_focus_id(row) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                        }
                    }
                    self.commit_combo_choice(row, option);
                }
                A11yAction::SetFocus => {
                    if let Some(focus) = pages::combo_row_focus_id(row) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                            invalidate(self.window);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if let Some(row) = pages::combo_row_index_for_focus(id) {
            match action {
                A11yAction::Invoke | A11yAction::Select | A11yAction::Expand => {
                    if let Some(focus) = pages::combo_row_focus_id(row) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                        }
                    }
                    self.open_combo_row(row);
                }
                A11yAction::Collapse => {
                    if let Some(focus) = pages::combo_row_focus_id(row) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                        }
                    }
                    if let Some(mut draft) = self.shell.combo_customize() {
                        if draft.active_row == Some(row) {
                            draft.close_row_list();
                            self.store_combo_draft(draft);
                        }
                    }
                }
                A11yAction::SetFocus => {
                    if let Some(focus) = pages::combo_row_focus_id(row) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                            invalidate(self.window);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        let footer = if id == pages::COMBO_RESET_FOCUS.as_str() {
            Some((pages::COMBO_RESET_FOCUS, 0u8))
        } else if id == pages::COMBO_CANCEL_FOCUS.as_str() {
            Some((pages::COMBO_CANCEL_FOCUS, 1))
        } else if id == pages::COMBO_APPLY_FOCUS.as_str() {
            Some((pages::COMBO_APPLY_FOCUS, 2))
        } else {
            None
        };
        let Some((focus, which)) = footer else {
            return;
        };
        match action {
            A11yAction::Invoke | A11yAction::Select => {
                if self.focus.focus(focus) {
                    self.sync_focus();
                }
                match which {
                    0 => self.reset_combo_customize(),
                    1 => self.cancel_combo_customize(),
                    _ => self.apply_combo_customize(),
                }
            }
            A11yAction::SetFocus => {
                if self.focus.focus(focus) {
                    self.sync_focus();
                    invalidate(self.window);
                }
            }
            _ => {}
        }
    }

    fn newest_chart_time(&self) -> i64 {
        pages::newest_chart_time(self.telemetry.captured_at, &self.history)
    }

    /// Keeps the page focus order aligned with the Resume control's presence.
    fn refresh_chart_focus_order(&mut self) {
        if self.focus.overlay_depth() == 0 {
            let page = self.shell.current_page();
            let sidebar_pages = self.sidebar_pages();
            self.focus.set_order(base_focus_order_for_section(
                page,
                &sidebar_pages,
                self.page_view.is_inspecting(page),
                self.shell.settings_section(),
            ));
        }
    }

    fn measured_content_height(&self, page: Page, tokens: &Tokens) -> f32 {
        let viewport = ui::content_viewport(&self.layout);
        let offset = self.shell.scroll_offset(page);
        let context = self.page_context(page, tokens, &self.layout, viewport, offset);
        pages::content_height(&context)
    }

    fn page_a11y_hits(&self) -> Vec<pages::HitRegion> {
        let page = self.shell.current_page();
        if matches!(pages::surface(page), pages::PageSurface::Placeholder) {
            return Vec::new();
        }
        let viewport = ui::content_viewport(&self.layout);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let offset = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(page),
            content_height,
            viewport_height,
        );
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        pages::hit_regions(&context)
    }

    fn sync_a11y(&self) {
        let page = self.shell.current_page();
        let query = self.shell.search_query();
        let search_open = self.shell.search_open();
        let search_results = if search_open {
            self.filter_search(&query)
        } else {
            Vec::new()
        };
        let page_hits = self.page_a11y_hits();
        let search = if search_open {
            Some(A11ySearch {
                query: &query,
                results: &search_results,
                selection: self.shell.search_selection(),
            })
        } else {
            None
        };
        let dialog = self.dialog.as_ref().map(|open| A11yDialog {
            dialog: &open.dialog,
            layout: ui::dialog_layout(&self.layout, &open.dialog),
        });
        let schedule_popup = self.shell.schedule_draft().map(|draft| {
            let layout = pages::schedule::popup_layout(
                ui::window_bounds(&self.layout),
                draft.schedule.trigger,
            );
            let name = if self.shell.schedule_name_editing() {
                self.shell
                    .schedule_name_draft()
                    .unwrap_or_else(|| draft.schedule.name.clone())
            } else {
                draft.schedule.name.clone()
            };
            A11ySchedulePopup {
                layout,
                draft,
                name,
            }
        });
        let schedule_name = if page == Page::Schedule {
            self.shell
                .schedule_name_draft()
                .or_else(|| self.shell.schedule_draft().map(|draft| draft.schedule.name))
                .or_else(|| self.shell.selected_schedule().map(|schedule| schedule.name))
        } else {
            None
        };
        let inspection = if pages::has_timeline_chart(page) {
            pages::chart_inspection_text(page, &self.page_view, self.newest_chart_time())
        } else {
            None
        };
        let chart_controls = if pages::has_timeline_chart(page) {
            Some(A11yChartControls {
                range_value: pages::range_selector_label(
                    self.page_view.range(page),
                    self.page_view.live_window_seconds(page),
                ),
                presentation_value: pages::presentation_selector_label(
                    self.page_view.presentation(page),
                )
                .to_string(),
                open_menu: self
                    .shell
                    .chart_menu()
                    .filter(|menu| menu.page == page)
                    .map(|menu| menu.kind),
                inspection,
            })
        } else {
            None
        };
        let chart_menu = self
            .shell
            .chart_menu()
            .filter(|menu| menu.page == page)
            .and_then(|menu| {
                let viewport = ui::content_viewport(&self.layout);
                let system_light = theme::system_is_light();
                let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
                let content_height = self.measured_content_height(page, &tokens);
                let viewport_height = (viewport.bottom - viewport.top).max(0.0);
                let offset = ui::widgets::clamp_scroll_offset(
                    self.shell.scroll_offset(page),
                    content_height,
                    viewport_height,
                );
                let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
                let controls = pages::chart_controls_for_context(&context)?;
                let layout = pages::chart_menu_layout_for(&context, &controls, &menu);
                let options = pages::chart_menu_entries(&context, menu.kind)
                    .into_iter()
                    .map(|(action, label)| {
                        let selected = match action {
                            pages::Action::SetRange(_, range) => {
                                range == self.page_view.range(page)
                            }
                            pages::Action::SetPresentation(_, presentation) => {
                                presentation == self.page_view.presentation(page)
                            }
                            _ => false,
                        };
                        let id = match action {
                            pages::Action::SetRange(_, range) => {
                                pages::range_option_id(page, range)
                            }
                            pages::Action::SetPresentation(_, presentation) => {
                                pages::presentation_option_id(page, presentation)
                            }
                            _ => String::new(),
                        };
                        A11yChartMenuOption {
                            id,
                            label,
                            selected,
                        }
                    })
                    .collect();
                Some(A11yChartMenu {
                    layout,
                    menu,
                    options,
                })
            });
        let combo_popup = self.shell.combo_customize().map(|draft| {
            let layout = pages::combo_popup_layout(ui::window_bounds(&self.layout), &draft);
            A11yComboPopup { layout, draft }
        });
        let sidebar_pages = self.sidebar_pages();
        let frame = A11yFrame {
            page,
            layout: &self.layout,
            sidebar_pages: &sidebar_pages,
            sidebar_collapsed: self.shell.sidebar_collapsed(),
            sidebar_scroll: self.shell.sidebar_scroll(),
            active: self.focus.active(),
            page_hits: &page_hits,
            search,
            dialog,
            schedule_popup,
            schedule_name,
            chart_controls,
            chart_menu,
            combo_popup,
            chart_fill_direction: self.shell.current_settings().chart_fill_direction,
        };
        let tree =
            build_a11y_tree_scaled(&frame, self.dpi, client_origin(self.window), self.ui_scale);
        self.a11y.replace_tree(tree);
    }

    fn drain_a11y_actions(&mut self) {
        let mut requests = Vec::new();
        while let Some(request) = self.a11y.pending_request() {
            requests.push(request);
            if requests.len() >= 32 {
                break;
            }
        }
        for request in requests {
            self.apply_a11y_action(&request);
        }
    }

    fn apply_a11y_action(&mut self, request: &PendingAction) {
        let id = request.node_id.as_str();
        let action = request.action;
        if self.shell.combo_customize().is_some() {
            self.apply_combo_popup_a11y(id, action);
            return;
        }
        if self.dialog.is_some() {
            let dialog_focus = match id {
                value if value == dialogs::DIALOG_CONFIRM_ID.as_str() => {
                    Some(dialogs::DIALOG_CONFIRM_ID)
                }
                value if value == dialogs::DIALOG_CANCEL_ID.as_str() => {
                    Some(dialogs::DIALOG_CANCEL_ID)
                }
                value if value == dialogs::DIALOG_CLOSE_ID.as_str() => {
                    Some(dialogs::DIALOG_CLOSE_ID)
                }
                _ => None,
            };
            let Some(focus_id) = dialog_focus else {
                return;
            };
            match action {
                A11yAction::Invoke | A11yAction::Toggle => {
                    if self.focus.focus(focus_id) {
                        self.activate_dialog_focus();
                    }
                }
                A11yAction::SetFocus | A11yAction::Select => {
                    if self.focus.focus(focus_id) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                A11yAction::Expand | A11yAction::Collapse | A11yAction::Scroll => {}
            }
            return;
        }
        if self.shell.schedule_draft_open() {
            let Some(focus) = pages::schedule::popup_focus_by_id(id) else {
                return;
            };
            match action {
                A11yAction::Invoke | A11yAction::Toggle => {
                    if self.focus.focus(focus) {
                        self.activate_schedule_popup_focus();
                    }
                }
                A11yAction::SetFocus | A11yAction::Select => {
                    if self.focus.focus(focus) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                A11yAction::Expand | A11yAction::Collapse | A11yAction::Scroll => {}
            }
            return;
        }
        if self.shell.schedule_name_editing() && id != "page-schedule-name" {
            if !self.commit_schedule_name_edit() {
                self.cancel_schedule_name_edit();
            }
        }
        if self.shell.search_open() {
            if id == search::SEARCH_INPUT_ID.as_str() {
                if matches!(
                    action,
                    A11yAction::Invoke | A11yAction::Select | A11yAction::SetFocus
                ) && self.focus.focus(search::SEARCH_INPUT_ID)
                {
                    self.sync_focus();
                    invalidate(self.window);
                }
                return;
            }
            if id == search::SEARCH_CLOSE_ID.as_str() {
                match action {
                    A11yAction::Invoke | A11yAction::Toggle => self.close_search(),
                    A11yAction::SetFocus | A11yAction::Select => {
                        if self.focus.focus(search::SEARCH_CLOSE_ID) {
                            self.sync_focus();
                            invalidate(self.window);
                        }
                    }
                    _ => {}
                }
                return;
            }
            if let Some(index) = search::result_index_from_node_id(id) {
                let query = self.shell.search_query();
                let results = self.filter_search(&query);
                if index >= results.len() {
                    return;
                }
                match action {
                    A11yAction::Invoke | A11yAction::Select => {
                        self.shell.set_search_selection(index);
                        self.activate_search_selection();
                    }
                    A11yAction::SetFocus => {
                        self.shell.set_search_selection(index);
                        self.sync_a11y();
                        invalidate(self.window);
                    }
                    _ => {}
                }
            }
            return;
        }
        if id == "sidebar-brand" {
            match action {
                A11yAction::Expand => {
                    if self.shell.sidebar_collapsed() {
                        self.toggle_sidebar();
                    }
                }
                A11yAction::Collapse => {
                    if !self.shell.sidebar_collapsed() {
                        self.toggle_sidebar();
                    }
                }
                A11yAction::Invoke | A11yAction::Toggle | A11yAction::Select => {
                    if self.focus.focus(FocusId::new("sidebar-brand")) {
                        self.sync_focus();
                    }
                    self.toggle_sidebar();
                }
                A11yAction::SetFocus => {
                    if self.focus.focus(FocusId::new("sidebar-brand")) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                A11yAction::Scroll => {}
            }
            return;
        }
        if id == "topbar-search" {
            match action {
                A11yAction::Invoke | A11yAction::Toggle | A11yAction::Select => {
                    if self.focus.focus(FocusId::new("topbar-search")) {
                        self.sync_focus();
                    }
                    self.open_search();
                }
                A11yAction::SetFocus => {
                    if self.focus.focus(FocusId::new("topbar-search")) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                _ => {}
            }
            return;
        }
        if let Some(page) = a11y_page_for_node(id) {
            match action {
                A11yAction::Invoke | A11yAction::Select => self.navigate(page),
                A11yAction::SetFocus => {
                    if self.focus.focus(ui::page_entry(page).focus) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                _ => {}
            }
            return;
        }
        if let Some(menu) = self.shell.chart_menu() {
            if let Some(chart_action) = pages::chart_menu_action_for_id(menu.page, menu.kind, id) {
                match action {
                    A11yAction::Invoke | A11yAction::Select => {
                        self.activate_page_action(chart_action);
                    }
                    A11yAction::SetFocus => {
                        if let Some(index) =
                            pages::chart_menu_option_index_for_id(menu.page, menu.kind, id)
                        {
                            let next = pages::set_chart_menu_highlight(menu, index);
                            self.set_chart_menu_highlight(next);
                        } else {
                            self.restore_chart_field_focus(menu.page, menu.kind);
                        }
                        invalidate(self.window);
                    }
                    _ => {}
                }
                return;
            }
        }
        if let Some(entry) = pages::focus_entries(self.shell.current_page())
            .iter()
            .find(|entry| entry.focus.as_str() == id)
        {
            match action {
                A11yAction::Invoke | A11yAction::Select | A11yAction::Expand => {
                    if self.focus.focus(entry.focus) {
                        self.sync_focus();
                        self.activate_base_focus();
                    }
                }
                A11yAction::Collapse => {
                    if self.focus.focus(entry.focus) {
                        self.shell.set_chart_menu(None);
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                A11yAction::SetFocus => {
                    if self.focus.focus(entry.focus) {
                        self.sync_focus();
                        invalidate(self.window);
                    }
                }
                _ => {}
            }
        }
    }

    fn refresh_telemetry(&mut self) {
        self.refresh_telemetry_with_paint(true);
    }

    fn value_tween_factor(&self, now: u64) -> f32 {
        if self.motion.reduced() {
            return 1.0;
        }
        clamp_alpha(self.motion.sample(motion::VALUE, now).unwrap_or(1.0))
    }

    fn on_value_timer(&mut self) {
        self.drain_a11y_actions();
        if !self.window_motion_allowed() {
            self.cancel_value_tween();
            return;
        }
        let now = self.now_ms();
        let done = self.value_tween_started.map_or(true, |start| {
            now.saturating_sub(start) >= u64::from(motion::DURATION_BLEND)
        });
        if done {
            self.value_tween_started = None;
            self.previous_telemetry = None;
            self.motion.set(motion::VALUE, 1.0);
            if self.value_timer_on {
                unsafe {
                    let _ = KillTimer(Some(self.window), VALUE_TIMER_ID);
                }
            }
            self.value_timer_on = false;
            self.telemetry_paint_pending = true;
        }
        invalidate(self.window);
    }

    fn record_usage_samples(&mut self, bundle: &TelemetryBundle) -> bool {
        let mut changed = record_usage_metrics(bundle, &mut self.usage);
        let observation = norlith_platform::usage::observe();
        let now_ms = crate::activity_store::system_time_to_unix_ms(SystemTime::now()) as i64;
        let idle_allows = observation
            .idle_seconds
            .map_or(true, |seconds| seconds <= IDLE_FOREGROUND_CUTOFF_SECONDS);
        let active = if idle_allows {
            observation.foreground
        } else {
            None
        };
        match active {
            Some(app) => {
                let same = self
                    .usage_tracker
                    .foreground
                    .as_ref()
                    .map_or(false, |current| {
                        current.pid == app.pid
                            && current
                                .executable_path
                                .eq_ignore_ascii_case(&app.executable_path)
                    });
                let delta_ms = self
                    .usage_tracker
                    .last_foreground_at_ms
                    .map(|previous| {
                        now_ms
                            .saturating_sub(previous)
                            .clamp(0, MAX_USAGE_SAMPLE_GAP_MS) as u64
                    })
                    .unwrap_or(0);
                if !same || delta_ms > 0 {
                    let credited = if same { delta_ms } else { 0 };
                    if self.usage.record_foreground_sample(
                        &app.executable_path,
                        &app.display_name,
                        now_ms,
                        credited,
                        !same,
                    ) {
                        changed = true;
                    }
                }
                if let Some(process) = bundle
                    .processes
                    .iter()
                    .find(|process| process.pid == Some(app.pid))
                {
                    if process.working_set.is_available() {
                        let bytes = process.working_set.value.value.max(0.0).round() as u64;
                        if self
                            .usage
                            .record_memory_sample(&app.executable_path, now_ms, bytes)
                        {
                            changed = true;
                        }
                    }
                }
                self.usage_tracker.foreground = Some(app);
                self.usage_tracker.last_foreground_at_ms = Some(now_ms);
            }
            None => {
                if self.usage_tracker.foreground.take().is_some()
                    && self.usage.finish_foreground_session(now_ms)
                {
                    changed = true;
                }
                self.usage_tracker.last_foreground_at_ms = None;
            }
        }

        let battery_kind = if bundle.battery.percent.is_available() {
            match bundle.battery.charging.value.display_value().as_str() {
                "Charging" => Some(BatterySessionKind::Charging),
                "Discharging" => Some(BatterySessionKind::Discharging),
                _ => None,
            }
        } else {
            None
        };
        let percent = bundle
            .battery
            .percent
            .is_available()
            .then(|| bundle.battery.percent.value.value.clamp(0.0, 100.0));
        let watts = bundle
            .battery
            .rate
            .is_available()
            .then(|| bundle.battery.rate.value.value.max(0.0));
        let capacity = parse_capacity_mwh(&bundle.battery.full_capacity.value.display_value());
        match battery_kind {
            Some(kind) => {
                self.usage
                    .record_battery_sample(now_ms, kind, percent, capacity, watts);
                self.usage_tracker.battery_kind = Some(kind);
                self.usage_tracker.last_battery_percent = percent;
                self.usage_tracker.last_battery_watts = watts;
                self.usage_tracker.last_battery_capacity_mwh = capacity;
                changed = true;
            }
            None => {
                if self.usage_tracker.battery_kind.take().is_some() {
                    self.usage.finish_battery_session(
                        now_ms,
                        percent.or(self.usage_tracker.last_battery_percent),
                        capacity.or(self.usage_tracker.last_battery_capacity_mwh),
                        watts.or(self.usage_tracker.last_battery_watts),
                    );
                    changed = true;
                }
            }
        }
        if changed {
            self.shell.set_usage_archive(self.usage.snapshot());
        }
        changed
    }

    fn refresh_telemetry_with_paint(&mut self, paint: bool) {
        if matches!(self.shell.update_status(), UpdateStatus::Installing(_)) {
            return;
        }
        let bundle = self.telemetry_collector.collect(&mut self.sampler);
        if record_live_samples(&bundle, &mut self.history) {
            self.history_dirty = true;
        }
        if self.record_usage_samples(&bundle) {
            self.usage_dirty = true;
        }
        if paint {
            let now = self.now_ms();
            if self.motion.reduced() {
                self.cancel_value_tween();
            } else {
                self.previous_telemetry = Some(self.telemetry.clone());
                self.value_tween_started = Some(now);
                self.motion.set(motion::VALUE, 0.0);
                self.motion.retarget(
                    motion::VALUE,
                    1.0,
                    now,
                    motion::DURATION_BLEND,
                    Easing::Decelerate,
                );
                if !self.value_timer_on {
                    let id = unsafe {
                        SetTimer(Some(self.window), VALUE_TIMER_ID, MOTION_FRAME_MS, None)
                    };
                    self.value_timer_on = id != 0;
                }
                if !self.value_timer_on {
                    self.cancel_value_tween();
                }
            }
        }
        self.telemetry = bundle;
        if self.shell.current_page() == Page::DiscreteGpu
            && self.telemetry.discrete_gpu.primary_name().is_none()
        {
            self.navigate(Page::Gpu);
        }
        self.evaluate_live_alerts();
        if paint {
            self.telemetry_paint_pending = true;
            invalidate(self.window);
        }
    }

    fn deliver_alert_notifications(&self, requests: &[NotificationRequest]) {
        if requests.is_empty() {
            return;
        }
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let mut notifier = TrayBalloonNotifier::for_process(tray.hwnd());
        let _ = deliver_notifications(&mut notifier, requests);
    }

    /// Applies the user's chosen reading-history retention policy. Keeping
    /// everything is the default and does nothing; any other policy trims only
    /// entries older than the chosen window and persists the result.
    fn apply_retention_policy(&mut self) {
        let mode = self.shell.current_settings().retention_mode;
        let Some(days) = mode.retention_days() else {
            return;
        };
        let now_ms = crate::activity_store::system_time_to_unix_ms(SystemTime::now()) as i64;
        let cutoff_ms = now_ms.saturating_sub(days.saturating_mul(86_400_000));
        if self.history.prune_before(cutoff_ms) {
            if self.history.is_persistent() {
                let _ = self.history.flush();
            }
            self.history_dirty = false;
        }
    }

    fn maybe_warn_storage_pressure(&mut self) {
        if self.storage_warning_shown || self.dialog.is_some() || self.shell.preview_data() {
            return;
        }
        let bytes = self.history.storage_bytes();
        if bytes < crate::history_store::HISTORY_STORAGE_WARNING_BYTES {
            return;
        }
        self.storage_warning_shown = true;
        let size = crate::history_store::format_storage_size(bytes);
        let mut dialog = Dialog::confirmation(
            "Reading history is using more storage",
            format!(
                "Recorded readings use about {size} on this PC. Nothing was deleted. Change how long readings are kept, or clear them, in Settings."
            ),
            "Open storage settings",
            false,
        );
        dialog.cancel_label = Some("Not now".to_string());
        self.open_dialog(dialog, DialogAction::StorageWarning);
    }

    fn evaluate_live_alerts(&mut self) {
        let now_ms = self.now_ms();
        let output = self
            .shell
            .evaluate_alerts(&self.telemetry, now_ms, local_minute_of_day());
        self.deliver_alert_notifications(&output.notifications);
    }

    fn acknowledge_alerts(&mut self) {
        let requests = self.shell.acknowledge_all_alerts();
        self.deliver_alert_notifications(&requests);
        if requests.is_empty() {
            self.shell.set_status("No active alerts to acknowledge.");
        } else {
            self.shell.set_status("Alerts acknowledged.");
        }
        self.refresh_tooltip();
    }

    fn open_export_dialog(&mut self, range: Range, json: bool) {
        let format = if json { "JSON" } else { "CSV" };
        let dialog = Dialog::export(
            "Export report?",
            "Choose a local file with the Windows Save dialog. Nothing is uploaded.",
            [
                format!("Range: {}", range.name()),
                format!("Format: {format}"),
                "Local cleanup runs and stored history samples are exported.".to_string(),
            ],
        );
        self.open_dialog(dialog, DialogAction::Export { range, json });
    }

    fn live_memory_used_percent(&self) -> Option<f32> {
        let state = self.shell.memory_snapshot();
        if state.error.is_some() {
            return None;
        }
        let snapshot = state.snapshot?;
        if snapshot.total_physical_bytes == 0 {
            return None;
        }
        let percent =
            snapshot.used_physical_bytes() as f32 / snapshot.total_physical_bytes as f32 * 100.0;
        if percent.is_finite() {
            Some(percent.clamp(0.0, 100.0))
        } else {
            None
        }
    }

    fn run_schedule_tick(&mut self, sign_in: bool) {
        if self.exit_requested || matches!(self.shell.update_status(), UpdateStatus::Installing(_))
        {
            return;
        }
        self.shell.refresh_memory();
        let now_ms = self.now_ms();
        let unix_ms = crate::activity_store::system_time_to_unix_ms(SystemTime::now());
        let memory_percent = self.live_memory_used_percent();
        let due = self
            .shell
            .evaluate_schedules(now_ms, unix_ms, memory_percent, sign_in);
        let mut started_any = false;
        for due_schedule in due {
            if self.shell.start_scheduled_cleanup(due_schedule) {
                started_any = true;
            }
        }
        if started_any {
            self.refresh_tooltip();
            invalidate(self.window);
        }
    }

    fn flush_history_periodic(&mut self) {
        let history_wanted = self.history_dirty && self.history.is_persistent();
        let usage_wanted = self.usage_dirty && self.usage.is_persistent();
        if !history_wanted && !usage_wanted {
            self.history_dirty = false;
            self.usage_dirty = false;
            return;
        }
        if self.history_flush_in_flight.load(Ordering::SeqCst) {
            return;
        }
        let history = self.history.clone();
        let usage = self.usage.clone();
        let flag = Arc::clone(&self.history_flush_in_flight);
        flag.store(true, Ordering::SeqCst);
        let handle = std::thread::spawn(move || {
            if history_wanted {
                let _ = history.flush();
            }
            if usage_wanted {
                let _ = usage.flush();
            }
            flag.store(false, Ordering::SeqCst);
        });
        self.history_flush_thread = Some(handle);
        if history_wanted {
            self.history_dirty = false;
        }
        if usage_wanted {
            self.usage_dirty = false;
        }
    }

    fn flush_profile_stores(&mut self) -> std::result::Result<(), String> {
        if let Some(handle) = self.history_flush_thread.take() {
            let _ = handle.join();
        }
        self.history_flush_in_flight.store(false, Ordering::SeqCst);
        if self.history.is_persistent() {
            self.history
                .flush()
                .map_err(|error| format!("Metric history could not be saved: {error}"))?;
        }
        if self.usage.is_persistent() {
            self.usage
                .flush()
                .map_err(|error| format!("Usage history could not be saved: {error}"))?;
        }
        self.history_dirty = false;
        self.usage_dirty = false;
        Ok(())
    }

    /// Stops live sampling timers so an update install can flush the stores
    /// without new samples or usage writes arriving before the process exits.
    fn stop_sampling(&mut self) {
        self.cancel_value_tween();
        let _ = unsafe { KillTimer(Some(self.window), TELEMETRY_TIMER_ID) };
        self.telemetry_timer_on = false;
    }

    fn restart_telemetry_timer(&mut self) {
        let interval = self
            .shell
            .current_settings()
            .update_latency_ms
            .max(norlith_core::settings::UPDATE_LATENCY_MIN_MS);
        let armed = unsafe { SetTimer(Some(self.window), TELEMETRY_TIMER_ID, interval, None) };
        self.telemetry_timer_on = armed != 0;
    }

    fn shutdown_history(&mut self) {
        let _ = self.flush_profile_stores();
    }

    fn page_hit_region(&self, x: f32, y: f32) -> Option<pages::HitRegion> {
        let page = self.shell.current_page();
        let viewport = ui::content_viewport(&self.layout);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let offset = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(page),
            content_height,
            viewport_height,
        );
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        pages::hit_region(&context, x, y)
    }

    fn activate_page_action(&mut self, action: pages::Action) {
        match action {
            pages::Action::SetRange(page, range) => {
                self.shell.set_chart_menu(None);
                let previous = self.page_view.selection(page);
                self.page_view.set_range(page, range);
                if self.page_view.selection(page) != previous {
                    self.persist_chart_view();
                }
                self.refresh_chart_focus_order();
                self.restart_chart_motion();
                self.hover.page_action = None;
                self.sync_a11y();
                invalidate(self.window);
            }
            pages::Action::SetPresentation(page, presentation) => {
                self.shell.set_chart_menu(None);
                if presentation == crate::ui::charts::ChartPresentation::Combo
                    && pages::has_timeline_chart(page)
                {
                    self.open_combo_customize(page);
                    return;
                }
                let previous = self.page_view.selection(page);
                self.page_view.set_presentation(page, presentation);
                if self.page_view.selection(page) != previous {
                    self.persist_chart_view();
                }
                self.restart_chart_motion();
                self.hover.page_action = None;
                self.sync_a11y();
                invalidate(self.window);
            }
            pages::Action::OpenChartMenu(page, kind) => self.open_chart_menu(page, kind),
            pages::Action::CloseChartMenu => self.close_chart_menu(),
            pages::Action::HighlightChartMenu { page, kind, index } => {
                if let Some(menu) = self.shell.chart_menu() {
                    if menu.page == page && menu.kind == kind {
                        let next = pages::set_chart_menu_highlight(menu, index);
                        self.set_chart_menu_highlight(next);
                    }
                }
            }
            pages::Action::Navigate(page) => self.navigate(page),
            pages::Action::RefreshTelemetry => self.refresh_telemetry(),
            pages::Action::TogglePreviewData => {
                self.shell.set_preview_data(!self.shell.preview_data());
                self.sync_a11y();
                invalidate(self.window);
            }
            pages::Action::Command(command) => self.apply_page_command(command),
        }
    }

    /// Routes a page command to dialogs, host-owned history and rail state,
    /// then to the shell for the remaining state changes.
    fn apply_page_command(&mut self, command: PageCommand) {
        match command {
            PageCommand::JumpSettingsSection(section) => {
                if self.shell.current_page() != Page::Settings {
                    self.navigate(Page::Settings);
                }
                self.select_settings_section(section);
            }
            PageCommand::SelectSettingsSection(section) => self.select_settings_section(section),
            PageCommand::ToggleBootRecorder => {
                self.toggle_boot_recorder();
                return;
            }
            PageCommand::StartRecorderService => {
                self.start_recorder_service();
                return;
            }
            PageCommand::StopRecorderService => {
                self.stop_recorder_service();
                return;
            }
            PageCommand::RemoveRecorderRegistration => {
                let dialog = Dialog::confirmation(
                    "Remove the boot recorder service?",
                    "Unregister Norlith Cleaner's recorder service. Recorded machine totals stay on this PC until you delete them separately.",
                    "Remove",
                    true,
                );
                self.open_dialog(dialog, DialogAction::RemoveRecorder);
                return;
            }
            PageCommand::DeleteRecorderData => {
                let dialog = Dialog::confirmation(
                    "Delete recorder data?",
                    "Remove the machine totals recorded before sign-in. This cannot be undone; personal per-account app usage stays unchanged.",
                    "Delete",
                    true,
                );
                self.open_dialog(dialog, DialogAction::DeleteRecorderData);
                return;
            }
            PageCommand::RefreshRecorderStatus => {
                self.refresh_recorder_view(false);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            PageCommand::CheckForUpdates => {
                self.start_update_check();
                return;
            }
            PageCommand::DownloadUpdate => {
                self.start_update_download();
                return;
            }
            PageCommand::InstallUpdateAndRestart => {
                self.start_update_install();
                return;
            }
            PageCommand::OpenLatestReleasePage => {
                self.open_latest_release_page();
                return;
            }
            PageCommand::StartCleanup => {
                let dialog = Dialog::confirmation(
                    "Start cleanup?",
                    "Clean the selected memory operations now?",
                    "Clean",
                    true,
                );
                self.open_dialog(dialog, DialogAction::StartCleanup);
                return;
            }
            PageCommand::OpenSchedule => {
                self.navigate(Page::Schedule);
                return;
            }
            PageCommand::AddSchedule => {
                if self.shell.current_page() != Page::Schedule {
                    self.navigate(Page::Schedule);
                }
                self.open_schedule_popup(None);
                return;
            }
            PageCommand::EditSchedule(index) => {
                if self.shell.current_page() != Page::Schedule {
                    self.navigate(Page::Schedule);
                }
                self.shell.set_schedule_selection(index);
                self.open_schedule_popup(Some(index));
                return;
            }
            PageCommand::SaveScheduleDraft => {
                self.save_schedule_popup();
                return;
            }
            PageCommand::DiscardScheduleDraft => {
                self.discard_schedule_popup();
                return;
            }
            PageCommand::SelectProcess(pid) => {
                let page = self.shell.current_page();
                let identity = self
                    .page_process_entries(page)
                    .iter()
                    .find(|entry| entry.pid == Some(pid))
                    .and_then(|entry| entry.identity.clone());
                match identity {
                    Some(identity) => self.shell.select_process_identity(
                        pid,
                        Some(identity.creation_time_100ns),
                        Some(&identity.executable_path),
                    ),
                    None => self.shell.select_process(pid),
                }
                self.refresh_tooltip();
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            PageCommand::ClearActivity => {
                let dialog = Dialog::confirmation(
                    "Clear activity runs?",
                    "Remove all recorded cleanup runs and receipts? Exported reports and local profile backups are not deleted.",
                    "Clear",
                    true,
                );
                self.open_dialog(dialog, DialogAction::ClearActivity);
                return;
            }
            PageCommand::ClearHistory => {
                let dialog = Dialog::confirmation(
                    "Clear metric history?",
                    "Remove all stored metric history and rollups? Exported files and local profile backups are not deleted.",
                    "Clear",
                    true,
                );
                self.open_dialog(dialog, DialogAction::ClearHistory);
                return;
            }
            PageCommand::ClearUsage => {
                let dialog = Dialog::confirmation(
                    "Clear usage history?",
                    "Remove all recorded app, battery and usage data? Exported files and local profile backups are not deleted.",
                    "Clear",
                    true,
                );
                self.open_dialog(dialog, DialogAction::ClearUsage);
                return;
            }
            PageCommand::Export { range, json } => {
                self.open_export_dialog(range, json);
                return;
            }
            PageCommand::AcknowledgeAlerts => {
                self.acknowledge_alerts();
            }
            PageCommand::GoLive => {
                let page = self.shell.current_page();
                let changed = if self.page_view.range(page) != Range::Live {
                    let previous = self.page_view.selection(page);
                    self.page_view.set_range(page, Range::Live);
                    self.page_view.selection(page) != previous
                } else {
                    self.page_view.resume_chart_view(page)
                };
                if changed {
                    self.persist_chart_view();
                    self.refresh_chart_focus_order();
                    self.restart_chart_motion();
                    self.hover.page_action = None;
                }
            }
            PageCommand::ReplayOnboarding => {
                self.open_dialog(Dialog::onboarding(), DialogAction::Onboarding);
                return;
            }
            PageCommand::ReplayWhatsNew => {
                self.open_dialog(Dialog::whats_new(), DialogAction::WhatsNew);
                return;
            }
            PageCommand::StartProcess(pid) => {
                #[cfg(feature = "product")]
                self.begin_process_action(HostProcessAction::Start, Some(pid));
                #[cfg(not(feature = "product"))]
                {
                    let _ = pid;
                    self.process_action_unavailable();
                }
                return;
            }
            PageCommand::StopProcess(pid) => {
                #[cfg(feature = "product")]
                self.begin_process_action(HostProcessAction::Stop, Some(pid));
                #[cfg(not(feature = "product"))]
                {
                    let _ = pid;
                    self.process_action_unavailable();
                }
                return;
            }
            PageCommand::RestartProcess(pid) => {
                #[cfg(feature = "product")]
                self.begin_process_action(HostProcessAction::Restart, Some(pid));
                #[cfg(not(feature = "product"))]
                {
                    let _ = pid;
                    self.process_action_unavailable();
                }
                return;
            }
            PageCommand::RestartExplorer => {
                #[cfg(feature = "product")]
                self.begin_process_action(HostProcessAction::RestartExplorer, None);
                #[cfg(not(feature = "product"))]
                self.process_action_unavailable();
                return;
            }
            PageCommand::BeginScheduleNameEdit => {
                if self.dialog.is_none() && self.shell.begin_schedule_name_edit() {
                    let name_focus = FocusId::new("page-schedule-name");
                    if self.focus.focus(name_focus) {
                        self.sync_focus();
                    } else {
                        self.sync_a11y();
                    }
                    self.hover.page_action = None;
                    invalidate(self.window);
                }
                return;
            }
            PageCommand::ToggleProcessProtection(pid) => {
                let page = self.shell.current_page();
                let name = self
                    .page_process_entries(page)
                    .iter()
                    .find(|process| process.pid == Some(pid))
                    .map(|process| process.name.clone());
                match name.map(|value| normalize_protected_process_name(&value)) {
                    Some(Ok(name)) => self.shell.toggle_protected_process_name(&name),
                    Some(Err(error)) => self.shell.set_status(error),
                    None => self.shell.set_status("That process is no longer listed."),
                }
                self.refresh_tooltip();
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            PageCommand::BeginProtectedNameEdit => {
                if self.dialog.is_none() {
                    self.shell.end_usage_search_edit();
                    self.shell.end_process_search_edit();
                    self.shell.cancel_schedule_name_edit();
                    if self.shell.begin_protected_name_edit() {
                        if self.focus.focus(pages::settings::PROTECTED_NAME_FOCUS) {
                            self.sync_focus();
                        } else {
                            self.sync_a11y();
                        }
                        self.hover.page_action = None;
                        self.sync_a11y();
                        invalidate(self.window);
                    }
                }
                return;
            }
            PageCommand::CommitProtectedName => {
                let _ = self.commit_protected_name_edit();
                return;
            }
            PageCommand::BeginUsageSearchEdit => {
                if self.dialog.is_none() && self.shell.begin_usage_search_edit() {
                    let search_focus = FocusId::new("page-usage-search");
                    if self.focus.focus(search_focus) {
                        self.sync_focus();
                    } else {
                        self.sync_a11y();
                    }
                    self.hover.page_action = None;
                    invalidate(self.window);
                }
                return;
            }
            PageCommand::BeginProcessSearchEdit => {
                if self.dialog.is_none() && self.shell.begin_process_search_edit() {
                    let page = self.shell.current_page();
                    if let Some(search_focus) = pages::process_search_focus_id(page) {
                        if self.focus.focus(search_focus) {
                            self.sync_focus();
                        } else {
                            self.sync_a11y();
                        }
                    }
                    self.hover.page_action = None;
                    self.sync_a11y();
                    invalidate(self.window);
                }
                return;
            }
            PageCommand::ClearProcessSearch => {
                self.shell.apply_page_command(command);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            PageCommand::ResumeChartView => {
                let page = self.shell.current_page();
                if self.page_view.resume_chart_view(page) {
                    self.persist_chart_view();
                    self.refresh_chart_focus_order();
                    self.hover.page_action = None;
                }
            }
            PageCommand::AdjustChartHeight(_) | PageCommand::ResetChartHeight => {
                self.shell.apply_page_command(command);
                let height = self.shell.current_settings().chart_height_dip;
                self.page_view.set_chart_height_dip(height);
                self.hover.page_action = None;
            }
            PageCommand::ToggleRailEnabled
            | PageCommand::SetRailEdge(_)
            | PageCommand::CycleRailEdge
            | PageCommand::SetRailSize(_)
            | PageCommand::CycleRailSize
            | PageCommand::SetAppUiScale(_)
            | PageCommand::CycleAppUiScale
            | PageCommand::SetAppTextScale(_)
            | PageCommand::CycleAppTextScale
            | PageCommand::SetRailTextScale(_)
            | PageCommand::CycleRailTextScale => {
                // The shell posts WM_APP_SETTINGS_CHANGED on success; the main
                // message loop applies the rail change once from that owner.
                self.shell.apply_page_command(command);
            }
            PageCommand::SetTheme(_)
            | PageCommand::SetSystemDarkAmoled(_)
            | PageCommand::CycleSystemDarkAmoled
            | PageCommand::CycleTheme => {
                let system_light = theme::system_is_light();
                self.theme_blend_from = Some(ui::tokens::for_settings(
                    &self.shell.current_settings(),
                    system_light,
                ));
                self.shell.apply_page_command(command);
                self.motion.set(motion::THEME, 0.0);
                self.start_motion(motion::THEME, 1.0, motion::DURATION_BLEND, Easing::Standard);
            }
            PageCommand::SetSelectedScheduleTrigger(_) | PageCommand::SetScheduleTriggerKind(_) => {
                self.shell.apply_page_command(command);
                if self.shell.schedule_draft_open() {
                    if let Some(draft) = self.shell.schedule_draft() {
                        self.focus
                            .set_order(pages::schedule::popup_focus_order(draft.schedule.trigger));
                        self.sync_focus();
                    }
                }
            }
            _ => self.shell.apply_page_command(command),
        }
        self.refresh_tooltip();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn open_schedule_popup(&mut self, index: Option<usize>) {
        if self.dialog.is_some() || self.shell.search_open() {
            return;
        }
        if self.shell.combo_customize().is_some() {
            self.cancel_combo_customize();
        }
        self.shell.set_chart_menu(None);
        if self.shell.schedule_draft_open() {
            self.discard_schedule_popup();
        }
        self.shell.end_usage_search_edit();
        self.shell.end_process_search_edit();
        self.shell.end_protected_name_edit();
        self.shell.cancel_schedule_name_edit();
        let opened = match index {
            Some(index) => self.shell.open_schedule_draft_existing(index),
            None => self.shell.open_schedule_draft_new(),
        };
        if !opened {
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        if let Some(index) = index {
            self.shell.set_schedule_selection(index);
        }
        while self.focus.overlay_depth() > 0 {
            let _ = self.focus.close_overlay();
        }
        let Some(draft) = self.shell.schedule_draft() else {
            return;
        };
        if !self.focus.open_overlay(
            OverlayKind::Dialog,
            pages::schedule::popup_focus_order(draft.schedule.trigger),
        ) {
            self.shell.cancel_schedule_draft();
            return;
        }
        self.focus.focus(pages::schedule::SCHEDULE_NAME_FOCUS);
        self.shell.begin_schedule_name_edit();
        self.hover = HoverState::default();
        self.sync_focus();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn discard_schedule_popup(&mut self) {
        if !self.shell.schedule_draft_open() {
            return;
        }
        self.shell.cancel_schedule_draft();
        let page = self.shell.current_page();
        if self.focus.overlay_kind() == Some(OverlayKind::Dialog) {
            let sidebar_pages = self.sidebar_pages();
            let _ = dialogs::restore_focus(
                &mut self.focus,
                base_focus_order_for_section(
                    page,
                    &sidebar_pages,
                    self.page_view.is_inspecting(page),
                    self.shell.settings_section(),
                ),
            );
        }
        self.hover = HoverState::default();
        self.sync_focus();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn save_schedule_popup(&mut self) {
        if !self.shell.schedule_draft_open() {
            return;
        }
        if self.shell.schedule_name_editing() && !self.commit_schedule_name_edit() {
            return;
        }
        match self.shell.save_schedule_draft() {
            Ok(()) => {
                let page = self.shell.current_page();
                if self.focus.overlay_kind() == Some(OverlayKind::Dialog) {
                    let sidebar_pages = self.sidebar_pages();
                    let inspecting = self.page_view.is_inspecting(page);
                    let _ = dialogs::restore_focus(
                        &mut self.focus,
                        base_focus_order_for_section(
                            page,
                            &sidebar_pages,
                            inspecting,
                            self.shell.settings_section(),
                        ),
                    );
                }
                self.hover = HoverState::default();
                self.sync_focus();
                self.refresh_tooltip();
                self.sync_a11y();
                invalidate(self.window);
            }
            Err(_) => {
                self.sync_focus();
                self.refresh_tooltip();
                self.sync_a11y();
                invalidate(self.window);
            }
        }
    }

    fn activate_schedule_popup_focus(&mut self) {
        let Some(active) = self.focus.active() else {
            return;
        };
        if active == pages::schedule::SCHEDULE_SAVE_FOCUS {
            self.save_schedule_popup();
        } else if active == pages::schedule::SCHEDULE_DISCARD_FOCUS
            || active == pages::schedule::SCHEDULE_POPUP_CLOSE_FOCUS
        {
            self.discard_schedule_popup();
        } else if let Some(command) = pages::schedule::popup_focus_command(active) {
            if self.shell.schedule_name_editing() && active != pages::schedule::SCHEDULE_NAME_FOCUS
            {
                let _ = self.commit_schedule_name_edit();
            }
            self.activate_page_action(pages::Action::Command(command));
        }
    }

    #[cfg(feature = "product")]
    fn facts_protected_by_user(&self, facts: &norlith_platform::process::ProcessFacts) -> bool {
        let file_name = std::path::Path::new(&facts.executable_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        self.shell
            .current_settings()
            .protected_process_names
            .iter()
            .any(|protected| {
                let trimmed = protected.trim();
                !trimmed.is_empty()
                    && (trimmed.eq_ignore_ascii_case(facts.name.trim())
                        || trimmed.eq_ignore_ascii_case(file_name))
            })
    }

    #[cfg(feature = "product")]
    fn begin_process_action(&mut self, action: HostProcessAction, pid: Option<u32>) {
        let now_ms = now_unix_ms();
        let action_id = process_audit::new_action_id(now_ms);
        if self.dialog.is_some() {
            self.pending_process_action = None;
            self.refuse_process_attempt(
                action,
                action_id,
                pid.unwrap_or(0),
                None,
                "Another dialog is open; the process action was not started.",
            );
            return;
        }
        let target_pid = match pid {
            Some(pid) => pid,
            None => match shell_process_id() {
                Ok(pid) => pid,
                Err(error) => {
                    self.refuse_process_attempt(action, action_id, 0, None, &error);
                    return;
                }
            },
        };
        let facts = match norlith_platform::process::query_process_facts(target_pid) {
            Ok(facts) => facts,
            Err(error) => {
                self.refuse_process_attempt(action, action_id, target_pid, None, &error);
                return;
            }
        };
        if self.facts_protected_by_user(&facts) {
            self.refuse_process_attempt(
                action,
                action_id,
                target_pid,
                Some(&facts),
                "This process is on your protected list; the action was refused.",
            );
            return;
        }
        if let Err(error) = classify_process_request(action, &facts) {
            self.refuse_process_attempt(action, action_id, target_pid, Some(&facts), &error);
            return;
        }
        let dialog = process_confirmation_dialog(action, &facts);
        let pending = PendingProcessAction {
            action,
            action_id,
            pid: facts.pid,
            process_name: facts.name.clone(),
            executable_path: facts.executable_path.clone(),
            creation_time_100ns: facts.creation_time_100ns,
        };
        self.pending_process_action = Some(pending);
        self.open_dialog(dialog, DialogAction::Process);
        if self.dialog.is_none() {
            self.pending_process_action = None;
        }
    }

    #[cfg(not(feature = "product"))]
    fn process_action_unavailable(&mut self) {
        self.shell
            .set_status("Process actions are unavailable in this build.");
        self.refresh_tooltip();
        self.sync_a11y();
        invalidate(self.window);
    }

    #[cfg(feature = "product")]
    fn refuse_process_attempt(
        &mut self,
        action: HostProcessAction,
        action_id: String,
        pid: u32,
        facts: Option<&norlith_platform::process::ProcessFacts>,
        detail: &str,
    ) {
        let now_ms = now_unix_ms();
        let record = refused_audit_record(action, action_id, pid, facts, detail, now_ms);
        let audit_error = self.process_audit.append(&record).err();
        let message = match audit_error {
            Some(error) => format!(
                "{detail} The refusal could not be written to the process audit log: {error}"
            ),
            None => detail.to_string(),
        };
        self.shell.set_status(message);
        self.refresh_tooltip();
        self.sync_a11y();
        invalidate(self.window);
    }

    #[cfg(feature = "product")]
    fn confirm_process_action(&mut self, pending: PendingProcessAction) {
        let fresh = match norlith_platform::process::query_process_facts(pending.pid) {
            Ok(facts) => facts,
            Err(error) => {
                self.refuse_process_attempt(
                    pending.action,
                    pending.action_id,
                    pending.pid,
                    None,
                    &error,
                );
                return;
            }
        };
        let same_identity = fresh.pid == pending.pid
            && fresh.name == pending.process_name
            && fresh.executable_path == pending.executable_path
            && fresh.creation_time_100ns == pending.creation_time_100ns;
        if !same_identity {
            let error = "The process changed after confirmation; it may have been reused and was not touched.";
            self.refuse_process_attempt(
                pending.action,
                pending.action_id,
                pending.pid,
                Some(&fresh),
                error,
            );
            return;
        }
        if self.facts_protected_by_user(&fresh) {
            self.refuse_process_attempt(
                pending.action,
                pending.action_id,
                pending.pid,
                Some(&fresh),
                "This process is on your protected list; the action was refused.",
            );
            return;
        }
        if pending.action == HostProcessAction::RestartExplorer {
            match shell_process_id() {
                Ok(shell_pid) if shell_pid == pending.pid => {}
                Ok(_) => {
                    let error = "The desktop shell process changed after confirmation.";
                    self.refuse_process_attempt(
                        pending.action,
                        pending.action_id,
                        pending.pid,
                        Some(&fresh),
                        error,
                    );
                    return;
                }
                Err(error) => {
                    self.refuse_process_attempt(
                        pending.action,
                        pending.action_id,
                        pending.pid,
                        Some(&fresh),
                        &error,
                    );
                    return;
                }
            }
        }
        if let Err(error) = classify_process_request(pending.action, &fresh) {
            self.refuse_process_attempt(
                pending.action,
                pending.action_id,
                pending.pid,
                Some(&fresh),
                &error,
            );
            return;
        }
        let now_ms = now_unix_ms();
        let intent = AuditRecord {
            action_id: pending.action_id.clone(),
            timestamp_unix_ms: now_ms,
            action: pending.action.audit_name().to_string(),
            pid: fresh.pid,
            process_name: fresh.name.clone(),
            executable_path: fresh.executable_path.clone(),
            creation_time_100ns: fresh.creation_time_100ns,
            result: AuditResult::Pending,
            detail: "Action confirmed.".to_string(),
        };
        if let Err(error) = self.process_audit.append(&intent) {
            self.shell.set_status(format!(
                "The process action was refused because the process audit log could not be written: {error}"
            ));
            self.refresh_tooltip();
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        self.shell.set_status(format!(
            "{} {} (PID {})â€¦",
            pending.action.progress_label(),
            fresh.name,
            fresh.pid
        ));

        let action = pending.action;
        let action_id = pending.action_id;
        let pid = fresh.pid;
        let process_name = fresh.name.clone();
        let executable_path = fresh.executable_path.clone();
        let creation_time_100ns = fresh.creation_time_100ns;
        let worker_action_id = action_id.clone();
        let worker_name = process_name.clone();
        let worker_path = executable_path.clone();
        let shell = Arc::clone(&self.shell);
        let audit = self.process_audit.clone();
        let spawned = std::thread::Builder::new()
            .name("Norlith Cleaner process action".to_string())
            .spawn(move || {
                let result = match action {
                    HostProcessAction::Start => {
                        norlith_platform::process::start_process(&fresh).map(|new_pid| {
                            format!("Started another {worker_name} as PID {new_pid}.")
                        })
                    }
                    HostProcessAction::Stop => norlith_platform::process::stop_process(&fresh)
                        .map(|()| format!("Stopped {worker_name} (PID {pid}).")),
                    HostProcessAction::Restart => {
                        norlith_platform::process::restart_process(&fresh).map(|new_pid| {
                            format!("Restarted {worker_name} (PID {pid}) as PID {new_pid}.")
                        })
                    }
                    HostProcessAction::RestartExplorer => {
                        norlith_platform::process::restart_explorer().map(|new_pid| {
                            format!("Restarted Explorer (PID {pid}) as PID {new_pid}.")
                        })
                    }
                };
                let (result_kind, detail) = match &result {
                    Ok(message) => (AuditResult::Succeeded, message.clone()),
                    Err(error) => (AuditResult::Failed, error.clone()),
                };
                let finished_ms = now_unix_ms();
                let record = AuditRecord {
                    action_id: worker_action_id,
                    timestamp_unix_ms: finished_ms,
                    action: action.audit_name().to_string(),
                    pid,
                    process_name: worker_name,
                    executable_path: worker_path,
                    creation_time_100ns,
                    result: result_kind,
                    detail: detail.clone(),
                };
                let audit_error = audit.append(&record).err();
                let status = match (result, audit_error) {
                    (Ok(message), None) => message,
                    (Ok(message), Some(error)) => format!(
                        "{message} The outcome could not be written to the process audit log: {error}"
                    ),
                    (Err(error), None) => format!("{} failed: {error}", action.failure_label()),
                    (Err(error), Some(audit_error)) => format!(
                        "{} failed: {error} The outcome could not be written to the process audit log: {audit_error}",
                        action.failure_label()
                    ),
                };
                shell.set_status(status);
                shell.post(WM_APP_PROCESS_ACTION_DONE);
            });
        if let Err(error) = spawned {
            let finished_ms = now_unix_ms();
            let record = AuditRecord {
                action_id,
                timestamp_unix_ms: finished_ms,
                action: action.audit_name().to_string(),
                pid,
                process_name,
                executable_path,
                creation_time_100ns,
                result: AuditResult::Failed,
                detail: format!("The worker thread could not start: {error}"),
            };
            let audit_error = self.process_audit.append(&record).err();
            let message = match audit_error {
                Some(audit_error) => format!(
                    "The process action could not start: {error} The failure could not be written to the process audit log: {audit_error}"
                ),
                None => format!("The process action could not start: {error}"),
            };
            self.shell.set_status(message);
            self.refresh_tooltip();
        }
        self.sync_a11y();
        invalidate(self.window);
    }

    fn sidebar_expansion_now(&self) -> f32 {
        let fallback = if self.shell.sidebar_collapsed() {
            0.0
        } else {
            1.0
        };
        self.motion
            .sample(motion::SIDEBAR, self.now_ms())
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0))
            .unwrap_or(fallback)
    }

    fn sync_sidebar_layout(&mut self) {
        let collapsed = self.shell.sidebar_collapsed();
        let expansion = self.sidebar_expansion_now();
        let width = self.layout.width;
        let height = self.layout.height;
        self.layout = ui::shell_layout_with_expansion(width, height, collapsed, expansion);
    }

    fn sync_ui_scale(&mut self) {
        let effective = self.shell.window_settings().app_ui_scale();
        if (effective - self.ui_scale).abs() > 0.0001 {
            self.relayout();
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
        let ui_scale = self.shell.window_settings().app_ui_scale();
        self.ui_scale = ui_scale;
        crate::ui::charts::set_text_scale_percent(
            self.shell.window_settings().app_text_scale_percent,
        );
        let scale = logical_scale(self.dpi, ui_scale);
        let expansion = self.sidebar_expansion_now();
        self.layout = ui::shell_layout_with_expansion(
            width as f32 * scale,
            height as f32 * scale,
            self.shell.sidebar_collapsed(),
            expansion,
        );
        self.sync_a11y();
    }

    fn dip_point(&self, x: f32, y: f32) -> (f32, f32) {
        physical_to_logical(x, y, self.dpi, self.ui_scale)
    }

    fn paint(&mut self) {
        self.sync_ui_scale();
        crate::ui::charts::set_text_scale_percent(
            self.shell.window_settings().app_text_scale_percent,
        );
        self.drain_a11y_actions();
        let enabled = self.shell.current_settings().rail_enabled;
        if self.preview_enabled.replace(enabled) == Some(false) && enabled {
            self.motion.set(motion::RAIL_PREVIEW, 0.0);
            self.start_motion(
                motion::RAIL_PREVIEW,
                1.0,
                motion::DURATION_QUICK,
                Easing::Standard,
            );
        }
        if !self.window_shown && unsafe { IsWindowVisible(self.window).as_bool() } {
            self.window_shown = true;
            self.motion.set(motion::WINDOW, 0.0);
            self.start_motion(
                motion::WINDOW,
                1.0,
                motion::DURATION_WINDOW,
                Easing::Decelerate,
            );
            self.restart_card_motion();
            self.restart_chart_motion();
        }
        self.sync_sidebar_layout();
        self.sync_cleanup_motion();
        self.sync_alert_motion();
        self.sync_a11y();
        let now = self.now_ms();
        self.sync_toast(now);
        self.paint_count = self.paint_count.saturating_add(1);
        let value_frame = self.value_tween_started.is_some();
        if self.telemetry_paint_pending || value_frame {
            self.telemetry_paint_count = self.telemetry_paint_count.saturating_add(1);
            self.telemetry_paint_pending = false;
        }
        if self.timer_on || !self.motion.is_settled(now) {
            self.animation_paint_count = self.animation_paint_count.saturating_add(1);
        }
        let layout = self.layout;
        let page = self.shell.current_page();
        let query = self.shell.search_query();
        let search_open = self.shell.search_open();
        let search_results: Vec<SearchItem> = if search_open {
            self.filter_search(&query)
        } else {
            Vec::new()
        };
        let motion_frame = self.motion.sample_frame(now);
        if search_open || motion_frame.search <= MOTION_ALPHA_EPSILON {
            self.closing_search = None;
        }
        if self.dialog.is_some() || motion_frame.dialog <= MOTION_ALPHA_EPSILON {
            self.closing_dialog = None;
        }
        let viewport = ui::content_viewport(&layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let system_light = theme::system_is_light();
        let target_tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let tokens = match self.theme_blend_from {
            Some(from) if motion_frame.theme < 0.999 => {
                ui::tokens::blend(from, target_tokens, motion_frame.theme)
            }
            _ => {
                self.theme_blend_from = None;
                target_tokens
            }
        };
        let stored_offset = self.shell.scroll_offset(page);
        let measure_context = self.page_context(page, &tokens, &layout, viewport, stored_offset);
        let mut scroll = ScrollContainer::new(viewport_height);
        scroll.set_content_height(pages::content_height(&measure_context));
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
        let overlay_active = self.dialog.is_some()
            || search_open
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some();
        let sidebar_pages = self.sidebar_pages();
        let active_slot = sidebar_pages.visible_index(page).unwrap_or(0) as f32;
        let sidebar_active = self
            .motion
            .control_spring("sidebar-active", active_slot, now);
        let brand_target = if !overlay_active && (self.hover.brand || active == Some(brand_id)) {
            1.0
        } else {
            0.0
        };
        let brand_feedback = self.motion.control_fade(
            "sidebar-brand-feedback",
            brand_target,
            now,
            motion::DURATION_FAST,
            Easing::Decelerate,
        );
        let selection = self.shell.search_selection();
        if search_open && self.search_selection_seen != Some(selection) {
            if self.search_selection_seen.is_some() {
                self.motion.kick_fade(
                    "search-selection-highlight",
                    now,
                    motion::DURATION_FAST,
                    Easing::Decelerate,
                );
            }
            self.search_selection_seen = Some(selection);
        }
        let search_selection_alpha = if search_open {
            self.motion
                .existing_fade("search-selection-highlight", now)
                .unwrap_or(1.0)
        } else {
            1.0
        };
        let frame = ShellFrame {
            page,
            sidebar_pages: &sidebar_pages,
            search_open,
            search_query: &query,
            hovered_page: if overlay_active {
                None
            } else {
                self.hover.page
            },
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
            sidebar_active: Some(sidebar_active),
            brand_feedback,
            search_selection_alpha,
            sidebar_scroll: self.shell.sidebar_scroll(),
        };

        let alphas = motion_alphas_from_frame(&motion_frame);
        let window_alpha = clamp_alpha(motion_frame.window);
        let page_alpha = clamp_alpha(motion_frame.page);
        let window_offset = (1.0 - window_alpha) * motion::WINDOW_RISE_DIP;
        let page_slide = (1.0 - page_alpha) * motion::PAGE_RISE_DIP;
        let ui_scale = self.ui_scale.max(0.01);
        let bounds = ui::window_bounds(&layout);
        let target: &ID2D1RenderTarget = &self.target;
        unsafe {
            self.target.BeginDraw();
        }
        let matrix = Matrix3x2 {
            m11: ui_scale,
            m12: 0.0,
            m21: 0.0,
            m22: ui_scale,
            m31: 0.0,
            m32: window_offset * ui_scale,
        };
        unsafe {
            target.SetTransform(&matrix);
        }
        let paint_result: Result<()> = paint_with_alpha(target, bounds, window_alpha, || {
            let canvas = Canvas::new(
                target,
                &self.write,
                &tokens,
                self.shell.current_settings().icon_pack,
            )?;
            ui::paint_shell(&canvas, &layout, &frame)?;
            let context = self.page_context(
                page,
                &tokens,
                &layout,
                viewport,
                frame.scroll.offset - page_slide,
            );
            paint_with_alpha(target, bounds, alphas.page, || {
                let _page_output = pages::draw(&canvas, &layout, &context);
                ui::paint_scrollbar(&canvas, &layout, &frame);
                if let Some(menu) = context.shell.chart_menu() {
                    pages::paint_chart_menu(&canvas, &context, &menu);
                }
                Ok(())
            })?;
            if let Some(draft) = self.shell.schedule_draft() {
                let popup_context = PageContext {
                    hover: self.hover.schedule_popup,
                    ..context
                };
                pages::schedule::paint_popup(&canvas, &popup_context, bounds, &draft);
            }
            if let Some(draft) = self.shell.combo_customize() {
                pages::paint_combo_popup(&canvas, &context, bounds, &draft, self.hover.combo_popup);
            }
            if !self.toast_text.is_empty() {
                let toast_alpha = clamp_alpha(motion_frame.toast);
                paint_with_alpha(target, bounds, toast_alpha, || {
                    ui::paint_toast(&canvas, &layout, &self.toast_text, toast_alpha);
                    Ok(())
                })?;
            }
            if search_open {
                paint_with_alpha(target, bounds, alphas.search, || {
                    ui::paint_search_overlay(&canvas, &layout, &frame, alphas.search)
                })?;
            } else if let Some(snapshot) = &self.closing_search {
                let mut close_frame = ShellFrame::for_page(page, frame.scroll, frame.sidebar_pages);
                close_frame.search_open = true;
                close_frame.search_query = snapshot.query.as_str();
                close_frame.search_results = snapshot.results.as_slice();
                close_frame.search_selection = snapshot.selection;
                close_frame.hovered_result = snapshot.hovered_result;
                close_frame.search_field_focused = snapshot.field_focused;
                close_frame.search_close_focused = snapshot.close_focused;
                close_frame.search_close_hovered = snapshot.close_hovered;
                paint_with_alpha(target, bounds, alphas.search, || {
                    ui::paint_search_overlay(&canvas, &layout, &close_frame, alphas.search)
                })?;
            }
            if let Some(open) = &self.dialog {
                paint_with_alpha(target, bounds, alphas.dialog, || {
                    ui::paint_dialog_overlay(
                        &canvas,
                        &layout,
                        &open.dialog,
                        active,
                        self.hover.dialog,
                        Some((&self.motion, now)),
                    )
                })?;
            } else if let Some(dialog) = &self.closing_dialog {
                paint_with_alpha(target, bounds, alphas.dialog, || {
                    ui::paint_dialog_overlay(
                        &canvas,
                        &layout,
                        dialog,
                        None,
                        None,
                        Some((&self.motion, now)),
                    )
                })?;
            }
            Ok(())
        });
        unsafe {
            target.SetTransform(&Matrix3x2::identity());
        }
        let _ = paint_result;
        let _ = unsafe { self.target.EndDraw(None, None) };
        self.ensure_timer();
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
        self.sync_a11y();
    }

    fn ensure_timer(&mut self) {
        let now = self.now_ms();
        if !self.window_motion_allowed() {
            self.motion.snap_all(now);
            self.cancel_value_tween();
            if self.timer_on {
                unsafe {
                    let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
                }
            }
            self.timer_on = false;
            return;
        }
        let busy = self.shell.is_running() && !self.motion.reduced();
        let settled = self.motion.is_settled(now) && !busy;
        match motion_timer_action(settled, self.timer_on) {
            MotionTimerAction::Stop => {
                unsafe {
                    let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
                }
                self.timer_on = false;
            }
            MotionTimerAction::Start => {
                let id =
                    unsafe { SetTimer(Some(self.window), MOTION_TIMER_ID, MOTION_FRAME_MS, None) };
                self.timer_on = id != 0;
            }
            MotionTimerAction::Keep => {}
        }
    }

    /// Coalesce drag updates without restarting the reveal or delaying release.
    fn queue_rail_edit(&mut self) {
        if !self.rail_edit_pending {
            // SAFETY: the host owns the timer and handles it on this UI thread.
            self.rail_edit_pending = unsafe {
                SetTimer(Some(self.window), RAIL_EDIT_TIMER_ID, MOTION_FRAME_MS, None) != 0
            };
            if !self.rail_edit_pending {
                self.flush_rail_edit();
            }
        }
    }

    fn flush_rail_edit(&mut self) {
        if self.rail_edit_pending {
            // SAFETY: only cancel the timer this window scheduled for a rail edit.
            unsafe {
                let _ = KillTimer(Some(self.window), RAIL_EDIT_TIMER_ID);
            }
            self.rail_edit_pending = false;
        }
        rail::refresh_preview();
        invalidate(self.window);
    }

    fn start_motion(&mut self, name: &'static str, to: f32, duration_ms: u32, easing: Easing) {
        let now = self.now_ms();
        let current = self.motion.sample(name, now);
        if current.map_or(false, |value| (value - to).abs() < f32::EPSILON) {
            self.motion.set(name, to);
        } else {
            self.motion.retarget(name, to, now, duration_ms, easing);
        }
        self.ensure_timer();
    }

    /// Replays the card entrance stagger for a page show. Telemetry refreshes
    /// never call this, so live data updates do not replay the entrance.
    fn restart_card_motion(&mut self) {
        self.motion.set(motion::CARDS, 0.0);
        self.start_motion(
            motion::CARDS,
            1.0,
            motion::DURATION_EMPHASIZED,
            Easing::Linear,
        );
    }

    /// Replays the chart reveal for a page show or a range/presentation change.
    /// Telemetry refreshes never call this, so live ticks do not replay it.
    fn restart_chart_motion(&mut self) {
        self.motion.set(motion::CHART, 0.0);
        self.motion.set(motion::BAR, 0.0);
        self.start_motion(
            motion::CHART,
            1.0,
            motion::DURATION_EMPHASIZED,
            Easing::Decelerate,
        );
        self.start_motion(
            motion::BAR,
            1.0,
            motion::DURATION_EMPHASIZED,
            Easing::Decelerate,
        );
    }

    fn on_timer(&mut self) {
        self.drain_a11y_actions();
        let now = self.now_ms();
        if !self.window_motion_allowed() {
            self.motion.snap_all(now);
            self.cancel_value_tween();
            unsafe {
                let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
            }
            self.timer_on = false;
            return;
        }
        self.motion.tick(now);
        let busy = self.shell.is_running() && !self.motion.reduced();
        let settled = self.motion.is_settled(now) && !busy;
        match motion_timer_action(settled, self.timer_on) {
            MotionTimerAction::Stop => {
                unsafe {
                    let _ = KillTimer(Some(self.window), MOTION_TIMER_ID);
                }
                self.timer_on = false;
            }
            MotionTimerAction::Start => {
                let id =
                    unsafe { SetTimer(Some(self.window), MOTION_TIMER_ID, MOTION_FRAME_MS, None) };
                self.timer_on = id != 0;
            }
            MotionTimerAction::Keep => {}
        }
        self.shell.set_motion_reduced(self.motion.reduced());
        invalidate(self.window);
    }

    fn process_interaction_active(&self) -> bool {
        if self.shell.selected_process().is_some() {
            return true;
        }
        matches!(
            self.hover.page_action,
            Some(pages::Action::Command(
                PageCommand::SelectProcess(_)
                    | PageCommand::StartProcess(_)
                    | PageCommand::StopProcess(_)
                    | PageCommand::RestartProcess(_)
                    | PageCommand::RestartExplorer
            ))
        )
    }

    fn page_process_entries(&self, page: Page) -> &[crate::sampler::telemetry::ProcessReading] {
        match page {
            Page::Overview | Page::Memory => &self.telemetry.memory.top_processes,
            Page::Cpu => &self.telemetry.cpu.top_processes,
            Page::Gpu => &self.telemetry.gpu.top_processes,
            _ => &[],
        }
    }

    fn on_telemetry_timer(&mut self) {
        if !self.telemetry_timer_on
            || matches!(self.shell.update_status(), UpdateStatus::Installing(_))
        {
            return;
        }
        self.drain_a11y_actions();
        let interacting = self.process_interaction_active();
        if interacting && self.shell.process_order_snapshot().is_none() {
            let page = self.shell.current_page();
            let order: Vec<u32> =
                pages::sorted_processes(self.page_process_entries(page), self.shell.process_sort())
                    .into_iter()
                    .filter_map(|entry| entry.pid)
                    .collect();
            self.shell
                .set_process_order_snapshot((!order.is_empty()).then_some(order));
        } else if !interacting {
            self.shell.set_process_order_snapshot(None);
        }
        self.refresh_telemetry_with_paint(self.window_motion_allowed());
        self.reconcile_selected_process();
        self.telemetry_ticks = self.telemetry_ticks.wrapping_add(1);
        if self.telemetry_ticks % HISTORY_FLUSH_TICKS == 0 {
            self.flush_history_periodic();
        }
        if self.telemetry_ticks % STORAGE_WARNING_CHECK_TICKS == 0 {
            self.maybe_warn_storage_pressure();
        }
        self.run_schedule_tick(false);
    }

    #[cfg(feature = "product")]
    fn reconcile_selected_process(&mut self) {
        let Some(selected) = self.shell.selected_process_identity() else {
            return;
        };
        let (Some(created), Some(path)) = (
            selected.creation_time_100ns,
            selected.executable_path.as_deref(),
        ) else {
            return;
        };
        let alive = norlith_platform::process::query_process_facts(selected.pid)
            .map(|facts| {
                facts.creation_time_100ns == created
                    && facts.executable_path.eq_ignore_ascii_case(path)
            })
            .unwrap_or(false);
        if !alive {
            self.shell.clear_selected_process();
        }
    }

    #[cfg(not(feature = "product"))]
    fn reconcile_selected_process(&mut self) {
        let _ = self.shell.selected_process_identity();
    }

    fn refresh_system_settings(&mut self) {
        let now = self.now_ms();
        self.motion.refresh_reduced(now);
        self.shell.set_motion_reduced(self.motion.reduced());
        if self.motion.reduced() {
            self.cancel_value_tween();
        }
        self.ensure_timer();
    }

    fn scroll_container(&self) -> ScrollContainer {
        let page = self.shell.current_page();
        let viewport = ui::content_viewport(&self.layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let mut scroll = ScrollContainer::new(viewport_height);
        scroll.set_content_height(self.measured_content_height(page, &tokens));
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
        self.sync_sidebar_layout();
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

    fn point_in_rail_size_slider(&self, x: f32, y: f32) -> bool {
        if self.shell.current_page() != Page::Settings {
            return false;
        }
        let viewport = ui::content_viewport(&self.layout);
        let content_width = pages::page_content_width(viewport);
        let measured = pages::settings::layout_for_state_selected(
            content_width,
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            self.shell.settings_section(),
        );
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let scroll = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(Page::Settings),
            measured.content_height,
            viewport_height,
        );
        let slider = pages::screen_rect(viewport, measured.rail_size_row.slider, scroll);
        ui::widgets::contains(slider, x, y)
    }

    fn rail_size_slider_target(&self, x: f32, y: f32) -> Option<u32> {
        if !self.dragging_rail_size && !self.point_in_rail_size_slider(x, y) {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let measured = pages::settings::layout_for_state_selected(
            pages::page_content_width(viewport),
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            self.shell.settings_section(),
        );
        let slider = pages::screen_rect(viewport, measured.rail_size_row.slider, 0.0);
        let steps = crate::state::RAIL_SIZE_STEPS;
        let fraction = ((x - slider.left) / (slider.right - slider.left).max(1.0)).clamp(0.0, 1.0);
        Some(steps[(fraction * (steps.len() - 1) as f32).round() as usize])
    }

    fn scale_slider_bounds(&self, kind: ScaleSlider) -> Option<D2D_RECT_F> {
        if self.shell.current_page() != Page::Settings {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let content_width = pages::page_content_width(viewport);
        let measured = pages::settings::layout_for_state_selected(
            content_width,
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            self.shell.settings_section(),
        );
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let scroll = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(Page::Settings),
            measured.content_height,
            viewport_height,
        );
        let slider = match kind {
            ScaleSlider::AppUi => measured.app_ui_scale_row.slider,
            ScaleSlider::AppText => measured.app_text_scale_row.slider,
            ScaleSlider::RailText => measured.rail_text_scale_row.slider,
        };
        Some(pages::screen_rect(viewport, slider, scroll))
    }

    fn point_in_scale_slider(&self, x: f32, y: f32, kind: ScaleSlider) -> bool {
        self.scale_slider_bounds(kind)
            .is_some_and(|slider| ui::widgets::contains(slider, x, y))
    }

    fn scale_slider_target(&self, x: f32, kind: ScaleSlider) -> Option<u32> {
        let slider = self.scale_slider_bounds(kind)?;
        let steps: &[u32] = match kind {
            ScaleSlider::AppUi => &crate::state::APP_UI_SCALE_STEPS,
            ScaleSlider::AppText => &crate::state::APP_TEXT_SCALE_STEPS,
            ScaleSlider::RailText => &crate::state::RAIL_TEXT_SCALE_STEPS,
        };
        let fraction = ((x - slider.left) / (slider.right - slider.left).max(1.0)).clamp(0.0, 1.0);
        Some(steps[(fraction * (steps.len() - 1) as f32).round() as usize])
    }

    fn drag_scale_slider_to(&mut self, x: f32, kind: ScaleSlider) {
        let Some(percent) = self.scale_slider_target(x, kind) else {
            return;
        };
        let current = match kind {
            ScaleSlider::AppUi => self.shell.app_ui_scale_slider_value(),
            ScaleSlider::AppText => self.shell.app_text_scale_slider_value(),
            ScaleSlider::RailText => self.shell.rail_text_scale_slider_value(),
        };
        if current == percent {
            return;
        }
        match kind {
            ScaleSlider::AppUi => self.shell.set_app_ui_scale_preview(Some(percent)),
            ScaleSlider::AppText => self.shell.set_app_text_scale_preview(Some(percent)),
            ScaleSlider::RailText => self.shell.set_rail_text_scale_preview(Some(percent)),
        }
        self.queue_rail_edit();
    }

    fn rail_preview_target(&mut self, x: f32, y: f32) -> Option<u8> {
        if self.shell.current_page() != Page::Settings {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let content_width = pages::page_content_width(viewport);
        let measured = pages::settings::layout_for_state_selected(
            content_width,
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            self.shell.settings_section(),
        );
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let scroll = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(Page::Settings),
            measured.content_height,
            viewport_height,
        );
        let frame = pages::screen_rect(viewport, measured.rail_preview, scroll);
        if !self.dragging_rail_position && !ui::widgets::contains(frame, x, y) {
            return None;
        }
        let settings = self.shell.current_settings();
        let size = settings.rail_size_dip;
        let music_visible = !settings.rail_music_autohide || self.shell.music_playing();
        if !self.dragging_rail_position {
            let layout = pages::settings::rail_preview_geometry_at(
                frame,
                size,
                settings.rail_edge,
                settings.rail_position_percent,
                music_visible,
            );
            let rx = (x - frame.left) / layout.scale;
            let ry = (y - frame.top) / layout.scale;
            self.rail_preview_grab = if layout.in_grip(rx, ry)
                || layout.in_slab(rx, ry)
                || layout.in_music_disc(rx, ry)
                || layout.in_settings_disc(rx, ry)
            {
                y - frame.top - layout.slab.centre_y() * layout.scale
            } else {
                0.0
            };
        }
        Some(pages::settings::rail_preview_percent_for_y(
            frame,
            size,
            y - self.rail_preview_grab,
            music_visible,
        ))
    }

    fn drag_rail_preview_to(&mut self, x: f32, y: f32) {
        let Some(percent) = self.rail_preview_target(x, y) else {
            return;
        };
        if self.shell.rail_settings().rail_position_percent == percent {
            return;
        }
        self.shell.preview_rail_position(percent);
        self.queue_rail_edit();
    }

    fn drag_rail_size_to(&mut self, x: f32, y: f32) {
        if !self.dragging_rail_size {
            return;
        }
        let Some(size) = self.rail_size_slider_target(x, y) else {
            return;
        };
        if self.shell.slider_value() == size {
            return;
        }
        self.shell.set_slider_preview(Some(size));
        self.queue_rail_edit();
    }

    /// Clears any active drag and reports whether the window still holds the
    /// mouse capture it took for that drag. The caller releases capture after
    /// its state borrow ends, because `ReleaseCapture` delivers
    /// `WM_CAPTURECHANGED` synchronously.
    fn release_drag(&mut self) -> bool {
        let persisted_height = self.shell.current_settings().chart_height_dip;
        let chart_released = finish_chart_resize(
            &mut self.chart_resize_drag,
            &mut self.page_view,
            persisted_height,
        );
        if let Some((_page, needs_persist)) = chart_released {
            if needs_persist {
                self.persist_chart_view();
            }
            self.sync_a11y();
        }
        let rail_drag = self.dragging_rail_size
            || self.dragging_rail_position
            || self.dragging_app_ui_scale
            || self.dragging_app_text_scale
            || self.dragging_rail_text_scale;
        if self.dragging_scrollbar
            || self.chart_menu_scroll_drag
            || rail_drag
            || chart_released.is_some()
        {
            if rail_drag {
                self.shell.finish_rail_preview(true);
                self.flush_rail_edit();
            }
            self.dragging_scrollbar = false;
            self.chart_menu_scroll_drag = false;
            self.dragging_rail_size = false;
            self.dragging_rail_position = false;
            self.dragging_app_ui_scale = false;
            self.dragging_app_text_scale = false;
            self.dragging_rail_text_scale = false;
            invalidate(self.window);
            true
        } else {
            false
        }
    }

    fn chart_resize_handle_at(&self, x: f32, y: f32) -> bool {
        let page = self.shell.current_page();
        if pages::chart_height_handle_focus_id(page).is_none() {
            return false;
        }
        self.page_hit_region(x, y)
            .is_some_and(|region| chart_resize_handle_region(page, &region))
    }

    fn begin_chart_resize_drag(&mut self, page: Page, y: f32) {
        let height = self.page_view.chart_height_dip();
        self.chart_resize_drag = Some(ChartResizeDrag::begin(page, y, height));
        unsafe {
            let _ = SetCapture(self.window);
        }
        self.hover.page_action = None;
    }

    fn chart_plot_at(&self, x: f32, y: f32) -> Option<(Page, D2D_RECT_F, i64)> {
        let page = self.shell.current_page();
        if !matches!(
            page,
            Page::Overview
                | Page::Cpu
                | Page::Memory
                | Page::Gpu
                | Page::Npu
                | Page::Storage
                | Page::Battery
                | Page::Network
        ) {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let offset = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(page),
            content_height,
            viewport_height,
        );
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        let presentation = self.page_view.presentation(page);
        let show_axes = presentation.uses_axes();
        let show_legend = pages::page_has_multi_series(page) && presentation.uses_legend();
        let newest = context.newest_chart_time();
        for world in pages::timeline_chart_bounds(&context) {
            let card = pages::screen_rect(viewport, world, offset);
            if x < card.left || x > card.right || y < card.top || y > card.bottom {
                continue;
            }
            let layout = crate::ui::charts::chart_layout(card, show_legend, show_axes);
            if x >= layout.plot.left
                && x <= layout.plot.right
                && y >= layout.plot.top
                && y <= layout.plot.bottom
            {
                return Some((page, layout.plot, newest));
            }
        }
        None
    }

    fn chart_bar_bucket_at(&self, x: f32, y: f32) -> Option<crate::ui::charts::ChartBucketMeta> {
        let page = self.shell.current_page();
        if !pages::has_timeline_chart(page) {
            return None;
        }
        let viewport = ui::content_viewport(&self.layout);
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let offset = ui::widgets::clamp_scroll_offset(
            self.shell.scroll_offset(page),
            content_height,
            viewport_height,
        );
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        pages::chart_bar_bucket_at(&context, x, y)
    }

    fn chart_bar_drill_blocked(&self, x: f32, y: f32) -> bool {
        let overlay_open = self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some()
            || self.shell.chart_menu().is_some()
            || self.shell.schedule_name_editing()
            || self.shell.usage_search_editing()
            || self.shell.process_search_editing();
        let dragging = self.dragging_scrollbar
            || self.dragging_rail_size
            || self.dragging_rail_position
            || self.dragging_app_ui_scale
            || self.dragging_app_text_scale
            || self.dragging_rail_text_scale
            || self.chart_resize_drag.is_some();
        let control_target = self.scrollbar_hit(x, y)
            || self.chart_resize_handle_at(x, y)
            || self.page_hit_region(x, y).is_some();
        chart_drill_blocked(overlay_open, control_target, dragging)
    }

    fn cancel_pending_chart_drill(&mut self) {
        if self.pending_chart_drill.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.window), CHART_DRILL_TIMER_ID);
            }
        }
    }

    fn begin_chart_bar_press(&mut self, px: f32, py: f32) -> bool {
        self.cancel_pending_chart_drill();
        self.sync_ui_scale();
        self.sync_sidebar_layout();
        let (x, y) = self.dip_point(px, py);
        if self.chart_bar_drill_blocked(x, y) {
            return false;
        }
        let Some(bucket) = self.chart_bar_bucket_at(x, y) else {
            return false;
        };
        let page = self.shell.current_page();
        let newest_at = self.newest_chart_time();
        let earliest_at = self.history.tracking_started_at();
        self.pending_chart_drill = Some(PendingChartDrill {
            page,
            start: bucket.start,
            end: bucket.end,
            newest_at,
            earliest_at,
            down_x: x,
            down_y: y,
            released: false,
        });
        self.pressed_action = None;
        invalidate(self.window);
        true
    }

    fn finish_chart_bar_press(&mut self, px: f32, py: f32) {
        let Some(pending) = self.pending_chart_drill else {
            return;
        };
        if pending.released {
            return;
        }
        self.sync_ui_scale();
        self.sync_sidebar_layout();
        let (x, y) = self.dip_point(px, py);
        if pending.moved_away(x, y) {
            self.cancel_pending_chart_drill();
            return;
        }
        let overlay_open = self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some()
            || self.shell.chart_menu().is_some();
        if chart_drill_blocked(overlay_open, false, self.chart_resize_drag.is_some()) {
            self.cancel_pending_chart_drill();
            return;
        }
        let delay = unsafe { GetDoubleClickTime() }.max(1);
        let armed = unsafe { SetTimer(Some(self.window), CHART_DRILL_TIMER_ID, delay, None) };
        if armed == 0 {
            self.pending_chart_drill = None;
            self.commit_pending_chart_drill(pending);
        } else if let Some(slot) = self.pending_chart_drill.as_mut() {
            slot.released = true;
        }
    }

    fn commit_pending_chart_drill(&mut self, pending: PendingChartDrill) {
        if self.shell.current_page() != pending.page
            || self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.shell.combo_customize().is_some()
            || self.shell.chart_menu().is_some()
        {
            return;
        }
        if self.page_view.inspect_chart_bucket(
            pending.page,
            pending.start,
            pending.end,
            pending.newest_at,
            pending.earliest_at,
        ) {
            self.refresh_chart_focus_order();
            self.hover.page_action = None;
            self.sync_a11y();
            invalidate(self.window);
        }
    }

    fn on_chart_drill_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.window), CHART_DRILL_TIMER_ID);
        }
        let Some(pending) = self.pending_chart_drill.take() else {
            return;
        };
        self.commit_pending_chart_drill(pending);
    }

    fn wheel(&mut self, delta: i32, ctrl: bool, shift: bool) {
        self.cancel_pending_chart_drill();
        if self.dialog.is_some()
            || self.shell.search_open()
            || self.shell.schedule_draft_open()
            || self.chart_resize_drag.is_some()
        {
            return;
        }
        if self.shell.combo_customize().is_some() {
            if let Some((mut draft, layout)) = self.combo_popup_layout_current() {
                if self
                    .mouse
                    .is_some_and(|(x, y)| crate::ui::widgets::contains(layout.row_viewport, x, y))
                {
                    let notches = -(delta as f32) / 120.0;
                    draft.scroll_offset = crate::ui::widgets::clamp_scroll_offset(
                        draft.scroll_offset + notches * 24.0,
                        layout.row_content_height,
                        crate::ui::widgets::height(layout.row_viewport),
                    );
                    self.store_combo_draft(draft);
                }
            }
            return;
        }
        if let Some(menu) = self.shell.chart_menu() {
            if let Some((x, y)) = self.mouse {
                if let Some(layout) = self.chart_menu_layout_current(&menu) {
                    if crate::ui::widgets::contains(layout.list, x, y) {
                        let delta_index = if delta > 0 { -1 } else { 1 };
                        let next = pages::move_chart_menu_highlight(menu, delta_index);
                        self.set_chart_menu_highlight(next);
                    }
                }
            }
            return;
        }
        self.sync_sidebar_layout();
        let notches = -(delta as f32) / 120.0;
        if let Some((x, y)) = self.mouse {
            let sidebar = self.layout.sidebar;
            if x >= sidebar.left && x <= sidebar.right && y >= sidebar.top && y <= sidebar.bottom {
                let sidebar_pages = self.sidebar_pages();
                let max = ui::sidebar_max_scroll_for(&self.layout, &sidebar_pages);
                let current = self.shell.sidebar_scroll();
                let next = (current + notches * 40.0).clamp(0.0, max);
                if (next - current).abs() > f32::EPSILON {
                    self.shell.set_sidebar_scroll(next);
                    invalidate(self.window);
                }
                return;
            }
            if (ctrl || shift) && delta != 0 {
                if let Some((page, plot, newest)) = self.chart_plot_at(x, y) {
                    let changed = if ctrl {
                        let fraction = if plot.right > plot.left {
                            ((x - plot.left) / (plot.right - plot.left)).clamp(0.0, 1.0) as f64
                        } else {
                            0.5
                        };
                        if self.page_view.range(page) == Range::Live
                            && !self.page_view.is_inspecting(page)
                        {
                            self.page_view.zoom_live_window(page, delta > 0)
                        } else {
                            self.page_view
                                .zoom_chart_time(page, newest, fraction, delta > 0)
                        }
                    } else {
                        let earliest = self.history.tracking_started_at();
                        self.page_view
                            .pan_chart_time(page, newest, earliest, notches as f64)
                    };
                    if changed {
                        self.persist_chart_view();
                        self.refresh_chart_focus_order();
                        self.hover.page_action = None;
                        self.sync_a11y();
                        invalidate(self.window);
                    }
                    return;
                }
            }
        }
        let page = self.shell.current_page();
        let mut scroll = self.scroll_container();
        scroll.scroll_wheel(notches);
        let before = self.shell.scroll_offset(page);
        if (before - scroll.offset).abs() > f32::EPSILON {
            self.shell.set_scroll_offset(page, scroll.offset);
            invalidate(self.window);
        }
    }

    fn sync_cleanup_motion(&mut self) {
        let running = self.shell.is_running();
        if running == self.cleanup_was_running {
            return;
        }
        self.cleanup_was_running = running;
        if running {
            self.motion.set(motion::BUSY, 0.0);
            self.start_motion(motion::BUSY, 1.0, motion::DURATION_QUICK, Easing::Standard);
        } else {
            self.motion.set(motion::BUSY, 0.0);
            if self.shell.last_run().is_some() {
                self.motion.set(motion::RESULT, 0.0);
                self.start_motion(
                    motion::RESULT,
                    1.0,
                    motion::DURATION_STANDARD,
                    Easing::Standard,
                );
                self.motion.set(motion::NUMBER, 0.0);
                self.start_motion(
                    motion::NUMBER,
                    1.0,
                    motion::DURATION_EMPHASIZED,
                    Easing::Decelerate,
                );
            }
        }
    }

    fn sync_alert_motion(&mut self) {
        let key = alert_motion_key(&self.shell.alert_status());
        if key == self.alert_motion_key {
            return;
        }
        self.alert_motion_key = key;
        self.motion.set(motion::ALERT, 0.0);
        self.start_motion(
            motion::ALERT,
            1.0,
            motion::DURATION_STANDARD,
            Easing::Standard,
        );
        self.motion.kick_fade(
            "alert-badge",
            self.now_ms(),
            motion::DURATION_QUICK,
            Easing::Standard,
        );
    }

    fn sync_toast(&mut self, now: u64) {
        let status = self.shell.status_text();
        let status = status.trim();
        if status.is_empty() {
            self.last_status_seen.clear();
        } else if status != self.last_status_seen {
            self.last_status_seen = status.to_string();
            self.toast_text = status.to_string();
            self.toast_exiting = false;
            self.motion.set(motion::TOAST, 0.0);
            self.start_motion(
                motion::TOAST,
                1.0,
                motion::DURATION_STANDARD,
                Easing::Standard,
            );
            unsafe {
                let _ = KillTimer(Some(self.window), TOAST_TIMER_ID);
                let duration = self.shell.current_settings().toast_duration_ms.max(1);
                let _ = SetTimer(Some(self.window), TOAST_TIMER_ID, duration, None);
            }
        }
        if self.toast_exiting {
            let remaining = self.motion.sample(motion::TOAST, now).unwrap_or(0.0);
            if remaining <= MOTION_ALPHA_EPSILON {
                self.toast_text.clear();
                self.toast_exiting = false;
            }
        }
    }

    fn on_toast_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.window), TOAST_TIMER_ID);
        }
        if self.toast_text.is_empty() || self.toast_exiting {
            return;
        }
        self.toast_exiting = true;
        self.start_motion(
            motion::TOAST,
            0.0,
            motion::DURATION_STANDARD,
            Easing::Accelerate,
        );
        invalidate(self.window);
    }

    /// Refreshes the boot-recorder service state and log summary shown in
    /// Settings. `keep_message` preserves the last action result line.
    fn refresh_recorder_view(&mut self, keep_message: bool) {
        let message = if keep_message {
            self.shell.recorder_view().message
        } else {
            None
        };
        #[cfg(feature = "product")]
        {
            let mut view = RecorderView {
                service: RecorderServiceState::Unknown,
                summary: RecorderSummary::default(),
                message,
            };
            match recorder_registration() {
                Ok(registration) => match registration.query_optional() {
                    Ok(Some(norlith_platform::service::ServiceState::Running)) => {
                        view.service = RecorderServiceState::Running;
                    }
                    Ok(Some(norlith_platform::service::ServiceState::Stopped)) => {
                        view.service = RecorderServiceState::Stopped;
                    }
                    Ok(Some(norlith_platform::service::ServiceState::StartPending))
                    | Ok(Some(norlith_platform::service::ServiceState::StopPending))
                    | Ok(Some(norlith_platform::service::ServiceState::Paused)) => {
                        view.service = RecorderServiceState::Pending;
                    }
                    Ok(Some(norlith_platform::service::ServiceState::Unknown)) => {}
                    Ok(None) => view.service = RecorderServiceState::Missing,
                    Err(error) => view.message = Some(error),
                },
                Err(error) => view.message = Some(error),
            }
            let dir = norlith_platform::service_host::service_machine_dir();
            if let Ok(summary) = norlith_platform::machine_log::summarize_machine_log(&dir) {
                view.summary = RecorderSummary {
                    exists: summary.exists,
                    sample_count: summary.sample_count,
                    boot_count: summary.boot_count,
                    oldest_at_unix: summary.oldest_at_unix,
                    newest_at_unix: summary.newest_at_unix,
                    size_bytes: summary.size_bytes,
                    corrupt_lines: summary.corrupt_lines,
                };
            }
            self.shell.set_recorder_view(view);
        }
        #[cfg(not(feature = "product"))]
        {
            self.shell.set_recorder_view(RecorderView {
                service: RecorderServiceState::Unknown,
                summary: RecorderSummary::default(),
                message: Some("The boot recorder is unavailable in this build.".to_string()),
            });
        }
        self.refresh_update_install_gate();
    }

    /// Inventories the boot recorder registration before offering an in-app
    /// update. Any recorder registration (including stopped or differently
    /// registered) blocks in-app Download and Install until the active-recorder
    /// coordination gate is proven; only an absent registration leaves the
    /// install path open.
    fn refresh_update_install_gate(&mut self) {
        #[cfg(feature = "product")]
        let blocker = match recorder_registration()
            .and_then(|registration| registration.update_install_blocker())
        {
            Ok(blocker) => blocker,
            Err(error) => Some(format!(
                "The boot recorder could not be checked ({error}). Open Settings > Data & maintenance before installing."
            )),
        };
        #[cfg(not(feature = "product"))]
        let blocker: Option<String> = None;
        self.shell.set_update_install_blocker(blocker);
    }

    fn set_recorder_message(&mut self, message: impl Into<String>) {
        let mut view = self.shell.recorder_view();
        view.message = Some(message.into());
        self.shell.set_recorder_view(view);
        self.refresh_recorder_view(true);
    }

    fn toggle_boot_recorder(&mut self) {
        if self.shell.current_settings().boot_recorder_enabled {
            #[cfg(feature = "product")]
            {
                if let Ok(registration) = recorder_registration() {
                    let _ = registration.stop_if_registered();
                }
            }
            match self.shell.set_boot_recorder_enabled(false) {
                Ok(()) => self.set_recorder_message(
                    "Boot recorder turned off. The service is stopped; recorded data was kept.",
                ),
                Err(error) => {
                    self.set_recorder_message(format!("The change could not be saved: {error}"));
                }
            }
            return;
        }
        let mut dialog = Dialog::confirmation(
            "Turn on the boot recorder?",
            "Norlith Cleaner will register and start a Windows service that records machine totals (CPU, memory, disk, network) from boot, including before anyone signs in. Windows will ask for administrator approval.",
            "Turn on",
            false,
        );
        dialog.detail_lines = vec![
            "Machine totals recorded before sign-in can be read by any local account on this PC."
                .to_string(),
            "Personal app usage stays per-account and is never written to the machine log."
                .to_string(),
            "Stop, remove, or delete the recorder's data at any time from Settings.".to_string(),
        ];
        self.open_dialog(dialog, DialogAction::EnableRecorder);
    }

    fn enable_recorder(&mut self) {
        #[cfg(feature = "product")]
        {
            let result = (|| -> std::result::Result<(), String> {
                let registration = recorder_registration()?;
                if registration.query_optional()?.is_none() {
                    registration.register()?;
                }
                registration.start()?;
                Ok(())
            })();
            match result {
                Ok(()) => {
                    let _ = self.shell.set_boot_recorder_enabled(true);
                    self.set_recorder_message(
                        "Boot recorder turned on and the service is starting.",
                    );
                }
                Err(error) => {
                    self.set_recorder_message(format!(
                        "The boot recorder could not be turned on: {error}"
                    ));
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            self.set_recorder_message("The boot recorder is unavailable in this build.");
        }
    }

    fn start_recorder_service(&mut self) {
        #[cfg(feature = "product")]
        {
            let result = recorder_registration().and_then(|registration| registration.start());
            match result {
                Ok(()) => self.set_recorder_message("Recorder service started."),
                Err(error) => {
                    self.set_recorder_message(format!("Recorder service could not start: {error}"))
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            self.set_recorder_message("The boot recorder is unavailable in this build.");
        }
    }

    fn stop_recorder_service(&mut self) {
        #[cfg(feature = "product")]
        {
            let result = recorder_registration().and_then(|registration| registration.stop());
            match result {
                Ok(()) => self.set_recorder_message("Recorder service stopped."),
                Err(error) => {
                    self.set_recorder_message(format!("Recorder service could not stop: {error}"))
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            self.set_recorder_message("The boot recorder is unavailable in this build.");
        }
    }

    fn remove_recorder_registration(&mut self) {
        #[cfg(feature = "product")]
        {
            let result = (|| -> std::result::Result<(), String> {
                let registration = recorder_registration()?;
                if registration.query_optional()?.is_some() {
                    let _ = registration.stop();
                    registration.unregister()?;
                }
                Ok(())
            })();
            match result {
                Ok(()) => {
                    let _ = self.shell.set_boot_recorder_enabled(false);
                    self.set_recorder_message(
                        "Recorder service removed. Recorded machine data was kept.",
                    );
                }
                Err(error) => {
                    self.set_recorder_message(format!(
                        "The recorder service could not be removed: {error}"
                    ));
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            self.set_recorder_message("The boot recorder is unavailable in this build.");
        }
    }

    fn delete_recorder_data(&mut self) {
        #[cfg(feature = "product")]
        {
            let dir = norlith_platform::service_host::service_machine_dir();
            match norlith_platform::machine_log::delete_machine_log(&dir) {
                Ok(true) => self.set_recorder_message("Recorder data deleted."),
                Ok(false) => self.set_recorder_message("There was no recorder data to delete."),
                Err(error) => self.set_recorder_message(error),
            }
        }
        #[cfg(not(feature = "product"))]
        {
            self.set_recorder_message("The boot recorder is unavailable in this build.");
        }
    }

    /// Starts the read-only GitHub Releases update check on a worker thread.
    fn start_update_check(&mut self) {
        if matches!(self.shell.update_status(), UpdateStatus::Checking) {
            return;
        }
        self.shell.set_update_status(UpdateStatus::Checking);
        self.sync_a11y();
        invalidate(self.window);
        let shell = Arc::clone(&self.shell);
        std::thread::spawn(move || {
            #[cfg(feature = "product")]
            let result = norlith_platform::update::check_for_update(env!("CARGO_PKG_VERSION"));
            #[cfg(not(feature = "product"))]
            let result: std::result::Result<norlith_core::update::UpdateCheck, String> =
                Err("Update checks are unavailable in this build.".to_string());
            let status = match result {
                Ok(check) => match blocked_update_version(&check) {
                    Some(version) => UpdateStatus::Blocked(version),
                    None => UpdateStatus::Checked(check),
                },
                Err(error) => UpdateStatus::Failed(error),
            };
            shell.set_update_status(status);
            shell.post(WM_APP_UPDATE_RESULT);
        });
    }

    /// Downloads the signed manifest/signature and verified archive, then
    /// stages the three files under the protected update folder.
    fn start_update_download(&mut self) {
        let UpdateStatus::Checked(norlith_core::update::UpdateCheck::NewerAvailable {
            version,
            asset,
            manifest,
            signature,
            ..
        }) = self.shell.update_status()
        else {
            return;
        };
        self.refresh_update_install_gate();
        if let Some(reason) = self.shell.update_install_blocker() {
            self.shell.set_status(reason);
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        self.shell
            .set_update_status(UpdateStatus::Downloading(version));
        self.sync_a11y();
        invalidate(self.window);
        let shell = Arc::clone(&self.shell);
        std::thread::spawn(move || {
            #[cfg(feature = "product")]
            let result =
                (|| -> std::result::Result<norlith_core::update::ReleaseVersion, String> {
                    let key = norlith_core::update::decode_ed25519_public_key(include_str!(
                        "../update-signing-public-key.pem"
                    ))?;
                    let program_data = std::env::var_os("PROGRAMDATA").ok_or_else(|| {
                        "The update download could not find ProgramData.".to_string()
                    })?;
                    let root = norlith_platform::update::update_root_from_programdata(
                        &program_data.to_string_lossy(),
                    )
                    .ok_or_else(|| {
                        "The update download could not resolve the update folder.".to_string()
                    })?;
                    let current_exe = std::env::current_exe().map_err(|error| {
                        format!("The running program path could not be checked: {error}")
                    })?;
                    let install_dir = current_exe.parent().ok_or_else(|| {
                        "The update download has no installation folder.".to_string()
                    })?;
                    let current =
                        norlith_core::update::ReleaseVersion::current(env!("CARGO_PKG_VERSION"))?;
                    norlith_platform::update_helper::download_and_stage_update(
                        current,
                        &manifest,
                        &signature,
                        &asset,
                        &key,
                        &root,
                        install_dir,
                        0,
                    )?;
                    Ok(version)
                })();
            #[cfg(not(feature = "product"))]
            let result: std::result::Result<
                norlith_core::update::ReleaseVersion,
                String,
            > = Err("Update downloads are unavailable in this build.".to_string());
            let status = match result {
                Ok(version) => UpdateStatus::ReadyToInstall(version),
                Err(error) => UpdateStatus::DownloadFailed(error),
            };
            shell.set_update_status(status);
            shell.post(WM_APP_UPDATE_RESULT);
        });
    }

    /// Waits for an in-flight cleanup to finish, stops live sampling, and
    /// flushes the persistent profile stores before handing the swap to the
    /// exit helper. Any failure aborts before the program files are touched.
    fn prepare_update_install(&mut self) -> std::result::Result<(), String> {
        #[cfg(feature = "product")]
        {
            let registration = recorder_registration()?;
            if let Some(reason) = registration.update_install_blocker()? {
                return Err(reason);
            }
        }
        let started = Instant::now();
        while self.shell.is_running() {
            if started.elapsed() >= UPDATE_CLEANUP_DRAIN_TIMEOUT {
                return Err(
                    "A cleanup is still running after 30 seconds. Wait for it to finish, then install the update."
                        .to_string(),
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        self.stop_sampling();
        if let Err(error) = self.flush_profile_stores() {
            self.restart_telemetry_timer();
            return Err(error);
        }
        Ok(())
    }

    fn set_update_install_failed(&mut self, error: String) {
        self.shell
            .set_update_status(UpdateStatus::InstallFailed(error));
        self.sync_a11y();
        invalidate(self.window);
    }

    /// Launches the protected exit helper for a staged verified update and
    /// closes this window so the helper can replace the executable.
    fn start_update_install(&mut self) {
        let UpdateStatus::ReadyToInstall(version) = self.shell.update_status() else {
            return;
        };
        self.refresh_update_install_gate();
        if let Some(reason) = self.shell.update_install_blocker() {
            self.shell.set_status(reason);
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        #[cfg(feature = "product")]
        {
            let Some(program_data) = std::env::var_os("PROGRAMDATA") else {
                self.set_update_install_failed(
                    "The update install could not find ProgramData.".to_string(),
                );
                return;
            };
            let Some(root) = norlith_platform::update::update_root_from_programdata(
                &program_data.to_string_lossy(),
            ) else {
                self.set_update_install_failed(
                    "The update install could not resolve the update folder.".to_string(),
                );
                return;
            };
            let current_exe = match std::env::current_exe() {
                Ok(path) => path,
                Err(error) => {
                    self.set_update_install_failed(format!(
                        "The running program path could not be checked: {error}"
                    ));
                    return;
                }
            };
            let Some(install_dir) = current_exe.parent().map(PathBuf::from) else {
                self.set_update_install_failed(
                    "The update install has no installation folder.".to_string(),
                );
                return;
            };
            if let Err(error) = norlith_platform::update_helper::acquire_install_lock(&root) {
                self.set_update_install_failed(error);
                return;
            }
            if let Err(error) = self.prepare_update_install() {
                norlith_platform::update_helper::release_install_lock(&root);
                self.shell.set_status(error);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            self.shell
                .set_update_status(UpdateStatus::Installing(version));
            self.sync_a11y();
            invalidate(self.window);
            match norlith_platform::update_helper::launch_update_helper(
                &root,
                &install_dir,
                &current_exe,
            ) {
                Ok(_) => {
                    self.exit_requested = true;
                    let _ =
                        unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                }
                Err(error) => {
                    norlith_platform::update_helper::release_install_lock(&root);
                    self.restart_telemetry_timer();
                    self.set_update_install_failed(error);
                }
            }
        }
        #[cfg(not(feature = "product"))]
        {
            let _ = version;
            if let Err(error) = self.prepare_update_install() {
                self.shell.set_status(error);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            self.restart_telemetry_timer();
            self.set_update_install_failed(
                "Update installs are unavailable in this build.".to_string(),
            );
        }
    }

    /// Opens the official release page as the manual download fallback.
    fn open_latest_release_page(&mut self) {
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let url: Vec<u16> = norlith_core::update::LATEST_RELEASE_PAGE
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR::from_raw(verb.as_ptr()),
                PCWSTR::from_raw(url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            self.shell.set_status(format!(
                "The release page could not be opened (ShellExecute returned {code})."
            ));
            self.refresh_tooltip();
        }
    }

    fn navigate(&mut self, page: Page) {
        self.cancel_pending_chart_drill();
        let page = ui::resolve_visible_page(page, &self.sidebar_pages());
        if self.shell.combo_customize().is_some() {
            self.cancel_combo_customize();
        }
        self.shell.set_chart_menu(None);
        if self.shell.schedule_draft_open() {
            self.discard_schedule_popup();
        }
        self.shell.cancel_schedule_name_edit();
        self.shell.end_usage_search_edit();
        self.shell.end_process_search_edit();
        self.shell.end_protected_name_edit();
        self.shell.clear_selected_process();
        self.shell.navigate(page);
        if page == Page::Settings {
            self.refresh_recorder_view(false);
        } else if page == Page::About {
            self.refresh_update_install_gate();
        }
        self.reveal_sidebar_page(page);
        if self.focus.overlay_depth() == 0 {
            let pages = self.sidebar_pages();
            let inspecting = self.page_view.is_inspecting(page);
            self.focus.set_order(base_focus_order_for_section(
                page,
                &pages,
                inspecting,
                self.shell.settings_section(),
            ));
        }
        self.focus.focus(ui::page_entry(page).focus);
        self.sync_focus();
        self.hover.page_action = None;
        self.motion.set(motion::PAGE, 0.0);
        self.start_motion(
            motion::PAGE,
            1.0,
            motion::DURATION_EMPHASIZED,
            Easing::Decelerate,
        );
        self.restart_card_motion();
        self.restart_chart_motion();
        invalidate(self.window);
    }

    fn toggle_sidebar(&mut self) {
        let collapsed = self.shell.toggle_sidebar();
        self.hover = HoverState::default();
        self.start_motion(
            motion::SIDEBAR,
            if collapsed { 0.0 } else { 1.0 },
            motion::DURATION_STANDARD,
            Easing::Standard,
        );
        self.sync_sidebar_layout();
        invalidate(self.window);
    }

    fn reveal_sidebar_page(&mut self, page: Page) {
        let sidebar_pages = self.sidebar_pages();
        if !sidebar_pages.shows(page) {
            return;
        }
        let geometry = ui::sidebar_geometry_for(&self.layout, &sidebar_pages);
        let base = geometry.items[page.index()];
        let top_area = self.layout.brand_button.bottom + 8.0;
        let bottom_area = self.layout.height.max(top_area);
        let max_scroll = ui::sidebar_max_scroll_for(&self.layout, &sidebar_pages);
        let current = self.shell.sidebar_scroll();
        let next = if base.top - current < top_area {
            (base.top - top_area).clamp(0.0, max_scroll)
        } else if base.bottom - current > bottom_area {
            (base.bottom - bottom_area).clamp(0.0, max_scroll)
        } else {
            current
        };
        if (next - current).abs() > 0.01 {
            self.shell.set_sidebar_scroll(next);
        }
    }

    fn open_search(&mut self) {
        self.cancel_pending_chart_drill();
        if self.dialog.is_some() || self.shell.search_open() {
            return;
        }
        if self.shell.combo_customize().is_some() {
            self.cancel_combo_customize();
        }
        self.shell.set_chart_menu(None);
        if self.shell.schedule_draft_open() {
            self.discard_schedule_popup();
        }
        self.shell.cancel_schedule_name_edit();
        self.shell.end_usage_search_edit();
        self.shell.end_process_search_edit();
        self.shell.end_protected_name_edit();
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
        self.closing_search = None;
        self.search_selection_seen = Some(self.shell.search_selection());
        self.start_motion(
            motion::SEARCH,
            1.0,
            motion::DURATION_STANDARD,
            Easing::Standard,
        );
        self.sync_a11y();
        invalidate(self.window);
    }

    fn close_search(&mut self) {
        if !self.shell.search_open() {
            return;
        }
        let query = self.shell.search_query();
        let results = self.filter_search(&query);
        self.closing_search = Some(SearchCloseSnapshot {
            query,
            results,
            selection: self.shell.search_selection(),
            hovered_result: self.hover.result,
            field_focused: self.focus.active() == Some(search::SEARCH_INPUT_ID),
            close_focused: self.focus.active() == Some(search::SEARCH_CLOSE_ID),
            close_hovered: self.hover.search_close,
        });
        self.shell.close_search();
        self.search_caret = 0;
        let _ = self.focus.close_overlay_of(OverlayKind::Search);
        let sidebar_pages = self.sidebar_pages();
        let page = self.shell.current_page();
        let inspecting = self.page_view.is_inspecting(page);
        self.focus.set_order(base_focus_order_for_section(
            page,
            &sidebar_pages,
            inspecting,
            self.shell.settings_section(),
        ));
        self.sync_focus();
        self.hover = HoverState::default();
        self.start_motion(
            motion::SEARCH,
            0.0,
            motion::DURATION_STANDARD,
            Easing::Accelerate,
        );
        self.sync_a11y();
        invalidate(self.window);
    }

    fn open_dialog(&mut self, dialog: Dialog, action: DialogAction) {
        self.cancel_pending_chart_drill();
        if self.dialog.is_some() {
            return;
        }
        if self.shell.combo_customize().is_some() {
            self.cancel_combo_customize();
        }
        self.shell.set_chart_menu(None);
        if self.shell.schedule_draft_open() {
            self.discard_schedule_popup();
        }
        self.shell.cancel_schedule_name_edit();
        self.shell.end_usage_search_edit();
        self.shell.end_process_search_edit();
        self.shell.end_protected_name_edit();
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
        self.closing_dialog = None;
        self.hover = HoverState::default();
        self.sync_focus();
        self.start_motion(
            motion::DIALOG,
            1.0,
            motion::DURATION_STANDARD,
            Easing::Standard,
        );
        self.sync_a11y();
        invalidate(self.window);
    }

    fn confirm_dialog(&mut self) {
        let Some(open) = self.dialog.take() else {
            return;
        };
        self.finish_dialog(open, DialogChoice::Confirm);
    }

    fn cancel_dialog(&mut self) {
        let Some(open) = self.dialog.take() else {
            return;
        };
        self.finish_dialog(open, DialogChoice::Cancel);
    }

    fn dismiss_dialog(&mut self, reason: DialogCloseReason) {
        let Some(open) = self.dialog.take() else {
            return;
        };
        let choice = dialogs::close_choice(&open.dialog, reason);
        self.finish_dialog(open, choice);
    }

    fn finish_dialog(&mut self, open: OpenDialog, choice: DialogChoice) {
        #[cfg(feature = "product")]
        let pending_process = self.pending_process_action.take();
        let effect = dialog_effect(choice, open.action, open.dialog.kind);
        let page = self.shell.current_page();
        let sidebar_pages = self.sidebar_pages();
        let inspecting = self.page_view.is_inspecting(page);
        let _ = dialogs::restore_focus(
            &mut self.focus,
            base_focus_order_for_section(
                page,
                &sidebar_pages,
                inspecting,
                self.shell.settings_section(),
            ),
        );
        self.sync_focus();
        self.closing_dialog = Some(open.dialog);
        self.start_motion(
            motion::DIALOG,
            0.0,
            motion::DURATION_STANDARD,
            Easing::Accelerate,
        );
        match effect {
            DialogEffect::None => {}
            DialogEffect::Onboarding => {
                self.open_dialog(
                    Dialog::retention_question(),
                    DialogAction::OnboardingRetention,
                );
            }
            DialogEffect::OnboardingSkipped => {
                self.shell.complete_onboarding();
            }
            DialogEffect::OnboardingRetention { open_settings } => {
                self.shell.complete_onboarding();
                if open_settings {
                    self.open_settings_row(SettingsRow::Retention);
                }
            }
            DialogEffect::WhatsNew => {
                self.shell
                    .mark_whats_new_seen(crate::ui::dialogs::WHATS_NEW_ID);
            }
            DialogEffect::WhatsNewOpenSettings => {
                self.shell
                    .mark_whats_new_seen(crate::ui::dialogs::WHATS_NEW_ID);
                self.open_settings_row(SettingsRow::ChartFill);
            }
            DialogEffect::StartCleanup => {
                self.shell.navigate(Page::Overview);
                let inspecting = self.page_view.is_inspecting(Page::Overview);
                self.focus.set_order(base_focus_order_for(
                    Page::Overview,
                    &sidebar_pages,
                    inspecting,
                ));
                self.focus.focus(ui::page_entry(Page::Overview).focus);
                self.sync_focus();
                self.shell.start_cleanup();
                self.refresh_tooltip();
            }
            DialogEffect::ClearActivity => {
                self.shell.apply_page_command(PageCommand::ClearActivity);
                self.refresh_tooltip();
            }
            DialogEffect::ClearHistory => {
                let _ = self.history.clear();
                self.page_view.clear_chart_viewports();
                self.persist_chart_view();
                self.refresh_chart_focus_order();
                self.history_dirty = false;
                self.shell.set_status("Metric history cleared.");
                self.refresh_tooltip();
            }
            DialogEffect::ClearUsage => {
                let _ = self.usage.clear();
                self.usage_dirty = false;
                self.shell.set_usage_archive(self.usage.snapshot());
                self.shell.set_status("Usage history cleared.");
                self.refresh_tooltip();
            }
            DialogEffect::Export { range, json } => {
                let _ = self.shell.export_report(&self.history, json, range);
                self.refresh_tooltip();
            }
            DialogEffect::AcknowledgeAlerts => {
                self.acknowledge_alerts();
            }
            DialogEffect::StorageWarning => {
                self.open_settings_row(SettingsRow::Retention);
            }
            DialogEffect::EnableRecorder => {
                self.enable_recorder();
            }
            DialogEffect::RemoveRecorder => {
                self.remove_recorder_registration();
            }
            DialogEffect::DeleteRecorderData => {
                self.delete_recorder_data();
            }
            #[cfg(feature = "product")]
            DialogEffect::Process => {
                if let Some(pending) = pending_process {
                    self.confirm_process_action(pending);
                }
            }
        }
        self.sync_a11y();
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
        } else if let Some(entry) = ui::PAGE_REGISTRY.iter().find(|entry| entry.focus == active) {
            self.navigate(entry.page);
        } else if let Some(action) =
            pages::focus_action(self.shell.current_page(), active, &self.page_view)
        {
            self.activate_page_action(action);
        }
    }

    fn move_focus(&mut self, delta: i32) {
        let next = if delta >= 0 {
            self.focus.focus_next()
        } else {
            self.focus.focus_previous()
        };
        if next.is_some() {
            if let Some(active) = self.focus.active() {
                let page = self.shell.current_page();
                let needs_process_search_scroll = pages::process_search_focus_id(page)
                    == Some(active)
                    || pages::process_search_clear_focus_id(page) == Some(active);
                if needs_process_search_scroll {
                    self.reveal_process_search(page);
                } else if pages::range_focus_id(page) == Some(active)
                    || pages::presentation_focus_id(page) == Some(active)
                    || pages::is_chart_height_focus(page, active)
                    || pages::is_chart_resume_focus(page, active)
                {
                    self.reveal_chart_control(page, active);
                }
                if let Some(entry) = ui::PAGE_REGISTRY.iter().find(|entry| entry.focus == active) {
                    self.reveal_sidebar_page(entry.page);
                }
            }
            self.sync_focus();
            invalidate(self.window);
        }
    }

    /// Scroll the current page so its process search row is on screen when
    /// keyboard focus lands on that row.
    fn reveal_process_search(&mut self, page: Page) {
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport = ui::content_viewport(&self.layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let max_scroll = (content_height - viewport_height).max(0.0);
        if max_scroll > 0.0 {
            self.shell.set_scroll_offset(page, max_scroll);
        }
    }

    /// Scrolls the current page minimally so a focused timeline chart control
    /// is inside the viewport and exposes an accessibility node.
    fn reveal_chart_control(&mut self, page: Page, focus: FocusId) {
        let system_light = theme::system_is_light();
        let tokens = ui::tokens::for_settings(&self.shell.current_settings(), system_light);
        let content_height = self.measured_content_height(page, &tokens);
        let viewport = ui::content_viewport(&self.layout);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let current = self.shell.scroll_offset(page);
        let offset = ui::widgets::clamp_scroll_offset(current, content_height, viewport_height);
        let context = self.page_context(page, &tokens, &self.layout, viewport, offset);
        let Some(bounds) = pages::chart_control_bounds(&context, focus) else {
            return;
        };
        let margin = 8.0;
        let visible_top = offset + margin;
        let visible_bottom = offset + viewport_height - margin;
        let next = if bounds.top < visible_top {
            (bounds.top - margin).max(0.0)
        } else if bounds.bottom > visible_bottom {
            (bounds.bottom - viewport_height + margin).max(0.0)
        } else {
            offset
        };
        let next = ui::widgets::clamp_scroll_offset(next, content_height, viewport_height);
        if (next - current).abs() > 0.01 {
            self.shell.set_scroll_offset(page, next);
        }
    }

    fn move_search_selection(&mut self, delta: i32) {
        let query = self.shell.search_query();
        let results = self.filter_search(&query);
        let mut model = SearchModel {
            open: true,
            query,
            selection: self.shell.search_selection(),
        };
        model.move_selection(delta, results.len());
        if model.selection != self.shell.search_selection() {
            self.shell.set_search_selection(model.selection);
            self.sync_a11y();
            invalidate(self.window);
        }
    }

    fn activate_search_selection(&mut self) {
        let query = self.shell.search_query();
        let results = self.filter_search(&query);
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
                let system_light = theme::system_is_light();
                self.theme_blend_from = Some(ui::tokens::for_settings(
                    &self.shell.current_settings(),
                    system_light,
                ));
                self.shell.set_theme(theme_name);
                self.motion.set(motion::THEME, 0.0);
                self.start_motion(motion::THEME, 1.0, motion::DURATION_BLEND, Easing::Standard);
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
                invalidate(self.window);
            }
            SearchAction::SetRailEdgeLeft => {
                self.shell.set_rail_edge(RailEdge::Left);
                invalidate(self.window);
            }
            SearchAction::SetRailEdgeRight => {
                self.shell.set_rail_edge(RailEdge::Right);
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
            SearchAction::ClearActivity => {
                self.apply_page_command(PageCommand::ClearActivity);
            }
            SearchAction::ClearHistory => {
                self.apply_page_command(PageCommand::ClearHistory);
            }
            SearchAction::ExportCsv => {
                let range = self.page_view.range(Page::Activity);
                self.apply_page_command(PageCommand::Export { range, json: false });
            }
            SearchAction::ExportJson => {
                let range = self.page_view.range(Page::Activity);
                self.apply_page_command(PageCommand::Export { range, json: true });
            }
            SearchAction::ToggleAlertsEnabled => {
                self.apply_page_command(PageCommand::ToggleAlertsEnabled);
            }
            SearchAction::ToggleTrayNotifications => {
                self.apply_page_command(PageCommand::ToggleTrayNotifications);
            }
            SearchAction::ToggleQuietMode => {
                self.apply_page_command(PageCommand::ToggleQuietMode);
            }
            SearchAction::AcknowledgeAlerts => self.open_acknowledge_alerts_dialog(),
            SearchAction::AddSchedule => {
                self.apply_page_command(PageCommand::AddSchedule);
            }
        }
    }

    fn settings_section_scroll_limit(&self, section: pages::settings::SettingsSection) -> f32 {
        let viewport = ui::content_viewport(&self.layout);
        let content_width = pages::page_content_width(viewport);
        let measured = pages::settings::layout_for_state_selected(
            content_width,
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            section,
        );
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        (measured.content_height - viewport_height).max(0.0)
    }

    fn select_settings_section(&mut self, section: pages::settings::SettingsSection) {
        if self.shell.current_page() != Page::Settings {
            return;
        }
        let previous = self.shell.settings_section();
        let current = self.shell.scroll_offset(Page::Settings);
        self.shell.set_settings_section_scroll(previous, current);
        let saved = self.shell.settings_section_scroll(section);
        self.shell.select_settings_section(section);
        let max_scroll = self.settings_section_scroll_limit(section);
        self.shell
            .set_scroll_offset(Page::Settings, settings_scroll_within(saved, max_scroll));
        self.hover.page_action = None;
        if self.focus.overlay_depth() == 0 {
            let page = Page::Settings;
            let sidebar_pages = self.sidebar_pages();
            let inspecting = self.page_view.is_inspecting(page);
            self.focus.set_order(base_focus_order_for_section(
                page,
                &sidebar_pages,
                inspecting,
                section,
            ));
            self.focus
                .focus(pages::settings::SETTINGS_SECTION_PICKER_FOCUS);
            self.sync_focus();
        }
        self.restart_card_motion();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn open_acknowledge_alerts_dialog(&mut self) {
        let status = self.shell.alert_status();
        let messages: Vec<String> = status
            .active
            .iter()
            .filter(|alert| !alert.acknowledged)
            .map(|alert| alert.message.clone())
            .collect();
        if messages.is_empty() {
            self.shell.set_status("No active alerts to acknowledge.");
            self.sync_a11y();
            invalidate(self.window);
            return;
        }
        let dialog = Dialog::alert("Acknowledge health alerts?", messages.join("\n"));
        self.open_dialog(dialog, DialogAction::AcknowledgeAlerts);
    }

    fn open_settings_row(&mut self, row: SettingsRow) {
        self.navigate(Page::Settings);
        let section = settings_row_section(row);
        let previous = self.shell.settings_section();
        let current = self.shell.scroll_offset(Page::Settings);
        self.shell.set_settings_section_scroll(previous, current);
        self.shell.select_settings_section(section);
        self.shell.set_scroll_offset(Page::Settings, 0.0);
        self.refresh_chart_focus_order();
        let viewport = ui::content_viewport(&self.layout);
        let content_width = pages::page_content_width(viewport);
        let measured = pages::settings::layout_for_state_selected(
            content_width,
            self.shell.custom_protected_process_names().len(),
            !self.shell.alert_status().active.is_empty(),
            section,
        );
        let bounds = settings_row_bounds(&measured, row);
        let viewport_height = (viewport.bottom - viewport.top).max(0.0);
        let current = self.shell.scroll_offset(Page::Settings);
        let offset = settings_row_scroll_offset(
            current,
            bounds.top,
            bounds.bottom,
            measured.body_top,
            viewport_height,
            measured.content_height,
        );
        self.shell.set_scroll_offset(Page::Settings, offset);
        self.shell.set_settings_section_scroll(section, offset);
        let target = FocusId::new(row.target_id());
        if self.focus.focus(target) {
            self.sync_focus();
        } else {
            self.shell
                .set_focused_control(Some(row.target_id().to_string()));
            self.sync_a11y();
        }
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
        self.sync_a11y();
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
        self.sync_a11y();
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
        self.sync_a11y();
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

    fn insert_schedule_name_text(&mut self, text: &str) {
        let Some(mut draft) = self.shell.schedule_name_draft() else {
            return;
        };
        let filtered: String = text
            .chars()
            .map(|value| if value.is_control() { ' ' } else { value })
            .collect();
        if filtered.is_empty() {
            return;
        }
        let mut caret = self.shell.schedule_name_caret().min(draft.len());
        if !draft.is_char_boundary(caret) {
            caret = draft.len();
        }
        let remaining = 64usize.saturating_sub(draft.chars().count());
        if remaining == 0 {
            return;
        }
        let filtered: String = filtered.chars().take(remaining).collect();
        if filtered.is_empty() {
            return;
        }
        draft.insert_str(caret, &filtered);
        let caret = caret + filtered.len();
        self.shell.set_schedule_name_draft(draft, caret);
        self.sync_a11y();
        invalidate(self.window);
    }

    fn backspace_schedule_name(&mut self) {
        let Some(draft) = self.shell.schedule_name_draft() else {
            return;
        };
        let mut caret = self.shell.schedule_name_caret().min(draft.len());
        if !draft.is_char_boundary(caret) {
            caret = draft.len();
        }
        if caret == 0 {
            return;
        }
        let start = prev_char_boundary(&draft, caret);
        let mut updated = draft;
        updated.replace_range(start..caret, "");
        self.shell.set_schedule_name_draft(updated, start);
        self.sync_a11y();
        invalidate(self.window);
    }

    fn delete_schedule_name(&mut self) {
        let Some(draft) = self.shell.schedule_name_draft() else {
            return;
        };
        let mut caret = self.shell.schedule_name_caret().min(draft.len());
        if !draft.is_char_boundary(caret) {
            caret = draft.len();
        }
        if caret >= draft.len() {
            return;
        }
        let end = next_char_boundary(&draft, caret);
        let mut updated = draft;
        updated.replace_range(caret..end, "");
        self.shell.set_schedule_name_draft(updated, caret);
        self.sync_a11y();
        invalidate(self.window);
    }

    fn move_schedule_name_caret(&mut self, delta: i32) {
        let Some(draft) = self.shell.schedule_name_draft() else {
            return;
        };
        let caret = self.shell.schedule_name_caret().min(draft.len());
        let next = if delta < 0 {
            prev_char_boundary(&draft, caret)
        } else {
            next_char_boundary(&draft, caret)
        };
        self.shell.set_schedule_name_draft(draft, next);
        invalidate(self.window);
    }

    fn move_schedule_name_caret_to(&mut self, caret: usize) {
        let Some(draft) = self.shell.schedule_name_draft() else {
            return;
        };
        let caret = caret.min(draft.len());
        self.shell.set_schedule_name_draft(draft, caret);
        invalidate(self.window);
    }

    /// Commits the schedule name edit and returns whether editing ended.
    fn commit_schedule_name_edit(&mut self) -> bool {
        if !self.shell.schedule_name_editing() {
            return true;
        }
        match self.shell.commit_schedule_name_edit() {
            Ok(()) => {
                self.sync_focus();
                invalidate(self.window);
                true
            }
            Err(_) => {
                self.sync_a11y();
                invalidate(self.window);
                false
            }
        }
    }

    fn commit_protected_name_edit(&mut self) -> bool {
        if !self.shell.protected_name_editing() {
            return true;
        }
        match self.shell.commit_protected_name() {
            Ok(name) => {
                self.shell.set_status(format!("Protected {name}."));
                self.sync_a11y();
                invalidate(self.window);
                true
            }
            Err(error) => {
                self.shell.set_status(error);
                self.sync_a11y();
                invalidate(self.window);
                false
            }
        }
    }

    fn cancel_schedule_name_edit(&mut self) {
        if !self.shell.schedule_name_editing() {
            return;
        }
        self.shell.cancel_schedule_name_edit();
        self.sync_a11y();
        invalidate(self.window);
    }

    fn paste_clipboard(&mut self) {
        if let Some(text) = clipboard_text(self.window) {
            if self.shell.search_open() {
                self.insert_search_text(&text);
            } else if self.shell.schedule_name_editing() {
                self.insert_schedule_name_text(&text);
            } else if self.shell.protected_name_editing() {
                self.shell.append_protected_name(&text);
                self.sync_a11y();
                invalidate(self.window);
            } else if self.shell.usage_search_editing() {
                self.shell.append_usage_search(&text);
                invalidate(self.window);
            } else if self.shell.process_search_editing() {
                self.shell.append_process_search(&text);
                self.sync_a11y();
                invalidate(self.window);
            }
        }
    }

    fn char_input(&mut self, code: u32) {
        if self.dialog.is_some() {
            return;
        }
        let Some(value) = char::from_u32(code) else {
            return;
        };
        if value.is_control() {
            return;
        }
        if value == '/'
            && !self.shell.search_open()
            && !self.shell.schedule_draft_open()
            && !self.shell.schedule_name_editing()
            && !self.shell.protected_name_editing()
            && !self.shell.usage_search_editing()
            && !self.shell.process_search_editing()
            && self.shell.combo_customize().is_none()
        {
            self.open_search();
            return;
        }
        let mut text = String::new();
        text.push(value);
        if self.shell.schedule_draft_open() {
            if self.shell.schedule_name_editing() {
                self.insert_schedule_name_text(&text);
            } else if self.focus.active() == Some(pages::schedule::SCHEDULE_NAME_FOCUS)
                && self.shell.begin_schedule_name_edit()
            {
                self.insert_schedule_name_text(&text);
            }
        } else if self.shell.search_open() {
            self.insert_search_text(&text);
        } else if self.shell.schedule_name_editing() {
            self.insert_schedule_name_text(&text);
        } else if self.shell.protected_name_editing() {
            self.shell.append_protected_name(&text);
            self.sync_a11y();
            invalidate(self.window);
        } else if self.shell.usage_search_editing() {
            self.shell.append_usage_search(&text);
            self.sync_a11y();
            invalidate(self.window);
        } else if self.shell.process_search_editing() {
            self.shell.append_process_search(&text);
            self.sync_a11y();
            invalidate(self.window);
        }
    }

    fn key_down(&mut self, key: u16, ctrl: bool, shift: bool) {
        self.cancel_pending_chart_drill();
        if key == VK_SNAPSHOT.0 {
            if let Err(error) = open_screen_clip() {
                self.shell.set_status(error);
                self.sync_a11y();
                invalidate(self.window);
            }
            return;
        }
        if self.dialog.is_some() {
            if key == VK_ESCAPE.0 {
                self.dismiss_dialog(DialogCloseReason::Escape);
            } else if key == VK_TAB.0 {
                self.move_focus(if shift { -1 } else { 1 });
            } else if !ctrl && (key == VK_RETURN.0 || key == VK_SPACE.0) {
                self.activate_dialog_focus();
            }
            return;
        }
        if self.shell.schedule_draft_open() {
            if key == VK_ESCAPE.0 {
                self.discard_schedule_popup();
            } else if key == VK_TAB.0 {
                if self.shell.schedule_name_editing() {
                    let _ = self.commit_schedule_name_edit();
                }
                self.move_focus(if shift { -1 } else { 1 });
            } else if self.shell.schedule_name_editing() {
                if key == VK_RETURN.0 {
                    let _ = self.commit_schedule_name_edit();
                } else if key == VK_BACK.0 {
                    self.backspace_schedule_name();
                } else if key == VK_DELETE.0 {
                    self.delete_schedule_name();
                } else if key == VK_LEFT.0 {
                    self.move_schedule_name_caret(-1);
                } else if key == VK_RIGHT.0 {
                    self.move_schedule_name_caret(1);
                } else if key == VK_HOME.0 {
                    self.move_schedule_name_caret_to(0);
                } else if key == VK_END.0 {
                    let end = self
                        .shell
                        .schedule_name_draft()
                        .map(|draft| draft.len())
                        .unwrap_or(0);
                    self.move_schedule_name_caret_to(end);
                } else if ctrl && key == b'V' as u16 {
                    self.paste_clipboard();
                }
            } else if !ctrl && (key == VK_RETURN.0 || key == VK_SPACE.0) {
                self.activate_schedule_popup_focus();
            }
            return;
        }
        if self.shell.combo_customize().is_some() {
            self.combo_popup_key_down(key, ctrl, shift);
            return;
        }
        if self.shell.search_open() {
            if key == VK_ESCAPE.0 {
                self.close_search();
            } else if key == VK_UP.0 {
                self.move_search_selection(-1);
            } else if key == VK_DOWN.0 {
                self.move_search_selection(1);
            } else if !ctrl && key == VK_RETURN.0 {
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
        if self.shell.schedule_name_editing() {
            if key == VK_ESCAPE.0 {
                self.cancel_schedule_name_edit();
            } else if key == VK_RETURN.0 {
                self.commit_schedule_name_edit();
            } else if key == VK_TAB.0 {
                if self.commit_schedule_name_edit() {
                    self.move_focus(if shift { -1 } else { 1 });
                }
            } else if key == VK_BACK.0 {
                self.backspace_schedule_name();
            } else if key == VK_DELETE.0 {
                self.delete_schedule_name();
            } else if key == VK_LEFT.0 {
                self.move_schedule_name_caret(-1);
            } else if key == VK_RIGHT.0 {
                self.move_schedule_name_caret(1);
            } else if key == VK_HOME.0 {
                self.move_schedule_name_caret_to(0);
            } else if key == VK_END.0 {
                let end = self
                    .shell
                    .schedule_name_draft()
                    .map(|draft| draft.len())
                    .unwrap_or(0);
                self.move_schedule_name_caret_to(end);
            } else if ctrl && key == b'V' as u16 {
                self.paste_clipboard();
            }
            return;
        }
        if self.shell.protected_name_editing() {
            if key == VK_ESCAPE.0 {
                self.shell.end_protected_name_edit();
                self.sync_a11y();
                invalidate(self.window);
            } else if key == VK_RETURN.0 {
                let _ = self.commit_protected_name_edit();
            } else if key == VK_TAB.0 {
                let _ = self.commit_protected_name_edit();
                self.shell.end_protected_name_edit();
                self.move_focus(if shift { -1 } else { 1 });
            } else if key == VK_BACK.0 {
                self.shell.backspace_protected_name();
                invalidate(self.window);
            } else if key == VK_DELETE.0 {
                self.shell.clear_protected_name();
                invalidate(self.window);
            } else if ctrl && key == b'V' as u16 {
                self.paste_clipboard();
            }
            return;
        }
        if self.shell.usage_search_editing() {
            if key == VK_ESCAPE.0 || key == VK_RETURN.0 {
                self.shell.end_usage_search_edit();
                self.sync_a11y();
                invalidate(self.window);
            } else if key == VK_TAB.0 {
                self.shell.end_usage_search_edit();
                self.move_focus(if shift { -1 } else { 1 });
            } else if key == VK_BACK.0 {
                self.shell.backspace_usage_search();
                invalidate(self.window);
            } else if ctrl && key == b'V' as u16 {
                self.paste_clipboard();
            }
            return;
        }
        if self.shell.process_search_editing() {
            if key == VK_ESCAPE.0 || key == VK_RETURN.0 {
                self.shell.end_process_search_edit();
                self.sync_a11y();
                invalidate(self.window);
            } else if key == VK_TAB.0 {
                self.shell.end_process_search_edit();
                self.move_focus(if shift { -1 } else { 1 });
            } else if key == VK_BACK.0 {
                self.shell.backspace_process_search();
                invalidate(self.window);
            } else if ctrl && key == b'V' as u16 {
                self.paste_clipboard();
            }
            return;
        }
        if let Some(menu) = self.shell.chart_menu() {
            if !ctrl {
                let len = pages::chart_menu_len(menu.page, menu.kind);
                match chart_menu_key_outcome(key, len, menu.highlighted) {
                    Some(ChartMenuKeyOutcome::Cancel) => {
                        self.shell.set_chart_menu(None);
                        self.hover.page_action = None;
                        self.restore_chart_field_focus(menu.page, menu.kind);
                        invalidate(self.window);
                    }
                    Some(ChartMenuKeyOutcome::Tab) => {
                        self.shell.set_chart_menu(None);
                        self.move_focus(if shift { -1 } else { 1 });
                        self.sync_a11y();
                        invalidate(self.window);
                    }
                    Some(ChartMenuKeyOutcome::Highlight(index)) => {
                        let next = pages::set_chart_menu_highlight(menu, index);
                        self.set_chart_menu_highlight(next);
                    }
                    Some(ChartMenuKeyOutcome::Commit(index)) => {
                        let next = pages::set_chart_menu_highlight(menu, index);
                        self.shell.set_chart_menu(Some(next));
                        self.commit_chart_menu_highlight();
                    }
                    None => {}
                }
            }
            return;
        }
        let zoom_in_key = key == VK_OEM_PLUS.0 || key == VK_ADD.0;
        let zoom_out_key = key == VK_OEM_MINUS.0 || key == VK_SUBTRACT.0;
        let zoom_reset_key = key == b'0' as u16 || key == VK_NUMPAD0.0;
        if ctrl && (zoom_in_key || zoom_out_key || zoom_reset_key) {
            let page = self.shell.current_page();
            if !pages::has_timeline_chart(page) {
                return;
            }
            let changed = if zoom_reset_key {
                self.page_view.reset_chart_view(page)
            } else {
                let newest = self.newest_chart_time();
                if self.page_view.range(page) == Range::Live && !self.page_view.is_inspecting(page)
                {
                    self.page_view.zoom_live_window(page, zoom_in_key)
                } else {
                    self.page_view
                        .zoom_chart_time(page, newest, 0.5, zoom_in_key)
                }
            };
            if changed {
                self.persist_chart_view();
                self.refresh_chart_focus_order();
                self.sync_a11y();
                invalidate(self.window);
            }
            return;
        }
        if key == VK_F5.0 || (ctrl && key == b'R' as u16) {
            self.shell.refresh_memory();
            self.refresh_telemetry();
            self.refresh_tooltip();
            invalidate(self.window);
            return;
        }
        if ctrl && key == VK_RETURN.0 {
            self.apply_page_command(PageCommand::StartCleanup);
            return;
        }
        if ctrl && key == b'K' as u16 {
            self.open_search();
            return;
        }
        if self.shell.update_latency_open() {
            let options = norlith_core::settings::UPDATE_LATENCY_OPTIONS_MS;
            if key == VK_ESCAPE.0 {
                self.shell
                    .apply_page_command(PageCommand::ToggleUpdateLatencyMenu);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
            if key == VK_UP.0 || key == VK_DOWN.0 {
                let current = self.shell.current_settings().update_latency_ms;
                let index = options
                    .iter()
                    .position(|option| *option == current)
                    .unwrap_or(0);
                let next = if key == VK_UP.0 {
                    (index + options.len() - 1) % options.len()
                } else {
                    (index + 1) % options.len()
                };
                self.apply_page_command(PageCommand::SetUpdateLatency(options[next]));
                return;
            }
            if key == VK_RETURN.0 || key == VK_SPACE.0 {
                self.shell
                    .apply_page_command(PageCommand::ToggleUpdateLatencyMenu);
                self.sync_a11y();
                invalidate(self.window);
                return;
            }
        }
        if key == VK_TAB.0 {
            self.move_focus(if shift { -1 } else { 1 });
        } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
            self.activate_base_focus();
        }
    }

    fn click(&mut self, px: f32, py: f32) {
        self.sync_ui_scale();
        self.sync_sidebar_layout();
        let (x, y) = self.dip_point(px, py);
        if self.shell.combo_customize().is_some() {
            let Some((draft, layout)) = self.combo_popup_layout_current() else {
                return;
            };
            match pages::combo_popup_hit(&layout, x, y) {
                pages::ComboPopupHit::StyleOption(index) => {
                    if let Some(row) = draft.active_row {
                        self.commit_combo_choice(row, index);
                    }
                }
                pages::ComboPopupHit::Reset => self.reset_combo_customize(),
                pages::ComboPopupHit::Cancel => self.cancel_combo_customize(),
                pages::ComboPopupHit::Apply => self.apply_combo_customize(),
                pages::ComboPopupHit::Row(index) => {
                    if let Some(focus) = pages::combo_row_focus_id(index) {
                        if self.focus.focus(focus) {
                            self.sync_focus();
                        }
                    }
                    self.open_combo_row(index);
                }
                pages::ComboPopupHit::Card => {}
                pages::ComboPopupHit::Outside => self.cancel_combo_customize(),
            }
            return;
        }
        if self.shell.schedule_draft_open() {
            let Some(draft) = self.shell.schedule_draft() else {
                return;
            };
            let layout = pages::schedule::popup_layout(
                ui::window_bounds(&self.layout),
                draft.schedule.trigger,
            );
            match pages::schedule::popup_hit(&layout, x, y) {
                pages::schedule::SchedulePopupHit::Backdrop => self.discard_schedule_popup(),
                pages::schedule::SchedulePopupHit::Card => {
                    if self.shell.schedule_name_editing() {
                        let _ = self.commit_schedule_name_edit();
                    }
                }
                pages::schedule::SchedulePopupHit::Control { action, focus } => {
                    if self.focus.focus(focus) {
                        self.sync_focus();
                    }
                    let is_name_field = matches!(
                        action,
                        pages::Action::Command(PageCommand::BeginScheduleNameEdit)
                    );
                    if self.shell.schedule_name_editing() && !is_name_field {
                        let _ = self.commit_schedule_name_edit();
                    }
                    match action {
                        pages::Action::Command(PageCommand::SaveScheduleDraft) => {
                            self.save_schedule_popup()
                        }
                        pages::Action::Command(PageCommand::DiscardScheduleDraft) => {
                            self.discard_schedule_popup()
                        }
                        other => self.activate_page_action(other),
                    }
                }
            }
            return;
        }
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
                    let results = self.filter_search(&query);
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
        if self.shell.schedule_name_editing() {
            let on_name_field = self.page_hit_region(x, y).is_some_and(|region| {
                region.action == pages::Action::Command(PageCommand::BeginScheduleNameEdit)
            });
            if on_name_field {
                return;
            }
            if !self.commit_schedule_name_edit() {
                self.cancel_schedule_name_edit();
            }
        }
        if self.shell.protected_name_editing() {
            let on_name_control = self.page_hit_region(x, y).is_some_and(|region| {
                matches!(
                    region.action,
                    pages::Action::Command(PageCommand::BeginProtectedNameEdit)
                        | pages::Action::Command(PageCommand::CommitProtectedName)
                )
            });
            if !on_name_control {
                let _ = self.commit_protected_name_edit();
            }
        }
        if self.shell.usage_search_editing() {
            let on_search_field = self.page_hit_region(x, y).is_some_and(|region| {
                region.action == pages::Action::Command(PageCommand::BeginUsageSearchEdit)
            });
            if !on_search_field {
                self.shell.end_usage_search_edit();
            }
        }
        if self.shell.process_search_editing() {
            let on_search_field = self.page_hit_region(x, y).is_some_and(|region| {
                region.action == pages::Action::Command(PageCommand::BeginProcessSearchEdit)
            });
            if !on_search_field {
                self.shell.end_process_search_edit();
            }
        }
        if let Some(menu) = self.shell.chart_menu() {
            if self.chart_menu_scrollbar_at(&menu, x, y) {
                self.begin_chart_menu_scroll_drag(y);
                return;
            }
            let option = self.chart_menu_option_at(&menu, x, y);
            let field_region = self.page_hit_region(x, y).filter(|region| {
                matches!(
                    region.action,
                    pages::Action::OpenChartMenu(page, _) if page == menu.page
                )
            });
            match pages::chart_menu_click(option, field_region.is_some()) {
                pages::ChartMenuClick::Option(index) => {
                    if let Some(action) = chart_menu_action_at(menu, index) {
                        self.activate_page_action(action);
                    }
                }
                pages::ChartMenuClick::Field => {
                    if let Some(region) = field_region {
                        let combo_field_click = matches!(
                            region.action,
                            pages::Action::OpenChartMenu(
                                page,
                                pages::ChartMenuKind::Presentation
                            ) if page == menu.page
                                && self.page_view.presentation(page)
                                    == crate::ui::charts::ChartPresentation::Combo
                                && x < region.bounds.right - 26.0
                        );
                        if let Some(focus) = region.focus {
                            if self.focus.focus(focus) {
                                self.sync_focus();
                            }
                        }
                        if combo_field_click {
                            self.open_combo_customize(menu.page);
                        } else {
                            self.activate_page_action(region.action);
                        }
                    }
                }
                pages::ChartMenuClick::Dismiss => self.close_chart_menu(),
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
        let sidebar_pages = self.sidebar_pages();
        if let Some(page) = ui::sidebar_hit_scrolled_for(
            &self.layout,
            x,
            y,
            self.shell.sidebar_scroll(),
            &sidebar_pages,
        ) {
            self.focus.focus(ui::page_entry(page).focus);
            self.sync_focus();
            self.navigate(page);
            return;
        }
        if self.scrollbar_hit(x, y) {
            self.begin_scroll_drag(y);
            return;
        }
        if let Some(percent) = self.rail_preview_target(x, y) {
            self.dragging_rail_position = true;
            unsafe {
                let _ = SetCapture(self.window);
            }
            self.shell.preview_rail_position(percent);
            self.queue_rail_edit();
            return;
        }
        if let Some(region) = self.page_hit_region(x, y) {
            if let Some(focus) = region.focus {
                if self.focus.focus(focus) {
                    self.sync_focus();
                }
            }
            let page = self.shell.current_page();
            if matches!(
                region.action,
                pages::Action::OpenChartMenu(page, pages::ChartMenuKind::Presentation)
                    if page == self.shell.current_page()
                        && self.page_view.presentation(page)
                            == crate::ui::charts::ChartPresentation::Combo
                        && x < region.bounds.right - 26.0
            ) {
                self.open_combo_customize(page);
                return;
            }
            if chart_resize_handle_region(page, &region) {
                self.begin_chart_resize_drag(page, y);
                return;
            }
            if self.point_in_rail_size_slider(x, y) {
                self.dragging_rail_size = true;
                unsafe {
                    let _ = SetCapture(self.window);
                }
                self.drag_rail_size_to(x, y);
                return;
            }
            for kind in [
                ScaleSlider::AppUi,
                ScaleSlider::AppText,
                ScaleSlider::RailText,
            ] {
                if self.point_in_scale_slider(x, y, kind) {
                    match kind {
                        ScaleSlider::AppUi => self.dragging_app_ui_scale = true,
                        ScaleSlider::AppText => self.dragging_app_text_scale = true,
                        ScaleSlider::RailText => self.dragging_rail_text_scale = true,
                    }
                    unsafe {
                        let _ = SetCapture(self.window);
                    }
                    self.drag_scale_slider_to(x, kind);
                    return;
                }
            }
            self.activate_page_action(region.action);
        }
    }

    fn mouse_move(&mut self, px: f32, py: f32) {
        self.sync_ui_scale();
        self.sync_sidebar_layout();
        let (x, y) = self.dip_point(px, py);
        if let Some(pending) = self.pending_chart_drill {
            if !pending.released && pending.moved_away(x, y) {
                self.cancel_pending_chart_drill();
            }
        }
        let previous_mouse = self.mouse;
        self.mouse = Some((x, y));
        if self.dragging_scrollbar {
            self.drag_scrollbar_to(y);
        } else if self.chart_menu_scroll_drag {
            self.drag_chart_menu_scroll_to(y);
        } else if self.dragging_rail_size {
            self.drag_rail_size_to(x, y);
        } else if self.dragging_rail_position {
            self.drag_rail_preview_to(x, y);
        } else if self.dragging_app_ui_scale {
            self.drag_scale_slider_to(x, ScaleSlider::AppUi);
        } else if self.dragging_app_text_scale {
            self.drag_scale_slider_to(x, ScaleSlider::AppText);
        } else if self.dragging_rail_text_scale {
            self.drag_scale_slider_to(x, ScaleSlider::RailText);
        } else if let Some(drag) = self.chart_resize_drag.as_mut() {
            if drag.advance(y, &mut self.page_view) {
                invalidate(self.window);
            }
        }
        let previous = self.hover;
        let mut next = HoverState::default();
        if self.shell.schedule_draft_open() {
            if let Some(draft) = self.shell.schedule_draft() {
                let layout = pages::schedule::popup_layout(
                    ui::window_bounds(&self.layout),
                    draft.schedule.trigger,
                );
                if let pages::schedule::SchedulePopupHit::Control { action, .. } =
                    pages::schedule::popup_hit(&layout, x, y)
                {
                    next.schedule_popup = Some(action);
                }
            }
        } else if self.shell.combo_customize().is_some() {
            if let Some((_, layout)) = self.combo_popup_layout_current() {
                next.combo_popup = pages::combo_popup_hover(&layout, x, y);
            }
        } else if self.dialog.is_some() {
            if let Some(open) = self.dialog.as_ref() {
                let measured = ui::dialog_layout(&self.layout, &open.dialog);
                next.dialog = Some(measured.hit(x, y));
            }
        } else if self.shell.search_open() {
            let query = self.shell.search_query();
            let results = self.filter_search(&query);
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
            let sidebar_pages = self.sidebar_pages();
            next.page = ui::sidebar_hit_scrolled_for(
                &self.layout,
                x,
                y,
                self.shell.sidebar_scroll(),
                &sidebar_pages,
            );
            next.brand = ui::brand_hit(&self.layout, x, y);
            next.search = ui::search_button_hit(&self.layout, x, y);
            next.scrollbar = self.dragging_scrollbar || self.scrollbar_hit(x, y);
            next.page_action = if self.chart_menu_scroll_drag
                || self
                    .shell
                    .chart_menu()
                    .is_some_and(|menu| self.chart_menu_scrollbar_at(&menu, x, y))
            {
                None
            } else if self.dragging_scrollbar || self.chart_resize_drag.is_some() {
                None
            } else if let Some(menu) = self.shell.chart_menu() {
                if let Some(index) = self.chart_menu_option_at(&menu, x, y) {
                    chart_menu_action_at(menu, index)
                } else {
                    self.page_hit_region(x, y)
                        .map(|region| region.action)
                        .filter(|action| match action {
                            pages::Action::OpenChartMenu(page, _) => *page == menu.page,
                            _ => false,
                        })
                }
            } else {
                self.page_hit_region(x, y).map(|region| region.action)
            };
        }
        if previous != next || previous_mouse != Some((x, y)) {
            self.hover = next;
            invalidate(self.window);
        }
    }
}

/// Maps a resolved modal choice onto the host action it may run.
///
/// Cancel and dismiss never have a side effect; a destructive dialog resolves
/// its close paths to `Cancel` through `dialogs::close_choice`. Future receipt,
/// alert and export actions extend this mapping instead of reaching into host
/// state from the UI module.
fn confirmation_only(kind: DialogKind, effect: DialogEffect) -> DialogEffect {
    match kind {
        DialogKind::Confirmation => effect,
        DialogKind::Receipt | DialogKind::Export | DialogKind::Alert => DialogEffect::None,
    }
}

fn export_only(kind: DialogKind, effect: DialogEffect) -> DialogEffect {
    match kind {
        DialogKind::Export => effect,
        DialogKind::Confirmation | DialogKind::Receipt | DialogKind::Alert => DialogEffect::None,
    }
}

fn alert_only(kind: DialogKind, effect: DialogEffect) -> DialogEffect {
    match kind {
        DialogKind::Alert => effect,
        DialogKind::Confirmation | DialogKind::Receipt | DialogKind::Export => DialogEffect::None,
    }
}

fn dialog_effect(choice: DialogChoice, action: DialogAction, kind: DialogKind) -> DialogEffect {
    match choice {
        DialogChoice::Confirm => match action {
            DialogAction::None => DialogEffect::None,
            DialogAction::Onboarding => alert_only(kind, DialogEffect::Onboarding),
            DialogAction::OnboardingRetention => alert_only(
                kind,
                DialogEffect::OnboardingRetention {
                    open_settings: false,
                },
            ),
            DialogAction::WhatsNew => alert_only(kind, DialogEffect::WhatsNew),
            DialogAction::StartCleanup => confirmation_only(kind, DialogEffect::StartCleanup),
            DialogAction::ClearActivity => confirmation_only(kind, DialogEffect::ClearActivity),
            DialogAction::ClearHistory => confirmation_only(kind, DialogEffect::ClearHistory),
            DialogAction::ClearUsage => confirmation_only(kind, DialogEffect::ClearUsage),
            DialogAction::Export { range, json } => {
                export_only(kind, DialogEffect::Export { range, json })
            }
            DialogAction::AcknowledgeAlerts => alert_only(kind, DialogEffect::AcknowledgeAlerts),
            DialogAction::StorageWarning => confirmation_only(kind, DialogEffect::StorageWarning),
            DialogAction::EnableRecorder => confirmation_only(kind, DialogEffect::EnableRecorder),
            DialogAction::RemoveRecorder => confirmation_only(kind, DialogEffect::RemoveRecorder),
            DialogAction::DeleteRecorderData => {
                confirmation_only(kind, DialogEffect::DeleteRecorderData)
            }
            #[cfg(feature = "product")]
            DialogAction::Process => confirmation_only(kind, DialogEffect::Process),
        },
        DialogChoice::Cancel => match action {
            DialogAction::Onboarding => alert_only(kind, DialogEffect::OnboardingSkipped),
            DialogAction::OnboardingRetention => alert_only(
                kind,
                DialogEffect::OnboardingRetention {
                    open_settings: true,
                },
            ),
            DialogAction::WhatsNew => alert_only(kind, DialogEffect::WhatsNewOpenSettings),
            _ => DialogEffect::None,
        },
        DialogChoice::Dismiss => match action {
            DialogAction::Onboarding => alert_only(kind, DialogEffect::OnboardingSkipped),
            DialogAction::OnboardingRetention => alert_only(
                kind,
                DialogEffect::OnboardingRetention {
                    open_settings: false,
                },
            ),
            DialogAction::WhatsNew => alert_only(kind, DialogEffect::WhatsNew),
            _ => DialogEffect::None,
        },
    }
}

#[cfg(feature = "product")]
fn recorder_registration(
) -> std::result::Result<norlith_platform::service::ServiceRegistration, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("The program path could not be read: {error}"))?;
    Ok(norlith_platform::service::ServiceRegistration::new(
        executable.to_string_lossy().into_owned(),
        None,
    ))
}

#[cfg(feature = "product")]
fn now_unix_ms() -> u64 {
    crate::activity_store::system_time_to_unix_ms(SystemTime::now())
}

#[cfg(feature = "product")]
fn windows_directory() -> std::result::Result<String, String> {
    match std::env::var("WINDIR") {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => Err("The Windows directory is not available from WINDIR.".to_string()),
    }
}

#[cfg(feature = "product")]
fn shell_process_id() -> std::result::Result<u32, String> {
    let shell_window = unsafe { GetShellWindow() };
    if shell_window.is_invalid() {
        return Err(
            "The desktop shell window is unavailable, so Explorer cannot be identified."
                .to_string(),
        );
    }
    let mut pid = 0u32;
    let thread_id = unsafe { GetWindowThreadProcessId(shell_window, Some(&mut pid as *mut u32)) };
    if thread_id == 0 || pid == 0 {
        return Err(format!(
            "Could not determine the desktop shell process id (thread id {thread_id}, process id {pid})."
        ));
    }
    Ok(pid)
}

#[cfg(feature = "product")]
fn classify_process_request(
    action: HostProcessAction,
    facts: &norlith_platform::process::ProcessFacts,
) -> std::result::Result<(), String> {
    let app_pid = std::process::id();
    let app_facts = norlith_platform::process::query_process_facts(app_pid)
        .map_err(|error| format!("Could not determine Norlith Cleaner's session: {error}"))?;
    let windows_dir = windows_directory()?;
    norlith_platform::process::classify_process_action(
        action.platform(),
        facts,
        app_pid,
        app_facts.session_id,
        &windows_dir,
    )
}

#[cfg(feature = "product")]
fn process_confirmation_dialog(
    action: HostProcessAction,
    facts: &norlith_platform::process::ProcessFacts,
) -> Dialog {
    let verb = match action {
        HostProcessAction::Start => "Start",
        HostProcessAction::Stop => "Stop",
        HostProcessAction::Restart | HostProcessAction::RestartExplorer => "Restart",
    };
    let title = format!("{verb} {} (PID {})?", facts.name, facts.pid);
    let (body, confirm_label) = match action {
        HostProcessAction::Start => (
            "Another copy of the same executable starts de-elevated. The running process is not stopped.",
            "Start",
        ),
        HostProcessAction::Stop => (
            "The process is terminated without starting it again.",
            "Stop",
        ),
        HostProcessAction::Restart => (
            "The same executable starts again. Command-line arguments and the original working directory are not restored.",
            "Restart",
        ),
        HostProcessAction::RestartExplorer => (
            "Explorer desktop and taskbar will restart. Command-line arguments and the original working directory are not restored.",
            "Restart Explorer",
        ),
    };
    let mut dialog = Dialog::confirmation(title, body, confirm_label, true);
    let path_line = format!("Path: {}", facts.executable_path);
    dialog.detail_lines.push(path_line);
    dialog
}

#[cfg(feature = "product")]
fn refused_audit_record(
    action: HostProcessAction,
    action_id: String,
    pid: u32,
    facts: Option<&norlith_platform::process::ProcessFacts>,
    detail: &str,
    now_ms: u64,
) -> AuditRecord {
    let (process_name, executable_path, creation_time_100ns) = match facts {
        Some(facts) => (
            facts.name.clone(),
            facts.executable_path.clone(),
            facts.creation_time_100ns,
        ),
        None => (String::new(), String::new(), 0),
    };
    AuditRecord {
        action_id,
        timestamp_unix_ms: now_ms,
        action: action.audit_name().to_string(),
        pid,
        process_name,
        executable_path,
        creation_time_100ns,
        result: AuditResult::Refused,
        detail: detail.to_string(),
    }
}

/// Settings section that contains a searchable row.
fn settings_row_section(row: SettingsRow) -> pages::settings::SettingsSection {
    use pages::settings::SettingsSection as Section;
    match row {
        SettingsRow::Theme
        | SettingsRow::Icons
        | SettingsRow::StartWithWindows
        | SettingsRow::CloseToTray
        | SettingsRow::AppUiScale
        | SettingsRow::AppTextScale => Section::Appearance,
        SettingsRow::ChartFill | SettingsRow::ChartHeight => Section::Charts,
        SettingsRow::Rail
        | SettingsRow::MusicAutohide
        | SettingsRow::RailEdge
        | SettingsRow::RailStyle
        | SettingsRow::RailVariant
        | SettingsRow::RailTheme
        | SettingsRow::RailGradient
        | SettingsRow::RailColors
        | SettingsRow::RailTiming
        | SettingsRow::RailItems
        | SettingsRow::RailSize
        | SettingsRow::RailTextScale
        | SettingsRow::UpdateLatency => Section::Rail,
        SettingsRow::AlertClearance | SettingsRow::QuietHours => Section::Alerts,
        SettingsRow::Retention => Section::Data,
    }
}

/// Content-space rectangle of one Settings row targeted by search.
fn settings_row_bounds(layout: &pages::settings::SettingsLayout, row: SettingsRow) -> D2D_RECT_F {
    match row {
        SettingsRow::Theme => layout.theme_row.control,
        SettingsRow::Icons => layout.icon_pack_row.control,
        SettingsRow::StartWithWindows => layout.start_row.row,
        SettingsRow::CloseToTray => layout.tray_row.row,
        SettingsRow::AppUiScale => layout.app_ui_scale_row.row,
        SettingsRow::AppTextScale => layout.app_text_scale_row.row,
        SettingsRow::ChartFill => layout.chart_fill_tiles[0],
        SettingsRow::ChartHeight => layout.chart_height_row.row,
        SettingsRow::Rail => layout.rail_enabled_row.row,
        SettingsRow::MusicAutohide => layout.rail_music_autohide_row.row,
        SettingsRow::RailEdge => layout.rail_edge_row.control,
        SettingsRow::RailStyle => layout.rail_style_row.control,
        SettingsRow::RailVariant => layout.rail_variant_row.control,
        SettingsRow::RailTheme => layout.rail_theme_row.control,
        SettingsRow::RailGradient => layout.rail_gradient_row.row,
        SettingsRow::RailColors => layout.rail_accent_rows[0].row,
        SettingsRow::RailTiming => layout.rail_timing_rows[0].row,
        SettingsRow::RailItems => layout.rail_items_title,
        SettingsRow::RailSize => layout.rail_size_row.row,
        SettingsRow::RailTextScale => layout.rail_text_scale_row.row,
        SettingsRow::UpdateLatency => layout.update_latency_row.field,
        SettingsRow::AlertClearance => layout.hysteresis_title,
        SettingsRow::QuietHours => layout.quiet_hours_row.control,
        SettingsRow::Retention => layout.retention_row.control,
    }
}

fn settings_scroll_within(saved: f32, max_scroll: f32) -> f32 {
    let max_scroll = if max_scroll.is_finite() {
        max_scroll.max(0.0)
    } else {
        0.0
    };
    if saved.is_finite() {
        saved.max(0.0).min(max_scroll)
    } else {
        0.0
    }
}

/// Scroll offset that reveals a Settings row in the scrolling body below the
/// pinned heading/alert/picker while leaving it in place when already visible.
fn settings_row_scroll_offset(
    current: f32,
    row_top: f32,
    row_bottom: f32,
    body_top: f32,
    viewport_height: f32,
    content_height: f32,
) -> f32 {
    let current = if current.is_finite() {
        current.max(0.0)
    } else {
        0.0
    };
    let height = if viewport_height.is_finite() {
        viewport_height.max(0.0)
    } else {
        0.0
    };
    let body_top = if body_top.is_finite() {
        body_top.clamp(0.0, height)
    } else {
        0.0
    };
    let visible_top = current + body_top + SETTINGS_ROW_SCROLL_MARGIN;
    let visible_bottom = current + height - SETTINGS_ROW_SCROLL_MARGIN;
    let target = if row_top < visible_top {
        (row_top - body_top - SETTINGS_ROW_SCROLL_MARGIN).max(0.0)
    } else if row_bottom > visible_bottom {
        (row_bottom - height + SETTINGS_ROW_SCROLL_MARGIN).max(0.0)
    } else {
        current
    };
    ui::widgets::clamp_scroll_offset(target, content_height, height)
}

/// Looks up the page route whose sidebar entry owns an accessibility node id.
fn a11y_page_for_node(id: &str) -> Option<Page> {
    ui::PAGE_REGISTRY
        .iter()
        .find(|entry| entry.focus.as_str() == id)
        .map(|entry| entry.page)
}

/// Changes in this key are the alert state changes that replay the alert card
/// entrance: enablement, quiet state, active identities, severity and ack.
fn alert_motion_key(status: &AlertStatus) -> String {
    let mut key = format!(
        "{}:{}:{}:{}",
        status.enabled, status.quiet.manual, status.quiet.window_active, status.quiet.active
    );
    for alert in &status.active {
        key.push_str(&format!(
            "|{}:{:?}:{}",
            alert.name, alert.severity, alert.acknowledged
        ));
    }
    key
}

/// Clamps a motion channel value into a paint opacity.
pub(crate) fn clamp_alpha(value: f32) -> f32 {
    if value.is_finite() {
        ui::widgets::clamp01(value)
    } else {
        1.0
    }
}

/// What the host should do with the motion frame timer for a given state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MotionTimerAction {
    Keep,
    Stop,
    Start,
}

/// The motion timer runs only while a channel is unsettled: it starts once
/// when motion begins, stops at settle, and stays off on every idle paint.
fn motion_timer_action(settled: bool, timer_on: bool) -> MotionTimerAction {
    match (settled, timer_on) {
        (true, true) => MotionTimerAction::Stop,
        (false, false) => MotionTimerAction::Start,
        _ => MotionTimerAction::Keep,
    }
}

/// Builds paint-layer alphas from one sampled frame.
pub(crate) fn motion_alphas_from_frame(frame: &MotionFrame) -> MotionAlphas {
    MotionAlphas {
        page: clamp_alpha(frame.page),
        search: clamp_alpha(frame.search),
        dialog: clamp_alpha(frame.dialog),
        theme: clamp_alpha(frame.theme),
    }
}

/// Samples every motion channel the host paint path consumes, once per frame.
pub(crate) fn motion_alphas(motion: &MotionState, now: u64) -> MotionAlphas {
    let frame = motion.sample_frame(now);
    motion_alphas_from_frame(&frame)
}

fn alpha_draw(alpha: f32) -> AlphaDraw {
    let alpha = clamp_alpha(alpha);
    if alpha <= MOTION_ALPHA_EPSILON {
        AlphaDraw::Skip
    } else if alpha >= 1.0 - MOTION_ALPHA_EPSILON {
        AlphaDraw::Direct
    } else {
        AlphaDraw::Fade(alpha)
    }
}

/// Paints `draw` through one opacity layer when the sampled channel is partial,
/// skips it when the alpha has faded out, and paints directly when opaque.
pub(crate) fn paint_with_alpha(
    target: &ID2D1RenderTarget,
    bounds: D2D_RECT_F,
    alpha: f32,
    draw: impl FnOnce() -> Result<()>,
) -> Result<()> {
    match alpha_draw(alpha) {
        AlphaDraw::Skip => Ok(()),
        AlphaDraw::Direct => draw(),
        AlphaDraw::Fade(opacity) => {
            let layer = unsafe { target.CreateLayer(None) }?;
            let parameters = D2D1_LAYER_PARAMETERS {
                contentBounds: bounds,
                opacity,
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
                ..Default::default()
            };
            unsafe {
                target.PushLayer(&parameters as *const D2D1_LAYER_PARAMETERS, &layer);
            }
            let result = draw();
            let _ = unsafe { target.PopLayer() };
            result
        }
    }
}

fn union_rect(a: D2D_RECT_F, b: D2D_RECT_F) -> D2D_RECT_F {
    D2D_RECT_F {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// Converts client pixels into logical layout DIPs for the current DPI and app
/// UI scale. A zero DPI falls back to 96, matching `App::current_dpi`.
fn logical_scale(dpi: u32, ui_scale: f32) -> f32 {
    let dpi = if dpi == 0 { 96 } else { dpi } as f32;
    let ui_scale = if ui_scale.is_finite() && ui_scale > 0.0 {
        ui_scale
    } else {
        1.0
    };
    96.0 / dpi / ui_scale
}

/// Maps a physical client point into logical layout DIPs.
fn physical_to_logical(x: f32, y: f32, dpi: u32, ui_scale: f32) -> (f32, f32) {
    let scale = logical_scale(dpi, ui_scale);
    (x * scale, y * scale)
}

/// Converts a client DIP rectangle into client pixels for the current DPI.
/// A zero DPI falls back to 96, matching `App::current_dpi`.
#[cfg(test)]
fn client_pixel_bounds(rect: D2D_RECT_F, dpi: u32) -> A11yBounds {
    client_pixel_bounds_scaled(rect, dpi, 1.0)
}

fn client_pixel_bounds_scaled(rect: D2D_RECT_F, dpi: u32, ui_scale: f32) -> A11yBounds {
    let dpi_scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    let ui_scale = if ui_scale.is_finite() {
        ui_scale.max(0.01)
    } else {
        1.0
    };
    let scale = dpi_scale * ui_scale;
    A11yBounds::new(
        rect.left * scale,
        rect.top * scale,
        ((rect.right - rect.left) * scale).max(0.0),
        ((rect.bottom - rect.top) * scale).max(0.0),
    )
}

fn offset_bounds(bounds: A11yBounds, origin_x: i32, origin_y: i32) -> A11yBounds {
    A11yBounds::new(
        bounds.x + origin_x as f32,
        bounds.y + origin_y as f32,
        bounds.w,
        bounds.h,
    )
}

/// Accessibility bounds are stored in screen pixels: client DIPs scaled by the
/// window DPI and shifted by the client origin from `ClientToScreen`. UI
/// Automation bounding rectangles and hit testing both use this space.
#[cfg(test)]
fn screen_bounds(rect: D2D_RECT_F, dpi: u32, origin: (i32, i32)) -> A11yBounds {
    screen_bounds_scaled(rect, dpi, origin, 1.0)
}

fn screen_bounds_scaled(
    rect: D2D_RECT_F,
    dpi: u32,
    origin: (i32, i32),
    ui_scale: f32,
) -> A11yBounds {
    offset_bounds(
        client_pixel_bounds_scaled(rect, dpi, ui_scale),
        origin.0,
        origin.1,
    )
}

fn client_origin(hwnd: HWND) -> (i32, i32) {
    let mut point = POINT { x: 0, y: 0 };
    if unsafe { ClientToScreen(hwnd, &mut point) }.as_bool() {
        (point.x, point.y)
    } else {
        (0, 0)
    }
}

/// Builds the window's accessibility tree from one frame of shell, page,
/// search and dialog state. All node bounds are in screen pixels.
#[cfg(test)]
fn build_a11y_tree(frame: &A11yFrame<'_>, dpi: u32, origin: (i32, i32)) -> A11yTree {
    build_a11y_tree_scaled(frame, dpi, origin, 1.0)
}

fn build_a11y_tree_scaled(
    frame: &A11yFrame<'_>,
    dpi: u32,
    origin: (i32, i32),
    ui_scale: f32,
) -> A11yTree {
    let bounds = |rect: D2D_RECT_F| screen_bounds_scaled(rect, dpi, origin, ui_scale);
    let focused = |id: &str| frame.active.map_or(false, |active| active.as_str() == id);
    let mut tree = A11yTree::with_root(A11yRole::Pane, "Norlith Cleaner");
    let root = tree.root;
    tree.set_bounds(root, bounds(ui::window_bounds(frame.layout)));

    let mut base_order = Vec::new();
    let geometry =
        ui::sidebar_geometry_scrolled_for(frame.layout, frame.sidebar_scroll, frame.sidebar_pages);
    let sidebar = tree.add_child(
        root,
        a11y::sidebar_node("sidebar", "Navigation", bounds(frame.layout.sidebar)),
    );
    let brand_name = if frame.sidebar_collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };
    let mut brand = A11yNode::new("sidebar-brand", A11yRole::Button, brand_name)
        .with_bounds(bounds(frame.layout.brand_button))
        .with_actions([
            A11yAction::Invoke,
            A11yAction::SetFocus,
            A11yAction::Expand,
            A11yAction::Collapse,
        ]);
    brand.state.expanded = Some(!frame.sidebar_collapsed);
    brand.state.focused = focused("sidebar-brand");
    base_order.push(tree.add_child(sidebar, brand));
    let visible_top = bounds(frame.layout.brand_button).bottom();
    let sidebar_bounds = bounds(frame.layout.sidebar);
    let visible_bottom = sidebar_bounds.y + sidebar_bounds.h;
    for entry in frame.sidebar_pages.visible_entries() {
        let id = entry.focus.as_str();
        let item_bounds = bounds(geometry.items[entry.page.index()]);
        let mut node =
            a11y::button_node(id, frame.sidebar_pages.label_for(entry.page), item_bounds);
        node.actions.push(A11yAction::Select);
        node.state.selected = Some(entry.page == frame.page);
        node.state.focused = focused(id);
        node.state.offscreen = item_bounds.y < visible_top || item_bounds.bottom() > visible_bottom;
        base_order.push(tree.add_child(sidebar, node));
    }

    let topbar = tree.add_child(
        root,
        a11y::topbar_node("topbar", "Top bar", bounds(frame.layout.topbar)),
    );
    let mut search_button = a11y::button_node(
        "topbar-search",
        "Search",
        bounds(frame.layout.search_button),
    );
    search_button.state.focused = focused("topbar-search");
    base_order.push(tree.add_child(topbar, search_button));

    let page_node = tree.add_child(
        root,
        a11y::page_node(
            "page",
            frame.sidebar_pages.label_for(frame.page),
            bounds(frame.layout.content),
        ),
    );
    for entry in pages::focus_entries(frame.page) {
        let mut combined: Option<D2D_RECT_F> = None;
        for region in frame.page_hits {
            if region.focus == Some(entry.focus) {
                combined = Some(match combined {
                    Some(existing) => union_rect(existing, region.bounds),
                    None => region.bounds,
                });
            }
        }
        let Some(control_bounds) = combined else {
            continue;
        };
        let id = entry.focus.as_str();
        let mut node = if id == "page-schedule-name" {
            let mut node = A11yNode::new(id, A11yRole::Edit, entry.label)
                .with_bounds(bounds(control_bounds))
                .with_actions([A11yAction::Invoke, A11yAction::SetFocus, A11yAction::Select]);
            if let Some(value) = &frame.schedule_name {
                node.value = Some(value.clone());
            }
            node
        } else if matches!(
            entry.control,
            pages::PageControl::Range | pages::PageControl::Presentation
        ) {
            let is_range = entry.control == pages::PageControl::Range;
            let kind = if is_range {
                pages::ChartMenuKind::Range
            } else {
                pages::ChartMenuKind::Presentation
            };
            let value = frame.chart_controls.as_ref().and_then(|controls| {
                if is_range {
                    Some(controls.range_value.clone())
                } else {
                    Some(controls.presentation_value.clone())
                }
            });
            let expanded = frame
                .chart_controls
                .as_ref()
                .is_some_and(|controls| controls.open_menu == Some(kind));
            let mut node = A11yNode::new(id, A11yRole::Button, entry.label)
                .with_bounds(bounds(control_bounds))
                .with_actions([
                    A11yAction::Invoke,
                    A11yAction::SetFocus,
                    A11yAction::Select,
                    A11yAction::Expand,
                    A11yAction::Collapse,
                ]);
            if let Some(value) = value {
                node.value = Some(value);
            }
            node.state.expanded = Some(expanded);
            node
        } else {
            A11yNode::new(id, A11yRole::Button, entry.label)
                .with_bounds(bounds(control_bounds))
                .with_actions([A11yAction::Invoke, A11yAction::SetFocus, A11yAction::Select])
        };
        node.state.focused = focused(id);
        if id == pages::settings::CHART_FILL_FOCUS[0].as_str() {
            node.state.selected = Some(frame.chart_fill_direction == ChartFillDirection::FromLeft);
            node.help_text = Some(
                "Recording starts at the left edge; unfilled future time stays blank.".to_string(),
            );
        } else if id == pages::settings::CHART_FILL_FOCUS[1].as_str() {
            node.state.selected = Some(frame.chart_fill_direction == ChartFillDirection::Center);
            node.help_text = Some(
                "The elapsed span is centred in the fixed window; spare time is split evenly."
                    .to_string(),
            );
        } else if id == pages::settings::CHART_FILL_FOCUS[2].as_str() {
            node.state.selected = Some(frame.chart_fill_direction == ChartFillDirection::FromRight);
            node.help_text = Some(
                "Newest reading stays at the right edge; unfilled past time stays blank."
                    .to_string(),
            );
        }
        if matches!(
            entry.control,
            pages::PageControl::Range | pages::PageControl::Presentation
        ) {
            node.help_text = frame
                .chart_controls
                .as_ref()
                .and_then(|controls| controls.inspection.clone());
        }
        base_order.push(tree.add_child(page_node, node));
    }

    let mut chart_menu_order = Vec::new();
    if let Some(menu) = &frame.chart_menu {
        let kind_name = match menu.menu.kind {
            pages::ChartMenuKind::Range => "range",
            pages::ChartMenuKind::Presentation => "presentation",
        };
        let mut list = A11yNode::new(
            format!(
                "page-{}-{}-menu",
                pages::page_route_slug(frame.page),
                kind_name
            ),
            A11yRole::List,
            format!("{} options", kind_name),
        )
        .with_bounds(bounds(menu.layout.list));
        list.state.focusable = false;
        let list_node = tree.add_child(page_node, list);
        for (index, option) in menu.options.iter().enumerate() {
            let Some(option_rect) = menu.layout.options.get(index).copied() else {
                continue;
            };
            let visible_rect = pages::clip_rect(option_rect, menu.layout.list);
            let mut node = A11yNode::new(
                option.id.as_str(),
                A11yRole::ListItem,
                option.label.as_str(),
            )
            .with_bounds(bounds(option_rect))
            .with_actions([
                A11yAction::Invoke,
                A11yAction::Select,
                A11yAction::SetFocus,
            ]);
            node.state.focused = menu.menu.highlighted == index;
            node.state.selected = Some(option.selected);
            node.state.offscreen = visible_rect.is_none();
            chart_menu_order.push(tree.add_child(list_node, node));
        }
    }

    let mut combo_popup_order = Vec::new();
    if let Some(popup) = &frame.combo_popup {
        let mut container =
            a11y::dialog_node("combo-popup", "Customize Combo", bounds(popup.layout.card));
        container.help_text = Some("Draft: changes apply together.".to_string());
        let container_node = tree.add_child(root, container);
        for (index, row) in popup.layout.rows.iter().enumerate() {
            let Some(row_draft) = popup.draft.rows.get(index) else {
                continue;
            };
            let Some(focus_id) = pages::combo_row_focus_id(index) else {
                continue;
            };
            let style_label = pages::combo_style_choice_label(row_draft.style);
            let mut node = A11yNode::new(
                focus_id.as_str(),
                A11yRole::Button,
                format!("{}, drawing style, {}", row_draft.label, style_label),
            )
            .with_bounds(bounds(row.field))
            .with_actions([
                A11yAction::Invoke,
                A11yAction::SetFocus,
                A11yAction::Select,
                A11yAction::Expand,
                A11yAction::Collapse,
            ]);
            node.state.focused = focused(focus_id.as_str());
            node.state.expanded = Some(popup.draft.active_row == Some(index));
            node.state.selected = Some(popup.draft.active_row == Some(index));
            let row_node = tree.add_child(container_node, node);
            combo_popup_order.push(row_node);
            if popup.draft.active_row == Some(index) {
                if let Some(list) = &popup.layout.layer_list {
                    let choices = popup.draft.row_choices(index);
                    for (option_index, choice) in choices.iter().enumerate() {
                        let Some(option_rect) = list.options.get(option_index).copied() else {
                            continue;
                        };
                        let id = pages::combo_style_option_id(index, option_index);
                        let label = pages::combo_style_choice_label(*choice);
                        let mut option = A11yNode::new(id.as_str(), A11yRole::ListItem, label)
                            .with_bounds(bounds(option_rect))
                            .with_actions([
                                A11yAction::Invoke,
                                A11yAction::Select,
                                A11yAction::SetFocus,
                            ]);
                        option.state.selected =
                            Some(popup.draft.current_choice_index(index) == option_index);
                        option.state.enabled = !popup.draft.choice_disabled(index, option_index);
                        option.state.offscreen = pages::clip_rect(option_rect, list.list).is_none();
                        tree.add_child(row_node, option);
                    }
                }
            }
        }
        for (focus_id, label, button_bounds) in [
            (
                pages::COMBO_RESET_FOCUS,
                "Reset to default",
                popup.layout.reset,
            ),
            (pages::COMBO_CANCEL_FOCUS, "Cancel", popup.layout.cancel),
            (pages::COMBO_APPLY_FOCUS, "Apply", popup.layout.apply),
        ] {
            let mut node = a11y::button_node(focus_id.as_str(), label, bounds(button_bounds));
            node.state.focused = focused(focus_id.as_str());
            combo_popup_order.push(tree.add_child(container_node, node));
        }
    }

    let mut search_order = Vec::new();
    if let Some(search) = &frame.search {
        let mut overlay = A11yNode::new("search-overlay", A11yRole::Pane, "Search")
            .with_bounds(bounds(frame.layout.search_palette));
        overlay.state.focusable = false;
        let overlay_node = tree.add_child(root, overlay);
        let field_id = search::SEARCH_INPUT_ID.as_str();
        let mut field = a11y::search_field_node(
            field_id,
            "Search",
            search.query,
            bounds(ui::search_field_bounds(frame.layout)),
        );
        field.state.focused = focused(field_id);
        search_order.push(tree.add_child(overlay_node, field));
        let close_id = search::SEARCH_CLOSE_ID.as_str();
        let mut close = a11y::button_node(
            close_id,
            "Close search",
            bounds(ui::search_close_bounds(frame.layout)),
        );
        close.state.focused = focused(close_id);
        search_order.push(tree.add_child(overlay_node, close));
        let capacity = ui::search_result_capacity(frame.layout);
        let (start, visible) =
            search::visible_result_range(search.results.len(), search.selection, capacity);
        for slot in 0..visible {
            let index = start + slot;
            let Some(item) = search.results.get(index).copied() else {
                continue;
            };
            let Some(result_bounds) = ui::search_result_bounds(frame.layout, slot) else {
                continue;
            };
            let id = search::result_node_id(index);
            let mut result = a11y::search_result_node(
                id.as_str(),
                search::display_title(&item, frame.sidebar_pages),
                bounds(result_bounds),
            );
            result.help_text = Some(item.subtitle.to_string());
            result.state.selected = Some(index == search.selection);
            result.state.focused = focused(id.as_str());
            tree.add_child(overlay_node, result);
        }
    }

    let mut schedule_popup_order = Vec::new();
    if let Some(popup) = &frame.schedule_popup {
        let title = if popup.draft.original_index.is_some() {
            "Edit schedule"
        } else {
            "Add schedule"
        };
        let mut container = a11y::dialog_node("schedule-popup", title, bounds(popup.layout.bounds));
        container.help_text = Some("Draft · changes are not saved yet.".to_string());
        let popup_node = tree.add_child(root, container);
        for control in pages::schedule::popup_controls(&popup.layout) {
            let mut node = if control.focus == pages::schedule::SCHEDULE_NAME_FOCUS {
                let mut node = A11yNode::new(control.focus.as_str(), A11yRole::Edit, control.label)
                    .with_bounds(bounds(control.bounds))
                    .with_actions([A11yAction::Invoke, A11yAction::SetFocus, A11yAction::Select]);
                node.value = Some(popup.name.clone());
                node
            } else {
                A11yNode::new(control.focus.as_str(), A11yRole::Button, control.label)
                    .with_bounds(bounds(control.bounds))
                    .with_actions([A11yAction::Invoke, A11yAction::SetFocus, A11yAction::Select])
            };
            node.state.focused = focused(control.focus.as_str());
            schedule_popup_order.push(tree.add_child(popup_node, node));
        }
    }

    let mut dialog_order = Vec::new();
    if let Some(dialog_view) = &frame.dialog {
        let dialog = dialog_view.dialog;
        let measured = dialog_view.layout;
        let mut container =
            a11y::dialog_node("dialog", dialog.title.as_str(), bounds(measured.bounds));
        container.help_text = Some(dialog.body.clone());
        let dialog_node = tree.add_child(root, container);
        for focus in dialogs::focus_order(dialog) {
            let (name, button_bounds) = if focus == dialogs::DIALOG_CONFIRM_ID {
                (
                    dialog.confirm_label.as_deref().unwrap_or("Confirm"),
                    measured.confirm_button,
                )
            } else if focus == dialogs::DIALOG_CANCEL_ID {
                (
                    dialog.cancel_label.as_deref().unwrap_or("Cancel"),
                    measured.cancel_button,
                )
            } else {
                ("Close", measured.close_button)
            };
            let mut button = a11y::button_node(focus.as_str(), name, bounds(button_bounds));
            button.state.focused = focused(focus.as_str());
            dialog_order.push(tree.add_child(dialog_node, button));
        }
    }

    base_order.extend(chart_menu_order.clone());
    let _ = tree.sync_from_focus(frame.active.map(|id| id.as_str()));
    if let Some(menu) = &frame.chart_menu {
        let highlighted = menu
            .menu
            .highlighted
            .min(menu.options.len().saturating_sub(1));
        if let Some(&node_index) = chart_menu_order.get(highlighted) {
            tree.set_focus(Some(node_index));
        }
    }
    if frame.dialog.is_some() {
        tree.set_focus_order(dialog_order);
    } else if frame.schedule_popup.is_some() {
        tree.set_focus_order(schedule_popup_order);
    } else if frame.combo_popup.is_some() {
        tree.set_focus_order(combo_popup_order);
    } else if frame.search.is_some() {
        tree.set_focus_order(search_order);
    } else {
        tree.set_focus_order(base_order);
    }
    tree
}

/// COM apartment acquired for the UI thread's accessibility provider.
struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn initialize() -> Self {
        let code = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.0;
        Self {
            uninitialize: code >= 0,
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Shell focus order plus the current page's focusable controls.
fn base_focus_order(page: Page, sidebar_pages: &ui::SidebarPages) -> Vec<FocusId> {
    base_focus_order_for(page, sidebar_pages, true)
}

fn base_focus_order_for(
    page: Page,
    sidebar_pages: &ui::SidebarPages,
    inspecting: bool,
) -> Vec<FocusId> {
    base_focus_order_for_section(
        page,
        sidebar_pages,
        inspecting,
        pages::settings::SettingsSection::Appearance,
    )
}

fn base_focus_order_for_section(
    page: Page,
    sidebar_pages: &ui::SidebarPages,
    inspecting: bool,
    settings_section: pages::settings::SettingsSection,
) -> Vec<FocusId> {
    let mut order = ui::shell_focus_order_for(sidebar_pages);
    let mut page_order = if page == Page::Settings {
        pages::settings_focus_order_for(settings_section)
    } else {
        pages::focus_order(page)
    };
    if !inspecting {
        if let Some(resume) = pages::chart_resume_focus_id(page) {
            page_order.retain(|focus| *focus != resume);
        }
    }
    order.extend(page_order);
    order
}

/// Canonical unit names stored with live history samples.
fn metric_unit_name(unit: MetricUnit) -> &'static str {
    match unit {
        MetricUnit::Percent => "percent",
        MetricUnit::Bytes => "bytes",
        MetricUnit::BytesPerSecond => "bytes_per_second",
        MetricUnit::Hertz => "hertz",
        MetricUnit::Celsius => "celsius",
        MetricUnit::Watts => "watts",
        MetricUnit::Seconds => "seconds",
        MetricUnit::Minutes => "minutes",
        MetricUnit::Count => "count",
        MetricUnit::Text => "text",
    }
}

/// Records only live, fresh readings from the bundle into local history.
///
/// Preview, estimate, stored-history and unavailable entries are never offered
/// by `history_hints().live_metrics` and are checked again here.
fn record_live_samples(bundle: &TelemetryBundle, history: &mut HistoryStore) -> bool {
    let mut recorded = false;
    let hints = bundle.history_hints();
    for metric in hints.live_metrics {
        let Some(entry) = pages::metric_entry(bundle, metric) else {
            continue;
        };
        if entry.provenance() != Provenance::Live || !entry.is_live() {
            continue;
        }
        let value = entry.value.value;
        if !value.is_finite() {
            continue;
        }
        let at_unix_ms = entry.captured_at.saturating_mul(1000);
        if history.record_metric(
            at_unix_ms,
            metric,
            metric_unit_name(entry.value.unit),
            value,
        ) {
            recorded = true;
        }
    }
    recorded
}

fn record_usage_metrics(bundle: &TelemetryBundle, usage: &mut UsageStore) -> bool {
    let mut recorded = false;
    for metric in bundle.history_hints().live_metrics {
        let Some(entry) = pages::metric_entry(bundle, metric) else {
            continue;
        };
        if entry.provenance() != Provenance::Live || !entry.is_live() {
            continue;
        }
        let value = entry.value.value;
        if !value.is_finite() {
            continue;
        }
        let at_ms = entry.captured_at.saturating_mul(1000);
        if usage.record_metric_sample(
            metric.as_str(),
            metric_unit_name(entry.value.unit),
            at_ms,
            value,
        ) {
            recorded = true;
        }
    }
    recorded
}

fn parse_capacity_mwh(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let value = trimmed.strip_suffix(" Wh")?.trim().parse::<f64>().ok()?;
    if value.is_finite() && value > 0.0 {
        Some(value * 1000.0)
    } else {
        None
    }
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
        WM_GETOBJECT => {
            let prepared = APP.with(|state| {
                let borrowed = state.borrow();
                borrowed.as_ref().and_then(|app| {
                    app.sync_a11y();
                    unsafe { a11y::prepare_wm_getobject(hwnd, lparam, &app.a11y) }
                })
            });
            match prepared {
                Some(provider) => unsafe {
                    a11y::return_raw_element_provider(hwnd, wparam, lparam, &provider)
                },
                None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
            }
        }
        WM_GETMINMAXINFO => {
            let info = lparam.0 as *mut MINMAXINFO;
            if !info.is_null() {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let scale = dpi as f32 / 96.0;
                let style = main_window_style();
                let mut outer = RECT {
                    left: 0,
                    top: 0,
                    right: (crate::ui::tokens::MIN_CLIENT_WIDTH_DIP * scale).round() as i32,
                    bottom: (crate::ui::tokens::MIN_CLIENT_HEIGHT_DIP * scale).round() as i32,
                };
                let _ = unsafe { AdjustWindowRectExForDpi(&mut outer, style.0, 0, 0, dpi) };
                unsafe {
                    (*info).ptMinTrackSize.x = (outer.right - outer.left).max(1);
                    (*info).ptMinTrackSize.y = (outer.bottom - outer.top).max(1);
                }
            }
            LRESULT(0)
        }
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
                    if !app.begin_chart_bar_press(x, y) {
                        app.pressed_action = app.hover.page_action;
                        app.click(x, y);
                    }
                    invalidate(app.window);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = x_from_lparam(lparam);
            let y = y_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.cancel_pending_chart_drill();
                    let (dip_x, dip_y) = app.dip_point(x, y);
                    let overlay_active = app.dialog.is_some()
                        || app.closing_dialog.is_some()
                        || app.closing_search.is_some()
                        || app.shell.search_open()
                        || app.shell.schedule_draft_open()
                        || app.shell.schedule_name_editing()
                        || app.shell.usage_search_editing()
                        || app.shell.process_search_editing()
                        || app.shell.combo_customize().is_some()
                        || app.shell.chart_menu().is_some();
                    if overlay_active {
                        app.pressed_action = app.hover.page_action;
                        app.click(x, y);
                    } else if app.chart_resize_handle_at(dip_x, dip_y) {
                        app.chart_resize_drag = None;
                        app.apply_page_command(PageCommand::ResetChartHeight);
                    } else if app.chart_plot_at(dip_x, dip_y).is_some()
                        && !app.chart_bar_drill_blocked(dip_x, dip_y)
                    {
                        let page = app.shell.current_page();
                        if app.page_view.reset_chart_view(page) {
                            app.persist_chart_view();
                            app.refresh_chart_focus_order();
                            app.hover.page_action = None;
                            app.sync_a11y();
                            invalidate(app.window);
                        }
                    } else {
                        app.pressed_action = app.hover.page_action;
                        app.click(x, y);
                        invalidate(app.window);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = x_from_lparam(lparam);
            let y = y_from_lparam(lparam);
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    if app.pressed_action.is_some() && (wparam.0 & 0x0001) == 0 {
                        app.pressed_action = None;
                        invalidate(app.window);
                    }
                    app.mouse_move(x, y);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = x_from_lparam(lparam);
            let y = y_from_lparam(lparam);
            let release_capture = APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.finish_chart_bar_press(x, y);
                    if app.pressed_action.take().is_some() {
                        invalidate(app.window);
                    }
                    app.release_drag()
                } else {
                    false
                }
            });
            if release_capture {
                // SAFETY: the window took capture for the drag that just ended
                // and the state borrow is dropped, so the synchronous
                // WM_CAPTURECHANGED handler can borrow the state again.
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.cancel_pending_chart_drill();
                    if app.pressed_action.take().is_some() {
                        invalidate(app.window);
                    }
                    if app.dragging_rail_size
                        || app.dragging_rail_position
                        || app.dragging_app_ui_scale
                        || app.dragging_app_text_scale
                        || app.dragging_rail_text_scale
                    {
                        app.shell.finish_rail_preview(false);
                        app.flush_rail_edit();
                    }
                    app.dragging_scrollbar = false;
                    app.chart_menu_scroll_drag = false;
                    app.dragging_rail_size = false;
                    app.dragging_rail_position = false;
                    app.dragging_app_ui_scale = false;
                    app.dragging_app_text_scale = false;
                    app.dragging_rail_text_scale = false;
                    if app.chart_resize_drag.is_some() {
                        let persisted = app.shell.current_settings().chart_height_dip;
                        let _ = cancel_chart_resize(
                            &mut app.chart_resize_drag,
                            &mut app.page_view,
                            persisted,
                        );
                        app.sync_a11y();
                        invalidate(app.window);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0 || (wparam.0 & 0x0008) != 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0 || (wparam.0 & 0x0004) != 0;
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.wheel(delta, ctrl, shift);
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
            if wparam.0 == RAIL_EDIT_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        if app.rail_edit_pending {
                            app.flush_rail_edit();
                        }
                    }
                });
            } else if wparam.0 == MOTION_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_timer();
                    }
                });
            } else if wparam.0 == TELEMETRY_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_telemetry_timer();
                    }
                });
            } else if wparam.0 == TOAST_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_toast_timer();
                    }
                });
            } else if wparam.0 == VALUE_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_value_timer();
                    }
                });
            } else if wparam.0 == CHART_DRILL_TIMER_ID {
                APP.with(|state| {
                    if let Some(app) = state.borrow_mut().as_mut() {
                        app.on_chart_drill_timer();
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
                    app.refresh_update_install_gate();
                    app.refresh_tooltip();
                    app.sync_ui_scale();
                    app.apply_retention_policy();
                    crate::ui::charts::set_text_scale_percent(
                        app.shell.window_settings().app_text_scale_percent,
                    );
                    rail::apply_settings(hwnd, &app.shell, app.rail_identity);
                    if !matches!(app.shell.update_status(), UpdateStatus::Installing(_)) {
                        let interval = app
                            .shell
                            .current_settings()
                            .update_latency_ms
                            .max(norlith_core::settings::UPDATE_LATENCY_MIN_MS);
                        let armed =
                            unsafe { SetTimer(Some(hwnd), TELEMETRY_TIMER_ID, interval, None) };
                        app.telemetry_timer_on = armed != 0;
                    }
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.refresh_update_install_gate();
                    app.refresh_tooltip();
                    app.sync_a11y();
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_APP_PROCESS_ACTION_DONE => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.shell.refresh_memory();
                    app.refresh_telemetry();
                    app.refresh_tooltip();
                    app.sync_a11y();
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
        WM_APP_OPEN_RAIL_CONTROLS => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.open_settings_row(SettingsRow::RailStyle);
                    app.bring_to_front();
                }
            });
            LRESULT(0)
        }
        WM_APP_PROBE_STATS => {
            let value = APP.with(|state| {
                let borrowed = state.borrow();
                let Some(app) = borrowed.as_ref() else {
                    return 0usize;
                };
                match wparam.0 {
                    0 => app.paint_count,
                    1 => app.telemetry_paint_count,
                    2 => app.animation_paint_count,
                    3 => {
                        let now = app.now_ms();
                        let timer = if app.timer_on { 1usize } else { 0 };
                        let settled = if app.motion.is_settled(now) { 2 } else { 0 };
                        let value_tween = if app.value_tween_started.is_some() {
                            4
                        } else {
                            0
                        };
                        timer | settled | value_tween
                    }
                    _ => 0,
                }
            });
            LRESULT(value as isize)
        }
        WM_APP_TRAY_CLEAN => {
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.bring_to_front();
                    if app.dialog.is_none() {
                        app.apply_page_command(PageCommand::StartCleanup);
                    }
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
                    if app.shell.schedule_draft_open() {
                        app.discard_schedule_popup();
                    }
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
                if let Some(mut app) = taken {
                    if app.timer_on {
                        unsafe {
                            let _ = KillTimer(Some(app.window), MOTION_TIMER_ID);
                        }
                    }
                    if app.telemetry_timer_on {
                        unsafe {
                            let _ = KillTimer(Some(app.window), TELEMETRY_TIMER_ID);
                        }
                    }
                    unsafe {
                        let _ = KillTimer(Some(app.window), TOAST_TIMER_ID);
                    }
                    if app.value_timer_on {
                        unsafe {
                            let _ = KillTimer(Some(app.window), VALUE_TIMER_ID);
                        }
                    }
                    unsafe {
                        let _ = KillTimer(Some(app.window), CHART_DRILL_TIMER_ID);
                    }
                    app.shutdown_history();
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
    let _com = ComGuard::initialize();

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
        style: CS_DBLCLKS,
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
    let style = main_window_style();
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

    let mut sampler = Sampler::new();
    let mut telemetry_collector = TelemetryCollector::new();
    let telemetry = telemetry_collector.collect(&mut sampler);

    let initial_sidebar_pages =
        ui::SidebarPages::from_discrete_name(telemetry.discrete_gpu.primary_name());
    let mut focus = FocusState::new();
    focus.set_order(base_focus_order_for_section(
        shell.current_page(),
        &initial_sidebar_pages,
        false,
        shell.settings_section(),
    ));
    let initial_focus = focus.active().map(|id| id.as_str().to_string());
    shell.set_focused_control(initial_focus);
    let reduced = motion::system_reduced_motion();
    shell.set_motion_reduced(reduced);
    let mut motion_state = MotionState::new(reduced);
    let initial_expansion = if shell.sidebar_collapsed() { 0.0 } else { 1.0 };
    motion_state.set(motion::SIDEBAR, initial_expansion);
    let search_index = SearchIndex::build(shell.diagnostic, shell.import_preview.is_some());
    let ui_scale = shell.window_settings().app_ui_scale();
    let scale = logical_scale(window_dpi, ui_scale);
    let layout = ui::shell_layout(
        client_width as f32 * scale,
        client_height as f32 * scale,
        shell.sidebar_collapsed(),
    );
    let mut history = if shell.diagnostic {
        HistoryStore::new_in_memory()
    } else {
        let mut store = HistoryStore::open_default();
        let outcome = store.load();
        if let Some(warning) = outcome.warning() {
            eprintln!("{}: {warning}", identity.name);
        }
        store
    };
    let history_dirty = record_live_samples(&telemetry, &mut history);
    let mut usage = if shell.diagnostic {
        UsageStore::new_in_memory()
    } else {
        let mut store = UsageStore::open_default();
        let outcome = store.load();
        if let Some(warning) = outcome.warning() {
            eprintln!("{}: {warning}", identity.name);
        }
        store
    };
    let usage_dirty = false;
    let telemetry_interval = shell
        .current_settings()
        .update_latency_ms
        .max(norlith_core::settings::UPDATE_LATENCY_MIN_MS);
    let telemetry_timer_on =
        unsafe { SetTimer(Some(window), TELEMETRY_TIMER_ID, telemetry_interval, None) != 0 };

    let a11y = a11y::provider_for(Arc::new(Mutex::new(A11yTree::new())));
    let page_view = PageViewState::from_settings(&shell.current_settings());
    crate::ui::charts::set_text_scale_percent(shell.current_settings().app_text_scale_percent);
    let run_schedules_at_startup = options.self_check.is_none();
    let show_onboarding = options.self_check.is_none() && !shell.current_settings().onboarding_seen;
    let show_whats_new = options.self_check.is_none()
        && shell.current_settings().onboarding_seen
        && shell.current_settings().whats_new_seen != crate::ui::dialogs::WHATS_NEW_ID;
    #[cfg(feature = "product")]
    let process_audit = AuditLog::open_default();
    APP.with(|state| {
        let mut app = App {
            window,
            shell: Arc::clone(&shell),
            tray,
            factory,
            target,
            write,
            dpi: window_dpi,
            ui_scale,
            layout,
            exit_requested: false,
            dragging_scrollbar: false,
            chart_menu_scroll_drag: false,
            dragging_rail_size: false,
            dragging_rail_position: false,
            dragging_app_ui_scale: false,
            dragging_app_text_scale: false,
            dragging_rail_text_scale: false,
            chart_resize_drag: None,
            pending_chart_drill: None,
            rail_preview_grab: 0.0,
            rail_identity: identity.rail,
            focus,
            motion: motion_state,
            a11y,
            timer_on: false,
            window_shown: false,
            started: Instant::now(),
            search_index,
            search_caret: 0,
            dialog: None,
            closing_dialog: None,
            closing_search: None,
            hover: HoverState::default(),
            mouse: None,
            pressed_action: None,
            sampler,
            telemetry_collector,
            telemetry,
            history,
            usage,
            usage_dirty,
            usage_tracker: UsageTracker::default(),
            page_view,
            telemetry_timer_on,
            telemetry_ticks: 0,
            history_dirty,
            history_flush_in_flight: Arc::new(AtomicBool::new(false)),
            history_flush_thread: None,
            rail_edit_pending: false,
            preview_enabled: None,
            alert_motion_key: String::new(),
            cleanup_was_running: false,
            search_selection_seen: None,
            previous_telemetry: None,
            value_tween_started: None,
            value_timer_on: false,
            theme_blend_from: None,
            last_status_seen: String::new(),
            toast_text: String::new(),
            toast_exiting: false,
            storage_warning_shown: false,
            paint_count: 0,
            telemetry_paint_count: 0,
            animation_paint_count: 0,
            telemetry_paint_pending: false,
            #[cfg(feature = "product")]
            process_audit,
            #[cfg(feature = "product")]
            pending_process_action: None,
        };
        if show_onboarding {
            app.open_dialog(Dialog::onboarding(), DialogAction::Onboarding);
        } else if show_whats_new {
            app.open_dialog(Dialog::whats_new(), DialogAction::WhatsNew);
        }
        app.refresh_recorder_view(false);
        app.apply_retention_policy();
        app.evaluate_live_alerts();
        app.maybe_warn_storage_pressure();
        let initial_usage_bundle = app.telemetry.clone();
        if app.record_usage_samples(&initial_usage_bundle) {
            app.usage_dirty = true;
        }
        if run_schedules_at_startup {
            app.run_schedule_tick(true);
        }
        app.sync_a11y();
        *state.borrow_mut() = Some(app);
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
            APP.with(|state| {
                if let Some(app) = state.borrow_mut().as_mut() {
                    app.drain_a11y_actions();
                }
            });
        }
    }

    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_style_is_resizable_and_maximizable() {
        let style = main_window_style();
        assert_ne!(style.0 & WS_THICKFRAME.0, 0);
        assert_ne!(style.0 & WS_MAXIMIZEBOX.0, 0);
        assert_ne!(style.0 & WS_MINIMIZEBOX.0, 0);
        assert_ne!(style.0 & WS_SYSMENU.0, 0);
        assert_ne!(style.0 & WS_CAPTION.0, 0);
    }

    #[test]
    fn chart_resize_handle_region_matches_only_the_handle_focus_id() {
        let bounds = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: 10.0,
            bottom: 10.0,
        };
        let handle = pages::chart_height_handle_focus_id(Page::Overview).expect("handle");
        let range = pages::range_focus_id(Page::Overview).expect("range");
        let handle_region = pages::HitRegion {
            bounds,
            action: pages::Action::Command(PageCommand::ResetChartHeight),
            focus: Some(handle),
        };
        let range_region = pages::HitRegion {
            bounds,
            action: pages::Action::SetRange(Page::Overview, Range::Live),
            focus: Some(range),
        };
        assert!(chart_resize_handle_region(Page::Overview, &handle_region));
        assert!(!chart_resize_handle_region(Page::Overview, &range_region));
        assert!(!chart_resize_handle_region(Page::Cpu, &handle_region));
        assert!(!chart_resize_handle_region(Page::About, &handle_region));
    }

    #[test]
    fn chart_resize_drag_previews_clamps_and_finishes_before_persisting() {
        let mut view = pages::PageViewState::default();
        let start_height = view.chart_height_dip();
        let mut drag = Some(ChartResizeDrag::begin(Page::Overview, 100.0, start_height));
        assert_eq!(drag.as_ref().expect("drag").current_height_dip, 320);
        assert!(drag.as_mut().unwrap().advance(160.0, &mut view));
        assert_eq!(drag.as_ref().expect("drag").current_height_dip, 380);
        assert_eq!(view.chart_height_dip(), 380);
        assert_eq!(
            finish_chart_resize(&mut drag, &mut view, 320),
            Some((Page::Overview, true))
        );
        assert!(drag.is_none());
        assert_eq!(view.chart_height_dip(), 380);

        let mut unchanged = Some(ChartResizeDrag::begin(Page::Overview, 100.0, 380));
        assert_eq!(
            finish_chart_resize(&mut unchanged, &mut view, 380),
            Some((Page::Overview, false))
        );
        assert_eq!(view.chart_height_dip(), 380);

        let mut high = ChartResizeDrag::begin(Page::Overview, 100.0, 320);
        assert!(high.advance(1000.0, &mut view));
        assert_eq!(high.current_height_dip, 640);
        let mut low = ChartResizeDrag::begin(Page::Overview, 100.0, 320);
        assert!(low.advance(-1000.0, &mut view));
        assert_eq!(low.current_height_dip, 278);
    }

    #[test]
    fn chart_resize_capture_cancel_clears_drag_and_reverts_preview() {
        let mut view = pages::PageViewState::default();
        let mut drag = Some(ChartResizeDrag::begin(Page::Overview, 100.0, 320));
        assert!(drag.as_mut().unwrap().advance(180.0, &mut view));
        assert_eq!(view.chart_height_dip(), 400);
        assert_eq!(
            cancel_chart_resize(&mut drag, &mut view, 320),
            Some(Page::Overview)
        );
        assert!(drag.is_none());
        assert_eq!(view.chart_height_dip(), 320);
        assert_eq!(cancel_chart_resize(&mut drag, &mut view, 320), None);
        assert_eq!(view.chart_height_dip(), 320);
    }

    #[test]
    fn a11y_tree_exposes_timeline_chart_resize_controls_with_accessible_names() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let sidebar = ui::SidebarPages::all_pages();
        let focus = pages::chart_height_increase_focus_id(Page::Overview).expect("focus");
        let entry = pages::focus_entry(Page::Overview, focus).expect("entry");
        let hits = vec![pages::HitRegion {
            bounds: D2D_RECT_F {
                left: 10.0,
                top: 20.0,
                right: 34.0,
                bottom: 44.0,
            },
            action: pages::Action::Command(PageCommand::AdjustChartHeight(20)),
            focus: Some(focus),
        }];
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(focus),
            page_hits: &hits,
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let node = tree.node_by_id(focus.as_str()).expect("resize control");
        assert_eq!(node.role, A11yRole::Button);
        assert_eq!(node.name, entry.label);
        assert!(node.actions.contains(&A11yAction::Invoke));
        assert!(node.state.focused);
    }

    #[test]
    fn a11y_tree_exposes_resume_chart_view_only_with_its_hit() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let sidebar = ui::SidebarPages::all_pages();
        let focus = pages::chart_resume_focus_id(Page::Overview).expect("resume focus");
        let entry = pages::focus_entry(Page::Overview, focus).expect("resume entry");
        assert_eq!(entry.label, "Resume chart view");
        let hits = vec![pages::HitRegion {
            bounds: D2D_RECT_F {
                left: 10.0,
                top: 20.0,
                right: 90.0,
                bottom: 44.0,
            },
            action: pages::Action::Command(PageCommand::ResumeChartView),
            focus: Some(focus),
        }];
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(focus),
            page_hits: &hits,
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let node = tree.node_by_id(focus.as_str()).expect("resume control");
        assert_eq!(node.role, A11yRole::Button);
        assert_eq!(node.name, "Resume chart view");
        assert!(node.actions.contains(&A11yAction::Invoke));
        assert!(node.state.focused);

        let hidden = A11yFrame {
            page_hits: &[],
            ..frame
        };
        let hidden_tree = build_a11y_tree(&hidden, 96, (0, 0));
        assert!(hidden_tree.node_by_id(focus.as_str()).is_none());
    }

    #[test]
    fn base_focus_order_keeps_shell_order_and_appends_page_controls() {
        let sidebar = ui::SidebarPages::all_pages();
        let shell_order = ui::shell_focus_order_for(&sidebar);
        assert!(shell_order.contains(&ui::page_entry(Page::DiscreteGpu).focus));
        let overview = base_focus_order(Page::Overview, &sidebar);
        assert_eq!(&overview[..shell_order.len()], shell_order.as_slice());
        assert_eq!(
            &overview[shell_order.len()..],
            pages::focus_order(Page::Overview).as_slice()
        );
        let following = base_focus_order_for(Page::Overview, &sidebar, false);
        let resume = pages::chart_resume_focus_id(Page::Overview).expect("resume focus");
        assert!(!following.contains(&resume));
        let inspecting = base_focus_order_for(Page::Overview, &sidebar, true);
        assert!(inspecting.contains(&resume));
        assert_eq!(inspecting, overview);
        let cleanup = base_focus_order(Page::Cleanup, &sidebar);
        assert_eq!(&cleanup[..shell_order.len()], shell_order.as_slice());
        assert_eq!(
            &cleanup[shell_order.len()..],
            pages::focus_order(Page::Cleanup).as_slice()
        );

        let hidden = ui::SidebarPages::without_discrete_gpu();
        let hidden_order = base_focus_order(Page::Overview, &hidden);
        let discrete_focus = ui::page_entry(Page::DiscreteGpu).focus;
        assert!(!hidden_order.contains(&discrete_focus));
        assert_eq!(hidden_order.len(), overview.len() - 1);
    }

    #[test]
    fn metric_unit_names_are_stable_strings() {
        assert_eq!(metric_unit_name(MetricUnit::Percent), "percent");
        assert_eq!(metric_unit_name(MetricUnit::Bytes), "bytes");
        assert_eq!(
            metric_unit_name(MetricUnit::BytesPerSecond),
            "bytes_per_second"
        );
        assert_eq!(metric_unit_name(MetricUnit::Count), "count");
        assert_eq!(metric_unit_name(MetricUnit::Text), "text");
    }

    fn overview_hits() -> Vec<pages::HitRegion> {
        let focus = pages::focus_entries(Page::Overview)[0].focus;
        vec![pages::HitRegion {
            bounds: D2D_RECT_F {
                left: 20.0,
                top: 30.0,
                right: 120.0,
                bottom: 70.0,
            },
            action: pages::Action::Navigate(Page::Overview),
            focus: Some(focus),
        }]
    }

    #[test]
    fn a11y_tree_mirrors_shell_page_controls_and_screen_bounds() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let hits = overview_hits();
        let control_id = pages::focus_entries(Page::Overview)[0].focus;
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(ui::PAGE_REGISTRY[0].focus),
            page_hits: &hits,
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 120, (100, 50));
        let root = tree.node(tree.root).expect("root");
        assert_eq!(root.role, A11yRole::Pane);
        assert_eq!(root.name, "Norlith Cleaner");
        assert_eq!(root.bounds, A11yBounds::new(100.0, 50.0, 1280.0, 875.0));

        let brand = tree.node_by_id("sidebar-brand").expect("brand");
        assert_eq!(brand.role, A11yRole::Button);
        assert_eq!(brand.name, "Collapse sidebar");
        assert_eq!(brand.state.expanded, Some(true));
        assert!(brand.actions.contains(&A11yAction::Expand));

        for entry in ui::PAGE_REGISTRY.iter() {
            let node = tree.node_by_id(entry.focus.as_str()).expect("page entry");
            assert_eq!(node.name, entry.label);
            assert_eq!(node.state.selected, Some(entry.page == Page::Overview));
        }
        let active_id = ui::PAGE_REGISTRY[0].focus.as_str();
        assert!(
            tree.node_by_id(active_id)
                .expect("active nav")
                .state
                .focused
        );

        let search_button = tree.node_by_id("topbar-search").expect("search button");
        assert_eq!(search_button.name, "Search");
        assert_eq!(
            tree.node_by_id("page").expect("page").name,
            Page::Overview.title()
        );

        let control = tree.node_by_id(control_id.as_str()).expect("page control");
        assert_eq!(control.role, A11yRole::Button);
        assert_eq!(control.state.expanded, Some(false));
        assert_eq!(control.bounds, A11yBounds::new(125.0, 87.5, 125.0, 50.0));

        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        let mut expected: Vec<&str> = vec!["sidebar-brand"];
        expected.extend(ui::PAGE_REGISTRY.iter().map(|entry| entry.focus.as_str()));
        expected.push("topbar-search");
        expected.push(control_id.as_str());
        assert_eq!(order, expected);
    }

    #[test]
    fn a11y_sidebar_hides_discrete_route_without_adapter_and_names_it_when_present() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let hidden = ui::SidebarPages::without_discrete_gpu();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &hidden,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: None,
            page_hits: &[],
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        assert!(tree.node_by_id("nav-discrete-gpu").is_none());
        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert!(!order.contains(&"nav-discrete-gpu"));

        let visible = ui::SidebarPages::with_discrete_name("Runtime Test Adapter");
        let frame = A11yFrame {
            page: Page::DiscreteGpu,
            layout: &layout,
            sidebar_pages: &visible,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: None,
            page_hits: &[],
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let node = tree
            .node_by_id("nav-discrete-gpu")
            .expect("visible discrete nav");
        assert_eq!(node.name, "Runtime Test Adapter");
        assert_eq!(
            tree.node_by_id("page").expect("page").name,
            "Runtime Test Adapter"
        );
        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        let gpu = order.iter().position(|id| *id == "nav-gpu").expect("gpu");
        let discrete = order
            .iter()
            .position(|id| *id == "nav-discrete-gpu")
            .expect("discrete");
        let npu = order.iter().position(|id| *id == "nav-npu").expect("npu");
        assert_eq!(discrete, gpu + 1);
        assert_eq!(npu, discrete + 1);
    }

    #[test]
    fn a11y_tree_brand_offers_expand_when_sidebar_is_collapsed() {
        let layout = ui::shell_layout(1024.0, 700.0, true);
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Cpu,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: true,
            sidebar_scroll: 0.0,
            active: Some(FocusId::new("sidebar-brand")),
            page_hits: &[],
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let brand = tree.node_by_id("sidebar-brand").expect("brand");
        assert_eq!(brand.name, "Expand sidebar");
        assert_eq!(brand.state.expanded, Some(false));
        assert!(brand.state.focused);
        assert!(brand.actions.contains(&A11yAction::Expand));
        assert!(brand.actions.contains(&A11yAction::Collapse));
        assert_eq!(
            tree.node_by_id("nav-cpu").expect("cpu nav").state.selected,
            Some(true)
        );
        assert_eq!(
            tree.node_by_id("nav-overview")
                .expect("overview nav")
                .state
                .selected,
            Some(false)
        );
        assert_eq!(
            tree.node_by_id("page").expect("page").name,
            Page::Cpu.title()
        );
    }

    #[test]
    fn a11y_tree_exposes_search_overlay_results_and_focus_order() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let results = [
            SearchItem {
                title: "Overview",
                subtitle: "Dashboard",
                group: "Pages",
                keywords: "home",
                action: SearchAction::Navigate(Page::Overview),
            },
            SearchItem {
                title: "Clean now",
                subtitle: "Memory",
                group: "Actions",
                keywords: "free",
                action: SearchAction::StartCleanup,
            },
        ];
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(search::SEARCH_INPUT_ID),
            page_hits: &[],
            search: Some(A11ySearch {
                query: "o",
                results: &results,
                selection: 1,
            }),
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let overlay = tree.node_by_id("search-overlay").expect("search overlay");
        assert_eq!(overlay.role, A11yRole::Pane);
        assert!(!overlay.state.focusable);

        let field = tree
            .node_by_id(search::SEARCH_INPUT_ID.as_str())
            .expect("search field");
        assert_eq!(field.role, A11yRole::Edit);
        assert_eq!(field.value.as_deref(), Some("o"));
        assert!(field.state.focused);

        let close = tree
            .node_by_id(search::SEARCH_CLOSE_ID.as_str())
            .expect("search close");
        assert_eq!(close.role, A11yRole::Button);
        assert_eq!(close.name, "Close search");

        let first = tree
            .node_by_id(&search::result_node_id(0))
            .expect("first result");
        assert_eq!(first.role, A11yRole::ListItem);
        assert_eq!(first.name, "Overview");
        assert_eq!(first.help_text.as_deref(), Some("Dashboard"));
        assert_eq!(first.state.selected, Some(false));
        let second = tree
            .node_by_id(&search::result_node_id(1))
            .expect("second result");
        assert_eq!(second.role, A11yRole::ListItem);
        assert_eq!(second.state.selected, Some(true));

        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert_eq!(
            order,
            vec![
                search::SEARCH_INPUT_ID.as_str(),
                search::SEARCH_CLOSE_ID.as_str()
            ]
        );
    }

    #[test]
    fn a11y_tree_exposes_dialog_buttons_and_focus_order() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let dialog = Dialog::confirmation("Clean memory", "Free memory now?", "Clean", true);
        let measured = ui::dialog_layout(&layout, &dialog);
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(dialogs::DIALOG_CONFIRM_ID),
            page_hits: &[],
            search: None,
            dialog: Some(A11yDialog {
                dialog: &dialog,
                layout: measured,
            }),
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let container = tree.node_by_id("dialog").expect("dialog surface");
        assert_eq!(container.role, A11yRole::Dialog);
        assert_eq!(container.name, "Clean memory");
        assert_eq!(container.help_text.as_deref(), Some("Free memory now?"));

        let confirm = tree
            .node_by_id(dialogs::DIALOG_CONFIRM_ID.as_str())
            .expect("confirm");
        assert_eq!(confirm.name, "Clean");
        assert!(confirm.state.focused);
        let cancel = tree
            .node_by_id(dialogs::DIALOG_CANCEL_ID.as_str())
            .expect("cancel");
        assert_eq!(cancel.name, "Cancel");
        let close = tree
            .node_by_id(dialogs::DIALOG_CLOSE_ID.as_str())
            .expect("close");
        assert_eq!(close.name, "Close");

        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert_eq!(
            order,
            vec![
                dialogs::DIALOG_CONFIRM_ID.as_str(),
                dialogs::DIALOG_CANCEL_ID.as_str(),
                dialogs::DIALOG_CLOSE_ID.as_str()
            ]
        );
    }

    #[test]
    fn screen_bounds_scale_by_dpi_and_offset_by_client_origin() {
        let rect = D2D_RECT_F {
            left: 10.0,
            top: 20.0,
            right: 110.0,
            bottom: 220.0,
        };
        assert_eq!(
            client_pixel_bounds(rect, 144),
            A11yBounds::new(15.0, 30.0, 150.0, 300.0)
        );
        assert_eq!(client_pixel_bounds(rect, 0), client_pixel_bounds(rect, 96));
        assert_eq!(
            offset_bounds(A11yBounds::new(15.0, 30.0, 150.0, 300.0), 5, -7),
            A11yBounds::new(20.0, 23.0, 150.0, 300.0)
        );
        assert_eq!(
            screen_bounds(rect, 144, (5, -7)),
            A11yBounds::new(20.0, 23.0, 150.0, 300.0)
        );
        assert_eq!(
            screen_bounds_scaled(rect, 96, (0, 0), 1.5),
            A11yBounds::new(15.0, 30.0, 150.0, 300.0)
        );
        assert_eq!(
            screen_bounds_scaled(rect, 144, (5, -7), 1.5),
            A11yBounds::new(27.5, 38.0, 225.0, 450.0)
        );
        assert_eq!(
            screen_bounds_scaled(rect, 96, (0, 0), f32::NAN),
            A11yBounds::new(10.0, 20.0, 100.0, 200.0)
        );

        let merged = union_rect(
            D2D_RECT_F {
                left: 10.0,
                top: 30.0,
                right: 40.0,
                bottom: 60.0,
            },
            D2D_RECT_F {
                left: 5.0,
                top: 35.0,
                right: 60.0,
                bottom: 50.0,
            },
        );
        assert_eq!(merged.left, 5.0);
        assert_eq!(merged.top, 30.0);
        assert_eq!(merged.right, 60.0);
        assert_eq!(merged.bottom, 60.0);
    }

    #[test]
    fn logical_layout_and_mouse_mapping_follow_ui_scale() {
        let scale = |actual: f32, expected: f32| {
            assert!(
                (actual - expected).abs() < 0.0001,
                "expected {expected}, got {actual}"
            );
        };
        scale(logical_scale(96, 1.0), 1.0);
        scale(logical_scale(96, 1.5), 1.0 / 1.5);
        scale(logical_scale(144, 1.25), 96.0 / 144.0 / 1.25);
        scale(logical_scale(0, 1.0), 1.0);
        scale(logical_scale(96, f32::NAN), 1.0);
        scale(logical_scale(96, -2.0), 1.0);

        let (x, y) = physical_to_logical(1500.0, 900.0, 96, 1.5);
        scale(x, 1000.0);
        scale(y, 600.0);
        let (x, y) = physical_to_logical(1000.0, 500.0, 96, 1.0);
        scale(x, 1000.0);
        scale(y, 500.0);
        let (x, y) = physical_to_logical(1500.0, 900.0, 144, 1.25);
        scale(x, 1500.0 * 96.0 / 144.0 / 1.25);
        scale(y, 900.0 * 96.0 / 144.0 / 1.25);
    }

    #[test]
    fn clamp_alpha_and_alpha_draw_cover_edge_values() {
        assert_eq!(clamp_alpha(f32::NAN), 1.0);
        assert_eq!(clamp_alpha(f32::INFINITY), 1.0);
        assert_eq!(clamp_alpha(-0.5), 0.0);
        assert_eq!(clamp_alpha(0.25), 0.25);
        assert_eq!(clamp_alpha(2.0), 1.0);

        assert_eq!(alpha_draw(0.0), AlphaDraw::Skip);
        assert_eq!(alpha_draw(-1.0), AlphaDraw::Skip);
        assert_eq!(alpha_draw(MOTION_ALPHA_EPSILON / 2.0), AlphaDraw::Skip);
        assert_eq!(alpha_draw(0.5), AlphaDraw::Fade(0.5));
        assert_eq!(alpha_draw(1.0), AlphaDraw::Direct);
        assert_eq!(alpha_draw(1.5), AlphaDraw::Direct);
        assert_eq!(alpha_draw(f32::NAN), AlphaDraw::Direct);
    }

    #[test]
    fn sidebar_geometry_uses_animated_width_for_rows_and_clipping() {
        let layout = ui::shell_layout_with_expansion(760.0, 620.0, true, 0.5);
        assert_eq!(layout.sidebar_expansion, 0.5);
        assert_eq!(ui::widgets::width(layout.sidebar), 124.0);
        let geometry = ui::sidebar_geometry(&layout);
        for entry in ui::PAGE_REGISTRY.iter() {
            let item = geometry.items[entry.page.index()];
            assert!(item.left >= layout.sidebar.left);
            assert!(item.right <= layout.sidebar.right);
        }
        let first = geometry.items[0];
        assert_eq!(
            ui::sidebar_hit(&layout, first.left + 4.0, first.top + 4.0),
            Some(Page::Overview)
        );
        assert_eq!(
            ui::sidebar_hit(&layout, layout.sidebar.right + 4.0, first.top + 4.0),
            None
        );
        let collapsed = ui::shell_layout_with_expansion(760.0, 620.0, true, 0.0);
        let middle = ui::shell_layout_with_expansion(760.0, 620.0, true, 0.5);
        let collapsed_brand = ui::widgets::width(collapsed.brand_button);
        let middle_brand = ui::widgets::width(middle.brand_button);
        assert!(collapsed_brand < middle_brand);
    }

    #[test]
    fn motion_timer_stops_at_settle_and_stays_off_while_idle() {
        assert_eq!(motion_timer_action(true, true), MotionTimerAction::Stop);
        assert_eq!(motion_timer_action(true, false), MotionTimerAction::Keep);
        assert_eq!(motion_timer_action(false, false), MotionTimerAction::Start);
        assert_eq!(motion_timer_action(false, true), MotionTimerAction::Keep);

        // After a transition settles, repeated idle frames leave the timer off.
        let mut motion = MotionState::new(false);
        motion.set(motion::PAGE, 0.0);
        motion.retarget(
            motion::PAGE,
            1.0,
            0,
            motion::DURATION_QUICK,
            Easing::Standard,
        );
        assert_eq!(
            motion_timer_action(motion.is_settled(0), false),
            MotionTimerAction::Start
        );
        let settled_at = u64::from(motion::DURATION_QUICK);
        assert_eq!(
            motion_timer_action(motion.is_settled(settled_at), true),
            MotionTimerAction::Stop
        );
        for now in [settled_at, settled_at + 16, settled_at + 1_000] {
            assert!(motion.is_settled(now));
            assert_eq!(
                motion_timer_action(motion.is_settled(now), false),
                MotionTimerAction::Keep,
                "idle frame at {now} must not restart the motion timer"
            );
        }
    }

    #[test]
    fn motion_alphas_sample_channels_and_settle_when_reduced() {
        let mut motion = MotionState::new(false);
        let defaults = motion_alphas(&motion, 0);
        assert_eq!(
            defaults,
            MotionAlphas {
                page: 1.0,
                search: 1.0,
                dialog: 1.0,
                theme: 1.0,
            }
        );

        motion.set(motion::PAGE, 0.5);
        motion.set(motion::SEARCH, 0.25);
        motion.set(motion::DIALOG, 0.75);
        motion.set(motion::THEME, 1.0);
        let sampled = motion_alphas(&motion, 10);
        assert_eq!(sampled.page, 0.5);
        assert_eq!(sampled.search, 0.25);
        assert_eq!(sampled.dialog, 0.75);
        assert_eq!(sampled.theme, 1.0);

        let mut reduced = MotionState::new(true);
        reduced.retarget(motion::PAGE, 0.25, 0, 200, Easing::Linear);
        assert_eq!(motion_alphas(&reduced, 0).page, 0.25);
    }

    #[test]
    fn dialog_effect_runs_cleanup_only_for_confirmed_cleanup_confirmation() {
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::StartCleanup,
                DialogKind::Confirmation
            ),
            DialogEffect::StartCleanup
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::StartCleanup,
                DialogKind::Receipt
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::StartCleanup,
                DialogKind::Export
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::StartCleanup,
                DialogKind::Alert
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::None,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Cancel,
                DialogAction::StartCleanup,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Dismiss,
                DialogAction::StartCleanup,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
    }

    #[test]
    fn dialog_effect_runs_clear_commands_only_for_confirmed_confirmations() {
        let cases = [
            (DialogAction::ClearActivity, DialogEffect::ClearActivity),
            (DialogAction::ClearHistory, DialogEffect::ClearHistory),
            (DialogAction::ClearUsage, DialogEffect::ClearUsage),
            (DialogAction::EnableRecorder, DialogEffect::EnableRecorder),
            (DialogAction::RemoveRecorder, DialogEffect::RemoveRecorder),
            (
                DialogAction::DeleteRecorderData,
                DialogEffect::DeleteRecorderData,
            ),
        ];
        for (action, effect) in cases {
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, action, DialogKind::Confirmation),
                effect
            );
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, action, DialogKind::Receipt),
                DialogEffect::None
            );
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, action, DialogKind::Export),
                DialogEffect::None
            );
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, action, DialogKind::Alert),
                DialogEffect::None
            );
            assert_eq!(
                dialog_effect(DialogChoice::Cancel, action, DialogKind::Confirmation),
                DialogEffect::None
            );
            assert_eq!(
                dialog_effect(DialogChoice::Dismiss, action, DialogKind::Confirmation),
                DialogEffect::None
            );
        }
    }

    #[test]
    fn onboarding_effect_opens_retention_question_and_only_alert_kind_runs() {
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::Onboarding,
                DialogKind::Alert
            ),
            DialogEffect::Onboarding
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::Onboarding,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
        for choice in [DialogChoice::Cancel, DialogChoice::Dismiss] {
            assert_eq!(
                dialog_effect(choice, DialogAction::Onboarding, DialogKind::Alert),
                DialogEffect::OnboardingSkipped
            );
            assert_eq!(
                dialog_effect(choice, DialogAction::Onboarding, DialogKind::Confirmation),
                DialogEffect::None
            );
        }
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::OnboardingRetention,
                DialogKind::Alert
            ),
            DialogEffect::OnboardingRetention {
                open_settings: false
            }
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Cancel,
                DialogAction::OnboardingRetention,
                DialogKind::Alert
            ),
            DialogEffect::OnboardingRetention {
                open_settings: true
            }
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Dismiss,
                DialogAction::OnboardingRetention,
                DialogKind::Alert
            ),
            DialogEffect::OnboardingRetention {
                open_settings: false
            }
        );
    }

    #[test]
    fn whats_new_effect_acknowledges_on_confirm_cancel_or_dismiss() {
        for (choice, effect) in [
            (DialogChoice::Confirm, DialogEffect::WhatsNew),
            (DialogChoice::Cancel, DialogEffect::WhatsNewOpenSettings),
            (DialogChoice::Dismiss, DialogEffect::WhatsNew),
        ] {
            assert_eq!(
                dialog_effect(choice, DialogAction::WhatsNew, DialogKind::Alert),
                effect
            );
            assert_eq!(
                dialog_effect(choice, DialogAction::WhatsNew, DialogKind::Confirmation),
                DialogEffect::None
            );
        }
    }

    #[test]
    fn storage_warning_opens_settings_only_on_confirm() {
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::StorageWarning,
                DialogKind::Confirmation
            ),
            DialogEffect::StorageWarning
        );
        for kind in [DialogKind::Alert, DialogKind::Receipt, DialogKind::Export] {
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, DialogAction::StorageWarning, kind),
                DialogEffect::None
            );
        }
        assert_eq!(
            dialog_effect(
                DialogChoice::Cancel,
                DialogAction::StorageWarning,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(
                DialogChoice::Dismiss,
                DialogAction::StorageWarning,
                DialogKind::Confirmation
            ),
            DialogEffect::None
        );
    }

    #[test]
    fn dialog_effect_export_and_alert_actions_require_matching_dialog_kinds() {
        let export = DialogAction::Export {
            range: Range::Day,
            json: true,
        };
        assert_eq!(
            dialog_effect(DialogChoice::Confirm, export, DialogKind::Export),
            DialogEffect::Export {
                range: Range::Day,
                json: true
            }
        );
        for kind in [
            DialogKind::Confirmation,
            DialogKind::Receipt,
            DialogKind::Alert,
        ] {
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, export, kind),
                DialogEffect::None
            );
        }
        assert_eq!(
            dialog_effect(DialogChoice::Cancel, export, DialogKind::Export),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(DialogChoice::Dismiss, export, DialogKind::Export),
            DialogEffect::None
        );

        let acknowledge = DialogAction::AcknowledgeAlerts;
        assert_eq!(
            dialog_effect(DialogChoice::Confirm, acknowledge, DialogKind::Alert),
            DialogEffect::AcknowledgeAlerts
        );
        for kind in [
            DialogKind::Confirmation,
            DialogKind::Receipt,
            DialogKind::Export,
        ] {
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, acknowledge, kind),
                DialogEffect::None
            );
        }
        assert_eq!(
            dialog_effect(DialogChoice::Cancel, acknowledge, DialogKind::Alert),
            DialogEffect::None
        );
        assert_eq!(
            dialog_effect(DialogChoice::Dismiss, acknowledge, DialogKind::Alert),
            DialogEffect::None
        );
    }

    #[test]
    fn settings_scroll_preserves_offsets_but_clamps_to_the_section_limit() {
        assert_eq!(settings_scroll_within(120.0, 400.0), 120.0);
        assert_eq!(settings_scroll_within(500.0, 400.0), 400.0);
        assert_eq!(settings_scroll_within(-20.0, 400.0), 0.0);
        assert_eq!(settings_scroll_within(f32::NAN, 400.0), 0.0);
        assert_eq!(settings_scroll_within(120.0, -5.0), 0.0);
    }

    #[test]
    fn settings_row_bounds_follow_layout_order_for_narrow_and_wide_widths() {
        for width in [360.0, 640.0, 1024.0] {
            let layout = pages::settings::layout_for(width);
            let mut previous_top = f32::NEG_INFINITY;
            for row in SettingsRow::ALL {
                let bounds = settings_row_bounds(&layout, row);
                assert!(bounds.bottom > bounds.top);
                assert!(bounds.top >= previous_top);
                assert!(bounds.bottom <= layout.content_height);
                previous_top = bounds.top;
            }
        }
    }

    #[test]
    fn settings_search_rows_open_their_own_section_with_row_inside_bounds() {
        for row in SettingsRow::ALL {
            let section = settings_row_section(row);
            let layout = pages::settings::layout_for_state_selected(720.0, 0, true, section);
            assert_eq!(layout.selected_section, section);
            let bounds = settings_row_bounds(&layout, row);
            assert!(bounds.bottom > bounds.top);
            assert!(bounds.top >= layout.section_picker.bottom);
            assert!(bounds.bottom <= layout.content_height);
            let card_bottom = match section {
                pages::settings::SettingsSection::Appearance => layout.appearance_card.bottom,
                pages::settings::SettingsSection::Charts => layout.chart_card.bottom,
                pages::settings::SettingsSection::Rail => layout.rail_card.bottom,
                pages::settings::SettingsSection::Alerts => layout.alerts_card.bottom,
                pages::settings::SettingsSection::Schedule => layout.schedule_card.bottom,
                pages::settings::SettingsSection::Data => layout.recorder_card.bottom,
            };
            assert!(
                bounds.bottom <= card_bottom + 1e-3,
                "{row:?} must sit inside its {section:?} card"
            );
        }
    }

    #[test]
    fn settings_focus_order_only_exposes_the_selected_section() {
        for section in pages::settings::SettingsSection::ALL {
            let order = pages::settings_focus_order_for(section);
            assert!(order.contains(&pages::settings::SETTINGS_SECTION_PICKER_FOCUS));
            for entry in pages::settings_focus_entries_for(section) {
                match entry.control {
                    pages::PageControl::Command(PageCommand::AcknowledgeAlerts) => {}
                    pages::PageControl::Command(command) => {
                        if let Some(owner) = pages::settings::command_section(command) {
                            assert_eq!(owner, section, "hidden control {} escaped", entry.label);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn settings_row_scroll_offset_keeps_visible_rows_and_reveals_hidden_ones() {
        // A row above the pinned body top cannot be revealed by scrolling up.
        assert_eq!(
            settings_row_scroll_offset(0.0, 40.0, 80.0, 100.0, 400.0, 1000.0),
            0.0
        );
        // A row inside the visible body below the pinned region stays in place.
        assert_eq!(
            settings_row_scroll_offset(0.0, 110.0, 150.0, 100.0, 400.0, 1000.0),
            0.0
        );
        assert_eq!(
            settings_row_scroll_offset(100.0, 250.0, 290.0, 100.0, 400.0, 1000.0),
            100.0
        );
        let above = settings_row_scroll_offset(300.0, 140.0, 180.0, 100.0, 400.0, 1000.0);
        assert!(above < 100.0);
        assert_eq!(above, 28.0);
        let below = settings_row_scroll_offset(0.0, 520.0, 560.0, 100.0, 400.0, 1000.0);
        assert_eq!(below, 172.0);
        let clamped = settings_row_scroll_offset(0.0, 950.0, 1020.0, 100.0, 400.0, 1000.0);
        assert_eq!(clamped, 600.0);
    }

    #[test]
    fn a11y_page_for_node_maps_registry_focus_ids_only() {
        for entry in ui::PAGE_REGISTRY.iter() {
            assert_eq!(a11y_page_for_node(entry.focus.as_str()), Some(entry.page));
        }
        assert_eq!(a11y_page_for_node("topbar-search"), None);
        assert_eq!(a11y_page_for_node("nav-missing"), None);
    }

    #[cfg(feature = "product")]
    #[test]
    fn dialog_effect_runs_process_actions_only_for_confirmed_confirmation() {
        assert_eq!(
            dialog_effect(
                DialogChoice::Confirm,
                DialogAction::Process,
                DialogKind::Confirmation
            ),
            DialogEffect::Process
        );
        for kind in [DialogKind::Receipt, DialogKind::Export, DialogKind::Alert] {
            assert_eq!(
                dialog_effect(DialogChoice::Confirm, DialogAction::Process, kind),
                DialogEffect::None
            );
        }
        for choice in [DialogChoice::Cancel, DialogChoice::Dismiss] {
            assert_eq!(
                dialog_effect(choice, DialogAction::Process, DialogKind::Confirmation),
                DialogEffect::None
            );
        }
    }

    #[cfg(feature = "product")]
    #[test]
    fn process_confirmation_names_process_identity_and_restart_limits() {
        let facts = norlith_platform::process::ProcessFacts {
            pid: 4_242,
            name: "sample.exe".to_string(),
            executable_path: r"C:\Apps\sample.exe".to_string(),
            creation_time_100ns: 1,
            session_id: 1,
            critical: false,
            protection_level: norlith_platform::process::UNPROTECTED_PROTECTION_LEVEL,
        };
        let stop = process_confirmation_dialog(HostProcessAction::Stop, &facts);
        assert!(stop.title.contains("sample.exe"));
        assert!(stop.title.contains("4242"));
        assert_eq!(stop.detail_lines.len(), 1);
        assert!(stop.detail_lines[0].contains(r"C:\Apps\sample.exe"));

        let restart = process_confirmation_dialog(HostProcessAction::Restart, &facts);
        assert!(restart.body.contains("Command-line arguments"));
        assert!(restart.body.contains("not restored"));

        let start = process_confirmation_dialog(HostProcessAction::Start, &facts);
        assert!(start.title.starts_with("Start sample.exe"));
        assert!(start.body.contains("not stopped"));
        assert_eq!(start.confirm_label.as_deref(), Some("Start"));

        let explorer_facts = norlith_platform::process::ProcessFacts {
            pid: 5_000,
            name: "explorer.exe".to_string(),
            executable_path: r"C:\Windows\explorer.exe".to_string(),
            ..facts
        };
        let explorer =
            process_confirmation_dialog(HostProcessAction::RestartExplorer, &explorer_facts);
        assert!(explorer.title.contains("explorer.exe"));
        assert!(explorer.body.contains("desktop and taskbar"));
        assert!(explorer.body.contains("not restored"));
    }

    #[test]
    fn chart_menu_keys_map_to_highlight_commit_cancel_and_tab() {
        assert_eq!(
            chart_menu_key_outcome(VK_DOWN.0, 5, 0),
            Some(ChartMenuKeyOutcome::Highlight(1))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_UP.0, 5, 0),
            Some(ChartMenuKeyOutcome::Highlight(4))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_HOME.0, 5, 3),
            Some(ChartMenuKeyOutcome::Highlight(0))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_END.0, 5, 0),
            Some(ChartMenuKeyOutcome::Highlight(4))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_RETURN.0, 5, 2),
            Some(ChartMenuKeyOutcome::Commit(2))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_SPACE.0, 5, 2),
            Some(ChartMenuKeyOutcome::Commit(2))
        );
        assert_eq!(
            chart_menu_key_outcome(VK_ESCAPE.0, 5, 2),
            Some(ChartMenuKeyOutcome::Cancel)
        );
        assert_eq!(
            chart_menu_key_outcome(VK_TAB.0, 5, 2),
            Some(ChartMenuKeyOutcome::Tab)
        );
        assert_eq!(chart_menu_key_outcome(VK_DOWN.0, 0, 0), None);
    }

    #[test]
    fn a11y_tree_exposes_chart_dropdowns_and_open_options() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let hits = overview_hits();
        let control_id = pages::focus_entries(Page::Overview)[0].focus;
        let diagram = ui::widgets::dropdown_layout(
            D2D_RECT_F {
                left: 40.0,
                top: 120.0,
                right: 220.0,
                bottom: 152.0,
            },
            4,
            ui::content_viewport(&layout),
            0.0,
        );
        let menu = A11yChartMenu {
            layout: diagram,
            menu: pages::ChartMenuState {
                page: Page::Overview,
                kind: pages::ChartMenuKind::Range,
                highlighted: 1,
                scroll_start: 0,
            },
            options: pages::CHART_RANGE_CHOICES
                .iter()
                .copied()
                .map(|range| A11yChartMenuOption {
                    id: pages::range_option_id(Page::Overview, range),
                    label: pages::range_selector_label(range, 21_600),
                    selected: range == Range::Week,
                })
                .collect(),
        };
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(control_id),
            page_hits: &hits,
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: Some(A11yChartControls {
                range_value: "Live · 6 hours".to_string(),
                presentation_value: "Combo · Edit".to_string(),
                open_menu: Some(pages::ChartMenuKind::Range),
                inspection: None,
            }),
            chart_menu: Some(menu),
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let field = tree.node_by_id(control_id.as_str()).expect("range field");
        assert_eq!(field.role, A11yRole::Button);
        assert_eq!(field.value.as_deref(), Some("Live · 6 hours"));
        assert_eq!(field.state.expanded, Some(true));
        assert!(field.actions.contains(&A11yAction::Expand));
        assert!(field.actions.contains(&A11yAction::Collapse));
        let week_id = pages::range_option_id(Page::Overview, Range::Week);
        let option = tree.node_by_id(&week_id).expect("week option");
        assert_eq!(option.role, A11yRole::ListItem);
        assert_eq!(option.name, "1W · 7 days");
        let live_id = pages::range_option_id(Page::Overview, Range::Live);
        assert!(tree.node_by_id(&live_id).is_none());
        let highlighted = tree.node_by_id(&week_id).expect("highlighted week option");
        assert!(highlighted.state.focused);
    }

    #[test]
    fn a11y_tree_exposes_combo_customize_rows_and_focus_order() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let mut draft = pages::ComboCustomizeDraft::new(
            Page::Overview,
            &pages::default_combo_styles_for_page(Page::Overview),
            crate::ui::charts::ChartPresentation::Combo,
        )
        .expect("combo draft");
        draft.open_row(0);
        let popup_layout = pages::combo_popup_layout(ui::window_bounds(&layout), &draft);
        let combo_shadow = A11yComboPopup {
            layout: popup_layout,
            draft,
        };
        let sidebar = ui::SidebarPages::all_pages();
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: pages::combo_row_focus_id(0),
            page_hits: &[],
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: None,
            chart_menu: None,
            combo_popup: Some(combo_shadow),
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let container = tree.node_by_id("combo-popup").expect("combo popup");
        assert_eq!(container.role, A11yRole::Dialog);
        let row = tree
            .node_by_id("page-combo-row-0")
            .expect("first combo row");
        assert_eq!(row.role, A11yRole::Button);
        assert!(row.name.contains("CPU"));
        assert!(row.name.contains("drawing style"));
        assert!(row.name.contains("Bars"));
        assert_eq!(row.state.expanded, Some(true));
        let option_id = pages::combo_style_option_id(0, 2);
        let option = tree.node_by_id(&option_id).expect("style option");
        assert_eq!(option.role, A11yRole::ListItem);
        assert_eq!(option.name, "Area");
        let reset = tree.node_by_id("page-combo-reset").expect("reset button");
        let cancel = tree.node_by_id("page-combo-cancel").expect("cancel button");
        let apply = tree.node_by_id("page-combo-apply").expect("apply button");
        assert_eq!(reset.name, "Reset to default");
        assert_eq!(cancel.name, "Cancel");
        assert_eq!(apply.name, "Apply");
        let order: Vec<&str> = tree
            .focus_nodes()
            .map(|(_, node)| node.id.as_str())
            .collect();
        assert_eq!(order.first(), Some(&"page-combo-row-0"));
        assert!(order.contains(&"page-combo-reset"));
        assert!(order.contains(&"page-combo-apply"));
    }

    #[test]
    fn chart_drill_precedence_and_pending_movement_rules() {
        assert!(chart_drill_blocked(true, false, false));
        assert!(chart_drill_blocked(false, true, false));
        assert!(chart_drill_blocked(false, false, true));
        assert!(!chart_drill_blocked(false, false, false));
        let pending = PendingChartDrill {
            page: Page::Overview,
            start: 0,
            end: 60,
            newest_at: 100,
            earliest_at: Some(0),
            down_x: 10.0,
            down_y: 20.0,
            released: false,
        };
        assert!(!pending.moved_away(12.0, 22.0));
        assert!(pending.moved_away(20.0, 20.0));
        let released = PendingChartDrill {
            released: true,
            ..pending
        };
        assert!(released.moved_away(20.0, 20.0));
    }

    #[test]
    fn a11y_tree_describes_inspected_chart_window() {
        let layout = ui::shell_layout(1024.0, 700.0, false);
        let sidebar = ui::SidebarPages::all_pages();
        let range_focus = pages::range_focus_id(Page::Overview).expect("range focus");
        let hits = vec![pages::HitRegion {
            bounds: D2D_RECT_F {
                left: 10.0,
                top: 20.0,
                right: 140.0,
                bottom: 44.0,
            },
            action: pages::Action::OpenChartMenu(Page::Overview, pages::ChartMenuKind::Range),
            focus: Some(range_focus),
        }];
        let frame = A11yFrame {
            page: Page::Overview,
            layout: &layout,
            sidebar_pages: &sidebar,
            sidebar_collapsed: false,
            sidebar_scroll: 0.0,
            active: Some(range_focus),
            page_hits: &hits,
            search: None,
            dialog: None,
            schedule_popup: None,
            schedule_name: None,
            chart_controls: Some(A11yChartControls {
                range_value: "Live · 6 hours".to_string(),
                presentation_value: "Combo · Edit".to_string(),
                open_menu: None,
                inspection: Some("Inspecting 00:00:00–00:01:00".to_string()),
            }),
            chart_menu: None,
            combo_popup: None,
            chart_fill_direction: ChartFillDirection::FromLeft,
        };
        let tree = build_a11y_tree(&frame, 96, (0, 0));
        let node = tree.node_by_id(range_focus.as_str()).expect("range node");
        assert_eq!(
            node.help_text.as_deref(),
            Some("Inspecting 00:00:00–00:01:00")
        );
    }
}
