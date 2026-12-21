//! Snapshot types and metric assembly for the dashboard telemetry.
//!
//! The sampler fills a [`MachineSnapshot`] from Windows; this module turns it
//! into per-page metric maps and a structured bundle without inventing values.
//! Every reading carries provenance, a timestamp, and either a stale or
//! unavailable reason where one applies. Preview series come only from
//! `norlith_core::preview` and are never marked live.

#![allow(dead_code)]

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use norlith_core::estimate::{BatteryEstimate, BatteryEstimator, BatterySample};
use norlith_core::metrics::{MetricId, MetricUnit, MetricValue, Provenance, Series};
use norlith_core::preview::PreviewSpec;
use norlith_platform::npu::NpuDeviceFacts;
use norlith_platform::power::PowerSnapshot;

use super::Sampler;

/// How old a snapshot may be before its readings are marked stale.
pub const DEFAULT_STALE_AFTER_SECONDS: i64 = 15;
/// How many processes each top-process list keeps.
pub const TOP_PROCESS_LIMIT: usize = 12;
/// Why SMART health is not reported.
pub const SMART_HEALTH_REASON: &str =
    "SMART health is not read because no reliable standard Windows API is available.";
/// Why SMART temperature is not reported.
pub const SMART_TEMPERATURE_REASON: &str =
    "SMART temperature is not read because no reliable standard Windows API is available.";
/// Note recorded in history hints; this snapshot stores no history.
pub const LIFETIME_NOTE: &str = "Lifetime totals are computed by the history store from \
persisted live samples; this snapshot holds no history.";

/// Metric ids used by the telemetry maps. The names are stable so history and
/// exported reports can key on them.
pub mod ids {
    use norlith_core::metrics::MetricId;

    pub const CPU_TOTAL: MetricId = MetricId("cpu.total");
    pub const CPU_KERNEL: MetricId = MetricId("cpu.kernel");
    pub const CPU_USER: MetricId = MetricId("cpu.user");
    pub const CPU_LOGICAL_PROCESSORS: MetricId = MetricId("cpu.logical_processors");
    pub const CPU_CORE: MetricId = MetricId("cpu.core");
    pub const CPU_CORE_MAX: MetricId = MetricId("cpu.core.max");
    pub const PROCESS_CPU: MetricId = MetricId("process.cpu");
    pub const PROCESS_MEMORY: MetricId = MetricId("process.memory");
    pub const PROCESS_GPU: MetricId = MetricId("process.gpu");

    pub const MEMORY_TOTAL: MetricId = MetricId("memory.total");
    pub const MEMORY_USED: MetricId = MetricId("memory.used");
    pub const MEMORY_AVAILABLE: MetricId = MetricId("memory.available");
    pub const MEMORY_UTILIZATION: MetricId = MetricId("memory.utilization");
    pub const MEMORY_COMMITTED: MetricId = MetricId("memory.committed");
    pub const MEMORY_COMMIT_LIMIT: MetricId = MetricId("memory.commit_limit");
    pub const MEMORY_CACHED: MetricId = MetricId("memory.cached");
    pub const MEMORY_KERNEL_PAGED: MetricId = MetricId("memory.kernel_paged");
    pub const MEMORY_KERNEL_NONPAGED: MetricId = MetricId("memory.kernel_nonpaged");
    pub const MEMORY_PROCESS_COUNT: MetricId = MetricId("memory.process_count");
    pub const MEMORY_THREAD_COUNT: MetricId = MetricId("memory.thread_count");
    pub const MEMORY_HANDLE_COUNT: MetricId = MetricId("memory.handle_count");

    pub const GPU_ADAPTER: MetricId = MetricId("gpu.adapter");
    pub const GPU_ENGINE: MetricId = MetricId("gpu.engine");
    pub const GPU_ENGINE_MAX: MetricId = MetricId("gpu.engine.max");
    pub const GPU_VRAM_USED: MetricId = MetricId("gpu.vram.used");
    pub const GPU_VRAM_BUDGET: MetricId = MetricId("gpu.vram.budget");
    pub const GPU_VRAM_SHARE: MetricId = MetricId("gpu.vram.share");

    pub const NPU_UTILIZATION: MetricId = MetricId("npu.utilization");
    pub const NPU_MEMORY_DEDICATED: MetricId = MetricId("npu.memory.dedicated");
    pub const NPU_MEMORY_SHARED: MetricId = MetricId("npu.memory.shared");

    pub const DISK_ACTIVITY: MetricId = MetricId("disk.activity");
    pub const DISK_READ: MetricId = MetricId("disk.read");
    pub const DISK_WRITE: MetricId = MetricId("disk.write");
    pub const DISK_TOTAL: MetricId = MetricId("disk.total");
    pub const DISK_USED: MetricId = MetricId("disk.used");
    pub const DISK_FREE: MetricId = MetricId("disk.free");
    pub const DISK_UTILIZATION: MetricId = MetricId("disk.utilization");
    pub const DISK_DRIVE_TOTAL: MetricId = MetricId("disk.drive.total");
    pub const DISK_DRIVE_USED: MetricId = MetricId("disk.drive.used");
    pub const DISK_DRIVE_FREE: MetricId = MetricId("disk.drive.free");
    pub const DISK_DRIVE_UTILIZATION: MetricId = MetricId("disk.drive.utilization");
    pub const DISK_DRIVE_SMART_HEALTH: MetricId = MetricId("disk.drive.smart_health");
    pub const DISK_DRIVE_SMART_TEMPERATURE: MetricId = MetricId("disk.drive.smart_temperature");

    pub const NETWORK_RECEIVE_RATE: MetricId = MetricId("network.receive_rate");
    pub const NETWORK_SEND_RATE: MetricId = MetricId("network.send_rate");
    pub const NETWORK_RECEIVED_TOTAL: MetricId = MetricId("network.received_total");
    pub const NETWORK_SENT_TOTAL: MetricId = MetricId("network.sent_total");

    pub const BATTERY_AC: MetricId = MetricId("battery.ac");
    pub const BATTERY_CHARGING: MetricId = MetricId("battery.charging");
    pub const BATTERY_PERCENT: MetricId = MetricId("battery.percent");
    pub const BATTERY_RATE: MetricId = MetricId("battery.rate");
    pub const BATTERY_FULL_CAPACITY: MetricId = MetricId("battery.full_capacity");
    pub const BATTERY_DESIGN_CAPACITY: MetricId = MetricId("battery.design_capacity");
    pub const BATTERY_HEALTH: MetricId = MetricId("battery.health");
    pub const BATTERY_CYCLE_COUNT: MetricId = MetricId("battery.cycle_count");
    pub const BATTERY_REMAINING: MetricId = MetricId("battery.remaining");
    pub const BATTERY_REMAINING_REPORTED: MetricId = MetricId("battery.remaining_reported");
}

/// Raw CPU data collected by the sampler. Shares are 0..=1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuSnapshot {
    pub total_share: Option<f32>,
    pub kernel_share: Option<f32>,
    pub user_share: Option<f32>,
    pub logical_processors: u32,
    pub cores: Option<Vec<CoreSample>>,
    pub cores_error: Option<String>,
    pub processes: Option<Vec<ProcessSample>>,
    pub processes_error: Option<String>,
    pub error: Option<String>,
}

/// One logical core's utilization share, 0..=1.
///
/// A non-finite `share` means this refresh could not read that core; the core
/// keeps its slot and index and renders an honest unavailable reading.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CoreSample {
    pub index: u32,
    pub share: f32,
}

/// Process identity captured from Windows facts: PID alone is reused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub creation_time_100ns: u64,
    pub executable_path: String,
}

/// Actions the real fail-closed process policy allows for one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcessActionMask {
    pub stop: bool,
    pub restart: bool,
    pub restart_explorer: bool,
}

/// Raw CPU process sample used by the collector.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProcessSample {
    pub pid: Option<u32>,
    pub name: String,
    /// Share of the whole machine's CPU, 0..=1.
    pub cpu_share: Option<f32>,
    pub working_set_bytes: Option<u64>,
    /// Real process identity when the sampler could query this process.
    pub identity: Option<ProcessIdentity>,
    /// Actions the shared fail-closed policy allows for this process.
    pub actions: ProcessActionMask,
}

/// Raw memory data collected by the sampler.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemorySnapshot {
    pub total_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub composition: Option<MemoryComposition>,
    pub error: Option<String>,
    pub composition_error: Option<String>,
}

/// Memory detail reported by the Windows performance API.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemoryComposition {
    pub committed_bytes: u64,
    pub commit_limit_bytes: u64,
    pub cached_bytes: u64,
    pub kernel_paged_bytes: u64,
    pub kernel_nonpaged_bytes: u64,
    pub process_count: u32,
    pub thread_count: u32,
    pub handle_count: u32,
}

/// Raw GPU data collected by the sampler. Shares are 0..=1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GpuSnapshot {
    pub adapter_name: Option<String>,
    pub adapter_error: Option<String>,
    pub adapters: Option<Vec<GpuAdapterSample>>,
    pub adapters_error: Option<String>,
    pub vram_share: Option<f32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_budget_bytes: Option<u64>,
    pub vram_error: Option<String>,
    pub engines: Option<Vec<GpuEngineSample>>,
    pub engines_error: Option<String>,
    pub processes: Option<Vec<GpuProcessSample>>,
    pub processes_error: Option<String>,
}

/// One real graphics adapter reported by DXGI.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GpuAdapterSample {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    /// Runtime adapter LUID packed as high 32 bits followed by low 32 bits.
    pub luid: u64,
    /// DXCore classification: `Some(true)` discrete hardware, `Some(false)`
    /// integrated hardware, `None` when Windows did not answer.
    pub is_discrete: Option<bool>,
    pub dedicated_video_memory_bytes: u64,
    pub shared_system_memory_bytes: u64,
    /// Live local video-memory usage and budget for this adapter from DXGI.
    pub vram_used_bytes: Option<u64>,
    pub vram_budget_bytes: Option<u64>,
    /// Live shared GPU-adapter memory usage for this adapter's LUID.
    pub shared_usage_bytes: Option<u64>,
    /// Busiest non-neural engine utilization for this adapter, 0..=1.
    pub max_engine_share: Option<f32>,
}

/// One GPU engine aggregated across processes, share 0..=1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GpuEngineSample {
    pub key: String,
    pub label: String,
    pub share: f32,
}

/// One process's summed GPU engine utilization, share 0..=1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GpuProcessSample {
    pub pid: u32,
    pub name: String,
    pub share: f32,
}

/// Raw storage data collected by the sampler. Shares are 0..=1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StorageSnapshot {
    pub activity_share: Option<f32>,
    pub read_bytes_per_second: Option<f64>,
    pub write_bytes_per_second: Option<f64>,
    pub counters_error: Option<String>,
    pub drives: Option<Vec<DriveSample>>,
    pub drives_error: Option<String>,
    pub physical_disks: Option<Vec<PhysicalDiskSample>>,
    pub volume_disks: Option<Vec<VolumeDiskSample>>,
    pub physical_disks_error: Option<String>,
}

/// One physical disk and the health Windows reports for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhysicalDiskSample {
    pub disk_number: u32,
    pub model: String,
    pub bus_type: String,
    pub size_bytes: u64,
    pub health_percent: Option<f64>,
    pub temperature_celsius: Option<f64>,
    pub health_reason: Option<String>,
    pub temperature_reason: Option<String>,
    pub error: Option<String>,
}

/// One logical volume mapped to its physical disk number.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VolumeDiskSample {
    pub letter: Option<char>,
    pub disk_number: u32,
}

/// One logical drive's capacity, when Windows reports it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DriveSample {
    pub letter: String,
    pub kind: DriveKind,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub error: Option<String>,
}

/// The drive type Windows reports for a logical drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DriveKind {
    #[default]
    Unknown,
    Fixed,
    Removable,
    Remote,
    CdRom,
    RamDisk,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            DriveKind::Unknown => "Unknown",
            DriveKind::Fixed => "Fixed",
            DriveKind::Removable => "Removable",
            DriveKind::Remote => "Network",
            DriveKind::CdRom => "Optical",
            DriveKind::RamDisk => "RAM disk",
        }
    }
}

/// One network adapter with live rates derived from cumulative counters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkAdapterSample {
    pub id: u64,
    pub alias: String,
    pub description: String,
    pub oper_up: bool,
    pub connected: bool,
    pub receive_link_speed_bps: u64,
    pub transmit_link_speed_bps: u64,
    pub receive_rate_bytes_per_second: Option<f64>,
    pub transmit_rate_bytes_per_second: Option<f64>,
    pub received_bytes_total: u64,
    pub sent_bytes_total: u64,
}

/// Raw network adapter readings collected by the sampler.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkSnapshot {
    pub adapters: Option<Vec<NetworkAdapterSample>>,
    pub error: Option<String>,
}

/// Raw neural processing unit readings collected by the sampler. Shares are
/// 0..=1. A machine with no neural engine leaves `present` false and records
/// why in `error`; no number is invented for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NpuSnapshot {
    pub present: bool,
    pub utilization_share: Option<f32>,
    pub dedicated_memory_bytes: Option<u64>,
    pub shared_memory_bytes: Option<u64>,
    /// Generic OS-reported device facts for the matched NPU from Plug and Play
    /// and DXCore. Kept even when live performance counters are unavailable.
    pub device: Option<NpuDeviceFacts>,
    pub error: Option<String>,
    pub utilization_error: Option<String>,
    pub dedicated_memory_error: Option<String>,
    pub shared_memory_error: Option<String>,
}

/// Everything the sampler read on one pass.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MachineSnapshot {
    pub captured_at_unix: i64,
    pub cpu: CpuSnapshot,
    pub memory: MemorySnapshot,
    pub gpu: GpuSnapshot,
    pub npu: NpuSnapshot,
    pub storage: StorageSnapshot,
    pub network: NetworkSnapshot,
    pub power: PowerSnapshot,
}

/// One metric value plus its timestamp, staleness and any source error.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricEntry {
    pub value: MetricValue,
    pub captured_at: i64,
    pub stale: bool,
    /// A stale or source error that applies in addition to an unavailable reason.
    pub error: Option<String>,
}

impl MetricEntry {
    pub fn provenance(&self) -> Provenance {
        self.value.provenance
    }

    /// True when the value is live, fresh and available.
    pub fn is_live(&self) -> bool {
        !self.stale && self.value.provenance.is_live()
    }

    pub fn is_available(&self) -> bool {
        self.value.is_available()
    }

    /// The unavailable, stale or source-error reason attached to this entry.
    pub fn reason(&self) -> Option<&str> {
        self.value.reason().or(self.error.as_deref())
    }
}

struct EntryFactory {
    captured_at: i64,
    stale: bool,
    stale_reason: Option<String>,
}

impl EntryFactory {
    fn new(captured_at: i64, stale: bool, stale_after_seconds: i64) -> Self {
        let stale_reason = if stale {
            Some(format!(
                "The reading is older than {} seconds.",
                stale_after_seconds.max(1)
            ))
        } else {
            None
        };
        Self {
            captured_at,
            stale,
            stale_reason,
        }
    }

    fn live(&self, id: MetricId, value: f64, unit: MetricUnit) -> MetricEntry {
        MetricEntry {
            value: MetricValue::new(id, value, unit, Provenance::Live),
            captured_at: self.captured_at,
            stale: self.stale,
            error: self.stale_reason.clone(),
        }
    }

    fn text(&self, id: MetricId, label: impl Into<String>) -> MetricEntry {
        MetricEntry {
            value: MetricValue::text(id, label, Provenance::Live),
            captured_at: self.captured_at,
            stale: self.stale,
            error: self.stale_reason.clone(),
        }
    }

    fn estimate(
        &self,
        id: MetricId,
        minutes: Option<u32>,
        unavailable_reason: impl Into<String>,
    ) -> MetricEntry {
        let value = match minutes {
            Some(minutes) => MetricValue::new(
                id,
                minutes as f64,
                MetricUnit::Minutes,
                Provenance::Estimate,
            ),
            None => MetricValue::unavailable(id, MetricUnit::Minutes, unavailable_reason),
        };
        MetricEntry {
            value,
            captured_at: self.captured_at,
            stale: self.stale,
            error: self.stale_reason.clone(),
        }
    }

    fn unavailable(
        &self,
        id: MetricId,
        unit: MetricUnit,
        reason: impl Into<String>,
    ) -> MetricEntry {
        MetricEntry {
            value: MetricValue::unavailable(id, unit, reason),
            captured_at: self.captured_at,
            stale: self.stale,
            error: None,
        }
    }
}

/// Metric entries keyed by their id, with provenance-aware lookup helpers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetricMap {
    entries: HashMap<MetricId, MetricEntry>,
}

impl MetricMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, entry: MetricEntry) {
        let id = entry.value.id;
        self.entries.insert(id, entry);
    }

    pub fn get(&self, id: MetricId) -> Option<&MetricEntry> {
        self.entries.get(&id)
    }

    /// Returns the entry only when it is currently live and available.
    pub fn live(&self, id: MetricId) -> Option<&MetricEntry> {
        self.entries.get(&id).filter(|entry| entry.is_live())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&MetricId, &MetricEntry)> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn has_preview(&self) -> bool {
        self.entries
            .values()
            .any(|entry| entry.value.provenance.is_preview())
    }
}

/// A dashboard page the telemetry feeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TelemetryPage {
    Overview,
    Cpu,
    Memory,
    Gpu,
    Npu,
    Storage,
    Battery,
    Network,
}

impl TelemetryPage {
    pub const ALL: [TelemetryPage; 8] = [
        TelemetryPage::Overview,
        TelemetryPage::Cpu,
        TelemetryPage::Memory,
        TelemetryPage::Gpu,
        TelemetryPage::Npu,
        TelemetryPage::Storage,
        TelemetryPage::Battery,
        TelemetryPage::Network,
    ];

    pub fn id(self) -> &'static str {
        match self {
            TelemetryPage::Overview => "overview",
            TelemetryPage::Cpu => "cpu",
            TelemetryPage::Memory => "memory",
            TelemetryPage::Gpu => "gpu",
            TelemetryPage::Npu => "npu",
            TelemetryPage::Storage => "storage",
            TelemetryPage::Battery => "battery",
            TelemetryPage::Network => "network",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            TelemetryPage::Overview => "Overview",
            TelemetryPage::Cpu => "CPU",
            TelemetryPage::Memory => "Memory",
            TelemetryPage::Gpu => "GPU & devices",
            TelemetryPage::Npu => "NPU",
            TelemetryPage::Storage => "Storage",
            TelemetryPage::Battery => "Battery",
            TelemetryPage::Network => "Network",
        }
    }

    pub fn index(self) -> usize {
        match self {
            TelemetryPage::Overview => 0,
            TelemetryPage::Cpu => 1,
            TelemetryPage::Memory => 2,
            TelemetryPage::Gpu => 3,
            TelemetryPage::Npu => 4,
            TelemetryPage::Storage => 5,
            TelemetryPage::Battery => 6,
            TelemetryPage::Network => 7,
        }
    }
}

/// One page's metric values and preview-only series.
#[derive(Debug, Clone, PartialEq)]
pub struct PageMetrics {
    pub page: TelemetryPage,
    pub captured_at: i64,
    pub metrics: MetricMap,
    previews: HashMap<MetricId, Series>,
}

impl PageMetrics {
    fn new(page: TelemetryPage, captured_at: i64) -> Self {
        Self {
            page,
            captured_at,
            metrics: MetricMap::new(),
            previews: HashMap::new(),
        }
    }

    pub fn metric(&self, id: MetricId) -> Option<&MetricEntry> {
        self.metrics.get(id)
    }

    /// Adds a deterministic preview series built by `norlith_core::preview`. It
    /// is stored apart from the live metric map and always keeps Preview provenance.
    pub fn add_preview(&mut self, spec: PreviewSpec) -> Series {
        let series = spec.series();
        self.previews.insert(series.metric, series.clone());
        series
    }

    pub fn preview(&self, metric: MetricId) -> Option<&Series> {
        self.previews.get(&metric)
    }

    pub fn preview_iter(&self) -> impl Iterator<Item = (&MetricId, &Series)> {
        self.previews.iter()
    }

    pub fn preview_len(&self) -> usize {
        self.previews.len()
    }

    pub fn has_preview_data(&self) -> bool {
        !self.previews.is_empty() || self.metrics.has_preview()
    }
}

/// A single logical core's utilization entry.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreReading {
    pub index: u32,
    pub utilization: MetricEntry,
}

/// One GPU engine's utilization entry.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineReading {
    pub key: String,
    pub label: String,
    pub utilization: MetricEntry,
}

/// One process with its CPU, working set and GPU entries.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessReading {
    pub pid: Option<u32>,
    pub name: String,
    pub cpu: MetricEntry,
    pub working_set: MetricEntry,
    pub gpu: MetricEntry,
    /// Identity for unique-PID rows; grouped rows carry none.
    pub identity: Option<ProcessIdentity>,
    /// Actions the shared fail-closed policy allows for a unique-PID row.
    pub actions: ProcessActionMask,
}

/// One physical disk aggregated from all of its volumes and SMART readings.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalDiskReading {
    pub disk_number: u32,
    pub model: String,
    pub bus_type: String,
    pub volumes: Vec<String>,
    pub size_bytes: Option<u64>,
    pub utilization: MetricEntry,
    pub smart_health: MetricEntry,
    pub smart_temperature: MetricEntry,
}

/// One drive's capacity and honest SMART state.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveReading {
    pub letter: String,
    pub kind: DriveKind,
    pub total: MetricEntry,
    pub used: MetricEntry,
    pub free: MetricEntry,
    pub utilization: MetricEntry,
    pub smart_health: MetricEntry,
    pub smart_temperature: MetricEntry,
}

/// CPU totals, per-core readings and top processes by CPU.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuSection {
    pub total: MetricEntry,
    pub kernel: MetricEntry,
    pub user: MetricEntry,
    pub logical_processors: MetricEntry,
    pub max_core: MetricEntry,
    pub cores: Vec<CoreReading>,
    pub cores_unavailable_reason: Option<String>,
    pub top_processes: Vec<ProcessReading>,
    pub processes_unavailable_reason: Option<String>,
}

/// Memory totals, composition and top processes by working set.
#[derive(Debug, Clone, PartialEq)]
pub struct MemorySection {
    pub total: MetricEntry,
    pub used: MetricEntry,
    pub available: MetricEntry,
    pub utilization: MetricEntry,
    pub committed: MetricEntry,
    pub commit_limit: MetricEntry,
    pub cached: MetricEntry,
    pub kernel_paged: MetricEntry,
    pub kernel_nonpaged: MetricEntry,
    pub process_count: MetricEntry,
    pub thread_count: MetricEntry,
    pub handle_count: MetricEntry,
    pub top_processes: Vec<ProcessReading>,
    pub processes_unavailable_reason: Option<String>,
}

/// One graphics adapter and its real memory capacities.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuAdapterReading {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid: u64,
    pub is_discrete: Option<bool>,
    pub dedicated_video_memory_bytes: u64,
    pub shared_system_memory_bytes: u64,
    pub vram_used_bytes: Option<u64>,
    pub vram_budget_bytes: Option<u64>,
    pub shared_usage_bytes: Option<u64>,
    pub max_engine_share: Option<f32>,
}

/// Discrete graphics adapters classified by Windows alone.
///
/// Adapters whose classification is integrated or unknown are absent, and the
/// list keeps DXGI enumeration order so the first entry is the sidebar page's
/// primary adapter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiscreteGpuSection {
    pub adapters: Vec<GpuAdapterReading>,
}

impl DiscreteGpuSection {
    pub fn present(&self) -> bool {
        !self.adapters.is_empty()
    }

    pub fn primary(&self) -> Option<&GpuAdapterReading> {
        self.adapters.first()
    }

    /// Runtime adapter name for the primary discrete adapter, falling back to
    /// the generic label only when Windows reported an empty name.
    pub fn primary_name(&self) -> Option<&str> {
        self.adapters.first().map(|adapter| {
            let name = adapter.name.trim();
            if name.is_empty() {
                "Discrete GPU"
            } else {
                name
            }
        })
    }
}

/// One OS-reported NPU device fact shown as a label and value row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpuDetailRow {
    pub label: &'static str,
    pub value: String,
}

/// NPU live utilization and memory, when Windows exposes a neural engine or
/// Plug and Play reports an NPU device.
#[derive(Debug, Clone, PartialEq)]
pub struct NpuSection {
    pub present: bool,
    pub name: String,
    pub utilization: MetricEntry,
    pub dedicated_memory: MetricEntry,
    pub shared_memory: MetricEntry,
    /// DXCore-reported dedicated memory capacity, only when Windows reported it.
    pub dedicated_capacity_bytes: Option<u64>,
    /// DXCore-reported shared system memory capacity, only when Windows reported it.
    pub shared_capacity_bytes: Option<u64>,
    /// OS-reported device facts in display order; missing fields are omitted.
    pub device_details: Vec<NpuDetailRow>,
    pub unavailable_reason: Option<String>,
}

/// GPU adapter, engines, VRAM and top processes by GPU share. NPU readings live
/// separately on [`TelemetryBundle::npu`] and their own telemetry page.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuSection {
    pub adapter: MetricEntry,
    pub adapters: Vec<GpuAdapterReading>,
    pub adapters_unavailable_reason: Option<String>,
    pub max_engine: MetricEntry,
    pub vram_used: MetricEntry,
    pub vram_budget: MetricEntry,
    pub vram_share: MetricEntry,
    pub engines: Vec<EngineReading>,
    pub engines_unavailable_reason: Option<String>,
    pub top_processes: Vec<ProcessReading>,
    pub processes_unavailable_reason: Option<String>,
}

/// Disk activity, rates, summary capacity and per-drive entries.
#[derive(Debug, Clone, PartialEq)]
pub struct StorageSection {
    pub activity: MetricEntry,
    pub read: MetricEntry,
    pub write: MetricEntry,
    pub total: MetricEntry,
    pub used: MetricEntry,
    pub free: MetricEntry,
    pub utilization: MetricEntry,
    pub drives: Vec<DriveReading>,
    pub drives_unavailable_reason: Option<String>,
    pub physical_disks: Vec<PhysicalDiskReading>,
}

/// Battery, AC, capacity, health and remaining-time entries.
#[derive(Debug, Clone, PartialEq)]
pub struct BatterySection {
    pub ac: MetricEntry,
    pub charging: MetricEntry,
    pub percent: MetricEntry,
    pub rate: MetricEntry,
    pub full_capacity: MetricEntry,
    pub design_capacity: MetricEntry,
    pub health: MetricEntry,
    pub cycle_count: MetricEntry,
    pub remaining: MetricEntry,
    pub remaining_reported: MetricEntry,
    pub estimate_reason: Option<String>,
}

/// One network adapter as the Network page displays it.
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkAdapterReading {
    pub alias: String,
    pub description: String,
    pub status: String,
    pub link_speed_bps: u64,
    pub receive_rate_bytes_per_second: Option<f64>,
    pub transmit_rate_bytes_per_second: Option<f64>,
    pub received_bytes_total: u64,
    pub sent_bytes_total: u64,
}

/// Network adapter rates, session totals and per-adapter details.
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkSection {
    pub receive_rate: MetricEntry,
    pub send_rate: MetricEntry,
    pub received_total: MetricEntry,
    pub sent_total: MetricEntry,
    pub adapters: Vec<NetworkAdapterReading>,
    pub adapters_unavailable_reason: Option<String>,
}

/// Which metrics are live enough to persist and which are preview only.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HistoryHints {
    pub live_metrics: Vec<MetricId>,
    pub preview_metrics: Vec<MetricId>,
    pub lifetime_note: String,
}

/// The complete assembled telemetry bundle for one snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct TelemetryBundle {
    pub captured_at: i64,
    pub stale_after_seconds: i64,
    pub stale: bool,
    pub cpu: CpuSection,
    pub memory: MemorySection,
    pub gpu: GpuSection,
    /// Only DXCore-classified discrete adapters, separate from the GPU summary.
    pub discrete_gpu: DiscreteGpuSection,
    pub npu: NpuSection,
    pub storage: StorageSection,
    pub network: NetworkSection,
    pub battery: BatterySection,
    pub processes: Vec<ProcessReading>,
    pub pages: Vec<PageMetrics>,
}

impl TelemetryBundle {
    pub fn page(&self, page: TelemetryPage) -> &PageMetrics {
        &self.pages[page.index()]
    }

    pub fn page_mut(&mut self, page: TelemetryPage) -> &mut PageMetrics {
        &mut self.pages[page.index()]
    }

    pub fn metric(&self, page: TelemetryPage, id: MetricId) -> Option<&MetricEntry> {
        self.page(page).metric(id)
    }

    pub fn has_preview_data(&self) -> bool {
        self.pages.iter().any(PageMetrics::has_preview_data)
    }

    pub fn is_stale_at(&self, now_unix: i64) -> bool {
        self.stale_after_seconds > 0
            && now_unix.saturating_sub(self.captured_at) > self.stale_after_seconds
    }

    /// Lists the live metrics a history store may keep and the preview metrics
    /// that must stay out of history.
    pub fn history_hints(&self) -> HistoryHints {
        let mut live: Vec<MetricId> = Vec::new();
        let mut preview: Vec<MetricId> = Vec::new();
        for page in &self.pages {
            for (_, entry) in page.metrics.iter() {
                let id = entry.value.id;
                if entry.value.provenance == Provenance::Live && entry.is_live() {
                    if !live.contains(&id) {
                        live.push(id);
                    }
                }
                if entry.value.provenance.is_preview() && !preview.contains(&id) {
                    preview.push(id);
                }
            }
            for (metric, series) in page.previews.iter() {
                if series.provenance.is_preview() && !preview.contains(metric) {
                    preview.push(*metric);
                }
            }
        }
        live.sort_by_key(|id| id.0);
        preview.sort_by_key(|id| id.0);
        HistoryHints {
            live_metrics: live,
            preview_metrics: preview,
            lifetime_note: LIFETIME_NOTE.to_string(),
        }
    }
}

/// Collects snapshots over time so the battery remaining-time estimate can be
/// smoothed by `norlith_core::estimate`.
#[derive(Debug, Clone)]
pub struct TelemetryCollector {
    estimator: BatteryEstimator,
    stale_after_seconds: i64,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        Self {
            estimator: BatteryEstimator::new(),
            stale_after_seconds: DEFAULT_STALE_AFTER_SECONDS,
        }
    }

    pub fn with_stale_after_seconds(mut self, seconds: i64) -> Self {
        self.stale_after_seconds = seconds.max(0);
        self
    }

    pub fn stale_after_seconds(&self) -> i64 {
        self.stale_after_seconds
    }

    pub fn reset(&mut self) {
        self.estimator.reset();
    }

    /// Observes one snapshot and returns the assembled bundle. `now_unix` is
    /// the render clock used to decide staleness.
    pub fn update(&mut self, snapshot: MachineSnapshot, now_unix: i64) -> TelemetryBundle {
        let sample = battery_sample(&snapshot.power, snapshot.captured_at_unix);
        let estimate = self.estimator.observe(sample);
        assemble(&snapshot, estimate, now_unix, self.stale_after_seconds)
    }

    /// Takes a fresh snapshot from the sampler and assembles it.
    pub fn collect(&mut self, sampler: &mut Sampler) -> TelemetryBundle {
        let snapshot = sampler.snapshot();
        let now = snapshot.captured_at_unix;
        self.update(snapshot, now)
    }
}

/// Current Unix time in whole seconds.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn share_percent(share: f32) -> f64 {
    (share.clamp(0.0, 1.0) as f64) * 100.0
}

fn ratio_percent(part: u64, total: u64) -> f64 {
    (part as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
}

fn reason_or(error: &Option<String>, fallback: &str) -> String {
    error.clone().unwrap_or_else(|| fallback.to_string())
}

fn battery_sample(power: &PowerSnapshot, captured_at: i64) -> BatterySample {
    let ac_online = power.ac_online.unwrap_or(false);
    let charging = power.charging.unwrap_or(false);
    let rate_percent_per_hour = match (power.rate_watts, power.full_charge_capacity_mwh) {
        (Some(watts), Some(capacity_mwh)) if !ac_online && !charging && capacity_mwh > 0.0 => {
            let rate = watts * 1000.0 / capacity_mwh * 100.0;
            if rate.is_finite() && rate > 0.0 {
                Some(rate)
            } else {
                None
            }
        }
        _ => None,
    };
    BatterySample {
        observed_at: captured_at as f64,
        ac_online,
        charging,
        percent: power.percent,
        rate_percent_per_hour,
        raw_remaining_minutes: power.remaining_seconds.map(|seconds| seconds / 60.0),
    }
}

/// Assembles a bundle from a snapshot and the battery estimate for it.
pub fn assemble(
    snapshot: &MachineSnapshot,
    battery_estimate: BatteryEstimate,
    now_unix: i64,
    stale_after_seconds: i64,
) -> TelemetryBundle {
    let captured_at = snapshot.captured_at_unix;
    let stale =
        stale_after_seconds > 0 && now_unix.saturating_sub(captured_at) > stale_after_seconds;
    let factory = EntryFactory::new(captured_at, stale, stale_after_seconds);

    let (process_readings, processes_reason) = build_processes(snapshot, &factory);

    let cpu = build_cpu(snapshot, &factory, &process_readings, &processes_reason);
    let memory = build_memory(snapshot, &factory, &process_readings, &processes_reason);
    let gpu = build_gpu(snapshot, &factory, &process_readings);
    let discrete_gpu = build_discrete_gpu(&gpu);
    let npu = build_npu(&snapshot.npu, &factory);
    let storage = build_storage(snapshot, &factory);
    let network = build_network(snapshot, &factory);
    let battery = build_battery(&snapshot.power, battery_estimate, &factory);

    let pages = build_pages(
        captured_at,
        &cpu,
        &memory,
        &gpu,
        &npu,
        &storage,
        &network,
        &battery,
    );

    TelemetryBundle {
        captured_at,
        stale_after_seconds,
        stale,
        cpu,
        memory,
        gpu,
        discrete_gpu,
        npu,
        storage,
        network,
        battery,
        processes: process_readings,
        pages,
    }
}

fn build_cpu(
    snapshot: &MachineSnapshot,
    factory: &EntryFactory,
    processes: &[ProcessReading],
    processes_reason: &Option<String>,
) -> CpuSection {
    let cpu_error = &snapshot.cpu.error;
    let total = match snapshot.cpu.total_share {
        Some(share) => factory.live(ids::CPU_TOTAL, share_percent(share), MetricUnit::Percent),
        None => factory.unavailable(
            ids::CPU_TOTAL,
            MetricUnit::Percent,
            reason_or(cpu_error, "System CPU usage is not available."),
        ),
    };
    let kernel = match snapshot.cpu.kernel_share {
        Some(share) => factory.live(ids::CPU_KERNEL, share_percent(share), MetricUnit::Percent),
        None => factory.unavailable(
            ids::CPU_KERNEL,
            MetricUnit::Percent,
            reason_or(cpu_error, "Kernel CPU usage is not available."),
        ),
    };
    let user = match snapshot.cpu.user_share {
        Some(share) => factory.live(ids::CPU_USER, share_percent(share), MetricUnit::Percent),
        None => factory.unavailable(
            ids::CPU_USER,
            MetricUnit::Percent,
            reason_or(cpu_error, "User CPU usage is not available."),
        ),
    };
    let logical_processors = if snapshot.cpu.logical_processors > 0 {
        factory.live(
            ids::CPU_LOGICAL_PROCESSORS,
            snapshot.cpu.logical_processors as f64,
            MetricUnit::Count,
        )
    } else {
        factory.unavailable(
            ids::CPU_LOGICAL_PROCESSORS,
            MetricUnit::Count,
            "The logical processor count is not available.",
        )
    };

    let (cores, cores_unavailable_reason) = match &snapshot.cpu.cores {
        Some(items) if !items.is_empty() => {
            let mut list: Vec<CoreReading> = items
                .iter()
                .map(|core| {
                    let utilization = if core.share.is_finite() {
                        factory.live(
                            ids::CPU_CORE,
                            share_percent(core.share.clamp(0.0, 1.0)),
                            MetricUnit::Percent,
                        )
                    } else {
                        factory.unavailable(
                            ids::CPU_CORE,
                            MetricUnit::Percent,
                            format!(
                                "Core {} could not be read in this refresh.",
                                core.index
                            ),
                        )
                    };
                    CoreReading {
                        index: core.index,
                        utilization,
                    }
                })
                .collect();
            list.sort_by_key(|core| core.index);
            (list, None)
        }
        _ => (
            Vec::new(),
            Some(
                snapshot
                    .cpu
                    .cores_error
                    .clone()
                    .unwrap_or_else(|| "No per-core CPU counters are available.".to_string()),
            ),
        ),
    };

    let max_core = match &snapshot.cpu.cores {
        Some(items) if items.iter().any(|core| core.share.is_finite()) => {
            let max = items
                .iter()
                .filter(|core| core.share.is_finite())
                .map(|core| core.share.clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            factory.live(ids::CPU_CORE_MAX, share_percent(max), MetricUnit::Percent)
        }
        _ => factory.unavailable(
            ids::CPU_CORE_MAX,
            MetricUnit::Percent,
            cores_unavailable_reason
                .clone()
                .unwrap_or_else(|| "No per-core CPU counters are available.".to_string()),
        ),
    };

    let top_processes = top_by_cpu(processes);
    let top_processes_reason = if top_processes.is_empty() {
        Some(
            processes_reason
                .clone()
                .unwrap_or_else(|| "No process CPU readings are available.".to_string()),
        )
    } else {
        None
    };

    CpuSection {
        total,
        kernel,
        user,
        logical_processors,
        max_core,
        cores,
        cores_unavailable_reason,
        top_processes,
        processes_unavailable_reason: top_processes_reason,
    }
}

fn build_memory(
    snapshot: &MachineSnapshot,
    factory: &EntryFactory,
    processes: &[ProcessReading],
    processes_reason: &Option<String>,
) -> MemorySection {
    let memory_error = &snapshot.memory.error;
    let total_bytes = snapshot.memory.total_bytes;
    let used_bytes = snapshot.memory.used_bytes.or_else(|| {
        match (snapshot.memory.total_bytes, snapshot.memory.available_bytes) {
            (Some(total), Some(available)) => Some(total.saturating_sub(available)),
            _ => None,
        }
    });
    let available_bytes = snapshot.memory.available_bytes.or_else(|| {
        match (snapshot.memory.total_bytes, snapshot.memory.used_bytes) {
            (Some(total), Some(used)) => Some(total.saturating_sub(used)),
            _ => None,
        }
    });

    let total = match total_bytes {
        Some(bytes) => factory.live(ids::MEMORY_TOTAL, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(
            ids::MEMORY_TOTAL,
            MetricUnit::Bytes,
            reason_or(memory_error, "System memory information is not available."),
        ),
    };
    let used = match used_bytes {
        Some(bytes) => factory.live(ids::MEMORY_USED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(
            ids::MEMORY_USED,
            MetricUnit::Bytes,
            reason_or(memory_error, "System memory usage is not available."),
        ),
    };
    let available = match available_bytes {
        Some(bytes) => factory.live(ids::MEMORY_AVAILABLE, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(
            ids::MEMORY_AVAILABLE,
            MetricUnit::Bytes,
            reason_or(memory_error, "Available memory is not available."),
        ),
    };
    let utilization = match (total_bytes, used_bytes) {
        (Some(total), Some(used)) if total > 0 => factory.live(
            ids::MEMORY_UTILIZATION,
            ratio_percent(used, total),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(
            ids::MEMORY_UTILIZATION,
            MetricUnit::Percent,
            reason_or(memory_error, "Memory utilization is not available."),
        ),
    };

    let composition_reason = reason_or(
        &snapshot.memory.composition_error,
        "Memory composition is not available from the Windows performance API.",
    );
    let (
        committed,
        commit_limit,
        cached,
        kernel_paged,
        kernel_nonpaged,
        process_count,
        thread_count,
        handle_count,
    ) = match &snapshot.memory.composition {
        Some(detail) => (
            factory.live(
                ids::MEMORY_COMMITTED,
                detail.committed_bytes as f64,
                MetricUnit::Bytes,
            ),
            factory.live(
                ids::MEMORY_COMMIT_LIMIT,
                detail.commit_limit_bytes as f64,
                MetricUnit::Bytes,
            ),
            factory.live(
                ids::MEMORY_CACHED,
                detail.cached_bytes as f64,
                MetricUnit::Bytes,
            ),
            factory.live(
                ids::MEMORY_KERNEL_PAGED,
                detail.kernel_paged_bytes as f64,
                MetricUnit::Bytes,
            ),
            factory.live(
                ids::MEMORY_KERNEL_NONPAGED,
                detail.kernel_nonpaged_bytes as f64,
                MetricUnit::Bytes,
            ),
            factory.live(
                ids::MEMORY_PROCESS_COUNT,
                detail.process_count as f64,
                MetricUnit::Count,
            ),
            factory.live(
                ids::MEMORY_THREAD_COUNT,
                detail.thread_count as f64,
                MetricUnit::Count,
            ),
            factory.live(
                ids::MEMORY_HANDLE_COUNT,
                detail.handle_count as f64,
                MetricUnit::Count,
            ),
        ),
        None => (
            factory.unavailable(
                ids::MEMORY_COMMITTED,
                MetricUnit::Bytes,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_COMMIT_LIMIT,
                MetricUnit::Bytes,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_CACHED,
                MetricUnit::Bytes,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_KERNEL_PAGED,
                MetricUnit::Bytes,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_KERNEL_NONPAGED,
                MetricUnit::Bytes,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_PROCESS_COUNT,
                MetricUnit::Count,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_THREAD_COUNT,
                MetricUnit::Count,
                composition_reason.clone(),
            ),
            factory.unavailable(
                ids::MEMORY_HANDLE_COUNT,
                MetricUnit::Count,
                composition_reason,
            ),
        ),
    };

    let top_processes = top_by_working_set(processes);
    let top_processes_reason = if top_processes.is_empty() {
        Some(
            processes_reason
                .clone()
                .unwrap_or_else(|| "No process working set readings are available.".to_string()),
        )
    } else {
        None
    };

    MemorySection {
        total,
        used,
        available,
        utilization,
        committed,
        commit_limit,
        cached,
        kernel_paged,
        kernel_nonpaged,
        process_count,
        thread_count,
        handle_count,
        top_processes,
        processes_unavailable_reason: top_processes_reason,
    }
}

fn build_gpu(
    snapshot: &MachineSnapshot,
    factory: &EntryFactory,
    processes: &[ProcessReading],
) -> GpuSection {
    let adapter = match &snapshot.gpu.adapter_name {
        Some(name) if !name.trim().is_empty() => factory.text(ids::GPU_ADAPTER, name.clone()),
        _ => factory.unavailable(
            ids::GPU_ADAPTER,
            MetricUnit::Text,
            reason_or(
                &snapshot.gpu.adapter_error,
                "The graphics adapter name is not available.",
            ),
        ),
    };

    let (adapters, adapters_unavailable_reason) = match &snapshot.gpu.adapters {
        Some(items) if !items.is_empty() => (
            items
                .iter()
                .map(|adapter| GpuAdapterReading {
                    name: adapter.name.clone(),
                    vendor_id: adapter.vendor_id,
                    device_id: adapter.device_id,
                    luid: adapter.luid,
                    is_discrete: adapter.is_discrete,
                    dedicated_video_memory_bytes: adapter.dedicated_video_memory_bytes,
                    shared_system_memory_bytes: adapter.shared_system_memory_bytes,
                    vram_used_bytes: adapter.vram_used_bytes,
                    vram_budget_bytes: adapter.vram_budget_bytes,
                    shared_usage_bytes: adapter.shared_usage_bytes,
                    max_engine_share: adapter.max_engine_share,
                })
                .collect(),
            None,
        ),
        _ => (
            Vec::new(),
            Some(reason_or(
                &snapshot.gpu.adapters_error,
                "No graphics adapters are available.",
            )),
        ),
    };

    let (engines, engines_unavailable_reason) = match &snapshot.gpu.engines {
        Some(items) if !items.is_empty() => {
            let mut list: Vec<EngineReading> = items
                .iter()
                .map(|engine| EngineReading {
                    key: engine.key.clone(),
                    label: engine.label.clone(),
                    utilization: factory.live(
                        ids::GPU_ENGINE,
                        share_percent(engine.share),
                        MetricUnit::Percent,
                    ),
                })
                .collect();
            list.sort_by(|left, right| {
                right
                    .utilization
                    .value
                    .value
                    .partial_cmp(&left.utilization.value.value)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.key.cmp(&right.key))
            });
            (list, None)
        }
        _ => (
            Vec::new(),
            Some(reason_or(
                &snapshot.gpu.engines_error,
                "No GPU engine counters are available.",
            )),
        ),
    };

    let max_engine = match &snapshot.gpu.engines {
        Some(items) if !items.is_empty() => {
            let max = items
                .iter()
                .map(|engine| engine.share.clamp(0.0, 1.0))
                .fold(0.0_f32, f32::max);
            factory.live(ids::GPU_ENGINE_MAX, share_percent(max), MetricUnit::Percent)
        }
        _ => factory.unavailable(
            ids::GPU_ENGINE_MAX,
            MetricUnit::Percent,
            engines_unavailable_reason
                .clone()
                .unwrap_or_else(|| "No GPU engine counters are available.".to_string()),
        ),
    };

    let vram_reason = reason_or(
        &snapshot.gpu.vram_error,
        "No GPU memory information is available from DXGI.",
    );
    let vram_used = match snapshot.gpu.vram_used_bytes {
        Some(bytes) => factory.live(ids::GPU_VRAM_USED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::GPU_VRAM_USED, MetricUnit::Bytes, vram_reason.clone()),
    };
    let vram_budget = match snapshot.gpu.vram_budget_bytes {
        Some(bytes) => factory.live(ids::GPU_VRAM_BUDGET, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::GPU_VRAM_BUDGET, MetricUnit::Bytes, vram_reason.clone()),
    };
    let vram_share = match snapshot.gpu.vram_share {
        Some(share) => factory.live(
            ids::GPU_VRAM_SHARE,
            share_percent(share),
            MetricUnit::Percent,
        ),
        None => match (snapshot.gpu.vram_used_bytes, snapshot.gpu.vram_budget_bytes) {
            (Some(used), Some(budget)) if budget > 0 => factory.live(
                ids::GPU_VRAM_SHARE,
                ratio_percent(used, budget),
                MetricUnit::Percent,
            ),
            _ => factory.unavailable(ids::GPU_VRAM_SHARE, MetricUnit::Percent, vram_reason),
        },
    };

    let top_processes = top_by_gpu(processes);
    let processes_unavailable_reason = if top_processes.is_empty() {
        if snapshot.gpu.processes.is_none() {
            Some(reason_or(
                &snapshot.gpu.processes_error,
                "No GPU process counters are available.",
            ))
        } else {
            Some("No process is using the GPU.".to_string())
        }
    } else {
        None
    };

    GpuSection {
        adapter,
        adapters,
        adapters_unavailable_reason,
        max_engine,
        vram_used,
        vram_budget,
        vram_share,
        engines,
        engines_unavailable_reason,
        top_processes,
        processes_unavailable_reason,
    }
}

/// Keeps only adapters DXCore explicitly classified as discrete hardware.
fn build_discrete_gpu(gpu: &GpuSection) -> DiscreteGpuSection {
    DiscreteGpuSection {
        adapters: gpu
            .adapters
            .iter()
            .filter(|adapter| adapter.is_discrete == Some(true))
            .cloned()
            .collect(),
    }
}

fn build_npu(snapshot: &NpuSnapshot, factory: &EntryFactory) -> NpuSection {
    let device = snapshot.device.as_ref();
    let present = snapshot.present || device.is_some();
    if !present {
        let reason = snapshot
            .error
            .clone()
            .map(|reason| reason.trim().to_string())
            .filter(|reason| !reason.is_empty())
            .unwrap_or_else(|| "No NPU detected.".to_string());
        return NpuSection {
            present: false,
            name: "NPU".to_string(),
            utilization: factory.unavailable(
                ids::NPU_UTILIZATION,
                MetricUnit::Percent,
                reason.clone(),
            ),
            dedicated_memory: factory.unavailable(
                ids::NPU_MEMORY_DEDICATED,
                MetricUnit::Bytes,
                reason.clone(),
            ),
            shared_memory: factory.unavailable(
                ids::NPU_MEMORY_SHARED,
                MetricUnit::Bytes,
                reason.clone(),
            ),
            dedicated_capacity_bytes: None,
            shared_capacity_bytes: None,
            device_details: Vec::new(),
            unavailable_reason: Some(reason),
        };
    }

    let name = npu_device_name(device);
    let dedicated_capacity_bytes = device.and_then(npu_dedicated_capacity_bytes);
    let shared_capacity_bytes = device.and_then(|device| device.shared_system_memory_bytes);
    let device_details = npu_device_detail_rows(device);
    let utilization = match snapshot.utilization_share {
        Some(share) => factory.live(
            ids::NPU_UTILIZATION,
            share_percent(share),
            MetricUnit::Percent,
        ),
        None => factory.unavailable(
            ids::NPU_UTILIZATION,
            MetricUnit::Percent,
            reason_or(
                &snapshot.utilization_error,
                "The NPU utilization reading is not available.",
            ),
        ),
    };
    let dedicated_memory = match snapshot.dedicated_memory_bytes {
        Some(bytes) => factory.live(ids::NPU_MEMORY_DEDICATED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(
            ids::NPU_MEMORY_DEDICATED,
            MetricUnit::Bytes,
            reason_or(
                &snapshot.dedicated_memory_error,
                "The NPU dedicated memory reading is not available.",
            ),
        ),
    };
    let shared_memory = match snapshot.shared_memory_bytes {
        Some(bytes) => factory.live(ids::NPU_MEMORY_SHARED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(
            ids::NPU_MEMORY_SHARED,
            MetricUnit::Bytes,
            reason_or(
                &snapshot.shared_memory_error,
                "The NPU shared memory reading is not available.",
            ),
        ),
    };
    let any_available = utilization.is_available()
        || dedicated_memory.is_available()
        || shared_memory.is_available();
    let memory_reason = if dedicated_memory.is_available() && shared_memory.is_available() {
        None
    } else if dedicated_memory.is_available() {
        Some(
            snapshot
                .shared_memory_error
                .clone()
                .or_else(|| snapshot.error.clone())
                .unwrap_or_else(|| "No NPU memory readings are available.".to_string()),
        )
    } else if shared_memory.is_available() {
        Some(
            snapshot
                .dedicated_memory_error
                .clone()
                .or_else(|| snapshot.error.clone())
                .unwrap_or_else(|| "No NPU memory readings are available.".to_string()),
        )
    } else {
        Some(
            snapshot
                .dedicated_memory_error
                .clone()
                .or_else(|| snapshot.shared_memory_error.clone())
                .or_else(|| snapshot.error.clone())
                .unwrap_or_else(|| "No NPU memory readings are available.".to_string()),
        )
    };
    let unavailable_reason = if any_available {
        memory_reason
    } else {
        let reason = snapshot
            .error
            .clone()
            .or_else(|| snapshot.utilization_error.clone())
            .or_else(|| snapshot.dedicated_memory_error.clone())
            .or_else(|| snapshot.shared_memory_error.clone());
        Some(reason.unwrap_or_else(|| "No NPU readings are available.".to_string()))
    };
    NpuSection {
        present: true,
        name,
        utilization,
        dedicated_memory,
        shared_memory,
        dedicated_capacity_bytes,
        shared_capacity_bytes,
        device_details,
        unavailable_reason,
    }
}

/// Device name reported by Windows, falling back to the generic "NPU" label.
fn npu_device_name(device: Option<&NpuDeviceFacts>) -> String {
    device
        .and_then(|device| device.device_name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "NPU".to_string())
}

/// Dedicated capacity summed from the DXCore dedicated adapter and dedicated
/// system memory categories when either was reported. `None` when neither is
/// available, so callers never invent a capacity.
fn npu_dedicated_capacity_bytes(device: &NpuDeviceFacts) -> Option<u64> {
    match (
        device.dedicated_adapter_memory_bytes,
        device.dedicated_system_memory_bytes,
    ) {
        (None, None) => None,
        (adapter, system) => Some(adapter.unwrap_or(0).saturating_add(system.unwrap_or(0))),
    }
}

/// One row per OS-reported device fact that has a usable value; absent fields
/// are omitted rather than rendered as placeholders.
fn npu_device_detail_rows(device: Option<&NpuDeviceFacts>) -> Vec<NpuDetailRow> {
    let Some(device) = device else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    push_npu_detail_row(&mut rows, "Device", device.device_name.as_deref());
    push_npu_detail_row(&mut rows, "Driver version", device.driver_version.as_deref());
    push_npu_detail_row(&mut rows, "Driver date", device.driver_date.as_deref());
    push_npu_detail_row(&mut rows, "Provider", device.driver_provider.as_deref());
    push_npu_detail_row(&mut rows, "Location", device.location.as_deref());
    push_npu_detail_row(&mut rows, "Hardware ID", device.hardware_id.as_deref());
    push_npu_detail_row(&mut rows, "Instance ID", device.instance_id.as_deref());
    rows
}

fn push_npu_detail_row(rows: &mut Vec<NpuDetailRow>, label: &'static str, value: Option<&str>) {
    if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
        rows.push(NpuDetailRow {
            label,
            value: value.to_string(),
        });
    }
}

fn build_storage(snapshot: &MachineSnapshot, factory: &EntryFactory) -> StorageSection {
    let counters_error = &snapshot.storage.counters_error;
    let activity = match snapshot.storage.activity_share {
        Some(share) => factory.live(
            ids::DISK_ACTIVITY,
            share_percent(share),
            MetricUnit::Percent,
        ),
        None => factory.unavailable(
            ids::DISK_ACTIVITY,
            MetricUnit::Percent,
            counters_error
                .clone()
                .unwrap_or_else(|| "The disk activity counter is not available.".to_string()),
        ),
    };
    let read = match snapshot.storage.read_bytes_per_second {
        Some(rate) if rate.is_finite() => {
            factory.live(ids::DISK_READ, rate.max(0.0), MetricUnit::BytesPerSecond)
        }
        _ => factory.unavailable(
            ids::DISK_READ,
            MetricUnit::BytesPerSecond,
            counters_error
                .clone()
                .unwrap_or_else(|| "The disk read counter is not available.".to_string()),
        ),
    };
    let write = match snapshot.storage.write_bytes_per_second {
        Some(rate) if rate.is_finite() => {
            factory.live(ids::DISK_WRITE, rate.max(0.0), MetricUnit::BytesPerSecond)
        }
        _ => factory.unavailable(
            ids::DISK_WRITE,
            MetricUnit::BytesPerSecond,
            counters_error
                .clone()
                .unwrap_or_else(|| "The disk write counter is not available.".to_string()),
        ),
    };

    let (drives, drives_unavailable_reason) = match &snapshot.storage.drives {
        Some(samples) if !samples.is_empty() => {
            let list = samples
                .iter()
                .map(|sample| build_drive_reading(sample, factory))
                .collect();
            (list, None)
        }
        _ => (
            Vec::new(),
            Some(reason_or(
                &snapshot.storage.drives_error,
                "Drive capacity information is not available.",
            )),
        ),
    };

    let physical_disks: Vec<PhysicalDiskReading> = snapshot
        .storage
        .physical_disks
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|disk| {
            build_physical_disk_reading(
                disk,
                snapshot.storage.volume_disks.as_deref().unwrap_or(&[]),
                snapshot.storage.drives.as_deref().unwrap_or(&[]),
                factory,
            )
        })
        .collect();

    let (total, used, free, utilization) = if let Some(summary) = snapshot
        .storage
        .physical_disks
        .as_deref()
        .and_then(|disks| {
            primary_physical_disk(
                disks,
                snapshot.storage.volume_disks.as_deref().unwrap_or(&[]),
            )
        })
        .map(|disk| {
            build_physical_storage_summary(
                disk,
                snapshot.storage.volume_disks.as_deref().unwrap_or(&[]),
                snapshot.storage.drives.as_deref().unwrap_or(&[]),
                factory,
            )
        }) {
        summary
    } else {
        match snapshot.storage.drives.as_deref().and_then(summary_drive) {
            Some(sample) => build_storage_summary(sample, factory),
            None => {
                let reason = drives_unavailable_reason
                    .clone()
                    .unwrap_or_else(|| "Drive capacity information is not available.".to_string());
                (
                    factory.unavailable(ids::DISK_TOTAL, MetricUnit::Bytes, reason.clone()),
                    factory.unavailable(ids::DISK_USED, MetricUnit::Bytes, reason.clone()),
                    factory.unavailable(ids::DISK_FREE, MetricUnit::Bytes, reason.clone()),
                    factory.unavailable(ids::DISK_UTILIZATION, MetricUnit::Percent, reason),
                )
            }
        }
    };

    StorageSection {
        activity,
        read,
        write,
        total,
        used,
        free,
        utilization,
        drives,
        drives_unavailable_reason,
        physical_disks,
    }
}

fn volume_letters_for_disk(volumes: &[VolumeDiskSample], disk_number: u32) -> Vec<String> {
    let mut letters: Vec<String> = volumes
        .iter()
        .filter(|volume| volume.disk_number == disk_number)
        .filter_map(|volume| volume.letter.map(|letter| format!("{letter}:")))
        .collect();
    letters.sort();
    letters.dedup();
    letters
}

fn primary_physical_disk<'a>(
    disks: &'a [PhysicalDiskSample],
    volumes: &[VolumeDiskSample],
) -> Option<&'a PhysicalDiskSample> {
    let c_disk = volumes
        .iter()
        .find(|volume| volume.letter == Some('C'))
        .map(|volume| volume.disk_number);
    c_disk
        .and_then(|disk_number| disks.iter().find(|disk| disk.disk_number == disk_number))
        .or_else(|| disks.first())
}

fn volume_usage_for_disk(letters: &[String], drives: &[DriveSample]) -> (Option<u64>, Option<u64>) {
    let mut used = 0u64;
    let mut free = 0u64;
    let mut have_used = false;
    let mut have_free = false;
    for drive in drives {
        if !letters.iter().any(|letter| letter == &drive.letter) {
            continue;
        }
        if let Some(bytes) = drive.used_bytes.or_else(|| {
            drive
                .total_bytes
                .zip(drive.free_bytes)
                .map(|(total, free)| total.saturating_sub(free))
        }) {
            used = used.saturating_add(bytes);
            have_used = true;
        }
        if let Some(bytes) = drive.free_bytes {
            free = free.saturating_add(bytes);
            have_free = true;
        }
    }
    (have_used.then_some(used), have_free.then_some(free))
}

fn build_physical_disk_reading(
    disk: &PhysicalDiskSample,
    volumes: &[VolumeDiskSample],
    drives: &[DriveSample],
    factory: &EntryFactory,
) -> PhysicalDiskReading {
    let letters = volume_letters_for_disk(volumes, disk.disk_number);
    let (used_bytes, free_bytes) = volume_usage_for_disk(&letters, drives);
    let capacity_reason = disk
        .error
        .clone()
        .unwrap_or_else(|| format!("Capacity could not be read for disk {}.", disk.disk_number));
    let utilization = match (used_bytes, free_bytes) {
        (Some(used), Some(free)) if used.saturating_add(free) > 0 => factory.live(
            ids::DISK_DRIVE_UTILIZATION,
            ratio_percent(used, used.saturating_add(free)),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(
            ids::DISK_DRIVE_UTILIZATION,
            MetricUnit::Percent,
            capacity_reason,
        ),
    };
    let health = match disk.health_percent {
        Some(value) if value.is_finite() => factory.live(
            ids::DISK_DRIVE_SMART_HEALTH,
            value.clamp(0.0, 100.0),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(
            ids::DISK_DRIVE_SMART_HEALTH,
            MetricUnit::Percent,
            disk.health_reason
                .clone()
                .or_else(|| disk.error.clone())
                .unwrap_or_else(|| SMART_HEALTH_REASON.to_string()),
        ),
    };
    let temperature = match disk.temperature_celsius {
        Some(value) if value.is_finite() => factory.live(
            ids::DISK_DRIVE_SMART_TEMPERATURE,
            value,
            MetricUnit::Celsius,
        ),
        _ => factory.unavailable(
            ids::DISK_DRIVE_SMART_TEMPERATURE,
            MetricUnit::Celsius,
            disk.temperature_reason
                .clone()
                .or_else(|| disk.error.clone())
                .unwrap_or_else(|| SMART_TEMPERATURE_REASON.to_string()),
        ),
    };
    PhysicalDiskReading {
        disk_number: disk.disk_number,
        model: disk.model.clone(),
        bus_type: disk.bus_type.clone(),
        volumes: letters,
        size_bytes: (disk.size_bytes > 0).then_some(disk.size_bytes),
        utilization,
        smart_health: health,
        smart_temperature: temperature,
    }
}

fn build_physical_storage_summary(
    disk: &PhysicalDiskSample,
    volumes: &[VolumeDiskSample],
    drives: &[DriveSample],
    factory: &EntryFactory,
) -> (MetricEntry, MetricEntry, MetricEntry, MetricEntry) {
    let letters = volume_letters_for_disk(volumes, disk.disk_number);
    let (used_bytes, free_bytes) = volume_usage_for_disk(&letters, drives);
    let reason = disk
        .error
        .clone()
        .unwrap_or_else(|| format!("Capacity could not be read for disk {}.", disk.disk_number));
    let total_bytes = (disk.size_bytes > 0).then_some(disk.size_bytes);
    let total = match total_bytes {
        Some(bytes) => factory.live(ids::DISK_TOTAL, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_TOTAL, MetricUnit::Bytes, reason.clone()),
    };
    let used = match used_bytes {
        Some(bytes) => factory.live(ids::DISK_USED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_USED, MetricUnit::Bytes, reason.clone()),
    };
    let free = match free_bytes {
        Some(bytes) => factory.live(ids::DISK_FREE, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_FREE, MetricUnit::Bytes, reason.clone()),
    };
    let utilization = match (total_bytes, used_bytes) {
        (Some(total), Some(used)) if total > 0 => factory.live(
            ids::DISK_UTILIZATION,
            ratio_percent(used, total),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(ids::DISK_UTILIZATION, MetricUnit::Percent, reason),
    };
    (total, used, free, utilization)
}

fn summary_drive(drives: &[DriveSample]) -> Option<&DriveSample> {
    drives
        .iter()
        .find(|drive| drive.letter.eq_ignore_ascii_case("C:"))
        .or_else(|| drives.iter().find(|drive| drive.kind == DriveKind::Fixed))
        .or_else(|| drives.first())
}

fn build_drive_reading(sample: &DriveSample, factory: &EntryFactory) -> DriveReading {
    let reason = sample
        .error
        .clone()
        .unwrap_or_else(|| format!("Capacity could not be read for {}.", sample.letter));
    let total_bytes = sample.total_bytes;
    let used_bytes = sample
        .used_bytes
        .or_else(|| match (sample.total_bytes, sample.free_bytes) {
            (Some(total), Some(free)) => Some(total.saturating_sub(free)),
            _ => None,
        });

    let total = match total_bytes {
        Some(bytes) => factory.live(ids::DISK_DRIVE_TOTAL, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_DRIVE_TOTAL, MetricUnit::Bytes, reason.clone()),
    };
    let used = match used_bytes {
        Some(bytes) => factory.live(ids::DISK_DRIVE_USED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_DRIVE_USED, MetricUnit::Bytes, reason.clone()),
    };
    let free = match sample.free_bytes {
        Some(bytes) => factory.live(ids::DISK_DRIVE_FREE, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_DRIVE_FREE, MetricUnit::Bytes, reason.clone()),
    };
    let utilization = match (total_bytes, used_bytes) {
        (Some(total), Some(used)) if total > 0 => factory.live(
            ids::DISK_DRIVE_UTILIZATION,
            ratio_percent(used, total),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(ids::DISK_DRIVE_UTILIZATION, MetricUnit::Percent, reason),
    };

    DriveReading {
        letter: sample.letter.clone(),
        kind: sample.kind,
        total,
        used,
        free,
        utilization,
        smart_health: factory.unavailable(
            ids::DISK_DRIVE_SMART_HEALTH,
            MetricUnit::Percent,
            SMART_HEALTH_REASON,
        ),
        smart_temperature: factory.unavailable(
            ids::DISK_DRIVE_SMART_TEMPERATURE,
            MetricUnit::Celsius,
            SMART_TEMPERATURE_REASON,
        ),
    }
}

fn build_storage_summary(
    sample: &DriveSample,
    factory: &EntryFactory,
) -> (MetricEntry, MetricEntry, MetricEntry, MetricEntry) {
    let reason = sample
        .error
        .clone()
        .unwrap_or_else(|| format!("Capacity could not be read for {}.", sample.letter));
    let total_bytes = sample.total_bytes;
    let used_bytes = sample
        .used_bytes
        .or_else(|| match (sample.total_bytes, sample.free_bytes) {
            (Some(total), Some(free)) => Some(total.saturating_sub(free)),
            _ => None,
        });

    let total = match total_bytes {
        Some(bytes) => factory.live(ids::DISK_TOTAL, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_TOTAL, MetricUnit::Bytes, reason.clone()),
    };
    let used = match used_bytes {
        Some(bytes) => factory.live(ids::DISK_USED, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_USED, MetricUnit::Bytes, reason.clone()),
    };
    let free = match sample.free_bytes {
        Some(bytes) => factory.live(ids::DISK_FREE, bytes as f64, MetricUnit::Bytes),
        None => factory.unavailable(ids::DISK_FREE, MetricUnit::Bytes, reason.clone()),
    };
    let utilization = match (total_bytes, used_bytes) {
        (Some(total), Some(used)) if total > 0 => factory.live(
            ids::DISK_UTILIZATION,
            ratio_percent(used, total),
            MetricUnit::Percent,
        ),
        _ => factory.unavailable(ids::DISK_UTILIZATION, MetricUnit::Percent, reason),
    };
    (total, used, free, utilization)
}

fn build_network(snapshot: &MachineSnapshot, factory: &EntryFactory) -> NetworkSection {
    let adapters = snapshot.network.adapters.as_deref();
    let error = snapshot.network.error.as_ref();
    let missing_reason = error.cloned().unwrap_or_else(|| match adapters {
        None => "Network adapter data is not available.".to_string(),
        Some(list) if list.is_empty() => "No network adapter was reported.".to_string(),
        Some(_) => "Waiting for the next network sample.".to_string(),
    });
    let up: Vec<&NetworkAdapterSample> = adapters
        .unwrap_or(&[])
        .iter()
        .filter(|adapter| adapter.oper_up && adapter.connected)
        .collect();
    let rate_sum = |pick: fn(&NetworkAdapterSample) -> Option<f64>| -> Option<f64> {
        let mut total = 0.0;
        let mut any = false;
        for adapter in &up {
            if let Some(rate) = pick(adapter) {
                if rate.is_finite() {
                    any = true;
                    total += rate.max(0.0);
                }
            }
        }
        any.then_some(total)
    };
    let receive_rate = match rate_sum(|adapter| adapter.receive_rate_bytes_per_second) {
        Some(value) => factory.live(ids::NETWORK_RECEIVE_RATE, value, MetricUnit::BytesPerSecond),
        None => factory.unavailable(
            ids::NETWORK_RECEIVE_RATE,
            MetricUnit::BytesPerSecond,
            missing_reason.clone(),
        ),
    };
    let send_rate = match rate_sum(|adapter| adapter.transmit_rate_bytes_per_second) {
        Some(value) => factory.live(ids::NETWORK_SEND_RATE, value, MetricUnit::BytesPerSecond),
        None => factory.unavailable(
            ids::NETWORK_SEND_RATE,
            MetricUnit::BytesPerSecond,
            missing_reason.clone(),
        ),
    };
    let totals = adapters.map(|list| {
        let received = list
            .iter()
            .filter(|adapter| adapter.oper_up && adapter.connected)
            .map(|adapter| adapter.received_bytes_total)
            .sum::<u64>();
        let sent = list
            .iter()
            .filter(|adapter| adapter.oper_up && adapter.connected)
            .map(|adapter| adapter.sent_bytes_total)
            .sum::<u64>();
        (received, sent)
    });
    let received_total = match (error, totals) {
        (Some(reason), _) => factory.unavailable(
            ids::NETWORK_RECEIVED_TOTAL,
            MetricUnit::Bytes,
            reason.clone(),
        ),
        (None, Some((received, _))) => factory.live(
            ids::NETWORK_RECEIVED_TOTAL,
            received as f64,
            MetricUnit::Bytes,
        ),
        (None, None) => factory.unavailable(
            ids::NETWORK_RECEIVED_TOTAL,
            MetricUnit::Bytes,
            missing_reason.clone(),
        ),
    };
    let sent_total = match (error, totals) {
        (Some(reason), _) => {
            factory.unavailable(ids::NETWORK_SENT_TOTAL, MetricUnit::Bytes, reason.clone())
        }
        (None, Some((_, sent))) => {
            factory.live(ids::NETWORK_SENT_TOTAL, sent as f64, MetricUnit::Bytes)
        }
        (None, None) => factory.unavailable(
            ids::NETWORK_SENT_TOTAL,
            MetricUnit::Bytes,
            missing_reason.clone(),
        ),
    };
    let readings: Vec<NetworkAdapterReading> = adapters
        .unwrap_or(&[])
        .iter()
        .map(|adapter| NetworkAdapterReading {
            alias: adapter.alias.clone(),
            description: adapter.description.clone(),
            status: if adapter.oper_up && adapter.connected {
                "Connected".to_string()
            } else if adapter.oper_up {
                "Up".to_string()
            } else {
                "Disconnected".to_string()
            },
            link_speed_bps: adapter
                .receive_link_speed_bps
                .max(adapter.transmit_link_speed_bps),
            receive_rate_bytes_per_second: adapter.receive_rate_bytes_per_second,
            transmit_rate_bytes_per_second: adapter.transmit_rate_bytes_per_second,
            received_bytes_total: adapter.received_bytes_total,
            sent_bytes_total: adapter.sent_bytes_total,
        })
        .collect();
    let adapters_unavailable_reason = if readings.is_empty() {
        Some(missing_reason)
    } else {
        None
    };
    NetworkSection {
        receive_rate,
        send_rate,
        received_total,
        sent_total,
        adapters: readings,
        adapters_unavailable_reason,
    }
}

fn battery_health_percent(full_mwh: f64, design_mwh: f64) -> f64 {
    (full_mwh / design_mwh * 100.0).clamp(0.0, 100.0)
}

fn build_battery(
    power: &PowerSnapshot,
    estimate: BatteryEstimate,
    factory: &EntryFactory,
) -> BatterySection {
    let no_battery = power.battery_present == Some(false);
    let error = power.error.as_ref();

    let ac = match (error, power.ac_online) {
        (Some(error), _) => factory.unavailable(ids::BATTERY_AC, MetricUnit::Text, error.clone()),
        (None, Some(true)) => factory.text(ids::BATTERY_AC, "Plugged in"),
        (None, Some(false)) => factory.text(ids::BATTERY_AC, "On battery"),
        (None, None) => factory.unavailable(
            ids::BATTERY_AC,
            MetricUnit::Text,
            "Windows did not report whether AC power is connected.",
        ),
    };

    let charging = if no_battery {
        factory.unavailable(ids::BATTERY_CHARGING, MetricUnit::Text, "No battery.")
    } else {
        match (error, power.charging) {
            (Some(error), _) => {
                factory.unavailable(ids::BATTERY_CHARGING, MetricUnit::Text, error.clone())
            }
            (None, Some(true)) => factory.text(ids::BATTERY_CHARGING, "Charging"),
            (None, Some(false)) => {
                if power.ac_online == Some(false) {
                    factory.text(ids::BATTERY_CHARGING, "Discharging")
                } else {
                    factory.text(ids::BATTERY_CHARGING, "Not charging")
                }
            }
            (None, None) => factory.unavailable(
                ids::BATTERY_CHARGING,
                MetricUnit::Text,
                "Windows did not report whether the battery is charging.",
            ),
        }
    };

    let percent = if no_battery {
        factory.unavailable(ids::BATTERY_PERCENT, MetricUnit::Percent, "No battery.")
    } else {
        match (error, power.percent) {
            (Some(error), _) => {
                factory.unavailable(ids::BATTERY_PERCENT, MetricUnit::Percent, error.clone())
            }
            (None, Some(value)) => factory.live(
                ids::BATTERY_PERCENT,
                value.clamp(0.0, 100.0),
                MetricUnit::Percent,
            ),
            (None, None) => factory.unavailable(
                ids::BATTERY_PERCENT,
                MetricUnit::Percent,
                "The battery charge level is not available.",
            ),
        }
    };

    let rate = if no_battery {
        factory.unavailable(ids::BATTERY_RATE, MetricUnit::Watts, "No battery.")
    } else {
        match (error, power.rate_watts) {
            (Some(error), _) => {
                factory.unavailable(ids::BATTERY_RATE, MetricUnit::Watts, error.clone())
            }
            (None, Some(watts)) if watts.is_finite() => {
                factory.live(ids::BATTERY_RATE, watts.max(0.0), MetricUnit::Watts)
            }
            (None, _) => factory.unavailable(
                ids::BATTERY_RATE,
                MetricUnit::Watts,
                "The battery rate is not available.",
            ),
        }
    };

    let full_capacity = if no_battery {
        factory.unavailable(ids::BATTERY_FULL_CAPACITY, MetricUnit::Text, "No battery.")
    } else {
        match (error, power.full_charge_capacity_mwh) {
            (Some(error), _) => {
                factory.unavailable(ids::BATTERY_FULL_CAPACITY, MetricUnit::Text, error.clone())
            }
            (None, Some(mwh)) if mwh > 0.0 && mwh.is_finite() => factory.text(
                ids::BATTERY_FULL_CAPACITY,
                format!("{:.1} Wh", mwh / 1000.0),
            ),
            (None, _) => factory.unavailable(
                ids::BATTERY_FULL_CAPACITY,
                MetricUnit::Text,
                "The full-charge capacity is not exposed by the Windows power API.",
            ),
        }
    };

    let design_capacity = if no_battery {
        factory.unavailable(
            ids::BATTERY_DESIGN_CAPACITY,
            MetricUnit::Text,
            "No battery.",
        )
    } else {
        match (error, power.design_capacity_mwh) {
            (Some(error), _) => factory.unavailable(
                ids::BATTERY_DESIGN_CAPACITY,
                MetricUnit::Text,
                error.clone(),
            ),
            (None, Some(mwh)) if mwh > 0.0 && mwh.is_finite() => factory.text(
                ids::BATTERY_DESIGN_CAPACITY,
                format!("{:.1} Wh", mwh / 1000.0),
            ),
            (None, _) => factory.unavailable(
                ids::BATTERY_DESIGN_CAPACITY,
                MetricUnit::Text,
                "Design capacity is not exposed by the standard Windows power API.",
            ),
        }
    };

    let health = if let Some(error) = error {
        factory.unavailable(ids::BATTERY_HEALTH, MetricUnit::Percent, error.clone())
    } else if no_battery {
        factory.unavailable(ids::BATTERY_HEALTH, MetricUnit::Percent, "No battery.")
    } else {
        match (power.full_charge_capacity_mwh, power.design_capacity_mwh) {
            (Some(full), Some(design)) if full > 0.0 && design > 0.0 => factory.live(
                ids::BATTERY_HEALTH,
                battery_health_percent(full, design),
                MetricUnit::Percent,
            ),
            (_, None) => factory.unavailable(
                ids::BATTERY_HEALTH,
                MetricUnit::Percent,
                "Battery health needs a design capacity that Windows does not expose.",
            ),
            (None, _) => factory.unavailable(
                ids::BATTERY_HEALTH,
                MetricUnit::Percent,
                "Battery health needs a full-charge capacity that Windows did not report.",
            ),
            _ => factory.unavailable(
                ids::BATTERY_HEALTH,
                MetricUnit::Percent,
                "Battery health is not available.",
            ),
        }
    };

    let cycle_count = if no_battery {
        factory.unavailable(ids::BATTERY_CYCLE_COUNT, MetricUnit::Count, "No battery.")
    } else {
        match (error, power.cycle_count) {
            (Some(error), _) => {
                factory.unavailable(ids::BATTERY_CYCLE_COUNT, MetricUnit::Count, error.clone())
            }
            (None, Some(count)) if count.is_finite() && count > 0.0 => {
                factory.live(ids::BATTERY_CYCLE_COUNT, count, MetricUnit::Count)
            }
            (None, _) => factory.unavailable(
                ids::BATTERY_CYCLE_COUNT,
                MetricUnit::Count,
                "Cycle count was not reported by the battery.",
            ),
        }
    };

    let estimate_reason = estimate.reason.clone();
    let remaining = factory.estimate(
        ids::BATTERY_REMAINING,
        estimate.minutes,
        estimate_reason
            .clone()
            .unwrap_or_else(|| "The battery remaining time is not available.".to_string()),
    );

    let remaining_reported = if no_battery {
        factory.unavailable(
            ids::BATTERY_REMAINING_REPORTED,
            MetricUnit::Minutes,
            "No battery.",
        )
    } else {
        match (error, power.remaining_seconds) {
            (Some(error), _) => factory.unavailable(
                ids::BATTERY_REMAINING_REPORTED,
                MetricUnit::Minutes,
                error.clone(),
            ),
            (None, Some(seconds)) if seconds.is_finite() => factory.live(
                ids::BATTERY_REMAINING_REPORTED,
                seconds.max(0.0) / 60.0,
                MetricUnit::Minutes,
            ),
            (None, _) => factory.unavailable(
                ids::BATTERY_REMAINING_REPORTED,
                MetricUnit::Minutes,
                "Windows did not report a remaining time.",
            ),
        }
    };

    BatterySection {
        ac,
        charging,
        percent,
        rate,
        full_capacity,
        design_capacity,
        health,
        cycle_count,
        remaining,
        remaining_reported,
        estimate_reason,
    }
}

#[derive(Default)]
struct ProcessAccumulator {
    cpu_share: Option<f32>,
    working_set_bytes: Option<u64>,
    gpu_share: Option<f32>,
    pids: Vec<u32>,
    identity: Option<ProcessIdentity>,
    actions: ProcessActionMask,
}

fn build_processes(
    snapshot: &MachineSnapshot,
    factory: &EntryFactory,
) -> (Vec<ProcessReading>, Option<String>) {
    let mut grouped: HashMap<String, ProcessAccumulator> = HashMap::new();
    let mut pid_names: HashMap<u32, String> = HashMap::new();

    let processes_available = snapshot
        .cpu
        .processes
        .as_ref()
        .is_some_and(|list| !list.is_empty());
    if let Some(samples) = &snapshot.cpu.processes {
        for sample in samples {
            let accumulator = grouped.entry(sample.name.clone()).or_default();
            if let Some(share) = sample.cpu_share {
                let current = accumulator.cpu_share.unwrap_or(0.0);
                accumulator.cpu_share = Some((current + share.clamp(0.0, 1.0)).clamp(0.0, 1.0));
            }
            if let Some(bytes) = sample.working_set_bytes {
                let current = accumulator.working_set_bytes.unwrap_or(0);
                accumulator.working_set_bytes = Some(current.saturating_add(bytes));
            }
            if let Some(pid) = sample.pid {
                if !accumulator.pids.contains(&pid) {
                    accumulator.pids.push(pid);
                    accumulator.identity = sample.identity.clone();
                    accumulator.actions = sample.actions;
                } else if accumulator.pids.len() > 1 {
                    accumulator.identity = None;
                    accumulator.actions = ProcessActionMask::default();
                }
                pid_names.entry(pid).or_insert_with(|| sample.name.clone());
            }
        }
    }

    let gpu_processes_available = snapshot.gpu.processes.is_some();
    if let Some(samples) = &snapshot.gpu.processes {
        for sample in samples {
            let name = pid_names.get(&sample.pid).cloned().unwrap_or_else(|| {
                if sample.name.is_empty() {
                    format!("pid {}", sample.pid)
                } else {
                    sample.name.clone()
                }
            });
            let accumulator = grouped.entry(name).or_default();
            let current = accumulator.gpu_share.unwrap_or(0.0);
            accumulator.gpu_share = Some((current + sample.share.clamp(0.0, 1.0)).clamp(0.0, 1.0));
            if !accumulator.pids.contains(&sample.pid) {
                accumulator.pids.push(sample.pid);
            }
        }
    }

    let cpu_reason = reason_or(
        &snapshot.cpu.processes_error,
        "Process CPU counters are not available.",
    );
    let gpu_reason = reason_or(
        &snapshot.gpu.processes_error,
        "No GPU process counters are available.",
    );

    let mut readings: Vec<ProcessReading> = grouped
        .into_iter()
        .map(|(name, accumulator)| {
            let cpu = if !processes_available {
                factory.unavailable(ids::PROCESS_CPU, MetricUnit::Percent, cpu_reason.clone())
            } else if let Some(share) = accumulator.cpu_share {
                factory.live(ids::PROCESS_CPU, share_percent(share), MetricUnit::Percent)
            } else {
                factory.unavailable(
                    ids::PROCESS_CPU,
                    MetricUnit::Percent,
                    "The process CPU reading is missing.",
                )
            };
            let working_set = if !processes_available {
                factory.unavailable(ids::PROCESS_MEMORY, MetricUnit::Bytes, cpu_reason.clone())
            } else if let Some(bytes) = accumulator.working_set_bytes {
                factory.live(ids::PROCESS_MEMORY, bytes as f64, MetricUnit::Bytes)
            } else {
                factory.unavailable(
                    ids::PROCESS_MEMORY,
                    MetricUnit::Bytes,
                    "The process working set is missing.",
                )
            };
            let gpu = if !gpu_processes_available {
                factory.unavailable(ids::PROCESS_GPU, MetricUnit::Percent, gpu_reason.clone())
            } else {
                let share = accumulator.gpu_share.unwrap_or(0.0);
                factory.live(ids::PROCESS_GPU, share_percent(share), MetricUnit::Percent)
            };
            let pid = if accumulator.pids.len() == 1 {
                Some(accumulator.pids[0])
            } else {
                None
            };
            ProcessReading {
                pid,
                name,
                cpu,
                working_set,
                gpu,
                identity: if pid.is_some() {
                    accumulator.identity
                } else {
                    None
                },
                actions: if pid.is_some() {
                    accumulator.actions
                } else {
                    ProcessActionMask::default()
                },
            }
        })
        .collect();
    readings.sort_by(|left, right| left.name.cmp(&right.name));

    let unavailable_reason = if readings.is_empty() {
        Some(if !processes_available {
            cpu_reason
        } else {
            gpu_reason
        })
    } else {
        None
    };
    (readings, unavailable_reason)
}

fn top_by_working_set(processes: &[ProcessReading]) -> Vec<ProcessReading> {
    let mut list: Vec<&ProcessReading> = processes
        .iter()
        .filter(|process| process.working_set.is_available())
        .collect();
    list.sort_by(|left, right| {
        right
            .working_set
            .value
            .value
            .partial_cmp(&left.working_set.value.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.name.cmp(&right.name))
    });
    list.into_iter().take(TOP_PROCESS_LIMIT).cloned().collect()
}

fn top_by_cpu(processes: &[ProcessReading]) -> Vec<ProcessReading> {
    let mut list: Vec<&ProcessReading> = processes
        .iter()
        .filter(|process| process.cpu.is_available())
        .collect();
    list.sort_by(|left, right| {
        right
            .cpu
            .value
            .value
            .partial_cmp(&left.cpu.value.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.name.cmp(&right.name))
    });
    list.into_iter().take(TOP_PROCESS_LIMIT).cloned().collect()
}

fn top_by_gpu(processes: &[ProcessReading]) -> Vec<ProcessReading> {
    let mut list: Vec<&ProcessReading> = processes
        .iter()
        .filter(|process| process.gpu.is_available() && process.gpu.value.value > 0.0)
        .collect();
    list.sort_by(|left, right| {
        right
            .gpu
            .value
            .value
            .partial_cmp(&left.gpu.value.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.name.cmp(&right.name))
    });
    list.into_iter().take(TOP_PROCESS_LIMIT).cloned().collect()
}

fn build_pages(
    captured_at: i64,
    cpu: &CpuSection,
    memory: &MemorySection,
    gpu: &GpuSection,
    npu: &NpuSection,
    storage: &StorageSection,
    network: &NetworkSection,
    battery: &BatterySection,
) -> Vec<PageMetrics> {
    let mut overview = PageMetrics::new(TelemetryPage::Overview, captured_at);
    for entry in [
        &cpu.total,
        &cpu.kernel,
        &cpu.user,
        &memory.total,
        &memory.used,
        &memory.available,
        &memory.utilization,
        &gpu.max_engine,
        &gpu.vram_used,
        &gpu.vram_budget,
        &gpu.vram_share,
        &storage.activity,
        &storage.read,
        &storage.write,
        &storage.total,
        &storage.used,
        &storage.free,
        &storage.utilization,
        &battery.ac,
        &battery.charging,
        &battery.percent,
        &battery.rate,
        &battery.health,
        &battery.remaining,
    ] {
        overview.metrics.insert(entry.clone());
    }

    let mut cpu_page = PageMetrics::new(TelemetryPage::Cpu, captured_at);
    for entry in [
        &cpu.total,
        &cpu.kernel,
        &cpu.user,
        &cpu.logical_processors,
        &cpu.max_core,
    ] {
        cpu_page.metrics.insert(entry.clone());
    }

    let mut memory_page = PageMetrics::new(TelemetryPage::Memory, captured_at);
    for entry in [
        &memory.total,
        &memory.used,
        &memory.available,
        &memory.utilization,
        &memory.committed,
        &memory.commit_limit,
        &memory.cached,
        &memory.kernel_paged,
        &memory.kernel_nonpaged,
        &memory.process_count,
        &memory.thread_count,
        &memory.handle_count,
    ] {
        memory_page.metrics.insert(entry.clone());
    }

    let mut gpu_page = PageMetrics::new(TelemetryPage::Gpu, captured_at);
    for entry in [
        &gpu.adapter,
        &gpu.max_engine,
        &gpu.vram_used,
        &gpu.vram_budget,
        &gpu.vram_share,
    ] {
        gpu_page.metrics.insert(entry.clone());
    }

    let mut npu_page = PageMetrics::new(TelemetryPage::Npu, captured_at);
    for entry in [&npu.utilization, &npu.dedicated_memory, &npu.shared_memory] {
        npu_page.metrics.insert(entry.clone());
    }

    let mut storage_page = PageMetrics::new(TelemetryPage::Storage, captured_at);
    for entry in [
        &storage.activity,
        &storage.read,
        &storage.write,
        &storage.total,
        &storage.used,
        &storage.free,
        &storage.utilization,
    ] {
        storage_page.metrics.insert(entry.clone());
    }

    let mut battery_page = PageMetrics::new(TelemetryPage::Battery, captured_at);
    for entry in [
        &battery.ac,
        &battery.charging,
        &battery.percent,
        &battery.rate,
        &battery.full_capacity,
        &battery.design_capacity,
        &battery.health,
        &battery.cycle_count,
        &battery.remaining,
        &battery.remaining_reported,
    ] {
        battery_page.metrics.insert(entry.clone());
    }

    let mut network_page = PageMetrics::new(TelemetryPage::Network, captured_at);
    for entry in [
        &network.receive_rate,
        &network.send_rate,
        &network.received_total,
        &network.sent_total,
    ] {
        network_page.metrics.insert(entry.clone());
    }

    vec![
        overview,
        cpu_page,
        memory_page,
        gpu_page,
        npu_page,
        storage_page,
        battery_page,
        network_page,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use norlith_core::metrics::UNAVAILABLE_TEXT;

    fn sample_snapshot(captured_at: i64) -> MachineSnapshot {
        MachineSnapshot {
            captured_at_unix: captured_at,
            cpu: CpuSnapshot {
                total_share: Some(0.25),
                kernel_share: Some(0.05),
                user_share: Some(0.20),
                logical_processors: 4,
                cores: Some(vec![
                    CoreSample {
                        index: 1,
                        share: 0.5,
                    },
                    CoreSample {
                        index: 0,
                        share: 0.25,
                    },
                ]),
                cores_error: None,
                processes: Some(vec![ProcessSample {
                    pid: Some(100),
                    name: "alpha".to_string(),
                    cpu_share: Some(0.1),
                    working_set_bytes: Some(2048),
                    ..Default::default()
                }]),
                processes_error: None,
                error: None,
            },
            memory: MemorySnapshot {
                total_bytes: Some(1000),
                used_bytes: Some(400),
                available_bytes: Some(600),
                composition: Some(MemoryComposition {
                    committed_bytes: 500,
                    commit_limit_bytes: 2000,
                    cached_bytes: 300,
                    kernel_paged_bytes: 100,
                    kernel_nonpaged_bytes: 50,
                    process_count: 10,
                    thread_count: 20,
                    handle_count: 30,
                }),
                error: None,
                composition_error: None,
            },
            gpu: GpuSnapshot {
                adapter_name: Some("Test Adapter".to_string()),
                adapter_error: None,
                adapters: Some(vec![GpuAdapterSample {
                    name: "Test Adapter".to_string(),
                    vendor_id: 0x1234,
                    device_id: 0x5678,
                    luid: 0x0000_0001_0000_0002,
                    is_discrete: Some(true),
                    dedicated_video_memory_bytes: 1024,
                    shared_system_memory_bytes: 2048,
                    vram_used_bytes: Some(256),
                    vram_budget_bytes: Some(512),
                    shared_usage_bytes: Some(128),
                    max_engine_share: Some(0.4),
                }]),
                adapters_error: None,
                vram_share: Some(0.5),
                vram_used_bytes: Some(500),
                vram_budget_bytes: Some(1000),
                vram_error: None,
                engines: Some(vec![GpuEngineSample {
                    key: "engine-a".to_string(),
                    label: "3D".to_string(),
                    share: 0.4,
                }]),
                engines_error: None,
                processes: Some(vec![GpuProcessSample {
                    pid: 100,
                    name: "alpha".to_string(),
                    share: 0.4,
                }]),
                processes_error: None,
            },
            storage: StorageSnapshot {
                activity_share: Some(0.3),
                read_bytes_per_second: Some(1024.0),
                write_bytes_per_second: Some(2048.0),
                counters_error: None,
                drives: Some(vec![DriveSample {
                    letter: "C:".to_string(),
                    kind: DriveKind::Fixed,
                    total_bytes: Some(1000),
                    free_bytes: Some(400),
                    used_bytes: Some(600),
                    error: None,
                }]),
                drives_error: None,
                physical_disks: None,
                volume_disks: None,
                physical_disks_error: None,
            },
            network: NetworkSnapshot {
                adapters: Some(vec![
                    NetworkAdapterSample {
                        id: 1,
                        alias: "Wi-Fi".to_string(),
                        description: "Test Wi-Fi adapter".to_string(),
                        oper_up: true,
                        connected: true,
                        receive_link_speed_bps: 520_000_000,
                        transmit_link_speed_bps: 520_000_000,
                        receive_rate_bytes_per_second: Some(1024.0),
                        transmit_rate_bytes_per_second: Some(512.0),
                        received_bytes_total: 4096,
                        sent_bytes_total: 2048,
                    },
                    NetworkAdapterSample {
                        id: 2,
                        alias: "Bluetooth".to_string(),
                        description: "Bluetooth PAN".to_string(),
                        ..Default::default()
                    },
                ]),
                error: None,
            },
            power: PowerSnapshot {
                ac_online: Some(false),
                battery_present: Some(true),
                charging: Some(false),
                percent: Some(50.0),
                rate_watts: Some(12.5),
                remaining_seconds: Some(3600.0),
                full_charge_capacity_mwh: Some(50_000.0),
                design_capacity_mwh: None,
                cycle_count: None,
                error: None,
            },
            npu: NpuSnapshot {
                present: true,
                utilization_share: Some(0.25),
                dedicated_memory_bytes: Some(0),
                shared_memory_bytes: Some(8192),
                error: None,
                ..NpuSnapshot::default()
            },
        }
    }

    #[test]
    fn npu_is_a_separate_metric_family_and_records_live_entries() {
        let snapshot = sample_snapshot(100);
        let bundle = TelemetryCollector::new().update(snapshot, 100);

        let utilization = bundle
            .metric(TelemetryPage::Npu, ids::NPU_UTILIZATION)
            .expect("NPU utilization");
        assert_eq!(utilization.provenance(), Provenance::Live);
        assert_eq!(utilization.value.value, 25.0);
        let dedicated = bundle
            .metric(TelemetryPage::Npu, ids::NPU_MEMORY_DEDICATED)
            .expect("NPU dedicated memory");
        assert_eq!(dedicated.value.value, 0.0);
        let shared = bundle
            .metric(TelemetryPage::Npu, ids::NPU_MEMORY_SHARED)
            .expect("NPU shared memory");
        assert_eq!(shared.value.value, 8192.0);

        assert!(bundle
            .metric(TelemetryPage::Gpu, ids::NPU_UTILIZATION)
            .is_none());
        assert_eq!(bundle.npu.name, "NPU");
        assert!(bundle.npu.present);
        assert!(bundle.npu.dedicated_memory.is_available());
        assert!(bundle.npu.shared_memory.is_available());

        let hints = bundle.history_hints();
        assert!(hints.live_metrics.contains(&ids::NPU_UTILIZATION));
        assert!(hints.live_metrics.contains(&ids::NPU_MEMORY_DEDICATED));
        assert!(hints.live_metrics.contains(&ids::NPU_MEMORY_SHARED));
    }

    #[test]
    fn missing_npu_reports_unavailable_metrics_with_reason() {
        let snapshot = sample_snapshot(100);
        let mut snapshot = snapshot;
        snapshot.npu = NpuSnapshot::default();
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(!bundle.npu.present);
        for id in [
            ids::NPU_UTILIZATION,
            ids::NPU_MEMORY_DEDICATED,
            ids::NPU_MEMORY_SHARED,
        ] {
            let entry = bundle
                .metric(TelemetryPage::Npu, id)
                .expect("NPU metric entry");
            assert_eq!(entry.provenance(), Provenance::Unavailable);
            assert!(entry.reason().is_some());
        }
        assert!(!bundle
            .history_hints()
            .live_metrics
            .contains(&ids::NPU_UTILIZATION));
    }

    #[test]
    fn npu_device_details_and_capacities_come_from_os_facts_only() {
        use norlith_platform::npu::NpuDeviceFacts;

        let mut snapshot = sample_snapshot(100);
        snapshot.npu.device = Some(NpuDeviceFacts {
            device_name: Some("Generic Neural Device".to_string()),
            driver_version: Some("1.2.3.4".to_string()),
            driver_provider: Some("Provider".to_string()),
            dedicated_adapter_memory_bytes: Some(1024),
            dedicated_system_memory_bytes: Some(2048),
            shared_system_memory_bytes: Some(1_000_000),
            ..NpuDeviceFacts::default()
        });
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert_eq!(bundle.npu.name, "Generic Neural Device");
        assert_eq!(bundle.npu.dedicated_capacity_bytes, Some(3072));
        assert_eq!(bundle.npu.shared_capacity_bytes, Some(1_000_000));
        let mut labels: Vec<&str> = Vec::new();
        for row in &bundle.npu.device_details {
            labels.push(row.label);
        }
        assert_eq!(labels, vec!["Device", "Driver version", "Provider"]);
        for omitted in ["Driver date", "Location", "Hardware ID", "Instance ID"] {
            let mut present = false;
            for row in &bundle.npu.device_details {
                if row.label == omitted {
                    present = true;
                }
            }
            assert!(!present, "{omitted} should be omitted when absent");
        }
    }

    #[test]
    fn npu_device_without_dxcore_facts_keeps_details_without_invented_capacity() {
        use norlith_platform::npu::NpuDeviceFacts;

        let mut snapshot = sample_snapshot(100);
        snapshot.npu = NpuSnapshot {
            device: Some(NpuDeviceFacts {
                hardware_id: Some("PCI\\VEN_1234&DEV_5678".to_string()),
                dedicated_adapter_memory_bytes: Some(512),
                ..NpuDeviceFacts::default()
            }),
            error: Some("Live counters are unavailable.".to_string()),
            utilization_error: Some("Live counters are unavailable.".to_string()),
            ..NpuSnapshot::default()
        };
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(bundle.npu.present);
        assert_eq!(bundle.npu.name, "NPU");
        assert_eq!(bundle.npu.dedicated_capacity_bytes, Some(512));
        assert_eq!(bundle.npu.shared_capacity_bytes, None);
        assert_eq!(bundle.npu.device_details.len(), 1);
        assert_eq!(bundle.npu.device_details[0].label, "Hardware ID");
        assert_eq!(bundle.npu.device_details[0].value, "PCI\\VEN_1234&DEV_5678");
        assert!(!bundle.npu.utilization.is_available());
        assert!(!bundle.npu.dedicated_memory.is_available());
        assert!(!bundle.npu.shared_memory.is_available());
        let reason = bundle.npu.unavailable_reason.as_deref();
        assert_eq!(reason, Some("Live counters are unavailable."));
    }

    #[test]
    fn discrete_gpu_section_keeps_only_classified_discrete_adapters_in_order() {
        let mut snapshot = sample_snapshot(100);
        let base = snapshot.gpu.adapters.as_ref().unwrap()[0].clone();
        let mut integrated = base.clone();
        integrated.name = "Integrated Test Adapter".to_string();
        integrated.is_discrete = Some(false);
        integrated.luid = 3;
        let mut unknown = base.clone();
        unknown.name = "Unknown Test Adapter".to_string();
        unknown.is_discrete = None;
        unknown.luid = 4;
        let mut second_discrete = base.clone();
        second_discrete.name = "Second Test Adapter".to_string();
        second_discrete.luid = 5;
        snapshot.gpu.adapters = Some(vec![
            base,
            integrated,
            unknown,
            second_discrete,
        ]);
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(bundle.discrete_gpu.present());
        let names: Vec<&str> = bundle
            .discrete_gpu
            .adapters
            .iter()
            .map(|adapter| adapter.name.as_str())
            .collect();
        assert_eq!(names, vec!["Test Adapter", "Second Test Adapter"]);
        assert_eq!(bundle.discrete_gpu.primary_name(), Some("Test Adapter"));
        let primary = bundle.discrete_gpu.primary().expect("primary adapter");
        assert_eq!(primary.luid, 0x0000_0001_0000_0002);
        assert_eq!(primary.is_discrete, Some(true));
        assert_eq!(primary.vram_used_bytes, Some(256));
        assert_eq!(primary.vram_budget_bytes, Some(512));
        assert_eq!(primary.shared_usage_bytes, Some(128));
        assert_eq!(primary.max_engine_share, Some(0.4));
    }

    #[test]
    fn discrete_gpu_section_hides_unknown_and_integrated_and_falls_back_for_empty_name() {
        let mut snapshot = sample_snapshot(100);
        let base = snapshot.gpu.adapters.as_ref().unwrap()[0].clone();
        let mut unknown = base.clone();
        unknown.name = "Unknown Test Adapter".to_string();
        unknown.is_discrete = None;
        let mut integrated = base.clone();
        integrated.name = "Integrated Test Adapter".to_string();
        integrated.is_discrete = Some(false);
        snapshot.gpu.adapters = Some(vec![unknown, integrated]);
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(!bundle.discrete_gpu.present());
        assert_eq!(bundle.discrete_gpu.primary_name(), None);

        let mut snapshot = sample_snapshot(100);
        let mut unnamed = snapshot.gpu.adapters.as_ref().unwrap()[0].clone();
        unnamed.name = "   ".to_string();
        snapshot.gpu.adapters = Some(vec![unnamed]);
        let bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(bundle.discrete_gpu.present());
        assert_eq!(bundle.discrete_gpu.primary_name(), Some("Discrete GPU"));
    }

    #[test]
    fn battery_health_reports_worn_capacity_below_full_health() {
        assert!((battery_health_percent(42_000.0, 60_000.0) - 70.0).abs() < 1e-4);
        assert_eq!(battery_health_percent(66_000.0, 60_000.0), 100.0);
        assert_eq!(battery_health_percent(0.0, 60_000.0), 0.0);
    }

    #[test]
    fn network_metrics_aggregate_active_adapters_and_keep_disconnected_rows() {
        let bundle = TelemetryCollector::new().update(sample_snapshot(100), 100);
        let receive = bundle
            .metric(TelemetryPage::Network, ids::NETWORK_RECEIVE_RATE)
            .expect("receive rate");
        assert_eq!(receive.value.value, 1024.0);
        let send = bundle
            .metric(TelemetryPage::Network, ids::NETWORK_SEND_RATE)
            .expect("send rate");
        assert_eq!(send.value.value, 512.0);
        let received = bundle
            .metric(TelemetryPage::Network, ids::NETWORK_RECEIVED_TOTAL)
            .expect("received total");
        assert_eq!(received.value.value, 4096.0);
        assert_eq!(bundle.network.adapters.len(), 2);
        assert_eq!(bundle.network.adapters[0].alias, "Wi-Fi");
        assert_eq!(bundle.network.adapters[0].status, "Connected");
        assert_eq!(bundle.network.adapters[1].status, "Disconnected");
    }

    #[test]
    fn runner_telemetry_sources_report_per_source_counts() {
        let mut sampler = crate::sampler::Sampler::new();
        let _ = sampler.sample();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let mut collector = TelemetryCollector::new();
        let bundle = collector.collect(&mut sampler);

        let mut total = 0usize;
        for page in TelemetryPage::ALL {
            let metrics = bundle.page(page);
            let mut live = 0usize;
            let mut unavailable = 0usize;
            let mut estimate = 0usize;
            let mut preview = 0usize;
            let mut history = 0usize;
            for (_id, entry) in metrics.metrics.iter() {
                match entry.provenance() {
                    Provenance::Live => live += 1,
                    Provenance::Unavailable => unavailable += 1,
                    Provenance::Estimate => estimate += 1,
                    Provenance::Preview => preview += 1,
                    Provenance::History => history += 1,
                }
            }
            println!(
                "telemetry: source={} metrics={} live={} unavailable={} estimate={} preview={} history={}",
                page.id(),
                metrics.metrics.len(),
                live,
                unavailable,
                estimate,
                preview,
                history
            );
            assert!(!metrics.metrics.is_empty(), "{} has no metrics", page.id());
            assert_eq!(preview, 0, "{} invented preview data", page.id());
            assert_eq!(history, 0, "{} reported stored history as live", page.id());
            assert_eq!(live + unavailable + estimate, metrics.metrics.len());
            total += metrics.metrics.len();
        }
        assert!(total >= 30, "runner telemetry exposed only {total} metrics");
        assert!(bundle.metric(TelemetryPage::Cpu, ids::CPU_TOTAL).is_some());
        assert!(bundle
            .metric(TelemetryPage::Memory, ids::MEMORY_TOTAL)
            .is_some());
        assert!(bundle
            .metric(TelemetryPage::Storage, ids::DISK_ACTIVITY)
            .is_some());
    }

    #[test]
    fn live_bundle_carries_live_provenance_and_timestamp() {
        let snapshot = sample_snapshot(100);
        let mut collector = TelemetryCollector::new();
        let bundle = collector.update(snapshot, 100);

        let total = bundle.metric(TelemetryPage::Cpu, ids::CPU_TOTAL).unwrap();
        assert_eq!(total.provenance(), Provenance::Live);
        assert_eq!(total.value.value, 25.0);
        assert_eq!(total.captured_at, 100);
        assert!(!total.stale);
        assert_eq!(total.reason(), None);

        let cores = &bundle.cpu.cores;
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[0].index, 0);
        assert_eq!(cores[0].utilization.value.value, 25.0);
        assert_eq!(cores[1].index, 1);
        assert_eq!(cores[1].utilization.value.value, 50.0);
        assert_eq!(bundle.cpu.max_core.value.value, 50.0);
    }

    #[test]
    fn invalid_core_reading_keeps_its_slot_and_is_unavailable() {
        let mut snapshot = sample_snapshot(100);
        snapshot.cpu.logical_processors = 3;
        snapshot.cpu.cores = Some(vec![
            CoreSample {
                index: 2,
                share: 0.25,
            },
            CoreSample {
                index: 0,
                share: 0.5,
            },
            CoreSample {
                index: 1,
                share: f32::NAN,
            },
        ]);
        let mut collector = TelemetryCollector::new();
        let bundle = collector.update(snapshot, 100);

        let cores = &bundle.cpu.cores;
        assert_eq!(cores.len(), 3);
        assert_eq!(
            cores.iter().map(|core| core.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(cores[0].utilization.provenance(), Provenance::Live);
        assert_eq!(cores[0].utilization.value.value, 50.0);
        assert_eq!(cores[1].utilization.provenance(), Provenance::Unavailable);
        assert_eq!(cores[1].utilization.value.display_value(), UNAVAILABLE_TEXT);
        assert!(cores[1].utilization.reason().is_some());
        assert_eq!(cores[2].utilization.provenance(), Provenance::Live);
        assert_eq!(cores[2].utilization.value.value, 25.0);
        assert_eq!(bundle.cpu.max_core.value.value, 50.0);
    }

    #[test]
    fn missing_counters_are_unavailable_with_reasons_not_zero() {
        let snapshot = MachineSnapshot {
            captured_at_unix: 10,
            ..MachineSnapshot::default()
        };
        let bundle = TelemetryCollector::new().update(snapshot, 10);

        for id in [
            ids::CPU_TOTAL,
            ids::CPU_KERNEL,
            ids::CPU_USER,
            ids::MEMORY_TOTAL,
            ids::GPU_ENGINE_MAX,
            ids::GPU_VRAM_USED,
            ids::NPU_UTILIZATION,
            ids::NPU_MEMORY_DEDICATED,
            ids::NPU_MEMORY_SHARED,
            ids::DISK_ACTIVITY,
            ids::DISK_TOTAL,
            ids::BATTERY_PERCENT,
            ids::BATTERY_HEALTH,
            ids::BATTERY_CYCLE_COUNT,
        ] {
            let entry = bundle
                .pages
                .iter()
                .find_map(|page| page.metric(id))
                .unwrap_or_else(|| panic!("{id} is missing from every page"));
            assert_eq!(entry.provenance(), Provenance::Unavailable, "{id}");
            assert!(entry.reason().is_some(), "{id} needs a reason");
            assert!(
                !entry.value.value.is_finite(),
                "{id} must not invent a number"
            );
        }
        assert!(bundle.cpu.cores.is_empty());
        assert!(bundle.cpu.cores_unavailable_reason.is_some());
        assert!(bundle.gpu.engines.is_empty());
        assert!(bundle.gpu.engines_unavailable_reason.is_some());
        assert!(bundle.storage.drives.is_empty());
        assert!(bundle.storage.drives_unavailable_reason.is_some());
    }

    #[test]
    fn stale_snapshots_mark_live_entries_and_explain_why() {
        let snapshot = sample_snapshot(100);
        let bundle = TelemetryCollector::new()
            .with_stale_after_seconds(15)
            .update(snapshot, 130);

        assert!(bundle.stale);
        let total = bundle.metric(TelemetryPage::Cpu, ids::CPU_TOTAL).unwrap();
        assert_eq!(total.provenance(), Provenance::Live);
        assert!(total.stale);
        assert_eq!(
            total.reason(),
            Some("The reading is older than 15 seconds.")
        );
        assert!(!total.is_live());
        assert_eq!(bundle.battery.remaining.provenance(), Provenance::Estimate);
        assert!(bundle.battery.remaining.stale);
        assert!(bundle.is_stale_at(130));

        let hints = bundle.history_hints();
        assert!(hints.live_metrics.is_empty());
        assert_eq!(hints.lifetime_note, LIFETIME_NOTE);
    }

    #[test]
    fn battery_estimate_is_smoothed_through_core_and_unsupported_fields_are_unavailable() {
        let snapshot = sample_snapshot(100);
        let mut collector = TelemetryCollector::new();
        let bundle = collector.update(snapshot, 100);

        let percent = bundle.metric(TelemetryPage::Battery, ids::BATTERY_PERCENT);
        assert_eq!(percent.unwrap().provenance(), Provenance::Live);
        assert_eq!(percent.unwrap().value.value, 50.0);

        let remaining = bundle.metric(TelemetryPage::Battery, ids::BATTERY_REMAINING);
        assert_eq!(remaining.unwrap().provenance(), Provenance::Estimate);
        assert_eq!(remaining.unwrap().value.value, 120.0);

        let health = bundle.metric(TelemetryPage::Battery, ids::BATTERY_HEALTH);
        assert_eq!(health.unwrap().provenance(), Provenance::Unavailable);
        assert!(health.unwrap().reason().is_some());

        let cycle = bundle.metric(TelemetryPage::Battery, ids::BATTERY_CYCLE_COUNT);
        assert_eq!(cycle.unwrap().provenance(), Provenance::Unavailable);
        assert!(cycle
            .unwrap()
            .reason()
            .unwrap_or_default()
            .contains("Cycle count"));

        let full = bundle.metric(TelemetryPage::Battery, ids::BATTERY_FULL_CAPACITY);
        assert_eq!(full.unwrap().provenance(), Provenance::Live);
        assert_eq!(full.unwrap().value.display_value(), "50.0 Wh");

        let design = bundle.metric(TelemetryPage::Battery, ids::BATTERY_DESIGN_CAPACITY);
        assert_eq!(design.unwrap().provenance(), Provenance::Unavailable);
        assert!(design.unwrap().reason().is_some());
    }

    #[test]
    fn desktop_without_battery_reports_no_battery_reasons() {
        let snapshot = MachineSnapshot {
            captured_at_unix: 50,
            power: PowerSnapshot {
                ac_online: Some(true),
                battery_present: Some(false),
                charging: None,
                percent: None,
                rate_watts: None,
                remaining_seconds: None,
                full_charge_capacity_mwh: None,
                design_capacity_mwh: None,
                cycle_count: None,
                error: None,
            },
            ..MachineSnapshot::default()
        };
        let bundle = TelemetryCollector::new().update(snapshot, 50);

        assert_eq!(bundle.battery.ac.value.display_value(), "Plugged in");
        for entry in [
            &bundle.battery.percent,
            &bundle.battery.rate,
            &bundle.battery.full_capacity,
            &bundle.battery.design_capacity,
            &bundle.battery.health,
        ] {
            assert_eq!(entry.provenance(), Provenance::Unavailable);
            assert_eq!(entry.reason(), Some("No battery."));
        }
        assert_eq!(
            bundle.battery.remaining.provenance(),
            Provenance::Unavailable
        );
        assert!(bundle.battery.remaining.reason().is_some());
    }

    #[test]
    fn preview_series_stays_preview_and_out_of_history_hints() {
        let snapshot = sample_snapshot(100);
        let mut bundle = TelemetryCollector::new().update(snapshot, 100);
        assert!(!bundle.has_preview_data());

        let spec = PreviewSpec::new(MetricId("gpu.usage"), MetricUnit::Percent, 0.0, 100.0, 16);
        let series = bundle.page_mut(TelemetryPage::Gpu).add_preview(spec);
        assert_eq!(series.provenance, Provenance::Preview);
        assert!(!series.provenance.is_live());
        assert!(bundle.has_preview_data());

        let hints = bundle.history_hints();
        assert!(hints.preview_metrics.contains(&MetricId("gpu.usage")));
        assert!(!hints.live_metrics.contains(&MetricId("gpu.usage")));
        assert!(hints.live_metrics.contains(&ids::CPU_TOTAL));
    }

    #[test]
    fn summary_drive_prefers_c_then_fixed_then_first() {
        let fixed = DriveSample {
            letter: "D:".to_string(),
            kind: DriveKind::Fixed,
            ..DriveSample::default()
        };
        let optical = DriveSample {
            letter: "E:".to_string(),
            kind: DriveKind::CdRom,
            ..DriveSample::default()
        };
        let c = DriveSample {
            letter: "C:".to_string(),
            kind: DriveKind::Fixed,
            ..DriveSample::default()
        };

        let drives = vec![optical.clone(), fixed.clone(), c.clone()];
        assert_eq!(
            summary_drive(&drives).map(|drive| drive.letter.as_str()),
            Some("C:")
        );

        let drives = vec![optical.clone(), fixed.clone()];
        assert_eq!(
            summary_drive(&drives).map(|drive| drive.letter.as_str()),
            Some("D:")
        );

        let drives = vec![optical];
        assert_eq!(
            summary_drive(&drives).map(|drive| drive.letter.as_str()),
            Some("E:")
        );
        assert!(summary_drive(&[]).is_none());
    }

    #[test]
    fn processes_group_by_name_and_sort_by_working_set_and_gpu_share() {
        let mut snapshot = sample_snapshot(100);
        snapshot.cpu.processes = Some(vec![
            ProcessSample {
                pid: Some(1),
                name: "small".to_string(),
                cpu_share: Some(0.5),
                working_set_bytes: Some(100),
                ..Default::default()
            },
            ProcessSample {
                pid: Some(2),
                name: "large".to_string(),
                cpu_share: Some(0.1),
                working_set_bytes: Some(900),
                ..Default::default()
            },
        ]);
        snapshot.gpu.processes = Some(vec![GpuProcessSample {
            pid: 2,
            name: "large".to_string(),
            share: 0.75,
        }]);

        let bundle = TelemetryCollector::new().update(snapshot, 100);
        let names: Vec<&str> = bundle
            .memory
            .top_processes
            .iter()
            .map(|process| process.name.as_str())
            .collect();
        assert_eq!(names, vec!["large", "small"]);
        assert_eq!(bundle.gpu.top_processes.len(), 1);
        assert_eq!(bundle.gpu.top_processes[0].name, "large");
        assert_eq!(bundle.gpu.top_processes[0].gpu.value.value, 75.0);
        assert_eq!(bundle.cpu.top_processes[0].name, "small");
        assert_eq!(bundle.cpu.top_processes[0].cpu.value.value, 50.0);
    }
}
