//! Local time formatting for the tray tooltip and the self-check summary.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{
    FileTimeToSystemTime, GetTimeZoneInformation, SystemTimeToTzSpecificLocalTime,
    TIME_ZONE_INFORMATION,
};

/// Difference between the Windows FILETIME epoch (1601) and Unix (1970), in
/// 100-nanosecond ticks.
const WINDOWS_TO_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// Formats a Unix millisecond instant in the user's local timezone.
fn filetime_ticks_from_unix_ms(unix_ms: u64) -> u64 {
    unix_ms
        .saturating_mul(10_000)
        .saturating_add(WINDOWS_TO_UNIX_EPOCH_TICKS)
}

pub fn local_timestamp_ms(unix_ms: u64) -> String {
    let ticks = filetime_ticks_from_unix_ms(unix_ms);
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&filetime, &mut utc) }.is_err() {
        return format_system_time(utc);
    }
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return format_system_time(utc);
    }
    format_system_time(local)
}

fn format_system_time(time: SYSTEMTIME) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

fn local_now() -> (SYSTEMTIME, i32) {
    unsafe {
        let local = GetLocalTime();
        let mut zone = TIME_ZONE_INFORMATION::default();
        let kind = GetTimeZoneInformation(&mut zone);

        let extra = if kind == 2 {
            zone.DaylightBias
        } else {
            zone.StandardBias
        };

        // Windows reports the bias as minutes to add to local time to reach UTC.
        let offset_minutes = -(zone.Bias + extra);
        (local, offset_minutes)
    }
}

pub fn local_hhmm() -> String {
    let (local, _) = local_now();
    format!("{:02}:{:02}", local.wHour, local.wMinute)
}

pub fn timestamp_line() -> String {
    let (local, offset_minutes) = local_now();
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let total = offset_minutes.abs();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {sign}{:02}:{:02}",
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
        local.wSecond,
        total / 60,
        total % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_timestamp_renders_local_date_and_time_without_utc_label() {
        let time = SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 19,
            wHour: 20,
            wMinute: 7,
            wSecond: 41,
            ..Default::default()
        };
        assert_eq!(format_system_time(time), "2026-12-19 20:07:41");
        assert_eq!(filetime_ticks_from_unix_ms(0), WINDOWS_TO_UNIX_EPOCH_TICKS);
        assert_eq!(
            filetime_ticks_from_unix_ms(1_000),
            WINDOWS_TO_UNIX_EPOCH_TICKS + 10_000_000
        );
        let epoch = local_timestamp_ms(0);
        assert!(
            epoch.starts_with("1970-01-01") || epoch.starts_with("1969-12-31"),
            "{epoch}"
        );
        let text = local_timestamp_ms(1_797_689_258_087);
        assert_eq!(text.len(), 19);
        assert!(
            text.starts_with("2026-12-19") || text.starts_with("2026-12-20"),
            "{text}"
        );
        assert!(!text.contains("UTC"));
    }
}
