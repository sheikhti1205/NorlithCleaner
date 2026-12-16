//! Writes a description of the program's state that someone can paste into a bug report.
//! It deliberately contains no user name, computer name, path, or list of running programs.

use std::fmt::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::memory::{MemoryDisplay, MemorySnapshot};
use crate::operations::{CleanupReport, MemoryOperationCatalog};
use crate::settings::CleanerSettings;

/// Everything a diagnostics report is built from.
#[derive(Debug, Clone)]
pub struct DiagnosticsInput {
    pub app_version: String,
    pub operating_system: String,
    pub operating_system_version: String,
    pub architecture: String,
    pub runtime_version: String,
    pub settings: CleanerSettings,
    pub auto_start_state: String,
    pub memory: Option<MemorySnapshot>,
    pub last_run: Option<CleanupReport>,
    pub generated_at: SystemTime,
}

/// Writes the plain-text report.
pub fn build_report(input: &DiagnosticsInput) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "Norlith Cleaner diagnostics");
    let _ = writeln!(
        text,
        "Generated: {}",
        format_utc_timestamp(input.generated_at)
    );
    let _ = writeln!(text);

    let _ = writeln!(text, "Program");
    let _ = writeln!(text, "  Version: {}", input.app_version);
    let _ = writeln!(text, "  Operating system: {}", input.operating_system);
    let _ = writeln!(text, "  Build: {}", input.operating_system_version);
    let _ = writeln!(text, "  Architecture: {}", input.architecture);
    let _ = writeln!(text, "  Runtime: {}", input.runtime_version);
    let _ = writeln!(text, "  Theme: {}", input.settings.theme);
    let _ = writeln!(text);

    let _ = writeln!(text, "Selection");
    let _ = writeln!(
        text,
        "  {} of {} operations",
        input.settings.operations.len(),
        MemoryOperationCatalog::all().len()
    );

    for operation in &input.settings.operations {
        let _ = writeln!(
            text,
            "  - {}",
            MemoryOperationCatalog::get_info(*operation).display_name
        );
    }

    let _ = writeln!(
        text,
        "  Start with Windows (saved): {}",
        yes_no(input.settings.run_at_logon)
    );
    let _ = writeln!(
        text,
        "  Sign-in registration (machine): {}",
        input.auto_start_state
    );
    let _ = writeln!(text);

    let _ = writeln!(text, "Memory at the time of this report");
    if let Some(memory) = input.memory {
        let _ = writeln!(
            text,
            "  Total: {}",
            MemoryDisplay::format_bytes(memory.total_physical_bytes)
        );
        let _ = writeln!(
            text,
            "  In use: {}",
            MemoryDisplay::format_bytes(memory.used_physical_bytes())
        );
        let _ = writeln!(
            text,
            "  Available: {}",
            MemoryDisplay::format_bytes(memory.available_physical_bytes)
        );
        let _ = writeln!(
            text,
            "  Committed: {} of {}",
            MemoryDisplay::format_bytes(memory.commit_charge_bytes),
            MemoryDisplay::format_bytes(memory.commit_limit_bytes)
        );
    } else {
        let _ = writeln!(text, "  Could not be read.");
    }
    let _ = writeln!(text);

    if let Some(run) = &input.last_run {
        let _ = writeln!(text, "Last cleanup");
        let _ = writeln!(text, "  Started: {}", format_utc_timestamp(run.started_at));
        let _ = writeln!(text, "  Took: {}", describe_duration(run.duration()));
        let _ = writeln!(
            text,
            "  Available memory: {} to {}",
            MemoryDisplay::format_bytes(run.before.available_physical_bytes),
            MemoryDisplay::format_bytes(run.after.available_physical_bytes)
        );

        for outcome in &run.outcomes {
            let name = MemoryOperationCatalog::get_info(outcome.operation).display_name;
            if outcome.succeeded {
                let _ = writeln!(text, "  - {name}: completed");
            } else if outcome.native_error_code != 0 {
                let _ = writeln!(
                    text,
                    "  - {name}: failed (code 0x{:08X})",
                    outcome.native_error_code as u32
                );
            } else {
                let _ = writeln!(text, "  - {name}: failed");
            }
        }
    } else {
        let _ = writeln!(text, "Last cleanup");
        let _ = writeln!(text, "  None since the program started.");
    }

    text
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn describe_duration(duration: Duration) -> String {
    let seconds = duration.as_secs_f64();
    if seconds < 1.0 {
        format!("{:.0} ms", duration.as_secs_f64() * 1000.0)
    } else {
        format!("{seconds:.1} s")
    }
}

/// Formats a time as `YYYY-MM-DD HH:MM:SSZ`, the invariant round-trip shape the original
/// report used.
pub fn format_utc_timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);

    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let hour = second_of_day / 3600;
    let minute = (second_of_day % 3600) / 60;
    let second = second_of_day % 60;

    let (year, month, day) = civil_from_days(days);

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's civil-from-days algorithm, with days counted from 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemorySnapshot;
    use crate::operations::{CleanupReport, MemoryOperation, OperationOutcome};
    use crate::settings::{AppTheme, CleanerSettings};

    fn input() -> DiagnosticsInput {
        DiagnosticsInput {
            app_version: "1.2.3".to_string(),
            operating_system: "Microsoft Windows 11".to_string(),
            operating_system_version: "10.0.26100.0".to_string(),
            architecture: "x64".to_string(),
            runtime_version: "Rust".to_string(),
            settings: CleanerSettings {
                operations: vec![MemoryOperation::LowPriorityStandbyList],
                run_at_logon: false,
                theme: AppTheme::System,
                close_to_tray: false,
                ..CleanerSettings::default_settings()
            },
            auto_start_state: "Not registered.".to_string(),
            memory: Some(snapshot(8_000)),
            last_run: None,
            generated_at: UNIX_EPOCH,
        }
    }

    fn snapshot(available: u64) -> MemorySnapshot {
        MemorySnapshot {
            total_physical_bytes: 16_000,
            available_physical_bytes: available,
            commit_limit_bytes: 20_000,
            commit_charge_bytes: 9_000,
            captured_at: UNIX_EPOCH,
        }
    }

    #[test]
    fn report_states_the_version_os_and_selection() {
        let text = build_report(&input());
        assert!(text.contains("Version: 1.2.3"));
        assert!(text.contains("Build: 10.0.26100.0"));
        assert!(text.contains("Standby list, low priority"));
        assert!(text.contains("Start with Windows (saved): no"));
        assert!(text.contains("None since the program started."));
    }

    #[test]
    fn a_failed_operation_appears_with_the_code_the_call_returned() {
        let mut value = input();
        value.last_run = Some(CleanupReport {
            before: snapshot(1_000),
            after: snapshot(1_200),
            outcomes: vec![OperationOutcome {
                operation: MemoryOperation::StandbyList,
                succeeded: false,
                duration: Duration::from_millis(4),
                native_error_code: 0xC0000022u32 as i32,
                failure_message: Some("The operation was refused.".to_string()),
            }],
            started_at: UNIX_EPOCH,
            finished_at: UNIX_EPOCH + Duration::from_secs(1),
        });

        let text = build_report(&value);
        assert!(text.contains("Standby list, all: failed (code 0xC0000022)"));
    }

    #[test]
    fn the_report_leaves_out_a_failure_message_that_names_a_path() {
        let mut value = input();
        value.last_run = Some(CleanupReport {
            before: snapshot(1_000),
            after: snapshot(1_200),
            outcomes: vec![OperationOutcome {
                operation: MemoryOperation::StandbyList,
                succeeded: false,
                duration: Duration::from_millis(4),
                native_error_code: 0xC0000022u32 as i32,
                failure_message: Some(
                    r"C:\Users\jdoe\AppData\Local\Norlith Cleaner\settings.json was refused."
                        .to_string(),
                ),
            }],
            started_at: UNIX_EPOCH,
            finished_at: UNIX_EPOCH + Duration::from_secs(1),
        });

        let text = build_report(&value);
        assert!(!text.to_lowercase().contains("c:\\users"));
        assert!(!text.to_lowercase().contains("jdoe"));
        assert!(text.contains("Standby list, all: failed (code 0xC0000022)"));
    }

    #[test]
    fn timestamps_format_in_utc() {
        assert_eq!(format_utc_timestamp(UNIX_EPOCH), "1970-01-01 00:00:00Z");
        let time = UNIX_EPOCH + Duration::from_secs(1_702_598_400);
        assert_eq!(format_utc_timestamp(time), "2023-12-15 00:00:00Z");
    }
}
