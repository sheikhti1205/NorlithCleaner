//! Generic, read-only discovery of neural processing units (NPUs).
//!
//! Two independent Windows sources are combined:
//!
//! 1. Plug and Play devices in the documented `ComputeAccelerator` device
//!    setup class, read through SetupAPI and the driver registry key.
//! 2. DXCore adapters carrying the documented NPU hardware-type adapter
//!    attribute, which also expose runtime LUID, memory capacities and adapter
//!    flags.
//!
//! Nothing here assumes a vendor, model, LUID, location or memory size. Every
//! property is optional and stays `None` when Windows does not support or
//! report it.

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
    DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DRV, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY,
    SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID, SPDRP_LOCATION_INFORMATION,
    SP_DEVINFO_DATA,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::DXCore::{
    DXCoreAdapterProperty, DXCoreCreateAdapterFactory, DXCoreHardwareIDParts,
    DedicatedAdapterMemory, DedicatedSystemMemory, DriverDescription, DriverVersion,
    HardwareIDParts, IDXCoreAdapter, IDXCoreAdapterFactory, IDXCoreAdapterList, InstanceLuid,
    IsDetachable, IsHardware, IsIntegrated, SharedSystemMemory,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ,
    REG_VALUE_TYPE,
};

/// Device setup class GUID for `ComputeAccelerator` (devguid.h).
///
/// Microsoft Learn, "MCDM kernel-mode driver implementation guidelines", gives
/// `Class=ComputeAccelerator` and
/// `ClassGuid={F01A9D53-3FF6-48D2-9F97-C8A7004BE10C}`.
const GUID_DEVCLASS_COMPUTE_ACCELERATOR: GUID =
    GUID::from_u128(0xf01a9d53_3ff6_48d2_9f97_c8a7004be10c);

/// DXCore adapter attribute GUID for neural processing units.
///
/// Microsoft Learn, "DXCore adapter attribute GUIDs", lists
/// `DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU` as
/// `0xd46140c4, 0xadd7, 0x451b, 0x9e, 0x56, 0x06, 0xfe, 0x8c, 0x3b, 0x58, 0xed`.
/// The windows 0.101 DXCore bindings do not export this constant, so it is
/// defined locally from the documented value.
const DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU: GUID =
    GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe_8c3b58ed);

/// Upper bound on PnP device entries read from one enumeration.
const MAX_PNP_DEVICES: u32 = 256;
/// Upper bound on DXCore adapters read from one adapter list.
const MAX_DXCORE_ADAPTERS: u32 = 256;
/// Upper bound on characters requested for a SetupAPI identifier.
const MAX_SETUP_STRING_UNITS: usize = 4096;
/// Upper bound on bytes requested for a SetupAPI registry property.
const MAX_SETUP_PROPERTY_BYTES: usize = 64 * 1024;
/// Upper bound on bytes requested for a driver registry value.
const MAX_REGISTRY_VALUE_BYTES: usize = 64 * 1024;
/// Upper bound on bytes requested for a DXCore string property.
const MAX_DXCORE_STRING_BYTES: usize = 16 * 1024;

/// Facts Windows reports for one discovered NPU.
///
/// A field is `None` when its source was unavailable, did not support the
/// property, or returned no usable value. Device names are never invented.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NpuDeviceFacts {
    /// DXCore adapter instance LUID, packed high part in the upper 32 bits.
    pub luid: Option<u64>,
    /// Plug and Play friendly name or device description, falling back to the
    /// DXCore driver description.
    pub device_name: Option<String>,
    /// Driver version from the PnP driver key, falling back to the DXCore
    /// driver version formatted as four 16-bit components.
    pub driver_version: Option<String>,
    /// Driver date string from the PnP driver key.
    pub driver_date: Option<String>,
    /// Driver provider from the PnP driver key.
    pub driver_provider: Option<String>,
    /// PnP location information string.
    pub location: Option<String>,
    /// First PnP hardware ID.
    pub hardware_id: Option<String>,
    /// PnP device instance ID.
    pub instance_id: Option<String>,
    /// DXCore `SharedSystemMemory` capacity in bytes.
    pub shared_system_memory_bytes: Option<u64>,
    /// DXCore `DedicatedAdapterMemory` capacity in bytes.
    pub dedicated_adapter_memory_bytes: Option<u64>,
    /// DXCore `DedicatedSystemMemory` capacity in bytes.
    pub dedicated_system_memory_bytes: Option<u64>,
    /// DXCore `IsIntegrated` flag.
    pub is_integrated: Option<bool>,
    /// DXCore `IsHardware` flag.
    pub is_hardware: Option<bool>,
    /// DXCore `IsDetachable` flag.
    pub is_detachable: Option<bool>,
    /// Engine count. Left `None` unless a runtime exposes a documented
    /// engine-count query; DXCore's `AdapterEngineCount` needs the
    /// `IDXCoreAdapter1::GetPropertyWithInput` contract.
    pub engine_count: Option<u32>,
    /// Enumeration failure that prevented facts from being read for a device
    /// that was otherwise detected. Unsupported properties stay `None`.
    pub error: Option<String>,
}

/// Reads every present NPU with available facts.
///
/// Plug and Play `ComputeAccelerator` devices are matched to DXCore NPU
/// adapters by generic hardware ID parts (vendor/device, then subsystem,
/// subsystem vendor and revision). A single unmatched PnP device and a single
/// DXCore adapter are also paired when either side has no identity parts to
/// compare. Matched DXCore entries come first with their LUID and capacities,
/// with PnP fields merged in (PnP text fields win where both report a value);
/// unmatched PnP devices follow without a LUID. If no NPU is present, or
/// DXCore is unavailable, the result is empty rather than fabricated.
pub fn read_npu_devices() -> Vec<NpuDeviceFacts> {
    let pnp_devices = read_pnp_npu_devices();
    match read_dxcore_npu_devices() {
        Ok(dxcore_devices) => merge_npu_sources(pnp_devices, dxcore_devices),
        Err(error) => {
            let mut devices = pnp_devices;
            for device in &mut devices {
                if device.error.is_none() {
                    device.error = Some(error.clone());
                }
            }
            devices
        }
    }
}

/// Reads the facts for a single NPU matching a packed LUID.
pub fn read_npu_by_luid(luid: u64) -> Option<NpuDeviceFacts> {
    read_npu_devices()
        .into_iter()
        .find(|device| device.luid == Some(luid))
}

/// Packs the low and high parts of a Windows LUID into one `u64`.
pub const fn luid_parts_to_u64(low_part: u32, high_part: i32) -> u64 {
    ((high_part as u32 as u64) << 32) | low_part as u64
}

/// Unpacks a packed LUID into its low and high parts.
pub const fn luid_u64_to_parts(luid: u64) -> (u32, i32) {
    (luid as u32, (luid >> 32) as u32 as i32)
}

fn luid_to_u64(luid: LUID) -> u64 {
    luid_parts_to_u64(luid.LowPart, luid.HighPart)
}

/// Maps DXCore classifier answers onto the discrete-GPU question.
///
/// `Some(true)` means a hardware adapter DXCore reports as not integrated,
/// `Some(false)` means a hardware adapter DXCore reports as integrated, and
/// `None` means Windows did not answer either property well enough to classify
/// the adapter. No vendor, device, name or memory-size fallback is applied.
pub fn classify_discrete_gpu(
    is_hardware: Option<bool>,
    is_integrated: Option<bool>,
) -> Option<bool> {
    match (is_hardware, is_integrated) {
        (Some(true), Some(false)) => Some(true),
        (Some(true), Some(true)) => Some(false),
        _ => None,
    }
}

/// Classifies adapters by their packed runtime LUIDs using DXCore.
///
/// The result matches the order of `luids`. Any adapter DXCore cannot open,
/// validate or answer for stays `None`; `Some(false)` marks an integrated
/// hardware adapter and `Some(true)` a discrete hardware adapter.
pub fn read_dxcore_discrete_classifications(luids: &[u64]) -> Vec<Option<bool>> {
    if luids.is_empty() {
        return Vec::new();
    }
    // SAFETY: DXCoreCreateAdapterFactory creates a new COM interface and takes
    // no caller pointers.
    let factory: IDXCoreAdapterFactory =
        match unsafe { DXCoreCreateAdapterFactory::<IDXCoreAdapterFactory>() } {
            Ok(factory) => factory,
            Err(_) => return vec![None; luids.len()],
        };
    luids
        .iter()
        .map(|luid| {
            let (low, high) = luid_u64_to_parts(*luid);
            let luid_value = LUID {
                LowPart: low,
                HighPart: high,
            };
            // SAFETY: factory is live and luid_value stays valid for the call.
            let adapter: IDXCoreAdapter = match unsafe {
                factory.GetAdapterByLuid::<IDXCoreAdapter>(&luid_value as *const LUID)
            } {
                Ok(adapter) => adapter,
                Err(_) => return None,
            };
            // SAFETY: adapter is a live COM interface and IsValid only inspects it.
            if !unsafe { adapter.IsValid() } {
                return None;
            }
            let is_hardware = dxcore_bool_property(&adapter, IsHardware);
            let is_integrated = dxcore_bool_property(&adapter, IsIntegrated);
            classify_discrete_gpu(is_hardware, is_integrated)
        })
        .collect()
}

/// Hardware identity parts shared by PnP hardware IDs and DXCore adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct HardwareParts {
    vendor: u32,
    device: u32,
    subsystem: u32,
    subvendor: u32,
    revision: u32,
}

impl HardwareParts {
    fn is_empty(&self) -> bool {
        self.vendor == 0
            && self.device == 0
            && self.subsystem == 0
            && self.subvendor == 0
            && self.revision == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct DxCoreNpu {
    facts: NpuDeviceFacts,
    hardware_parts: Option<HardwareParts>,
}

#[derive(Debug, Default)]
struct DriverProperties {
    version: Option<String>,
    date: Option<String>,
    provider: Option<String>,
    description: Option<String>,
}

fn read_pnp_npu_devices() -> Vec<NpuDeviceFacts> {
    // SAFETY: SetupDiGetClassDevsW returns a new device information set for
    // the local machine; the class GUID and flags are valid for this call and
    // the handle is destroyed before returning.
    let device_info_set = match unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVCLASS_COMPUTE_ACCELERATOR),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT,
        )
    } {
        Ok(handle) => handle,
        Err(_) => return Vec::new(),
    };

    let mut devices = Vec::new();
    let mut index = 0u32;
    while index < MAX_PNP_DEVICES {
        let mut device_info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: device_info_set is live, index is bounded, and device_info
        // has the required cbSize set for this call.
        let result = unsafe { SetupDiEnumDeviceInfo(device_info_set, index, &mut device_info) };
        if result.is_err() {
            break;
        }
        index += 1;
        devices.push(read_pnp_device(device_info_set, &device_info));
    }

    // SAFETY: device_info_set was returned by SetupDiGetClassDevsW and is
    // destroyed exactly once here.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(device_info_set) };
    devices
}

fn read_pnp_device(device_info_set: HDEVINFO, device_info: &SP_DEVINFO_DATA) -> NpuDeviceFacts {
    let friendly_name = setup_text_property(device_info_set, device_info, SPDRP_FRIENDLYNAME);
    let device_description = setup_text_property(device_info_set, device_info, SPDRP_DEVICEDESC);
    let location = setup_text_property(device_info_set, device_info, SPDRP_LOCATION_INFORMATION);
    let hardware_id = setup_hardware_id(device_info_set, device_info);
    let instance_id = setup_device_instance_id(device_info_set, device_info);
    let driver = read_driver_properties(device_info_set, device_info);
    let DriverProperties {
        version,
        date,
        provider,
        description,
    } = driver;

    NpuDeviceFacts {
        device_name: friendly_name.or(device_description).or(description),
        driver_version: version,
        driver_date: date,
        driver_provider: provider,
        location,
        hardware_id,
        instance_id,
        ..Default::default()
    }
}

fn setup_device_instance_id(
    device_info_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
) -> Option<String> {
    let mut required = 0u32;
    // SAFETY: device_info_set and device_info are valid for this call; a null
    // buffer queries the required character count.
    let _ = unsafe {
        SetupDiGetDeviceInstanceIdW(device_info_set, device_info, None, Some(&mut required))
    };
    if required == 0 || required as usize > MAX_SETUP_STRING_UNITS {
        return None;
    }

    let mut buffer = vec![0u16; required as usize];
    // SAFETY: buffer has the character length just reported by Windows and
    // stays allocated for the duration of the call.
    unsafe {
        SetupDiGetDeviceInstanceIdW(
            device_info_set,
            device_info,
            Some(&mut buffer[..]),
            Some(&mut required),
        )
    }
    .ok()?;
    decode_utf16_units(&buffer)
}

fn setup_registry_property(
    device_info_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<(u32, Vec<u8>)> {
    let mut data_type = 0u32;
    let mut required = 0u32;
    // SAFETY: device_info_set and device_info are valid; a null buffer with
    // zero size queries the required byte count.
    let _ = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            device_info_set,
            device_info,
            property,
            Some(&mut data_type),
            None,
            Some(&mut required),
        )
    };
    if required == 0 || required as usize > MAX_SETUP_PROPERTY_BYTES {
        return None;
    }

    let mut buffer = vec![0u8; required as usize];
    // SAFETY: buffer is allocated to the size just reported by Windows and
    // stays valid for the duration of the call.
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            device_info_set,
            device_info,
            property,
            Some(&mut data_type),
            Some(&mut buffer[..]),
            Some(&mut required),
        )
    }
    .ok()?;
    Some((data_type, buffer))
}

fn setup_text_property(
    device_info_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let (data_type, bytes) = setup_registry_property(device_info_set, device_info, property)?;
    if data_type != REG_SZ.0 && data_type != REG_EXPAND_SZ.0 && data_type != REG_MULTI_SZ.0 {
        return None;
    }
    decode_utf16_bytes(&bytes)
}

fn setup_hardware_id(device_info_set: HDEVINFO, device_info: &SP_DEVINFO_DATA) -> Option<String> {
    let (data_type, bytes) =
        setup_registry_property(device_info_set, device_info, SPDRP_HARDWAREID)?;
    if data_type != REG_MULTI_SZ.0 && data_type != REG_SZ.0 {
        return None;
    }
    decode_utf16_bytes(&bytes)
}

fn read_driver_properties(
    device_info_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
) -> DriverProperties {
    // SAFETY: device_info_set and device_info are valid; the returned registry
    // key is closed exactly once below.
    let key = match unsafe {
        SetupDiOpenDevRegKey(
            device_info_set,
            device_info,
            DICS_FLAG_GLOBAL.0,
            0,
            DIREG_DRV,
            KEY_READ.0,
        )
    } {
        Ok(key) => key,
        Err(_) => return DriverProperties::default(),
    };
    let properties = DriverProperties {
        version: query_registry_string(key, "DriverVersion"),
        date: query_registry_string(key, "DriverDate"),
        provider: query_registry_string(key, "ProviderName"),
        description: query_registry_string(key, "DriverDesc"),
    };
    // SAFETY: key was returned by SetupDiOpenDevRegKey and is closed exactly once.
    let _ = unsafe { RegCloseKey(key) };
    properties
}

fn query_registry_string(key: HKEY, value_name: &str) -> Option<String> {
    let wide_name: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    // SAFETY: key is live and wide_name is NUL-terminated; a null data buffer
    // queries the required byte count.
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR::from_raw(wide_name.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 || size as usize > MAX_REGISTRY_VALUE_BYTES {
        return None;
    }

    let mut data = vec![0u8; size as usize];
    // SAFETY: key is live, wide_name is NUL-terminated, and data is allocated
    // to the byte count just reported by Windows.
    let status = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR::from_raw(wide_name.as_ptr()),
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    data.truncate(size as usize);
    if value_type != REG_SZ && value_type != REG_EXPAND_SZ {
        return None;
    }
    decode_utf16_bytes(&data)
}

fn decode_utf16_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    decode_utf16_units(&units)
}

fn decode_utf16_units(units: &[u16]) -> Option<String> {
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    let text = String::from_utf16_lossy(&units[..end]);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn decode_c_string(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    let text = String::from_utf8_lossy(&bytes[..end]);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn read_dxcore_npu_devices() -> Result<Vec<DxCoreNpu>, String> {
    // SAFETY: DXCoreCreateAdapterFactory creates a new COM interface and takes
    // no caller pointers.
    let factory: IDXCoreAdapterFactory =
        match unsafe { DXCoreCreateAdapterFactory::<IDXCoreAdapterFactory>() } {
            Ok(factory) => factory,
            Err(_) => return Ok(Vec::new()),
        };

    // SAFETY: factory is a live COM interface and the filter slice contains
    // the documented NPU hardware-type GUID for the duration of the call.
    let adapter_list: IDXCoreAdapterList = match unsafe {
        factory.CreateAdapterList::<IDXCoreAdapterList>(&[DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU])
    } {
        Ok(list) => list,
        Err(error) => {
            return Err(format!("DXCore could not enumerate NPU adapters: {error}"));
        }
    };

    // SAFETY: adapter_list is a live COM interface returned by the factory.
    let count = u32::min(
        unsafe { adapter_list.GetAdapterCount() },
        MAX_DXCORE_ADAPTERS,
    );
    let mut adapters = Vec::new();
    for index in 0..count {
        // SAFETY: index is bounded by the adapter count reported for this list.
        let adapter = match unsafe { adapter_list.GetAdapter::<IDXCoreAdapter>(index) } {
            Ok(adapter) => adapter,
            Err(_) => continue,
        };
        // SAFETY: adapter is a live COM interface and IsValid only inspects it.
        if !unsafe { adapter.IsValid() } {
            continue;
        }
        adapters.push(read_dxcore_adapter(&adapter));
    }
    Ok(adapters)
}

fn read_dxcore_adapter(adapter: &IDXCoreAdapter) -> DxCoreNpu {
    let luid = dxcore_luid_property(adapter, InstanceLuid).map(luid_to_u64);
    let facts = NpuDeviceFacts {
        luid,
        device_name: dxcore_string_property(adapter, DriverDescription),
        driver_version: dxcore_u64_property(adapter, DriverVersion)
            .map(format_dxcore_driver_version),
        shared_system_memory_bytes: dxcore_u64_property(adapter, SharedSystemMemory),
        dedicated_adapter_memory_bytes: dxcore_u64_property(adapter, DedicatedAdapterMemory),
        dedicated_system_memory_bytes: dxcore_u64_property(adapter, DedicatedSystemMemory),
        is_integrated: dxcore_bool_property(adapter, IsIntegrated),
        is_hardware: dxcore_bool_property(adapter, IsHardware),
        is_detachable: dxcore_bool_property(adapter, IsDetachable),
        ..Default::default()
    };
    let hardware_parts = dxcore_hardware_parts(adapter);
    DxCoreNpu {
        facts,
        hardware_parts,
    }
}

fn dxcore_property_size(
    adapter: &IDXCoreAdapter,
    property: DXCoreAdapterProperty,
) -> Option<usize> {
    // SAFETY: adapter is live and IsPropertySupported only inspects it.
    if !unsafe { adapter.IsPropertySupported(property) } {
        return None;
    }
    // SAFETY: adapter is live and the size query writes one usize.
    unsafe { adapter.GetPropertySize(property) }.ok()
}

fn dxcore_u64_property(adapter: &IDXCoreAdapter, property: DXCoreAdapterProperty) -> Option<u64> {
    let size = dxcore_property_size(adapter, property)?;
    if size != size_of::<u64>() {
        return None;
    }
    let mut value = 0u64;
    // SAFETY: adapter is live, the property is supported, and size matches
    // the 8-byte buffer provided for this property.
    unsafe { adapter.GetProperty(property, size, &mut value as *mut u64 as *mut c_void) }.ok()?;
    Some(value)
}

fn dxcore_luid_property(adapter: &IDXCoreAdapter, property: DXCoreAdapterProperty) -> Option<LUID> {
    let size = dxcore_property_size(adapter, property)?;
    if size != size_of::<LUID>() {
        return None;
    }
    let mut value = LUID::default();
    // SAFETY: adapter is live, the property is supported, and size matches
    // the LUID buffer provided for this property.
    unsafe { adapter.GetProperty(property, size, &mut value as *mut LUID as *mut c_void) }.ok()?;
    Some(value)
}

fn dxcore_bool_property(adapter: &IDXCoreAdapter, property: DXCoreAdapterProperty) -> Option<bool> {
    let size = dxcore_property_size(adapter, property)?;
    if size != size_of::<u8>() {
        return None;
    }
    let mut value = 0u8;
    // SAFETY: adapter is live, the property is supported, and size matches
    // the one-byte boolean buffer provided for this property.
    unsafe { adapter.GetProperty(property, size, &mut value as *mut u8 as *mut c_void) }.ok()?;
    Some(value != 0)
}

fn dxcore_string_property(
    adapter: &IDXCoreAdapter,
    property: DXCoreAdapterProperty,
) -> Option<String> {
    let size = dxcore_property_size(adapter, property)?;
    if size == 0 || size > MAX_DXCORE_STRING_BYTES {
        return None;
    }
    let mut bytes = vec![0u8; size];
    // SAFETY: adapter is live, the property is supported, and bytes is
    // allocated to the size reported for this property.
    unsafe { adapter.GetProperty(property, size, bytes.as_mut_ptr() as *mut c_void) }.ok()?;
    decode_c_string(&bytes)
}

fn dxcore_hardware_parts(adapter: &IDXCoreAdapter) -> Option<HardwareParts> {
    let property = HardwareIDParts;
    let size = dxcore_property_size(adapter, property)?;
    if size != size_of::<DXCoreHardwareIDParts>() {
        return None;
    }
    let mut parts = DXCoreHardwareIDParts::default();
    // SAFETY: adapter is live, the property is supported, and size matches
    // the DXCoreHardwareIDParts buffer provided for this property.
    unsafe {
        adapter.GetProperty(
            property,
            size,
            &mut parts as *mut DXCoreHardwareIDParts as *mut c_void,
        )
    }
    .ok()?;
    Some(HardwareParts {
        vendor: parts.vendorID,
        device: parts.deviceID,
        subsystem: parts.subSystemID,
        subvendor: parts.subVendorID,
        revision: parts.revisionID,
    })
}

fn format_dxcore_driver_version(version: u64) -> String {
    format!(
        "{}.{}.{}.{}",
        (version >> 48) & 0xFFFF,
        (version >> 32) & 0xFFFF,
        (version >> 16) & 0xFFFF,
        version & 0xFFFF
    )
}

fn parse_pnp_hardware_id(hardware_id: &str) -> Option<HardwareParts> {
    let mut parts = HardwareParts::default();
    let mut found = false;
    for token in hardware_id.split(|character: char| matches!(character, '\\' | '&' | '(' | ')')) {
        let token = token.trim();
        if let Some(rest) = strip_prefix_ascii_case(token, "VEN_")
            .or_else(|| strip_prefix_ascii_case(token, "VID_"))
        {
            if let Some(value) = parse_hex_u32(rest) {
                parts.vendor = value;
                found = true;
            }
        } else if let Some(rest) = strip_prefix_ascii_case(token, "DEV_")
            .or_else(|| strip_prefix_ascii_case(token, "PID_"))
        {
            if let Some(value) = parse_hex_u32(rest) {
                parts.device = value;
                found = true;
            }
        } else if let Some(rest) = strip_prefix_ascii_case(token, "SUBSYS_") {
            if let Some(value) = parse_hex_u32(rest) {
                parts.subsystem = value >> 16;
                parts.subvendor = value & 0xFFFF;
                found = true;
            }
        } else if let Some(rest) = strip_prefix_ascii_case(token, "REV_") {
            if let Some(value) = parse_hex_u32(rest) {
                parts.revision = value;
                found = true;
            }
        }
    }
    found.then_some(parts)
}

fn strip_prefix_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() {
        return None;
    }
    let (head, tail) = text.split_at(prefix.len());
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn parse_hex_u32(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 8 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

fn hardware_match_score(pnp: &HardwareParts, dxcore: &HardwareParts) -> Option<u32> {
    if pnp.is_empty() || dxcore.is_empty() {
        return None;
    }
    let conflict = |left: u32, right: u32| left != 0 && right != 0 && left != right;
    if conflict(pnp.vendor, dxcore.vendor)
        || conflict(pnp.device, dxcore.device)
        || conflict(pnp.subsystem, dxcore.subsystem)
        || conflict(pnp.subvendor, dxcore.subvendor)
        || conflict(pnp.revision, dxcore.revision)
    {
        return None;
    }

    let vendor_device_match = pnp.vendor != 0
        && dxcore.vendor != 0
        && pnp.vendor == dxcore.vendor
        && pnp.device != 0
        && dxcore.device != 0
        && pnp.device == dxcore.device;
    let subsystem_match = pnp.subsystem != 0
        && dxcore.subsystem != 0
        && pnp.subsystem == dxcore.subsystem
        && pnp.subvendor != 0
        && dxcore.subvendor != 0
        && pnp.subvendor == dxcore.subvendor;
    if !vendor_device_match && !subsystem_match {
        return None;
    }

    let mut score = 0u32;
    if vendor_device_match {
        score += 8;
    }
    if subsystem_match {
        score += 4;
    }
    if pnp.revision != 0 && dxcore.revision != 0 && pnp.revision == dxcore.revision {
        score += 1;
    }
    Some(score)
}

fn pnp_hardware_parts(device: &NpuDeviceFacts) -> Option<HardwareParts> {
    device
        .hardware_id
        .as_deref()
        .and_then(parse_pnp_hardware_id)
}

fn merge_npu_sources(
    pnp_devices: Vec<NpuDeviceFacts>,
    dxcore_devices: Vec<DxCoreNpu>,
) -> Vec<NpuDeviceFacts> {
    let pnp_parts: Vec<Option<HardwareParts>> =
        pnp_devices.iter().map(pnp_hardware_parts).collect();
    let mut used_pnp = vec![false; pnp_devices.len()];
    let mut merged = Vec::with_capacity(dxcore_devices.len().max(pnp_devices.len()));
    let single_pair = pnp_devices.len() == 1 && dxcore_devices.len() == 1;

    for dxcore in dxcore_devices {
        let dxcore_parts = dxcore.hardware_parts.filter(|parts| !parts.is_empty());
        let matched = choose_pnp_match(&pnp_parts, &used_pnp, dxcore_parts.as_ref(), single_pair);
        let mut facts = dxcore.facts;
        if let Some(index) = matched {
            used_pnp[index] = true;
            merge_pnp_into_dxcore(&mut facts, &pnp_devices[index]);
        }
        merged.push(facts);
    }

    for (index, facts) in pnp_devices.into_iter().enumerate() {
        if !used_pnp[index] {
            merged.push(facts);
        }
    }
    merged
}

fn choose_pnp_match(
    pnp_parts: &[Option<HardwareParts>],
    used_pnp: &[bool],
    dxcore_parts: Option<&HardwareParts>,
    single_pair: bool,
) -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    let mut ambiguous = false;
    if let Some(dxcore_parts) = dxcore_parts {
        for (index, pnp) in pnp_parts.iter().enumerate() {
            if used_pnp[index] {
                continue;
            }
            let Some(pnp_parts) = pnp else {
                continue;
            };
            let Some(score) = hardware_match_score(pnp_parts, dxcore_parts) else {
                continue;
            };
            match best {
                Some((_, best_score)) if score > best_score => {
                    best = Some((index, score));
                    ambiguous = false;
                }
                Some((_, best_score)) if score == best_score => {
                    ambiguous = true;
                }
                None => {
                    best = Some((index, score));
                    ambiguous = false;
                }
                Some(_) => {}
            }
        }
    }
    if ambiguous {
        return None;
    }
    if let Some((index, _)) = best {
        return Some(index);
    }
    if single_pair && !used_pnp[0] && pnp_parts.len() == 1 {
        let identity_unavailable =
            dxcore_parts.is_none() || pnp_parts[0].map_or(true, |parts| parts.is_empty());
        if identity_unavailable {
            return Some(0);
        }
    }
    None
}

fn merge_pnp_into_dxcore(target: &mut NpuDeviceFacts, pnp: &NpuDeviceFacts) {
    if pnp.device_name.is_some() {
        target.device_name = pnp.device_name.clone();
    }
    if pnp.driver_version.is_some() {
        target.driver_version = pnp.driver_version.clone();
    }
    if pnp.driver_date.is_some() {
        target.driver_date = pnp.driver_date.clone();
    }
    if pnp.driver_provider.is_some() {
        target.driver_provider = pnp.driver_provider.clone();
    }
    if pnp.location.is_some() {
        target.location = pnp.location.clone();
    }
    if pnp.hardware_id.is_some() {
        target.hardware_id = pnp.hardware_id.clone();
    }
    if pnp.instance_id.is_some() {
        target.instance_id = pnp.instance_id.clone();
    }
    fill_from(&mut target.luid, &pnp.luid);
    fill_from(
        &mut target.shared_system_memory_bytes,
        &pnp.shared_system_memory_bytes,
    );
    fill_from(
        &mut target.dedicated_adapter_memory_bytes,
        &pnp.dedicated_adapter_memory_bytes,
    );
    fill_from(
        &mut target.dedicated_system_memory_bytes,
        &pnp.dedicated_system_memory_bytes,
    );
    fill_from(&mut target.is_integrated, &pnp.is_integrated);
    fill_from(&mut target.is_hardware, &pnp.is_hardware);
    fill_from(&mut target.is_detachable, &pnp.is_detachable);
    fill_from(&mut target.engine_count, &pnp.engine_count);
    fill_from(&mut target.error, &pnp.error);
}

fn fill_from<T: Clone>(target: &mut Option<T>, source: &Option<T>) {
    if target.is_none() {
        if let Some(value) = source {
            *target = Some(value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_discrete_gpu, decode_c_string, decode_utf16_bytes, format_dxcore_driver_version,
        hardware_match_score, luid_parts_to_u64, luid_u64_to_parts, merge_npu_sources,
        parse_pnp_hardware_id, read_dxcore_discrete_classifications, DxCoreNpu, HardwareParts,
        NpuDeviceFacts,
    };

    #[test]
    fn discrete_classification_maps_only_answered_hardware_flags() {
        assert_eq!(classify_discrete_gpu(Some(true), Some(false)), Some(true));
        assert_eq!(classify_discrete_gpu(Some(true), Some(true)), Some(false));
        assert_eq!(classify_discrete_gpu(Some(true), None), None);
        assert_eq!(classify_discrete_gpu(None, Some(false)), None);
        assert_eq!(classify_discrete_gpu(None, Some(true)), None);
        assert_eq!(classify_discrete_gpu(Some(false), Some(false)), None);
        assert_eq!(classify_discrete_gpu(Some(false), Some(true)), None);
        assert_eq!(classify_discrete_gpu(None, None), None);
    }

    #[test]
    fn classification_lookup_with_no_luids_returns_empty() {
        assert!(read_dxcore_discrete_classifications(&[]).is_empty());
    }

    #[test]
    fn luid_packing_round_trips_low_and_high_parts() {
        let low = 0x89AB_CDEF;
        let high = -1;
        let packed = luid_parts_to_u64(low, high);
        assert_eq!(packed, 0xFFFF_FFFF_89AB_CDEF);
        assert_eq!(luid_u64_to_parts(packed), (low, high));

        let packed = luid_parts_to_u64(5, 2);
        assert_eq!(packed, 0x0000_0002_0000_0005);
        assert_eq!(luid_u64_to_parts(packed), (5, 2));
    }

    #[test]
    fn pnp_hardware_id_parses_generic_vendor_device_parts() {
        let parts = parse_pnp_hardware_id("PCI\\VEN_1234&DEV_5678&SUBSYS_9ABC0DEF&REV_42")
            .expect("PCI hardware id should parse");
        assert_eq!(
            parts,
            HardwareParts {
                vendor: 0x1234,
                device: 0x5678,
                subsystem: 0x9ABC,
                subvendor: 0x0DEF,
                revision: 0x42,
            }
        );

        let usb = parse_pnp_hardware_id("USB\\VID_0abc&PID_00de&REV_0100")
            .expect("USB hardware id should parse");
        assert_eq!(usb.vendor, 0x0ABC);
        assert_eq!(usb.device, 0x00DE);
        assert_eq!(usb.revision, 0x0100);
    }

    #[test]
    fn hardware_matching_uses_parts_and_rejects_conflicts() {
        let pnp = HardwareParts {
            vendor: 0x1234,
            device: 0x5678,
            subsystem: 0x9ABC,
            subvendor: 0x0DEF,
            revision: 0x42,
        };
        let exact = hardware_match_score(&pnp, &pnp);
        assert_eq!(exact, Some(13));

        let other_device = HardwareParts {
            device: 0x9999,
            ..pnp
        };
        assert_eq!(hardware_match_score(&pnp, &other_device), None);

        let no_subsystem = HardwareParts {
            subsystem: 0,
            subvendor: 0,
            ..pnp
        };
        assert_eq!(hardware_match_score(&pnp, &no_subsystem), Some(9));
    }

    #[test]
    fn merging_correlates_dxcore_and_pnp_by_hardware_parts() {
        let pnp = NpuDeviceFacts {
            device_name: Some("Generic NPU".to_string()),
            driver_provider: Some("Provider".to_string()),
            hardware_id: Some("PCI\\VEN_1234&DEV_5678&SUBSYS_9ABC0DEF&REV_42".to_string()),
            instance_id: Some("PCI\\VEN_1234&DEV_5678".to_string()),
            location: Some("PCI bus 1, device 2".to_string()),
            ..Default::default()
        };
        let dxcore = DxCoreNpu {
            facts: NpuDeviceFacts {
                luid: Some(0x0000_0001_0000_0002),
                device_name: Some("Driver description".to_string()),
                shared_system_memory_bytes: Some(4096),
                is_integrated: Some(true),
                ..Default::default()
            },
            hardware_parts: Some(HardwareParts {
                vendor: 0x1234,
                device: 0x5678,
                subsystem: 0x9ABC,
                subvendor: 0x0DEF,
                revision: 0x42,
            }),
        };

        let mut merged = merge_npu_sources(vec![pnp], vec![dxcore]);
        assert_eq!(merged.len(), 1);
        let facts = merged.remove(0);
        assert_eq!(facts.luid, Some(0x0000_0001_0000_0002));
        assert_eq!(facts.device_name.as_deref(), Some("Generic NPU"));
        assert_eq!(facts.driver_provider.as_deref(), Some("Provider"));
        assert_eq!(facts.location.as_deref(), Some("PCI bus 1, device 2"));
        assert_eq!(facts.shared_system_memory_bytes, Some(4096));
        assert_eq!(facts.is_integrated, Some(true));
    }

    #[test]
    fn unmatched_pnp_devices_remain_separate_entries() {
        let pnp = NpuDeviceFacts {
            device_name: Some("Generic NPU".to_string()),
            hardware_id: Some("PCI\\VEN_1234&DEV_5678&REV_01".to_string()),
            ..Default::default()
        };
        let dxcore = DxCoreNpu {
            facts: NpuDeviceFacts {
                luid: Some(0x0000_0003_0000_0004),
                ..Default::default()
            },
            hardware_parts: Some(HardwareParts {
                vendor: 0x2222,
                device: 0x3333,
                ..Default::default()
            }),
        };

        let merged = merge_npu_sources(vec![pnp], vec![dxcore]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].luid, Some(0x0000_0003_0000_0004));
        assert_eq!(merged[1].luid, None);
        assert_eq!(merged[1].device_name.as_deref(), Some("Generic NPU"));
    }

    #[test]
    fn single_identifiable_pair_merges_when_identity_is_missing() {
        let pnp = NpuDeviceFacts {
            device_name: Some("Generic NPU".to_string()),
            ..Default::default()
        };
        let dxcore = DxCoreNpu {
            facts: NpuDeviceFacts {
                luid: Some(7),
                ..Default::default()
            },
            hardware_parts: None,
        };

        let merged = merge_npu_sources(vec![pnp], vec![dxcore]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].luid, Some(7));
        assert_eq!(merged[0].device_name.as_deref(), Some("Generic NPU"));
    }

    #[test]
    fn driver_version_formats_four_documented_words() {
        let version = (32u64 << 48) | (100u64 << 16) | 5540u64;
        assert_eq!(format_dxcore_driver_version(version), "32.0.100.5540");
    }

    #[test]
    fn text_decoders_stop_at_terminators_and_drop_empty_values() {
        let wide: Vec<u8> = "First\0Second\0"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(decode_utf16_bytes(&wide).as_deref(), Some("First"));
        assert_eq!(decode_utf16_bytes(&[0, 0]), None);
        assert_eq!(decode_c_string(b"Driver\0rest").as_deref(), Some("Driver"));
        assert_eq!(decode_c_string(b"\0"), None);
    }
}
