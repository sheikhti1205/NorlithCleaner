//! Read-only Windows network adapter snapshot from the interface table.
//!
//! The reader copies the rows of `GetIfTable2` and frees the table straight
//! afterwards. It only reports metadata and cumulative counters; nothing here
//! changes network state.

use core::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};

/// Upper bound on rows copied from the interface table, as a guard against a
/// malformed table header.
const MAX_ADAPTER_ROWS: usize = 16_384;

/// Bit 0 of `MIB_IF_ROW2_0`: the interface is backed by hardware.
const HARDWARE_INTERFACE_FLAG: u8 = 0x01;
/// Bit 1 of `MIB_IF_ROW2_0`: the interface is a filter interface.
const FILTER_INTERFACE_FLAG: u8 = 0x02;

/// One network adapter's metadata and cumulative byte counters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkAdapterSample {
    pub id: u64,
    pub if_index: u32,
    pub alias: String,
    pub description: String,
    pub if_type: u32,
    pub oper_up: bool,
    pub connected: bool,
    pub hardware_interface: bool,
    pub filter_interface: bool,
    pub receive_link_speed_bps: u64,
    pub transmit_link_speed_bps: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

/// Read-only network state at one instant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkSnapshot {
    pub adapters: Vec<NetworkAdapterSample>,
    pub error: Option<String>,
}

/// Keeps the Windows interface table alive until it can be freed.
struct MibTableGuard(*mut MIB_IF_TABLE2);

impl Drop for MibTableGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeMibTable(self.0 as *const c_void) };
        }
    }
}

/// Reads every adapter row Windows reports.
pub fn read_network() -> NetworkSnapshot {
    let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
    let status = unsafe { GetIfTable2(&mut table) };
    let _guard = MibTableGuard(table);

    if status != ERROR_SUCCESS {
        return NetworkSnapshot {
            adapters: Vec::new(),
            error: Some(format!(
                "The Windows interface table could not be read (Win32 error {}).",
                status.0
            )),
        };
    }

    if table.is_null() {
        return NetworkSnapshot {
            adapters: Vec::new(),
            error: Some("Windows returned no interface table.".to_string()),
        };
    }

    let (rows, count) = unsafe {
        let count = (*table).NumEntries as usize;
        let rows = ptr::addr_of!((*table).Table) as *const MIB_IF_ROW2;
        (rows, count)
    };

    if count > MAX_ADAPTER_ROWS {
        return NetworkSnapshot {
            adapters: Vec::new(),
            error: Some(format!(
                "Windows reported an implausible interface count ({count})."
            )),
        };
    }

    let mut adapters = Vec::with_capacity(count);
    for index in 0..count {
        let row = unsafe { rows.add(index).read() };
        adapters.push(adapter_from_row(&row));
    }

    NetworkSnapshot {
        adapters,
        error: None,
    }
}

fn adapter_from_row(row: &MIB_IF_ROW2) -> NetworkAdapterSample {
    let luid = unsafe { row.InterfaceLuid.Value };
    let (hardware_interface, filter_interface) =
        decode_interface_flags(row.InterfaceAndOperStatusFlags._bitfield);

    NetworkAdapterSample {
        id: adapter_id(luid, row.InterfaceIndex),
        if_index: row.InterfaceIndex,
        alias: trim_utf16(&row.Alias),
        description: trim_utf16(&row.Description),
        if_type: row.Type,
        oper_up: row.OperStatus == IfOperStatusUp,
        connected: row.MediaConnectState == MediaConnectStateConnected,
        hardware_interface,
        filter_interface,
        receive_link_speed_bps: row.ReceiveLinkSpeed,
        transmit_link_speed_bps: row.TransmitLinkSpeed,
        in_octets: row.InOctets,
        out_octets: row.OutOctets,
    }
}

/// Decodes the hardware and filter bits from `InterfaceAndOperStatusFlags`.
///
/// windows 0.101 exposes the bitfield only as a raw byte. The Windows header
/// declares `HardwareInterface` first and `FilterInterface` second, at bits
/// 0 and 1.
fn decode_interface_flags(bits: u8) -> (bool, bool) {
    (
        bits & HARDWARE_INTERFACE_FLAG != 0,
        bits & FILTER_INTERFACE_FLAG != 0,
    )
}

fn adapter_id(luid: u64, if_index: u32) -> u64 {
    if luid != 0 {
        luid
    } else {
        u64::from(if_index)
    }
}

/// Whether an adapter is an aggregate that should not count toward totals.
///
/// Loopback and filter interfaces carry traffic that is not real link usage.
/// Hardware adapters such as Wi-Fi are kept, and non-hardware links such as
/// VPN or tunnel adapters are kept as well.
pub fn is_aggregate_adapter(adapter: &NetworkAdapterSample) -> bool {
    adapter.filter_interface || adapter.if_type == IF_TYPE_SOFTWARE_LOOPBACK
}

/// Converts a fixed UTF-16 buffer to a string up to the first NUL, lossily.
pub fn trim_utf16(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Per-second rate from two cumulative byte counters.
///
/// Returns `None` when the elapsed time cannot give a rate. A counter that
/// moved backward is treated as a reset and yields a zero rate.
pub fn rate_from_delta(prev: u64, curr: u64, elapsed_secs: f64) -> Option<f64> {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return None;
    }
    if curr <= prev {
        return Some(0.0);
    }
    let rate = (curr - prev) as f64 / elapsed_secs;
    rate.is_finite().then_some(rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(
        if_type: u32,
        hardware_interface: bool,
        filter_interface: bool,
    ) -> NetworkAdapterSample {
        NetworkAdapterSample {
            id: 1,
            if_index: 1,
            alias: "Ethernet".to_string(),
            description: "Test adapter".to_string(),
            if_type,
            oper_up: true,
            connected: true,
            hardware_interface,
            filter_interface,
            receive_link_speed_bps: 1_000_000_000,
            transmit_link_speed_bps: 1_000_000_000,
            in_octets: 0,
            out_octets: 0,
        }
    }

    #[test]
    fn trim_utf16_stops_at_first_nul() {
        assert_eq!(trim_utf16(&[0x0041, 0x0042, 0, 0x0043]), "AB");
    }

    #[test]
    fn trim_utf16_keeps_full_buffer_without_nul() {
        assert_eq!(trim_utf16(&[0x0048, 0x0069]), "Hi");
    }

    #[test]
    fn trim_utf16_is_lossy_for_unpaired_surrogates() {
        assert_eq!(trim_utf16(&[0xD800, 0x0041, 0]), "\u{FFFD}A");
    }

    #[test]
    fn trim_utf16_handles_empty_buffer() {
        assert_eq!(trim_utf16(&[]), "");
    }

    #[test]
    fn decode_interface_flags_reads_hardware_and_filter_bits() {
        assert_eq!(decode_interface_flags(0), (false, false));
        assert_eq!(decode_interface_flags(0x01), (true, false));
        assert_eq!(decode_interface_flags(0x02), (false, true));
        assert_eq!(decode_interface_flags(0x03), (true, true));
        assert_eq!(decode_interface_flags(0xFC), (false, false));
    }

    #[test]
    fn adapter_id_prefers_luid_and_falls_back_to_index() {
        assert_eq!(adapter_id(0x1234, 7), 0x1234);
        assert_eq!(adapter_id(0, 7), 7);
    }

    #[test]
    fn aggregate_excludes_loopback_and_filter_only() {
        assert!(is_aggregate_adapter(&sample(
            IF_TYPE_SOFTWARE_LOOPBACK,
            false,
            false
        )));
        assert!(is_aggregate_adapter(&sample(6, true, true)));
        assert!(!is_aggregate_adapter(&sample(6, true, false)));
        // Wi-Fi is hardware and kept.
        assert!(!is_aggregate_adapter(&sample(71, true, false)));
        // A tunnel or VPN adapter is not hardware but is still kept.
        assert!(!is_aggregate_adapter(&sample(53, false, false)));
    }

    #[test]
    fn rate_from_delta_computes_bytes_per_second() {
        assert_eq!(rate_from_delta(1_000, 4_000, 2.0), Some(1_500.0));
        assert_eq!(rate_from_delta(10, 10, 1.0), Some(0.0));
    }

    #[test]
    fn rate_from_delta_treats_backward_counter_as_reset() {
        assert_eq!(rate_from_delta(5_000, 100, 2.0), Some(0.0));
    }

    #[test]
    fn rate_from_delta_rejects_unusable_elapsed_time() {
        assert_eq!(rate_from_delta(1, 2, 0.0), None);
        assert_eq!(rate_from_delta(1, 2, -1.0), None);
        assert_eq!(rate_from_delta(1, 2, f64::NAN), None);
        assert_eq!(rate_from_delta(1, 2, f64::INFINITY), None);
    }
}
