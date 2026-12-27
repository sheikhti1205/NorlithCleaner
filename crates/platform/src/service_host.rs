//! Windows service host loop for the optional pre-sign-in recorder.
//!
//! The service is one process running the same executable with `--service`.
//! It samples machine-wide totals only (CPU, memory, optional aggregate network
//! rates), appends bounded batches to the checksummed machine log under
//! ProgramData, and never opens the UI, schedules, media or personal stores.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{GetLastError, FILETIME};
use windows::Win32::System::Threading::GetSystemTimes;

use crate::machine_log::{append_machine_samples, machine_log_dir_from_programdata, MachineSample};
use crate::memory::capture_snapshot;
use crate::network::{is_aggregate_adapter, rate_from_delta, read_network};
use crate::service::{SERVICE_ARGUMENT, SERVICE_NAME};

const SERVICE_WIN32_OWN_PROCESS: u32 = 0x0000_0010;
const SERVICE_STOPPED: u32 = 1;
const SERVICE_START_PENDING: u32 = 2;
const SERVICE_STOP_PENDING: u32 = 3;
const SERVICE_RUNNING: u32 = 4;
const SERVICE_ACCEPT_STOP: u32 = 0x0000_0001;
const SERVICE_ACCEPT_SHUTDOWN: u32 = 0x0000_0004;
const SERVICE_CONTROL_INTERROGATE: u32 = 0x0000_0004;
const SERVICE_CONTROL_STOP: u32 = 0x0000_0001;
const SERVICE_CONTROL_SHUTDOWN: u32 = 0x0000_0005;
const ERROR_FAILED_SERVICE_CONTROLLER_CONNECT: u32 = 1063;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const FLUSH_BATCH: usize = 5;
/// Machine log path used when ProgramData is not readable.
const FALLBACK_MACHINE_DIR: &str = r"C:\ProgramData\NorlithCleaner";

#[repr(C)]
struct ServiceStatus {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    check_point: u32,
    wait_hint: u32,
}

#[repr(C)]
struct ServiceTableEntryW {
    service_name: *mut u16,
    service_proc: Option<unsafe extern "system" fn(u32, *mut *mut u16)>,
}

#[link(name = "advapi32")]
extern "system" {
    fn StartServiceCtrlDispatcherW(table: *const ServiceTableEntryW) -> i32;
    fn RegisterServiceCtrlHandlerExW(
        service_name: *const u16,
        handler: Option<unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32>,
        context: *mut c_void,
    ) -> *mut c_void;
    fn SetServiceStatus(handle: *mut c_void, status: *const ServiceStatus) -> i32;
}

static STATUS_HANDLE: AtomicIsize = AtomicIsize::new(0);
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static CURRENT_STATE: AtomicU32 = AtomicU32::new(SERVICE_STOPPED);

/// Resolves the machine data folder for the service process.
pub fn service_machine_dir() -> PathBuf {
    std::env::var("PROGRAMDATA")
        .ok()
        .and_then(|value| machine_log_dir_from_programdata(&value))
        .unwrap_or_else(|| PathBuf::from(FALLBACK_MACHINE_DIR))
}

/// Starts the SCM dispatcher for the recorder service. Must be called by the
/// executable started with `--service`.
pub fn run_service_host() -> Result<(), String> {
    let mut name: Vec<u16> = SERVICE_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let table = [
        ServiceTableEntryW {
            service_name: name.as_mut_ptr(),
            service_proc: Some(service_main),
        },
        ServiceTableEntryW {
            service_name: std::ptr::null_mut(),
            service_proc: None,
        },
    ];
    STOP_REQUESTED.store(false, Ordering::SeqCst);
    CURRENT_STATE.store(SERVICE_STOPPED, Ordering::SeqCst);
    STATUS_HANDLE.store(0, Ordering::SeqCst);
    let result = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if result == 0 {
        let error = unsafe { GetLastError().0 };
        if error == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT {
            return Err(format!(
                "Norlith Cleaner recorder: --service must be started by the Windows service manager (error {error})."
            ));
        }
        return Err(format!(
            "Norlith Cleaner recorder: the service dispatcher failed with Win32 error {error}."
        ));
    }
    Ok(())
}

unsafe extern "system" fn service_control_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP_REQUESTED.store(true, Ordering::SeqCst);
            publish_status(SERVICE_STOP_PENDING, 0);
        }
        SERVICE_CONTROL_INTERROGATE => {
            let state = CURRENT_STATE.load(Ordering::SeqCst);
            publish_status(state, 0);
        }
        _ => {}
    }
    0
}

fn publish_status(state: u32, exit_code: u32) {
    CURRENT_STATE.store(state, Ordering::SeqCst);
    let handle = STATUS_HANDLE.load(Ordering::SeqCst) as *mut c_void;
    if handle.is_null() {
        return;
    }
    let controls = match state {
        SERVICE_START_PENDING | SERVICE_STOP_PENDING | SERVICE_STOPPED => 0,
        _ => SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
    };
    let status = ServiceStatus {
        service_type: SERVICE_WIN32_OWN_PROCESS,
        current_state: state,
        controls_accepted: controls,
        win32_exit_code: exit_code,
        service_specific_exit_code: 0,
        check_point: 0,
        wait_hint: 3_000,
    };
    unsafe {
        let _ = SetServiceStatus(handle, &status);
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name: Vec<u16> = SERVICE_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        RegisterServiceCtrlHandlerExW(
            name.as_ptr(),
            Some(service_control_handler),
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() {
        return;
    }
    STATUS_HANDLE.store(handle as isize, Ordering::SeqCst);
    publish_status(SERVICE_START_PENDING, 0);
    run_recorder_loop(service_machine_dir());
    publish_status(SERVICE_STOPPED, 0);
}

/// Runs the sampling loop until `STOP_REQUESTED` is set. Exposed for tests and
/// the service main; writes only bounded machine-total batches.
fn run_recorder_loop(dir: PathBuf) {
    let (now_unix, uptime_ms) = unix_now_and_uptime();
    let mut sampler = ServiceSampler::new(now_unix, uptime_ms);
    let mut pending: Vec<MachineSample> = Vec::with_capacity(FLUSH_BATCH);
    let mut next_sample = Instant::now();
    publish_status(SERVICE_RUNNING, 0);
    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        if Instant::now() >= next_sample {
            let (now_unix, uptime_ms) = unix_now_and_uptime();
            pending.push(sampler.sample(now_unix, uptime_ms));
            next_sample = Instant::now() + SAMPLE_INTERVAL;
            if pending.len() >= FLUSH_BATCH {
                flush_batch(&dir, &mut pending);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !pending.is_empty() {
        flush_batch(&dir, &mut pending);
    }
}

fn flush_batch(dir: &PathBuf, pending: &mut Vec<MachineSample>) {
    if pending.is_empty() {
        return;
    }
    if let Err(error) = append_machine_samples(dir, pending) {
        eprintln!("Norlith Cleaner recorder: {error}");
    }
    pending.clear();
}

/// Pure sampling state for one service process; first observation has no CPU
/// rate until two cumulative CPU snapshots are available.
pub struct ServiceSampler {
    boot_id: String,
    sequence: u64,
    cpu_totals: Option<(u64, u64, u64)>,
    network_totals: Option<(u64, u64, Instant)>,
}

impl ServiceSampler {
    pub fn new(now_unix: u64, uptime_ms: u64) -> Self {
        let boot_unix = now_unix.saturating_sub(uptime_ms / 1_000);
        Self {
            boot_id: format!("boot-{boot_unix}"),
            sequence: 0,
            cpu_totals: None,
            network_totals: None,
        }
    }

    pub fn sample(&mut self, now_unix: u64, uptime_ms: u64) -> MachineSample {
        self.sequence = self.sequence.saturating_add(1);
        let cpu_percent = read_cpu_times().and_then(|current| {
            let previous = self.cpu_totals.replace(current);
            previous.and_then(|before| cpu_percent_between(before, current))
        });
        let (memory_total_bytes, memory_used_bytes) = match capture_snapshot() {
            Ok(snapshot) => {
                let total = snapshot.total_physical_bytes;
                let available = snapshot.available_physical_bytes;
                (Some(total), Some(total.saturating_sub(available)))
            }
            Err(_) => (None, None),
        };
        let network = read_network();
        let aggregate: Option<(u64, u64)> =
            if network.error.is_none() && !network.adapters.is_empty() {
                let mut received = 0u64;
                let mut sent = 0u64;
                let mut any = false;
                for adapter in &network.adapters {
                    if is_aggregate_adapter(adapter) {
                        continue;
                    }
                    any = true;
                    received = received.saturating_add(adapter.in_octets);
                    sent = sent.saturating_add(adapter.out_octets);
                }
                any.then_some((received, sent))
            } else {
                None
            };
        let (network_receive_bytes_per_second, network_send_bytes_per_second) = match aggregate {
            Some((received, sent)) => {
                let now = Instant::now();
                let previous = self.network_totals.replace((received, sent, now));
                match previous {
                    Some((old_received, old_sent, old_at)) => {
                        let elapsed = now.duration_since(old_at).as_secs_f64();
                        let rx = rate_from_delta(old_received, received, elapsed)
                            .map(|value| value.max(0.0).round() as u64);
                        let tx = rate_from_delta(old_sent, sent, elapsed)
                            .map(|value| value.max(0.0).round() as u64);
                        (rx, tx)
                    }
                    None => (None, None),
                }
            }
            None => (None, None),
        };
        MachineSample {
            boot_id: self.boot_id.clone(),
            sequence: self.sequence,
            at_unix: now_unix,
            uptime_ms,
            cpu_percent,
            memory_total_bytes,
            memory_used_bytes,
            disk_read_bytes_per_second: None,
            disk_write_bytes_per_second: None,
            network_receive_bytes_per_second,
            network_send_bytes_per_second,
        }
    }
}

fn cpu_percent_between(before: (u64, u64, u64), after: (u64, u64, u64)) -> Option<f32> {
    let idle_delta = after.0.saturating_sub(before.0);
    let kernel_delta = after.1.saturating_sub(before.1);
    let user_delta = after.2.saturating_sub(before.2);
    let total = kernel_delta.saturating_add(user_delta);
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(idle_delta);
    Some(((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

fn filetime_to_u64(value: FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

fn read_cpu_times() -> Option<(u64, u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetSystemTimes(
            Some(&mut idle as *mut FILETIME),
            Some(&mut kernel as *mut FILETIME),
            Some(&mut user as *mut FILETIME),
        )
    }
    .ok()?;
    Some((
        filetime_to_u64(idle),
        filetime_to_u64(kernel),
        filetime_to_u64(user),
    ))
}

fn unix_now_and_uptime() -> (u64, u64) {
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let uptime_ms = unsafe { GetTickCount64() };
    (now_unix, uptime_ms)
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

/// Whether the executable was launched in the service role.
pub fn is_service_launch(arguments: &[String]) -> bool {
    arguments
        .iter()
        .any(|argument| argument == SERVICE_ARGUMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percentage_uses_cumulative_deltas_and_handles_first_sample() {
        assert_eq!(
            cpu_percent_between((100, 200, 100), (120, 240, 160)),
            Some(80.0)
        );
        assert_eq!(cpu_percent_between((100, 200, 100), (100, 200, 100)), None);
        assert_eq!(cpu_percent_between((0, 0, 0), (100, 100, 0)), Some(0.0));
    }

    #[test]
    fn first_sample_has_no_cpu_rate_but_reports_machine_memory() {
        let mut sampler = ServiceSampler::new(1_800_000_000, 5_000);
        let first = sampler.sample(1_800_000_000, 5_000);
        assert_eq!(first.boot_id, "boot-1799999995");
        assert_eq!(first.sequence, 1);
        assert_eq!(first.cpu_percent, None);
        assert!(first.memory_total_bytes.is_some());
        assert!(first.memory_used_bytes.is_some());
        assert_eq!(first.disk_read_bytes_per_second, None);
        let second = sampler.sample(1_800_000_002, 7_000);
        assert_eq!(second.sequence, 2);
        if let Some(cpu) = second.cpu_percent {
            assert!((0.0..=100.0).contains(&cpu));
        }
    }

    #[test]
    fn service_argument_detection_is_exact() {
        assert!(is_service_launch(&[SERVICE_ARGUMENT.to_string()]));
        assert!(!is_service_launch(&["--serviceman".to_string()]));
        assert!(!is_service_launch(&[]));
    }

    #[test]
    fn service_machine_dir_uses_programdata_when_present() {
        let dir = service_machine_dir();
        assert!(dir.to_string_lossy().contains("NorlithCleaner"));
    }
}
