//! Safe process-control primitives for the elevated app.
//!
//! The policy rules live in [`classify_process_action`] and are pure apart from
//! the final `Path::is_file` check. Stopping re-opens the process and checks its
//! creation time before termination so PID reuse cannot redirect the action.
//! Launching never spawns a child with the elevated token: it duplicates the
//! desktop shell's primary token and starts the executable with that token.
//!
//! Limits worth knowing:
//! * [`ProcessFacts`] carries no ancestor chain, so ancestry must be handled by
//!   the caller; only the app's own PID is refused here.
//! * `restart_process` does not restore command-line arguments, the original
//!   working directory or the original environment. It launches the same
//!   executable path with its parent directory as the working directory.
//! * If stopping succeeds and launching fails, the process stays stopped.
//! * A de-elevated launch needs the desktop shell's token. If the shell window
//!   is unavailable, launching fails explicitly instead of falling back to an
//!   elevated child.
//! * `CreateProcessWithTokenW` requires the caller to hold
//!   `SeImpersonatePrivilege` (normally present in the elevated admin token).
//!   A failure is returned as an error; there is no elevated fallback.

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_QUERY,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::{
    CreateProcessWithTokenW, GetCurrentProcessId, GetProcessInformation, GetProcessTimes,
    IsProcessCritical, OpenProcess, OpenProcessToken, ProcessProtectionLevelInfo,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, CREATE_NEW_PROCESS_GROUP,
    CREATE_UNICODE_ENVIRONMENT, LOGON_WITH_PROFILE, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_PROTECTION_LEVEL_INFORMATION, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    PROTECTION_LEVEL_NONE, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

/// The raw `PROCESS_PROTECTION_LEVEL` value Windows reports for an unprotected
/// process.
///
/// The Windows binding defines `PROTECTION_LEVEL_NONE` as `0xFFFF_FFFE` and
/// `PROTECTION_LEVEL_WINTCB_LIGHT` as `0`, so `0` is not an "unprotected"
/// marker. Only this exact value is accepted as unprotected.
pub const UNPROTECTED_PROTECTION_LEVEL: u32 = PROTECTION_LEVEL_NONE.0;

/// How long `stop_process` waits for a terminated process to signal exit.
const STOP_TIMEOUT_MS: u32 = 5_000;

/// Maximum characters in a process image path query buffer.
const IMAGE_PATH_BUFFER_LEN: usize = 32_768;

/// Maximum characters in the Windows directory query buffer.
const WINDOWS_DIRECTORY_BUFFER_LEN: usize = 32_768;

/// Process names that are never valid targets, compared case-insensitively.
const DENIED_PROCESS_NAMES: &[&str] = &[
    "system",
    "registry",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "svchost.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "securityhealthservice.exe",
    "securityhealthsystray.exe",
    "senseir.exe",
    "sensecncproxy.exe",
    "smartscreen.exe",
];

/// The action a caller wants to perform on a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    /// Stop the process without starting it again.
    Stop,
    /// Stop the process and launch the same executable path again.
    Restart,
    /// Restart the desktop `explorer.exe` under the Windows directory.
    RestartExplorer,
    /// Launch another copy of the same executable de-elevated without
    /// stopping the running process.
    Start,
}

/// Facts read for one process, used to decide whether an action is safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessFacts {
    pub pid: u32,
    /// Executable file name only, for example `notepad.exe`.
    pub name: String,
    /// Full Win32 executable path as returned by the image path query.
    pub executable_path: String,
    /// Process creation time from `GetProcessTimes`, in 100-nanosecond units.
    pub creation_time_100ns: u64,
    /// Terminal Services session id.
    pub session_id: u32,
    /// Whether Windows reports the process as critical.
    pub critical: bool,
    /// Raw `PROCESS_PROTECTION_LEVEL` value. Only
    /// [`UNPROTECTED_PROTECTION_LEVEL`] is treated as unprotected.
    pub protection_level: u32,
}

/// Small RAII wrapper that closes a valid Windows handle on drop.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn new(handle: HANDLE) -> Option<Self> {
        (!handle.is_invalid()).then_some(Self(handle))
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Reads the identity and protection facts for `pid`.
///
/// Fails closed when the process cannot be opened or when any of the image
/// path, creation time, session, critical flag or protection level queries
/// fails.
pub fn query_process_facts(pid: u32) -> Result<ProcessFacts, String> {
    if pid == 0 || pid == 4 {
        return Err(format!(
            "PID {pid} is the system idle or kernel process and cannot be queried safely"
        ));
    }

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|error| format!("Could not open process {pid} for query: {error}"))?;
    let process = OwnedHandle::new(process)
        .ok_or_else(|| format!("OpenProcess returned an invalid handle for process {pid}"))?;

    let executable_path = query_image_path(process.raw())?;
    let name = Path::new(&executable_path)
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .map(str::to_owned)
        .filter(|file_name| !file_name.is_empty())
        .ok_or_else(|| format!("Could not determine the executable name for process {pid}"))?;

    let creation_time_100ns = query_creation_time(process.raw())?;
    if creation_time_100ns == 0 {
        return Err(format!(
            "Process {pid} reported a zero creation time and cannot be identified safely"
        ));
    }

    let mut session_id = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut session_id) }
        .map_err(|error| format!("Could not query the session for process {pid}: {error}"))?;

    let mut critical = BOOL(0);
    unsafe { IsProcessCritical(process.raw(), &mut critical) }
        .map_err(|error| format!("Could not query whether process {pid} is critical: {error}"))?;

    let mut protection = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
    unsafe {
        GetProcessInformation(
            process.raw(),
            ProcessProtectionLevelInfo,
            &mut protection as *mut PROCESS_PROTECTION_LEVEL_INFORMATION as *mut c_void,
            size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32,
        )
    }
    .map_err(|error| format!("Could not query the protection level for process {pid}: {error}"))?;

    Ok(ProcessFacts {
        pid,
        name,
        executable_path,
        creation_time_100ns,
        session_id,
        critical: critical.0 != 0,
        protection_level: protection.ProtectionLevel.0,
    })
}

/// UI-safe summary of which actions the full process policy would allow for
/// one process right now. The host still re-checks every action and identity
/// before executing, so this only governs which controls are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AllowedProcessActions {
    pub stop: bool,
    pub restart: bool,
    pub restart_explorer: bool,
    pub start: bool,
}

/// Runs the same fail-closed policy as the action executor for the current
/// user session and Windows directory, without changing any process.
pub fn allowed_process_actions(facts: &ProcessFacts) -> AllowedProcessActions {
    let app_pid = unsafe { GetCurrentProcessId() };
    let mut app_session_id = 0u32;
    if unsafe { ProcessIdToSessionId(app_pid, &mut app_session_id) }.is_err() || app_session_id == 0
    {
        return AllowedProcessActions::default();
    }
    let Ok(windows_dir) = query_windows_directory() else {
        return AllowedProcessActions::default();
    };
    let allowed = |action: ProcessAction| {
        classify_process_action(action, facts, app_pid, app_session_id, &windows_dir).is_ok()
    };
    AllowedProcessActions {
        stop: allowed(ProcessAction::Stop),
        restart: allowed(ProcessAction::Restart),
        restart_explorer: allowed(ProcessAction::RestartExplorer),
        start: allowed(ProcessAction::Start),
    }
}

/// Applies the process action policy and then requires the executable to exist
/// as a file.
///
/// The policy rules are:
/// * PID 0 and PID 4 are refused.
/// * `app_pid` is refused; ancestors must be excluded by the caller because
///   [`ProcessFacts`] has no ancestor chain.
/// * Session 0 and any session other than `app_session_id` are refused.
/// * Empty, relative, UNC, device and ambiguous paths are refused.
/// * Fixed system and security process names are refused case-insensitively.
/// * Security and Defender directories are refused.
/// * Critical processes and any protection level other than
///   [`UNPROTECTED_PROTECTION_LEVEL`] are refused.
/// * Executables under `windows_dir` are refused, except the exact normalized
///   `<windows_dir>\explorer.exe` path for [`ProcessAction::RestartExplorer`]
///   when the process name is `explorer.exe`.
pub fn classify_process_action(
    action: ProcessAction,
    facts: &ProcessFacts,
    app_pid: u32,
    app_session_id: u32,
    windows_dir: &str,
) -> Result<(), String> {
    let normalized_path = classify_policy(action, facts, app_pid, app_session_id, windows_dir)?;
    if !Path::new(&normalized_path).is_file() {
        return Err(format!(
            "Refusing to {} process {}: executable path does not exist as a file: {}",
            action_label(action),
            facts.pid,
            facts.executable_path
        ));
    }
    Ok(())
}

/// Pure policy part of [`classify_process_action`], returning the normalized
/// executable path so the caller can check that the file exists.
fn classify_policy(
    action: ProcessAction,
    facts: &ProcessFacts,
    app_pid: u32,
    app_session_id: u32,
    windows_dir: &str,
) -> Result<String, String> {
    let label = action_label(action);

    if facts.pid == 0 || facts.pid == 4 {
        return Err(format!(
            "Refusing to {label} PID {}: system idle and kernel processes are never touched",
            facts.pid
        ));
    }
    if facts.pid == app_pid {
        return Err(format!(
            "Refusing to {label} PID {}: it is Norlith Cleaner itself",
            facts.pid
        ));
    }
    if facts.session_id == 0 {
        return Err(format!(
            "Refusing to {label} PID {}: session 0 processes are never touched",
            facts.pid
        ));
    }
    if app_session_id == 0 || facts.session_id != app_session_id {
        return Err(format!(
            "Refusing to {label} PID {} in session {}: it is not Norlith Cleaner's session {}",
            facts.pid, facts.session_id, app_session_id
        ));
    }

    let normalized_windows_dir = normalize_windows_directory(windows_dir).ok_or_else(|| {
        format!(
            "Refusing to {label} PID {}: the Windows directory is not a usable absolute drive path: {windows_dir}",
            facts.pid
        )
    })?;
    let normalized_path = normalize_windows_path(&facts.executable_path).ok_or_else(|| {
        format!(
            "Refusing to {label} PID {}: the executable path is missing, relative, UNC or ambiguous: {}",
            facts.pid, facts.executable_path
        )
    })?;

    if facts.name.is_empty() {
        return Err(format!(
            "Refusing to {label} PID {}: the process name is missing",
            facts.pid
        ));
    }
    let path_file_name = normalized_path
        .rsplit('\\')
        .next()
        .unwrap_or_default()
        .to_owned();
    if is_denied_process_name(&facts.name) || is_denied_process_name(&path_file_name) {
        return Err(format!(
            "Refusing to {label} PID {}: process name is on the protected system denylist",
            facts.pid
        ));
    }

    let path_lower = normalized_path.to_lowercase();
    let windows_dir_lower = normalized_windows_dir.to_lowercase();
    if is_security_directory(&path_lower) {
        return Err(format!(
            "Refusing to {label} PID {}: executable is inside a security or Defender directory",
            facts.pid
        ));
    }

    if facts.critical {
        return Err(format!(
            "Refusing to {label} PID {}: Windows marks this process as critical",
            facts.pid
        ));
    }
    if facts.protection_level != UNPROTECTED_PROTECTION_LEVEL {
        return Err(format!(
            "Refusing to {label} PID {}: protection level {} is protected or unknown",
            facts.pid, facts.protection_level
        ));
    }

    let expected_explorer = explorer_path(&normalized_windows_dir).to_lowercase();
    match action {
        ProcessAction::RestartExplorer => {
            if path_lower != expected_explorer {
                return Err(format!(
                    "Refusing to restart Explorer for PID {}: executable path {} is not the canonical {expected_explorer} path",
                    facts.pid, facts.executable_path
                ));
            }
            if facts.name.to_lowercase() != "explorer.exe" {
                return Err(format!(
                    "Refusing to restart Explorer for PID {}: process name {} is not explorer.exe",
                    facts.pid, facts.name
                ));
            }
        }
        ProcessAction::Stop | ProcessAction::Restart | ProcessAction::Start => {
            if path_is_within(&path_lower, &windows_dir_lower) {
                return Err(format!(
                    "Refusing to {label} PID {}: executable path is inside the Windows directory: {}",
                    facts.pid, facts.executable_path
                ));
            }
        }
    }

    Ok(normalized_path)
}

/// Stops a previously validated process after confirming its creation time
/// still matches `facts`.
///
/// The caller is expected to run [`classify_process_action`] first. This
/// function also refuses PID 0/4, critical or protected facts as a last guard.
/// It requests termination, waits up to five seconds, and closes all handles.
pub fn stop_process(facts: &ProcessFacts) -> Result<(), String> {
    if facts.pid == 0 || facts.pid == 4 {
        return Err(format!(
            "Refusing to stop PID {}: system idle and kernel processes are never touched",
            facts.pid
        ));
    }
    if facts.critical {
        return Err(format!(
            "Refusing to stop PID {}: Windows marks this process as critical",
            facts.pid
        ));
    }
    if facts.protection_level != UNPROTECTED_PROTECTION_LEVEL {
        return Err(format!(
            "Refusing to stop PID {}: protection level {} is protected or unknown",
            facts.pid, facts.protection_level
        ));
    }
    if facts.creation_time_100ns == 0 {
        return Err(format!(
            "Refusing to stop PID {}: its creation time is unknown",
            facts.pid
        ));
    }

    let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let process = unsafe { OpenProcess(access, false, facts.pid) }.map_err(|error| {
        format!(
            "Could not open process {} for termination: {error}",
            facts.pid
        )
    })?;
    let process = OwnedHandle::new(process).ok_or_else(|| {
        format!(
            "OpenProcess returned an invalid handle for process {}",
            facts.pid
        )
    })?;

    let actual_creation_time = query_creation_time(process.raw())?;
    if !creation_time_matches(facts.creation_time_100ns, actual_creation_time) {
        return Err(format!(
            "Refusing to stop PID {}: process creation time no longer matches the validated identity",
            facts.pid
        ));
    }

    unsafe { TerminateProcess(process.raw(), 1) }
        .map_err(|error| format!("Could not terminate process {}: {error}", facts.pid))?;

    let wait = unsafe { WaitForSingleObject(process.raw(), STOP_TIMEOUT_MS) };
    if wait == WAIT_OBJECT_0 {
        Ok(())
    } else if wait == WAIT_TIMEOUT {
        Err(format!(
            "Process {} did not exit within {} seconds after termination was requested",
            facts.pid,
            STOP_TIMEOUT_MS / 1000
        ))
    } else {
        Err(format!(
            "Waiting for process {} to exit failed with wait status {}",
            facts.pid, wait.0
        ))
    }
}

/// Launches an existing executable de-elevated using the desktop shell's
/// duplicated primary token.
///
/// No command-line arguments are passed, inherited handles are not requested,
/// and the working directory is the executable's parent directory. Paths that
/// are empty, relative, UNC, device or ambiguous are refused. If the shell
/// token cannot be obtained or `CreateProcessWithTokenW` fails, the error is
/// returned; there is no elevated fallback.
pub fn launch_detached(path: &str) -> Result<u32, String> {
    let (_, token) = duplicate_shell_token()?;
    launch_with_token(token.raw(), path)
}

/// Stops a previously validated process and launches its exact executable path
/// again, de-elevated.
///
/// Command-line arguments, the original working directory and the original
/// environment are not restored. Explorer should be restarted through
/// [`restart_explorer`], because its validated path is under the Windows
/// directory and its shell token must be captured before it is stopped.
pub fn restart_process(facts: &ProcessFacts) -> Result<u32, String> {
    stop_process(facts)?;
    launch_detached(&facts.executable_path)
}

/// Launches another copy of a validated process executable de-elevated without
/// stopping the running process. The caller must run [`classify_process_action`]
/// for [`ProcessAction::Start`] first.
pub fn start_process(facts: &ProcessFacts) -> Result<u32, String> {
    if facts.pid == 0 || facts.pid == 4 {
        return Err(format!(
            "Refusing to start PID {}: system idle and kernel processes are never touched",
            facts.pid
        ));
    }
    if facts.critical {
        return Err(format!(
            "Refusing to start PID {}: Windows marks this process as critical",
            facts.pid
        ));
    }
    if facts.protection_level != UNPROTECTED_PROTECTION_LEVEL {
        return Err(format!(
            "Refusing to start PID {}: protection level {} is protected or unknown",
            facts.pid, facts.protection_level
        ));
    }
    launch_detached(&facts.executable_path)
}

/// Restarts the desktop `explorer.exe` under the Windows directory.
///
/// The shell's de-elevated token is captured before stopping Explorer, because
/// the shell window disappears once Explorer exits. The shell process facts are
/// read and validated with [`ProcessAction::RestartExplorer`] before it is
/// stopped, and the canonical `%WINDIR%\explorer.exe` path is launched with the
/// saved token. Fails closed when the shell window is unavailable.
pub fn restart_explorer() -> Result<u32, String> {
    let (shell_pid, token) = duplicate_shell_token()?;

    let windows_dir = query_windows_directory()?;
    let normalized_windows_dir = normalize_windows_directory(&windows_dir).ok_or_else(|| {
        format!("The Windows directory is not a usable absolute drive path: {windows_dir}")
    })?;
    let explorer_path = explorer_path(&normalized_windows_dir);

    let app_pid = unsafe { GetCurrentProcessId() };
    let mut app_session_id = 0u32;
    unsafe { ProcessIdToSessionId(app_pid, &mut app_session_id) }
        .map_err(|error| format!("Could not query Norlith Cleaner's session: {error}"))?;

    let facts = query_process_facts(shell_pid)?;
    classify_process_action(
        ProcessAction::RestartExplorer,
        &facts,
        app_pid,
        app_session_id,
        &normalized_windows_dir,
    )?;

    stop_process(&facts)?;
    launch_with_token(token.raw(), &explorer_path)
}

/// Duplicates the desktop shell's primary token for a de-elevated launch.
fn duplicate_shell_token() -> Result<(u32, OwnedHandle), String> {
    let shell_window = unsafe { GetShellWindow() };
    if shell_window.is_invalid() {
        return Err(
            "The desktop shell window is unavailable, so a de-elevated launch token cannot be obtained"
                .to_owned(),
        );
    }

    let mut shell_pid = 0u32;
    let thread_id =
        unsafe { GetWindowThreadProcessId(shell_window, Some(&mut shell_pid as *mut u32)) };
    if thread_id == 0 || shell_pid == 0 {
        return Err(format!(
            "Could not determine the desktop shell process (thread id {thread_id}, process id {shell_pid})"
        ));
    }

    let shell_process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_QUERY_INFORMATION,
            false,
            shell_pid,
        )
    }
    .map_err(|error| format!("Could not open the desktop shell process {shell_pid}: {error}"))?;
    let shell_process = OwnedHandle::new(shell_process).ok_or_else(|| {
        format!("OpenProcess returned an invalid handle for the shell process {shell_pid}")
    })?;

    let token_access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY;
    let mut shell_token = HANDLE::default();
    unsafe { OpenProcessToken(shell_process.raw(), token_access, &mut shell_token) }
        .map_err(|error| format!("Could not open the desktop shell token: {error}"))?;
    let shell_token = OwnedHandle::new(shell_token)
        .ok_or_else(|| "OpenProcessToken returned an invalid token handle".to_owned())?;

    let mut duplicated_token = HANDLE::default();
    unsafe {
        DuplicateTokenEx(
            shell_token.raw(),
            token_access,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut duplicated_token,
        )
    }
    .map_err(|error| format!("Could not duplicate the desktop shell token: {error}"))?;
    let duplicated_token = OwnedHandle::new(duplicated_token)
        .ok_or_else(|| "DuplicateTokenEx returned an invalid token handle".to_owned())?;

    Ok((shell_pid, duplicated_token))
}

/// Starts an executable with an already duplicated de-elevated primary token.
fn launch_with_token(token: HANDLE, path: &str) -> Result<u32, String> {
    let normalized_path = normalize_existing_executable(path)?;
    let parent = Path::new(&normalized_path)
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(|| format!("Could not determine the parent directory for {normalized_path}"))?;

    let application = wide_null(&normalized_path);
    let working_directory = wide_null(parent);
    let startup_info = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process_info = PROCESS_INFORMATION::default();

    unsafe {
        CreateProcessWithTokenW(
            token,
            LOGON_WITH_PROFILE,
            PCWSTR(application.as_ptr()),
            None,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_PROCESS_GROUP,
            None,
            PCWSTR(working_directory.as_ptr()),
            &startup_info,
            &mut process_info,
        )
    }
    .map_err(|error| {
        format!("Could not launch {normalized_path} with the desktop shell token: {error}")
    })?;

    let _process_handle = OwnedHandle::new(process_info.hProcess);
    let _thread_handle = OwnedHandle::new(process_info.hThread);

    if process_info.dwProcessId == 0 {
        return Err(format!(
            "Launching {normalized_path} succeeded without returning a process identifier"
        ));
    }
    Ok(process_info.dwProcessId)
}

/// Queries the image path of an open process handle.
fn query_image_path(process: HANDLE) -> Result<String, String> {
    let mut buffer = vec![0u16; IMAGE_PATH_BUFFER_LEN];
    let mut size = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    }
    .map_err(|error| format!("Could not query the executable path: {error}"))?;

    if size == 0 || size as usize > buffer.len() {
        return Err("The executable path query returned an invalid length".to_owned());
    }
    let path = String::from_utf16_lossy(&buffer[..size as usize]);
    if path.is_empty() {
        return Err("The executable path query returned an empty path".to_owned());
    }
    Ok(path)
}

/// Queries the creation time of an open process handle in 100-nanosecond units.
fn query_creation_time(process: HANDLE) -> Result<u64, String> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) }
        .map_err(|error| format!("Could not query the process creation time: {error}"))?;
    Ok(filetime_to_u64(creation))
}

/// Reads the Windows directory through the system API rather than an
/// environment variable.
fn query_windows_directory() -> Result<String, String> {
    let mut buffer = vec![0u16; WINDOWS_DIRECTORY_BUFFER_LEN];
    let len = unsafe { GetWindowsDirectoryW(Some(buffer.as_mut_slice())) };
    if len == 0 || len as usize >= buffer.len() {
        return Err(format!(
            "Could not read the Windows directory path (reported length {len})"
        ));
    }
    Ok(String::from_utf16_lossy(&buffer[..len as usize]))
}

/// Converts a `FILETIME` into a single 100-nanosecond counter.
fn filetime_to_u64(filetime: FILETIME) -> u64 {
    (u64::from(filetime.dwHighDateTime) << 32) | u64::from(filetime.dwLowDateTime)
}

/// Compares expected and observed process creation times, refusing unknown
/// expected values.
fn creation_time_matches(expected: u64, actual: u64) -> bool {
    expected != 0 && expected == actual
}

/// Validates and normalizes a path that is about to be launched.
fn normalize_existing_executable(path: &str) -> Result<String, String> {
    let normalized = normalize_windows_path(path)
        .ok_or_else(|| format!("Executable path is missing, relative, UNC or ambiguous: {path}"))?;
    if !Path::new(&normalized).is_file() {
        return Err(format!("Executable path does not exist as a file: {path}"));
    }
    Ok(normalized)
}

/// Normalizes an executable path to `X:\...` form with backslash separators,
/// resolved `.` and `..` segments, and no repeated or trailing separators.
///
/// Returns `None` for empty, relative, root-relative, UNC, device or ambiguous
/// paths, including paths with an alternate data stream or a segment ending in
/// a dot or space.
fn normalize_windows_path(raw: &str) -> Option<String> {
    normalize_windows_path_inner(raw, false)
}

/// Normalizes a Windows directory path; unlike an executable path, a drive root
/// such as `C:\` is allowed.
fn normalize_windows_directory(raw: &str) -> Option<String> {
    normalize_windows_path_inner(raw, true)
}

fn normalize_windows_path_inner(raw: &str, allow_root: bool) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let replaced = raw.replace('/', "\\");
    let bytes = replaced.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return None;
    }

    let mut segments: Vec<&str> = Vec::new();
    for segment in replaced[3..].split('\\') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            segments.pop();
            continue;
        }
        if segment.contains(':') || segment.ends_with('.') || segment.ends_with(' ') {
            return None;
        }
        segments.push(segment);
    }

    let drive = (bytes[0] as char).to_ascii_uppercase();
    if segments.is_empty() {
        return allow_root.then(|| format!("{drive}:\\"));
    }

    let mut normalized = String::with_capacity(replaced.len());
    normalized.push(drive);
    normalized.push_str(":\\");
    normalized.push_str(&segments.join("\\"));
    Some(normalized)
}

/// Returns the canonical Explorer path for a normalized Windows directory.
fn explorer_path(normalized_windows_dir: &str) -> String {
    if normalized_windows_dir.ends_with('\\') {
        format!("{normalized_windows_dir}explorer.exe")
    } else {
        format!("{normalized_windows_dir}\\explorer.exe")
    }
}

/// Whether a lowercased normalized path is inside a lowercased normalized
/// directory.
fn path_is_within(normalized_path_lower: &str, directory_lower: &str) -> bool {
    if directory_lower.ends_with('\\') {
        normalized_path_lower.starts_with(directory_lower)
    } else {
        normalized_path_lower.len() > directory_lower.len()
            && normalized_path_lower.starts_with(directory_lower)
            && normalized_path_lower.as_bytes().get(directory_lower.len()) == Some(&b'\\')
    }
}

/// Whether any directory segment names a security or Defender location.
fn is_security_directory(normalized_path_lower: &str) -> bool {
    let mut segments: Vec<&str> = normalized_path_lower.split('\\').skip(1).collect();
    if segments.len() <= 1 {
        return false;
    }
    // The final segment is the executable file name, not a directory.
    let _executable = segments.pop();
    segments.iter().any(|segment| {
        *segment == "windows defender"
            || *segment == "windows defender advanced threat protection"
            || *segment == "windows security"
            || segment.starts_with("microsoft.sechealthui")
    })
}

/// Whether a process name is on the fixed system denylist.
fn is_denied_process_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    DENIED_PROCESS_NAMES.contains(&lower.as_str())
}

/// Returns a short action label for error messages.
fn action_label(action: ProcessAction) -> &'static str {
    match action {
        ProcessAction::Stop => "stop",
        ProcessAction::Restart => "restart",
        ProcessAction::RestartExplorer => "restart Explorer for",
        ProcessAction::Start => "start",
    }
}

/// Encodes a Rust string as a null-terminated UTF-16 buffer.
fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    const APP_PID: u32 = 4_242;
    const APP_SESSION: u32 = 3;
    const WINDOWS_DIR: &str = r"C:\Windows";
    const CREATION_TIME: u64 = 133_000_000_000_000_000;

    struct TestTree {
        root: PathBuf,
    }

    impl TestTree {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!(
                "norlith-process-tests-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).expect("create test directory");
            Self { root }
        }

        fn path_string(&self, relative: &str) -> String {
            self.root.join(relative).to_string_lossy().into_owned()
        }

        fn create_file(&self, relative: &str) -> String {
            let path = self.root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create test parent directory");
            }
            fs::write(&path, b"").expect("create test file");
            path.to_string_lossy().into_owned()
        }
    }

    impl Drop for TestTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn facts(pid: u32, name: &str, path: &str) -> ProcessFacts {
        ProcessFacts {
            pid,
            name: name.to_owned(),
            executable_path: path.to_owned(),
            creation_time_100ns: CREATION_TIME,
            session_id: APP_SESSION,
            critical: false,
            protection_level: UNPROTECTED_PROTECTION_LEVEL,
        }
    }

    fn ordinary(path: &str) -> ProcessFacts {
        facts(5_000, "sample.exe", path)
    }

    fn policy(action: ProcessAction, facts: &ProcessFacts) -> Result<String, String> {
        classify_policy(action, facts, APP_PID, APP_SESSION, WINDOWS_DIR)
    }

    #[test]
    fn classification_refuses_system_and_app_pids() {
        for pid in [0, 4] {
            let target = facts(pid, "sample.exe", r"C:\Apps\sample.exe");
            assert!(policy(ProcessAction::Stop, &target).is_err());
        }
        let target = facts(APP_PID, "sample.exe", r"C:\Apps\sample.exe");
        assert!(policy(ProcessAction::Stop, &target).is_err());
    }

    #[test]
    fn classification_refuses_session_zero_and_foreign_sessions() {
        let mut target = ordinary(r"C:\Apps\sample.exe");
        target.session_id = 0;
        assert!(policy(ProcessAction::Stop, &target).is_err());

        target.session_id = APP_SESSION + 1;
        assert!(policy(ProcessAction::Stop, &target).is_err());

        target.session_id = APP_SESSION;
        assert!(classify_policy(ProcessAction::Stop, &target, APP_PID, 0, WINDOWS_DIR).is_err());
    }

    #[test]
    fn classification_refuses_bad_paths() {
        for path in [
            "",
            r"sample.exe",
            r".\sample.exe",
            r"Apps/sample.exe",
            r"C:relative\sample.exe",
            r"\Windows\sample.exe",
            r"\\server\share\sample.exe",
            r"\\?\C:\Windows\explorer.exe",
            r"\\.\C:\Windows\explorer.exe",
            r"C:\Apps\sample.exe:stream",
            r"C:\Apps\sample.exe.",
        ] {
            let target = ordinary(path);
            assert!(
                policy(ProcessAction::Stop, &target).is_err(),
                "path should be refused: {path}"
            );
        }
    }

    #[test]
    fn classification_refuses_missing_executable_file() {
        let target = ordinary(r"C:\Apps\not-installed-anywhere\sample.exe");
        let result = classify_process_action(
            ProcessAction::Stop,
            &target,
            APP_PID,
            APP_SESSION,
            WINDOWS_DIR,
        );
        assert!(result.is_err());
    }

    #[test]
    fn classification_refuses_denied_names_case_insensitively() {
        for name in DENIED_PROCESS_NAMES {
            let upper = name.to_uppercase();
            let path = format!(r"C:\Apps\{upper}");
            let target = facts(5_000, &upper, &path);
            assert!(
                policy(ProcessAction::Stop, &target).is_err(),
                "denied name should be refused: {name}"
            );
        }

        let disguised = facts(5_000, "benign.exe", r"C:\Apps\SMSS.EXE");
        assert!(policy(ProcessAction::Stop, &disguised).is_err());
    }

    #[test]
    fn classification_refuses_security_and_defender_directories() {
        for path in [
            r"C:\ProgramData\Microsoft\Windows Defender\helper.exe",
            r"C:\Program Files\Windows Defender\helper.exe",
            r"C:\Program Files\Windows Defender Advanced Threat Protection\helper.exe",
            r"C:\Program Files\Windows Security\helper.exe",
            r"C:\Program Files\WindowsApps\microsoft.sechealthui_1.0\helper.exe",
        ] {
            let target = facts(5_000, "helper.exe", path);
            assert!(
                policy(ProcessAction::Stop, &target).is_err(),
                "security path should be refused: {path}"
            );
        }
    }

    #[test]
    fn classification_refuses_critical_and_protection_levels() {
        let mut target = ordinary(r"C:\Apps\sample.exe");
        target.critical = true;
        assert!(policy(ProcessAction::Stop, &target).is_err());

        target.critical = false;
        for level in [0u32, 1, 4, 8, 999, u32::MAX] {
            target.protection_level = level;
            assert!(
                policy(ProcessAction::Stop, &target).is_err(),
                "protection level should be refused: {level}"
            );
        }

        target.protection_level = UNPROTECTED_PROTECTION_LEVEL;
        assert!(policy(ProcessAction::Stop, &target).is_ok());
        assert_eq!(UNPROTECTED_PROTECTION_LEVEL, 0xFFFF_FFFE);
        assert_ne!(UNPROTECTED_PROTECTION_LEVEL, 0);
    }

    #[test]
    fn classification_refuses_windows_directory_except_explorer_restart() {
        let explorer = facts(5_000, "explorer.exe", r"C:\Windows\explorer.exe");
        assert!(policy(ProcessAction::Stop, &explorer).is_err());
        assert!(policy(ProcessAction::Restart, &explorer).is_err());
        assert!(policy(ProcessAction::RestartExplorer, &explorer).is_ok());

        let notepad = facts(5_000, "notepad.exe", r"C:\Windows\System32\notepad.exe");
        assert!(policy(ProcessAction::Stop, &notepad).is_err());
        assert!(policy(ProcessAction::Restart, &notepad).is_err());
        assert!(policy(ProcessAction::Start, &notepad).is_err());
        assert!(policy(ProcessAction::RestartExplorer, &notepad).is_err());

        let disguised = facts(5_000, "explorer.exe", r"C:\Windows\System32\explorer.exe");
        assert!(policy(ProcessAction::RestartExplorer, &disguised).is_err());

        let elsewhere = facts(5_000, "explorer.exe", r"C:\Apps\explorer.exe");
        assert!(policy(ProcessAction::RestartExplorer, &elsewhere).is_err());
        assert!(policy(ProcessAction::Stop, &elsewhere).is_ok());

        let wrong_name = facts(5_000, "notepad.exe", r"C:\Windows\explorer.exe");
        assert!(policy(ProcessAction::RestartExplorer, &wrong_name).is_err());
    }

    #[test]
    fn classification_compares_explorer_path_case_insensitively() {
        let explorer = facts(5_000, "EXPLORER.EXE", r"c:\WINDOWS\EXPLORER.EXE");
        let result = classify_policy(
            ProcessAction::RestartExplorer,
            &explorer,
            APP_PID,
            APP_SESSION,
            r"c:/windows/",
        );
        assert!(result.is_ok());
    }

    #[test]
    fn classification_refuses_unusable_windows_directory() {
        let target = ordinary(r"C:\Apps\sample.exe");
        for windows_dir in ["", r"Windows", r"\Windows", r"\\server\share\Windows"] {
            let result = classify_policy(
                ProcessAction::Stop,
                &target,
                APP_PID,
                APP_SESSION,
                windows_dir,
            );
            assert!(
                result.is_err(),
                "windows_dir should be refused: {windows_dir}"
            );
        }
    }

    #[test]
    fn normalization_handles_slashes_dots_and_trailing_separators() {
        assert_eq!(
            normalize_windows_path(r"C:/Windows//explorer.exe"),
            Some(r"C:\Windows\explorer.exe".to_owned())
        );
        assert_eq!(
            normalize_windows_path(r"c:\windows\.\system32\..\explorer.exe"),
            Some(r"C:\windows\explorer.exe".to_owned())
        );
        assert_eq!(
            normalize_windows_path(r"C:\Windows\explorer.exe\"),
            Some(r"C:\Windows\explorer.exe".to_owned())
        );
        assert_eq!(normalize_windows_path(r"C:\"), None);
        assert_eq!(normalize_windows_directory(r"C:\"), Some(r"C:\".to_owned()));
        assert_eq!(
            normalize_windows_directory(r"C:\Windows\"),
            Some(r"C:\Windows".to_owned())
        );
        assert_eq!(normalize_windows_path(""), None);
        assert_eq!(normalize_windows_path(r"relative\app.exe"), None);
        assert_eq!(normalize_windows_path(r"\\server\share\app.exe"), None);
        assert_eq!(normalize_windows_path(r"\\?\C:\Windows\app.exe"), None);
        assert_eq!(normalize_windows_path(r"C:\Windows\app.exe:ads"), None);
        assert_eq!(normalize_windows_path(r"C:\Windows\app.exe."), None);
    }

    #[test]
    fn creation_time_helpers_guard_identity() {
        let filetime = FILETIME {
            dwLowDateTime: 0x1234_5678,
            dwHighDateTime: 0x0000_0001,
        };
        assert_eq!(filetime_to_u64(filetime), 0x0000_0001_1234_5678);
        assert!(creation_time_matches(CREATION_TIME, CREATION_TIME));
        assert!(!creation_time_matches(0, 0));
        assert!(!creation_time_matches(CREATION_TIME, CREATION_TIME + 1));
        assert!(!creation_time_matches(CREATION_TIME, 0));
    }

    #[test]
    fn public_classification_allows_existing_non_windows_executable() {
        let tree = TestTree::new();
        let sample_path = tree.create_file(r"Apps\sample.exe");
        let windows_dir = tree.path_string("Windows");
        let target = ordinary(&sample_path);

        assert!(classify_process_action(
            ProcessAction::Stop,
            &target,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_ok());
        assert!(classify_process_action(
            ProcessAction::Restart,
            &target,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_ok());

        let missing = ordinary(&tree.path_string(r"Apps\missing.exe"));
        assert!(classify_process_action(
            ProcessAction::Stop,
            &missing,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_err());
    }

    #[test]
    fn public_classification_allows_only_canonical_explorer_restart() {
        let tree = TestTree::new();
        let windows_dir = tree.path_string("Windows");
        let explorer_path = tree.create_file(r"Windows\explorer.exe");
        let explorer = facts(5_000, "explorer.exe", &explorer_path);

        assert!(classify_process_action(
            ProcessAction::RestartExplorer,
            &explorer,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_ok());
        assert!(classify_process_action(
            ProcessAction::Stop,
            &explorer,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_err());

        let slash_path = explorer_path.replace('\\', "/");
        let slash_windows_dir = format!("{}/", windows_dir.replace('\\', "/"));
        let slash_explorer = facts(5_000, "explorer.exe", &slash_path);
        assert!(classify_process_action(
            ProcessAction::RestartExplorer,
            &slash_explorer,
            APP_PID,
            APP_SESSION,
            &slash_windows_dir
        )
        .is_ok());

        let disguised_path = tree.create_file(r"Windows\System32\explorer.exe");
        let disguised = facts(5_000, "explorer.exe", &disguised_path);
        assert!(classify_process_action(
            ProcessAction::RestartExplorer,
            &disguised,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_err());

        let other_path = tree.create_file(r"Apps\explorer.exe");
        let other = facts(5_000, "explorer.exe", &other_path);
        assert!(classify_process_action(
            ProcessAction::RestartExplorer,
            &other,
            APP_PID,
            APP_SESSION,
            &windows_dir
        )
        .is_err());
    }
}
