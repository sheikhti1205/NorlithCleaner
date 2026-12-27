//! Checks the parts of the program that a compiler cannot.
//!
//! Each check prints what it did and what it found, and the exit code is the verdict.
//! The harness runs on a disposable machine and undoes everything it does.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::mem::size_of;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use norlith_core::diagnostics::build_report;
use norlith_core::memory::{MemorySnapshotProvider, MemorySnapshotUnavailable};
use norlith_core::operations::{
    CleanupCoordinator, MemoryOperation, MemoryOperationCatalog, MemoryOperationExecutor,
    OperationOutcome,
};
use norlith_core::settings::{CleanerSettings, JsonSettingsStore, SettingsStore};
use norlith_core::startup::{AutoStartRegistration, AutoStartState};
use norlith_platform::diagnostics::diagnostics_input;
use norlith_platform::memory::{WindowsMemoryOperationExecutor, WindowsMemorySnapshotProvider};
use norlith_platform::startup::{write_utf16_file, WindowsAutoStartRegistration};
use norlith_platform::xml;
use windows::core::{IUnknown, Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next,
    PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessHandleCount,
    GetProcessTimes,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationTogglePattern, TreeScope_Descendants,
    UIA_ButtonControlTypeId, UIA_EditControlTypeId, UIA_InvokePatternId, UIA_SliderControlTypeId,
    UIA_TogglePatternId,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    NOTIFY_ICON_DATA_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, LoadCursorW, LoadIconW,
    PeekMessageW, RegisterClassExW, ShowWindow, TranslateMessage, UnregisterClassW, HICON,
    IDC_ARROW, IDI_APPLICATION, MSG, PM_REMOVE, SW_SHOW, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
    WNDCLASSEXW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

/// Tracks bytes handed out by the global allocator so the soak check measures what the
/// program is still holding, the way the managed check measured live managed bytes.
struct TrackingAllocator;

static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc(layout);
        if !pointer.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc_zeroed(layout);
        if !pointer.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        System.dealloc(pointer, layout);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let replacement = System.realloc(pointer, layout, new_size);
        if !replacement.is_null() {
            LIVE_BYTES.fetch_add(
                new_size as isize - layout.size() as isize,
                Ordering::Relaxed,
            );
        }
        replacement
    }
}

#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let Some(command) = arguments.first() else {
        eprintln!(
            "usage: norlith-probe <auto-start|operations|soak|ui|page-write|diagnostic-desktop-witness|diagnostic-ui|diagnostic-isolation> [seconds or paths]"
        );
        return std::process::ExitCode::from(2);
    };

    let code = match command.as_str() {
        "auto-start" => check_auto_start(),
        "operations" => check_operations(),
        "soak" => soak_check(seconds(&arguments)),
        "ui" => {
            if arguments.len() < 3 {
                eprintln!(
                    "usage: norlith-probe ui <published executable> <folder for the page images>"
                );
                2
            } else {
                check_ui(&arguments[1], &arguments[2])
            }
        }
        "page-write" => {
            if arguments.len() < 3 {
                eprintln!("usage: norlith-probe page-write <published executable> <folder for the page images>");
                2
            } else {
                check_page_write(&arguments[1], &arguments[2])
            }
        }
        "diagnostic-ui" => {
            if arguments.len() < 2 {
                eprintln!("usage: norlith-probe diagnostic-ui <executable>");
                2
            } else {
                check_diagnostic_ui(&arguments[1])
            }
        }
        "diagnostic-isolation" => {
            if arguments.len() < 3 {
                eprintln!("usage: norlith-probe diagnostic-isolation <executable> <fresh folder>");
                2
            } else {
                check_diagnostic_isolation(&arguments[1], &arguments[2])
            }
        }
        "diagnostic-desktop-witness" => {
            if arguments.len() < 2 {
                eprintln!("usage: norlith-probe diagnostic-desktop-witness <scratch-folder>");
                2
            } else {
                check_desktop_witness(&arguments[1])
            }
        }
        other => {
            eprintln!("unknown check: {other}");
            2
        }
    };

    std::process::ExitCode::from(code)
}

fn seconds(arguments: &[String]) -> u64 {
    if arguments.len() < 2 {
        return 30;
    }

    match arguments[1].parse::<u64>() {
        Ok(value) if (1..=3600).contains(&value) => value,
        _ => 30,
    }
}

/* ── Operations ────────────────────────────────────────────────────────────── */

/// Runs every native operation once and reports what each one returned.
fn check_operations() -> u8 {
    let executor = WindowsMemoryOperationExecutor::new();
    let mut problems = 0u32;

    for info in MemoryOperationCatalog::all() {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            executor.execute(info.operation)
        }));

        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(_) => {
                eprintln!(
                    "{}: threw while performing the operation",
                    info.display_name
                );
                problems += 1;
                continue;
            }
        };

        if outcome.operation != info.operation {
            eprintln!(
                "{}: the result names {} instead.",
                info.display_name, outcome.operation
            );
            problems += 1;
            continue;
        }

        if outcome.succeeded {
            println!("{}: completed", info.display_name);
        } else {
            println!(
                "{}: reported failure: {}",
                info.display_name,
                outcome.failure_message.as_deref().unwrap_or("")
            );
        }

        if !outcome.succeeded && is_call_defect(outcome.native_error_code) {
            eprintln!(
                "{}: this is a defect in the call, not a refusal by the machine.",
                info.display_name
            );
            problems += 1;
        }
    }

    if problems > 0 {
        eprintln!("operations: {problems} did not return a usable result");
        return 1;
    }

    println!("operations: every operation returned a result");
    0
}

/// Whether a status means the request itself was wrong.
fn is_call_defect(status: i32) -> bool {
    matches!(
        status as u32,
        0xC000_000D // STATUS_INVALID_PARAMETER
            | 0xC000_0023 // STATUS_BUFFER_TOO_SMALL
            | 0xC000_0061 // STATUS_PRIVILEGE_NOT_HELD
            | 1300 // ERROR_NOT_ALL_ASSIGNED
            | 1313 // ERROR_NO_SUCH_PRIVILEGE
    )
}

/* ── Sign-in task ──────────────────────────────────────────────────────────── */

/// Creates a task, reads it back, removes it, and confirms it is gone.
fn check_auto_start() -> u8 {
    let unique = format!("Norlith Cleaner probe {}", &unique_token()[..8]);

    let mut problems = 0u32;

    for task_name in [Some(unique.as_str()), None] {
        match WindowsAutoStartRegistration::for_current_process(task_name) {
            Ok(registration) => problems += cycle(&registration),
            Err(error) => {
                eprintln!("the registration could not be created: {error}");
                problems += 1;
            }
        }
    }

    if problems == 0 {
        println!("auto-start registration: ok");
        0
    } else {
        1
    }
}

fn cycle(registration: &WindowsAutoStartRegistration) -> u32 {
    let task_name = registration.task_name().to_string();
    let label = format!("[{task_name}] ");

    let initial = registration.get_state();
    match initial {
        Ok(AutoStartState::NotRegistered) => {}
        Ok(other) => {
            eprintln!("{label}expected NotRegistered before the task exists, got {other:?}");
            return 1;
        }
        Err(error) => {
            eprintln!("{label}the initial state could not be read: {error}");
            return 1;
        }
    }

    let result = (|| -> u32 {
        if let Err(error) = registration.set_enabled(true) {
            eprintln!("{label}the task could not be created: {error}");
            return 1;
        }

        let after_create = registration.get_state();
        match &after_create {
            Ok(state) => println!("{label}after create:  {state:?}"),
            Err(error) => eprintln!("{label}after create:  error: {error}"),
        }
        if !matches!(after_create, Ok(AutoStartState::Registered)) {
            eprintln!("{label}expected Registered after creating the task");
            dump_task(&task_name);
            return 1;
        }

        let rewritten = rewrite_task(&task_name, |root| {
            root.set_nested_flag(&["Settings"], "Enabled", false)
        });
        let after_disable = registration.get_state();
        match &after_disable {
            Ok(state) => println!("{label}after disable: {state:?}"),
            Err(error) => eprintln!("{label}after disable: error: {error}"),
        }
        if rewritten != 0 {
            eprintln!("{label}the task could not be disabled, so the check is incomplete");
            return 1;
        }
        if !matches!(after_disable, Ok(AutoStartState::RegisteredElsewhere)) {
            eprintln!("{label}expected RegisteredElsewhere for a disabled task");
            return 1;
        }

        let re_enabled = rewrite_task(&task_name, |root| {
            root.set_nested_flag(&["Settings"], "Enabled", true)
        });
        let after_enable = registration.get_state();
        match &after_enable {
            Ok(state) => println!("{label}after enable:  {state:?}"),
            Err(error) => eprintln!("{label}after enable:  error: {error}"),
        }
        if re_enabled != 0 {
            eprintln!("{label}the task could not be enabled again, so the check is incomplete");
            return 1;
        }
        if !matches!(after_enable, Ok(AutoStartState::Registered)) {
            eprintln!("{label}expected Registered after enabling the task again");
            dump_task(&task_name);
            return 1;
        }

        let trigger_off = rewrite_task(&task_name, |root| {
            root.set_nested_flag(&["Triggers", "LogonTrigger"], "Enabled", false)
        });
        let after_trigger_off = registration.get_state();
        match &after_trigger_off {
            Ok(state) => println!("{label}after trigger off: {state:?}"),
            Err(error) => eprintln!("{label}after trigger off: error: {error}"),
        }
        if trigger_off != 0 {
            eprintln!("{label}the trigger could not be disabled, so the check is incomplete");
            return 1;
        }
        if !matches!(after_trigger_off, Ok(AutoStartState::RegisteredElsewhere)) {
            eprintln!("{label}expected RegisteredElsewhere for a disabled trigger");
            dump_task(&task_name);
            return 1;
        }

        let trigger_on = rewrite_task(&task_name, |root| {
            root.set_nested_flag(&["Triggers", "LogonTrigger"], "Enabled", true)
        });
        let after_trigger_on = registration.get_state();
        match &after_trigger_on {
            Ok(state) => println!("{label}after trigger on:  {state:?}"),
            Err(error) => eprintln!("{label}after trigger on:  error: {error}"),
        }
        if trigger_on != 0 || !matches!(after_trigger_on, Ok(AutoStartState::Registered)) {
            eprintln!("{label}expected Registered after enabling the trigger again");
            dump_task(&task_name);
            return 1;
        }

        if let Err(error) = registration.set_enabled(false) {
            eprintln!("{label}the task could not be removed: {error}");
            return 1;
        }

        let after_delete = registration.get_state();
        match &after_delete {
            Ok(state) => println!("{label}after delete:  {state:?}"),
            Err(error) => eprintln!("{label}after delete:  error: {error}"),
        }
        if !matches!(after_delete, Ok(AutoStartState::NotRegistered)) {
            eprintln!("{label}expected NotRegistered after deleting the task");
            return 1;
        }

        0
    })();

    if result != 0 {
        // A failed check must not leave the task behind on the machine.
        match registration.get_state() {
            Ok(AutoStartState::NotRegistered) => {}
            Ok(_) => {
                if let Err(error) = registration.set_enabled(false) {
                    eprintln!("{label}cleanup failed: {error}");
                }
            }
            Err(error) => eprintln!("{label}cleanup state could not be read: {error}"),
        }
    }

    result
}

/// Re-registers an existing task after changing one element of its definition.
fn rewrite_task(task_name: &str, change: impl FnOnce(&mut xml::XmlElement) -> bool) -> i32 {
    let (exit_code, xml_text, error) = run_schtasks(&["/Query", "/TN", task_name, "/XML"]);

    if exit_code != 0 {
        eprintln!("the task could not be read back: {exit_code}");
        eprintln!("{error}");
        return exit_code;
    }

    let mut root = match xml::parse(&xml_text) {
        Ok(root) => root,
        Err(parse_error) => {
            eprintln!("the task definition could not be read: {parse_error}");
            eprintln!("{xml_text}");
            return 1;
        }
    };

    if !change(&mut root) {
        eprintln!("the task definition has no element to change");
        return 1;
    }

    let path = std::env::temp_dir().join(format!("norlith-probe-{}.xml", unique_token()));

    if let Err(write_error) = write_utf16_file(&path, &root.to_document_string()) {
        eprintln!("the changed task definition could not be written: {write_error}");
        return 1;
    }

    let path_text = path.to_string_lossy().to_string();
    let result = (|| -> i32 {
        let (exit_code, output, error) =
            run_schtasks(&["/Create", "/TN", task_name, "/XML", &path_text, "/F"]);

        if exit_code != 0 {
            eprintln!("the task could not be registered again: {exit_code}");
            eprintln!("  out: {output}");
            eprintln!("  err: {error}");
        }

        exit_code
    })();

    let _ = std::fs::remove_file(&path);
    result
}

fn dump_task(task_name: &str) {
    let (_, output, error) = run_schtasks(&["/Query", "/TN", task_name, "/XML"]);
    eprintln!("the definition Task Scheduler returned:");
    for line in format!("{output}{error}").lines() {
        eprintln!("  {}", line.trim_end());
    }
}

fn run_schtasks(arguments: &[&str]) -> (i32, String, String) {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    match Command::new("schtasks.exe")
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ),
        Err(error) => (
            -1,
            String::new(),
            format!("schtasks.exe could not be run: {error}"),
        ),
    }
}

fn unique_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    format!("{nanos:016x}{pid:08x}{count:08x}")
}

/* ── Soak ──────────────────────────────────────────────────────────────────── */

const MAX_THREAD_GROWTH: i64 = 8;
const MAX_HANDLE_GROWTH: i64 = 64;
const MAX_LIVE_GROWTH_BYTES: i64 = 16 * 1024 * 1024;

fn soak_check(seconds: u64) -> u8 {
    let directory = std::env::temp_dir().join(format!("norlith-soak-{}", unique_token()));

    if let Err(error) = std::fs::create_dir_all(&directory) {
        eprintln!("the soak folder could not be created: {error}");
        return 1;
    }

    let result = (|| -> u8 {
        let store = JsonSettingsStore::new(directory.join("settings.json"));
        let provider = Arc::new(WindowsMemorySnapshotProvider::new());

        let coordinator = CleanupCoordinator::new(provider.clone(), Arc::new(NoOperationExecutor));

        // The first pass warms everything up: the thread pool, the serializer and the
        // settings file. Measuring before that would count warm-up as growth.
        if let Err(error) = iterate(&coordinator, &provider, &store, 1) {
            eprintln!("the warm-up pass did not complete: {error}");
            return 1;
        }

        let before = take_sample();
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut iterations: u64 = 0;

        while Instant::now() < deadline {
            if let Err(error) = iterate(&coordinator, &provider, &store, 3) {
                eprintln!("a soak pass did not complete: {error}");
                return 1;
            }
            iterations += 3;
        }

        let after = take_sample();

        println!("iterations: {iterations} over {seconds} s");
        println!("threads:   {} -> {}", before.threads, after.threads);
        println!("handles:   {} -> {}", before.handles, after.handles);
        println!(
            "live:      {:.1} MB -> {:.1} MB",
            mb(before.live_bytes),
            mb(after.live_bytes)
        );
        println!(
            "private:   {:.1} MB -> {:.1} MB (reported, not asserted)",
            mb(before.private_bytes),
            mb(after.private_bytes)
        );

        let mut failures = 0u32;
        failures += check("threads", after.threads, before.threads, MAX_THREAD_GROWTH);
        failures += check("handles", after.handles, before.handles, MAX_HANDLE_GROWTH);
        failures += check(
            "live bytes",
            after.live_bytes,
            before.live_bytes,
            MAX_LIVE_GROWTH_BYTES,
        );

        if failures > 0 {
            eprintln!("soak: growth did not settle");
            1
        } else {
            println!("soak: ok");
            0
        }
    })();

    let _ = std::fs::remove_dir_all(&directory);
    result
}

fn iterate(
    coordinator: &CleanupCoordinator,
    provider: &WindowsMemorySnapshotProvider,
    store: &JsonSettingsStore,
    count: usize,
) -> Result<(), String> {
    for index in 0..count {
        let snapshot = provider
            .get_snapshot()
            .map_err(|error: MemorySnapshotUnavailable| error.message)?;

        if snapshot.total_physical_bytes == 0
            || snapshot.available_physical_bytes > snapshot.total_physical_bytes
        {
            return Err("The memory reading was not usable.".to_string());
        }

        let selection = MemoryOperationCatalog::default_selection();
        let report = coordinator
            .run(&selection, None, None)
            .map_err(|error| error.to_string())?;

        if report.outcomes.len() != selection.len() {
            return Err("The report did not cover the selection.".to_string());
        }

        let settings = CleanerSettings {
            close_to_tray: index % 2 == 0,
            ..CleanerSettings::default_settings()
        };

        store.save(&settings).map_err(|error| error.to_string())?;

        let loaded = store.load();

        if let Some(warning) = loaded.warning {
            return Err(format!(
                "The settings did not survive a save and a load: {warning}"
            ));
        }

        let input = diagnostics_input(
            loaded.settings,
            "not read by the soak check".to_string(),
            Some(snapshot),
            Some(report),
        );
        let _ = build_report(&input);
    }

    Ok(())
}

struct Sample {
    threads: i64,
    handles: i64,
    live_bytes: i64,
    private_bytes: i64,
}

fn take_sample() -> Sample {
    Sample {
        threads: thread_count() as i64,
        handles: handle_count() as i64,
        live_bytes: LIVE_BYTES.load(Ordering::SeqCst) as i64,
        private_bytes: private_bytes() as i64,
    }
}

fn check(name: &str, after: i64, before: i64, allowed_growth: i64) -> u32 {
    let growth = after - before;
    if growth <= allowed_growth {
        return 0;
    }

    eprintln!("{name} grew by {growth}, which is more than the {allowed_growth} allowed");
    1
}

fn mb(bytes: i64) -> f64 {
    bytes as f64 / 1024.0 / 1024.0
}

fn thread_count() -> u32 {
    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            Ok(snapshot) => snapshot,
            Err(_) => return 0,
        };

        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut count = 0u32;
        let pid = GetCurrentProcessId();

        if Thread32First(snapshot, &mut entry).is_ok() {
            loop {
                if entry.th32OwnerProcessID == pid {
                    count += 1;
                }
                if Thread32Next(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
        count
    }
}

fn handle_count() -> u32 {
    let mut count = 0u32;
    unsafe {
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut count);
    }
    count
}

fn private_bytes() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };

    unsafe {
        let result = GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX
                as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS,
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        if result.is_ok() {
            counters.PrivateUsage
        } else {
            0
        }
    }
}

/// An executor that does nothing, so the soak check exercises the program's own code
/// and not the machine's memory.
struct NoOperationExecutor;

impl MemoryOperationExecutor for NoOperationExecutor {
    fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
        OperationOutcome::success(operation)
    }
}

/* ── Desktop UI and page-write checks ─────────────────────────────────────── */

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
    fn IsWindowVisible(window: isize) -> i32;
    fn GetWindowThreadProcessId(window: isize, process_id: *mut u32) -> u32;
    fn SendMessageTimeoutW(
        window: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
    fn GetWindowRect(window: isize, rect: *mut RECT) -> i32;
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(window: isize) -> i32;
    fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
    fn SetFocus(window: isize) -> isize;
    fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn spawn_program(
    executable: &str,
    arguments: &[&str],
    working_dir: Option<&std::path::Path>,
) -> std::io::Result<std::process::Child> {
    let mut command = Command::new(executable);
    command.args(arguments);
    if let Some(directory) = working_dir {
        command.current_dir(directory);
    }
    command.spawn()
}

fn wait_for_exit(
    process: &mut std::process::Child,
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        match process.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn kill_tree(process: &mut std::process::Child) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if matches!(process.try_wait(), Ok(Some(_))) {
        return;
    }
    let pid = process.id().to_string();
    let _ = Command::new("taskkill.exe")
        .args(["/PID", pid.as_str(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Stops an owned probe child and its tree when a live check fails.
fn terminate_child(process: &mut std::process::Child) {
    if matches!(process.try_wait(), Ok(Some(_))) {
        return;
    }
    kill_tree(process);
    if wait_for_exit(process, Duration::from_secs(5)).is_none() {
        let _ = process.kill();
        let _ = process.wait();
    }
}

fn check_ui(executable: &str, folder: &str) -> u8 {
    if !std::path::Path::new(executable).exists() {
        eprintln!("ui: no executable at {executable}");
        return 2;
    }

    let problems = check_window(executable) + check_pages(executable, folder);
    if problems == 0 {
        0
    } else {
        1
    }
}

fn check_window(executable: &str) -> u32 {
    println!("window: starting {executable}");
    let directory = std::path::Path::new(executable)
        .parent()
        .map(|path| path.to_path_buf());
    let mut process = match spawn_program(executable, &[], directory.as_deref()) {
        Ok(process) => process,
        Err(error) => {
            eprintln!(
                "window: the program could not be started: {error}. This check needs a desktop and an elevated account."
            );
            return 1;
        }
    };

    let result = (|| -> u32 {
        let title = wide("Norlith Cleaner");
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut window = 0isize;

        loop {
            if let Ok(Some(status)) = process.try_wait() {
                eprintln!(
                    "window: the program exited before showing a window, with code {}",
                    status.code().unwrap_or(-1)
                );
                return 1;
            }
            if Instant::now() >= deadline {
                break;
            }
            let candidate = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if candidate != 0 && unsafe { IsWindowVisible(candidate) } != 0 {
                let mut owner = 0u32;
                unsafe { GetWindowThreadProcessId(candidate, &mut owner) };
                if owner == process.id() {
                    window = candidate;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }

        if window == 0 {
            eprintln!("window: no visible window appeared");
            return 1;
        }

        let mut answer = 0usize;
        let answered =
            unsafe { SendMessageTimeoutW(window, 0, 0, 0, 0x0001 | 0x0002, 5000, &mut answer) };
        if answered == 0 {
            eprintln!("window: the window is visible but does not answer");
            return 1;
        }
        println!("window: appeared, is visible and answers");

        // The rail starts hidden behind its 8 DIP edge activator: the window must
        // exist in this process and must not be visible before the edge is touched.
        let rail_class = wide("NorlithCleanerRailWindow");
        let rail_deadline = Instant::now() + Duration::from_secs(10);
        let mut rail = 0isize;
        loop {
            let candidate = unsafe { FindWindowW(rail_class.as_ptr(), std::ptr::null()) };
            if candidate != 0 {
                let mut owner = 0u32;
                unsafe { GetWindowThreadProcessId(candidate, &mut owner) };
                if owner == process.id() {
                    rail = candidate;
                    break;
                }
            }
            if Instant::now() >= rail_deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if rail == 0 {
            eprintln!("window: the hidden rail window did not appear");
            return 1;
        }
        if unsafe { IsWindowVisible(rail) } != 0 {
            eprintln!("window: the rail started visible before the edge was touched");
            return 1;
        }
        println!("window: rail window exists and starts hidden");

        let mut problems = 0u32;
        if let Some(_com) = ComProbeGuard::initialize() {
            match UiaClient::attach(window) {
                Ok(client) => {
                    problems += check_uia_exposure(window, &client);
                    problems += check_uia_actions(window, &client);
                    problems += check_uia_pages(window, &client);
                    if matches!(process.try_wait(), Ok(None)) {
                        problems += check_keyboard(window, &client);
                        problems += check_keyboard_focus_order(window, &client);
                        problems += check_modal_focus_trap(window, &client);
                        problems += check_cleanup_dialog(window, &mut process, &client);
                        problems += check_history_dialog(window, &client);
                    } else {
                        eprintln!("window: the program exited during the UI Automation checks");
                        problems += 1;
                    }
                }
                Err(error) => {
                    eprintln!("uia: UI Automation could not attach to the main window: {error}");
                    problems += 1;
                }
            }
        } else {
            problems += 1;
        }
        if matches!(process.try_wait(), Ok(None)) {
            problems += check_idle_footprint(&mut process, window);
        } else {
            eprintln!("window: the program exited before the idle footprint check");
            problems += 1;
        }

        if unsafe { PostMessageW(window, 0x0010, 0, 0) } == 0 {
            eprintln!("window: the close request could not be posted");
            problems += 1;
        } else {
            match wait_for_exit(&mut process, Duration::from_secs(60)) {
                Some(status) if status.code() == Some(0) => {
                    println!("window: closed and exited with code 0");
                }
                Some(status) => {
                    let code = status.code().unwrap_or(-1);
                    eprintln!("window: the program exited with code {code} after being closed");
                    problems += 1;
                }
                None => {
                    eprintln!("window: the program did not exit after being closed");
                    problems += 1;
                }
            }
        }
        problems
    })();

    kill_tree(&mut process);
    result
}

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_LBUTTONDOWN: u32 = 0x0201;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const VK_CONTROL: u8 = 0x11;
const VK_RETURN: u8 = 0x0d;
const VK_TAB: u8 = 0x09;
const VK_ESCAPE: u8 = 0x1b;
const VK_K: u8 = 0x4b;
const NAV_PAGES: [(&str, &str); 14] = [
    ("nav-overview", "Overview"),
    ("nav-cpu", "CPU"),
    ("nav-memory", "Memory"),
    ("nav-gpu", "GPU & devices"),
    ("nav-npu", "NPU"),
    ("nav-storage", "Storage"),
    ("nav-battery", "Battery"),
    ("nav-network", "Network"),
    ("nav-usage", "Usage history"),
    ("nav-cleanup", "Cleanup"),
    ("nav-schedule", "Schedule"),
    ("nav-activity", "Activity"),
    ("nav-settings", "Settings"),
    ("nav-about", "About"),
];
const IDLE_MAX_PRIVATE_GROWTH: i64 = 16 * 1024 * 1024;
const IDLE_MAX_COMMIT_GROWTH: i64 = 16 * 1024 * 1024;
const IDLE_MAX_HANDLE_GROWTH: i64 = 64;
const IDLE_MAX_THREAD_GROWTH: i64 = 8;
const IDLE_MAX_CPU_MS: u64 = 1500;
const WM_APP_PROBE_STATS: u32 = WM_APP + 21;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

struct ComProbeGuard {
    uninitialize: bool,
}

impl ComProbeGuard {
    fn initialize() -> Option<Self> {
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let code = result.0;
        if code >= 0 {
            Some(Self { uninitialize: true })
        } else if code == RPC_E_CHANGED_MODE {
            Some(Self {
                uninitialize: false,
            })
        } else {
            eprintln!("uia: COM could not be initialized (0x{:08X})", code as u32);
            None
        }
    }
}

impl Drop for ComProbeGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

struct UiaClient {
    _automation: IUIAutomation,
    root: IUIAutomationElement,
    condition: IUIAutomationCondition,
}

impl UiaClient {
    fn attach(window: isize) -> windows::core::Result<Self> {
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None::<&IUnknown>, CLSCTX_INPROC_SERVER)? };
        let handle = HWND(window as *mut std::ffi::c_void);
        let root = unsafe { automation.ElementFromHandle(handle)? };
        let condition = unsafe { automation.CreateTrueCondition()? };
        Ok(Self {
            _automation: automation,
            root,
            condition,
        })
    }

    fn find_all(&self) -> Vec<(String, IUIAutomationElement)> {
        static FIND_ALL_ERROR: AtomicBool = AtomicBool::new(false);
        static LENGTH_ERROR: AtomicBool = AtomicBool::new(false);
        static ELEMENT_ERROR: AtomicBool = AtomicBool::new(false);
        static ID_ERROR: AtomicBool = AtomicBool::new(false);
        let mut found: Vec<(String, IUIAutomationElement)> = Vec::new();
        let array = match unsafe { self.root.FindAll(TreeScope_Descendants, &self.condition) } {
            Ok(array) => array,
            Err(error) => {
                if !FIND_ALL_ERROR.swap(true, Ordering::Relaxed) {
                    eprintln!("uia: FindAll failed: {error}");
                }
                return found;
            }
        };
        let length = match unsafe { array.Length() } {
            Ok(length) => length,
            Err(error) => {
                if !LENGTH_ERROR.swap(true, Ordering::Relaxed) {
                    eprintln!("uia: element array length failed: {error}");
                }
                return found;
            }
        };
        for index in 0..length {
            let element = match unsafe { array.GetElement(index) } {
                Ok(element) => element,
                Err(error) => {
                    if !ELEMENT_ERROR.swap(true, Ordering::Relaxed) {
                        eprintln!("uia: element {index} could not be read: {error}");
                    }
                    continue;
                }
            };
            let id = match unsafe { element.CurrentAutomationId() } {
                Ok(id) => bstr_text(&id),
                Err(error) => {
                    if !ID_ERROR.swap(true, Ordering::Relaxed) {
                        eprintln!("uia: automation id for element {index} failed: {error}");
                    }
                    continue;
                }
            };
            found.push((id, element));
        }
        found
    }

    fn find(&self, wanted: &str) -> Option<IUIAutomationElement> {
        self.find_all()
            .into_iter()
            .find(|(id, _)| id == wanted)
            .map(|(_, element)| element)
    }
}

fn bstr_text(value: &BSTR) -> String {
    String::from_utf16_lossy(value)
}

fn element_name(element: &IUIAutomationElement) -> Option<String> {
    unsafe { element.CurrentName() }
        .ok()
        .map(|value| bstr_text(&value))
}

fn element_is_enabled(element: &IUIAutomationElement) -> Option<bool> {
    unsafe { element.CurrentIsEnabled() }
        .ok()
        .map(|value| value.as_bool())
}

fn element_control_type(element: &IUIAutomationElement) -> Option<i32> {
    unsafe { element.CurrentControlType() }
        .ok()
        .map(|value| value.0)
}

fn element_bounds(element: &IUIAutomationElement) -> Option<RECT> {
    unsafe { element.CurrentBoundingRectangle() }.ok()
}

fn element_class_name(element: &IUIAutomationElement) -> Option<String> {
    unsafe { element.CurrentClassName() }
        .ok()
        .map(|value| bstr_text(&value))
}

fn element_has_keyboard_focus(element: &IUIAutomationElement) -> bool {
    unsafe { element.CurrentHasKeyboardFocus() }
        .map(|value| value.as_bool())
        .unwrap_or(false)
}

fn element_is_keyboard_focusable(element: &IUIAutomationElement) -> bool {
    unsafe { element.CurrentIsKeyboardFocusable() }
        .map(|value| value.as_bool())
        .unwrap_or(false)
}

fn focused_id(client: &UiaClient) -> Option<String> {
    client
        .find_all()
        .into_iter()
        .find(|(_, element)| element_has_keyboard_focus(element))
        .map(|(id, _)| id)
}

fn wait_for_focused_id(client: &UiaClient, expected: &str, timeout: Duration) -> Option<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let current = focused_id(client);
        if current.as_deref() == Some(expected) || Instant::now() >= deadline {
            return current;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn wait_for_focus_not(client: &UiaClient, previous: &str, timeout: Duration) -> Option<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let current = focused_id(client);
        if current.as_deref() != Some(previous) || Instant::now() >= deadline {
            return current;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn post_key(window: isize, key: u8) -> bool {
    unsafe {
        PostMessageW(window, WM_KEYDOWN, key as usize, 0) != 0
            && PostMessageW(window, WM_KEYUP, key as usize, 0) != 0
    }
}

fn invoke_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationInvokePattern> {
    let unknown = unsafe { element.GetCurrentPattern(UIA_InvokePatternId) }.ok()?;
    unknown.cast::<IUIAutomationInvokePattern>().ok()
}

fn toggle_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationTogglePattern> {
    let unknown = unsafe { element.GetCurrentPattern(UIA_TogglePatternId) }.ok()?;
    unknown.cast::<IUIAutomationTogglePattern>().ok()
}

fn post_click(window: isize, x: i32, y: i32) -> bool {
    let lparam = ((y as isize & 0xFFFF) << 16) | (x as isize & 0xFFFF);
    unsafe { PostMessageW(window, WM_LBUTTONDOWN, 0x0001, lparam) != 0 }
}

fn invoke_element(window: isize, element: &IUIAutomationElement) -> bool {
    let Some(pattern) = invoke_pattern(element) else {
        return false;
    };
    if unsafe { pattern.Invoke() }.is_err() {
        return false;
    }
    let _ = unsafe { PostMessageW(window, 0, 0, 0) };
    true
}

fn invoke_by_id(window: isize, client: &UiaClient, id: &str) -> bool {
    match client.find(id) {
        Some(element) => invoke_element(window, &element),
        None => false,
    }
}

fn wait_for_id(client: &UiaClient, id: &str, timeout: Duration) -> Option<IUIAutomationElement> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(element) = client.find(id) {
            return Some(element);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_for_absent(client: &UiaClient, id: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if client.find(id).is_none() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn page_name(client: &UiaClient) -> Option<String> {
    client
        .find("page")
        .and_then(|element| element_name(&element))
}

fn wait_for_page_name(client: &UiaClient, expected: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if page_name(client).as_deref() == Some(expected) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn rects_overlap(first: &RECT, second: &RECT) -> bool {
    let left = first.left.max(second.left);
    let top = first.top.max(second.top);
    let right = first.right.min(second.right);
    let bottom = first.bottom.min(second.bottom);
    right > left && bottom > top
}

fn ensure_clean_overview(window: isize, client: &UiaClient) -> bool {
    if client.find("dialog").is_some() {
        let _ = post_escape(window);
        let _ = wait_for_absent(client, "dialog", Duration::from_secs(2));
    }
    if client.find("search-input").is_some() || client.find("search-overlay").is_some() {
        if invoke_by_id(window, client, "search-close") {
            let _ = wait_for_absent(client, "search-input", Duration::from_secs(1));
        }
        if client.find("search-input").is_some() || client.find("search-overlay").is_some() {
            let _ = post_escape(window);
            let _ = wait_for_absent(client, "search-overlay", Duration::from_secs(2));
        }
    }
    if page_name(client).as_deref() != Some("Overview") {
        if !invoke_by_id(window, client, "nav-overview") {
            return false;
        }
        if !wait_for_page_name(client, "Overview", Duration::from_secs(3)) {
            return false;
        }
    }
    client.find("dialog").is_none()
        && client.find("search-input").is_none()
        && client.find("search-overlay").is_none()
        && page_name(client).as_deref() == Some("Overview")
}

fn check_uia_exposure(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    let mut window_rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut window_rect) } == 0 {
        eprintln!("uia: the main window screen rectangle could not be read");
        problems += 1;
    }
    let root_name = unsafe { client.root.CurrentName() }
        .map(|value| bstr_text(&value))
        .unwrap_or_else(|error| format!("<{error}>"));
    let root_class = unsafe { client.root.CurrentClassName() }
        .map(|value| bstr_text(&value))
        .unwrap_or_else(|error| format!("<{error}>"));
    let all = client.find_all();
    let ids: Vec<&str> = all.iter().take(12).map(|(id, _)| id.as_str()).collect();
    println!(
        "uia: root name={root_name:?} class={root_class:?}; {} descendants, first {ids:?}",
        all.len()
    );
    let by_id: BTreeMap<String, IUIAutomationElement> = all.into_iter().collect();
    let nav_start = problems;
    for (id, expected_name) in NAV_PAGES {
        let Some(element) = by_id.get(id) else {
            eprintln!("uia: missing navigation entry {id}");
            problems += 1;
            continue;
        };
        let name = element_name(element).unwrap_or_default();
        if name.is_empty() {
            eprintln!("uia: {id} has an empty accessible name");
            problems += 1;
        } else if name != expected_name {
            eprintln!("uia: {id} is named {name:?}, expected {expected_name:?}");
            problems += 1;
        }
        if !element_is_enabled(element).unwrap_or(false) {
            eprintln!("uia: {id} is not enabled");
            problems += 1;
        }
        match element_bounds(element) {
            Some(bounds)
                if bounds.right > bounds.left
                    && bounds.bottom > bounds.top
                    && rects_overlap(&bounds, &window_rect) => {}
            Some(_) => {
                eprintln!("uia: {id} has empty bounds or lies outside the main window");
                problems += 1;
            }
            None => {
                eprintln!("uia: {id} does not report a bounding rectangle");
                problems += 1;
            }
        }
        if invoke_pattern(element).is_none() {
            eprintln!("uia: {id} does not expose the Invoke pattern");
            problems += 1;
        }
    }
    if problems == nav_start {
        println!(
            "uia: {} navigation entries are named, enabled, on screen and expose Invoke",
            NAV_PAGES.len()
        );
    }
    let mut topbar_ok = false;
    match by_id.get("topbar-search") {
        Some(element) => {
            let name = element_name(element).unwrap_or_default();
            let enabled = element_is_enabled(element).unwrap_or(false);
            let invokes = invoke_pattern(element).is_some();
            if enabled && invokes && name == "Search" {
                topbar_ok = true;
            }
            if !enabled || !invokes {
                eprintln!("uia: topbar-search is not an enabled Search button with Invoke");
                problems += 1;
            } else if name != "Search" {
                eprintln!("uia: topbar-search is named {name:?}, expected Search");
                problems += 1;
            }
        }
        None => {
            eprintln!("uia: missing topbar-search button");
            problems += 1;
        }
    }
    if topbar_ok {
        println!("uia: topbar-search is named Search and exposes Invoke");
    }
    let mut page_ok = false;
    match by_id.get("page") {
        Some(element) => {
            let name = element_name(element).unwrap_or_default();
            if name == "Overview" {
                page_ok = true;
            } else {
                eprintln!("uia: the page pane reports {name:?}, expected Overview");
                problems += 1;
            }
        }
        None => {
            eprintln!("uia: missing page pane element");
            problems += 1;
        }
    }
    if page_ok {
        println!("uia: page pane reports the startup page Overview");
    }
    problems
}

fn check_uia_actions(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    const NAV_STEPS: [(&str, &str); 3] = [
        ("nav-cpu", "CPU"),
        ("nav-settings", "Settings"),
        ("nav-overview", "Overview"),
    ];
    for (id, expected) in NAV_STEPS {
        if !invoke_by_id(window, client, id) {
            eprintln!("uia: could not invoke {id}");
            problems += 1;
            continue;
        }
        if wait_for_page_name(client, expected, Duration::from_secs(3)) {
            println!("uia: invoked {id}; page now reports {expected}");
        } else {
            eprintln!("uia: invoking {id} did not make the page report {expected}");
            problems += 1;
        }
    }
    if !invoke_by_id(window, client, "topbar-search") {
        eprintln!("uia: could not invoke topbar-search");
        problems += 1;
    } else if let Some(input) = wait_for_id(client, "search-input", Duration::from_secs(3)) {
        let name = element_name(&input).unwrap_or_default();
        let control_type = unsafe { input.CurrentControlType() }.ok();
        if name == "Search" && control_type.map(|value| value.0) == Some(UIA_EditControlTypeId.0) {
            println!("uia: search opened with search-input as an Edit named Search");
        } else {
            eprintln!(
                "uia: search-input must be an Edit named Search (got {name:?}, {control_type:?})"
            );
            problems += 1;
        }
        if !invoke_by_id(window, client, "search-close") {
            eprintln!("uia: could not invoke search-close");
            problems += 1;
        } else if wait_for_absent(client, "search-input", Duration::from_secs(3))
            && wait_for_absent(client, "search-overlay", Duration::from_secs(3))
        {
            println!("uia: search-close dismissed the search overlay");
        } else {
            eprintln!("uia: the search overlay did not disappear after search-close");
            problems += 1;
        }
    } else {
        eprintln!("uia: search-input did not appear after invoking topbar-search");
        problems += 1;
        let _ = invoke_by_id(window, client, "search-close");
    }
    if !ensure_clean_overview(window, client) {
        eprintln!("uia: could not restore a clean Overview page");
        problems += 1;
    }
    problems
}

fn bounds_inside(inner: &RECT, outer: &RECT, margin: i32) -> bool {
    inner.left >= outer.left - margin
        && inner.top >= outer.top - margin
        && inner.right <= outer.right + margin
        && inner.bottom <= outer.bottom + margin
}

fn check_uia_page(window: isize, client: &UiaClient, expected_page: &str) -> u32 {
    let mut problems = 0u32;
    let mut window_rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut window_rect) } == 0 {
        eprintln!("uia: the main window screen rectangle could not be read");
        return 1;
    }
    let all = client.find_all();
    if all.is_empty() {
        eprintln!("uia: {expected_page} exposes no descendants");
        return 1;
    }
    match all.iter().find(|(id, _)| id == "page") {
        Some((_, element)) if element_name(element).as_deref() == Some(expected_page) => {}
        Some((_, element)) => {
            eprintln!(
                "uia: {expected_page} page pane reports {:?}",
                element_name(element)
            );
            problems += 1;
        }
        None => {
            eprintln!("uia: {expected_page} is missing the page pane");
            problems += 1;
        }
    }
    let mut controls = 0u32;
    let mut role_counts: BTreeMap<String, u32> = BTreeMap::new();
    for (id, element) in &all {
        if id.is_empty() {
            // The standard window frame exposes unnamed title-bar children
            // alongside the provider's own nodes; only provider nodes carry ids.
            continue;
        }
        let role = element_class_name(element).unwrap_or_default();
        let name = element_name(element).unwrap_or_default();
        if role != "pane" && name.is_empty() {
            eprintln!("uia: {expected_page} element {id} ({role}) has an empty name");
            problems += 1;
        }
        match element_bounds(element) {
            Some(bounds)
                if bounds.right > bounds.left
                    && bounds.bottom > bounds.top
                    && bounds_inside(&bounds, &window_rect, 4) => {}
            Some(_) => {
                eprintln!(
                    "uia: {expected_page} element {id} has empty bounds or lies outside the window"
                );
                problems += 1;
            }
            None => {
                eprintln!("uia: {expected_page} element {id} has no bounding rectangle");
                problems += 1;
            }
        }
        let expected_type = match role.as_str() {
            "button" => Some(UIA_ButtonControlTypeId.0),
            "slider" => Some(UIA_SliderControlTypeId.0),
            "edit" => Some(UIA_EditControlTypeId.0),
            _ => None,
        };
        if let Some(expected_type) = expected_type {
            controls += 1;
            *role_counts.entry(role.clone()).or_insert(0) += 1;
            let actual_type = element_control_type(element);
            if actual_type != Some(expected_type) {
                eprintln!(
                    "uia: {expected_page} {id} ({role}) control type {actual_type:?} != {expected_type}"
                );
                problems += 1;
            }
            if !element_is_enabled(element).unwrap_or(false) {
                eprintln!("uia: {expected_page} control {id} is not enabled");
                problems += 1;
            }
            if invoke_pattern(element).is_none() {
                eprintln!("uia: {expected_page} control {id} does not expose Invoke");
                problems += 1;
            }
            if !element_is_keyboard_focusable(element) {
                eprintln!("uia: {expected_page} control {id} is not keyboard focusable");
                problems += 1;
            }
        } else if role == "toggle" || role == "checkbox" {
            controls += 1;
            *role_counts.entry(role.clone()).or_insert(0) += 1;
            if toggle_pattern(element).is_none() {
                eprintln!("uia: {expected_page} {role} {id} does not expose Toggle");
                problems += 1;
            }
            if !element_is_keyboard_focusable(element) {
                eprintln!("uia: {expected_page} {role} {id} is not keyboard focusable");
                problems += 1;
            }
        }
    }
    if controls == 0 {
        eprintln!("uia: {expected_page} exposes no interactive controls");
        problems += 1;
    }
    if problems == 0 {
        let roles: Vec<String> = role_counts
            .iter()
            .map(|(role, count)| format!("{role}={count}"))
            .collect();
        println!(
            "uia: {expected_page} has {} nodes, {controls} controls ({}) with bounds",
            all.len(),
            roles.join(", ")
        );
    }
    problems
}

fn check_uia_pages(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    for (id, expected) in NAV_PAGES {
        if !invoke_by_id(window, client, id) {
            eprintln!("uia: could not invoke {id} for the page audit");
            problems += 1;
            continue;
        }
        if !wait_for_page_name(client, expected, Duration::from_secs(3)) {
            eprintln!("uia: {id} did not make the page report {expected}");
            problems += 1;
            continue;
        }
        if matches!(expected, "Network" | "Usage history" | "About") {
            continue;
        }
        problems += check_uia_page(window, client, expected);
    }
    if !ensure_clean_overview(window, client) {
        eprintln!("uia: could not restore Overview after the page audit");
        problems += 1;
    }
    problems
}

fn check_keyboard_focus_order(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    if !focus_window(window) {
        eprintln!("keyboard: focus failed; focus order was not walked");
        return 1;
    }
    let _ = ensure_clean_overview(window, client);
    let mut seen: Vec<String> = Vec::new();
    let mut last = focused_id(client);
    for _ in 0..48 {
        if !post_key(window, VK_TAB) {
            eprintln!("keyboard: Tab could not be posted while walking focus order");
            problems += 1;
            break;
        }
        let next = match &last {
            Some(previous) => wait_for_focus_not(client, previous, Duration::from_secs(1)),
            None => wait_for_focused_id(client, "", Duration::from_millis(120)),
        };
        match next {
            Some(id) => {
                if !seen.contains(&id) {
                    seen.push(id.clone());
                }
                last = Some(id);
            }
            None => {
                eprintln!("keyboard: no focused control after Tab");
                problems += 1;
                break;
            }
        }
    }
    let mut expected = vec![
        "sidebar-brand".to_string(),
        "topbar-search".to_string(),
        "page-overview-range".to_string(),
        "page-overview-presentation".to_string(),
    ];
    expected.extend(NAV_PAGES.iter().map(|(id, _)| (*id).to_string()));
    let missing: Vec<&str> = expected
        .iter()
        .filter(|id| !seen.contains(id))
        .map(|id| id.as_str())
        .collect();
    if missing.is_empty() {
        println!(
            "keyboard: Tab walked {} focusable controls across shell, pages and chart controls",
            seen.len()
        );
    } else {
        eprintln!("keyboard: focus order missed {missing:?}; saw {seen:?}");
        problems += 1;
    }
    let mut activated = false;
    for _ in 0..seen.len().max(20) {
        match focused_id(client).as_deref() {
            Some("nav-cpu") => {
                if post_key(window, VK_RETURN)
                    && wait_for_page_name(client, "CPU", Duration::from_secs(3))
                {
                    println!("keyboard: Enter activated nav-cpu and the page reports CPU");
                    activated = true;
                }
                break;
            }
            Some(_) => {
                if !post_key(window, VK_TAB) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            None => break,
        }
    }
    if !activated {
        eprintln!("keyboard: Tab and Enter could not activate nav-cpu");
        problems += 1;
    }
    if !ensure_clean_overview(window, client) {
        eprintln!("keyboard: could not return to Overview after the focus order check");
        problems += 1;
    }
    problems
}

fn check_dialog_controls(
    window: isize,
    client: &UiaClient,
    expected_title: &str,
    confirm_label: &str,
) -> u32 {
    let mut problems = 0u32;
    let mut window_rect = RECT::default();
    if unsafe { GetWindowRect(window, &mut window_rect) } == 0 {
        eprintln!("uia: the main window screen rectangle could not be read");
        return 1;
    }
    let Some(dialog) = wait_for_id(client, "dialog", Duration::from_secs(2)) else {
        eprintln!("uia: dialog {expected_title:?} is missing");
        return 1;
    };
    let name = element_name(&dialog).unwrap_or_default();
    if name != expected_title {
        eprintln!("uia: dialog is named {name:?}, expected {expected_title:?}");
        problems += 1;
    }
    if element_class_name(&dialog).as_deref() != Some("dialog") {
        eprintln!(
            "uia: dialog {expected_title:?} reports role {:?}, expected dialog",
            element_class_name(&dialog)
        );
        problems += 1;
    }
    match element_bounds(&dialog) {
        Some(bounds)
            if bounds.right > bounds.left
                && bounds.bottom > bounds.top
                && bounds_inside(&bounds, &window_rect, 4) => {}
        _ => {
            eprintln!("uia: dialog {expected_title:?} has missing or out-of-window bounds");
            problems += 1;
        }
    }
    for (id, expected_name) in [
        ("dialog-confirm", confirm_label),
        ("dialog-cancel", "Cancel"),
        ("dialog-close", "Close"),
    ] {
        let Some(button) = wait_for_id(client, id, Duration::from_secs(1)) else {
            eprintln!("uia: dialog {expected_title:?} is missing {id}");
            problems += 1;
            continue;
        };
        let button_name = element_name(&button).unwrap_or_default();
        if button_name != expected_name {
            eprintln!(
                "uia: {id} in {expected_title:?} is named {button_name:?}, expected {expected_name:?}"
            );
            problems += 1;
        }
        if element_class_name(&button).as_deref() != Some("button") {
            eprintln!(
                "uia: {id} in {expected_title:?} reports role {:?}, expected button",
                element_class_name(&button)
            );
            problems += 1;
        }
        if !element_is_enabled(&button).unwrap_or(false)
            || !element_is_keyboard_focusable(&button)
            || invoke_pattern(&button).is_none()
        {
            eprintln!("uia: {id} in {expected_title:?} is not an enabled focusable Invoke button");
            problems += 1;
        }
        match element_bounds(&button) {
            Some(bounds)
                if bounds.right > bounds.left
                    && bounds.bottom > bounds.top
                    && bounds_inside(&bounds, &window_rect, 4) => {}
            _ => {
                eprintln!("uia: {id} in {expected_title:?} has missing or out-of-window bounds");
                problems += 1;
            }
        }
    }
    problems
}

fn check_modal_focus_trap(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    if !ensure_clean_overview(window, client) {
        eprintln!("keyboard: could not reach Overview before the dialog focus test");
        return 1;
    }
    if !focus_window(window) {
        eprintln!("keyboard: focus failed; the dialog focus test was not run");
        return 1;
    }
    let before = match focused_id(client) {
        Some(id) => id,
        None => {
            let _ = post_key(window, VK_TAB);
            match wait_for_focused_id(client, "sidebar-brand", Duration::from_millis(300)) {
                Some(id) => id,
                None => {
                    eprintln!("keyboard: no control held focus before the dialog opened");
                    return 1;
                }
            }
        }
    };
    send_ctrl_key(VK_RETURN);
    if wait_for_id(client, "dialog", Duration::from_secs(3)).is_none() {
        eprintln!("keyboard: Ctrl+Enter did not open the cleanup confirmation");
        return 1;
    }
    let dialog_name = client
        .find("dialog")
        .and_then(|element| element_name(&element))
        .unwrap_or_default();
    if dialog_name != "Start cleanup?" {
        eprintln!("keyboard: Ctrl+Enter opened {dialog_name:?}, expected Start cleanup?");
        problems += 1;
    }
    let first = wait_for_focused_id(client, "dialog-confirm", Duration::from_secs(2));
    if first.as_deref() != Some("dialog-confirm") {
        eprintln!(
            "keyboard: the dialog opened with {:?} focused instead of dialog-confirm",
            first
        );
        problems += 1;
    }
    let mut current = first.unwrap_or_default();
    for expected in ["dialog-cancel", "dialog-close", "dialog-confirm"] {
        if !post_key(window, VK_TAB) {
            eprintln!("keyboard: Tab could not be posted inside the dialog");
            problems += 1;
            break;
        }
        let next = wait_for_focus_not(client, &current, Duration::from_secs(1));
        if next.as_deref() != Some(expected) {
            eprintln!("keyboard: dialog Tab moved focus to {next:?}, expected {expected}");
            problems += 1;
        }
        current = next.unwrap_or_default();
    }
    if !post_escape(window) || !wait_for_absent(client, "dialog", Duration::from_secs(3)) {
        eprintln!("keyboard: Escape did not close the cleanup confirmation");
        problems += 1;
    }
    let restored = wait_for_focused_id(client, &before, Duration::from_secs(2));
    if restored.as_deref() != Some(before.as_str()) {
        eprintln!("keyboard: closing the dialog restored {restored:?}, expected {before:?}");
        problems += 1;
    }
    if problems == 0 {
        println!("keyboard: dialog trapped Tab and restored {before} on Escape");
    }
    let _ = ensure_clean_overview(window, client);
    problems
}

struct HeldKey(u8);

impl Drop for HeldKey {
    fn drop(&mut self) {
        unsafe {
            keybd_event(self.0, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

fn focus_window(window: isize) -> bool {
    unsafe {
        if GetForegroundWindow() == window {
            return true;
        }
        let current_thread = GetCurrentThreadId();
        let target_thread = GetWindowThreadProcessId(window, std::ptr::null_mut());
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground != 0 {
            GetWindowThreadProcessId(foreground, std::ptr::null_mut())
        } else {
            0
        };
        let foreground_attached = foreground_thread != 0
            && foreground_thread != current_thread
            && AttachThreadInput(current_thread, foreground_thread, 1) != 0;
        let _ = SetForegroundWindow(window);
        if foreground_attached {
            let _ = AttachThreadInput(current_thread, foreground_thread, 0);
        }
        let target_attached = target_thread != 0
            && target_thread != current_thread
            && AttachThreadInput(current_thread, target_thread, 1) != 0;
        if target_attached {
            let _ = SetFocus(window);
            let _ = AttachThreadInput(current_thread, target_thread, 0);
        }
        GetForegroundWindow() == window
    }
}

fn send_ctrl_key(vk: u8) {
    unsafe {
        keybd_event(VK_CONTROL, 0, 0, 0);
        let held = HeldKey(VK_CONTROL);
        std::thread::sleep(Duration::from_millis(80));
        keybd_event(vk, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(40));
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        drop(held);
    }
}

fn post_escape(window: isize) -> bool {
    unsafe {
        PostMessageW(window, WM_KEYDOWN, VK_ESCAPE as usize, 0) != 0
            && PostMessageW(window, WM_KEYUP, VK_ESCAPE as usize, 0) != 0
    }
}

fn search_result_names(client: &UiaClient) -> Vec<String> {
    client
        .find_all()
        .into_iter()
        .filter(|(id, _)| id.starts_with("search-result-"))
        .filter_map(|(_, element)| element_name(&element))
        .collect()
}

fn check_keyboard(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    if !focus_window(window) {
        eprintln!("keyboard: focus failed; Ctrl+K was not sent");
        return 1;
    }
    send_ctrl_key(VK_K);
    let input = match wait_for_id(client, "search-input", Duration::from_secs(3)) {
        Some(input) => input,
        None => {
            eprintln!("keyboard: Ctrl+K did not open search");
            let _ = ensure_clean_overview(window, client);
            return 1;
        }
    };
    if element_name(&input).as_deref() != Some("Search") {
        eprintln!("keyboard: search-input is not named Search after Ctrl+K");
        problems += 1;
    }
    let initial = {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let count = search_result_names(client).len();
            if count > 0 || Instant::now() >= deadline {
                break count;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    for character in "cpu".chars() {
        if unsafe { PostMessageW(window, WM_CHAR, character as u32 as usize, 0) } == 0 {
            eprintln!("keyboard: WM_CHAR for {character:?} could not be posted");
            problems += 1;
        }
    }
    let (filtered, final_count, cpu_result) = {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let names = search_result_names(client);
            let final_count = names.len();
            let cpu_result = names.iter().any(|name| name.to_lowercase().contains("cpu"));
            let filtered = final_count > 0 && cpu_result && (initial == 0 || final_count < initial);
            if filtered || Instant::now() >= deadline {
                break (filtered, final_count, cpu_result);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    if filtered {
        println!("keyboard: Ctrl+K and WM_CHAR 'cpu' filtered results {initial} -> {final_count}");
    } else {
        eprintln!("keyboard: cpu filter failed: in={initial} out={final_count} cpu={cpu_result}");
        problems += 1;
    }
    send_ctrl_key(VK_RETURN);
    std::thread::sleep(Duration::from_millis(250));
    if client.find("dialog").is_some() {
        eprintln!("keyboard: Ctrl+Enter opened a dialog while typing in search");
        problems += 1;
        let _ = post_escape(window);
        let _ = wait_for_absent(client, "dialog", Duration::from_secs(2));
    } else {
        println!("keyboard: Ctrl+Enter did not fire while typing in search");
    }
    send_ctrl_key(VK_K);
    std::thread::sleep(Duration::from_millis(250));
    if client.find("search-input").is_some() && client.find("dialog").is_none() {
        println!("keyboard: Ctrl+K left the open search overlay in place while typing");
    } else {
        eprintln!("keyboard: search overlay did not stay open after Ctrl+K while typing");
        problems += 1;
    }
    if !post_escape(window) {
        eprintln!("keyboard: Escape could not be posted");
        problems += 1;
    } else if wait_for_absent(client, "search-input", Duration::from_secs(3))
        && wait_for_absent(client, "search-overlay", Duration::from_secs(3))
    {
        println!("keyboard: Escape closed the search overlay");
    } else {
        eprintln!("keyboard: Escape did not close the search overlay");
        problems += 1;
    }
    if unsafe { PostMessageW(window, WM_CHAR, b'/' as usize, 0) } == 0 {
        eprintln!("keyboard: WM_CHAR '/' could not be posted");
        problems += 1;
    } else if wait_for_id(client, "search-input", Duration::from_secs(2)).is_some() {
        println!("keyboard: / opened the search overlay while not typing");
        if unsafe { PostMessageW(window, WM_CHAR, b'/' as usize, 0) } == 0 {
            eprintln!("keyboard: WM_CHAR '/' in search could not be posted");
            problems += 1;
        }
        std::thread::sleep(Duration::from_millis(150));
        if client.find("search-input").is_some() && client.find("dialog").is_none() {
            println!("keyboard: / typed inside search stays in the search overlay");
        } else {
            eprintln!("keyboard: search did not stay open after typing / inside it");
            problems += 1;
        }
        if !post_escape(window) {
            eprintln!("keyboard: Escape could not close the / search overlay");
            problems += 1;
        } else if wait_for_absent(client, "search-input", Duration::from_secs(3))
            && wait_for_absent(client, "search-overlay", Duration::from_secs(3))
        {
            println!("keyboard: Escape closed the / search overlay");
        } else {
            eprintln!("keyboard: Escape did not close the / search overlay");
            problems += 1;
        }
    } else {
        eprintln!("keyboard: / did not open search while not typing");
        problems += 1;
    }
    send_ctrl_key(VK_K);
    if wait_for_id(client, "search-input", Duration::from_secs(2)).is_none() {
        eprintln!("keyboard: search did not open for the outside-click check");
        problems += 1;
    } else if !post_click(window, 4, 4) {
        eprintln!("keyboard: the outside click could not be posted for search");
        problems += 1;
    } else if wait_for_absent(client, "search-input", Duration::from_secs(3))
        && wait_for_absent(client, "search-overlay", Duration::from_secs(3))
    {
        println!("keyboard: clicking outside the palette closed search");
    } else {
        eprintln!("keyboard: clicking outside the palette did not close search");
        problems += 1;
        let _ = post_escape(window);
        let _ = wait_for_absent(client, "search-overlay", Duration::from_secs(2));
    }
    if !ensure_clean_overview(window, client) {
        eprintln!("keyboard: could not return to a clean Overview page");
        problems += 1;
    }
    problems
}

fn trigger_and_cancel_cleanup(
    window: isize,
    process: &mut std::process::Child,
    client: &UiaClient,
) -> u32 {
    let mut problems = 0u32;
    let Some(start) = wait_for_id(client, "cleanup-start", Duration::from_secs(3)) else {
        eprintln!("uia: cleanup-start control did not appear");
        return 1;
    };
    let name = element_name(&start).unwrap_or_default();
    if name != "Start cleanup" || !element_is_enabled(&start).unwrap_or(false) {
        eprintln!("uia: cleanup-start is not an enabled Start cleanup control (name {name:?})");
        return 1;
    }
    if !invoke_element(window, &start) {
        eprintln!("uia: cleanup-start could not be invoked");
        return 1;
    }
    if wait_for_id(client, "dialog", Duration::from_secs(3)).is_none() {
        eprintln!("uia: the cleanup confirmation dialog did not appear");
        return 1;
    }
    problems += check_dialog_controls(window, client, "Start cleanup?", "Clean");
    if !post_escape(window) {
        eprintln!("uia: Escape could not be posted to cancel the dialog");
        problems += 1;
    } else if wait_for_absent(client, "dialog", Duration::from_secs(3))
        && wait_for_absent(client, "dialog-confirm", Duration::from_secs(1))
    {
        println!("uia: Escape cancelled the cleanup confirmation dialog");
    } else {
        eprintln!("uia: the cleanup confirmation dialog did not close on Escape");
        problems += 1;
    }
    match process.try_wait() {
        Ok(None) => {
            if wait_for_page_name(client, "Cleanup", Duration::from_secs(2)) {
                println!("uia: process is alive and the page still reports Cleanup");
            } else {
                eprintln!("uia: the page did not remain on Cleanup after cancelling");
                problems += 1;
            }
        }
        Ok(Some(status)) => {
            eprintln!(
                "uia: the process exited with code {} after the dialog was cancelled",
                status.code().unwrap_or(-1)
            );
            problems += 1;
        }
        Err(_) => {
            eprintln!("uia: the process state could not be read after cancelling");
            problems += 1;
        }
    }
    problems
}

fn check_cleanup_dialog(
    window: isize,
    process: &mut std::process::Child,
    client: &UiaClient,
) -> u32 {
    let mut problems = 0u32;
    if !invoke_by_id(window, client, "nav-cleanup") {
        eprintln!("uia: could not invoke nav-cleanup");
        problems += 1;
    } else if wait_for_page_name(client, "Cleanup", Duration::from_secs(3)) {
        println!("uia: invoked nav-cleanup; page now reports Cleanup");
        problems += trigger_and_cancel_cleanup(window, process, client);
        problems += check_cleanup_outside_click(window, client);
    } else {
        eprintln!("uia: invoking nav-cleanup did not make the page report Cleanup");
        problems += 1;
    }
    if ensure_clean_overview(window, client) {
        println!("uia: returned to Overview after the dialog check");
    } else {
        eprintln!("uia: could not return to Overview after the dialog check");
        problems += 1;
    }
    problems
}

fn check_cleanup_outside_click(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    let Some(start) = wait_for_id(client, "cleanup-start", Duration::from_secs(2)) else {
        eprintln!("uia: cleanup-start is missing for the outside-click dialog check");
        return 1;
    };
    if !invoke_element(window, &start) {
        eprintln!("uia: cleanup-start could not be invoked for the outside-click check");
        return 1;
    }
    if wait_for_id(client, "dialog", Duration::from_secs(3)).is_none() {
        eprintln!("uia: the cleanup confirmation did not open for the outside-click check");
        return 1;
    }
    if !post_click(window, 4, 4) {
        eprintln!("uia: the outside click could not be posted");
        problems += 1;
    } else if wait_for_absent(client, "dialog", Duration::from_secs(3)) {
        println!("uia: clicking outside the dialog dismissed the cleanup confirmation");
    } else {
        eprintln!("uia: clicking outside the dialog did not dismiss it");
        problems += 1;
        let _ = post_escape(window);
        let _ = wait_for_absent(client, "dialog", Duration::from_secs(2));
    }
    match wait_for_focused_id(client, "cleanup-start", Duration::from_secs(2)) {
        Some(current) if current == "cleanup-start" => {
            println!("uia: outside click restored focus to cleanup-start");
        }
        other => {
            eprintln!("uia: outside click restored focus to {other:?}, expected cleanup-start");
            problems += 1;
        }
    }
    problems
}

fn check_history_dialog(window: isize, client: &UiaClient) -> u32 {
    let mut problems = 0u32;
    if !ensure_clean_overview(window, client) {
        eprintln!("uia: could not reach Overview before the history dialog check");
        return 1;
    }
    if !focus_window(window) {
        eprintln!("uia: focus failed; the history dialog check was not run");
        return 1;
    }
    send_ctrl_key(VK_K);
    if wait_for_id(client, "search-input", Duration::from_secs(3)).is_none() {
        eprintln!("uia: search did not open for the history dialog check");
        let _ = ensure_clean_overview(window, client);
        return 1;
    }
    for character in "rollups".chars() {
        if unsafe { PostMessageW(window, WM_CHAR, character as u32 as usize, 0) } == 0 {
            eprintln!("uia: WM_CHAR for {character:?} could not be posted");
            problems += 1;
        }
    }
    let mut filtered = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let names = search_result_names(client);
        if names.len() == 1 && names[0].contains("Clear history") {
            filtered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    if !filtered {
        eprintln!("uia: search did not narrow to Clear history");
        problems += 1;
    }
    if !post_key(window, VK_RETURN) {
        eprintln!("uia: Return could not be posted to select Clear history");
        let _ = ensure_clean_overview(window, client);
        return problems + 1;
    }
    if wait_for_id(client, "dialog", Duration::from_secs(3)).is_none() {
        eprintln!("uia: the clear history confirmation did not appear");
        let _ = ensure_clean_overview(window, client);
        return problems + 1;
    }
    problems += check_dialog_controls(window, client, "Clear metric history?", "Clear");
    if !post_escape(window) || !wait_for_absent(client, "dialog", Duration::from_secs(3)) {
        eprintln!("uia: Escape did not cancel the clear history dialog");
        problems += 1;
    } else {
        println!("uia: Escape cancelled the clear metric history dialog");
    }
    if !ensure_clean_overview(window, client) {
        eprintln!("uia: could not return to Overview after the history dialog check");
        problems += 1;
    }
    problems
}

struct ChildIdleSample {
    working_set_bytes: usize,
    private_bytes: usize,
    commit_bytes: usize,
    handles: u32,
    threads: u32,
    cpu_ms: u64,
}

fn child_process_handle(process: &std::process::Child) -> HANDLE {
    use std::os::windows::io::AsRawHandle;
    HANDLE(process.as_raw_handle())
}

fn child_memory_counters(process: &std::process::Child) -> Option<(usize, usize, usize)> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let result = unsafe {
        GetProcessMemoryInfo(
            child_process_handle(process),
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX
                as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS,
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    if result.is_ok() {
        Some((
            counters.WorkingSetSize,
            counters.PrivateUsage,
            counters.PagefileUsage,
        ))
    } else {
        None
    }
}

fn child_handle_count(process: &std::process::Child) -> Option<u32> {
    let mut count = 0u32;
    let result = unsafe { GetProcessHandleCount(child_process_handle(process), &mut count) };
    if result.is_ok() {
        Some(count)
    } else {
        None
    }
}

fn process_thread_count(pid: u32) -> Option<u32> {
    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            Ok(snapshot) => snapshot,
            Err(_) => return None,
        };
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut count = 0u32;
        if Thread32First(snapshot, &mut entry).is_ok() {
            loop {
                if entry.th32OwnerProcessID == pid {
                    count += 1;
                }
                if Thread32Next(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        Some(count)
    }
}

fn filetime_milliseconds(value: &FILETIME) -> u64 {
    let ticks = ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64;
    ticks / 10_000
}

fn child_cpu_ms(process: &std::process::Child) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let result = unsafe {
        GetProcessTimes(
            child_process_handle(process),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if result.is_err() {
        return None;
    }
    Some(filetime_milliseconds(&kernel).saturating_add(filetime_milliseconds(&user)))
}

fn sample_child_idle(process: &std::process::Child) -> Option<ChildIdleSample> {
    let (working_set_bytes, private_bytes, commit_bytes) = child_memory_counters(process)?;
    Some(ChildIdleSample {
        working_set_bytes,
        private_bytes,
        commit_bytes,
        handles: child_handle_count(process)?,
        threads: process_thread_count(process.id())?,
        cpu_ms: child_cpu_ms(process)?,
    })
}

fn child_exit_description(process: &mut std::process::Child) -> Option<String> {
    match process.try_wait() {
        Ok(None) => None,
        Ok(Some(status)) => Some(format!("code {}", status.code().unwrap_or(-1))),
        Err(error) => Some(format!("state error {error}")),
    }
}

struct IdleProbeCounters {
    paints: usize,
    telemetry_paints: usize,
    animation_paints: usize,
    timer_on: bool,
    settled: bool,
    value_tween_on: bool,
}

fn window_probe_stat(window: isize, selector: usize) -> Option<usize> {
    let mut answer = 0usize;
    let answered = unsafe {
        SendMessageTimeoutW(
            window,
            WM_APP_PROBE_STATS,
            selector,
            0,
            0x0001 | 0x0002,
            5000,
            &mut answer,
        )
    };
    if answered == 0 {
        None
    } else {
        Some(answer)
    }
}

fn read_idle_probe_counters(window: isize) -> Option<IdleProbeCounters> {
    let paints = window_probe_stat(window, 0)?;
    let telemetry_paints = window_probe_stat(window, 1)?;
    let animation_paints = window_probe_stat(window, 2)?;
    let state = window_probe_stat(window, 3)?;
    Some(IdleProbeCounters {
        paints,
        telemetry_paints,
        animation_paints,
        timer_on: state & 1 != 0,
        settled: state & 2 != 0,
        value_tween_on: state & 4 != 0,
    })
}

fn wait_idle_moment(window: isize) -> Option<IdleProbeCounters> {
    let mut counters = read_idle_probe_counters(window)?;
    for _ in 0..60 {
        if !counters.timer_on && !counters.value_tween_on && counters.settled {
            return Some(counters);
        }
        std::thread::sleep(Duration::from_millis(10));
        counters = read_idle_probe_counters(window)?;
    }
    Some(counters)
}

fn check_idle_footprint(process: &mut std::process::Child, window: isize) -> u32 {
    std::thread::sleep(Duration::from_millis(1500));
    if let Some(exit) = child_exit_description(process) {
        eprintln!("window: program stopped before the idle sample ({exit})");
        return 1;
    }
    let Some(before_probe) = wait_idle_moment(window) else {
        eprintln!("window: the idle paint counters could not be sampled");
        return 1;
    };
    let Some(before) = sample_child_idle(process) else {
        eprintln!("window: the idle footprint baseline could not be sampled");
        return 1;
    };
    std::thread::sleep(Duration::from_millis(2000));
    if let Some(exit) = child_exit_description(process) {
        eprintln!("window: program stopped during the idle sample ({exit})");
        return 1;
    }
    let Some(after_probe) = wait_idle_moment(window) else {
        eprintln!("window: the idle paint counters could not be sampled after settling");
        return 1;
    };
    let Some(after) = sample_child_idle(process) else {
        eprintln!("window: the idle footprint could not be sampled after settling");
        return 1;
    };
    let cpu_delta = after.cpu_ms.saturating_sub(before.cpu_ms);
    let paint_delta = after_probe.paints.saturating_sub(before_probe.paints);
    let telemetry_delta = after_probe
        .telemetry_paints
        .saturating_sub(before_probe.telemetry_paints);
    let animation_delta = after_probe
        .animation_paints
        .saturating_sub(before_probe.animation_paints);
    let non_telemetry_delta = paint_delta.saturating_sub(telemetry_delta);
    println!("window: idle pid={}", process.id());
    println!(
        "window: idle baseline working_set={} private_bytes={} commit_bytes={}",
        before.working_set_bytes, before.private_bytes, before.commit_bytes
    );
    println!(
        "window: idle baseline handles={} threads={} cpu_ms={}",
        before.handles, before.threads, before.cpu_ms
    );
    println!(
        "window: idle settled working_set={} private_bytes={} commit_bytes={}",
        after.working_set_bytes, after.private_bytes, after.commit_bytes
    );
    println!(
        "window: idle settled handles={} threads={} cpu_ms={}",
        after.handles, after.threads, after.cpu_ms
    );
    println!(
        "window: idle runner_limits max_private_growth={} max_commit_growth={}",
        IDLE_MAX_PRIVATE_GROWTH, IDLE_MAX_COMMIT_GROWTH
    );
    println!(
        "window: idle runner_limits max_handle_growth={} max_thread_growth={}",
        IDLE_MAX_HANDLE_GROWTH, IDLE_MAX_THREAD_GROWTH
    );
    println!(
        "window: idle runner_limits max_cpu_ms={} (runner numbers, not a laptop baseline)",
        IDLE_MAX_CPU_MS
    );
    println!(
        "window: idle paints baseline total={} telemetry={} animation={} timer_on={} settled={} value_tween_on={}",
        before_probe.paints,
        before_probe.telemetry_paints,
        before_probe.animation_paints,
        before_probe.timer_on,
        before_probe.settled,
        before_probe.value_tween_on
    );
    println!(
        "window: idle paints settled total={} telemetry={} animation={} timer_on={} settled={} value_tween_on={}",
        after_probe.paints,
        after_probe.telemetry_paints,
        after_probe.animation_paints,
        after_probe.timer_on,
        after_probe.settled,
        after_probe.value_tween_on
    );
    println!(
        "window: idle repaint_delta total={paint_delta} telemetry={telemetry_delta} animation={animation_delta} non_telemetry={non_telemetry_delta}"
    );
    println!(
        "window: idle private_bytes={} handles={} threads={} cpu_ms={}",
        after.private_bytes, after.handles, after.threads, cpu_delta
    );
    let mut problems = 0u32;
    let private_growth = after.private_bytes as i64 - before.private_bytes as i64;
    let commit_growth = after.commit_bytes as i64 - before.commit_bytes as i64;
    let handle_growth = after.handles as i64 - before.handles as i64;
    let thread_growth = after.threads as i64 - before.threads as i64;
    if private_growth > IDLE_MAX_PRIVATE_GROWTH {
        eprintln!(
            "window: idle private bytes grew by {private_growth} > {IDLE_MAX_PRIVATE_GROWTH}"
        );
        problems += 1;
    }
    if commit_growth > IDLE_MAX_COMMIT_GROWTH {
        eprintln!("window: idle commit bytes grew by {commit_growth} > {IDLE_MAX_COMMIT_GROWTH}");
        problems += 1;
    }
    if handle_growth > IDLE_MAX_HANDLE_GROWTH {
        eprintln!("window: idle handles grew by {handle_growth} > {IDLE_MAX_HANDLE_GROWTH}");
        problems += 1;
    }
    if thread_growth > IDLE_MAX_THREAD_GROWTH {
        eprintln!("window: idle threads grew by {thread_growth} > {IDLE_MAX_THREAD_GROWTH}");
        problems += 1;
    }
    if cpu_delta > IDLE_MAX_CPU_MS {
        eprintln!("window: idle CPU time grew by {cpu_delta} ms > {IDLE_MAX_CPU_MS} ms");
        problems += 1;
    }
    if after_probe.timer_on {
        eprintln!("window: idle motion timer was still active after settling");
        problems += 1;
    }
    if !after_probe.settled {
        eprintln!("window: idle motion channels were still unsettled after settling");
        problems += 1;
    }
    if after_probe.value_tween_on {
        eprintln!("window: live value tween was still active after settling");
        problems += 1;
    }
    if animation_delta > 0 {
        eprintln!("window: idle animation repaints grew by {animation_delta} after settling");
        problems += 1;
    }
    if non_telemetry_delta > 0 {
        eprintln!("window: idle non-telemetry paints grew by {non_telemetry_delta} after settling");
        problems += 1;
    }
    problems
}

fn check_diagnostic_ui(executable: &str) -> u8 {
    if !std::path::Path::new(executable).exists() {
        eprintln!("diagnostic-ui: no executable at {executable}");
        return 2;
    }

    println!("diagnostic-ui: starting {executable}");
    let directory = std::path::Path::new(executable)
        .parent()
        .map(|path| path.to_path_buf());
    let mut process = match spawn_program(executable, &[], directory.as_deref()) {
        Ok(process) => process,
        Err(error) => {
            eprintln!(
                "diagnostic-ui: the program could not be started: {error}. This check needs a desktop and an elevated account."
            );
            return 1;
        }
    };
    let pid = process.id();

    let result = (|| -> u8 {
        let title = wide("Norlith Cleaner Diagnostic");
        let main_class = wide("NorlithCleanerDiagnosticMainWindow");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut window = 0isize;

        loop {
            if let Ok(Some(status)) = process.try_wait() {
                eprintln!(
                    "diagnostic-ui: the program exited before showing a diagnostic window, with code {}",
                    status.code().unwrap_or(-1)
                );
                return 1;
            }
            let candidate = unsafe { FindWindowW(main_class.as_ptr(), title.as_ptr()) };
            if candidate != 0 && unsafe { IsWindowVisible(candidate) } != 0 {
                let mut owner = 0u32;
                unsafe { GetWindowThreadProcessId(candidate, &mut owner) };
                if owner == pid {
                    window = candidate;
                    break;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        if window == 0 {
            eprintln!("diagnostic-ui: no visible diagnostic window appeared within 10 s");
            return 1;
        }

        let mut owner = 0u32;
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        if owner != pid {
            eprintln!(
                "diagnostic-ui: the diagnostic window is owned by pid {owner}, not the launched pid {pid}"
            );
            return 1;
        }

        let mut answer = 0usize;
        let answered =
            unsafe { SendMessageTimeoutW(window, 0, 0, 0, 0x0001 | 0x0002, 5000, &mut answer) };
        if answered == 0 {
            eprintln!("diagnostic-ui: the diagnostic window is visible but does not answer");
            return 1;
        }
        println!("diagnostic-ui: the diagnostic window appeared, is visible and answers");

        let rail_class = wide("NorlithCleanerDiagnosticRailWindow");
        let rail_deadline = Instant::now() + Duration::from_secs(10);
        let mut rail = 0isize;
        loop {
            if let Ok(Some(status)) = process.try_wait() {
                eprintln!(
                    "diagnostic-ui: the program exited before showing the hidden diagnostic rail window, with code {}",
                    status.code().unwrap_or(-1)
                );
                return 1;
            }
            let candidate = unsafe { FindWindowW(rail_class.as_ptr(), std::ptr::null()) };
            if candidate != 0 {
                let mut owner = 0u32;
                unsafe { GetWindowThreadProcessId(candidate, &mut owner) };
                if owner != pid {
                    eprintln!(
                        "diagnostic-ui: the diagnostic rail window is owned by pid {owner}, not the launched pid {pid}"
                    );
                    return 1;
                }
                rail = candidate;
                break;
            }
            if Instant::now() >= rail_deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if rail == 0 {
            eprintln!(
                "diagnostic-ui: the hidden diagnostic rail window did not appear within 10 s"
            );
            return 1;
        }
        if unsafe { IsWindowVisible(rail) } != 0 {
            eprintln!(
                "diagnostic-ui: the diagnostic rail started visible before the edge was touched"
            );
            return 1;
        }
        println!("diagnostic-ui: the rail window exists and starts hidden");

        if unsafe { PostMessageW(window, 0x0010, 0, 0) } == 0 {
            eprintln!("diagnostic-ui: the close request could not be posted");
            return 1;
        }

        let Some(status) = wait_for_exit(&mut process, Duration::from_secs(10)) else {
            eprintln!("diagnostic-ui: the program did not exit within 10 s after being closed");
            return 1;
        };
        let code = status.code().unwrap_or(-1);
        if code != 0 {
            eprintln!("diagnostic-ui: the program exited with code {code} after being closed");
            return 1;
        }
        println!("live diagnostic window check passed: pid {pid}");
        0
    })();

    if result != 0 {
        terminate_child(&mut process);
    }
    result
}

/* ── Diagnostic runtime isolation ─────────────────────────────────────────── */

// The live diagnostic check proves the main window and the hidden rail exist and
// answer. This check starts the same executable with its per-user folders redirected
// into a fresh scratch folder and checks what is true at sampled points while it is
// live: the launched process owns both windows, no child process of the launched pid
// was sampled before the triggers, after both triggers while it was still running or
// after exit, the process stays alive and its main window still answers after the tray
// Activated and Clean commands are posted, the tray Exit command closes it with code 0,
// and nothing
// is added, removed or rewritten under the redirected profile folders or under the
// runner's real settings folder. The scratch folder is removed again on every exit.
//
// Whether the tray Clean command refused cleanup is not observed here; the diagnostic
// shell's refusals are covered by the capability tests in crates/app/src/diagnostic.rs
// and by the feature boundary. The seeded sentinel proves only that the diagnostic
// neither wrote to nor removed the seeded file; that it does not read the file follows
// from the in-memory store tests and the feature boundary, not from this check.

/// Tray commands the shared host handles (crates/app/src/tray.rs), posted to the
/// main window the way the tray window posts them.
const WM_APP_TRAY_ACTIVATED: u32 = WM_APP + 10;
const WM_APP_TRAY_CLEAN: u32 = WM_APP + 11;
const WM_APP_TRAY_EXIT: u32 = WM_APP + 12;

const DIAGNOSTIC_MAIN_CLASS: &str = "NorlithCleanerDiagnosticMainWindow";
const DIAGNOSTIC_MAIN_TITLE: &str = "Norlith Cleaner Diagnostic";
const DIAGNOSTIC_RAIL_CLASS: &str = "NorlithCleanerDiagnosticRailWindow";
const DIAGNOSTIC_SENTINEL: &[u8] =
    b"{\"sentinel\":\"norlith-diagnostic-isolation\",\"write\":\"never\"}\n";

/// Reads every folder and file under one root into a map of relative path to bytes.
/// Folders are recorded with a trailing slash so a new empty folder is reported too,
/// and an existing root records itself as `"./"` so an absent root and an existing
/// empty root compare as different.
fn snapshot_tree(root: &std::path::Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut entries = BTreeMap::new();
    let exists = root
        .try_exists()
        .map_err(|error| format!("{} could not be checked: {error}", root.display()))?;
    if !exists {
        return Ok(entries);
    }
    entries.insert("./".to_string(), Vec::new());
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let listing = std::fs::read_dir(&folder)
            .map_err(|error| format!("{} could not be listed: {error}", folder.display()))?;
        for item in listing {
            let item =
                item.map_err(|error| format!("{} could not be listed: {error}", folder.display()))?;
            let path = item.path();
            let kind = item
                .file_type()
                .map_err(|error| format!("{} could not be inspected: {error}", path.display()))?;
            let relative = path
                .strip_prefix(root)
                .map_err(|error| format!("{} escaped its root: {error}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            if kind.is_dir() {
                entries.insert(format!("{relative}/"), Vec::new());
                pending.push(path);
            } else if kind.is_file() {
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("{} could not be read: {error}", path.display()))?;
                entries.insert(relative, bytes);
            } else {
                entries.insert(relative, b"<not a regular file>".to_vec());
            }
        }
    }
    Ok(entries)
}

/// Lists the entries that were added, removed or changed between two snapshots.
fn compare_snapshots(
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
) -> Vec<String> {
    let mut changes = Vec::new();
    for (path, bytes) in after {
        match before.get(path) {
            None => changes.push(format!("new {path}")),
            Some(earlier) if earlier != bytes => changes.push(format!("changed {path}")),
            Some(_) => {}
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            changes.push(format!("removed {path}"));
        }
    }
    changes
}

fn snapshot_profiles(
    roots: &[(&str, &std::path::Path)],
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut combined = BTreeMap::new();
    for &(label, root) in roots {
        for (path, bytes) in snapshot_tree(root)? {
            let key = if path == "./" {
                format!("{label}/")
            } else {
                format!("{label}/{path}")
            };
            combined.insert(key, bytes);
        }
    }
    Ok(combined)
}

/// Launches the diagnostic with its per-user folders pointed at the scratch folder.
fn spawn_isolated(
    executable: &str,
    local_app_data: &std::path::Path,
    roaming_app_data: &std::path::Path,
    temporary: &std::path::Path,
    working_dir: Option<&std::path::Path>,
) -> std::io::Result<std::process::Child> {
    let mut command = Command::new(executable);
    command
        .env("LOCALAPPDATA", local_app_data)
        .env("APPDATA", roaming_app_data)
        .env("TEMP", temporary)
        .env("TMP", temporary);
    if let Some(directory) = working_dir {
        command.current_dir(directory);
    }
    command.spawn()
}

fn wait_for_owned_window(
    class: &[u16],
    title: Option<&[u16]>,
    pid: u32,
    process: &mut std::process::Child,
    deadline: Instant,
    require_visible: bool,
) -> Result<isize, String> {
    loop {
        if let Ok(Some(status)) = process.try_wait() {
            return Err(format!(
                "the program exited with code {} before the window appeared",
                status.code().unwrap_or(-1)
            ));
        }
        let title_pointer = match title {
            Some(value) => value.as_ptr(),
            None => std::ptr::null(),
        };
        let candidate = unsafe { FindWindowW(class.as_ptr(), title_pointer) };
        if candidate != 0 {
            let visible = unsafe { IsWindowVisible(candidate) } != 0;
            let mut owner = 0u32;
            unsafe { GetWindowThreadProcessId(candidate, &mut owner) };
            if owner == pid && (!require_visible || visible) {
                return Ok(candidate);
            }
        }
        if Instant::now() >= deadline {
            if require_visible {
                return Err("no owned visible window appeared before the deadline".to_string());
            }
            return Err("no owned window appeared before the deadline".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn window_answers(window: isize, timeout_ms: u32) -> bool {
    let mut answer = 0usize;
    let flags = 0x0001 | 0x0002;
    unsafe { SendMessageTimeoutW(window, 0, 0, 0, flags, timeout_ms, &mut answer) != 0 }
}

fn post_command(window: isize, message: u32) -> bool {
    unsafe { PostMessageW(window, message, 0, 0) != 0 }
}

/// Stops with a reason if the diagnostic exited or stopped answering after a command.
fn check_alive(hwnd: isize, process: &mut std::process::Child, step: &str) -> Result<(), String> {
    match process.try_wait() {
        Ok(None) => {}
        Ok(Some(status)) => {
            return Err(format!(
                "the diagnostic exited with code {} after {step}",
                status.code().unwrap_or(-1)
            ));
        }
        Err(error) => {
            return Err(format!(
                "the diagnostic state could not be read after {step}: {error}"
            ));
        }
    }
    if !window_answers(hwnd, 5000) {
        return Err(format!(
            "the diagnostic main window stopped answering after {step}"
        ));
    }
    Ok(())
}

/// The process IDs whose parent is `parent`, read from one tool-help snapshot. The
/// check samples this at three points; it is not a continuous watch.
fn child_processes_of(parent: u32) -> Result<Vec<u32>, String> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|error| format!("the process list could not be read: {error}"))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut children = Vec::new();
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32ParentProcessID == parent && entry.th32ProcessID != parent {
                children.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        Ok(children)
    }
}

fn process_list(children: &[u32]) -> String {
    if children.is_empty() {
        return "none".to_string();
    }
    children
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<String>>()
        .join(",")
}

fn kill_process_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let text = pid.to_string();
    let _ = Command::new("taskkill.exe")
        .args(["/PID", text.as_str(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Exercises the snapshot comparator on a throwaway folder that never overlaps the
/// seeded sentinel's tree, and removes that folder once the comparison is taken; its
/// own error paths leave removal to the scratch cleanup.
fn comparator_fixture(folder: &std::path::Path) -> Result<Vec<String>, String> {
    let write = |name: &str, bytes: &[u8]| -> Result<(), String> {
        std::fs::write(folder.join(name), bytes)
            .map_err(|error| format!("fixture {name} could not be written: {error}"))
    };
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("fixture could not be created: {error}"))?;
    write("changed.txt", b"before")?;
    write("removed.txt", b"still here")?;
    let before = snapshot_tree(folder)?;
    write("changed.txt", b"after")?;
    write("new.txt", b"new")?;
    std::fs::remove_file(folder.join("removed.txt"))
        .map_err(|error| format!("fixture removed.txt could not be removed: {error}"))?;
    let after = snapshot_tree(folder)?;
    let changes = compare_snapshots(&before, &after);
    std::fs::remove_dir_all(folder)
        .map_err(|error| format!("fixture could not be removed: {error}"))?;
    if folder.try_exists().unwrap_or(true) {
        return Err(format!(
            "the fixture folder {} was left behind",
            folder.display()
        ));
    }
    Ok(changes)
}

/// Removes a scratch tree this check created, reporting the result without hiding a
/// failure that already happened.
fn remove_scratch(scratch: &std::path::Path) -> bool {
    match std::fs::remove_dir_all(scratch) {
        Ok(()) => {
            println!(
                "diagnostic-isolation: scratch removed {}",
                scratch.display()
            );
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            eprintln!(
                "diagnostic-isolation: scratch {} could not be removed: {error}",
                scratch.display()
            );
            false
        }
    }
}

fn check_diagnostic_isolation(executable: &str, scratch: &str) -> u8 {
    if !std::path::Path::new(executable).exists() {
        eprintln!("diagnostic-isolation: no executable at {executable}");
        return 2;
    }

    let scratch = std::path::Path::new(scratch);
    if scratch.try_exists().unwrap_or(true) {
        eprintln!(
            "diagnostic-isolation: the scratch folder {} already exists; refusing stale state",
            scratch.display()
        );
        return 2;
    }

    let local = scratch.join("localappdata");
    let roaming = scratch.join("appdata");
    let temporary = scratch.join("temp");
    let sentinel_folder = local.join("Norlith Cleaner");
    let sentinel_path = sentinel_folder.join("settings.json");
    for folder in [&local, &roaming, &temporary, &sentinel_folder] {
        if let Err(error) = std::fs::create_dir_all(folder) {
            eprintln!(
                "diagnostic-isolation: {} could not be created: {error}",
                folder.display()
            );
            let _ = remove_scratch(scratch);
            return 2;
        }
    }
    if let Err(error) = std::fs::write(&sentinel_path, DIAGNOSTIC_SENTINEL) {
        eprintln!("diagnostic-isolation: the sentinel could not be written: {error}");
        let _ = remove_scratch(scratch);
        return 2;
    }
    println!("diagnostic-isolation: scratch {}", scratch.display());
    println!(
        "diagnostic-isolation: sentinel seeded at {} bytes={}",
        sentinel_path.display(),
        DIAGNOSTIC_SENTINEL.len()
    );

    let profile_roots = [
        ("localappdata", local.as_path()),
        ("appdata", roaming.as_path()),
        ("temp", temporary.as_path()),
    ];
    let runner_folder = match std::env::var_os("LOCALAPPDATA") {
        Some(base) => std::path::PathBuf::from(base).join("Norlith Cleaner"),
        None => {
            eprintln!("diagnostic-isolation: LOCALAPPDATA is not set; cannot compare it");
            let _ = remove_scratch(scratch);
            return 2;
        }
    };
    let profile_before = match snapshot_profiles(&profile_roots) {
        Ok(before) => before,
        Err(error) => {
            eprintln!("diagnostic-isolation: the profile snapshot failed: {error}");
            let _ = remove_scratch(scratch);
            return 2;
        }
    };
    let runner_before = match snapshot_tree(&runner_folder) {
        Ok(before) => before,
        Err(error) => {
            eprintln!("diagnostic-isolation: the runner snapshot failed: {error}");
            let _ = remove_scratch(scratch);
            return 2;
        }
    };
    println!(
        "diagnostic-isolation: before launch profile-entries={} runner-settings-entries={} at {}",
        profile_before.len(),
        runner_before.len(),
        runner_folder.display()
    );

    let directory = std::path::Path::new(executable)
        .parent()
        .map(|path| path.to_path_buf());
    let mut process = match spawn_isolated(
        executable,
        &local,
        &roaming,
        &temporary,
        directory.as_deref(),
    ) {
        Ok(process) => process,
        Err(error) => {
            eprintln!(
                "diagnostic-isolation: the program could not be started: {error}. This check needs a desktop."
            );
            let _ = remove_scratch(scratch);
            return 1;
        }
    };
    let pid = process.id();
    println!(
        "diagnostic-isolation: launched {executable} pid={pid} with LOCALAPPDATA, APPDATA, TEMP and TMP redirected to {}",
        scratch.display()
    );

    let result = (|| -> Result<(), String> {
        let main_class = wide(DIAGNOSTIC_MAIN_CLASS);
        let main_title = wide(DIAGNOSTIC_MAIN_TITLE);
        let rail_class = wide(DIAGNOSTIC_RAIL_CLASS);

        let window_deadline = Instant::now() + Duration::from_secs(15);
        let window = match wait_for_owned_window(
            &main_class,
            Some(main_title.as_slice()),
            pid,
            &mut process,
            window_deadline,
            true,
        ) {
            Ok(window) => window,
            Err(reason) => return Err(format!("visible diagnostic main window: {reason}")),
        };
        if !window_answers(window, 5000) {
            return Err("the diagnostic main window does not answer".to_string());
        }
        println!(
            "diagnostic-isolation: main window class={DIAGNOSTIC_MAIN_CLASS} title=\"{DIAGNOSTIC_MAIN_TITLE}\" visible=yes owner={pid} answers=yes"
        );

        let rail_deadline = Instant::now() + Duration::from_secs(10);
        let rail =
            match wait_for_owned_window(&rail_class, None, pid, &mut process, rail_deadline, false)
            {
                Ok(rail) => rail,
                Err(reason) => return Err(format!("hidden diagnostic rail window: {reason}")),
            };
        if unsafe { IsWindowVisible(rail) } != 0 {
            return Err("the diagnostic rail window started visible".to_string());
        }
        println!(
            "diagnostic-isolation: rail window class={DIAGNOSTIC_RAIL_CLASS} hidden=yes owner={pid}"
        );

        let children = match child_processes_of(pid) {
            Ok(children) => children,
            Err(error) => return Err(error),
        };
        if !children.is_empty() {
            return Err(format!(
                "the diagnostic had child process(es) before any trigger: {}",
                process_list(&children)
            ));
        }
        println!("diagnostic-isolation: child-processes before-trigger=none");

        if !post_command(window, WM_APP_TRAY_ACTIVATED) {
            return Err("WM_APP_TRAY_ACTIVATED could not be posted".to_string());
        }
        std::thread::sleep(Duration::from_millis(250));
        if let Err(reason) = check_alive(window, &mut process, "the tray Activated command") {
            return Err(reason);
        }
        println!(
            "diagnostic-isolation: trigger tray-activated WM_APP+10 posted=yes alive=yes answers=yes"
        );

        if !post_command(window, WM_APP_TRAY_CLEAN) {
            return Err("WM_APP_TRAY_CLEAN could not be posted".to_string());
        }
        std::thread::sleep(Duration::from_millis(500));
        if let Err(reason) = check_alive(window, &mut process, "the tray Clean command") {
            return Err(reason);
        }
        println!(
            "diagnostic-isolation: trigger tray-clean WM_APP+11 posted=yes alive=yes answers=yes"
        );

        let children = match child_processes_of(pid) {
            Ok(children) => children,
            Err(error) => return Err(error),
        };
        if !children.is_empty() {
            return Err(format!(
                "the diagnostic had child process(es) while running: {}",
                process_list(&children)
            ));
        }
        println!("diagnostic-isolation: child-processes during-run=none");

        let exit_started = Instant::now();
        if !post_command(window, WM_APP_TRAY_EXIT) {
            return Err("WM_APP_TRAY_EXIT could not be posted".to_string());
        }
        println!("diagnostic-isolation: trigger tray-exit WM_APP+12 posted=yes");
        let Some(status) = wait_for_exit(&mut process, Duration::from_secs(10)) else {
            return Err("the diagnostic did not exit within 10 s of tray Exit".to_string());
        };
        let code = status.code().unwrap_or(-1);
        if code != 0 {
            return Err(format!(
                "the diagnostic exited with code {code} after tray Exit"
            ));
        }
        println!(
            "diagnostic-isolation: exit code=0 after={}ms",
            exit_started.elapsed().as_millis()
        );

        let gone_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let main_left = unsafe { FindWindowW(main_class.as_ptr(), main_title.as_ptr()) };
            let rail_left = unsafe { FindWindowW(rail_class.as_ptr(), std::ptr::null()) };
            if main_left == 0 && rail_left == 0 {
                break;
            }
            if Instant::now() >= gone_deadline {
                return Err(format!(
                    "a diagnostic window survived exit: main=0x{main_left:X} rail=0x{rail_left:X}"
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("diagnostic-isolation: windows-gone main=yes rail=yes");

        let child_deadline = Instant::now() + Duration::from_secs(5);
        let mut leftover = match child_processes_of(pid) {
            Ok(children) => children,
            Err(error) => return Err(format!("child check after exit: {error}")),
        };
        while !leftover.is_empty() && Instant::now() < child_deadline {
            std::thread::sleep(Duration::from_millis(100));
            leftover = match child_processes_of(pid) {
                Ok(children) => children,
                Err(error) => return Err(format!("child check after exit: {error}")),
            };
        }
        if !leftover.is_empty() {
            for child in &leftover {
                kill_process_tree(*child);
            }
            return Err(format!(
                "the diagnostic left child process(es) after exit: {}",
                process_list(&leftover)
            ));
        }
        println!("diagnostic-isolation: child-processes after-exit=none");

        let sentinel_after = match std::fs::read(&sentinel_path) {
            Ok(bytes) => bytes,
            Err(error) => return Err(format!("seeded sentinel could not be read: {error}")),
        };
        if sentinel_after != DIAGNOSTIC_SENTINEL {
            return Err("the seeded sentinel changed or was removed during the run".to_string());
        }
        println!(
            "diagnostic-isolation: sentinel unchanged=yes bytes={} path=localappdata/Norlith Cleaner/settings.json",
            sentinel_after.len()
        );

        let after = match snapshot_profiles(&profile_roots) {
            Ok(after) => after,
            Err(error) => return Err(format!("snapshot after run failed: {error}")),
        };
        let changes = compare_snapshots(&profile_before, &after);
        if !changes.is_empty() {
            for change in &changes {
                eprintln!("diagnostic-isolation: profile change: {change}");
            }
            return Err(format!(
                "the diagnostic changed {} entry/entries under the redirected profiles",
                changes.len()
            ));
        }
        println!(
            "diagnostic-isolation: profile snapshot entries before={} after={} changed=0 added=0 removed=0",
            profile_before.len(),
            after.len()
        );

        let runner_after = match snapshot_tree(&runner_folder) {
            Ok(after) => after,
            Err(error) => return Err(format!("runner settings snapshot failed: {error}")),
        };
        let runner_changes = compare_snapshots(&runner_before, &runner_after);
        if !runner_changes.is_empty() {
            for change in &runner_changes {
                eprintln!("diagnostic-isolation: runner settings change: {change}");
            }
            return Err(format!(
                "the runner settings folder {} changed during the run",
                runner_folder.display()
            ));
        }
        println!(
            "diagnostic-isolation: runner-settings-folder {} entries before={} after={} unchanged=yes",
            runner_folder.display(),
            runner_before.len(),
            runner_after.len()
        );

        let fixture = scratch.join("comparator-fixture");
        let fixture_changes = match comparator_fixture(&fixture) {
            Ok(changes) => changes,
            Err(error) => return Err(error),
        };
        let changed = fixture_changes
            .iter()
            .any(|line| line == "changed changed.txt");
        let added = fixture_changes.iter().any(|line| line == "new new.txt");
        let removed = fixture_changes
            .iter()
            .any(|line| line == "removed removed.txt");
        if !(changed && added && removed && fixture_changes.len() == 3) {
            return Err(format!(
                "the comparator missed a negative fixture change: {fixture_changes:?}"
            ));
        }
        println!(
            "diagnostic-isolation: negative-fixture changed=detected added=detected removed=detected fixture=scratch/comparator-fixture removed-before-return=yes"
        );

        let sentinel_final = match std::fs::read(&sentinel_path) {
            Ok(bytes) => bytes,
            Err(error) => return Err(format!("seeded sentinel is gone after fixture: {error}")),
        };
        if sentinel_final != DIAGNOSTIC_SENTINEL {
            return Err("the negative fixture altered the positive sentinel".to_string());
        }
        println!("diagnostic-isolation: sentinel unchanged-after-negative-fixture=yes");
        Ok(())
    })();

    match result {
        Ok(()) => {
            if !remove_scratch(scratch) {
                eprintln!("diagnostic-isolation: failed: the scratch folder could not be removed");
                return 1;
            }
            println!("diagnostic-isolation: ok pid {pid}");
            0
        }
        Err(reason) => {
            eprintln!("diagnostic-isolation: failed: {reason}");
            terminate_child(&mut process);
            let leftovers = child_processes_of(pid).unwrap_or_default();
            if !leftovers.is_empty() {
                for child in &leftovers {
                    kill_process_tree(*child);
                }
                eprintln!(
                    "diagnostic-isolation: killed leftover child process(es) {}",
                    process_list(&leftovers)
                );
            }
            let _ = remove_scratch(scratch);
            1
        }
    }
}

fn check_pages(executable: &str, folder: &str) -> u32 {
    println!("pages: rendering into {folder}");
    let path = std::path::Path::new(folder);
    if path.exists() {
        if let Err(error) = std::fs::remove_dir_all(path) {
            eprintln!("pages: the folder could not be cleared: {error}");
            return 1;
        }
    }
    if let Err(error) = std::fs::create_dir_all(path) {
        eprintln!("pages: the folder could not be created: {error}");
        return 1;
    }

    let directory = std::path::Path::new(executable)
        .parent()
        .map(|value| value.to_path_buf());
    let mut process =
        match spawn_program(executable, &["--self-check", folder], directory.as_deref()) {
            Ok(process) => process,
            Err(error) => {
                eprintln!("pages: the program could not be started: {error}");
                return 1;
            }
        };

    let result = (|| -> u32 {
        let Some(status) = wait_for_exit(&mut process, Duration::from_secs(180)) else {
            eprintln!("pages: the program did not finish rendering");
            return 1;
        };
        let mut problems = read_summary(path);
        let code = status.code().unwrap_or(-1);
        if code != 0 {
            eprintln!("pages: the render exited with code {code}");
            problems += 1;
        }
        problems
    })();

    kill_tree(&mut process);
    result
}

fn read_summary(folder: &std::path::Path) -> u32 {
    let summary_path = folder.join("summary.txt");
    let Ok(text) = std::fs::read_to_string(&summary_path) else {
        eprintln!("pages: no summary was written");
        return 1;
    };

    let mut problems = 0u32;
    let mut rendered: Vec<String> = Vec::new();
    let mut succeeded = false;
    let mut tray_reported = false;
    let mut tray_added = false;
    let mut tray_restart_reported = false;
    let mut tray_restart_ok = false;

    for line in text.lines() {
        println!("  {line}");
        if line.starts_with("result=ok") {
            succeeded = true;
            continue;
        }
        if line.starts_with("tray=") {
            tray_reported = true;
            tray_added = line.ends_with("added");
            continue;
        }
        if line.starts_with("tray-restart=") {
            tray_restart_reported = true;
            tray_restart_ok = line.ends_with("ok");
            continue;
        }
        if line.starts_with("problem=") {
            problems += 1;
            continue;
        }
        if !line.starts_with("page=") {
            continue;
        }

        let mut page_name: Option<String> = None;
        let mut width: Option<i64> = None;
        let mut height: Option<i64> = None;
        let mut colours: Option<i64> = None;
        for part in line.split(' ').filter(|part| !part.is_empty()) {
            if let Some(index) = part.find('=') {
                if index > 0 && index < part.len() - 1 {
                    let key = &part[..index];
                    let value = &part[index + 1..];
                    match key {
                        "page" => page_name = Some(value.to_string()),
                        "width" => width = value.parse::<i64>().ok(),
                        "height" => height = value.parse::<i64>().ok(),
                        "colours" => colours = value.parse::<i64>().ok(),
                        _ => {}
                    }
                }
            }
        }

        let Some(name) = page_name else {
            continue;
        };
        rendered.push(name.clone());
        if width.map_or(true, |value| value < 600)
            || height.map_or(true, |value| value < 400)
            || colours.map_or(true, |value| value < 8)
        {
            eprintln!("pages: {name} rendered too little to be a page");
            problems += 1;
        }
    }

    let standard_pages = [
        "overview", "cpu", "memory", "gpu", "npu", "storage", "battery", "network", "usage",
        "cleanup", "schedule", "activity", "settings", "about",
    ];
    let state_captures = [
        "overview-dark",
        "overview-amoled",
        "settings-dark",
        "overview-collapsed",
        "search-open",
        "search-filtered",
        "search-empty",
        "cleanup-preview",
        "settings-scrolled",
        "cpu-dark",
        "memory-dark",
        "gpu-dark",
        "npu-dark",
        "storage-dark",
        "battery-dark",
        "network-dark",
        "usage-dark",
        "cleanup-dark",
        "schedule-dark",
        "activity-dark",
        "about-dark",
        "cpu-amoled",
        "memory-amoled",
        "gpu-amoled",
        "npu-amoled",
        "storage-amoled",
        "battery-amoled",
        "network-amoled",
        "usage-amoled",
        "cleanup-amoled",
        "schedule-amoled",
        "activity-amoled",
        "settings-amoled",
        "about-amoled",
        "search-selected",
        "search-actions",
        "cleanup-idle",
        "cleanup-running",
        "cleanup-result",
        "settings-alerts",
        "settings-quiet",
        "settings-schedule",
        "settings-data",
        "settings-rail-preview",
        "settings-rail-preview-text-140",
        "settings-icons-lucide",
        "settings-icons-tabler",
        "settings-icons-classic",
        "settings-scales",
        "schedule-add-popup",
        "schedule-edit-popup",
        "usage-top-apps-line",
        "usage-metrics-percent",
        "usage-cleanup-runs-chart",
        "activity-cleanup-chart",
        "overview-wide",
        "overview-ui-scale-125",
        "export-dialog",
        "settings-top",
        "settings-middle",
        "settings-bottom",
        "overview-range-menu-open",
        "cpu-presentation-menu-open",
        "cpu-combo-editor",
        "cpu-combo-custom",
        "overview-chart-min",
        "overview-chart-expanded",
        "overview-inspecting",
        "cpu-bar-inspection",
        "overview-trends",
        "overview-live-6h",
        "settings-latency-dropdown",
    ];
    for expected in standard_pages.iter().chain(state_captures.iter()).copied() {
        if !rendered.iter().any(|name| name == expected) {
            eprintln!("pages: {expected} was not rendered");
            problems += 1;
        }
        let image = folder.join(format!("{expected}.png"));
        let size = std::fs::metadata(&image)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if size < 4096 {
            eprintln!("pages: {expected}.png is missing or empty");
            problems += 1;
        }
    }

    if !succeeded {
        eprintln!("pages: the render did not report success");
        problems += 1;
    }
    if !tray_reported {
        eprintln!("pages: the render did not report the notification-area icon");
        problems += 1;
    } else if !tray_added {
        eprintln!("pages: the notification-area icon was not created on the runner");
        problems += 1;
    }
    if !tray_restart_reported {
        eprintln!("pages: the render did not report the icon's restart recovery");
        problems += 1;
    } else if tray_added && !tray_restart_ok {
        eprintln!("pages: the icon did not come back after the Explorer-restart message");
        problems += 1;
    }
    if problems == 0 {
        println!("pages: every page rendered");
    }
    problems
}

fn check_page_write(executable: &str, folder: &str) -> u8 {
    if !std::path::Path::new(executable).exists() {
        eprintln!("page-write: no executable at {executable}");
        return 2;
    }

    let executable_path =
        std::path::absolute(executable).unwrap_or_else(|_| std::path::PathBuf::from(executable));
    let executable_text = executable_path.to_string_lossy().to_string();

    let settings_path = norlith_platform::settings_location::default_path();
    if settings_path.exists() {
        eprintln!(
            "page-write: a settings file is already there, and this check needs a machine without one because it deletes the file it creates: {}",
            settings_path.display()
        );
        return 2;
    }

    let Some(user) = norlith_platform::startup::current_user_name() else {
        eprintln!("page-write: the current account name could not be read");
        return 2;
    };
    let registration = WindowsAutoStartRegistration::new(executable_text, user, None);
    let label = format!("[{}] ", registration.task_name());

    match registration.get_state() {
        Ok(AutoStartState::NotRegistered) => {}
        Ok(_) => {
            eprintln!(
                "{label}a sign-in task is already registered, and this check needs a machine without one because it removes the task it creates"
            );
            return 2;
        }
        Err(error) => {
            eprintln!("{label}the sign-in task could not be read: {error}");
            return 2;
        }
    }

    let outcome = (|| -> u32 {
        if let Err(error) = registration.set_enabled(true) {
            eprintln!("{label}the sign-in task could not be registered: {error}");
            return 1;
        }
        if registration.get_state() != Ok(AutoStartState::Registered) {
            eprintln!("{label}the sign-in task was not registered, so the check cannot run");
            return 1;
        }
        if render_and_read(
            "with the task registered",
            executable,
            folder,
            &settings_path,
            true,
        ) != 0
        {
            return 1;
        }
        if let Err(error) = registration.set_enabled(false) {
            eprintln!("{label}the sign-in task could not be removed: {error}");
            return 1;
        }
        if registration.get_state() != Ok(AutoStartState::NotRegistered) {
            eprintln!("{label}the sign-in task is still there, so the second half cannot run");
            return 1;
        }
        render_and_read(
            "with the task removed",
            executable,
            folder,
            &settings_path,
            false,
        )
    })();

    let mut problems = 0u32;
    match registration.get_state() {
        Ok(AutoStartState::NotRegistered) => {}
        Ok(_) => {
            if let Err(error) = registration.set_enabled(false) {
                eprintln!("{label}the task could not be removed: {error}");
                problems += 1;
            }
        }
        Err(error) => {
            eprintln!("{label}the task could not be removed: {error}");
            problems += 1;
        }
    }

    let temporary = std::path::PathBuf::from(format!("{}.tmp", settings_path.display()));
    for path in [settings_path, temporary] {
        if path.exists() {
            if let Err(error) = std::fs::remove_file(&path) {
                eprintln!(
                    "page-write: {} could not be removed: {error}",
                    path.display()
                );
                problems += 1;
            }
        }
    }

    if problems == 0 && outcome == 0 {
        println!("page-write: ok");
        0
    } else {
        1
    }
}

fn render_and_read(
    context: &str,
    executable: &str,
    folder: &str,
    settings_path: &std::path::Path,
    expected: bool,
) -> u32 {
    let mut process = match spawn_program(executable, &["--self-check", folder], None) {
        Ok(process) => process,
        Err(error) => {
            eprintln!("page-write: {context}, the program could not be started: {error}");
            return 1;
        }
    };

    let exit_code = match wait_for_exit(&mut process, Duration::from_secs(180)) {
        Some(status) => status.code().unwrap_or(-1),
        None => {
            kill_tree(&mut process);
            -1
        }
    };
    kill_tree(&mut process);

    if exit_code != 0 {
        eprintln!(
            "page-write: {context}, the program exited with {exit_code} (0x{:08X})",
            exit_code as u32
        );
        return 1;
    }
    if !settings_path.exists() {
        eprintln!(
            "page-write: {context}, the program wrote no settings file at {}",
            settings_path.display()
        );
        return 1;
    }

    let contents = match std::fs::read_to_string(settings_path) {
        Ok(contents) => contents,
        Err(error) => {
            eprintln!("page-write: {context}, the settings file could not be read: {error}");
            return 1;
        }
    };
    let json: serde_json::Value = match serde_json::from_str(&contents) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("page-write: {context}, the settings file could not be read: {error}");
            return 1;
        }
    };
    let saved = json.as_object().and_then(|map| {
        map.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("runAtLogon"))
            .and_then(|(_, value)| value.as_bool())
    });
    let Some(value) = saved else {
        eprintln!("page-write: {context}, the settings file records no run at logon value");
        return 1;
    };
    println!(
        "page-write: {context}, the file says run at logon: {}",
        if value { "yes" } else { "no" }
    );
    if value == expected {
        return 0;
    }
    match std::fs::read_to_string(settings_path) {
        Ok(contents) => eprintln!(
            "page-write: {context}, the file should say {} and it holds: {contents}",
            if expected { "yes" } else { "no" }
        ),
        Err(error) => {
            eprintln!("page-write: {context}, and the file could not be read to show why: {error}")
        }
    }
    1
}

/* ── Standard-user desktop witness ─────────────────────────────────────────── */

// This check is launched by the parent as a fresh standard user. It proves only that
// this process can show a normal window, add and remove a notification-area icon
// through the real shell, and be closed from outside. It never starts the program,
// never touches its settings, cleanup or sign-in task, and never spawns a child.

const WITNESS_READY: &str = "witness-ready.txt";
const WITNESS_RESULTS: &str = "witness-results.txt";
const WITNESS_HOLD_SECONDS: u64 = 20;

static WITNESS_CLOSE: AtomicBool = AtomicBool::new(false);

struct Witness {
    lines: Vec<String>,
    failures: u32,
}

impl Witness {
    fn note(&mut self, name: &str, value: String) {
        self.lines.push(format!("{name}={value}"));
    }

    fn check(&mut self, name: &str, ok: bool, detail: &str) {
        if !ok {
            self.failures += 1;
        }
        let verdict = if ok { "ok" } else { "FAILED" };
        let line = if detail.is_empty() {
            format!("{name}={verdict}")
        } else {
            format!("{name}={verdict} {detail}")
        };
        println!("desktop-witness: {line}");
        if !ok {
            eprintln!("desktop-witness: {line}");
        }
        self.lines.push(line);
    }
}

/// Shows a normal window and adds its notification-area icon until the parent closes it.
fn check_desktop_witness(folder: &str) -> u8 {
    let folder = std::path::Path::new(folder);
    if let Err(error) = std::fs::create_dir_all(folder) {
        eprintln!("desktop-witness: the scratch folder could not be created: {error}");
        return 2;
    }
    let ready_path = folder.join(WITNESS_READY);
    let results_path = folder.join(WITNESS_RESULTS);
    if ready_path.try_exists().unwrap_or(true) || results_path.try_exists().unwrap_or(true) {
        eprintln!("desktop-witness: the scratch folder already holds a witness report");
        return 1;
    }

    let token = unique_token();
    let class_name = format!("NorlithProbeWitnessClass-{token}");
    let title_text = format!("Norlith probe witness {token}");
    let class = wide(&class_name);
    let title = wide(&title_text);

    let mut report = Witness {
        lines: Vec::new(),
        failures: 0,
    };
    report.note("pid", std::process::id().to_string());
    report.note("class", class_name);
    report.note("title", title_text);
    report.note("timeout-seconds", WITNESS_HOLD_SECONDS.to_string());

    WITNESS_CLOSE.store(false, Ordering::SeqCst);
    let mut window = HWND::default();
    let mut tray_added = false;

    match create_witness_window(&class, &title) {
        Ok(hwnd) => {
            window = hwnd;
            report.note("hwnd", format!("0x{:X}", hwnd.0 as usize));
            report.check("window-created", true, "");
            unsafe {
                let _ = ShowWindow(window, SW_SHOW);
            }
        }
        Err(error) => report.check("window-created", false, &error),
    }

    if !window.0.is_null() {
        match unsafe { LoadIconW(None, IDI_APPLICATION) } {
            Ok(icon) => {
                let tip = format!("Norlith probe witness {token}");
                let flags = NIF_ICON.0 | NIF_TIP.0;
                let data = witness_notify_data(window, icon, &tip, flags);
                tray_added = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
                report.check("tray-added", tray_added, &format!("tip={tip}"));
            }
            Err(error) => report.check(
                "tray-added",
                false,
                &format!("the application icon could not be loaded: {error}"),
            ),
        }
    }

    if !window.0.is_null() && tray_added {
        let mut ready = vec!["result=ready".to_string()];
        ready.extend(report.lines.iter().cloned());
        let ready_text = ready.join("\n") + "\n";
        match publish_report(&ready_path, &ready_text, &token) {
            Ok(()) => {
                report.check("ready-written", true, "");
                println!(
                    "desktop-witness: holding {WITNESS_HOLD_SECONDS} s; inspect from {}",
                    ready_path.display()
                );
                witness_pump(Duration::from_secs(WITNESS_HOLD_SECONDS));
                let closed = WITNESS_CLOSE.load(Ordering::SeqCst);
                report.note(
                    "closed-by",
                    if closed { "parent" } else { "timeout" }.to_string(),
                );
                if !closed {
                    report.check(
                        "closed-by-parent",
                        false,
                        "the parent did not request WM_CLOSE before the timeout",
                    );
                }
            }
            Err(error) => report.check(
                "ready-written",
                false,
                &format!("{} could not be written: {error}", ready_path.display()),
            ),
        }
    }

    if tray_added {
        let data = witness_notify_data(window, HICON::default(), "", 0);
        let removed = unsafe { Shell_NotifyIconW(NIM_DELETE, &data).as_bool() };
        report.check("tray-removed", removed, "");
    }

    if !window.0.is_null() {
        let destroyed = unsafe { DestroyWindow(window) }.is_ok();
        report.check("window-destroyed", destroyed, "");
        match unsafe { GetModuleHandleW(None) } {
            Ok(instance) => {
                let class_name = PCWSTR::from_raw(class.as_ptr());
                let handle = HINSTANCE(instance.0);
                let released = unsafe { UnregisterClassW(class_name, Some(handle)) }.is_ok();
                report.check("window-class-released", released, "");
            }
            Err(error) => report.check(
                "window-class-released",
                false,
                &format!("the module handle could not be read: {error}"),
            ),
        }
    }

    let ok = report.failures == 0;
    let mut results = vec![
        format!("result={}", if ok { "ok" } else { "failed" }),
        format!("failures={}", report.failures),
    ];
    results.extend(report.lines);
    let results_text = results.join("\n") + "\n";
    if let Err(error) = publish_report(&results_path, &results_text, &token) {
        eprintln!(
            "desktop-witness: {} could not be written: {error}",
            results_path.display()
        );
        return 1;
    }
    if ok {
        println!("desktop-witness: ok");
        0
    } else {
        eprintln!(
            "desktop-witness: failed with {} problem(s)",
            report.failures
        );
        1
    }
}

unsafe extern "system" fn witness_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLOSE {
        WITNESS_CLOSE.store(true, Ordering::SeqCst);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn create_witness_window(class: &[u16], title: &[u16]) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(None)
            .map_err(|error| format!("the module handle could not be read: {error}"))?;
        let cursor = LoadCursorW(None, IDC_ARROW)
            .map_err(|error| format!("the arrow cursor could not be loaded: {error}"))?;

        let description = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(witness_proc),
            hInstance: HINSTANCE(instance.0),
            hCursor: cursor,
            lpszClassName: PCWSTR::from_raw(class.as_ptr()),
            ..Default::default()
        };

        if RegisterClassExW(&description) == 0 {
            return Err("the witness window class could not be registered".to_string());
        }

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(class.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            style,
            120,
            120,
            640,
            400,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        ) {
            Ok(hwnd) => Ok(hwnd),
            Err(error) => {
                let _ = UnregisterClassW(
                    PCWSTR::from_raw(class.as_ptr()),
                    Some(HINSTANCE(instance.0)),
                );
                Err(format!("the witness window could not be created: {error}"))
            }
        }
    }
}

fn witness_notify_data(hwnd: HWND, icon: HICON, tip: &str, flags: u32) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = unsafe { GetCurrentProcessId() };
    data.uFlags = NOTIFY_ICON_DATA_FLAGS(flags);
    data.hIcon = icon;
    data.szTip.fill(0);
    for (index, unit) in tip.encode_utf16().take(127).enumerate() {
        data.szTip[index] = unit;
    }
    data
}

fn publish_report(path: &std::path::Path, contents: &str, token: &str) -> std::io::Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("witness");
    let temp = path.with_file_name(format!("{name}.tmp-{token}"));
    let result = std::fs::write(&temp, contents).and_then(|()| {
        if path.try_exists()? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "the report path already exists",
            ));
        }
        std::fs::rename(&temp, path)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn witness_pump(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    let mut message = MSG::default();
    while !WITNESS_CLOSE.load(Ordering::SeqCst) && Instant::now() < deadline {
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
