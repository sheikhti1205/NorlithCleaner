//! Live machine readings for the rail: CPU, GPU, memory and disk.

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

/// CPU, GPU, memory and disk share, each 0..=1, in the rail's order.
pub struct Sampler {
    last_idle: u64,
    last_kernel: u64,
    last_user: u64,
    cpu: f32,
}

fn filetime_ticks(value: &FILETIME) -> u64 {
    ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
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
        };
        if let Some((idle, kernel, user)) = cpu_times() {
            sampler.last_idle = idle;
            sampler.last_kernel = kernel;
            sampler.last_user = user;
        }
        sampler
    }

    /// Refreshes and returns the readings as shares in 0..=1.
    pub fn sample(&mut self) -> [f32; 4] {
        if let Some((idle, kernel, user)) = cpu_times() {
            let delta_idle = idle.saturating_sub(self.last_idle);
            let delta_kernel = kernel.saturating_sub(self.last_kernel);
            let delta_user = user.saturating_sub(self.last_user);
            let total = delta_kernel + delta_user;
            if total > 0 {
                let busy = total.saturating_sub(delta_idle);
                self.cpu = (busy as f64 / total as f64).clamp(0.0, 1.0) as f32;
            }
            self.last_idle = idle;
            self.last_kernel = kernel;
            self.last_user = user;
        }
        [self.cpu, gpu_share(), memory_share(), disk_share()]
    }
}

fn memory_share() -> f32 {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return 0.0;
    }
    let used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
    (used as f64 / status.ullTotalPhys as f64).clamp(0.0, 1.0) as f32
}

fn disk_share() -> f32 {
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
        return 0.0;
    }
    let used = total.saturating_sub(free);
    (used as f64 / total as f64).clamp(0.0, 1.0) as f32
}

fn gpu_share() -> f32 {
    let result = (|| -> windows::core::Result<f32> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let adapter = unsafe { factory.EnumAdapters1(0)? };
        let adapter: IDXGIAdapter3 = adapter.cast()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)? };
        if info.Budget == 0 {
            return Ok(0.0);
        }
        Ok((info.CurrentUsage as f64 / info.Budget as f64).clamp(0.0, 1.0) as f32)
    })();
    result.unwrap_or(0.0)
}
