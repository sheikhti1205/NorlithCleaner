//! Battery and AC power state read through the Windows power APIs.
//!
//! The reader reports only what Windows returns. A field Windows does not
//! report stays `None`, so the telemetry layer can label it unavailable with a
//! reason instead of inventing a number. Nothing here is product-only, so the
//! diagnostic build reads the same values.

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Power::{
    BatteryInformation, CallNtPowerInformation, GetSystemPowerStatus, SystemBatteryState,
    BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION, GUID_DEVICE_BATTERY,
    IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_TAG, SYSTEM_BATTERY_STATE,
    SYSTEM_POWER_STATUS,
};
use windows::Win32::System::IO::DeviceIoControl;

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
    /// Battery cycle count, when the battery device reports it.
    pub cycle_count: Option<f64>,
    /// Why the power status call failed, if it did.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
struct BatteryStaticInfo {
    designed_capacity_mwh: Option<f64>,
    full_charged_capacity_mwh: Option<f64>,
    cycle_count: Option<f64>,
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

    let rate_watts = interpret_rate_watts(battery_state.Rate);
    let static_info = query_battery_information();
    let (full_charge_capacity_mwh, design_capacity_mwh) =
        choose_battery_capacities(battery_state.MaxCapacity, &static_info);

    PowerSnapshot {
        ac_online,
        battery_present,
        charging,
        percent,
        rate_watts,
        remaining_seconds,
        full_charge_capacity_mwh,
        design_capacity_mwh,
        cycle_count: static_info.cycle_count,
        error: None,
    }
}

/// Windows reports the battery rate as a signed milliwatt value in a u32 field.
/// Decode the sign, reject impossible powers, and return the magnitude in watts.
fn interpret_rate_watts(raw_rate: u32) -> Option<f64> {
    let signed = raw_rate as i32;
    let watts = f64::from(signed.unsigned_abs()) / 1000.0;
    if watts.is_finite() && watts > 0.01 && watts <= 500.0 {
        Some(watts)
    } else {
        None
    }
}

fn query_battery_information() -> BatteryStaticInfo {
    unsafe {
        let device_info_set = match SetupDiGetClassDevsW(
            Some(&GUID_DEVICE_BATTERY),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        ) {
            Ok(handle) => handle,
            Err(_) => return BatteryStaticInfo::default(),
        };
        let mut info = BatteryStaticInfo::default();
        let mut interface_index = 0u32;
        while info.designed_capacity_mwh.is_none()
            && info.full_charged_capacity_mwh.is_none()
            && info.cycle_count.is_none()
        {
            let mut interface_data = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(
                device_info_set,
                None,
                &GUID_DEVICE_BATTERY,
                interface_index,
                &mut interface_data,
            )
            .is_err()
            {
                break;
            }
            interface_index += 1;
            let mut required = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                device_info_set,
                &interface_data,
                None,
                0,
                Some(&mut required),
                None,
            );
            if required < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
                continue;
            }
            let mut detail_buffer = vec![0u8; required as usize];
            let detail = detail_buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                device_info_set,
                &interface_data,
                Some(detail),
                required,
                None,
                None,
            )
            .is_err()
            {
                continue;
            }
            let path = PCWSTR::from_raw(detail_buffer.as_ptr().add(4) as *const u16);
            let handle = match CreateFileW(
                path,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) {
                Ok(handle) => handle,
                Err(_) => continue,
            };
            info = query_battery_device(handle);
            let _ = CloseHandle(handle);
        }
        let _ = SetupDiDestroyDeviceInfoList(device_info_set);
        info
    }
}

unsafe fn query_battery_device(handle: windows::Win32::Foundation::HANDLE) -> BatteryStaticInfo {
    let mut timeout = 0u32;
    let mut tag = 0u32;
    let mut returned = 0u32;
    if DeviceIoControl(
        handle,
        IOCTL_BATTERY_QUERY_TAG,
        Some(&timeout as *const u32 as *const c_void),
        size_of::<u32>() as u32,
        Some(&mut tag as *mut u32 as *mut c_void),
        size_of::<u32>() as u32,
        Some(&mut returned),
        None,
    )
    .is_err()
        || tag == 0
    {
        return BatteryStaticInfo::default();
    }
    let query = BATTERY_QUERY_INFORMATION {
        BatteryTag: tag,
        InformationLevel: BatteryInformation,
        AtRate: 0,
    };
    let mut battery = BATTERY_INFORMATION::default();
    if DeviceIoControl(
        handle,
        IOCTL_BATTERY_QUERY_INFORMATION,
        Some(&query as *const BATTERY_QUERY_INFORMATION as *const c_void),
        size_of::<BATTERY_QUERY_INFORMATION>() as u32,
        Some(&mut battery as *mut BATTERY_INFORMATION as *mut c_void),
        size_of::<BATTERY_INFORMATION>() as u32,
        Some(&mut returned),
        None,
    )
    .is_err()
    {
        return BatteryStaticInfo::default();
    }
    interpret_battery_information(&battery)
}

fn choose_battery_capacities(
    max_capacity: u32,
    static_info: &BatteryStaticInfo,
) -> (Option<f64>, Option<f64>) {
    // MaxCapacity is the battery's capacity when new, so it is a design
    // fallback only when the battery device did not report DesignedCapacity.
    let design_capacity = static_info
        .designed_capacity_mwh
        .or_else(|| (max_capacity > 0).then_some(f64::from(max_capacity)));
    (static_info.full_charged_capacity_mwh, design_capacity)
}

fn interpret_battery_information(battery: &BATTERY_INFORMATION) -> BatteryStaticInfo {
    let cycle_count = (battery.CycleCount > 0).then_some(f64::from(battery.CycleCount));
    // Relative-capacity batteries report in firmware-specific units, not mWh.
    if battery.Capabilities & windows::Win32::System::Power::BATTERY_CAPACITY_RELATIVE != 0 {
        return BatteryStaticInfo {
            designed_capacity_mwh: None,
            full_charged_capacity_mwh: None,
            cycle_count,
        };
    }
    BatteryStaticInfo {
        designed_capacity_mwh: (battery.DesignedCapacity > 0)
            .then_some(f64::from(battery.DesignedCapacity)),
        full_charged_capacity_mwh: (battery.FullChargedCapacity > 0)
            .then_some(f64::from(battery.FullChargedCapacity)),
        cycle_count,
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
    use super::{
        choose_battery_capacities, interpret_ac_line, interpret_battery_flag,
        interpret_battery_information, interpret_percent, interpret_rate_watts,
        BatteryStaticInfo,
    };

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

    #[test]
    fn signed_battery_rate_is_decoded_in_watts_and_bounded() {
        assert_eq!(interpret_rate_watts(12_500), Some(12.5));
        assert_eq!(interpret_rate_watts(0xFFFF_D0C0), Some(12.096));
        assert_eq!(interpret_rate_watts(0), None);
        assert_eq!(interpret_rate_watts(u32::MAX), None);
        assert_eq!(interpret_rate_watts(900_000), None);
    }

    #[test]
    fn battery_information_keeps_real_capacities_and_rejects_relative_units() {
        let absolute = windows::Win32::System::Power::BATTERY_INFORMATION {
            DesignedCapacity: 60_000,
            FullChargedCapacity: 48_000,
            CycleCount: 120,
            ..Default::default()
        };
        let info = interpret_battery_information(&absolute);
        assert_eq!(info.designed_capacity_mwh, Some(60_000.0));
        assert_eq!(info.full_charged_capacity_mwh, Some(48_000.0));
        assert_eq!(info.cycle_count, Some(120.0));

        let relative = windows::Win32::System::Power::BATTERY_INFORMATION {
            Capabilities: windows::Win32::System::Power::BATTERY_CAPACITY_RELATIVE,
            DesignedCapacity: 100,
            FullChargedCapacity: 80,
            CycleCount: 12,
            ..Default::default()
        };
        let info = interpret_battery_information(&relative);
        assert_eq!(info.designed_capacity_mwh, None);
        assert_eq!(info.full_charged_capacity_mwh, None);
        assert_eq!(info.cycle_count, Some(12.0));
    }

    #[test]
    fn battery_capacities_prefer_device_full_charge_and_fall_back_for_design() {
        let device = BatteryStaticInfo {
            designed_capacity_mwh: Some(60_000.0),
            full_charged_capacity_mwh: Some(42_000.0),
            cycle_count: Some(300.0),
        };
        let (full, design) = choose_battery_capacities(50_000, &device);
        assert_eq!(full, Some(42_000.0));
        assert_eq!(design, Some(60_000.0));

        let fallback = BatteryStaticInfo {
            designed_capacity_mwh: None,
            full_charged_capacity_mwh: Some(42_000.0),
            cycle_count: None,
        };
        let (full, design) = choose_battery_capacities(50_000, &fallback);
        assert_eq!(full, Some(42_000.0));
        assert_eq!(design, Some(50_000.0));

        let relative = BatteryStaticInfo::default();
        assert_eq!(choose_battery_capacities(0, &relative), (None, None));
    }
}
