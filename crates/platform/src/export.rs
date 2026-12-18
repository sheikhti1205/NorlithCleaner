//! The native Save dialog and atomic local write for exported reports.
//!
//! Nothing here touches the network. `choose_export_path` shows the standard Windows
//! save dialog filtered to the requested format, and `write_report` validates the
//! chosen extension before replacing the destination atomically through a temporary
//! file in the same folder. Cancellation is a normal `ExportError::Cancelled` result;
//! dialog and write failures carry their Windows message so the caller can show them.

use std::ffi::c_void;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use windows::core::{IUnknown, PCWSTR, PWSTR};
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileSaveDialog, IFileSaveDialog, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    SIGDN_FILESYSPATH,
};

/// `RPC_E_CHANGED_MODE`: COM was already initialized in another threading model.
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`.
const HRESULT_CANCELLED: i32 = 0x8007_04C7u32 as i32;
/// `ERROR_CANCELLED` in case a dialog path returns the bare Win32 code.
const ERROR_CANCELLED: i32 = 1223;

/// The local report formats this module can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Json,
}

impl ExportFormat {
    /// The lower-case file extension without a leading dot.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
        }
    }

    /// The filter name shown in the Save dialog.
    pub fn filter_label(self) -> &'static str {
        match self {
            ExportFormat::Csv => "CSV report (*.csv)",
            ExportFormat::Json => "JSON report (*.json)",
        }
    }

    /// The filter pattern shown in the Save dialog.
    pub fn filter_pattern(self) -> &'static str {
        match self {
            ExportFormat::Csv => "*.csv",
            ExportFormat::Json => "*.json",
        }
    }
}

/// Why an export did not produce a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// The user closed or cancelled the Save dialog.
    Cancelled,
    /// The chosen file name does not have the requested export extension.
    UnsupportedExtension(String),
    /// The Save dialog could not be created or failed.
    Dialog(String),
    /// The file could not be written or replaced.
    Write(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Cancelled => formatter.write_str("The export was cancelled."),
            ExportError::UnsupportedExtension(message) => formatter.write_str(message),
            ExportError::Dialog(message) => formatter.write_str(message),
            ExportError::Write(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ExportError {}

/// The export format implied by a path's extension, ignoring case.
pub fn export_format_for_path(path: &Path) -> Option<ExportFormat> {
    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case(ExportFormat::Csv.extension()) {
        Some(ExportFormat::Csv)
    } else if extension.eq_ignore_ascii_case(ExportFormat::Json.extension()) {
        Some(ExportFormat::Json)
    } else {
        None
    }
}

/// Turns a suggested file name into one safe for a Windows file name with the
/// requested extension. Directories and illegal characters are removed or replaced,
/// and a known `.csv`/`.json` ending is replaced with the requested format's ending.
pub fn default_file_name(suggested_name: &str, format: ExportFormat) -> String {
    let leaf = suggested_name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");

    let mut cleaned = String::with_capacity(leaf.len());
    for character in leaf.chars() {
        match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => cleaned.push('-'),
            c if c.is_control() => {}
            other => cleaned.push(other),
        }
    }

    let trimmed = cleaned
        .trim()
        .trim_end_matches(|character| character == ' ' || character == '.');
    let lower = trimmed.to_ascii_lowercase();
    let base = if lower.ends_with(".csv") {
        &trimmed[..trimmed.len() - 4]
    } else if lower.ends_with(".json") {
        &trimmed[..trimmed.len() - 5]
    } else {
        trimmed
    };
    let base = base.trim();
    let base = if base.is_empty() {
        "norlith-report"
    } else {
        base
    };

    format!("{base}.{}", format.extension())
}

/// Checks that `path` has the extension `format` expects, ignoring case.
pub fn validate_export_path(path: &Path, format: ExportFormat) -> Result<(), ExportError> {
    match export_format_for_path(path) {
        Some(found) if found == format => Ok(()),
        Some(found) => Err(ExportError::UnsupportedExtension(format!(
            "The chosen file name ends in .{}; choose a .{} file for this export.",
            found.extension(),
            format.extension()
        ))),
        None => Err(ExportError::UnsupportedExtension(format!(
            "The chosen file name has no usable .{} extension.",
            format.extension()
        ))),
    }
}

/// Writes UTF-8 `contents` to `path`, replacing an existing file atomically.
///
/// The data is first written and flushed to a temporary file beside the destination,
/// then moved over the destination with `MoveFileExW`. The extension is validated
/// before anything is written.
pub fn write_report(path: &Path, format: ExportFormat, contents: &str) -> Result<(), ExportError> {
    validate_export_path(path, format)?;

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp_path = parent.join(format!(".norlith-export-{}.tmp", unique_token()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp_path)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(ExportError::Write(format!(
            "The report could not be written. {error}"
        )));
    }

    let temp_wide = wide(&temp_path.to_string_lossy());
    let destination_wide = wide(&path.to_string_lossy());
    let moved = unsafe {
        MoveFileExW(
            PCWSTR::from_raw(temp_wide.as_ptr()),
            PCWSTR::from_raw(destination_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };

    if moved.is_err() {
        let error = unsafe { GetLastError().0 };
        let _ = fs::remove_file(&temp_path);
        return Err(ExportError::Write(format!(
            "Windows could not replace {}: {}",
            path.display(),
            std::io::Error::from_raw_os_error(error as i32)
        )));
    }

    Ok(())
}

/// Shows the native Save dialog for the format's extension and returns the chosen path.
///
/// The dialog asks before overwriting, requires a filesystem path and validates the
/// returned extension. Cancellation returns `ExportError::Cancelled`.
pub fn choose_export_path(
    suggested_name: &str,
    format: ExportFormat,
) -> Result<PathBuf, ExportError> {
    let _com = ComGuard::initialize()?;

    let dialog: windows::core::Result<IFileSaveDialog> =
        unsafe { CoCreateInstance(&FileSaveDialog, None::<&IUnknown>, CLSCTX_ALL) };
    let dialog = dialog.map_err(|error| {
        ExportError::Dialog(format!(
            "The Save dialog could not be opened. {}",
            describe_hresult(error.code().0)
        ))
    })?;

    let title_wide = wide("Export Norlith Cleaner report");
    let filter_name = wide(format.filter_label());
    let filter_pattern = wide(format.filter_pattern());
    let default_extension = wide(format.extension());
    let default_name = wide(&default_file_name(suggested_name, format));

    let filters = [COMDLG_FILTERSPEC {
        pszName: PCWSTR::from_raw(filter_name.as_ptr()),
        pszSpec: PCWSTR::from_raw(filter_pattern.as_ptr()),
    }];

    unsafe { dialog.SetTitle(PCWSTR::from_raw(title_wide.as_ptr())) }
        .map_err(|error| dialog_error("The Save dialog title could not be set.", error))?;
    unsafe { dialog.SetFileTypes(&filters) }
        .map_err(|error| dialog_error("The Save dialog filters could not be set.", error))?;
    unsafe { dialog.SetFileTypeIndex(1) }
        .map_err(|error| dialog_error("The Save dialog filter could not be selected.", error))?;
    unsafe { dialog.SetDefaultExtension(PCWSTR::from_raw(default_extension.as_ptr())) }.map_err(
        |error| dialog_error("The Save dialog default extension could not be set.", error),
    )?;
    unsafe { dialog.SetFileName(PCWSTR::from_raw(default_name.as_ptr())) }
        .map_err(|error| dialog_error("The Save dialog file name could not be set.", error))?;

    let options = unsafe { dialog.GetOptions() }
        .map_err(|error| dialog_error("The Save dialog options could not be read.", error))?;
    let options = options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
    unsafe { dialog.SetOptions(options) }
        .map_err(|error| dialog_error("The Save dialog options could not be set.", error))?;

    if let Err(error) = unsafe { dialog.Show(None) } {
        let code = error.code().0;
        if code == HRESULT_CANCELLED || code == ERROR_CANCELLED {
            return Err(ExportError::Cancelled);
        }
        return Err(ExportError::Dialog(format!(
            "The Save dialog failed. {}",
            describe_hresult(code)
        )));
    }

    let item = unsafe { dialog.GetResult() }
        .map_err(|error| dialog_error("The Save dialog returned no file.", error))?;
    let display_name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
        .map_err(|error| dialog_error("The chosen file path could not be read.", error))?;
    let path = display_name_to_path(display_name)?;
    validate_export_path(&path, format)?;
    Ok(path)
}

/// Shows the Save dialog and writes `contents` to the chosen path.
///
/// Returns the path that was written so the caller can show where the report went.
pub fn save_report(
    suggested_name: &str,
    format: ExportFormat,
    contents: &str,
) -> Result<PathBuf, ExportError> {
    let path = choose_export_path(suggested_name, format)?;
    write_report(&path, format, contents)?;
    Ok(path)
}

struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn initialize() -> Result<Self, ExportError> {
        let result =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let code = result.0;
        if code >= 0 {
            Ok(Self { uninitialize: true })
        } else if code == RPC_E_CHANGED_MODE {
            // COM is already up on this thread in another model; do not uninitialize it.
            Ok(Self {
                uninitialize: false,
            })
        } else {
            Err(ExportError::Dialog(format!(
                "COM could not be initialized. {}",
                describe_hresult(code)
            )))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

fn display_name_to_path(display_name: PWSTR) -> Result<PathBuf, ExportError> {
    let pointer = display_name.0;
    if pointer.is_null() {
        return Err(ExportError::Dialog(
            "The Save dialog returned no file path.".to_string(),
        ));
    }

    let mut length = 0usize;
    unsafe {
        while *pointer.add(length) != 0 {
            length += 1;
        }
    }
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(pointer, length) });
    unsafe { CoTaskMemFree(Some(pointer as *const c_void)) };

    if text.is_empty() {
        return Err(ExportError::Dialog(
            "The Save dialog returned an empty file path.".to_string(),
        ));
    }

    Ok(PathBuf::from(text))
}

fn dialog_error(action: &str, error: windows::core::Error) -> ExportError {
    ExportError::Dialog(format!("{action} {}", describe_hresult(error.code().0)))
}

fn describe_hresult(code: i32) -> String {
    format!("Windows returned 0x{:08X}.", code as u32)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn unique_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;

    format!("{nanos:016x}{pid:08x}{count:08x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("norlith-export-{tag}-{}", unique_token()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn default_file_names_keep_only_a_safe_leaf_with_the_requested_extension() {
        assert_eq!(default_file_name("report", ExportFormat::Csv), "report.csv");
        assert_eq!(
            default_file_name("report", ExportFormat::Json),
            "report.json"
        );
        assert_eq!(
            default_file_name("report.json", ExportFormat::Json),
            "report.json"
        );
        assert_eq!(
            default_file_name("C:\\Users\\me\\report.json", ExportFormat::Csv),
            "report.csv"
        );
        assert_eq!(
            default_file_name("  bad:name?.txt  ", ExportFormat::Json),
            "bad-name-.txt.json"
        );
        assert_eq!(
            default_file_name("..\\..\\", ExportFormat::Csv),
            "norlith-report.csv"
        );
        assert_eq!(
            default_file_name("   ", ExportFormat::Json),
            "norlith-report.json"
        );
    }

    #[test]
    fn validation_accepts_the_matching_extension_ignoring_case_and_rejects_others() {
        assert_eq!(
            export_format_for_path(Path::new("report.CSV")),
            Some(ExportFormat::Csv)
        );
        assert_eq!(
            export_format_for_path(Path::new("report.json")),
            Some(ExportFormat::Json)
        );
        assert_eq!(export_format_for_path(Path::new("report.txt")), None);
        assert_eq!(export_format_for_path(Path::new("report")), None);

        assert!(validate_export_path(Path::new("report.csv"), ExportFormat::Csv).is_ok());
        assert!(validate_export_path(Path::new("REPORT.CsV"), ExportFormat::Csv).is_ok());
        assert!(validate_export_path(Path::new("report.json"), ExportFormat::Json).is_ok());
        assert!(matches!(
            validate_export_path(Path::new("report.json"), ExportFormat::Csv),
            Err(ExportError::UnsupportedExtension(_))
        ));
        assert!(matches!(
            validate_export_path(Path::new("report"), ExportFormat::Json),
            Err(ExportError::UnsupportedExtension(_))
        ));
        assert!(matches!(
            validate_export_path(Path::new("report.txt"), ExportFormat::Csv),
            Err(ExportError::UnsupportedExtension(_))
        ));
    }

    #[test]
    fn atomic_write_creates_and_replaces_a_report_and_leaves_no_temp_file() {
        let directory = temp_dir("atomic");
        let path = directory.join("report.csv");

        write_report(&path, ExportFormat::Csv, "a,b\r\n1,2\r\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "a,b\r\n1,2\r\n");

        write_report(&path, ExportFormat::Csv, "x,y\r\n3,4\r\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "x,y\r\n3,4\r\n");

        let entries: Vec<String> = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["report.csv".to_string()]);

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn atomic_write_keeps_unicode_text_and_reports_failures() {
        let directory = temp_dir("unicode");
        let path = directory.join("rapport.json");

        write_report(
            &path,
            ExportFormat::Json,
            "{\"range\":\"Dernières — 最近\"}",
        )
        .unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("Dernières — 最近"));

        let wrong_extension = directory.join("rapport.csv");
        assert!(matches!(
            write_report(&wrong_extension, ExportFormat::Json, "{}"),
            Err(ExportError::UnsupportedExtension(_))
        ));
        assert!(!wrong_extension.exists());

        let missing_folder = directory.join("missing").join("report.csv");
        assert!(matches!(
            write_report(&missing_folder, ExportFormat::Csv, "a"),
            Err(ExportError::Write(_))
        ));

        let _ = fs::remove_dir_all(&directory);
    }
}
