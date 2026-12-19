//! The memory operations and the memory reading, using the same Windows calls the
//! program this one replaces uses.

#[cfg(feature = "product")]
use std::ffi::c_void;
use std::mem::size_of;
use std::time::SystemTime;

use norlith_core::memory::{MemorySnapshot, MemorySnapshotProvider, MemorySnapshotUnavailable};
#[cfg(feature = "product")]
use norlith_core::operations::{MemoryOperation, MemoryOperationExecutor, OperationOutcome};
#[cfg(feature = "product")]
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::GetLastError;
#[cfg(feature = "product")]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_NOT_ALL_ASSIGNED, GENERIC_READ, GENERIC_WRITE, HANDLE,
};
#[cfg(feature = "product")]
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
#[cfg(feature = "product")]
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, GetDriveTypeW, GetLogicalDriveStringsW,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
#[cfg(feature = "product")]
use windows::Win32::System::Diagnostics::Debug::{
    FormatMessageW, FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS,
    FORMAT_MESSAGE_OPTIONS,
};
#[cfg(feature = "product")]
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
#[cfg(feature = "product")]
use windows::Win32::System::Memory::SetSystemFileCacheSize;
#[cfg(feature = "product")]
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
#[cfg(feature = "product")]
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
#[cfg(feature = "product")]
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA,
};
#[cfg(feature = "product")]
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;

/// Encodes text as a NUL-terminated UTF-16 buffer for a Windows wide-string call.
#[cfg(feature = "product")]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Whether a process name matches the protected list.
///
/// Matching trims surrounding spaces and ignores ASCII case, the same rule
/// `norlith_core::schedule::is_protected` applies to saved schedules. Blank names
/// and blank entries never match.
pub fn is_protected_process_name<P: AsRef<str>>(name: &str, protected_process_names: &[P]) -> bool {
    norlith_core::schedule::is_protected(name, protected_process_names)
}

/// `ERROR_NO_SUCH_PRIVILEGE`.
#[cfg(feature = "product")]
const ERROR_NO_SUCH_PRIVILEGE: u32 = 1313;

#[cfg(feature = "product")]
const PROFILE_SINGLE_PROCESS: &str = "SeProfileSingleProcessPrivilege";
#[cfg(feature = "product")]
const INCREASE_QUOTA: &str = "SeIncreaseQuotaPrivilege";

#[cfg(feature = "product")]
#[link(name = "ntdll")]
extern "system" {
    fn NtSetSystemInformation(
        system_information_class: i32,
        system_information: *const c_void,
        system_information_length: i32,
    ) -> i32;
    fn NtQuerySystemInformation(
        system_information_class: i32,
        system_information: *mut c_void,
        system_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[cfg(feature = "product")]
const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;
#[cfg(feature = "product")]
const SYSTEM_FILE_CACHE_INFORMATION: i32 = 21;
#[cfg(feature = "product")]
const SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION: i32 = 130;
#[cfg(feature = "product")]
const SYSTEM_REGISTRY_RECONCILIATION_INFORMATION: i32 = 155;

#[cfg(feature = "product")]
const MEMORY_EMPTY_WORKING_SETS: i32 = 2;
#[cfg(feature = "product")]
const MEMORY_FLUSH_MODIFIED_LIST: i32 = 3;
#[cfg(feature = "product")]
const MEMORY_PURGE_STANDBY_LIST: i32 = 4;
#[cfg(feature = "product")]
const MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST: i32 = 5;

#[cfg(feature = "product")]
#[repr(C)]
struct MemoryCombineInformationEx {
    handle: isize,
    pages_combined: usize,
    flags: u32,
}

/// The layout the kernel's `SystemFileCacheInformation` class expects: 64 bytes on x64.
#[cfg(feature = "product")]
#[repr(C)]
struct SystemFileCacheInformation64 {
    current_size: usize,
    peak_size: usize,
    page_fault_count: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    current_size_including_transition_in_pages: usize,
    peak_size_including_transition_in_pages: usize,
    transition_re_purpose_count: u32,
    flags: u32,
}

/// Reads memory figures through `GlobalMemoryStatusEx`.
///
/// Reflects the system memory lists needed to estimate what each operation can
/// release from the current snapshot. Every value is an estimate measured now;
/// an operation Windows exposes no list size for returns `None` and stays
/// `Unavailable` in preview rows.
#[cfg(feature = "product")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SystemMemoryListInformation {
    zero_page_count: usize,
    free_page_count: usize,
    modified_page_count: usize,
    modified_no_write_page_count: usize,
    bad_page_count: usize,
    page_count_by_priority: [usize; 8],
    repurposed_pages_by_priority: [usize; 8],
    modified_page_count_page_file: usize,
}

#[cfg(feature = "product")]
fn system_page_size() -> Option<u64> {
    let mut info = unsafe { std::mem::zeroed::<SYSTEM_INFO>() };
    unsafe { GetSystemInfo(&mut info) };
    (info.dwPageSize > 0).then_some(info.dwPageSize as u64)
}

#[cfg(feature = "product")]
fn query_memory_list() -> Option<SystemMemoryListInformation> {
    let mut info = SystemMemoryListInformation::default();
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            &mut info as *mut SystemMemoryListInformation as *mut c_void,
            size_of::<SystemMemoryListInformation>() as u32,
            std::ptr::null_mut(),
        )
    };
    (status >= 0).then_some(info)
}

/// Estimates the bytes the named operation can reclaim from the current memory
/// lists, or `None` when Windows exposes no real measurement for it.
#[cfg(feature = "product")]
pub fn reclaim_candidate_bytes(operation: MemoryOperation) -> Option<u64> {
    let page_size = system_page_size()?;
    let info = query_memory_list()?;
    let pages = match operation {
        MemoryOperation::LowPriorityStandbyList => info.page_count_by_priority[0],
        MemoryOperation::StandbyList => info.page_count_by_priority.iter().sum(),
        MemoryOperation::ModifiedPageList => info.modified_page_count,
        MemoryOperation::WorkingSets
        | MemoryOperation::CombinedPageList
        | MemoryOperation::RegistryCache
        | MemoryOperation::ModifiedFileCache
        | MemoryOperation::SystemFileCache => return None,
    };
    Some((pages as u64).saturating_mul(page_size))
}

/// Reads memory figures through `GlobalMemoryStatusEx`.
///
/// This needs no privilege and no elevation, so it is safe to call on a plain thread
/// before any memory operation runs.
pub struct WindowsMemorySnapshotProvider;

impl WindowsMemorySnapshotProvider {
    pub fn new() -> Self {
        Self
    }

    /// Takes one fresh observation.
    pub fn capture(&self) -> Result<MemorySnapshot, MemorySnapshotUnavailable> {
        capture_snapshot()
    }
}

impl Default for WindowsMemorySnapshotProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MemorySnapshotProvider for WindowsMemorySnapshotProvider {
    fn get_snapshot(&self) -> Result<MemorySnapshot, MemorySnapshotUnavailable> {
        capture_snapshot()
    }
}

/// Takes one observation through `GlobalMemoryStatusEx`.
pub fn capture_snapshot() -> Result<MemorySnapshot, MemorySnapshotUnavailable> {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;

    if let Err(_error) = unsafe { GlobalMemoryStatusEx(&mut status) } {
        let error = unsafe { GetLastError().0 };
        return Err(MemorySnapshotUnavailable::new(
            error as i32,
            format!("GlobalMemoryStatusEx failed with Win32 error {error}."),
        ));
    }

    Ok(MemorySnapshot {
        total_physical_bytes: status.ullTotalPhys,
        available_physical_bytes: status.ullAvailPhys,
        commit_limit_bytes: status.ullTotalPageFile,
        commit_charge_bytes: if status.ullTotalPageFile > status.ullAvailPageFile {
            status.ullTotalPageFile - status.ullAvailPageFile
        } else {
            0
        },
        captured_at: SystemTime::now(),
    })
}

/// Performs the memory operations on Windows. It runs elevated, does not prompt, and does
/// not decide whether an operation should run; the coordinator does that.
///
/// Every operation enables the privilege it needs first. An elevated token holds those
/// privileges disabled, so skipping that step makes the operation fail with a status that
/// reads like a permission problem it is not.
#[cfg(feature = "product")]
pub struct WindowsMemoryOperationExecutor {
    protected_process_names: Vec<String>,
}

#[cfg(feature = "product")]
impl WindowsMemoryOperationExecutor {
    pub fn new() -> Self {
        Self {
            protected_process_names: Vec::new(),
        }
    }

    /// Creates an executor that skips the named processes during working-set trimming.
    pub fn with_protected_process_names<I, S>(protected_process_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            protected_process_names: protected_process_names
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }

    pub fn protected_process_names(&self) -> &[String] {
        &self.protected_process_names
    }
}

#[cfg(feature = "product")]
impl Default for WindowsMemoryOperationExecutor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "product")]
impl MemoryOperationExecutor for WindowsMemoryOperationExecutor {
    fn execute(&self, operation: MemoryOperation) -> OperationOutcome {
        match operation {
            MemoryOperation::LowPriorityStandbyList => purge_standby_list(operation, true),
            MemoryOperation::StandbyList => purge_standby_list(operation, false),
            MemoryOperation::WorkingSets => {
                empty_working_sets(operation, &self.protected_process_names)
            }
            MemoryOperation::ModifiedPageList => flush_modified_page_list(operation),
            MemoryOperation::CombinedPageList => combine_physical_pages(operation),
            MemoryOperation::RegistryCache => reconcile_registry(operation),
            MemoryOperation::ModifiedFileCache => flush_drive_caches(operation),
            MemoryOperation::SystemFileCache => shrink_system_file_cache(operation),
        }
    }
}

#[cfg(feature = "product")]
fn purge_standby_list(operation: MemoryOperation, low_priority: bool) -> OperationOutcome {
    if let Some(failure) = privilege_failure(operation, PROFILE_SINGLE_PROCESS) {
        return failure;
    }

    let command = if low_priority {
        MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST
    } else {
        MEMORY_PURGE_STANDBY_LIST
    };

    from_status(operation, set_memory_list_command(command))
}

#[cfg(feature = "product")]
fn empty_working_sets(
    operation: MemoryOperation,
    protected_process_names: &[String],
) -> OperationOutcome {
    if let Some(failure) = privilege_failure(operation, PROFILE_SINGLE_PROCESS) {
        return failure;
    }

    if protected_process_names.is_empty() {
        return from_status(
            operation,
            set_memory_list_command(MEMORY_EMPTY_WORKING_SETS),
        );
    }

    empty_unprotected_working_sets(operation, protected_process_names)
}

/// Trims each process working set separately while skipping protected names.
///
/// The whole-machine call cannot exclude a named process, so a protected list uses
/// this path instead. Processes the operating system will not let this program open
/// (such as idle or system processes) are left alone; other failures are reported.
#[cfg(feature = "product")]
fn empty_unprotected_working_sets(
    operation: MemoryOperation,
    protected_process_names: &[String],
) -> OperationOutcome {
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(handle) => handle,
        Err(_) => {
            let error = unsafe { GetLastError().0 };
            return win32_failure(
                operation,
                "The list of running processes could not be read",
                error,
            );
        }
    };

    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
        let error = unsafe { GetLastError().0 };
        let _ = unsafe { CloseHandle(snapshot) };
        return win32_failure(
            operation,
            "The list of running processes could not be read",
            error,
        );
    }

    let mut failures: Vec<String> = Vec::new();

    loop {
        let process_name = utf16_buffer_to_string(&entry.szExeFile);
        let process_id = entry.th32ProcessID;

        if process_id != 0 && !is_protected_process_name(&process_name, protected_process_names) {
            match trim_process_working_set(process_id) {
                Ok(()) => {}
                Err(error) if error == ERROR_ACCESS_DENIED.0 => {}
                Err(error) => failures.push(format!(
                    "{process_name} ({process_id}): {}",
                    describe_win32(error)
                )),
            }
        }

        if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
            break;
        }
    }

    let _ = unsafe { CloseHandle(snapshot) };

    if failures.is_empty() {
        success(operation)
    } else {
        failure(
            operation,
            0,
            format!(
                "Some processes could not release their working sets. {}",
                failures.join(" ")
            ),
        )
    }
}

#[cfg(feature = "product")]
fn trim_process_working_set(process_id: u32) -> Result<(), u32> {
    let handle = match unsafe {
        OpenProcess(
            PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION,
            false,
            process_id,
        )
    } {
        Ok(handle) => handle,
        Err(_) => return Err(unsafe { GetLastError().0 }),
    };

    let outcome = match unsafe { EmptyWorkingSet(handle) } {
        Ok(()) => Ok(()),
        Err(_) => Err(unsafe { GetLastError().0 }),
    };
    let _ = unsafe { CloseHandle(handle) };
    outcome
}

#[cfg(feature = "product")]
fn utf16_buffer_to_string(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

#[cfg(feature = "product")]
fn flush_modified_page_list(operation: MemoryOperation) -> OperationOutcome {
    if let Some(failure) = privilege_failure(operation, PROFILE_SINGLE_PROCESS) {
        return failure;
    }

    from_status(
        operation,
        set_memory_list_command(MEMORY_FLUSH_MODIFIED_LIST),
    )
}

#[cfg(feature = "product")]
fn combine_physical_pages(operation: MemoryOperation) -> OperationOutcome {
    if let Some(failure) = privilege_failure(operation, PROFILE_SINGLE_PROCESS) {
        return failure;
    }

    let information = MemoryCombineInformationEx {
        handle: 0,
        pages_combined: 0,
        flags: 0,
    };

    let status = unsafe {
        NtSetSystemInformation(
            SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION,
            &information as *const MemoryCombineInformationEx as *const c_void,
            size_of::<MemoryCombineInformationEx>() as i32,
        )
    };

    from_status(operation, status)
}

#[cfg(feature = "product")]
fn reconcile_registry(operation: MemoryOperation) -> OperationOutcome {
    // No privilege is raised for this one. The call needs none; if a future Windows
    // build starts requiring one, the status it returns says so and the message
    // carries the code.
    let status = unsafe {
        NtSetSystemInformation(
            SYSTEM_REGISTRY_RECONCILIATION_INFORMATION,
            std::ptr::null(),
            0,
        )
    };

    from_status(operation, status)
}

#[cfg(feature = "product")]
fn shrink_system_file_cache(operation: MemoryOperation) -> OperationOutcome {
    if let Some(failure) = privilege_failure(operation, INCREASE_QUOTA) {
        return failure;
    }

    // The kernel reads these two members as SIZE_T, and the maximum value means "leave
    // the limit alone" for this request. The flush that follows is what releases the
    // cache, and it is the documented call.
    let information = SystemFileCacheInformation64 {
        current_size: 0,
        peak_size: 0,
        page_fault_count: 0,
        minimum_working_set: usize::MAX,
        maximum_working_set: usize::MAX,
        current_size_including_transition_in_pages: 0,
        peak_size_including_transition_in_pages: 0,
        transition_re_purpose_count: 0,
        flags: 0,
    };

    let status = unsafe {
        NtSetSystemInformation(
            SYSTEM_FILE_CACHE_INFORMATION,
            &information as *const SystemFileCacheInformation64 as *const c_void,
            size_of::<SystemFileCacheInformation64>() as i32,
        )
    };

    if status != 0 {
        return from_status(operation, status);
    }

    if let Err(_error) = unsafe { SetSystemFileCacheSize(usize::MAX, usize::MAX, 0) } {
        let error = unsafe { GetLastError().0 };
        return win32_failure(
            operation,
            "Windows would not flush the system file cache",
            error,
        );
    }

    success(operation)
}

#[cfg(feature = "product")]
fn flush_drive_caches(operation: MemoryOperation) -> OperationOutcome {
    let drives = match fixed_drives() {
        Ok(drives) => drives,
        Err(message) => return failure(operation, 0, message),
    };

    if drives.is_empty() {
        return failure(
            operation,
            0,
            "No fixed drive was found to flush.".to_string(),
        );
    }

    let mut failures: Vec<String> = Vec::new();

    for drive in drives {
        // Name is "C:\". The volume path is "\\.\C:".
        let letter = drive.trim_end_matches('\\');

        // The drive list returns lettered volumes only. The length check keeps a name
        // that is not one from becoming an invalid device path, which would be reported
        // as a failure to flush a volume that exists.
        if letter.len() != 2 {
            continue;
        }

        let volume = format!("\\\\.\\{letter}");
        let volume_wide = wide(&volume);

        let handle = unsafe {
            CreateFileW(
                PCWSTR::from_raw(volume_wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };

        let handle = match handle {
            Ok(handle) => handle,
            Err(_) => {
                let error = unsafe { GetLastError().0 };
                failures.push(format!("{letter}: {}", describe_win32(error)));
                continue;
            }
        };

        // Flushing the volume is the whole of this operation.
        if let Err(_) = unsafe { FlushFileBuffers(handle) } {
            let error = unsafe { GetLastError().0 };
            failures.push(format!("{letter}: {}", describe_win32(error)));
        }

        let _ = unsafe { CloseHandle(handle) };
    }

    if failures.is_empty() {
        success(operation)
    } else {
        failure(
            operation,
            0,
            format!("Some drives could not be flushed. {}", failures.join(" ")),
        )
    }
}

#[cfg(feature = "product")]
fn fixed_drives() -> Result<Vec<String>, String> {
    let mut buffer = vec![0u16; 260];
    let mut length = unsafe { GetLogicalDriveStringsW(Some(buffer.as_mut_slice())) } as usize;

    if length == 0 {
        let error = unsafe { GetLastError().0 };
        return Err(format!(
            "The drive list could not be read: {}",
            describe_win32(error)
        ));
    }

    if length >= buffer.len() {
        buffer = vec![0u16; length + 1];
        length = unsafe { GetLogicalDriveStringsW(Some(buffer.as_mut_slice())) } as usize;
        if length == 0 {
            let error = unsafe { GetLastError().0 };
            return Err(format!(
                "The drive list could not be read: {}",
                describe_win32(error)
            ));
        }
    }

    let mut drives = Vec::new();
    let mut start = 0usize;

    for index in 0..length.min(buffer.len()) {
        if buffer[index] == 0 {
            if index > start {
                let name = String::from_utf16_lossy(&buffer[start..index]);
                let name_wide = wide(&name);
                let kind = unsafe { GetDriveTypeW(PCWSTR::from_raw(name_wide.as_ptr())) };
                if kind == DRIVE_FIXED {
                    drives.push(name);
                }
            }
            start = index + 1;
        }
    }

    Ok(drives)
}

#[cfg(feature = "product")]
fn set_memory_list_command(command: i32) -> i32 {
    unsafe {
        NtSetSystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            &command as *const i32 as *const c_void,
            size_of::<i32>() as i32,
        )
    }
}

#[cfg(feature = "product")]
fn privilege_failure(operation: MemoryOperation, privilege: &str) -> Option<OperationOutcome> {
    match try_enable(privilege) {
        Ok(()) => None,
        Err(error) => Some(failure(
            operation,
            error as i32,
            format!(
                "Windows would not enable {}: {}",
                privilege_label(privilege),
                describe_win32(error)
            ),
        )),
    }
}

#[cfg(feature = "product")]
fn privilege_label(privilege: &str) -> &'static str {
    if privilege == PROFILE_SINGLE_PROCESS {
        "the profile single process privilege"
    } else if privilege == INCREASE_QUOTA {
        "the adjust memory quotas privilege"
    } else {
        "a required privilege"
    }
}

/// Enables one privilege on the current process token.
///
/// `AdjustTokenPrivileges` returns success even when it enabled nothing, so the thread's
/// last error is checked as well. Missing that check is how an application ends up
/// reporting a privilege failure as a permission problem somewhere else.
#[cfg(feature = "product")]
fn try_enable(privilege: &str) -> Result<(), u32> {
    let mut token = HANDLE::default();

    if let Err(_) = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    } {
        return Err(unsafe { GetLastError().0 });
    }

    let result = (|| -> Result<(), u32> {
        let mut luid = windows::Win32::Foundation::LUID::default();
        let privilege_wide = wide(privilege);

        if let Err(_) = unsafe {
            LookupPrivilegeValueW(
                PCWSTR::null(),
                PCWSTR::from_raw(privilege_wide.as_ptr()),
                &mut luid,
            )
        } {
            return Err(unsafe { GetLastError().0 });
        }

        let state = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        if let Err(_) = unsafe { AdjustTokenPrivileges(token, false, Some(&state), 0, None, None) }
        {
            return Err(unsafe { GetLastError().0 });
        }

        let error = unsafe { GetLastError().0 };

        if error == ERROR_NOT_ALL_ASSIGNED.0 || error == ERROR_NO_SUCH_PRIVILEGE {
            return Err(error);
        }

        Ok(())
    })();

    let _ = unsafe { CloseHandle(token) };
    result
}

#[cfg(feature = "product")]
fn from_status(operation: MemoryOperation, status: i32) -> OperationOutcome {
    if status == 0 {
        success(operation)
    } else {
        failure(operation, status, describe_nt_status(status))
    }
}

#[cfg(feature = "product")]
fn success(operation: MemoryOperation) -> OperationOutcome {
    OperationOutcome::success(operation)
}

#[cfg(feature = "product")]
fn failure(operation: MemoryOperation, code: i32, message: String) -> OperationOutcome {
    OperationOutcome::failure(operation, code, message)
}

#[cfg(feature = "product")]
fn win32_failure(operation: MemoryOperation, message: &str, error: u32) -> OperationOutcome {
    failure(
        operation,
        error as i32,
        format!("{message}: {}", describe_win32(error)),
    )
}

#[cfg(feature = "product")]
fn describe_nt_status(status: i32) -> String {
    let value = status as u32;

    match value {
        0xC0000061 => {
            "Windows reported the process does not hold the privilege this operation needs (0xC0000061).".to_string()
        }
        0xC000000D => "Windows rejected the request as invalid (0xC000000D).".to_string(),
        0xC0000023 => {
            "Windows reported the request buffer was the wrong size (0xC0000023).".to_string()
        }
        0xC0000001 => {
            "Windows reported the request failed without saying why (0xC0000001).".to_string()
        }
        _ => format!("Windows returned status 0x{value:08X}."),
    }
}

/// Formats a Win32 error as Windows words plus the number in parentheses, the way the
/// program's reports have always read.
#[cfg(feature = "product")]
pub(crate) fn describe_win32(error: u32) -> String {
    let mut buffer = vec![0u16; 1024];
    let length = unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_OPTIONS(FORMAT_MESSAGE_FROM_SYSTEM.0 | FORMAT_MESSAGE_IGNORE_INSERTS.0),
            None,
            error,
            0,
            PWSTR(buffer.as_mut_ptr()),
            buffer.len() as u32,
            None,
        )
    };

    let message = if length > 0 {
        String::from_utf16_lossy(&buffer[..length as usize])
            .trim()
            .to_string()
    } else {
        format!("Unknown Win32 error")
    };

    format!("{message} ({error})")
}

#[cfg(all(test, feature = "product"))]
mod tests {
    use super::*;

    #[test]
    fn nt_statuses_the_program_expects_get_plain_words() {
        assert!(describe_nt_status(0xC0000061u32 as i32).contains("0xC0000061"));
        assert!(describe_nt_status(0xC000000Du32 as i32).contains("invalid"));
        assert!(describe_nt_status(0xC0000023u32 as i32).contains("wrong size"));
        assert!(describe_nt_status(0xC0000001u32 as i32).contains("0xC0000001"));
        assert!(describe_nt_status(0x1234).contains("0x00001234"));
    }

    #[test]
    fn a_snapshot_never_reports_more_used_than_the_machine_holds() {
        let snapshot = capture_snapshot().expect("Windows always provides memory figures");
        assert!(snapshot.total_physical_bytes > 0);
        assert!(snapshot.available_physical_bytes <= snapshot.total_physical_bytes);
        assert_eq!(
            snapshot.used_physical_bytes(),
            snapshot.total_physical_bytes - snapshot.available_physical_bytes
        );
    }

    #[test]
    fn wide_strings_are_nul_terminated() {
        assert_eq!(wide("ab"), vec!['a' as u16, 'b' as u16, 0]);
    }

    #[test]
    fn protected_process_matching_is_trimmed_and_case_insensitive() {
        let protected = vec![" chrome.exe ".to_string(), "GAME.EXE".to_string()];
        assert!(is_protected_process_name("chrome.exe", &protected));
        assert!(is_protected_process_name(" CHROME.EXE ", &protected));
        assert!(is_protected_process_name("game.exe", &protected));
        assert!(!is_protected_process_name("notepad.exe", &protected));
        assert!(!is_protected_process_name("", &protected));
        assert!(!is_protected_process_name("   ", &protected));
        assert!(!is_protected_process_name("notepad.exe", &[] as &[String]));

        let blank_entries = vec!["".to_string(), "   ".to_string()];
        assert!(!is_protected_process_name("notepad.exe", &blank_entries));
    }

    #[test]
    fn the_executor_keeps_its_protected_names() {
        let executor = WindowsMemoryOperationExecutor::with_protected_process_names(["chrome.exe"]);
        assert_eq!(executor.protected_process_names().len(), 1);
        assert_eq!(executor.protected_process_names()[0], "chrome.exe");
        assert!(WindowsMemoryOperationExecutor::new()
            .protected_process_names()
            .is_empty());
    }

    #[test]
    fn fixed_wide_buffers_stop_at_the_first_nul() {
        let buffer = ['a' as u16, 'b' as u16, 0, 'c' as u16];
        assert_eq!(utf16_buffer_to_string(&buffer), "ab");
        assert_eq!(utf16_buffer_to_string(&[0, 'x' as u16]), "");
    }
}
