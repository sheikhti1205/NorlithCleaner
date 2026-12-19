//! Read-only physical disk, volume and NVMe health information.
//!
//! Every call here opens handles for read-only queries and closes them before
//! returning. Nothing in this module writes to a disk or changes partition,
//! volume or device state. A field that Windows or the drive does not report
//! stays `None` (or is paired with a reason string) rather than being invented.

use std::ffi::c_void;
use std::mem::{offset_of, size_of};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    GENERIC_READ, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    BusTypeAta, BusTypeNvme, BusTypeSata, BusTypeScsi, BusTypeUsb, CreateFileW, GetDriveTypeW,
    GetLogicalDrives, FILE_ATTRIBUTE_NORMAL, FILE_READ_ATTRIBUTES, FILE_SHARE_MODE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    STORAGE_BUS_TYPE,
};
use windows::Win32::System::Ioctl::{
    NVMeDataTypeLogPage, PropertyStandardQuery, ProtocolTypeNvme, StorageDeviceProperty,
    StorageDeviceProtocolSpecificProperty, DISK_EXTENT, GET_LENGTH_INFORMATION,
    IOCTL_DISK_GET_LENGTH_INFO, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_PREDICT_FAILURE,
    IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
    STORAGE_PREDICT_FAILURE, STORAGE_PROPERTY_QUERY, STORAGE_PROTOCOL_DATA_DESCRIPTOR,
    STORAGE_PROTOCOL_SPECIFIC_DATA, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows::Win32::System::IO::DeviceIoControl;

/// One logical volume mapped onto a physical disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeDiskMapping {
    pub letter: Option<char>,
    pub disk_number: u32,
    pub partition_number: Option<u32>,
}

/// What could be read from one physical disk.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalDiskSample {
    pub disk_number: u32,
    pub model: String,
    pub bus_type: String,
    /// Byte length; `0` when `error` explains that the size query failed.
    pub size_bytes: u64,
    pub health_percent: Option<f64>,
    pub temperature_celsius: Option<f64>,
    /// Why health is unavailable, or a note about the reported value.
    pub health_reason: Option<String>,
    /// Why temperature is unavailable.
    pub temperature_reason: Option<String>,
    /// Disk-level failures such as a missing identity or size query.
    pub error: Option<String>,
}

/// Snapshot of physical disks and their volume mappings.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StorageDiskSnapshot {
    pub disks: Vec<PhysicalDiskSample>,
    pub volumes: Vec<VolumeDiskMapping>,
    pub error: Option<String>,
}

const MAX_PHYSICAL_DISKS: u32 = 64;
const MISSING_DISK_LIMIT: u32 = 4;
const DEVICE_DESCRIPTOR_BUFFER_LEN: usize = 4096;
const MAX_VOLUME_EXTENTS: usize = 32;
const NVME_HEALTH_LOG_MIN_LEN: usize = 6;
const NVME_HEALTH_LOG_REQUEST_LENGTH: u32 = 512;
const NVME_SMART_HEALTH_LOG_PAGE_ID: u32 = 0x02;
const NVME_CRITICAL_WARNING_OFFSET: usize = 0;
const NVME_TEMPERATURE_OFFSET: usize = 1;
const NVME_PERCENTAGE_USED_OFFSET: usize = 5;
const MIN_PLAUSIBLE_KELVIN: u16 = 200;
const MAX_PLAUSIBLE_KELVIN: u16 = 400;

/// Opens every physical disk `\\.\PhysicalDriveN` that exists and maps fixed
/// and removable drive letters to their disks. The returned snapshot records
/// the specific reason for every unavailable value.
pub fn read_storage_disks() -> StorageDiskSnapshot {
    let mut disks = Vec::new();
    let mut errors = Vec::new();
    let mut opened_any = false;
    let mut consecutive_missing = 0u32;

    for disk_number in 0..MAX_PHYSICAL_DISKS {
        let path = format!(r"\\.\PhysicalDrive{disk_number}");
        match open_device(&path, GENERIC_READ.0) {
            Ok(handle) => {
                opened_any = true;
                consecutive_missing = 0;
                disks.push(read_physical_disk(disk_number, handle.raw()));
            }
            Err(code) if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_PATH_NOT_FOUND.0 => {
                consecutive_missing += 1;
                if consecutive_missing >= MISSING_DISK_LIMIT {
                    break;
                }
            }
            Err(code) => {
                consecutive_missing = 0;
                errors.push(format!(
                    "PhysicalDrive{disk_number} could not be opened: {}",
                    describe_win32(code)
                ));
                if code == ERROR_ACCESS_DENIED.0 {
                    break;
                }
            }
        }
    }

    if !opened_any {
        errors.push("No physical disk could be opened.".to_string());
    }

    let volumes = read_volume_mappings(&mut errors);
    let error = (!errors.is_empty()).then(|| errors.join("; "));

    StorageDiskSnapshot {
        disks,
        volumes,
        error,
    }
}

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn describe_win32(code: u32) -> String {
    std::io::Error::from_raw_os_error(code as i32).to_string()
}

fn open_device(path: &str, desired_access: u32) -> Result<OwnedHandle, u32> {
    let wide_path = wide(path);
    let result = unsafe {
        // SAFETY: wide_path is a NUL-terminated UTF-16 path alive for the call.
        CreateFileW(
            PCWSTR::from_raw(wide_path.as_ptr()),
            desired_access,
            FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    };
    match result {
        Ok(handle) => Ok(OwnedHandle(handle)),
        Err(_) => {
            // SAFETY: CreateFileW just failed in this thread.
            Err(unsafe { GetLastError().0 })
        }
    }
}

fn open_volume(device_path: &str) -> Result<OwnedHandle, u32> {
    match open_device(device_path, 0) {
        Ok(handle) => Ok(handle),
        Err(code) if code == ERROR_ACCESS_DENIED.0 => {
            open_device(device_path, FILE_READ_ATTRIBUTES.0)
        }
        Err(code) => Err(code),
    }
}

fn device_io_control(
    handle: HANDLE,
    ioctl_code: u32,
    input: Option<&[u8]>,
    output: &mut [u8],
) -> Result<usize, u32> {
    let mut returned = 0u32;
    let input_pointer = input.map(|bytes| bytes.as_ptr().cast::<c_void>());
    let input_len = input.map_or(0, |bytes| bytes.len() as u32);
    let output_pointer = (!output.is_empty()).then(|| output.as_mut_ptr().cast::<c_void>());

    // SAFETY: handle is an open device handle; input and output point into
    // live slices for this synchronous call; GetLastError is read immediately
    // on failure.
    let result = unsafe {
        DeviceIoControl(
            handle,
            ioctl_code,
            input_pointer,
            input_len,
            output_pointer,
            output.len() as u32,
            Some(&mut returned),
            None,
        )
    };

    match result {
        Ok(()) => Ok(returned as usize),
        Err(_) => {
            // SAFETY: DeviceIoControl just failed in this thread.
            Err(unsafe { GetLastError().0 })
        }
    }
}

fn read_physical_disk(disk_number: u32, handle: HANDLE) -> PhysicalDiskSample {
    let mut problems = Vec::new();

    let descriptor = match query_device_descriptor(handle) {
        Ok(descriptor) => Some(descriptor),
        Err(error) => {
            problems.push(format!("identity: {error}"));
            None
        }
    };

    let model = descriptor
        .as_ref()
        .map(DeviceDescriptor::model)
        .unwrap_or_default();
    if descriptor.is_some() && model.is_empty() {
        problems.push("identity: descriptor did not report a vendor or product name".to_string());
    }

    let bus_type = match descriptor.as_ref() {
        Some(descriptor) => bus_type_name(STORAGE_BUS_TYPE(descriptor.bus_type)),
        None => "Unknown".to_string(),
    };

    let size_bytes = match query_disk_length(handle) {
        Ok(length) => length,
        Err(error) => {
            problems.push(format!("size: {error}"));
            0
        }
    };

    let health = query_health_and_temperature(handle);

    PhysicalDiskSample {
        disk_number,
        model,
        bus_type,
        size_bytes,
        health_percent: health.health_percent,
        temperature_celsius: health.temperature_celsius,
        health_reason: health.health_reason,
        temperature_reason: health.temperature_reason,
        error: (!problems.is_empty()).then(|| problems.join("; ")),
    }
}

fn read_volume_mappings(errors: &mut Vec<String>) -> Vec<VolumeDiskMapping> {
    let mut mappings = Vec::new();

    // SAFETY: GetLogicalDrives takes no pointers and returns a bitmask.
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        // SAFETY: GetLogicalDrives just failed in this thread.
        let code = unsafe { GetLastError().0 };
        errors.push(format!(
            "Logical drives could not be enumerated: {}",
            describe_win32(code)
        ));
        return mappings;
    }

    for index in 0..26u32 {
        if mask & (1u32 << index) == 0 {
            continue;
        }
        let letter = char::from(b'A' + index as u8);
        let root = format!("{letter}:\\");
        let root_wide = wide(&root);
        // SAFETY: root_wide is a NUL-terminated UTF-16 root path alive for the call.
        let drive_type = unsafe { GetDriveTypeW(PCWSTR::from_raw(root_wide.as_ptr())) };
        if drive_type != DRIVE_FIXED && drive_type != DRIVE_REMOVABLE {
            continue;
        }

        let device_path = format!(r"\\.\{}:", letter);
        let handle = match open_volume(&device_path) {
            Ok(handle) => handle,
            Err(code) => {
                errors.push(format!(
                    "{letter}: volume could not be opened: {}",
                    describe_win32(code)
                ));
                continue;
            }
        };

        match query_volume_mappings(letter, handle.raw()) {
            Ok(volume_mappings) => mappings.extend(volume_mappings),
            Err(error) => errors.push(format!("{letter}: {error}")),
        }
    }

    mappings
}

fn query_volume_mappings(letter: char, handle: HANDLE) -> Result<Vec<VolumeDiskMapping>, String> {
    let extents = query_disk_extents(handle);
    let device = query_device_number(handle);

    let mappings = match (&extents, &device) {
        (Ok(disks), device) => build_volume_mappings(letter, disks, device.as_ref().ok().copied()),
        (Err(_), Ok(device)) => build_volume_mappings(letter, &[], Some(*device)),
        (Err(extents_error), Err(device_error)) => {
            return Err(format!(
                "volume mapping failed: disk extents: {extents_error}; device number: {device_error}"
            ));
        }
    };

    if mappings.is_empty() {
        return Err("volume reported no disk mapping".to_string());
    }
    Ok(mappings)
}

fn build_volume_mappings(
    letter: char,
    extent_disks: &[u32],
    device: Option<DeviceNumberInfo>,
) -> Vec<VolumeDiskMapping> {
    let mut mappings: Vec<VolumeDiskMapping> = Vec::new();
    for &disk_number in extent_disks {
        if mappings.iter().any(|m| m.disk_number == disk_number) {
            continue;
        }
        let partition_number = device.and_then(|device| {
            (device.device_number == disk_number).then_some(device.partition_number)
        });
        mappings.push(VolumeDiskMapping {
            letter: Some(letter),
            disk_number,
            partition_number,
        });
    }

    if mappings.is_empty() {
        if let Some(device) = device {
            mappings.push(VolumeDiskMapping {
                letter: Some(letter),
                disk_number: device.device_number,
                partition_number: Some(device.partition_number),
            });
        }
    }

    mappings
}

fn query_disk_extents(handle: HANDLE) -> Result<Vec<u32>, String> {
    let extents_offset = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let mut output = vec![0u8; extents_offset + MAX_VOLUME_EXTENTS * size_of::<DISK_EXTENT>()];
    let returned = device_io_control(
        handle,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        None,
        &mut output,
    )
    .map_err(|code| {
        format!(
            "IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS failed: {}",
            describe_win32(code)
        )
    })?;
    let returned = returned.min(output.len());
    parse_volume_disk_extents(&output[..returned])
}

fn parse_volume_disk_extents(bytes: &[u8]) -> Result<Vec<u32>, String> {
    let count_offset = offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents);
    let extents_offset = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let extent_size = size_of::<DISK_EXTENT>();
    let disk_offset = offset_of!(DISK_EXTENT, DiskNumber);

    let count = read_u32_le(bytes, count_offset).ok_or_else(|| {
        format!(
            "volume disk extent response was too short ({} bytes)",
            bytes.len()
        )
    })?;
    if count == 0 {
        return Err("volume disk extent response listed no extents".to_string());
    }
    let count = count as usize;
    if count > MAX_VOLUME_EXTENTS {
        return Err(format!(
            "volume disk extent response listed an implausible number of extents ({count})"
        ));
    }
    let needed = extents_offset
        .checked_add(
            count
                .checked_mul(extent_size)
                .ok_or_else(|| "volume disk extent response size overflowed".to_string())?,
        )
        .ok_or_else(|| "volume disk extent response size overflowed".to_string())?;
    if bytes.len() < needed {
        return Err(format!(
            "volume disk extent response was truncated: needed {needed} bytes, got {}",
            bytes.len()
        ));
    }

    let mut disks = Vec::with_capacity(count);
    for index in 0..count {
        let offset = extents_offset + index * extent_size + disk_offset;
        let disk_number = read_u32_le(bytes, offset)
            .ok_or_else(|| "volume disk extent response was truncated".to_string())?;
        disks.push(disk_number);
    }
    Ok(disks)
}

fn query_device_number(handle: HANDLE) -> Result<DeviceNumberInfo, String> {
    let mut output = vec![0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
    let returned = device_io_control(handle, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut output)
        .map_err(|code| {
            format!(
                "IOCTL_STORAGE_GET_DEVICE_NUMBER failed: {}",
                describe_win32(code)
            )
        })?;
    let returned = returned.min(output.len());
    parse_device_number(&output[..returned])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeviceNumberInfo {
    device_number: u32,
    partition_number: u32,
}

fn parse_device_number(bytes: &[u8]) -> Result<DeviceNumberInfo, String> {
    let device_offset = offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber);
    let partition_offset = offset_of!(STORAGE_DEVICE_NUMBER, PartitionNumber);
    let needed = partition_offset + size_of::<u32>();
    if bytes.len() < needed {
        return Err(format!(
            "device number response was too short ({} bytes, need at least {needed})",
            bytes.len()
        ));
    }
    let device_number = read_u32_le(bytes, device_offset)
        .ok_or_else(|| "device number response was missing the device number".to_string())?;
    let partition_number = read_u32_le(bytes, partition_offset)
        .ok_or_else(|| "device number response was missing the partition number".to_string())?;
    Ok(DeviceNumberInfo {
        device_number,
        partition_number,
    })
}

fn query_device_descriptor(handle: HANDLE) -> Result<DeviceDescriptor, String> {
    let mut query_bytes = vec![0u8; size_of::<STORAGE_PROPERTY_QUERY>()];
    write_u32_le(
        &mut query_bytes,
        offset_of!(STORAGE_PROPERTY_QUERY, PropertyId),
        StorageDeviceProperty.0 as u32,
    );
    write_u32_le(
        &mut query_bytes,
        offset_of!(STORAGE_PROPERTY_QUERY, QueryType),
        PropertyStandardQuery.0 as u32,
    );

    let mut output = vec![0u8; DEVICE_DESCRIPTOR_BUFFER_LEN];
    let returned = device_io_control(
        handle,
        IOCTL_STORAGE_QUERY_PROPERTY,
        Some(&query_bytes),
        &mut output,
    )
    .map_err(|code| {
        format!(
            "IOCTL_STORAGE_QUERY_PROPERTY (device property) failed: {}",
            describe_win32(code)
        )
    })?;
    if returned == 0 {
        return Err("device property query returned no data".to_string());
    }
    let returned = returned.min(output.len());
    parse_device_descriptor(&output[..returned])
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceDescriptor {
    vendor: String,
    product: String,
    bus_type: i32,
}

impl DeviceDescriptor {
    fn model(&self) -> String {
        match (self.vendor.is_empty(), self.product.is_empty()) {
            (false, false) => format!("{} {}", self.vendor, self.product),
            (false, true) => self.vendor.clone(),
            (true, false) => self.product.clone(),
            (true, true) => String::new(),
        }
    }
}

const DEVICE_DESCRIPTOR_HEADER_LEN: usize =
    offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawPropertiesLength) + size_of::<u32>();

fn parse_device_descriptor(bytes: &[u8]) -> Result<DeviceDescriptor, String> {
    if bytes.len() < DEVICE_DESCRIPTOR_HEADER_LEN {
        return Err(format!(
            "device descriptor was too short ({} bytes, need at least {DEVICE_DESCRIPTOR_HEADER_LEN})",
            bytes.len()
        ));
    }
    let vendor_offset = read_u32_le(bytes, offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset))
        .ok_or_else(|| "device descriptor was missing the vendor id offset".to_string())?
        as usize;
    let product_offset = read_u32_le(
        bytes,
        offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset),
    )
    .ok_or_else(|| "device descriptor was missing the product id offset".to_string())?
        as usize;
    let bus_type = read_u32_le(bytes, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType))
        .ok_or_else(|| "device descriptor was missing the bus type".to_string())?
        as i32;

    let vendor = read_descriptor_string(bytes, vendor_offset, "vendor id")?;
    let product = read_descriptor_string(bytes, product_offset, "product id")?;
    Ok(DeviceDescriptor {
        vendor,
        product,
        bus_type,
    })
}

fn read_descriptor_string(bytes: &[u8], offset: usize, label: &str) -> Result<String, String> {
    if offset == 0 {
        return Ok(String::new());
    }
    if offset >= bytes.len() {
        return Err(format!(
            "device descriptor {label} offset {offset} is outside the {}-byte response",
            bytes.len()
        ));
    }
    let remainder = &bytes[offset..];
    let Some(end) = remainder.iter().position(|&byte| byte == 0) else {
        return Err(format!(
            "device descriptor {label} string is not NUL-terminated"
        ));
    };
    Ok(String::from_utf8_lossy(&remainder[..end])
        .trim()
        .to_string())
}

fn query_disk_length(handle: HANDLE) -> Result<u64, String> {
    let mut output = vec![0u8; size_of::<GET_LENGTH_INFORMATION>()];
    let returned = device_io_control(handle, IOCTL_DISK_GET_LENGTH_INFO, None, &mut output)
        .map_err(|code| {
            format!(
                "IOCTL_DISK_GET_LENGTH_INFO failed: {}",
                describe_win32(code)
            )
        })?;
    let returned = returned.min(output.len());
    parse_disk_length(&output[..returned])
}

fn parse_disk_length(bytes: &[u8]) -> Result<u64, String> {
    let offset = offset_of!(GET_LENGTH_INFORMATION, Length);
    let end = offset + size_of::<i64>();
    let slice = bytes.get(offset..end).ok_or_else(|| {
        format!(
            "disk length response was too short ({} bytes, need at least {end})",
            bytes.len()
        )
    })?;
    let length = i64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]);
    if length <= 0 {
        return Err(format!("disk reported a non-positive length ({length})"));
    }
    Ok(length as u64)
}

fn bus_type_name(bus_type: STORAGE_BUS_TYPE) -> String {
    match bus_type.0 {
        code if code == BusTypeScsi.0 => "SCSI".to_string(),
        code if code == BusTypeAta.0 => "ATA".to_string(),
        code if code == BusTypeUsb.0 => "USB".to_string(),
        code if code == BusTypeSata.0 => "SATA".to_string(),
        code if code == BusTypeNvme.0 => "NVMe".to_string(),
        code => format!("Unknown ({code})"),
    }
}

struct HealthReadout {
    health_percent: Option<f64>,
    temperature_celsius: Option<f64>,
    health_reason: Option<String>,
    temperature_reason: Option<String>,
}

fn query_health_and_temperature(handle: HANDLE) -> HealthReadout {
    match query_nvme_health_log(handle) {
        Ok(log) => {
            let health_percent = Some(nvme_remaining_health_percent(log.percentage_used));
            let health_reason = (log.critical_warning != 0).then(|| {
                format!(
                    "NVMe critical warning flags are set: 0x{:02X}",
                    log.critical_warning
                )
            });
            let temperature_celsius = nvme_temperature_celsius(log.temperature_kelvin);
            let temperature_reason = temperature_celsius.is_none().then(|| {
                format!(
                    "NVMe health log reported an unusable temperature ({} K)",
                    log.temperature_kelvin
                )
            });
            HealthReadout {
                health_percent,
                temperature_celsius,
                health_reason,
                temperature_reason,
            }
        }
        Err(nvme_error) => {
            let (health_percent, health_reason) =
                health_from_failure_prediction(handle, &nvme_error);
            HealthReadout {
                health_percent,
                temperature_celsius: None,
                health_reason,
                temperature_reason: Some(format!("NVMe health log unavailable: {nvme_error}")),
            }
        }
    }
}

fn health_from_failure_prediction(
    handle: HANDLE,
    nvme_error: &str,
) -> (Option<f64>, Option<String>) {
    match query_predict_failure(handle) {
        Ok(false) => (
            Some(100.0),
            Some(format!(
                "NVMe health log unavailable ({nvme_error}); SMART failure prediction reports no predicted failure"
            )),
        ),
        Ok(true) => (
            Some(0.0),
            Some(format!(
                "NVMe health log unavailable ({nvme_error}); the drive reports a predicted failure through SMART failure prediction"
            )),
        ),
        Err(predict_error) => (
            None,
            Some(format!(
                "NVMe health log unavailable ({nvme_error}); SMART failure prediction unavailable: {predict_error}"
            )),
        ),
    }
}

const PROTOCOL_QUERY_HEADER_LEN: usize = offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);

fn query_nvme_health_log(handle: HANDLE) -> Result<NvmeHealthLog, String> {
    let mut input = vec![
        0u8;
        PROTOCOL_QUERY_HEADER_LEN
            + size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>()
            + NVME_HEALTH_LOG_REQUEST_LENGTH as usize
    ];
    write_u32_le(
        &mut input,
        0,
        StorageDeviceProtocolSpecificProperty.0 as u32,
    );
    write_u32_le(&mut input, 4, PropertyStandardQuery.0 as u32);
    write_u32_le(
        &mut input,
        PROTOCOL_QUERY_HEADER_LEN + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolType),
        ProtocolTypeNvme.0 as u32,
    );
    write_u32_le(
        &mut input,
        PROTOCOL_QUERY_HEADER_LEN + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, DataType),
        NVMeDataTypeLogPage.0 as u32,
    );
    write_u32_le(
        &mut input,
        PROTOCOL_QUERY_HEADER_LEN
            + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataRequestValue),
        NVME_SMART_HEALTH_LOG_PAGE_ID,
    );
    write_u32_le(
        &mut input,
        PROTOCOL_QUERY_HEADER_LEN + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataOffset),
        size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
    );
    write_u32_le(
        &mut input,
        PROTOCOL_QUERY_HEADER_LEN + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataLength),
        NVME_HEALTH_LOG_REQUEST_LENGTH,
    );

    let mut output = vec![
        0u8;
        size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>()
            + NVME_HEALTH_LOG_REQUEST_LENGTH as usize
    ];
    let returned = device_io_control(
        handle,
        IOCTL_STORAGE_QUERY_PROPERTY,
        Some(&input),
        &mut output,
    )
    .map_err(|code| {
        format!(
            "IOCTL_STORAGE_QUERY_PROPERTY (NVMe SMART log) failed: {}",
            describe_win32(code)
        )
    })?;
    if returned == 0 {
        return Err("NVMe SMART log query returned no data".to_string());
    }
    // The protocol data follows the descriptor inside the output buffer. Parse
    // the whole buffer because some drivers report only the descriptor size in
    // lpBytesReturned while still writing the log page after it.
    parse_nvme_health_response(&output)
}

fn parse_nvme_health_response(bytes: &[u8]) -> Result<NvmeHealthLog, String> {
    let descriptor_len = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
    if bytes.len() < descriptor_len {
        return Err(format!(
            "NVMe health response was too short ({} bytes, need at least {descriptor_len})",
            bytes.len()
        ));
    }

    let protocol_base = offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData);
    let data_offset_field =
        protocol_base + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataOffset);
    let data_length_field =
        protocol_base + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataLength);

    let data_offset = read_u32_le(bytes, data_offset_field)
        .ok_or_else(|| "NVMe health response was missing the protocol data offset".to_string())?
        as usize;
    let data_length = read_u32_le(bytes, data_length_field)
        .ok_or_else(|| "NVMe health response was missing the protocol data length".to_string())?
        as usize;

    if data_offset < size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() {
        return Err(format!(
            "NVMe health response reported an invalid data offset ({data_offset})"
        ));
    }
    if data_length < NVME_HEALTH_LOG_MIN_LEN {
        return Err(format!(
            "NVMe health response reported too little protocol data ({data_length} bytes)"
        ));
    }
    let data_start = protocol_base
        .checked_add(data_offset)
        .ok_or_else(|| "NVMe health response data offset overflowed".to_string())?;
    let data_end = data_start
        .checked_add(data_length)
        .ok_or_else(|| "NVMe health response data length overflowed".to_string())?;
    if data_end > bytes.len() {
        return Err(format!(
            "NVMe health response was truncated: needed {data_end} bytes, got {}",
            bytes.len()
        ));
    }

    parse_nvme_health_log(&bytes[data_start..data_end])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NvmeHealthLog {
    critical_warning: u8,
    temperature_kelvin: u16,
    percentage_used: u8,
}

fn parse_nvme_health_log(bytes: &[u8]) -> Result<NvmeHealthLog, String> {
    if bytes.len() < NVME_HEALTH_LOG_MIN_LEN {
        return Err(format!(
            "NVMe health log was too short ({} bytes, need at least {NVME_HEALTH_LOG_MIN_LEN})",
            bytes.len()
        ));
    }
    let temperature_kelvin = u16::from_le_bytes([
        bytes[NVME_TEMPERATURE_OFFSET],
        bytes[NVME_TEMPERATURE_OFFSET + 1],
    ]);
    Ok(NvmeHealthLog {
        critical_warning: bytes[NVME_CRITICAL_WARNING_OFFSET],
        temperature_kelvin,
        percentage_used: bytes[NVME_PERCENTAGE_USED_OFFSET],
    })
}

fn nvme_temperature_celsius(kelvin: u16) -> Option<f64> {
    if !(MIN_PLAUSIBLE_KELVIN..=MAX_PLAUSIBLE_KELVIN).contains(&kelvin) {
        return None;
    }
    Some(f64::from(kelvin) - 273.15)
}

fn nvme_remaining_health_percent(percentage_used: u8) -> f64 {
    f64::from(100 - percentage_used.min(100))
}

fn query_predict_failure(handle: HANDLE) -> Result<bool, String> {
    let mut output = vec![0u8; size_of::<STORAGE_PREDICT_FAILURE>()];
    let returned = device_io_control(handle, IOCTL_STORAGE_PREDICT_FAILURE, None, &mut output)
        .map_err(|code| {
            format!(
                "IOCTL_STORAGE_PREDICT_FAILURE failed: {}",
                describe_win32(code)
            )
        })?;
    let returned = returned.min(output.len());
    parse_predict_failure(&output[..returned])
}

fn parse_predict_failure(bytes: &[u8]) -> Result<bool, String> {
    let offset = offset_of!(STORAGE_PREDICT_FAILURE, PredictFailure);
    let needed = offset + size_of::<u32>();
    if bytes.len() < needed {
        return Err(format!(
            "SMART failure prediction response was too short ({} bytes, need at least {needed})",
            bytes.len()
        ));
    }
    let value = read_u32_le(bytes, offset)
        .ok_or_else(|| "SMART failure prediction response was truncated".to_string())?;
    Ok(value != 0)
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(size_of::<u32>())?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn write_u32_le(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};
    use windows::Win32::Storage::FileSystem::BusTypeNvme;
    use windows::Win32::System::Ioctl::{
        DISK_EXTENT, GET_LENGTH_INFORMATION, STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
        STORAGE_PREDICT_FAILURE, STORAGE_PROPERTY_QUERY, STORAGE_PROTOCOL_DATA_DESCRIPTOR,
        STORAGE_PROTOCOL_SPECIFIC_DATA, VOLUME_DISK_EXTENTS,
    };

    fn descriptor_bytes(vendor: Option<&str>, product: Option<&str>, bus_type: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        let size = bytes.len() as u32;
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, Version),
            1,
        );
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, Size),
            size,
        );
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType),
            bus_type,
        );

        let mut cursor =
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawPropertiesLength) + size_of::<u32>();
        for (field, text) in [
            (
                offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset),
                vendor,
            ),
            (
                offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset),
                product,
            ),
        ] {
            if let Some(text) = text {
                write_u32_le(&mut bytes, field, cursor as u32);
                let encoded = text.as_bytes();
                bytes[cursor..cursor + encoded.len()].copy_from_slice(encoded);
                cursor += encoded.len();
                bytes[cursor] = 0;
                cursor += 1;
            }
        }
        bytes
    }

    fn extents_bytes(disks: &[u32]) -> Vec<u8> {
        let mut bytes = vec![
            0u8;
            offset_of!(VOLUME_DISK_EXTENTS, Extents)
                + disks.len().max(1) * size_of::<DISK_EXTENT>()
        ];
        write_u32_le(
            &mut bytes,
            offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents),
            disks.len() as u32,
        );
        let extents_base = offset_of!(VOLUME_DISK_EXTENTS, Extents);
        let disk_offset = offset_of!(DISK_EXTENT, DiskNumber);
        for (index, disk) in disks.iter().enumerate() {
            write_u32_le(
                &mut bytes,
                extents_base + index * size_of::<DISK_EXTENT>() + disk_offset,
                *disk,
            );
        }
        bytes
    }

    fn health_response(log: &[u8], data_offset: u32, data_length: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() + 512];
        let total_len = bytes.len() as u32;
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, Version),
            1,
        );
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, Size),
            total_len,
        );
        let protocol_base = offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData);
        write_u32_le(
            &mut bytes,
            protocol_base + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataOffset),
            data_offset,
        );
        write_u32_le(
            &mut bytes,
            protocol_base + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataLength),
            data_length,
        );
        if let Some(start) = protocol_base.checked_add(data_offset as usize) {
            if let Some(end) = start.checked_add(log.len()) {
                if let Some(destination) = bytes.get_mut(start..end) {
                    destination.copy_from_slice(log);
                }
            }
        }
        bytes
    }

    #[test]
    fn device_descriptor_parses_identity_and_bus_type() {
        let bytes = descriptor_bytes(Some("YMTC"), Some("PC300-512GB-D"), 17);
        let descriptor = parse_device_descriptor(&bytes).expect("descriptor should parse");
        assert_eq!(descriptor.vendor, "YMTC");
        assert_eq!(descriptor.product, "PC300-512GB-D");
        assert_eq!(descriptor.model(), "YMTC PC300-512GB-D");
        assert_eq!(descriptor.bus_type, BusTypeNvme.0);
        assert_eq!(bus_type_name(BusTypeNvme), "NVMe");
    }

    #[test]
    fn device_descriptor_allows_missing_identity_strings() {
        let bytes = descriptor_bytes(None, None, 17);
        let descriptor = parse_device_descriptor(&bytes).expect("descriptor should parse");
        assert_eq!(descriptor.vendor, "");
        assert_eq!(descriptor.product, "");
        assert_eq!(descriptor.model(), "");
        let bytes = descriptor_bytes(Some("Vendor"), None, 17);
        assert_eq!(parse_device_descriptor(&bytes).unwrap().model(), "Vendor");
    }

    #[test]
    fn device_descriptor_rejects_malformed_buffers() {
        assert!(parse_device_descriptor(&[]).is_err());
        assert!(parse_device_descriptor(&[0u8; 8]).is_err());

        let mut bytes = descriptor_bytes(Some("Vendor"), Some("Product"), 17);
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset),
            10_000,
        );
        assert!(parse_device_descriptor(&bytes).is_err());

        let mut bytes = descriptor_bytes(Some("Vendor"), None, 17);
        let start = read_u32_le(
            &bytes,
            offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset),
        )
        .unwrap() as usize;
        for byte in &mut bytes[start..] {
            *byte = b'X';
        }
        assert!(parse_device_descriptor(&bytes).is_err());
    }

    #[test]
    fn nvme_health_log_parses_warning_temperature_and_usage() {
        let mut log = [0u8; 512];
        log[0] = 0x04;
        log[1] = 0x36;
        log[2] = 0x01;
        log[5] = 7;
        let parsed = parse_nvme_health_log(&log).expect("health log should parse");
        assert_eq!(
            parsed,
            NvmeHealthLog {
                critical_warning: 0x04,
                temperature_kelvin: 310,
                percentage_used: 7,
            }
        );
        assert_eq!(nvme_remaining_health_percent(parsed.percentage_used), 93.0);
        let celsius = nvme_temperature_celsius(parsed.temperature_kelvin).unwrap();
        assert!((celsius - 36.85).abs() < 1e-9);
    }

    #[test]
    fn nvme_temperature_rejects_zero_and_implausible_values() {
        assert_eq!(nvme_temperature_celsius(0), None);
        assert_eq!(nvme_temperature_celsius(199), None);
        assert_eq!(nvme_temperature_celsius(401), None);
        assert_eq!(nvme_temperature_celsius(u16::MAX), None);
        assert!((nvme_temperature_celsius(273).unwrap() - (-0.15)).abs() < 1e-9);
        assert!(nvme_temperature_celsius(200).is_some());
        assert!(nvme_temperature_celsius(400).is_some());
    }

    #[test]
    fn nvme_remaining_health_clamps_percentage_used() {
        assert_eq!(nvme_remaining_health_percent(0), 100.0);
        assert_eq!(nvme_remaining_health_percent(50), 50.0);
        assert_eq!(nvme_remaining_health_percent(100), 0.0);
        assert_eq!(nvme_remaining_health_percent(101), 0.0);
        assert_eq!(nvme_remaining_health_percent(u8::MAX), 0.0);
    }

    #[test]
    fn nvme_health_log_rejects_short_buffers() {
        assert!(parse_nvme_health_log(&[]).is_err());
        assert!(parse_nvme_health_log(&[0u8; 5]).is_err());
        assert!(parse_nvme_health_log(&[0u8; 6]).is_ok());
    }

    #[test]
    fn nvme_health_response_parses_and_rejects_malformed() {
        let mut log = [0u8; 512];
        log[1] = 0x2c;
        log[2] = 0x01;
        log[5] = 12;
        let response = health_response(&log, 40, 512);
        let parsed = parse_nvme_health_response(&response).expect("response should parse");
        assert_eq!(parsed.temperature_kelvin, 300);
        assert_eq!(parsed.percentage_used, 12);

        assert!(parse_nvme_health_response(&response[..10]).is_err());
        assert!(parse_nvme_health_response(&health_response(&log, 16, 512)).is_err());
        assert!(parse_nvme_health_response(&health_response(&log, 40, 4)).is_err());
        assert!(parse_nvme_health_response(&response[..80]).is_err());
        assert!(parse_nvme_health_response(&health_response(&log, u32::MAX, 512)).is_err());
    }

    #[test]
    fn protocol_query_layout_matches_windows_contract() {
        assert_eq!(PROTOCOL_QUERY_HEADER_LEN, 8);
        assert_eq!(offset_of!(STORAGE_PROPERTY_QUERY, QueryType), 4);
        assert_eq!(
            offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData),
            8
        );
        assert_eq!(
            size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>(),
            8 + size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>()
        );
    }

    #[test]
    fn volume_disk_extents_parse_and_reject_malformed() {
        assert_eq!(
            parse_volume_disk_extents(&extents_bytes(&[0])).unwrap(),
            vec![0]
        );
        assert_eq!(
            parse_volume_disk_extents(&extents_bytes(&[0, 1])).unwrap(),
            vec![0, 1]
        );

        assert!(parse_volume_disk_extents(&[]).is_err());
        assert!(parse_volume_disk_extents(&extents_bytes(&[])).is_err());

        let mut huge_count = extents_bytes(&[0]);
        write_u32_le(
            &mut huge_count,
            offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents),
            100,
        );
        assert!(parse_volume_disk_extents(&huge_count).is_err());

        let truncated = extents_bytes(&[0, 1]);
        let cut =
            offset_of!(VOLUME_DISK_EXTENTS, Extents) + size_of::<DISK_EXTENT>() + size_of::<u32>();
        assert!(parse_volume_disk_extents(&truncated[..cut]).is_err());
    }

    #[test]
    fn volume_mappings_group_extents_and_partition_numbers() {
        let device = DeviceNumberInfo {
            device_number: 0,
            partition_number: 2,
        };
        assert_eq!(
            build_volume_mappings('C', &[0], Some(device)),
            vec![VolumeDiskMapping {
                letter: Some('C'),
                disk_number: 0,
                partition_number: Some(2),
            }]
        );

        assert_eq!(
            build_volume_mappings('D', &[0, 0, 1], Some(device)),
            vec![
                VolumeDiskMapping {
                    letter: Some('D'),
                    disk_number: 0,
                    partition_number: Some(2),
                },
                VolumeDiskMapping {
                    letter: Some('D'),
                    disk_number: 1,
                    partition_number: None,
                },
            ]
        );

        let fallback = DeviceNumberInfo {
            device_number: 1,
            partition_number: 5,
        };
        assert_eq!(
            build_volume_mappings('E', &[], Some(fallback)),
            vec![VolumeDiskMapping {
                letter: Some('E'),
                disk_number: 1,
                partition_number: Some(5),
            }]
        );
        assert!(build_volume_mappings('F', &[], None).is_empty());
    }

    #[test]
    fn device_number_and_disk_length_parsing_handle_bounds() {
        let mut bytes = vec![0u8; size_of::<STORAGE_DEVICE_NUMBER>()];
        write_u32_le(&mut bytes, offset_of!(STORAGE_DEVICE_NUMBER, DeviceType), 7);
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber),
            3,
        );
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_DEVICE_NUMBER, PartitionNumber),
            4,
        );
        assert_eq!(
            parse_device_number(&bytes).unwrap(),
            DeviceNumberInfo {
                device_number: 3,
                partition_number: 4,
            }
        );
        assert!(parse_device_number(&bytes[..8]).is_err());

        let size = 1_000_000_000_000i64;
        let mut bytes = vec![0u8; size_of::<GET_LENGTH_INFORMATION>()];
        let offset = offset_of!(GET_LENGTH_INFORMATION, Length);
        bytes[offset..offset + 8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(parse_disk_length(&bytes).unwrap(), size as u64);

        bytes[offset..offset + 8].copy_from_slice(&0i64.to_le_bytes());
        assert!(parse_disk_length(&bytes).is_err());
        bytes[offset..offset + 8].copy_from_slice(&(-1i64).to_le_bytes());
        assert!(parse_disk_length(&bytes).is_err());
        assert!(parse_disk_length(&[0u8; 4]).is_err());
    }

    #[test]
    fn predict_failure_parsing_handles_status_and_short_buffers() {
        let mut bytes = vec![0u8; size_of::<STORAGE_PREDICT_FAILURE>()];
        assert!(!parse_predict_failure(&bytes).unwrap());
        write_u32_le(
            &mut bytes,
            offset_of!(STORAGE_PREDICT_FAILURE, PredictFailure),
            1,
        );
        assert!(parse_predict_failure(&bytes).unwrap());
        assert!(parse_predict_failure(&bytes[..2]).is_err());
    }
}
