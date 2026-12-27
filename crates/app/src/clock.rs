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

/// Converts Unix seconds to the local calendar parts `(year, month, day, hour,
/// minute, second)`. Returns `None` for negative or unconvertible instants so
/// callers can fall back to UTC arithmetic.
pub fn local_parts_from_unix_seconds(unix_seconds: i64) -> Option<(i64, i64, i64, i64, i64, i64)> {
    if unix_seconds < 0 {
        return None;
    }
    let ticks = filetime_ticks_from_unix_ms((unix_seconds as u64).saturating_mul(1_000));
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&filetime, &mut utc) }.is_err() {
        return None;
    }
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return None;
    }
    Some((
        i64::from(local.wYear),
        i64::from(local.wMonth),
        i64::from(local.wDay),
        i64::from(local.wHour),
        i64::from(local.wMinute),
        i64::from(local.wSecond),
    ))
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

/// Formats an hour/minute pair as the reference's compact 12-hour label,
/// for example `6:46PM` or `12:05AM`.
pub fn format_hhmm_ampm(hour: u16, minute: u16) -> String {
    let hour = hour % 24;
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let display_hour = match hour % 12 {
        0 => 12,
        value => value,
    };
    format!("{display_hour}:{:02}{suffix}", minute % 60)
}

/// Current local time in the compact `6:46PM` form for the music badge.
pub fn local_hhmm_ampm() -> String {
    let (local, _) = local_now();
    format_hhmm_ampm(local.wHour, local.wMinute)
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
    fn compact_clock_label_matches_the_music_reference_shape() {
        assert_eq!(format_hhmm_ampm(18, 46), "6:46PM");
        assert_eq!(format_hhmm_ampm(0, 5), "12:05AM");
        assert_eq!(format_hhmm_ampm(12, 0), "12:00PM");
        assert_eq!(format_hhmm_ampm(9, 7), "9:07AM");
    }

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
