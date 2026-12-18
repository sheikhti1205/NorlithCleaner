//! Checks the parts of the program that a compiler cannot.
//!
//! Each check prints what it did and what it found, and the exit code is the verdict.
//! The harness runs on a disposable machine and undoes everything it does.

use std::alloc::{GlobalAlloc, Layout, System};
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
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    NOTIFY_ICON_DATA_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, LoadCursorW, LoadIconW,
    PeekMessageW, RegisterClassExW, ShowWindow, TranslateMessage, UnregisterClassW, HICON,
    IDC_ARROW, IDI_APPLICATION, MSG, PM_REMOVE, SW_SHOW, WINDOW_EX_STYLE, WM_CLOSE, WNDCLASSEXW,
    WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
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
            "usage: norlith-probe <auto-start|operations|soak|ui|page-write|diagnostic-desktop-witness|diagnostic-ui> [seconds or paths]"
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

        if unsafe { PostMessageW(window, 0x0010, 0, 0) } == 0 {
            eprintln!("window: the close request could not be posted");
            return 1;
        }

        let Some(status) = wait_for_exit(&mut process, Duration::from_secs(60)) else {
            eprintln!("window: the program did not exit after being closed");
            return 1;
        };
        let code = status.code().unwrap_or(-1);
        if code != 0 {
            eprintln!("window: the program exited with code {code} after being closed");
            return 1;
        }
        println!("window: closed and exited with code 0");
        0
    })();

    kill_tree(&mut process);
    result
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

    for expected in ["overview", "cleanup", "settings"] {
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
