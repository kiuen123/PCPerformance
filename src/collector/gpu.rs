use crate::buffer::store::MetricStore;
use crate::utils::{DataPoint, GpuInfo, GpuVendor};
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
#[cfg(target_os = "windows")]
use std::collections::HashMap;

/// GPU collector structure managing NVML context and fallback mechanisms.
pub struct GpuCollector {
    nvml: Option<Nvml>,
    device_count: u32,
    fallback_gpus: Vec<GpuInfo>,
    #[cfg(target_os = "windows")]
    adapter_luids: Vec<String>,
    #[cfg(target_os = "windows")]
    shared_pdh: PdhGpuSharedCollector,
}

impl GpuCollector {
    /// Initialize GPU collector. Handles NVIDIA NVML and falls back to DXGI for others.
    pub fn new() -> Self {
        // Try to initialize NVML for NVIDIA GPUs
        let nvml = Nvml::init().ok();
        let mut device_count = 0;
        if let Some(ref n) = nvml {
            if let Ok(count) = n.device_count() {
                device_count = count;
            }
        }

        let mut fallback_gpus = Vec::new();

        // If no NVIDIA GPUs or NVML failed, try to query other GPUs via DXGI on Windows
        #[cfg(target_os = "windows")]
        {
            if device_count == 0 {
                fallback_gpus = query_dxgi_gpus_with_luid()
                    .into_iter()
                    .map(|(info, _)| info)
                    .collect();
            }
        }

        Self {
            nvml,
            device_count,
            fallback_gpus,
            #[cfg(target_os = "windows")]
            adapter_luids: Vec::new(),
            #[cfg(target_os = "windows")]
            shared_pdh: PdhGpuSharedCollector::new(),
        }
    }

    /// Return count of GPUs detected.
    #[allow(dead_code)]
    pub fn device_count(&self) -> usize {
        if self.nvml.is_some() {
            self.device_count as usize
        } else {
            self.fallback_gpus.len()
        }
    }

    /// Get list of GPU information for UI static info and record DXGI adapter LUIDs for PDH lookup.
    pub fn get_gpu_info(&mut self) -> Vec<GpuInfo> {
        let mut list = Vec::new();
        #[cfg(target_os = "windows")]
        let dxgi_list = query_dxgi_gpus_with_luid();
        #[cfg(target_os = "windows")]
        let mut luids = Vec::new();

        if let Some(ref nvml) = self.nvml {
            for i in 0..self.device_count {
                if let Ok(device) = nvml.device_by_index(i) {
                    let name = device.name().unwrap_or_else(|_| format!("NVIDIA GPU #{}", i));
                    let vram = device.memory_info().map(|m| m.total).unwrap_or(0);
                    #[cfg(target_os = "windows")]
                    let (shared_total, luid) = {
                        let nl = name.to_lowercase();
                        dxgi_list
                            .iter()
                            .find(|(d, _)| {
                                let dl = d.name.to_lowercase();
                                !dl.is_empty() && (dl.contains(&nl) || nl.contains(&dl))
                            })
                            .or_else(|| dxgi_list.get(i as usize))
                            .map(|(d, l)| (d.shared_ram_total_bytes, l.clone()))
                            .unwrap_or((0, String::new()))
                    };
                    #[cfg(not(target_os = "windows"))]
                    let shared_total = 0;

                    #[cfg(target_os = "windows")]
                    luids.push(luid);

                    list.push(GpuInfo {
                        name,
                        vendor: GpuVendor::Nvidia,
                        vram_total_bytes: vram,
                        shared_ram_total_bytes: shared_total,
                    });
                }
            }
        } else {
            #[cfg(target_os = "windows")]
            {
                for (info, luid) in dxgi_list {
                    luids.push(luid);
                    list.push(info);
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                list = self.fallback_gpus.clone();
            }
        }
        #[cfg(target_os = "windows")]
        {
            self.adapter_luids = luids;
        }
        list
    }

    /// Collect real-time GPU statistics.
    pub fn collect(&mut self, store: &mut MetricStore, time: f64, lhm_client: &crate::collector::lhm_client::LhmClient) {
        if let Some(ref nvml) = self.nvml {
            for i in 0..self.device_count {
                let idx = i as usize;
                if idx >= store.gpu_usage.len() {
                    continue;
                }
                
                if let Ok(device) = nvml.device_by_index(i) {
                    // 1. GPU Utilization (Core % & Memory controller %)
                    let usage_val = if let Ok(util) = device.utilization_rates() {
                        util.gpu as f64
                    } else {
                        0.0
                    };
                    store.gpu_usage[idx].push(DataPoint::new(time, usage_val));

                    // 2. VRAM usage
                    if let Ok(mem) = device.memory_info() {
                        store.gpu_vram_used[idx].push(DataPoint::new(time, mem.used as f64));
                    }

                    // 3. Temperature
                    if let Ok(temp) = device.temperature(TemperatureSensor::Gpu) {
                        store.gpu_temp[idx].push(DataPoint::new(time, temp as f64));
                    }

                    // 4. Power
                    if let Ok(power) = device.power_usage() {
                        store.gpu_power[idx].push(DataPoint::new(time, power as f64));
                    }

                    // 5. Clock (Graphics)
                    if let Ok(clock) = device.clock_info(Clock::Graphics) {
                        store.gpu_clock[idx].push(DataPoint::new(time, clock as f64));
                    }

                    // 6. Fan Speed
                    if let Ok(fan) = device.fan_speed(0) {
                        store.gpu_fan[idx].push(DataPoint::new(time, fan as f64));
                    }
                }
            }
        } else {
            // Fallback collector (AMD/Intel DXGI)
            #[cfg(target_os = "windows")]
            {
                collect_dxgi_vram(store, time, lhm_client);
            }
        }

        // System-wide Shared GPU Memory via Windows PDH (`\GPU Adapter Memory(*)\Shared Usage`)
        // (Unlike DXGI QueryVideoMemoryInfo, which only reports the current process's own usage.)
        #[cfg(target_os = "windows")]
        self.update_shared_ram(store);
    }

    #[cfg(target_os = "windows")]
    fn update_shared_ram(&mut self, store: &mut MetricStore) {
        let samples = self.shared_pdh.collect();
        for idx in 0..store.gpu_shared_used.len() {
            let val = self
                .adapter_luids
                .get(idx)
                .filter(|l| !l.is_empty())
                .and_then(|luid| samples.get(luid).copied())
                .unwrap_or(0);
            store.gpu_shared_used[idx] = val;
        }
    }
}

// ─── Windows PDH System-wide Shared GPU Memory ──────────────────────

#[cfg(target_os = "windows")]
struct PdhGpuSharedCollector {
    query: isize,
    counter: isize,
}

#[cfg(target_os = "windows")]
impl PdhGpuSharedCollector {
    fn new() -> Self {
        use windows::core::PCWSTR;
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhOpenQueryW};

        let mut query: isize = 0;
        let mut counter: isize = 0;
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == 0 {
                let path: Vec<u16> = "\\GPU Adapter Memory(*)\\Shared Usage\0"
                    .encode_utf16()
                    .collect();
                if PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) != 0 {
                    counter = 0;
                }
            }
        }
        Self { query, counter }
    }

    fn collect(&mut self) -> HashMap<String, u64> {
        use windows::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W,
            PDH_FMT_DOUBLE, PDH_MORE_DATA,
        };

        let mut result: HashMap<String, u64> = HashMap::new();
        if self.query == 0 || self.counter == 0 {
            return result;
        }

        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return result;
            }

            let mut buf_size: u32 = 0;
            let mut item_count: u32 = 0;
            let status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                None,
            );
            if status != PDH_MORE_DATA || buf_size == 0 {
                return result;
            }

            let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut raw = vec![0u64; (buf_size as usize + 7) / 8];
            let ptr = raw.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            let status2 = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                Some(ptr),
            );
            if status2 != 0 || item_count == 0 {
                return result;
            }

            let max_items = (raw.len() * 8) / item_size.max(1);
            let count = (item_count as usize).min(max_items);
            let items = std::slice::from_raw_parts(ptr, count);

            for item in items {
                if item.szName.is_null() {
                    continue;
                }
                let val = item.FmtValue.Anonymous.doubleValue;
                if !val.is_finite() || val < 0.0 {
                    continue;
                }
                let mut len = 0usize;
                let p = item.szName.0;
                while len < 256 && *p.add(len) != 0 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(p, len)).to_lowercase();
                // Normalize "luid_0x00000000_0x0000e706_phys_0" -> "luid_0x00000000_0x0000e706"
                let luid_key = match name.split_once("_phys_") {
                    Some((prefix, _)) => prefix.to_string(),
                    None => name,
                };
                let bytes = val as u64;
                let entry = result.entry(luid_key).or_insert(0);
                if bytes > *entry {
                    *entry = bytes;
                }
            }
        }
        result
    }
}

#[cfg(target_os = "windows")]
impl Drop for PdhGpuSharedCollector {
    fn drop(&mut self) {
        use windows::Win32::System::Performance::PdhCloseQuery;
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

// ─── Windows DXGI Fallback ──────────────────────────────────────────

#[cfg(target_os = "windows")]
fn query_dxgi_gpus_with_luid() -> Vec<(GpuInfo, String)> {
    #[allow(unused_imports)]
    use windows::core::Interface;
    #[allow(unused_imports)]
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory, IDXGIFactory, DXGI_ADAPTER_DESC};
    
    let mut gpus = Vec::new();
    
    unsafe {
        let factory: Result<IDXGIFactory, _> = CreateDXGIFactory();
        if let Ok(factory) = factory {
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters(i) {
                if let Ok(desc) = adapter.GetDesc() {
                    let name = String::from_utf16_lossy(&desc.Description)
                        .trim_matches(char::from(0))
                        .trim()
                        .to_string();
                        
                    // Skip Microsoft Basic Render Driver
                    if desc.VendorId != 0x1414 || desc.DeviceId != 0x8c {
                        let vendor = match desc.VendorId {
                            0x10DE => GpuVendor::Nvidia,
                            0x1002 | 0x1022 => GpuVendor::Amd,
                            0x8086 => GpuVendor::Intel,
                            _ => GpuVendor::Unknown,
                        };
                        let luid_key = format!(
                            "luid_0x{:08x}_0x{:08x}",
                            desc.AdapterLuid.HighPart as u32,
                            desc.AdapterLuid.LowPart
                        );
                        gpus.push((
                            GpuInfo {
                                name,
                                vendor,
                                vram_total_bytes: desc.DedicatedVideoMemory as u64,
                                shared_ram_total_bytes: desc.SharedSystemMemory as u64,
                            },
                            luid_key,
                        ));
                    }
                }
                i += 1;
            }
        }
    }
    gpus
}

#[cfg(target_os = "windows")]
fn collect_dxgi_vram(store: &mut MetricStore, time: f64, lhm_client: &crate::collector::lhm_client::LhmClient) {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory, IDXGIFactory, IDXGIAdapter3, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_QUERY_VIDEO_MEMORY_INFO,
    };
    
    let lhm_gpu_temp = lhm_client.get_gpu_temp().unwrap_or(0.0);
    let lhm_gpus = lhm_client.get_snapshot().gpus;

    unsafe {
        let factory: Result<IDXGIFactory, _> = CreateDXGIFactory();
        if let Ok(factory) = factory {
            let mut i = 0;
            let mut gpu_idx = 0;
            while let Ok(adapter) = factory.EnumAdapters(i) {
                // Skip Microsoft Basic Render Driver to stay aligned with query_dxgi_gpus_with_luid()
                let desc_opt = adapter.GetDesc().ok();
                let is_basic_render = desc_opt
                    .as_ref()
                    .map(|desc| desc.VendorId == 0x1414 && desc.DeviceId == 0x8c)
                    .unwrap_or(false);
                if is_basic_render {
                    i += 1;
                    continue;
                }
                let adapter_name = desc_opt
                    .as_ref()
                    .map(|desc| {
                        String::from_utf16_lossy(&desc.Description)
                            .trim_matches(char::from(0))
                            .trim()
                            .to_lowercase()
                    })
                    .unwrap_or_default();

                // Match corresponding LHM GPU sensor by name (or index fallback)
                let lhm_match = lhm_gpus
                    .iter()
                    .find(|g| !adapter_name.is_empty() && g.name.to_lowercase().contains(&adapter_name)
                        || !g.name.is_empty() && adapter_name.contains(&g.name.to_lowercase()))
                    .or_else(|| lhm_gpus.get(gpu_idx));

                // Try to cast to IDXGIAdapter3 to query video memory info
                let adapter3: Result<IDXGIAdapter3, _> = adapter.cast();
                if let Ok(adapter3) = adapter3 {
                    let mut mem_info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    if adapter3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem_info).is_ok() {
                        if gpu_idx < store.gpu_vram_used.len() {
                            store.gpu_vram_used[gpu_idx].push(DataPoint::new(time, mem_info.CurrentUsage as f64));
                            let usage = lhm_match.map(|g| g.load).unwrap_or(0.0);
                            let temp = lhm_match.map(|g| g.temp).filter(|v| *v > 0.0).unwrap_or(lhm_gpu_temp);
                            let power_mw = lhm_match.map(|g| g.power * 1000.0).unwrap_or(0.0);
                            let clock = lhm_match.map(|g| g.clock).unwrap_or(0.0);
                            let fan = lhm_match.map(|g| g.fan_pct).unwrap_or(0.0);
                            store.gpu_usage[gpu_idx].push(DataPoint::new(time, usage));
                            store.gpu_temp[gpu_idx].push(DataPoint::new(time, temp));
                            store.gpu_power[gpu_idx].push(DataPoint::new(time, power_mw));
                            store.gpu_clock[gpu_idx].push(DataPoint::new(time, clock));
                            store.gpu_fan[gpu_idx].push(DataPoint::new(time, fan));
                            gpu_idx += 1;
                        }
                    }
                }
                i += 1;
            }
        }
    }
}
