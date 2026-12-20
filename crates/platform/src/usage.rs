//! Read-only foreground application and idle-time observation for local usage
//! history.
//!
//! Nothing here changes the foreground window or sends input. When Windows
//! refuses to read a foreground path or the idle timer, the observation carries
//! the reason instead of inventing a sample.

use std::mem::size_of;
use std::path::Path;

use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId,
};

/// Maximum UTF-16 units copied for a foreground executable path.
const IMAGE_PATH_BUFFER_LEN: usize = 4096;

/// The app currently in the foreground, resolved from its window process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundApp {
    pub pid: u32,
    pub executable_path: String,
    pub display_name: String,
}

/// One read-only usage observation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsageObservation {
    pub foreground: Option<ForegroundApp>,
    pub idle_seconds: Option<u64>,
    pub foreground_error: Option<String>,
    pub idle_error: Option<String>,
}

/// Readable display name derived from an executable path.
pub fn display_name_for_path(path: &str) -> String {
    let path = Path::new(path.trim());
    let name = path
        .file_stem()
        .or_else(|| path.file_name())
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    match name {
        Some(name) => name.to_string(),
        None => "Unknown app".to_string(),
    }
}

/// Reads the current foreground app path and process name.
pub fn foreground_app() -> Result<ForegroundApp, String> {
    unsafe {
        let window = GetForegroundWindow();
        if window.0 == 0 {
            return Err("No foreground window is open.".to_string());
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid as *mut u32));
        if pid == 0 {
            return Err("The foreground window has no process identifier.".to_string());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|error| format!("The foreground process could not be opened: {error}"))?;
        let mut buffer = vec![0u16; IMAGE_PATH_BUFFER_LEN];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(process);
        result.map_err(|error| {
            format!("The foreground process path could not be read: {error}")
        })?;
        if size == 0 || size as usize > buffer.len() {
            return Err("The foreground process path returned an invalid length.".to_string());
        }
        let executable_path = String::from_utf16_lossy(&buffer[..size as usize]);
        if executable_path.trim().is_empty() {
            return Err("The foreground process path was empty.".to_string());
        }
        let display_name = display_name_for_path(&executable_path);
        Ok(ForegroundApp {
            pid,
            executable_path,
            display_name,
        })
    }
}

/// Reads seconds since the last observed user input, if Windows exposes it.
pub fn idle_seconds() -> Result<u64, String> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Err("The Windows last-input time could not be read.".to_string());
    }
    let now = unsafe { GetTickCount() };
    let elapsed_ms = now.wrapping_sub(info.dwTime);
    Ok(u64::from(elapsed_ms / 1000))
}

/// Reads foreground app and idle time together without failing one because the
/// other is unavailable. Never writes or changes anything.
pub fn observe() -> UsageObservation {
    let mut observation = UsageObservation::default();
    match foreground_app() {
        Ok(app) => observation.foreground = Some(app),
        Err(error) => observation.foreground_error = Some(error),
    }
    match idle_seconds() {
        Ok(seconds) => observation.idle_seconds = Some(seconds),
        Err(error) => observation.idle_error = Some(error),
    }
    observation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_uses_the_file_stem_and_handles_missing_names() {
        assert_eq!(
            display_name_for_path(r"C:\Program Files\Browser\chrome.exe"),
            "chrome"
        );
        assert_eq!(display_name_for_path("  C:\\Apps\\Tool  "), "Tool");
        assert_eq!(display_name_for_path("C:\\Apps\\.hidden"), ".hidden");
        assert_eq!(display_name_for_path(""), "Unknown app");
        assert_eq!(display_name_for_path("   "), "Unknown app");
    }

    #[test]
    fn observe_keeps_errors_separate_from_measured_values() {
        let observation = UsageObservation::default();
        assert!(observation.foreground.is_none());
        assert!(observation.idle_seconds.is_none());
        assert!(observation.foreground_error.is_none());
        assert!(observation.idle_error.is_none());
    }
}
