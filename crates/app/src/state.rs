//! The state every surface of the program works through: settings, memory readings,
//! the cleanup coordinator, the sign-in entry and the legacy import.

#[cfg(all(feature = "product", feature = "diagnostic"))]
compile_error!(
    "Build the product or the diagnostic, never both: the product uses the default \
     features and NorlithCleanerDiagnostic uses --no-default-features --features diagnostic."
);

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use norlith_core::diagnostics::build_report;
#[cfg(feature = "product")]
use norlith_core::import::try_read as read_legacy;
use norlith_core::import::LegacyImportPreview;
use norlith_core::memory::{MemoryDisplay, MemorySnapshot, MemorySnapshotProvider};
use norlith_core::operations::{
    CleanupCoordinator, CleanupPreset, CleanupPresetCatalog, CleanupReport, MemoryOperation,
    MemoryOperationCatalog, MemoryOperationExecutor,
};
#[cfg(feature = "product")]
use norlith_core::settings::JsonSettingsStore;
use norlith_core::settings::{
    AppTheme, CleanerSettings, RailEdge, SettingsSession, SettingsStore, RAIL_SIZE_MAX_DIP,
    RAIL_SIZE_MIN_DIP,
};
use norlith_core::startup::{
    capture_sign_in, reconcile_sign_in, AutoStartRegistration, AutoStartState,
    SignInCaptureProblem, SignInProblem,
};
use norlith_platform::diagnostics::diagnostics_input;
#[cfg(feature = "product")]
use norlith_platform::import::RegistryLegacySettingsSource;
#[cfg(feature = "product")]
use norlith_platform::memory::WindowsMemoryOperationExecutor;
#[cfg(feature = "product")]
use norlith_platform::memory::WindowsMemorySnapshotProvider;
#[cfg(feature = "product")]
use norlith_platform::startup::WindowsAutoStartRegistration;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the window when a cleanup run has finished.
pub const WM_APP_CLEAN_DONE: u32 = WM_APP + 1;

/// Which page the main window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Page {
    Overview = 0,
    Cpu = 1,
    Memory = 2,
    Gpu = 3,
    Storage = 4,
    Battery = 5,
    Cleanup = 6,
    Activity = 7,
    Settings = 8,
}

impl Page {
    /// Every route in discriminant and sidebar order.
    pub const ALL: [Page; Page::COUNT] = [
        Page::Overview,
        Page::Cpu,
        Page::Memory,
        Page::Gpu,
        Page::Storage,
        Page::Battery,
        Page::Cleanup,
        Page::Activity,
        Page::Settings,
    ];

    /// Number of routes in the registry.
    pub const COUNT: usize = 9;

    pub fn from_u8(value: u8) -> Page {
        match value {
            0 => Page::Overview,
            1 => Page::Cpu,
            2 => Page::Memory,
            3 => Page::Gpu,
            4 => Page::Storage,
            5 => Page::Battery,
            6 => Page::Cleanup,
            7 => Page::Activity,
            8 => Page::Settings,
            _ => Page::Overview,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Cpu => "CPU",
            Page::Memory => "Memory",
            Page::Gpu => "GPU & devices",
            Page::Storage => "Storage",
            Page::Battery => "Battery",
            Page::Cleanup => "Cleanup",
            Page::Activity => "Activity",
            Page::Settings => "Settings",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => "In use, out of the memory installed on this PC.",
            Page::Cpu => "Processor activity, per core and in total.",
            Page::Memory => "Physical and committed memory, with the load ramp.",
            Page::Gpu => "Graphics adapters and their memory use.",
            Page::Storage => "Drive capacity and live read and write activity.",
            Page::Battery => "Power state, charge and estimated time remaining.",
            Page::Cleanup => {
                "Choose what the Clean button does. Every operation says what it costs the programs that are already running."
            }
            Page::Activity => "Cleanup history kept on this PC.",
            Page::Settings => "These settings belong to this PC and this account.",
        }
    }
}

/// Session-only dashboard state: sidebar, scroll offsets, search and the
/// focus, motion, theme and preview flags the wiring keeps in sync.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSessionState {
    pub sidebar_collapsed: bool,
    pub scroll_offsets: [f32; Page::COUNT],
    pub search_open: bool,
    pub search_query: String,
    pub search_selection: usize,
    pub focused_control: Option<String>,
    pub motion_reduced: bool,
    pub theme: AppTheme,
    pub preview_data: bool,
}

impl Default for UiSessionState {
    fn default() -> Self {
        Self {
            sidebar_collapsed: false,
            scroll_offsets: [0.0; Page::COUNT],
            search_open: false,
            search_query: String::new(),
            search_selection: 0,
            focused_control: None,
            motion_reduced: false,
            theme: AppTheme::System,
            preview_data: false,
        }
    }
}

/// The sign-in registration, or the reason one could not be created.
///
/// The registration is a trait object so the shell is built from injected
/// capabilities: the product passes the Windows task registration, and the
/// diagnostic passes an explicit refusal.
pub enum AutoStart {
    Ready(Box<dyn AutoStartRegistration>),
    Unavailable(String),
}

impl AutoStart {
    pub fn get_state(&self) -> Result<AutoStartState, String> {
        match self {
            AutoStart::Ready(registration) => registration.get_state(),
            AutoStart::Unavailable(message) => Err(message.clone()),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        match self {
            AutoStart::Ready(registration) => registration.set_enabled(enabled),
            AutoStart::Unavailable(message) => Err(message.clone()),
        }
    }
}

#[derive(Default)]
pub struct MemoryState {
    pub snapshot: Option<MemorySnapshot>,
    pub error: Option<String>,
}

pub struct Shell {
    pub settings: SettingsSession,
    pub settings_path: std::path::PathBuf,
    pub snapshots: Arc<dyn MemorySnapshotProvider>,
    pub coordinator: Arc<CleanupCoordinator>,
    pub auto_start: AutoStart,
    pub import_preview: Option<LegacyImportPreview>,
    pub cleanup_refusal: Option<String>,
    pub import_refusal: Option<String>,
    pub diagnostic: bool,
    page: AtomicU8,
    running: AtomicBool,
    hwnd: AtomicIsize,
    pub memory: Mutex<MemoryState>,
    last_run: Mutex<Option<CleanupReport>>,
    status: Mutex<String>,
    load_warning: Mutex<Option<String>>,
    sign_in_machine: Mutex<Option<AutoStartState>>,
    sign_in_message: Mutex<Option<String>>,
    slider_preview: Mutex<Option<u32>>,
    tray_present: AtomicBool,
    rail_visible: AtomicBool,
    ui: Mutex<UiSessionState>,
}

/// The process and profile capabilities a shell is built on.
///
/// The product supplies the real settings file, the native memory executor, the
/// sign-in task registration and the registry import. A diagnostic build passes
/// an in-memory store, an executor that only refuses, an unreadable sign-in entry
/// and explicit refusals instead, so the shell core and the pages are shared while
/// the native capabilities are never in its dependency graph.
pub struct Capabilities {
    pub settings_path: std::path::PathBuf,
    pub store: Box<dyn SettingsStore>,
    pub snapshots: Arc<dyn MemorySnapshotProvider>,
    pub executor: Arc<dyn MemoryOperationExecutor>,
    pub auto_start: AutoStart,
    pub import_preview: Option<LegacyImportPreview>,
    pub cleanup_refusal: Option<String>,
    pub import_refusal: Option<String>,
}

impl Shell {
    /// The product shell: the settings file, the native executor, the sign-in task
    /// registration and the legacy import, all unchanged.
    #[cfg(feature = "product")]
    pub fn new(settings_path: std::path::PathBuf) -> Arc<Self> {
        let store: Box<dyn SettingsStore> = Box::new(JsonSettingsStore::new(settings_path.clone()));
        let snapshots: Arc<dyn MemorySnapshotProvider> =
            Arc::new(WindowsMemorySnapshotProvider::new());
        let executor: Arc<dyn MemoryOperationExecutor> =
            Arc::new(WindowsMemoryOperationExecutor::new());

        let auto_start = match WindowsAutoStartRegistration::for_current_process(None) {
            Ok(registration) => AutoStart::Ready(Box::new(registration)),
            Err(message) => AutoStart::Unavailable(message),
        };

        let import_preview = read_legacy(&RegistryLegacySettingsSource::new());

        Self::with_capabilities(Capabilities {
            settings_path,
            store,
            snapshots,
            executor,
            auto_start,
            import_preview,
            cleanup_refusal: None,
            import_refusal: None,
        })
    }

    /// Builds the shell from the injected capabilities.
    pub fn with_capabilities(capabilities: Capabilities) -> Arc<Self> {
        let Capabilities {
            settings_path,
            store,
            snapshots,
            executor,
            auto_start,
            import_preview,
            cleanup_refusal,
            import_refusal,
        } = capabilities;

        let settings = SettingsSession::new(store);
        settings.load();
        let load_warning = settings.load_warning();
        let ui = UiSessionState {
            theme: settings.current().theme,
            ..UiSessionState::default()
        };

        let snapshot_port: Arc<dyn MemorySnapshotProvider> = Arc::clone(&snapshots);
        let coordinator = Arc::new(CleanupCoordinator::new(snapshot_port, executor));

        let shell = Arc::new(Self {
            settings,
            settings_path,
            snapshots,
            coordinator,
            auto_start,
            import_preview,
            cleanup_refusal,
            import_refusal,
            diagnostic: cfg!(feature = "diagnostic"),
            page: AtomicU8::new(Page::Overview as u8),
            running: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
            memory: Mutex::new(MemoryState::default()),
            last_run: Mutex::new(None),
            status: Mutex::new(String::new()),
            load_warning: Mutex::new(load_warning),
            sign_in_machine: Mutex::new(None),
            sign_in_message: Mutex::new(None),
            slider_preview: Mutex::new(None),
            tray_present: AtomicBool::new(false),
            rail_visible: AtomicBool::new(false),
            ui: Mutex::new(ui),
        });

        shell.refresh_memory();
        shell
    }

    pub fn set_hwnd(&self, hwnd: HWND) {
        self.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
    }

    pub fn main_hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::SeqCst);
        if raw == 0 {
            None
        } else {
            Some(HWND(raw as *mut std::ffi::c_void))
        }
    }

    pub fn post(&self, message: u32) {
        if let Some(hwnd) = self.main_hwnd() {
            let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn set_tray_present(&self, present: bool) {
        self.tray_present.store(present, Ordering::SeqCst);
    }

    pub fn tray_present(&self) -> bool {
        self.tray_present.load(Ordering::SeqCst)
    }

    pub fn set_rail_visible(&self, visible: bool) {
        self.rail_visible.store(visible, Ordering::SeqCst);
    }

    pub fn rail_visible(&self) -> bool {
        self.rail_visible.load(Ordering::SeqCst)
    }

    pub fn current_settings(&self) -> CleanerSettings {
        self.settings.current()
    }

    pub fn current_page(&self) -> Page {
        Page::from_u8(self.page.load(Ordering::SeqCst))
    }

    pub fn navigate(&self, page: Page) {
        self.page.store(page as u8, Ordering::SeqCst);
        match page {
            Page::Settings => self.capture_sign_in(),
            _ => self.refresh_memory(),
        }
    }

    /// Snapshot of the session-only dashboard state.
    pub fn ui_state(&self) -> UiSessionState {
        self.ui.lock().unwrap().clone()
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.ui.lock().unwrap().sidebar_collapsed
    }

    pub fn set_sidebar_collapsed(&self, collapsed: bool) {
        self.ui.lock().unwrap().sidebar_collapsed = collapsed;
    }

    /// Toggles the sidebar and returns its new collapsed state.
    pub fn toggle_sidebar(&self) -> bool {
        let mut ui = self.ui.lock().unwrap();
        ui.sidebar_collapsed = !ui.sidebar_collapsed;
        ui.sidebar_collapsed
    }

    pub fn scroll_offset(&self, page: Page) -> f32 {
        self.ui.lock().unwrap().scroll_offsets[page.index()]
    }

    pub fn set_scroll_offset(&self, page: Page, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.ui.lock().unwrap().scroll_offsets[page.index()] = offset;
    }

    pub fn search_open(&self) -> bool {
        self.ui.lock().unwrap().search_open
    }

    /// Opens the search palette with the previous query cleared.
    pub fn open_search(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.search_open = true;
        ui.search_query.clear();
        ui.search_selection = 0;
    }

    pub fn close_search(&self) {
        let mut ui = self.ui.lock().unwrap();
        ui.search_open = false;
        ui.search_query.clear();
        ui.search_selection = 0;
    }

    pub fn set_search_open(&self, open: bool) {
        if open {
            self.open_search();
        } else {
            self.close_search();
        }
    }

    pub fn search_query(&self) -> String {
        self.ui.lock().unwrap().search_query.clone()
    }

    pub fn set_search_query(&self, query: impl Into<String>) {
        let mut ui = self.ui.lock().unwrap();
        ui.search_query = query.into();
        ui.search_selection = 0;
    }

    pub fn search_selection(&self) -> usize {
        self.ui.lock().unwrap().search_selection
    }

    pub fn set_search_selection(&self, selection: usize) {
        self.ui.lock().unwrap().search_selection = selection;
    }

    pub fn focused_control(&self) -> Option<String> {
        self.ui.lock().unwrap().focused_control.clone()
    }

    pub fn set_focused_control(&self, id: Option<String>) {
        self.ui.lock().unwrap().focused_control = id;
    }

    pub fn motion_reduced(&self) -> bool {
        self.ui.lock().unwrap().motion_reduced
    }

    pub fn set_motion_reduced(&self, reduced: bool) {
        self.ui.lock().unwrap().motion_reduced = reduced;
    }

    /// The theme currently recorded in the UI session state.
    pub fn current_theme(&self) -> AppTheme {
        self.ui.lock().unwrap().theme
    }

    /// Whether any visible metric comes from the preview fixture.
    pub fn preview_data(&self) -> bool {
        self.ui.lock().unwrap().preview_data
    }

    pub fn set_preview_data(&self, active: bool) {
        self.ui.lock().unwrap().preview_data = active;
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn status_text(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    pub fn set_status(&self, message: impl Into<String>) {
        *self.status.lock().unwrap() = message.into();
    }

    pub fn load_warning(&self) -> Option<String> {
        self.load_warning.lock().unwrap().clone()
    }

    pub fn last_run(&self) -> Option<CleanupReport> {
        self.last_run.lock().unwrap().clone()
    }

    pub fn memory_snapshot(&self) -> MemoryState {
        let state = self.memory.lock().unwrap();
        MemoryState {
            snapshot: state.snapshot,
            error: state.error.clone(),
        }
    }

    pub fn refresh_memory(&self) {
        match self.snapshots.get_snapshot() {
            Ok(snapshot) => {
                let mut state = self.memory.lock().unwrap();
                state.snapshot = Some(snapshot);
                state.error = None;
            }
            Err(error) => {
                let mut state = self.memory.lock().unwrap();
                state.error = Some(error.message);
            }
        }
    }

    /// A short tooltip for the notification-area icon, from the last reading.
    pub fn tray_tooltip(&self) -> String {
        let memory = self.memory.lock().unwrap();
        let name = if self.diagnostic {
            "Norlith Cleaner Diagnostic"
        } else {
            "Norlith Cleaner"
        };
        if let Some(snapshot) = memory.snapshot {
            format!(
                "{name} — {} in use of {} at {}",
                MemoryDisplay::format_bytes(snapshot.used_physical_bytes()),
                MemoryDisplay::format_bytes(snapshot.total_physical_bytes),
                crate::clock::local_hhmm()
            )
        } else {
            name.to_string()
        }
    }

    pub fn capture_sign_in(&self) {
        let saved = self.settings.current().run_at_logon;
        let session = &self.settings;

        let result = match &self.auto_start {
            AutoStart::Unavailable(message) => {
                *self.sign_in_machine.lock().unwrap() = None;
                *self.sign_in_message.lock().unwrap() = Some(message.clone());
                return;
            }
            AutoStart::Ready(registration) => {
                capture_sign_in(&**registration, saved, |registered| {
                    session
                        .change(|settings| CleanerSettings {
                            run_at_logon: registered,
                            ..settings.clone()
                        })
                        .map_err(|error| error.to_string())
                })
            }
        };

        *self.sign_in_machine.lock().unwrap() = result.machine;
        let message = match result.problem {
            SignInCaptureProblem::None => None,
            SignInCaptureProblem::MachineUnreadable => Some(
                result
                    .detail
                    .unwrap_or_else(|| "The sign-in entry could not be read.".to_string()),
            ),
            SignInCaptureProblem::SaveFailed => Some(format!(
                "The machine says {}, but the settings file could not be brought in line: {}",
                registered_word(result.machine == Some(AutoStartState::Registered)),
                result.detail.unwrap_or_default()
            )),
        };
        *self.sign_in_message.lock().unwrap() = message;
    }

    /// Whether the sign-in switch shows on: the machine's answer when known.
    pub fn sign_in_registered(&self) -> bool {
        match *self.sign_in_machine.lock().unwrap() {
            Some(state) => state == AutoStartState::Registered,
            None => self.settings.current().run_at_logon,
        }
    }

    pub fn sign_in_message(&self) -> Option<String> {
        self.sign_in_message.lock().unwrap().clone()
    }

    pub fn toggle_auto_start(&self) {
        let before = self.settings.current().run_at_logon;
        let effective = self.sign_in_registered();
        let wanted = !effective;

        let registration = match &self.auto_start {
            AutoStart::Ready(registration) => &**registration,
            AutoStart::Unavailable(message) => {
                *self.sign_in_message.lock().unwrap() = Some(message.clone());
                return;
            }
        };

        let outcome = reconcile_sign_in(registration, wanted, before);

        if outcome.run_at_logon != before {
            let _ = self.settings.change(|settings| CleanerSettings {
                run_at_logon: outcome.run_at_logon,
                ..settings.clone()
            });
        }

        *self.sign_in_machine.lock().unwrap() = registration.get_state().ok();

        let message = match outcome.problem {
            SignInProblem::None => None,
            SignInProblem::MachineUnreadable => Some(
                outcome
                    .detail
                    .unwrap_or_else(|| "The sign-in entry could not be read.".to_string()),
            ),
            SignInProblem::ChangeRefused => Some(format!(
                "Windows refused the change: {}",
                outcome.detail.unwrap_or_default()
            )),
            SignInProblem::MachineUnreadableAfterRefusal => Some(format!(
                "Windows refused the change and the entry could not be read afterwards: {}",
                outcome.detail.unwrap_or_default()
            )),
        };
        *self.sign_in_message.lock().unwrap() = message;

        if outcome.problem == SignInProblem::None {
            self.set_status(format!(
                "Start with Windows is {}.",
                if outcome.run_at_logon { "on" } else { "off" }
            ));
        }
    }

    pub fn toggle_operation(&self, operation: MemoryOperation) {
        let result = self.settings.change(|settings| {
            let mut operations = settings.operations.clone();
            if operations.contains(&operation) {
                operations.retain(|item| *item != operation);
            } else {
                operations.push(operation);
            }
            CleanerSettings {
                operations: MemoryOperationCatalog::in_execution_order(&operations),
                ..settings.clone()
            }
        });
        match result {
            Ok(()) => {
                let selection = self.settings.current().operations;
                let name = preset_name(CleanupPresetCatalog::name_for(&selection));
                self.set_status(format!("Selection: {name}."));
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn apply_preset(&self, preset: CleanupPreset) {
        let operations = CleanupPresetCatalog::selection_for(preset);
        match self.settings.change(|settings| CleanerSettings {
            operations: operations.clone(),
            ..settings.clone()
        }) {
            Ok(()) => self.set_status(format!("Selection: {}.", preset_name(preset))),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_theme(&self, theme: AppTheme) {
        match self.settings.change(|settings| CleanerSettings {
            theme,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.ui.lock().unwrap().theme = theme;
                self.set_status(format!("Theme: {}.", theme.name()));
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_close_to_tray(&self) {
        let next = !self.settings.current().close_to_tray;
        match self.settings.change(|settings| CleanerSettings {
            close_to_tray: next,
            ..settings.clone()
        }) {
            Ok(()) => self.set_status(format!(
                "Close to tray is {}.",
                if next { "on" } else { "off" }
            )),
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn toggle_rail_enabled(&self) {
        let next = !self.settings.current().rail_enabled;
        match self.settings.change(|settings| CleanerSettings {
            rail_enabled: next,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "The edge rail is {}.",
                    if next { "on" } else { "off" }
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_edge(&self, edge: RailEdge) {
        match self.settings.change(|settings| CleanerSettings {
            rail_edge: edge,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!("Rail edge: {}.", edge.name()));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_rail_size(&self, dip: u32) {
        let dip = dip.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP);
        match self.settings.change(|settings| CleanerSettings {
            rail_size_dip: dip,
            ..settings.clone()
        }) {
            Ok(()) => {
                self.set_status(format!(
                    "Rail size: {dip} DIP ({:.2}×).",
                    dip as f32 / norlith_core::settings::RAIL_WIDTH_DIP as f32
                ));
                self.post(WM_APP_SETTINGS_CHANGED);
            }
            Err(error) => self.set_status(format!("The change could not be saved: {error}")),
        }
    }

    pub fn set_slider_preview(&self, dip: Option<u32>) {
        *self.slider_preview.lock().unwrap() =
            dip.map(|value| value.clamp(RAIL_SIZE_MIN_DIP, RAIL_SIZE_MAX_DIP));
    }

    pub fn slider_value(&self) -> u32 {
        self.slider_preview
            .lock()
            .unwrap()
            .unwrap_or_else(|| self.settings.current().rail_size_dip)
    }

    pub fn start_cleanup(self: &Arc<Self>) {
        if let Some(reason) = self.cleanup_refusal.as_deref() {
            self.set_status(reason);
            return;
        }

        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }

        let operations = self.settings.current().operations;
        if operations.is_empty() {
            self.running.store(false, Ordering::SeqCst);
            self.set_status("Select at least one operation to run.");
            return;
        }

        self.set_status("Cleaning…");

        let shell = Arc::clone(self);
        let coordinator = Arc::clone(&self.coordinator);
        let started = std::thread::Builder::new()
            .name("Norlith Cleaner cleanup".to_string())
            .spawn(move || {
                let result = coordinator.run(&operations, None, None);
                match result {
                    Ok(report) => {
                        *shell.last_run.lock().unwrap() = Some(report.clone());
                        {
                            let mut memory = shell.memory.lock().unwrap();
                            memory.snapshot = Some(report.after);
                            memory.error = None;
                        }
                        shell.set_status(summarize_report(&report));
                    }
                    Err(error) => shell.set_status(error.to_string()),
                }
                shell.running.store(false, Ordering::SeqCst);
                shell.post(WM_APP_CLEAN_DONE);
            });

        if let Err(error) = started {
            self.running.store(false, Ordering::SeqCst);
            self.set_status(format!("The cleanup could not start: {error}"));
        }
    }

    pub fn import_legacy(&self) {
        if let Some(reason) = self.import_refusal.as_deref() {
            self.set_status(reason);
            return;
        }

        let Some(preview) = self.import_preview.clone() else {
            return;
        };

        if let Err(error) = self.settings.change(|settings| CleanerSettings {
            operations: preview.operations.clone(),
            ..settings.clone()
        }) {
            self.set_status(format!("The import could not be saved: {error}"));
            return;
        }

        let before = self.settings.current().run_at_logon;
        let mut note = String::from("Imported the other program's selection.");
        if let AutoStart::Ready(registration) = &self.auto_start {
            let outcome = reconcile_sign_in(&**registration, preview.run_at_logon, before);
            if outcome.run_at_logon != before {
                let _ = self.settings.change(|settings| CleanerSettings {
                    run_at_logon: outcome.run_at_logon,
                    ..settings.clone()
                });
            }
            *self.sign_in_machine.lock().unwrap() = registration.get_state().ok();
            if outcome.problem != SignInProblem::None {
                note = format!(
                    "Imported the selection; the sign-in entry could not be brought in line: {}",
                    outcome.detail.unwrap_or_default()
                );
            }
        }
        self.set_status(note);
        self.post(WM_APP_SETTINGS_CHANGED);
    }

    pub fn diagnostics_text(&self) -> String {
        let state = match self.auto_start.get_state() {
            Ok(AutoStartState::NotRegistered) => "Not registered.".to_string(),
            Ok(AutoStartState::Registered) => "Registered.".to_string(),
            Ok(AutoStartState::RegisteredElsewhere) => {
                "Registered for another copy of the program.".to_string()
            }
            Err(error) => format!("Could not be read: {error}"),
        };

        let input = diagnostics_input(
            self.settings.current(),
            state,
            self.memory.lock().unwrap().snapshot,
            self.last_run(),
        );
        build_report(&input)
    }

    pub fn copy_diagnostics(&self) {
        let text = self.diagnostics_text();
        let hwnd = self.main_hwnd();
        let result = (|| -> Result<(), String> {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            unsafe {
                OpenClipboard(hwnd).map_err(|error| error.to_string())?;
                let _ = EmptyClipboard();
                let handle = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|error| {
                    let _ = CloseClipboard();
                    error.to_string()
                })?;
                let pointer = GlobalLock(handle);
                if pointer.is_null() {
                    let _ = GlobalUnlock(handle);
                    let _ = CloseClipboard();
                    return Err("The clipboard could not be written.".to_string());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer as *mut u16, wide.len());
                let _ = GlobalUnlock(handle);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(handle.0))).is_err() {
                    let _ = CloseClipboard();
                    return Err("The clipboard refused the diagnostics report.".to_string());
                }
                let _ = CloseClipboard();
            }
            Ok(())
        })();

        match result {
            Ok(()) => self.set_status("Diagnostics copied to the clipboard."),
            Err(error) => self.set_status(format!("Diagnostics could not be copied: {error}")),
        }
    }
}

/// Posted to the window when a setting that the rail follows has changed.
pub const WM_APP_SETTINGS_CHANGED: u32 = WM_APP + 2;

pub fn registered_word(registered: bool) -> &'static str {
    if registered {
        "on"
    } else {
        "off"
    }
}

pub fn preset_name(preset: CleanupPreset) -> &'static str {
    match preset {
        CleanupPreset::Conservative => "Conservative",
        CleanupPreset::Advanced => "Advanced",
        CleanupPreset::Custom => "Custom",
    }
}

pub fn summarize_report(report: &CleanupReport) -> String {
    let succeeded = report.outcomes.iter().filter(|item| item.succeeded).count();
    let total = report.outcomes.len();
    let change = report.available_bytes_change();
    let signed = if change >= 0 {
        format!("+{}", MemoryDisplay::format_bytes(change as u64))
    } else {
        format!("-{}", MemoryDisplay::format_bytes(change.unsigned_abs()))
    };
    format!(
        "Cleaned: {succeeded} of {total} operations succeeded; available memory changed by {signed} in {:.0} ms.",
        report.duration().as_secs_f64() * 1000.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_round_trip_stable_discriminants_and_names() {
        let mut titles = Vec::new();
        for page in Page::ALL {
            assert_eq!(Page::from_u8(page as u8), page);
            assert_eq!(page.index(), page as u8 as usize);
            assert!(!page.title().is_empty());
            assert!(!page.subtitle().is_empty());
            titles.push(page.title());
        }
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), Page::COUNT);
        assert_eq!(Page::from_u8(200), Page::Overview);
    }

    #[test]
    fn ui_session_state_defaults_closed_and_zeroed() {
        let ui = UiSessionState::default();
        assert!(!ui.sidebar_collapsed);
        assert_eq!(ui.scroll_offsets, [0.0; Page::COUNT]);
        assert!(!ui.search_open);
        assert!(ui.search_query.is_empty());
        assert_eq!(ui.search_selection, 0);
        assert_eq!(ui.focused_control, None);
        assert!(!ui.motion_reduced);
        assert_eq!(ui.theme, AppTheme::System);
        assert!(!ui.preview_data);
    }
}
