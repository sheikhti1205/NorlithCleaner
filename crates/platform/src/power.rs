//! Battery and AC power state read through the Windows power APIs.
//!
//! The reader reports only what Windows returns. A field Windows does not
//! report stays `None`, so the telemetry layer can label it unavailable with a
//! reason instead of inventing a number. Nothing here is product-only, so the
//! diagnostic build reads the same values.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::System::Power::{
    CallNtPowerInformation, GetSystemPowerStatus, SystemBatteryState, SYSTEM_BATTERY_STATE,
    SYSTEM_POWER_STATUS,
};

/// The value Windows uses for an unknown battery lifetime, in seconds.
const UNKNOWN_LIFETIME: u32 = u32::MAX;

/// Raw battery and AC state from Windows. A field is `None` when Windows did
/// not report a usable value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PowerSnapshot {
    /// Whether AC power is connected.
    pub ac_online: Option<bool>,
    /// Whether a battery is present.
    pub battery_present: Option<bool>,
    /// Whether the battery is charging.
    pub charging: Option<bool>,
    /// Charge level in percent, 0..=100.
    pub percent: Option<f64>,
    /// Power flow magnitude in watts, when Windows reports a rate.
    pub rate_watts: Option<f64>,
    /// Windows' own remaining-time reading in seconds.
    pub remaining_seconds: Option<f64>,
    /// Full-charge capacity in milliwatt-hours, when Windows reports it.
    pub full_charge_capacity_mwh: Option<f64>,
    /// Design capacity in milliwatt-hours, when a reliable API exposes it.
    pub design_capacity_mwh: Option<f64>,
    /// Why the power status call failed, if it did.
    pub error: Option<String>,
}

/// Reads the current AC, battery and charge state.
pub fn read_power() -> PowerSnapshot {
    let mut status = SYSTEM_POWER_STATUS::default();
    if let Err(error) = unsafe { GetSystemPowerStatus(&mut status) } {
        return PowerSnapshot {
            error: Some(format!(
                "The Windows power status could not be read: {error}"
            )),
            ..PowerSnapshot::default()
        };
    }

    let ac_online = interpret_ac_line(status.ACLineStatus);
    let (battery_present, charging) = interpret_battery_flag(status.BatteryFlag);
    let percent = interpret_percent(status.BatteryLifePercent);
    let remaining_seconds = if status.BatteryLifeTime == UNKNOWN_LIFETIME {
        None
    } else {
        Some(status.BatteryLifeTime as f64)
    };

    // SYSTEM_BATTERY_STATE layout is fixed by the Windows ABI. The call fills
    // zeros on failure, which reads as no capacity or rate rather than a value.
    let mut battery_state = SYSTEM_BATTERY_STATE::default();
    unsafe {
        let _ = CallNtPowerInformation(
            SystemBatteryState,
            None,
            0,
            Some(&mut battery_state as *mut SYSTEM_BATTERY_STATE as *mut c_void),
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        );
    }

    let rate_watts = if battery_state.Rate > 0 {
        Some(battery_state.Rate as f64 / 1000.0)
    } else {
        None
    };
    let full_charge_capacity_mwh = if battery_state.MaxCapacity > 0 {
        Some(battery_state.MaxCapacity as f64)
    } else {
        None
    };

    PowerSnapshot {
        ac_online,
        battery_present,
        charging,
        percent,
        rate_watts,
        remaining_seconds,
        full_charge_capacity_mwh,
        // The standard power API does not expose the design capacity.
        design_capacity_mwh: None,
        error: None,
    }
}

fn interpret_ac_line(raw: u8) -> Option<bool> {
    match raw {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn interpret_battery_flag(raw: u8) -> (Option<bool>, Option<bool>) {
    if raw == 128 {
        return (Some(false), None);
    }
    if raw == 255 {
        return (None, None);
    }
    (Some(true), Some((raw & 8) != 0))
}

fn interpret_percent(raw: u8) -> Option<f64> {
    if raw <= 100 {
        Some(raw as f64)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{interpret_ac_line, interpret_battery_flag, interpret_percent};

    #[test]
    fn ac_line_values_map_to_known_states_only() {
        assert_eq!(interpret_ac_line(0), Some(false));
        assert_eq!(interpret_ac_line(1), Some(true));
        assert_eq!(interpret_ac_line(255), None);
        assert_eq!(interpret_ac_line(7), None);
    }

    #[test]
    fn battery_flag_separates_no_battery_unknown_and_charging() {
        assert_eq!(interpret_battery_flag(128), (Some(false), None));
        assert_eq!(interpret_battery_flag(255), (None, None));
        assert_eq!(interpret_battery_flag(8), (Some(true), Some(true)));
        assert_eq!(interpret_battery_flag(9), (Some(true), Some(true)));
        assert_eq!(interpret_battery_flag(1), (Some(true), Some(false)));
    }

    #[test]
    fn percent_rejects_the_unknown_sentinel() {
        assert_eq!(interpret_percent(0), Some(0.0));
        assert_eq!(interpret_percent(100), Some(100.0));
        assert_eq!(interpret_percent(101), None);
        assert_eq!(interpret_percent(255), None);
    }
}
