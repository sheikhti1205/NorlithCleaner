//! Live machine readings for the rail: CPU, GPU, memory and disk.
//!
//! CPU, memory and disk capacity come from the kernel calls; GPU engine usage,
//! disk activity and disk read/write rates come from Performance Data Helper
//! counters, so the rings reflect what the machine is doing now rather than a
//! usage share that barely moves.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::mem::size_of;
use std::time::Instant;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};

use crate::rail_paint::{CardMetric, CardRow};
use norlith_platform::npu::{
    luid_parts_to_u64, read_dxcore_discrete_classifications, read_npu_devices, NpuDeviceFacts,
};

use self::telemetry::{
    CoreSample, CpuSnapshot, DriveKind, DriveSample, GpuAdapterSample, GpuEngineSample,
    GpuProcessSample, GpuSnapshot, MachineSnapshot, MemoryComposition, MemorySnapshot,
    NetworkAdapterSample, NetworkSnapshot, NpuSnapshot, ProcessActionMask, ProcessIdentity,
    ProcessSample, StorageSnapshot,
};

#[path = "telemetry.rs"]
pub mod telemetry;

type PdhQuery = isize;
type PdhCounter = isize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PdhValue {
    status: u32,
    _padding: u32,
    double_value: f64,
}

#[repr(C)]
struct PdhItem {
    name: *const u16,
    value: PdhValue,
}

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(datasource: *const u16, userdata: usize, query: *mut PdhQuery) -> u32;
    fn PdhAddEnglishCounterW(
        query: PdhQuery,
        path: *const u16,
        userdata: usize,
        counter: *mut PdhCounter,
    ) -> u32;
    fn PdhCollectQueryData(query: PdhQuery) -> u32;
    fn PdhGetFormattedCounterValue(
        counter: PdhCounter,
        format: u32,
        kind: *mut u32,
        value: *mut PdhValue,
    ) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: PdhCounter,
        format: u32,
        buffer_size: *mut u32,
        item_count: *mut u32,
        buffer: *mut PdhItem,
    ) -> u32;
    fn PdhCloseQuery(query: PdhQuery) -> u32;
}

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

/// Longest GPU Engine instance name read from a formatted counter array, in
/// UTF-16 units. Real names run well under this; a name with no terminator
/// inside the bound is treated as malformed.
const PDH_NAME_LIMIT: usize = 512;
/// Safety bounds for wildcard PDH arrays: real GPU/process arrays stay far
/// below these, while a corrupt count cannot demand an unbounded allocation.
const PDH_ARRAY_MAX_ITEMS: usize = 250_000;
const PDH_ARRAY_MAX_BYTES: usize = 32 * 1024 * 1024;

/// A formatted counter instance name and its value, when the item's status and
/// number are usable. Keeping a failed item's name lets presence detection see
/// an adapter even when its activity value is temporarily invalid.
type NamedEntry = (String, Option<f64>);

/// One sample for all six rail readings, indexed in `RailMetric` order:
/// CPU, GPU, memory, disk, battery, network. A `None` value means the platform
/// did not report a usable reading and is drawn as unavailable, never zero.
#[derive(Clone, PartialEq)]
pub struct Readings {
    pub values: [Option<f32>; 6],
    pub cards: [CardMetric; 6],
}

#[derive(Clone, Copy, Default)]
struct NetworkCounterBaseline {
    in_octets: u64,
    out_octets: u64,
    received_total: u64,
    sent_total: u64,
}

/// Cached static NPU facts from Plug and Play and DXCore.
///
/// Enumerating SetupAPI and DXCore is relatively expensive, so the sampler
/// reads it once per observed set of live neural-engine LUIDs and retries when
/// enumeration reported an error or the LUID set changed.
#[derive(Default)]
struct NpuFactsCache {
    devices: Vec<NpuDeviceFacts>,
    observed_luids: Vec<u64>,
    loaded: bool,
}

/// CPU, GPU, memory and disk share, each 0..=1, in the rail's order.
pub struct Sampler {
    last_idle: u64,
    last_kernel: u64,
    last_user: u64,
    cpu: f32,
    kernel_busy: f32,
    user_share: f32,
    cpu_measured: bool,
    query: PdhQuery,
    disk_time: PdhCounter,
    disk_read: PdhCounter,
    disk_write: PdhCounter,
    gpu: PdhCounter,
    gpu_adapter_dedicated: PdhCounter,
    gpu_adapter_shared: PdhCounter,
    cpu_cores: PdhCounter,
    process_cpu: PdhCounter,
    process_working_set: PdhCounter,
    process_id: PdhCounter,
    network_sample_at: Option<Instant>,
    network_baselines: HashMap<u64, NetworkCounterBaseline>,
    npu_facts: NpuFactsCache,
}

struct CpuRefresh {
    responded: bool,
    measured: bool,
}

fn filetime_ticks(value: &FILETIME) -> u64 {
    ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn cpu_times() -> Option<(u64, u64, u64)> {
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
        filetime_ticks(&idle),
        filetime_ticks(&kernel),
        filetime_ticks(&user),
    ))
}

impl Sampler {
    pub fn new() -> Sampler {
        let mut sampler = Sampler {
            last_idle: 0,
            last_kernel: 0,
            last_user: 0,
            cpu: 0.0,
            kernel_busy: 0.0,
            user_share: 0.0,
            cpu_measured: false,
            query: 0,
            disk_time: 0,
            disk_read: 0,
            disk_write: 0,
            gpu: 0,
            gpu_adapter_dedicated: 0,
            gpu_adapter_shared: 0,
            cpu_cores: 0,
            process_cpu: 0,
            process_working_set: 0,
            process_id: 0,
            network_sample_at: None,
            network_baselines: HashMap::new(),
            npu_facts: NpuFactsCache::default(),
        };
        if let Some((idle, kernel, user)) = cpu_times() {
            sampler.last_idle = idle;
            sampler.last_kernel = kernel;
            sampler.last_user = user;
        }
        unsafe {
            let mut query: PdhQuery = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) == 0 && query != 0 {
                sampler.query = query;
                sampler.disk_time = add_counter(query, r"\PhysicalDisk(_Total)\% Disk Time");
                sampler.disk_read =
                    add_counter(query, r"\PhysicalDisk(_Total)\Disk Read Bytes/sec");
                sampler.disk_write =
                    add_counter(query, r"\PhysicalDisk(_Total)\Disk Write Bytes/sec");
                sampler.gpu = add_counter(query, r"\GPU Engine(*)\Utilization Percentage");
                sampler.gpu_adapter_dedicated =
                    add_counter(query, r"\GPU Adapter Memory(*)\Dedicated Usage");
                sampler.gpu_adapter_shared =
                    add_counter(query, r"\GPU Adapter Memory(*)\Shared Usage");
                sampler.cpu_cores = add_counter(query, r"\Processor(*)\% Processor Time");
                sampler.process_cpu = add_counter(query, r"\Process(*)\% Processor Time");
                sampler.process_working_set = add_counter(query, r"\Process(*)\Working Set");
                sampler.process_id = add_counter(query, r"\Process(*)\ID Process");
                let _ = PdhCollectQueryData(query);
            }
        }
        sampler.prime_network();
        sampler
    }

    fn refresh_npu_facts(&mut self, observed_luids: &[u64]) {
        let needs_refresh = !self.npu_facts.loaded
            || self.npu_facts.observed_luids != observed_luids
            || self
                .npu_facts
                .devices
                .iter()
                .any(|device| device.error.is_some());
        if !needs_refresh {
            return;
        }
        self.npu_facts.devices = read_npu_devices();
        self.npu_facts.observed_luids = observed_luids.to_vec();
        self.npu_facts.loaded = true;
    }

    fn prime_network(&mut self) {
        let snapshot = norlith_platform::network::read_network();
        if snapshot.error.is_some() {
            return;
        }
        for adapter in snapshot.adapters {
            if norlith_platform::network::is_aggregate_adapter(&adapter) {
                continue;
            }
            self.network_baselines.insert(
                adapter.id,
                NetworkCounterBaseline {
                    in_octets: adapter.in_octets,
                    out_octets: adapter.out_octets,
                    received_total: 0,
                    sent_total: 0,
                },
            );
        }
        self.network_sample_at = Some(Instant::now());
    }

    fn refresh_cpu(&mut self) -> CpuRefresh {
        let Some((idle, kernel, user_ticks)) = cpu_times() else {
            return CpuRefresh {
                responded: false,
                measured: false,
            };
        };
        let delta_idle = idle.saturating_sub(self.last_idle);
        let delta_kernel = kernel.saturating_sub(self.last_kernel);
        let delta_user = user_ticks.saturating_sub(self.last_user);
        let total = delta_kernel + delta_user;
        let mut measured = false;
        if total > 0 {
            let busy = total.saturating_sub(delta_idle);
            self.cpu = (busy as f64 / total as f64).clamp(0.0, 1.0) as f32;
            let busy_kernel = delta_kernel.saturating_sub(delta_idle);
            self.kernel_busy = (busy_kernel as f64 / total as f64).clamp(0.0, 1.0) as f32;
            self.user_share = (delta_user as f64 / total as f64).clamp(0.0, 1.0) as f32;
            self.cpu_measured = true;
            measured = true;
        }
        self.last_idle = idle;
        self.last_kernel = kernel;
        self.last_user = user_ticks;
        CpuRefresh {
            responded: true,
            measured,
        }
    }

    /// Refreshes and returns the readings.
    pub fn sample(&mut self) -> Readings {
        let refresh = self.refresh_cpu();
        let mut user = 0.0_f32;
        let mut kernel_busy = 0.0_f32;
        if refresh.responded {
            kernel_busy = self.kernel_busy;
            user = self.user_share;
        }

        if self.query != 0 {
            unsafe {
                let _ = PdhCollectQueryData(self.query);
            }
        }
        let disk_activity = self
            .read_counter(self.disk_time, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100)
            .map(|value| (value / 100.0).clamp(0.0, 1.0) as f32)
            .unwrap_or(0.0);
        let read_rate = self
            .read_counter(self.disk_read, PDH_FMT_DOUBLE)
            .unwrap_or(0.0)
            .max(0.0);
        let write_rate = self
            .read_counter(self.disk_write, PDH_FMT_DOUBLE)
            .unwrap_or(0.0)
            .max(0.0);
        let gpu_share = self.gpu_utilization().unwrap_or(0.0);
        let (memory_share, memory_used, memory_total) = memory_stats();
        let (disk_share, disk_used, disk_total) = disk_stats();
        let (vram_share, vram_used, vram_budget) = gpu_memory();
        let processors = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1);
        let percent = |share: f32| share.clamp(0.0, 1.0) * 100.0;

        let power = norlith_platform::power::read_power();
        let battery_share = if power.error.is_some() || power.battery_present == Some(false) {
            None
        } else {
            power
                .percent
                .map(|percent| (percent / 100.0).clamp(0.0, 1.0) as f32)
        };
        let battery_state = if power.error.is_some() {
            "Status unavailable".to_string()
        } else if power.battery_present == Some(false) {
            "No battery present".to_string()
        } else if power.charging == Some(true) {
            "Charging".to_string()
        } else if power.ac_online == Some(true) {
            "Plugged in".to_string()
        } else {
            "On battery".to_string()
        };
        let battery_charge = power
            .percent
            .map(|percent| format!("{percent:.0}%"))
            .unwrap_or_else(|| "Unavailable".to_string());
        let battery_rate = power
            .rate_watts
            .map(|watts| format!("{watts:.1} W reported"))
            .unwrap_or_else(|| "Rate unavailable".to_string());
        let battery_rate_meta = power
            .rate_watts
            .map(|watts| format!("{watts:.1} W"))
            .unwrap_or_else(|| "Rate unavailable".to_string());

        let network = self.network_snapshot();
        let mut receive_rate = 0.0_f64;
        let mut transmit_rate = 0.0_f64;
        let mut connected_adapters = 0usize;
        let mut link_share: Option<f32> = None;
        for adapter in network.adapters.as_deref().unwrap_or(&[]) {
            if !adapter.connected && !adapter.oper_up {
                continue;
            }
            connected_adapters += 1;
            let receive = adapter
                .receive_rate_bytes_per_second
                .unwrap_or(0.0)
                .max(0.0);
            let transmit = adapter
                .transmit_rate_bytes_per_second
                .unwrap_or(0.0)
                .max(0.0);
            receive_rate += receive;
            transmit_rate += transmit;
            let speed = adapter
                .receive_link_speed_bps
                .max(adapter.transmit_link_speed_bps);
            if speed > 0 {
                let share = ((receive + transmit) * 8.0 / speed as f64).clamp(0.0, 1.0) as f32;
                link_share = Some(link_share.map_or(share, |current: f32| current.max(share)));
            }
        }
        let network_share = if connected_adapters == 0 {
            None
        } else {
            link_share
        };
        let network_rate_summary = format!(
            "rx {}  tx {}",
            format_rate(receive_rate),
            format_rate(transmit_rate)
        );
        let network_figure = match (network.error.as_deref(), connected_adapters, network_share) {
            (Some(_), _, _) => "Unavailable".to_string(),
            (None, 0, _) => "No adapter".to_string(),
            (None, _, Some(share)) => format!("{:.0}% link", share * 100.0),
            (None, _, None) => "Link speed n/a".to_string(),
        };

        let cards = [
            CardMetric {
                title: "Processor",
                rows: [
                    CardRow {
                        label: "Processor",
                        meta: format!("{processors} logical processors"),
                        share: self.cpu,
                        figure: format!("{:.0}% used", percent(self.cpu)),
                    },
                    CardRow {
                        label: "Kernel",
                        meta: format!("user {:.0}%", percent(user)),
                        share: kernel_busy,
                        figure: format!("{:.0}% kernel", percent(kernel_busy)),
                    },
                ],
            },
            CardMetric {
                title: "Graphics",
                rows: [
                    CardRow {
                        label: "Graphics",
                        meta: "GPU engines".to_string(),
                        share: gpu_share,
                        figure: format!("{:.0}% used", percent(gpu_share)),
                    },
                    CardRow {
                        label: "Memory",
                        meta: format!(
                            "{} MB of {} MB",
                            vram_used / (1024 * 1024),
                            vram_budget / (1024 * 1024)
                        ),
                        share: vram_share,
                        figure: format!("{:.0}% used", percent(vram_share)),
                    },
                ],
            },
            CardMetric {
                title: "Memory Usage",
                rows: [
                    CardRow {
                        label: "In use",
                        meta: format!(
                            "{:.1} GB of {:.1} GB",
                            memory_used as f64 / 1_073_741_824.0,
                            memory_total as f64 / 1_073_741_824.0
                        ),
                        share: memory_share,
                        figure: format!("{:.0}% used", percent(memory_share)),
                    },
                    CardRow {
                        label: "Available",
                        meta: format!(
                            "{:.1} GB",
                            (memory_total.saturating_sub(memory_used)) as f64 / 1_073_741_824.0
                        ),
                        share: 1.0 - memory_share,
                        figure: format!("{:.0}% free", percent(1.0 - memory_share)),
                    },
                ],
            },
            CardMetric {
                title: "Disk",
                rows: [
                    CardRow {
                        label: "Used space",
                        meta: format!(
                            "{:.0} GB of {:.0} GB",
                            disk_used as f64 / 1_073_741_824.0,
                            disk_total as f64 / 1_073_741_824.0
                        ),
                        share: disk_share,
                        figure: format!("{:.0}% used", percent(disk_share)),
                    },
                    CardRow {
                        label: "Activity",
                        meta: format!(
                            "Read {}, write {}",
                            format_rate(read_rate),
                            format_rate(write_rate)
                        ),
                        share: disk_activity,
                        figure: format!("{:.0}% busy", percent(disk_activity)),
                    },
                ],
            },
            CardMetric {
                title: "Battery",
                rows: [
                    CardRow {
                        label: "Charge",
                        meta: battery_state,
                        share: battery_share.unwrap_or(0.0),
                        figure: battery_charge,
                    },
                    CardRow {
                        label: "Power",
                        meta: battery_rate_meta,
                        share: power
                            .rate_watts
                            .map(|watts| (watts / 100.0).clamp(0.0, 1.0) as f32)
                            .unwrap_or(0.0),
                        figure: battery_rate,
                    },
                ],
            },
            CardMetric {
                title: "Network",
                rows: [
                    CardRow {
                        label: "Traffic",
                        meta: format!(
                            "{} adapter{}",
                            connected_adapters,
                            if connected_adapters == 1 { "" } else { "s" }
                        ),
                        share: network_share.unwrap_or(0.0),
                        figure: network_figure,
                    },
                    CardRow {
                        label: "Rates",
                        meta: network_rate_summary,
                        share: network_share.unwrap_or(0.0),
                        figure: if network.error.is_some() {
                            "Unavailable".to_string()
                        } else {
                            format!(
                                "rx {}, tx {}",
                                format_rate(receive_rate),
                                format_rate(transmit_rate)
                            )
                        },
                    },
                ],
            },
        ];

        Readings {
            values: [
                Some(self.cpu),
                Some(gpu_share),
                Some(memory_share),
                Some(disk_activity),
                battery_share,
                network_share,
            ],
            cards,
        }
    }

    /// Reads every metric the dashboard telemetry needs into one snapshot. This
    /// collects the same counter query as `sample`, so call one or the other per
    /// refresh rather than both back to back.
    pub fn snapshot(&mut self) -> MachineSnapshot {
        let refresh = self.refresh_cpu();
        if self.query != 0 {
            unsafe {
                let _ = PdhCollectQueryData(self.query);
            }
        }

        let cpu = self.cpu_snapshot(refresh);
        let memory = memory_snapshot();
        let pid_names = process_pid_names(&cpu);
        // Read the GPU Engine array once per refresh and partition it: graphics
        // samples feed the GPU snapshot, neural rows feed the separate NPU.
        let gpu_entries = self.read_named_entries(self.gpu, PDH_FMT_DOUBLE);
        let dedicated_entries = self.read_named_entries(self.gpu_adapter_dedicated, PDH_FMT_DOUBLE);
        let shared_entries = self.read_named_entries(self.gpu_adapter_shared, PDH_FMT_DOUBLE);
        let gpu = self.gpu_snapshot(
            &pid_names,
            gpu_entries.as_deref(),
            shared_entries.as_deref(),
        );
        let npu_luids = neural_luids_from_entries(gpu_entries.as_deref());
        self.refresh_npu_facts(&npu_luids);
        let npu = npu_snapshot_with_device_facts(
            gpu_entries.as_deref(),
            dedicated_entries.as_deref(),
            shared_entries.as_deref(),
            &self.npu_facts.devices,
        );
        let storage = self.storage_snapshot();
        let network = self.network_snapshot();
        let power = norlith_platform::power::read_power();

        MachineSnapshot {
            captured_at_unix: telemetry::unix_now(),
            cpu,
            memory,
            gpu,
            npu,
            storage,
            network,
            power,
        }
    }

    fn cpu_snapshot(&self, refresh: CpuRefresh) -> CpuSnapshot {
        let logical_processors = std::thread::available_parallelism()
            .map(|count| count.get() as u32)
            .unwrap_or(0);
        let mut snapshot = CpuSnapshot {
            logical_processors,
            ..CpuSnapshot::default()
        };
        if !refresh.responded {
            snapshot.error = Some("The system CPU time could not be read.".to_string());
        } else if refresh.measured || self.cpu_measured {
            snapshot.total_share = Some(self.cpu);
            snapshot.kernel_share = Some(self.kernel_busy);
            snapshot.user_share = Some(self.user_share);
        } else {
            snapshot.error = Some("No CPU time has elapsed since the previous sample.".to_string());
        }

        match self.cpu_cores(logical_processors) {
            Ok(cores) => snapshot.cores = Some(cores),
            Err(error) => snapshot.cores_error = Some(error),
        }

        match self.process_samples(logical_processors) {
            Ok((samples, error)) => {
                snapshot.processes = Some(enrich_process_identities(samples));
                snapshot.processes_error = error;
            }
            Err(error) => snapshot.processes_error = Some(error),
        }
        snapshot
    }

    fn cpu_cores(&self, logical_processors: u32) -> Result<Vec<CoreSample>, String> {
        let values = self
            .read_named_array(self.cpu_cores, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100)
            .ok_or_else(|| counter_reason(self.cpu_cores, "per-core CPU"))?;
        let cores = cpu_cores_from_values(&values, logical_processors);
        if cores.is_empty() {
            Err("No per-core CPU readings were returned.".to_string())
        } else {
            Ok(cores)
        }
    }

    fn process_samples(
        &self,
        logical_processors: u32,
    ) -> Result<(Vec<ProcessSample>, Option<String>), String> {
        let cpu_values = self
            .read_named_array(self.process_cpu, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100)
            .ok_or_else(|| counter_reason(self.process_cpu, "process CPU"))?;
        let working_sets = self.read_named_array(self.process_working_set, PDH_FMT_DOUBLE);
        let pid_values = self.read_named_array(self.process_id, PDH_FMT_DOUBLE);
        let mut missing = Vec::new();
        if working_sets.is_none() {
            missing.push("working set");
        }
        if pid_values.is_none() {
            missing.push("ID");
        }
        let working_set_map: HashMap<String, f64> =
            working_sets.unwrap_or_default().into_iter().collect();
        let pid_map: HashMap<String, f64> = pid_values.unwrap_or_default().into_iter().collect();
        let samples = process_samples_from_values(
            &cpu_values,
            &working_set_map,
            &pid_map,
            logical_processors.max(1),
        );
        let error = if missing.is_empty() {
            None
        } else {
            Some(format!(
                "The process {} counter could not be read; those fields are unavailable.",
                missing.join(" and ")
            ))
        };
        Ok((samples, error))
    }

    fn gpu_snapshot(
        &self,
        pid_names: &HashMap<u32, String>,
        engine_entries: Option<&[NamedEntry]>,
        shared_entries: Option<&[NamedEntry]>,
    ) -> GpuSnapshot {
        let engine_shares = adapter_engine_max_shares(engine_entries);
        let mut snapshot = GpuSnapshot::default();
        match dxgi_adapters() {
            Ok(mut adapters) => {
                for adapter in &mut adapters {
                    adapter.shared_usage_bytes =
                        adapter_shared_usage_from_entries(shared_entries, adapter.luid);
                    adapter.max_engine_share = engine_shares.get(&adapter.luid).copied();
                }
                snapshot.adapter_name = adapters.first().map(|adapter| adapter.name.clone());
                snapshot.adapters = Some(adapters);
            }
            Err(error) => {
                snapshot.adapter_error = Some(error.clone());
                snapshot.adapters_error = Some(error);
            }
        }
        match gpu_memory_snapshot() {
            Ok((share, used, budget)) => {
                snapshot.vram_share = Some(share);
                snapshot.vram_used_bytes = Some(used);
                snapshot.vram_budget_bytes = Some(budget);
            }
            Err(error) => snapshot.vram_error = Some(error),
        }
        match engine_entries {
            Some(entries) => {
                let (engines, processes) = gpu_samples_from_entries(entries, pid_names);
                snapshot.engines = Some(engines);
                snapshot.processes = Some(processes);
            }
            None => {
                let reason = counter_reason(self.gpu, "GPU Engine");
                snapshot.engines_error = Some(reason.clone());
                snapshot.processes_error = Some(reason);
            }
        }
        snapshot
    }

    fn storage_snapshot(&self) -> StorageSnapshot {
        let activity = self
            .read_counter(self.disk_time, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100)
            .map(|value| (value / 100.0).clamp(0.0, 1.0) as f32);
        let read = self
            .read_counter(self.disk_read, PDH_FMT_DOUBLE)
            .map(|value| value.max(0.0));
        let write = self
            .read_counter(self.disk_write, PDH_FMT_DOUBLE)
            .map(|value| value.max(0.0));
        let mut missing = Vec::new();
        if activity.is_none() {
            missing.push("activity");
        }
        if read.is_none() {
            missing.push("read");
        }
        if write.is_none() {
            missing.push("write");
        }
        let counters_error = if self.query == 0 {
            Some("The performance counter query could not be opened.".to_string())
        } else if missing.is_empty() {
            None
        } else {
            Some(format!(
                "The disk {} performance counter could not be read.",
                missing.join(", ")
            ))
        };
        let (drives, drives_error) = match drive_samples() {
            Ok(drives) => (Some(drives), None),
            Err(error) => (None, Some(error)),
        };
        let storage_disks = norlith_platform::storage::read_storage_disks();
        let (physical_disks, volume_disks, physical_disks_error) = match storage_disks.error {
            Some(error) => (None, None, Some(error)),
            None => (
                Some(
                    storage_disks
                        .disks
                        .iter()
                        .map(|disk| self::telemetry::PhysicalDiskSample {
                            disk_number: disk.disk_number,
                            model: disk.model.clone(),
                            bus_type: disk.bus_type.clone(),
                            size_bytes: disk.size_bytes,
                            health_percent: disk.health_percent,
                            temperature_celsius: disk.temperature_celsius,
                            health_reason: disk.health_reason.clone(),
                            temperature_reason: disk.temperature_reason.clone(),
                            error: disk.error.clone(),
                        })
                        .collect(),
                ),
                Some(
                    storage_disks
                        .volumes
                        .iter()
                        .map(|volume| self::telemetry::VolumeDiskSample {
                            letter: volume.letter,
                            disk_number: volume.disk_number,
                        })
                        .collect(),
                ),
                None,
            ),
        };
        StorageSnapshot {
            activity_share: activity,
            read_bytes_per_second: read,
            write_bytes_per_second: write,
            counters_error,
            drives,
            drives_error,
            physical_disks,
            volume_disks,
            physical_disks_error,
        }
    }

    fn network_snapshot(&mut self) -> NetworkSnapshot {
        let now = Instant::now();
        let elapsed = self
            .network_sample_at
            .map(|last| now.saturating_duration_since(last).as_secs_f64())
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0);
        self.network_sample_at = Some(now);
        let snapshot = norlith_platform::network::read_network();
        if let Some(error) = snapshot.error {
            return NetworkSnapshot {
                adapters: None,
                error: Some(error),
            };
        }
        let mut adapters = Vec::new();
        for adapter in snapshot.adapters {
            if norlith_platform::network::is_aggregate_adapter(&adapter) {
                continue;
            }
            let mut receive_rate = None;
            let mut transmit_rate = None;
            match self.network_baselines.entry(adapter.id) {
                Entry::Vacant(slot) => {
                    slot.insert(NetworkCounterBaseline {
                        in_octets: adapter.in_octets,
                        out_octets: adapter.out_octets,
                        received_total: 0,
                        sent_total: 0,
                    });
                }
                Entry::Occupied(mut slot) => {
                    let baseline = slot.get_mut();
                    if let Some(seconds) = elapsed {
                        if let Some(rate) = norlith_platform::network::rate_from_delta(
                            baseline.in_octets,
                            adapter.in_octets,
                            seconds,
                        ) {
                            receive_rate = Some(rate);
                            if adapter.in_octets >= baseline.in_octets {
                                baseline.received_total = baseline
                                    .received_total
                                    .saturating_add(adapter.in_octets - baseline.in_octets);
                            }
                            baseline.in_octets = adapter.in_octets;
                        }
                        if let Some(rate) = norlith_platform::network::rate_from_delta(
                            baseline.out_octets,
                            adapter.out_octets,
                            seconds,
                        ) {
                            transmit_rate = Some(rate);
                            if adapter.out_octets >= baseline.out_octets {
                                baseline.sent_total = baseline
                                    .sent_total
                                    .saturating_add(adapter.out_octets - baseline.out_octets);
                            }
                            baseline.out_octets = adapter.out_octets;
                        }
                    }
                }
            }
            let totals = self
                .network_baselines
                .get(&adapter.id)
                .copied()
                .unwrap_or_default();
            adapters.push(NetworkAdapterSample {
                id: adapter.id,
                alias: adapter.alias,
                description: adapter.description,
                oper_up: adapter.oper_up,
                connected: adapter.connected,
                receive_link_speed_bps: adapter.receive_link_speed_bps,
                transmit_link_speed_bps: adapter.transmit_link_speed_bps,
                receive_rate_bytes_per_second: receive_rate,
                transmit_rate_bytes_per_second: transmit_rate,
                received_bytes_total: totals.received_total,
                sent_bytes_total: totals.sent_total,
            });
        }
        NetworkSnapshot {
            adapters: Some(adapters),
            error: None,
        }
    }

    fn read_named_entries(&self, counter: PdhCounter, format: u32) -> Option<Vec<NamedEntry>> {
        read_counter_array_entries(counter, format)
    }

    fn read_named_array(&self, counter: PdhCounter, format: u32) -> Option<Vec<(String, f64)>> {
        self.read_named_entries(counter, format).map(|entries| {
            entries
                .into_iter()
                .filter_map(|(name, value)| value.map(|value| (name, value)))
                .collect()
        })
    }

    fn read_counter(&self, counter: PdhCounter, format: u32) -> Option<f64> {
        if counter == 0 {
            return None;
        }
        let mut value = PdhValue::default();
        let status = unsafe {
            PdhGetFormattedCounterValue(counter, format, std::ptr::null_mut(), &mut value)
        };
        if status == 0 && value.status <= 1 {
            Some(value.double_value)
        } else {
            None
        }
    }

    /// The busiest GPU engine's utilization share, from the wildcard GPU Engine
    /// counter (one item per process and engine). Neural engines are excluded:
    /// the NPU has its own readings and must not move the GPU ring.
    fn gpu_utilization(&self) -> Option<f32> {
        let entries = read_counter_array_entries(self.gpu, PDH_FMT_DOUBLE)?;
        busiest_engine_share_entries(&entries)
    }
}

/// Reads a formatted PDH wildcard counter array into copied names and optional
/// values. The query is bounded by the PDH array limits, retries once from a
/// fresh size query if the buffer grew, and never trusts an invalid count.
fn read_counter_array_entries(counter: PdhCounter, format: u32) -> Option<Vec<NamedEntry>> {
    if counter == 0 {
        return None;
    }
    unsafe {
        let mut buffer: Vec<u64> = Vec::new();
        let mut filled = 0u32;
        for _attempt in 0..2 {
            let mut size = 0u32;
            let mut count = 0u32;
            let status = PdhGetFormattedCounterArrayW(
                counter,
                format,
                &mut size,
                &mut count,
                std::ptr::null_mut(),
            );
            if status != PDH_MORE_DATA || size == 0 || count == 0 {
                return None;
            }
            let bytes = size as usize;
            if bytes > PDH_ARRAY_MAX_BYTES || count as usize > PDH_ARRAY_MAX_ITEMS {
                return None;
            }
            let words = bytes.div_ceil(8);
            buffer.clear();
            buffer.resize(words, 0);
            let mut written_size = size;
            filled = count;
            let status = PdhGetFormattedCounterArrayW(
                counter,
                format,
                &mut written_size,
                &mut filled,
                buffer.as_mut_ptr() as *mut PdhItem,
            );
            if status == PDH_MORE_DATA {
                continue;
            }
            if status != 0 {
                return None;
            }
            let capacity = (written_size as usize) / size_of::<PdhItem>();
            let item_count = (filled as usize).min(capacity);
            let base = buffer.as_ptr() as *const u8;
            let end = base.add(words * 8);
            let items = std::slice::from_raw_parts(buffer.as_ptr() as *const PdhItem, item_count);
            return Some(collect_named_entries_bounded(items, base, end));
        }
        None
    }
}

/// The busiest GPU engine's utilization share, 0..=1, from a formatted GPU
/// Engine counter array: each item is one process's reading for one engine.
///
/// Items are summed per engine before the busiest is chosen, because one engine
/// reports one item per process. Neural engines are skipped so NPU activity
/// never appears as GPU activity. Items whose instance name is missing or is
/// not a GPU Engine instance are skipped rather than counted, so an
/// unrecognised shape cannot inflate the reading.
fn busiest_engine_share(items: &[PdhItem]) -> Option<f32> {
    let entries = collect_named_entries(items);
    busiest_engine_share_entries(&entries)
}

fn busiest_engine_share_entries(entries: &[NamedEntry]) -> Option<f32> {
    let mut engines: Vec<(String, f64)> = Vec::new();
    for (name, value) in entries {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            continue;
        };
        let Some(key) = engine_key(name) else {
            continue;
        };
        if is_neural_key(key) {
            continue;
        }
        match engines.iter_mut().find(|(known, _)| known.as_str() == key) {
            Some((_, total)) => *total += value,
            None => engines.push((key.to_owned(), value)),
        }
    }
    if engines.is_empty() {
        return None;
    }
    let busiest = engines
        .iter()
        .map(|(_, total)| *total)
        .fold(0.0_f64, f64::max);
    Some((busiest / 100.0).clamp(0.0, 1.0) as f32)
}

/// One GPU Engine instance name from a formatted counter item, copied out of the
/// PDH buffer.
///
/// `PdhItem::name` points at a NUL-terminated UTF-16 string inside the array
/// buffer that `PdhGetFormattedCounterArrayW` filled. That buffer owns every
/// name and stays alive for as long as the slice built from it is in use, which
/// covers this call and the test fixture's own buffers. The scan stops at the
/// first terminator and caps at `PDH_NAME_LIMIT` units; it still relies on PDH's
/// NUL-terminated-name contract. No pointer here comes from a caller.
fn item_name(item: &PdhItem) -> Option<String> {
    if item.name.is_null() {
        return None;
    }
    let mut units = [0u16; PDH_NAME_LIMIT];
    let mut len = 0;
    while len < PDH_NAME_LIMIT {
        // SAFETY: the pointer is PDH's, into the buffer described above; the
        // loop stops at the first NUL, so it reads only the string PDH wrote.
        let unit = unsafe { item.name.add(len).read() };
        if unit == 0 {
            break;
        }
        units[len] = unit;
        len += 1;
    }
    if len == PDH_NAME_LIMIT {
        return None;
    }
    String::from_utf16(&units[..len]).ok()
}

/// The engine an instance name belongs to: the whole name after the
/// process-specific `pid_<digits>_` prefix, so distinct adapters, physical
/// devices and engines never merge. A name without that prefix is rejected.
fn engine_key(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("pid_")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    match rest[digits..].strip_prefix('_') {
        Some(key) if !key.is_empty() => Some(key),
        _ => None,
    }
}

fn counter_reason(counter: PdhCounter, label: &str) -> String {
    if counter == 0 {
        format!("The {label} performance counter is not available on this system.")
    } else {
        format!("The {label} performance counter could not be read.")
    }
}

fn collect_named_entries(items: &[PdhItem]) -> Vec<NamedEntry> {
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item_name(item) else {
            continue;
        };
        let value = if item.value.status <= 1 && item.value.double_value.is_finite() {
            Some(item.value.double_value)
        } else {
            None
        };
        entries.push((name, value));
    }
    entries
}

fn collect_named_values(items: &[PdhItem]) -> Vec<(String, f64)> {
    collect_named_entries(items)
        .into_iter()
        .filter_map(|(name, value)| value.map(|value| (name, value)))
        .collect()
}

fn collect_named_entries_bounded(
    items: &[PdhItem],
    buffer_start: *const u8,
    buffer_end: *const u8,
) -> Vec<NamedEntry> {
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item_name_bounded(item, buffer_start, buffer_end) else {
            continue;
        };
        let value = if item.value.status <= 1 && item.value.double_value.is_finite() {
            Some(item.value.double_value)
        } else {
            None
        };
        entries.push((name, value));
    }
    entries
}

fn item_name_bounded(
    item: &PdhItem,
    buffer_start: *const u8,
    buffer_end: *const u8,
) -> Option<String> {
    if item.name.is_null() {
        return None;
    }
    let start = buffer_start as usize;
    let end = buffer_end as usize;
    let pointer = item.name as usize;
    if end <= start || pointer < start || pointer >= end {
        return None;
    }
    let remaining_units = (end - pointer) / 2;
    let limit = remaining_units.min(PDH_NAME_LIMIT);
    if limit == 0 {
        return None;
    }
    let mut units = [0u16; PDH_NAME_LIMIT];
    let mut len = 0;
    let mut terminated = false;
    while len < limit {
        // SAFETY: the pointer was checked inside the returned PDH buffer, and
        // `limit` is the smaller of the remaining UTF-16 capacity and the name
        // bound, so every read stays inside the allocation.
        let unit = unsafe { item.name.add(len).read() };
        if unit == 0 {
            terminated = true;
            break;
        }
        units[len] = unit;
        len += 1;
    }
    if !terminated {
        return None;
    }
    String::from_utf16(&units[..len]).ok()
}

fn base_process_name(instance: &str) -> String {
    if let Some(index) = instance.rfind('#') {
        let suffix = &instance[index + 1..];
        if !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return instance[..index].to_string();
        }
    }
    instance.to_string()
}

fn process_pid_names(cpu: &CpuSnapshot) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    if let Some(samples) = &cpu.processes {
        for sample in samples {
            if let Some(pid) = sample.pid {
                names.entry(pid).or_insert_with(|| sample.name.clone());
            }
        }
    }
    names
}

fn cpu_cores_from_values(values: &[(String, f64)], logical_processors: u32) -> Vec<CoreSample> {
    let mut readings: HashMap<u32, f32> = HashMap::new();
    let mut highest_index: Option<u32> = None;
    for (name, value) in values {
        let Ok(index) = name.parse::<u32>() else {
            continue;
        };
        highest_index = Some(highest_index.map_or(index, |current| current.max(index)));
        // Keep the slot even when this refresh returned a non-finite value; the
        // reading becomes unavailable rather than dropping the core from the grid.
        let reading = if value.is_finite() {
            (value.max(0.0) / 100.0).clamp(0.0, 1.0) as f32
        } else {
            f32::NAN
        };
        readings.entry(index).or_insert(reading);
    }
    let count = logical_processors.max(highest_index.map_or(0, |index| index.saturating_add(1)));
    if count == 0 {
        return Vec::new();
    }
    let mut cores: Vec<CoreSample> = (0..count)
        .map(|index| CoreSample {
            index,
            share: readings.get(&index).copied().unwrap_or(f32::NAN),
        })
        .collect();
    cores.sort_by_key(|core| core.index);
    cores
}

fn process_samples_from_values(
    cpu_values: &[(String, f64)],
    working_sets: &HashMap<String, f64>,
    pids: &HashMap<String, f64>,
    logical_processors: u32,
) -> Vec<ProcessSample> {
    let divisor = 100.0 * logical_processors.max(1) as f64;
    let mut samples = Vec::new();
    for (instance, value) in cpu_values {
        if instance == "_Total" || instance.eq_ignore_ascii_case("Idle") {
            continue;
        }
        let name = base_process_name(instance);
        let pid = pids.get(instance).and_then(|raw| pid_from_value(*raw));
        let cpu_share = if value.is_finite() {
            Some((value.max(0.0) / divisor).clamp(0.0, 1.0) as f32)
        } else {
            None
        };
        let working_set_bytes = working_sets.get(instance).and_then(|raw| {
            if raw.is_finite() && *raw >= 0.0 {
                Some(raw.round() as u64)
            } else {
                None
            }
        });
        samples.push(ProcessSample {
            pid,
            name,
            cpu_share,
            working_set_bytes,
            identity: None,
            actions: ProcessActionMask::default(),
        });
    }
    samples.sort_by(|left, right| left.name.cmp(&right.name));
    samples
}

/// Queries real identity and policy for the busiest CPU and memory candidates
/// only, so the process table can key selection by PID, creation time and path
/// without opening every process on each refresh.
#[cfg(feature = "product")]
fn enrich_process_identities(mut samples: Vec<ProcessSample>) -> Vec<ProcessSample> {
    use std::collections::BTreeSet;

    let mut candidates: BTreeSet<u32> = BTreeSet::new();
    let mut indices: Vec<usize> = (0..samples.len()).collect();
    indices.sort_by(|left, right| {
        samples[*right]
            .cpu_share
            .unwrap_or(0.0)
            .total_cmp(&samples[*left].cpu_share.unwrap_or(0.0))
    });
    for index in indices.iter().take(24) {
        if let Some(pid) = samples[*index].pid {
            candidates.insert(pid);
        }
    }
    indices.sort_by(|left, right| {
        samples[*right]
            .working_set_bytes
            .unwrap_or(0)
            .cmp(&samples[*left].working_set_bytes.unwrap_or(0))
    });
    for index in indices.iter().take(24) {
        if let Some(pid) = samples[*index].pid {
            candidates.insert(pid);
        }
    }
    for sample in &mut samples {
        let Some(pid) = sample.pid else {
            continue;
        };
        if !candidates.contains(&pid) {
            continue;
        }
        let Ok(facts) = norlith_platform::process::query_process_facts(pid) else {
            continue;
        };
        let allowed = norlith_platform::process::allowed_process_actions(&facts);
        sample.identity = Some(ProcessIdentity {
            pid,
            creation_time_100ns: facts.creation_time_100ns,
            executable_path: facts.executable_path.clone(),
        });
        sample.actions = ProcessActionMask {
            stop: allowed.stop,
            restart: allowed.restart,
            restart_explorer: allowed.restart_explorer,
            start: allowed.start,
        };
    }
    samples
}

#[cfg(not(feature = "product"))]
fn enrich_process_identities(samples: Vec<ProcessSample>) -> Vec<ProcessSample> {
    samples
}

fn pid_from_value(raw: f64) -> Option<u32> {
    if !raw.is_finite() || raw < 0.0 || raw > u32::MAX as f64 {
        return None;
    }
    Some(raw.round() as u32)
}

fn gpu_instance_parts(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix("pid_")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let pid = rest[..digits].parse::<u32>().ok()?;
    let key = rest[digits..].strip_prefix('_')?;
    if key.is_empty() {
        None
    } else {
        Some((pid, key))
    }
}

fn gpu_engine_type(key: &str) -> Option<(String, String)> {
    let (_, rest) = key.split_once("engtype_")?;
    let end = rest.find('_').unwrap_or(rest.len());
    let raw = &rest[..end];
    if raw.is_empty() {
        return None;
    }
    let key = raw.to_ascii_lowercase();
    let label = match key.as_str() {
        "3d" => "3D",
        "videodecode" => "VideoDecode",
        "videoprocessing" => "VideoProcessing",
        "compute" => "Compute",
        "gsc" => "GSC",
        "copy" => "Copy",
        "videoencode" => "VideoEncode",
        "videoscale" => "VideoScale",
        "neural" => "NPU",
        _ => raw,
    };
    Some((key, label.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GpuAddress {
    luid_high: u32,
    luid_low: u32,
    phys: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GpuEngineKey {
    address: GpuAddress,
    engine: u32,
    engtype: String,
}

fn parse_hex_u32(token: &str) -> Option<u32> {
    let hex = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 8 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

fn parse_dec_u32(token: &str) -> Option<u32> {
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

fn parse_gpu_address(instance: &str) -> Option<GpuAddress> {
    let (_, rest) = instance.split_once("luid_")?;
    let tokens: Vec<&str> = rest.split('_').collect();
    if tokens.len() < 4 || tokens[2] != "phys" {
        return None;
    }
    Some(GpuAddress {
        luid_high: parse_hex_u32(tokens[0])?,
        luid_low: parse_hex_u32(tokens[1])?,
        phys: parse_dec_u32(tokens[3])?,
    })
}

fn parse_gpu_engine(instance: &str) -> Option<GpuEngineKey> {
    let (_, rest) = instance.split_once("luid_")?;
    let tokens: Vec<&str> = rest.split('_').collect();
    if tokens.len() < 8 || tokens[2] != "phys" || tokens[4] != "eng" || tokens[6] != "engtype" {
        return None;
    }
    let engtype = tokens[7].to_ascii_lowercase();
    if engtype.is_empty() {
        return None;
    }
    Some(GpuEngineKey {
        address: GpuAddress {
            luid_high: parse_hex_u32(tokens[0])?,
            luid_low: parse_hex_u32(tokens[1])?,
            phys: parse_dec_u32(tokens[3])?,
        },
        engine: parse_dec_u32(tokens[5])?,
        engtype,
    })
}

fn adapter_shared_usage_from_entries(entries: Option<&[NamedEntry]>, luid: u64) -> Option<u64> {
    let entries = entries?;
    let mut found: Option<f64> = None;
    for (name, value) in entries {
        let Some(address) = parse_gpu_address(name) else {
            continue;
        };
        if gpu_address_luid(&address) != luid {
            continue;
        }
        let Some(value) = value.filter(|value| value.is_finite() && *value >= 0.0) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        found = Some(value);
    }
    found
        .filter(|value| *value <= u64::MAX as f64)
        .map(|value| value.round() as u64)
}

/// Per-adapter share of the busiest non-neural engine present in the live
/// GPU Engine counter rows. Rows are summed per engine instance first so one
/// engine shared by several processes is not double counted.
fn adapter_engine_max_shares(entries: Option<&[NamedEntry]>) -> HashMap<u64, f32> {
    let Some(entries) = entries else {
        return HashMap::new();
    };
    let mut totals: HashMap<(u64, GpuEngineKey), f64> = HashMap::new();
    for (name, value) in entries {
        let Some(key) = parse_gpu_engine(name) else {
            continue;
        };
        if key.engtype == "neural" {
            continue;
        }
        let Some(value) = value.filter(|value| value.is_finite() && *value >= 0.0) else {
            continue;
        };
        let luid = gpu_address_luid(&key.address);
        *totals.entry((luid, key)).or_insert(0.0) += value;
    }
    let mut max_by_luid: HashMap<u64, f64> = HashMap::new();
    for ((luid, _), total) in totals {
        let share = (total / 100.0).clamp(0.0, 1.0);
        let slot = max_by_luid.entry(luid).or_insert(0.0);
        if share > *slot {
            *slot = share;
        }
    }
    max_by_luid
        .into_iter()
        .map(|(luid, share)| (luid, share as f32))
        .collect()
}

fn is_neural_key(key: &str) -> bool {
    gpu_engine_type(key).map_or(false, |(kind, _)| kind == "neural")
}

fn gpu_address_luid(address: &GpuAddress) -> u64 {
    luid_parts_to_u64(address.luid_low, address.luid_high as i32)
}

/// Unique live neural-engine LUIDs observed in the GPU Engine counter array.
fn neural_luids_from_entries(engine: Option<&[NamedEntry]>) -> Vec<u64> {
    let Some(engine) = engine else {
        return Vec::new();
    };
    let mut luids = Vec::new();
    for (name, _) in engine {
        let Some(key) = parse_gpu_engine(name) else {
            continue;
        };
        if key.engtype != "neural" {
            continue;
        }
        let luid = gpu_address_luid(&key.address);
        if !luids.contains(&luid) {
            luids.push(luid);
        }
    }
    luids.sort_unstable();
    luids
}

fn luid_is_observed(device: &NpuDeviceFacts, observed_luids: &[u64]) -> bool {
    device
        .luid
        .map_or(false, |luid| observed_luids.contains(&luid))
}

/// Chooses the OS-reported NPU entry that matches the live neural engine.
///
/// Matching order: the packed LUID of the busiest neural engine, then any
/// observed neural-engine LUID, then the single reported NPU when no LUID
/// matched (the common one-NPU case where a source omitted the LUID), and
/// finally a single Plug and Play-only entry without a LUID. With several
/// unmatched devices nothing is guessed.
fn select_npu_device<'a>(
    devices: &'a [NpuDeviceFacts],
    busy_luid: Option<u64>,
    observed_luids: &[u64],
) -> Option<&'a NpuDeviceFacts> {
    if devices.is_empty() {
        return None;
    }
    if let Some(luid) = busy_luid {
        if let Some(device) = devices.iter().find(|device| device.luid == Some(luid)) {
            return Some(device);
        }
    }
    for device in devices {
        if luid_is_observed(device, observed_luids) {
            return Some(device);
        }
    }
    if devices.len() == 1 {
        return Some(&devices[0]);
    }
    let mut without_luid = devices.iter().filter(|device| device.luid.is_none());
    match (without_luid.next(), without_luid.next()) {
        (Some(device), None) => Some(device),
        _ => None,
    }
}

fn npu_snapshot_from_entries(
    engine: Option<&[NamedEntry]>,
    dedicated: Option<&[NamedEntry]>,
    shared: Option<&[NamedEntry]>,
) -> NpuSnapshot {
    npu_snapshot_with_device_facts(engine, dedicated, shared, &[])
}

fn npu_snapshot_with_device_facts(
    engine: Option<&[NamedEntry]>,
    dedicated: Option<&[NamedEntry]>,
    shared: Option<&[NamedEntry]>,
    devices: &[NpuDeviceFacts],
) -> NpuSnapshot {
    let Some(engine) = engine else {
        if devices.is_empty() {
            return NpuSnapshot {
                present: false,
                error: Some("The NPU performance counter could not be read.".to_string()),
                ..NpuSnapshot::default()
            };
        }
        let device = select_npu_device(devices, None, &[]).cloned();
        return NpuSnapshot {
            present: true,
            device,
            error: Some("Live NPU counters unavailable; device details shown.".to_string()),
            utilization_error: Some("The NPU performance counter could not be read.".to_string()),
            dedicated_memory_error: Some(
                "The NPU dedicated memory counter could not be read.".to_string(),
            ),
            shared_memory_error: Some(
                "The NPU shared memory counter could not be read.".to_string(),
            ),
            ..NpuSnapshot::default()
        };
    };
    let mut addresses: Vec<GpuAddress> = Vec::new();
    let mut totals: HashMap<GpuEngineKey, f64> = HashMap::new();
    let mut present = false;
    let mut invalid_rows = false;
    for (name, value) in engine {
        let Some(key) = parse_gpu_engine(name) else {
            continue;
        };
        if key.engtype != "neural" {
            continue;
        }
        present = true;
        if !addresses.contains(&key.address) {
            addresses.push(key.address);
        }
        match value {
            Some(value) if value.is_finite() && *value >= 0.0 => {
                *totals.entry(key).or_insert(0.0) += *value;
            }
            _ => invalid_rows = true,
        }
    }
    if !present {
        if devices.is_empty() {
            return NpuSnapshot::default();
        }
        let device = select_npu_device(devices, None, &[]).cloned();
        return NpuSnapshot {
            present: true,
            device,
            error: Some("Live NPU counters unavailable; device details shown.".to_string()),
            utilization_error: Some("No live NPU utilization reading is available.".to_string()),
            dedicated_memory_error: Some(
                "No NPU address was detected for dedicated memory.".to_string(),
            ),
            shared_memory_error: Some("No NPU address was detected for shared memory.".to_string()),
            ..NpuSnapshot::default()
        };
    }
    // One engine reports one item per process. Sum valid contributions for the
    // same (LUID, physical adapter, engine number, type), then report the
    // busiest engine. This is not total chip occupancy across engines/devices.
    let mut busiest: Option<(&GpuEngineKey, f64)> = None;
    for (key, total) in &totals {
        match busiest {
            Some((_, best)) if best >= *total => {}
            _ => busiest = Some((key, *total)),
        }
    }
    let utilization_share = busiest.map(|(_, total)| (total / 100.0).clamp(0.0, 1.0) as f32);
    let busy_luid = busiest.map(|(key, _)| gpu_address_luid(&key.address));
    let utilization_error = if utilization_share.is_some() {
        None
    } else if invalid_rows {
        Some("The NPU utilization counter returned an invalid reading.".to_string())
    } else {
        Some("The NPU utilization counter returned no reading.".to_string())
    };
    let (dedicated_memory_bytes, dedicated_memory_error) =
        npu_memory_bytes_for_addresses(dedicated, &addresses, "dedicated");
    let (shared_memory_bytes, shared_memory_error) =
        npu_memory_bytes_for_addresses(shared, &addresses, "shared");
    let error = if utilization_share.is_none()
        && dedicated_memory_bytes.is_none()
        && shared_memory_bytes.is_none()
    {
        utilization_error
            .clone()
            .or_else(|| dedicated_memory_error.clone())
            .or_else(|| shared_memory_error.clone())
    } else {
        None
    };
    let observed_luids: Vec<u64> = addresses.iter().map(gpu_address_luid).collect();
    let device = select_npu_device(devices, busy_luid, &observed_luids).cloned();
    NpuSnapshot {
        present: true,
        utilization_share,
        dedicated_memory_bytes,
        shared_memory_bytes,
        device,
        error,
        utilization_error,
        dedicated_memory_error,
        shared_memory_error,
    }
}

fn npu_memory_bytes_for_addresses(
    entries: Option<&[NamedEntry]>,
    addresses: &[GpuAddress],
    label: &str,
) -> (Option<u64>, Option<String>) {
    if addresses.is_empty() {
        return (
            None,
            Some(format!("No NPU address was detected for {label} memory.")),
        );
    }
    let Some(entries) = entries else {
        return (
            None,
            Some(format!("The NPU {label} memory counter could not be read.")),
        );
    };
    let mut rows: HashMap<GpuAddress, Vec<Option<f64>>> = HashMap::new();
    for (name, value) in entries {
        let Some(address) = parse_gpu_address(name) else {
            continue;
        };
        if !addresses.contains(&address) {
            continue;
        }
        rows.entry(address).or_default().push(*value);
    }
    let mut total = 0.0_f64;
    for address in addresses {
        let Some(values) = rows.get(address) else {
            return (
                None,
                Some(format!(
                    "The NPU {label} memory counter did not report this device."
                )),
            );
        };
        if values.len() != 1 {
            return (
                None,
                Some(format!(
                    "The NPU {label} memory counter reported duplicate readings."
                )),
            );
        }
        match values[0] {
            Some(value) if value.is_finite() && value >= 0.0 => total += value,
            _ => {
                return (
                    None,
                    Some(format!(
                        "The NPU {label} memory counter returned an invalid reading."
                    )),
                )
            }
        }
    }
    if !total.is_finite() || total > u64::MAX as f64 {
        return (
            None,
            Some(format!("The NPU {label} memory total is out of range.")),
        );
    }
    (Some(total.round() as u64), None)
}

fn gpu_samples_from_values(
    values: &[(String, f64)],
    pid_names: &HashMap<u32, String>,
) -> (Vec<GpuEngineSample>, Vec<GpuProcessSample>) {
    let entries: Vec<NamedEntry> = values
        .iter()
        .map(|(name, value)| (name.clone(), Some(*value)))
        .collect();
    gpu_samples_from_entries(&entries, pid_names)
}

fn gpu_samples_from_entries(
    entries: &[NamedEntry],
    pid_names: &HashMap<u32, String>,
) -> (Vec<GpuEngineSample>, Vec<GpuProcessSample>) {
    let mut engine_totals: HashMap<String, (String, f64)> = HashMap::new();
    let mut process_totals: HashMap<u32, f64> = HashMap::new();
    for (name, value) in entries {
        let Some(value) = (*value).filter(|value| value.is_finite()) else {
            continue;
        };
        let Some((pid, key)) = gpu_instance_parts(name) else {
            continue;
        };
        let parsed_engine = gpu_engine_type(key);
        if matches!(&parsed_engine, Some((engine_key, _)) if engine_key == "neural") {
            continue;
        }
        *process_totals.entry(pid).or_insert(0.0) += value.max(0.0);
        let Some((engine_key, label)) = parsed_engine else {
            continue;
        };
        let entry = engine_totals
            .entry(engine_key)
            .or_insert_with(|| (label, 0.0));
        entry.1 += value.max(0.0);
    }
    let mut engines: Vec<GpuEngineSample> = engine_totals
        .into_iter()
        .map(|(key, (label, total))| GpuEngineSample {
            label,
            key,
            share: (total / 100.0).clamp(0.0, 1.0) as f32,
        })
        .collect();
    engines.sort_by(|left, right| {
        right
            .share
            .partial_cmp(&left.share)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.key.cmp(&right.key))
    });
    let mut processes: Vec<GpuProcessSample> = process_totals
        .into_iter()
        .map(|(pid, total)| GpuProcessSample {
            pid,
            name: pid_names
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| format!("pid {pid}")),
            share: (total / 100.0).clamp(0.0, 1.0) as f32,
        })
        .collect();
    processes.sort_by(|left, right| {
        right
            .share
            .partial_cmp(&left.share)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.pid.cmp(&right.pid))
    });
    (engines, processes)
}

fn utf16_lossy_nul(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end]).trim().to_string()
}

fn memory_snapshot() -> MemorySnapshot {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let mut snapshot = MemorySnapshot::default();
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        snapshot.error = Some("The system memory information could not be read.".to_string());
    } else {
        let total = status.ullTotalPhys;
        let available = status.ullAvailPhys.min(total);
        snapshot.total_bytes = Some(total);
        snapshot.available_bytes = Some(available);
        snapshot.used_bytes = Some(total.saturating_sub(available));
    }
    match performance_info() {
        Ok(composition) => snapshot.composition = Some(composition),
        Err(error) => snapshot.composition_error = Some(error),
    }
    snapshot
}

fn performance_info() -> Result<MemoryComposition, String> {
    let mut info = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    if unsafe { GetPerformanceInfo(&mut info, info.cb) }.is_err() {
        return Err("The Windows performance information could not be read.".to_string());
    }
    if info.PageSize == 0 {
        return Err("Windows reported an invalid memory page size.".to_string());
    }
    let page = info.PageSize as u64;
    Ok(MemoryComposition {
        committed_bytes: (info.CommitTotal as u64).saturating_mul(page),
        commit_limit_bytes: (info.CommitLimit as u64).saturating_mul(page),
        cached_bytes: (info.SystemCache as u64).saturating_mul(page),
        kernel_paged_bytes: (info.KernelPaged as u64).saturating_mul(page),
        kernel_nonpaged_bytes: (info.KernelNonpaged as u64).saturating_mul(page),
        process_count: info.ProcessCount,
        thread_count: info.ThreadCount,
        handle_count: info.HandleCount,
    })
}

fn drive_kind_from_raw(raw: u32) -> DriveKind {
    match raw {
        DRIVE_FIXED => DriveKind::Fixed,
        DRIVE_REMOVABLE => DriveKind::Removable,
        DRIVE_REMOTE => DriveKind::Remote,
        DRIVE_CDROM => DriveKind::CdRom,
        DRIVE_RAMDISK => DriveKind::RamDisk,
        _ => DriveKind::Unknown,
    }
}

fn drive_samples() -> Result<Vec<DriveSample>, String> {
    let mut buffer = vec![0u16; 260];
    let mut length = unsafe { GetLogicalDriveStringsW(Some(buffer.as_mut_slice())) } as usize;
    if length == 0 {
        return Err("The logical drive list could not be read.".to_string());
    }
    if length >= buffer.len() {
        buffer = vec![0u16; length + 1];
        length = unsafe { GetLogicalDriveStringsW(Some(buffer.as_mut_slice())) } as usize;
        if length == 0 {
            return Err("The logical drive list could not be read.".to_string());
        }
    }

    let mut drives = Vec::new();
    let mut start = 0usize;
    for index in 0..length.min(buffer.len()) {
        if buffer[index] == 0 {
            if index > start {
                let name = String::from_utf16_lossy(&buffer[start..index]);
                let name_wide = wide(&name);
                let raw_kind = unsafe { GetDriveTypeW(PCWSTR::from_raw(name_wide.as_ptr())) };
                let kind = drive_kind_from_raw(raw_kind);
                let letter = name.trim_end_matches('\\').to_string();
                let mut total = 0u64;
                let mut free = 0u64;
                let (total_bytes, free_bytes, used_bytes, error) = if unsafe {
                    GetDiskFreeSpaceExW(
                        PCWSTR::from_raw(name_wide.as_ptr()),
                        None,
                        Some(&mut total as *mut u64),
                        Some(&mut free as *mut u64),
                    )
                }
                .is_err()
                    || total == 0
                {
                    (
                        None,
                        None,
                        None,
                        Some(format!("Capacity could not be read for {letter}.")),
                    )
                } else {
                    (
                        Some(total),
                        Some(free),
                        Some(total.saturating_sub(free)),
                        None,
                    )
                };
                drives.push(DriveSample {
                    letter,
                    kind,
                    total_bytes,
                    free_bytes,
                    used_bytes,
                    error,
                });
            }
            start = index + 1;
        }
    }
    Ok(drives)
}

fn dxgi_adapters() -> Result<Vec<GpuAdapterSample>, String> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|error| format!("The graphics factory could not be created: {error}"))?;
    let mut adapters = Vec::new();
    for index in 0..32u32 {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let desc = unsafe { adapter.GetDesc1() }.map_err(|error| {
            format!("The graphics adapter description could not be read: {error}")
        })?;
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue;
        }
        let name = utf16_lossy_nul(&desc.Description);
        if name.trim().is_empty() {
            continue;
        }
        let luid = luid_parts_to_u64(desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
        let (vram_used_bytes, vram_budget_bytes) = match adapter.cast::<IDXGIAdapter3>() {
            Ok(adapter3) => {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                match unsafe {
                    adapter3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                } {
                    Ok(()) if info.Budget > 0 => (Some(info.CurrentUsage), Some(info.Budget)),
                    _ => (None, None),
                }
            }
            Err(_) => (None, None),
        };
        adapters.push(GpuAdapterSample {
            name,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            luid,
            is_discrete: None,
            dedicated_video_memory_bytes: desc.DedicatedVideoMemory as u64,
            shared_system_memory_bytes: desc.SharedSystemMemory as u64,
            vram_used_bytes,
            vram_budget_bytes,
            shared_usage_bytes: None,
            max_engine_share: None,
        });
    }
    let luids: Vec<u64> = adapters.iter().map(|adapter| adapter.luid).collect();
    let classifications = read_dxcore_discrete_classifications(&luids);
    for (adapter, classification) in adapters.iter_mut().zip(classifications) {
        adapter.is_discrete = classification;
    }
    if adapters.is_empty() {
        Err("Windows did not report a hardware graphics adapter.".to_string())
    } else {
        Ok(adapters)
    }
}

fn gpu_memory_snapshot() -> Result<(f32, u64, u64), String> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|error| format!("The graphics factory could not be created: {error}"))?;
    let mut adapter = None;
    for index in 0..32u32 {
        let Ok(candidate) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        let desc = unsafe { candidate.GetDesc1() }.map_err(|error| {
            format!("The graphics adapter description could not be read: {error}")
        })?;
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) == 0 {
            adapter = Some(candidate);
            break;
        }
    }
    let adapter =
        adapter.ok_or_else(|| "No hardware graphics adapter could be opened.".to_string())?;
    let adapter: IDXGIAdapter3 = adapter
        .cast()
        .map_err(|error| format!("The adapter memory information is not available: {error}"))?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }
        .map_err(|error| format!("The video memory information could not be read: {error}"))?;
    if info.Budget == 0 {
        return Err("DXGI did not report a video memory budget.".to_string());
    }
    let share = (info.CurrentUsage as f64 / info.Budget as f64).clamp(0.0, 1.0) as f32;
    Ok((share, info.CurrentUsage, info.Budget))
}

impl Drop for Sampler {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

fn add_counter(query: PdhQuery, path: &str) -> PdhCounter {
    let path = wide(path);
    let mut counter: PdhCounter = 0;
    let status = unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) };
    if status == 0 {
        counter
    } else {
        0
    }
}

fn memory_stats() -> (f32, u64, u64) {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return (0.0, 0, 0);
    }
    let used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
    (
        (used as f64 / status.ullTotalPhys as f64).clamp(0.0, 1.0) as f32,
        used,
        status.ullTotalPhys,
    )
}

fn disk_stats() -> (f32, u64, u64) {
    let mut total = 0u64;
    let mut free = 0u64;
    if unsafe {
        GetDiskFreeSpaceExW(
            w!("C:\\"),
            None,
            Some(&mut total as *mut u64),
            Some(&mut free as *mut u64),
        )
    }
    .is_err()
        || total == 0
    {
        return (0.0, 0, 0);
    }
    let used = total.saturating_sub(free);
    (
        (used as f64 / total as f64).clamp(0.0, 1.0) as f32,
        used,
        total,
    )
}

fn gpu_memory() -> (f32, u64, u64) {
    let result = (|| -> windows::core::Result<(f32, u64, u64)> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let adapter = unsafe { factory.EnumAdapters1(0)? };
        let adapter: IDXGIAdapter3 = adapter.cast()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)? };
        let share = if info.Budget == 0 {
            0.0
        } else {
            (info.CurrentUsage as f64 / info.Budget as f64).clamp(0.0, 1.0) as f32
        };
        Ok((share, info.CurrentUsage, info.Budget))
    })();
    result.unwrap_or((0.0, 0, 0))
}

fn format_rate(bytes_per_second: f64) -> String {
    if bytes_per_second >= 1_073_741_824.0 {
        format!("{:.1} GB/s", bytes_per_second / 1_073_741_824.0)
    } else if bytes_per_second >= 1_048_576.0 {
        format!("{:.1} MB/s", bytes_per_second / 1_048_576.0)
    } else if bytes_per_second >= 1024.0 {
        format!("{:.0} KB/s", bytes_per_second / 1024.0)
    } else {
        format!("{:.0} B/s", bytes_per_second.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        adapter_engine_max_shares, adapter_shared_usage_from_entries, base_process_name,
        busiest_engine_share, collect_named_values, cpu_cores_from_values, drive_kind_from_raw,
        gpu_engine_type, gpu_instance_parts, gpu_samples_from_entries, gpu_samples_from_values,
        neural_luids_from_entries, npu_snapshot_from_entries, npu_snapshot_with_device_facts,
        process_samples_from_values, select_npu_device, utf16_lossy_nul, DriveKind, PdhItem,
        PdhValue, DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
    };

    use norlith_platform::npu::{luid_parts_to_u64, NpuDeviceFacts};

    /// One formatted GPU Engine record, built the way PDH hands it over: a name
    /// pointer plus a formatted value. The UTF-16 name buffer is returned with
    /// the record so the caller keeps it alive for as long as the record is in
    /// use, because the seam reads the name through that pointer.
    fn record(name: &str, percent: f64) -> (Vec<u16>, PdhItem) {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let name_pointer = wide.as_ptr();
        let value = PdhValue {
            status: 0,
            _padding: 0,
            double_value: percent,
        };
        (
            wide,
            PdhItem {
                name: name_pointer,
                value,
            },
        )
    }

    #[test]
    fn two_processes_on_one_engine_add_up_to_the_busiest_engine() {
        // Names follow the strings PDH returns on Windows, for example
        // pid_1388_luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1.
        let (_name_a, item_a) = record(
            "pid_1388_luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1",
            45.0,
        );
        let (_name_b, item_b) = record(
            "pid_2404_luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1",
            45.0,
        );
        let (_name_c, item_c) = record(
            "pid_1388_luid_0x00000000_0x00011372_phys_0_eng_3_engtype_3D_1",
            70.0,
        );

        let share = busiest_engine_share(&[item_a, item_b, item_c]).expect("three valid records");

        assert!(
            (share - 0.9).abs() < 1e-6,
            "two processes at 45% on the same Compute engine make it the busiest engine at 90%; got {:.0}%",
            share * 100.0
        );
    }

    #[test]
    fn named_values_drop_failed_counters_and_missing_names() {
        let (_name_a, good_a) = record("alpha", 12.5);
        let (_name_b, good_b) = record("beta", 4.0);
        let bad_status = PdhItem {
            name: std::ptr::null(),
            value: PdhValue {
                status: 2,
                _padding: 0,
                double_value: 1.0,
            },
        };
        let (_name_c, not_finite) = record("gamma", f64::NAN);
        let null_name = PdhItem {
            name: std::ptr::null(),
            value: PdhValue {
                status: 0,
                _padding: 0,
                double_value: 3.0,
            },
        };

        let values = collect_named_values(&[good_a, bad_status, not_finite, null_name, good_b]);
        assert_eq!(
            values,
            vec![("alpha".to_string(), 12.5), ("beta".to_string(), 4.0)]
        );
    }

    #[test]
    fn cpu_cores_parse_numeric_instances_and_skip_total() {
        let values = vec![
            ("_Total".to_string(), 40.0),
            ("1".to_string(), 150.0),
            ("0".to_string(), 25.0),
            ("weird".to_string(), 10.0),
        ];
        let cores = cpu_cores_from_values(&values, 2);
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[0].index, 0);
        assert!((cores[0].share - 0.25).abs() < 1e-6);
        assert_eq!(cores[1].index, 1);
        assert!((cores[1].share - 1.0).abs() < 1e-6);
    }

    #[test]
    fn missing_or_invalid_core_keeps_its_slot_and_index_order() {
        // Core 1 is absent and core 2 returned a non-finite reading; logical
        // processors still asks for four slots, so nothing shrinks or reflows.
        let values = vec![
            ("0".to_string(), 25.0),
            ("2".to_string(), f64::NAN),
            ("3".to_string(), 400.0),
            ("_Total".to_string(), 50.0),
        ];
        let cores = cpu_cores_from_values(&values, 4);
        assert_eq!(cores.len(), 4);
        assert_eq!(
            cores.iter().map(|core| core.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert!((cores[0].share - 0.25).abs() < 1e-6);
        assert!(cores[1].share.is_nan());
        assert!(cores[2].share.is_nan());
        assert!((cores[3].share - 1.0).abs() < 1e-6);

        // A PDH list with more numeric instances than logical processors keeps
        // every instance and still fills interior gaps.
        let only_edge = vec![("2".to_string(), 50.0)];
        let filled = cpu_cores_from_values(&only_edge, 0);
        assert_eq!(filled.len(), 3);
        assert!(filled[0].share.is_nan());
        assert!(filled[1].share.is_nan());
        assert!((filled[2].share - 0.5).abs() < 1e-6);
    }

    #[test]
    fn duplicate_instance_suffix_is_stripped_only_when_numeric() {
        assert_eq!(base_process_name("chrome#12"), "chrome");
        assert_eq!(base_process_name("chrome#beta"), "chrome#beta");
        assert_eq!(base_process_name("chrome#"), "chrome#");
        assert_eq!(base_process_name("chrome"), "chrome");
    }

    #[test]
    fn process_samples_scale_by_processors_and_keep_only_usable_fields() {
        let cpu = vec![
            ("_Total".to_string(), 200.0),
            ("Idle".to_string(), 400.0),
            ("app".to_string(), 200.0),
            ("app#1".to_string(), 100.0),
            ("app#2".to_string(), f64::NAN),
        ];
        let mut working_sets = HashMap::new();
        working_sets.insert("app".to_string(), 4096.0);
        working_sets.insert("app#1".to_string(), 1024.0);
        let mut pids = HashMap::new();
        pids.insert("app".to_string(), 10.0);
        pids.insert("app#1".to_string(), 11.0);

        let samples = process_samples_from_values(&cpu, &working_sets, &pids, 4);
        assert_eq!(samples.len(), 3);
        assert!(samples.iter().all(|sample| sample.name == "app"));

        let first = samples
            .iter()
            .find(|sample| sample.pid == Some(10))
            .unwrap();
        assert!((first.cpu_share.unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(first.working_set_bytes, Some(4096));

        let second = samples
            .iter()
            .find(|sample| sample.pid == Some(11))
            .unwrap();
        assert!((second.cpu_share.unwrap() - 0.25).abs() < 1e-6);
        assert_eq!(second.working_set_bytes, Some(1024));

        let unreadable = samples.iter().find(|sample| sample.pid.is_none()).unwrap();
        assert_eq!(unreadable.cpu_share, None);
        assert_eq!(unreadable.working_set_bytes, None);
    }

    #[test]
    fn gpu_instance_parts_and_labels_follow_pdh_names() {
        let name = "pid_1388_luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1";
        assert_eq!(
            gpu_instance_parts(name),
            Some((
                1388,
                "luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1"
            ))
        );
        assert_eq!(
            gpu_engine_type("luid_0x00000000_0x00011372_phys_0_eng_8_engtype_Compute_1"),
            Some(("compute".to_string(), "Compute".to_string()))
        );
        assert_eq!(
            gpu_engine_type("luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d"),
            Some(("3d".to_string(), "3D".to_string()))
        );
        assert_eq!(
            gpu_engine_type("luid_0x00000000_0x0000efeb_phys_0_eng_0_engtype_neural"),
            Some(("neural".to_string(), "NPU".to_string()))
        );
        assert_eq!(gpu_engine_type("no-type-segment"), None);
        assert_eq!(gpu_instance_parts("pid_x_bad"), None);
        assert_eq!(gpu_instance_parts("pid_12_"), None);
    }

    #[test]
    fn adapter_engine_shares_sum_engines_by_luid_and_skip_neural() {
        let entries = vec![
            (
                "pid_1_luid_0x00000001_0x00001137_phys_0_eng_0_engtype_3d".to_string(),
                Some(30.0),
            ),
            (
                "pid_2_luid_0x00000001_0x00001137_phys_0_eng_0_engtype_3d".to_string(),
                Some(20.0),
            ),
            (
                "pid_1_luid_0x00000001_0x00001137_phys_0_eng_2_engtype_compute".to_string(),
                Some(70.0),
            ),
            (
                "pid_3_luid_0x00000002_0x00002237_phys_0_eng_0_engtype_3d".to_string(),
                Some(10.0),
            ),
            (
                "pid_3_luid_0x00000002_0x00002237_phys_0_eng_0_engtype_neural".to_string(),
                Some(100.0),
            ),
            (
                "pid_3_luid_0x00000003_0x00003337_phys_0_eng_0_engtype_neural".to_string(),
                Some(100.0),
            ),
            (
                "pid_4_luid_0x00000001_0x00001137_phys_0_eng_4_engtype_3d".to_string(),
                None,
            ),
        ];
        let shares = adapter_engine_max_shares(Some(&entries));
        assert_eq!(shares.len(), 2);
        let first = shares
            .get(&luid_parts_to_u64(0x1137, 1))
            .copied()
            .expect("first adapter");
        assert!((first - 0.7).abs() < 1e-6);
        let second = shares
            .get(&luid_parts_to_u64(0x2237, 2))
            .copied()
            .expect("second adapter");
        assert!((second - 0.1).abs() < 1e-6);
        assert!(adapter_engine_max_shares(None).is_empty());
    }

    #[test]
    fn adapter_shared_usage_matches_luid_and_rejects_ambiguous_rows() {
        let luid = luid_parts_to_u64(0x1137, 0);
        let entries = vec![
            (
                "luid_0x00000000_0x00001137_phys_0".to_string(),
                Some(2048.0),
            ),
            (
                "luid_0x00000000_0x00002237_phys_0".to_string(),
                Some(4096.0),
            ),
        ];
        assert_eq!(
            adapter_shared_usage_from_entries(Some(&entries), luid),
            Some(2048)
        );
        assert_eq!(
            adapter_shared_usage_from_entries(Some(&entries), luid_parts_to_u64(0x9999, 0)),
            None
        );
        let invalid = vec![("luid_0x00000000_0x00001137_phys_0".to_string(), None)];
        assert_eq!(
            adapter_shared_usage_from_entries(Some(&invalid), luid),
            None
        );
        let duplicate = vec![
            (
                "luid_0x00000000_0x00001137_phys_0".to_string(),
                Some(1024.0),
            ),
            (
                "luid_0x00000000_0x00001137_phys_0".to_string(),
                Some(1024.0),
            ),
        ];
        assert_eq!(
            adapter_shared_usage_from_entries(Some(&duplicate), luid),
            None
        );
        assert_eq!(adapter_shared_usage_from_entries(None, luid), None);
    }

    #[test]
    fn gpu_samples_sum_processes_per_engine_and_engines_per_process() {
        let values = vec![
            (
                "pid_1388_luid_0x0_phys_0_eng_8_engtype_Compute_1".to_string(),
                45.0,
            ),
            (
                "pid_2404_luid_0x0_phys_0_eng_8_engtype_Compute_1".to_string(),
                45.0,
            ),
            (
                "pid_1388_luid_0x0_phys_0_eng_3_engtype_3D_1".to_string(),
                70.0,
            ),
            ("bad_name".to_string(), 99.0),
        ];
        let mut names = HashMap::new();
        names.insert(1388, "alpha".to_string());
        names.insert(2404, "beta".to_string());

        let (engines, processes) = gpu_samples_from_values(&values, &names);
        assert_eq!(engines.len(), 2);
        assert_eq!(engines[0].label, "Compute");
        assert!((engines[0].share - 0.9).abs() < 1e-6);
        assert_eq!(engines[1].label, "3D");
        assert!((engines[1].share - 0.7).abs() < 1e-6);

        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid, 1388);
        assert_eq!(processes[0].name, "alpha");
        assert!((processes[0].share - 1.0).abs() < 1e-6);
        assert_eq!(processes[1].pid, 2404);
        assert_eq!(processes[1].name, "beta");
        assert!((processes[1].share - 0.45).abs() < 1e-6);
    }

    #[test]
    fn gpu_samples_merge_duplicate_instances_and_skip_blank_engine_types() {
        let values = vec![
            (
                "pid_1124_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d".to_string(),
                20.0,
            ),
            (
                "pid_1124_luid_0x00000000_0x0000ef61_phys_0_eng_10_engtype_3d".to_string(),
                30.0,
            ),
            (
                "pid_2404_luid_0x00000000_0x0000eb14_phys_0_eng_1_engtype_videodecode".to_string(),
                10.0,
            ),
            (
                "pid_2404_luid_0x00000000_0x0000eb14_phys_0_eng_7_engtype_".to_string(),
                50.0,
            ),
        ];
        let names = HashMap::new();
        let (engines, processes) = gpu_samples_from_values(&values, &names);
        assert_eq!(engines.len(), 2);
        assert_eq!(engines[0].key, "3d");
        assert_eq!(engines[0].label, "3D");
        assert!((engines[0].share - 0.5).abs() < 1e-6);
        assert_eq!(engines[1].key, "videodecode");
        assert_eq!(engines[1].label, "VideoDecode");
        assert!((engines[1].share - 0.1).abs() < 1e-6);
        assert_eq!(processes.len(), 2);
        let blank_type_process = processes
            .iter()
            .find(|process| process.pid == 2404)
            .expect("process 2404");
        assert!((blank_type_process.share - 0.6).abs() < 1e-6);
    }

    #[test]
    fn neural_engine_stays_out_of_gpu_and_rail_totals() {
        let engine_0 = "pid_4_luid_0x00000000_0x0000efeb_phys_0_eng_0_engtype_neural";
        let engine_1 = "pid_1388_luid_0x00000000_0x0000efeb_phys_0_eng_1_engtype_neural";
        let values = vec![
            (engine_0.to_string(), 35.0),
            (
                "pid_2404_luid_0x00000000_0x0000efeb_phys_0_eng_0_engtype_neural".to_string(),
                15.0,
            ),
            (engine_1.to_string(), 70.0),
            (
                "pid_1388_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d".to_string(),
                40.0,
            ),
        ];
        let mut names = HashMap::new();
        names.insert(4, "System".to_string());
        names.insert(2404, "beta".to_string());
        names.insert(1388, "alpha".to_string());

        let entries: Vec<(String, Option<f64>)> = values
            .iter()
            .map(|(name, value)| (name.clone(), Some(*value)))
            .collect();
        let (engines, processes) = gpu_samples_from_entries(&entries, &names);
        assert_eq!(engines.len(), 1);
        assert_eq!(engines[0].key, "3d");
        assert!((engines[0].share - 0.4).abs() < 1e-6);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].pid, 1388);

        let (_n1, neural_rail) = record(engine_0, 90.0);
        let (_n2, gpu_rail) = record(
            "pid_1388_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d",
            40.0,
        );
        let rail = busiest_engine_share(&[neural_rail, gpu_rail]).expect("graphics reading");
        assert!((rail - 0.4).abs() < 1e-6);

        let dedicated = vec![
            ("luid_0x00000000_0x0000efeb_phys_0".to_string(), Some(0.0)),
            ("luid_0x00000000_0x0000eb14_phys_0".to_string(), Some(100.0)),
        ];
        let shared = vec![
            (
                "luid_0x00000000_0x0000efeb_phys_0".to_string(),
                Some(8192.0),
            ),
            (
                "luid_0x00000000_0x0000eb14_phys_0".to_string(),
                Some(2048.0),
            ),
        ];
        let snapshot = npu_snapshot_from_entries(
            Some(entries.as_slice()),
            Some(dedicated.as_slice()),
            Some(shared.as_slice()),
        );
        assert!(snapshot.present);
        // Engine 0 carries 35 + 15 = 50, engine 1 carries 70; report the
        // busiest engine (70%), never sum independent engines into 120%.
        assert!((snapshot.utilization_share.unwrap() - 0.7).abs() < 1e-6);
        assert_eq!(snapshot.dedicated_memory_bytes, Some(0));
        assert_eq!(snapshot.shared_memory_bytes, Some(8192));
        assert!(snapshot.dedicated_memory_error.is_none());
        assert!(snapshot.shared_memory_error.is_none());
    }

    #[test]
    fn absent_invalid_and_partial_npu_readings_stay_honest() {
        let gpu_only = vec![(
            "pid_1388_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d".to_string(),
            Some(40.0),
        )];
        let absent = npu_snapshot_from_entries(Some(gpu_only.as_slice()), Some(&[]), Some(&[]));
        assert!(!absent.present);
        assert!(absent.utilization_share.is_none());
        assert!(absent.error.is_none());

        let failed = npu_snapshot_from_entries(None, None, None);
        assert!(!failed.present);
        assert!(failed.error.is_some());
        assert!(failed.utilization_share.is_none());

        let neural = "pid_4_luid_0x00000000_0x0000efeb_phys_0_eng_0_engtype_neural";
        let invalid_activity = vec![(neural.to_string(), None)];
        let dedicated = vec![("luid_0x00000000_0x0000efeb_phys_0".to_string(), Some(0.0))];
        let shared = vec![(
            "luid_0x00000000_0x0000efeb_phys_0".to_string(),
            Some(8192.0),
        )];
        let partial = npu_snapshot_from_entries(
            Some(invalid_activity.as_slice()),
            Some(dedicated.as_slice()),
            Some(shared.as_slice()),
        );
        assert!(partial.present);
        assert!(partial.utilization_share.is_none());
        assert!(partial.utilization_error.is_some());
        assert_eq!(partial.dedicated_memory_bytes, Some(0));
        assert_eq!(partial.shared_memory_bytes, Some(8192));

        let duplicate_shared = vec![
            (
                "luid_0x00000000_0x0000efeb_phys_0".to_string(),
                Some(8192.0),
            ),
            (
                "luid_0x00000000_0x0000efeb_phys_0".to_string(),
                Some(4096.0),
            ),
        ];
        let valid_activity = vec![(neural.to_string(), Some(0.0))];
        let duplicate = npu_snapshot_from_entries(
            Some(valid_activity.as_slice()),
            Some(dedicated.as_slice()),
            Some(duplicate_shared.as_slice()),
        );
        assert_eq!(duplicate.utilization_share, Some(0.0));
        assert_eq!(duplicate.shared_memory_bytes, None);
        assert!(duplicate.shared_memory_error.is_some());

        let negative_shared = vec![("luid_0x00000000_0x0000efeb_phys_0".to_string(), Some(-1.0))];
        let negative = npu_snapshot_from_entries(
            Some(valid_activity.as_slice()),
            Some(dedicated.as_slice()),
            Some(negative_shared.as_slice()),
        );
        assert_eq!(negative.shared_memory_bytes, None);
        assert!(negative.shared_memory_error.is_some());
    }

    #[test]
    fn npu_device_facts_match_live_neural_engine_by_packed_luid() {
        let first = luid_parts_to_u64(0x0000_efeb, 0);
        let second = luid_parts_to_u64(0x0000_eb14, 0);
        let devices = vec![
            NpuDeviceFacts {
                luid: Some(first),
                device_name: Some("First NPU".to_string()),
                ..NpuDeviceFacts::default()
            },
            NpuDeviceFacts {
                luid: Some(second),
                device_name: Some("Second NPU".to_string()),
                ..NpuDeviceFacts::default()
            },
        ];
        let entries = vec![
            (
                "pid_4_luid_0x00000000_0x0000efeb_phys_0_eng_0_engtype_neural".to_string(),
                Some(25.0),
            ),
            (
                "pid_8_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_neural".to_string(),
                Some(70.0),
            ),
        ];
        let mut expected_luids = vec![first, second];
        expected_luids.sort_unstable();
        assert_eq!(
            neural_luids_from_entries(Some(entries.as_slice())),
            expected_luids
        );
        let snapshot = npu_snapshot_with_device_facts(
            Some(entries.as_slice()),
            Some(&[]),
            Some(&[]),
            &devices,
        );
        assert!(snapshot.present);
        assert_eq!(snapshot.error, None);
        // The busiest engine's LUID selects its matching device.
        assert_eq!(
            snapshot
                .device
                .as_ref()
                .and_then(|d| d.device_name.as_deref()),
            Some("Second NPU")
        );
        // Another observed LUID still matches its own device when nothing is busy.
        let observed_match = select_npu_device(&devices, None, &[first]);
        assert_eq!(
            observed_match.and_then(|device| device.device_name.as_deref()),
            Some("First NPU")
        );
        // An unmatched live engine still resolves to a single reported NPU.
        let single = vec![NpuDeviceFacts {
            luid: Some(999),
            device_name: Some("Only NPU".to_string()),
            ..NpuDeviceFacts::default()
        }];
        let selected = select_npu_device(&single, Some(first), &[first]);
        assert_eq!(
            selected.and_then(|device| device.device_name.as_deref()),
            Some("Only NPU")
        );
        // Several unmatched devices are never guessed between.
        assert!(select_npu_device(&devices, Some(123), &[123]).is_none());
    }

    #[test]
    fn pnp_only_npu_keeps_device_details_with_an_honest_error() {
        let devices = vec![NpuDeviceFacts {
            luid: None,
            device_name: Some("Generic NPU".to_string()),
            ..NpuDeviceFacts::default()
        }];
        let gpu_only = vec![(
            "pid_1388_luid_0x00000000_0x0000eb14_phys_0_eng_0_engtype_3d".to_string(),
            Some(40.0),
        )];
        let snapshot = npu_snapshot_with_device_facts(
            Some(gpu_only.as_slice()),
            Some(&[]),
            Some(&[]),
            &devices,
        );
        assert!(snapshot.present);
        assert!(snapshot.utilization_share.is_none());
        assert!(snapshot.dedicated_memory_bytes.is_none());
        assert!(snapshot.shared_memory_bytes.is_none());
        assert_eq!(
            snapshot
                .device
                .as_ref()
                .and_then(|d| d.device_name.as_deref()),
            Some("Generic NPU")
        );
        assert!(snapshot
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("device details"));
    }

    #[test]
    fn drive_kinds_map_from_win32_values() {
        assert_eq!(drive_kind_from_raw(DRIVE_FIXED), DriveKind::Fixed);
        assert_eq!(drive_kind_from_raw(DRIVE_REMOVABLE), DriveKind::Removable);
        assert_eq!(drive_kind_from_raw(DRIVE_REMOTE), DriveKind::Remote);
        assert_eq!(drive_kind_from_raw(DRIVE_CDROM), DriveKind::CdRom);
        assert_eq!(drive_kind_from_raw(DRIVE_RAMDISK), DriveKind::RamDisk);
        assert_eq!(drive_kind_from_raw(0), DriveKind::Unknown);
        assert_eq!(drive_kind_from_raw(99), DriveKind::Unknown);
    }

    #[test]
    fn adapter_desc_names_stop_at_the_nul_and_trim() {
        let mut units = [0u16; 16];
        for (index, unit) in " Intel Arc ".encode_utf16().enumerate() {
            units[index] = unit;
        }
        assert_eq!(utf16_lossy_nul(&units), "Intel Arc");
        assert_eq!(utf16_lossy_nul(&[0u16; 4]), "");
    }
}
