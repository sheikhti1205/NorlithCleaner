//! Live machine readings for the rail: CPU, GPU, memory and disk.
//!
//! CPU, memory and disk capacity come from the kernel calls; GPU engine usage,
//! disk activity and disk read/write rates come from Performance Data Helper
//! counters, so the rings reflect what the machine is doing now rather than a
//! usage share that barely moves.

use std::mem::size_of;

use windows::core::{w, Interface};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
    DXGI_QUERY_VIDEO_MEMORY_INFO,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use crate::rail_paint::{CardMetric, CardRow};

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

/// One sample: the four ring values and the text of each ring's card.
#[derive(Clone, PartialEq)]
pub struct Readings {
    pub values: [f32; 4],
    pub cards: [CardMetric; 4],
}

/// CPU, GPU, memory and disk share, each 0..=1, in the rail's order.
pub struct Sampler {
    last_idle: u64,
    last_kernel: u64,
    last_user: u64,
    cpu: f32,
    kernel_busy: f32,
    user_share: f32,
    query: PdhQuery,
    disk_time: PdhCounter,
    disk_read: PdhCounter,
    disk_write: PdhCounter,
    gpu: PdhCounter,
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
            query: 0,
            disk_time: 0,
            disk_read: 0,
            disk_write: 0,
            gpu: 0,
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
                let _ = PdhCollectQueryData(query);
            }
        }
        sampler
    }

    /// Refreshes and returns the readings.
    pub fn sample(&mut self) -> Readings {
        let mut user = 0.0_f32;
        let mut kernel_busy = 0.0_f32;
        if let Some((idle, kernel, user_ticks)) = cpu_times() {
            let delta_idle = idle.saturating_sub(self.last_idle);
            let delta_kernel = kernel.saturating_sub(self.last_kernel);
            let delta_user = user_ticks.saturating_sub(self.last_user);
            let total = delta_kernel + delta_user;
            if total > 0 {
                let busy = total.saturating_sub(delta_idle);
                self.cpu = (busy as f64 / total as f64).clamp(0.0, 1.0) as f32;
                let busy_kernel = delta_kernel.saturating_sub(delta_idle);
                self.kernel_busy = (busy_kernel as f64 / total as f64).clamp(0.0, 1.0) as f32;
                self.user_share = (delta_user as f64 / total as f64).clamp(0.0, 1.0) as f32;
            }
            self.last_idle = idle;
            self.last_kernel = kernel;
            self.last_user = user_ticks;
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
        ];

        Readings {
            values: [self.cpu, gpu_share, memory_share, disk_activity],
            cards,
        }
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
    /// counter (one item per process and engine).
    fn gpu_utilization(&self) -> Option<f32> {
        if self.gpu == 0 {
            return None;
        }
        unsafe {
            let mut size = 0u32;
            let mut count = 0u32;
            let mut status = PdhGetFormattedCounterArrayW(
                self.gpu,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                std::ptr::null_mut(),
            );
            if status != PDH_MORE_DATA || size == 0 || count == 0 {
                return None;
            }
            let words = (size as usize).div_ceil(8);
            let mut buffer: Vec<u64> = vec![0; words];
            let mut filled = count;
            status = PdhGetFormattedCounterArrayW(
                self.gpu,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut filled,
                buffer.as_mut_ptr() as *mut PdhItem,
            );
            if status != 0 {
                return None;
            }
            let capacity = (size as usize) / size_of::<PdhItem>();
            let items = std::slice::from_raw_parts(
                buffer.as_ptr() as *const PdhItem,
                (filled as usize).min(capacity),
            );
            busiest_engine_share(items)
        }
    }
}

/// The busiest GPU engine's utilization share, 0..=1, from a formatted GPU
/// Engine counter array: each item is one process's reading for one engine.
///
/// Items are summed per engine before the busiest is chosen, because one engine
/// reports one item per process. Items whose instance name is missing or is not
/// a GPU Engine instance are skipped rather than counted, so an unrecognised
/// shape cannot inflate the reading.
fn busiest_engine_share(items: &[PdhItem]) -> Option<f32> {
    let mut engines: Vec<(String, f64)> = Vec::new();
    for item in items {
        if item.value.status > 1 || !item.value.double_value.is_finite() {
            continue;
        }
        let Some(name) = item_name(item) else {
            continue;
        };
        let Some(key) = engine_key(&name) else {
            continue;
        };
        match engines.iter_mut().find(|(known, _)| known.as_str() == key) {
            Some((_, total)) => *total += item.value.double_value,
            None => engines.push((key.to_owned(), item.value.double_value)),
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
    use super::{busiest_engine_share, PdhItem, PdhValue};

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
}
