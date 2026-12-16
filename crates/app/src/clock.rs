//! Local time formatting for the tray tooltip and the self-check summary.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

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
