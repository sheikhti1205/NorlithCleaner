//! Reads the machine and program facts a diagnostics report is made of.
//!
//! Only facts that describe the program and the operating system are read. The user name,
//! the computer name and the list of running programs are deliberately not collected,
//! because a report is meant to be safe to paste in public.

use norlith_core::diagnostics::DiagnosticsInput;
use norlith_core::memory::MemorySnapshot;
use norlith_core::operations::CleanupReport;
use norlith_core::settings::CleanerSettings;

/// The version this crate was built at, without a source revision suffix.
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[repr(C)]
struct RtlOsVersionInfoW {
    os_version_info_size: u32,
    major_version: u32,
    minor_version: u32,
    build_number: u32,
    platform_id: u32,
    csd_version: [u16; 128],
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlGetVersion(version_information: *mut RtlOsVersionInfoW) -> i32;
}

/// Major, minor and build number of the operating system, from `RtlGetVersion`.
pub fn windows_version() -> (u32, u32, u32) {
    let mut info = RtlOsVersionInfoW {
        os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
        major_version: 10,
        minor_version: 0,
        build_number: 0,
        platform_id: 0,
        csd_version: [0; 128],
    };

    let status = unsafe { RtlGetVersion(&mut info) };

    if status == 0 {
        (info.major_version, info.minor_version, info.build_number)
    } else {
        (10, 0, 0)
    }
}

/// The operating system as it describes itself.
pub fn operating_system() -> String {
    let (_, _, build) = windows_version();
    if build >= 22000 {
        "Microsoft Windows 11".to_string()
    } else {
        "Microsoft Windows 10".to_string()
    }
}

/// The operating system version in the four-part shape the report has always used.
pub fn operating_system_version() -> String {
    let (major, minor, build) = windows_version();
    format!("{major}.{minor}.{build}.0")
}

/// The architecture this copy of the program runs on.
pub fn architecture() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "x64".to_string(),
        "aarch64" => "arm64".to_string(),
        "x86" => "x86".to_string(),
        other => other.to_string(),
    }
}

/// The runtime the program is running on.
pub fn runtime_version() -> String {
    "Rust".to_string()
}

/// Builds the facts a diagnostics report is written from.
pub fn diagnostics_input(
    settings: CleanerSettings,
    auto_start_state: String,
    memory: Option<MemorySnapshot>,
    last_run: Option<CleanupReport>,
) -> DiagnosticsInput {
    DiagnosticsInput {
        app_version: app_version(),
        operating_system: operating_system(),
        operating_system_version: operating_system_version(),
        architecture: architecture(),
        runtime_version: runtime_version(),
        settings,
        auto_start_state,
        memory,
        last_run,
        generated_at: std::time::SystemTime::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::startup::is_supported_windows_build;

    #[test]
    fn this_machine_is_windows_eleven_or_later() {
        let (major, minor, build) = windows_version();
        assert_eq!((major, minor), (10, 0));
        assert!(is_supported_windows_build(build as i32));
        assert!(operating_system_version().starts_with("10.0."));
        assert!(operating_system_version().ends_with(".0"));
    }

    #[test]
    fn architecture_uses_windowsshort_names() {
        assert!(matches!(
            architecture().as_str(),
            "x64" | "arm64" | "x86" | "arm"
        ));
    }

    #[test]
    fn the_report_facts_name_no_user_or_computer() {
        let input = diagnostics_input(
            CleanerSettings::default_settings(),
            "Not registered.".to_string(),
            None,
            None,
        );
        let report = norlith_core::diagnostics::build_report(&input);
        assert!(!report.to_lowercase().contains("c:\\users"));
        assert!(!report.contains("SheikhTi"));
    }
}
