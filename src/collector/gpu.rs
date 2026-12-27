use crate::buffer::store::MetricStore;
use crate::collector::lhm_client::GpuSensor;
use crate::collector::{normalize_name, record_or_clear};
use crate::utils::{GpuInfo, GpuVendor};
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use std::collections::HashMap;

/// Identity of a GPU as reported by DXGI or NVML, used to pair the two.
struct GpuId {
    name: String,
    pci_bus: Option<u32>,
    /// PCI device ID (high word) and vendor ID (low word).
    pci_device: Option<u32>,
}

/// A GPU found through DXGI.
struct DxgiGpu {
    id: GpuId,
    info: GpuInfo,
    luid: String,
}

/// A monitored GPU; its position in the list is the index of its buffers in MetricStore.
struct Adapter {
    name: String,
    nvml_index: Option<u32>,
    /// DXGI LUID in the form used by PDH instance names; empty if unknown.
    luid: String,
}

/// One reading of a GPU. None means the value is currently unavailable.
#[derive(Default)]
pub struct GpuSample {
    usage: Option<f64>,
    vram_used: Option<f64>,
    temp: Option<f64>,
    power_mw: Option<f64>,
    clock: Option<f64>,
    fan: Option<f64>,
    shared_used: u64,
}

/// GPU collector structure managing NVML context, DXGI adapters and PDH memory counters.
pub struct GpuCollector {
    nvml: Option<Nvml>,
    adapters: Vec<Adapter>,
    memory_pdh: PdhGpuMemoryCollector,
}

impl GpuCollector {
    pub fn new() -> Self {
        Self {
            nvml: Nvml::init().ok(),
            adapters: Vec::new(),
            memory_pdh: PdhGpuMemoryCollector::new(),
        }
    }

    /// Detect all GPUs: every DXGI hardware adapter, with NVML attached to the NVIDIA ones,
    /// followed by NVML devices DXGI does not list (or all of them if DXGI is unavailable).
    pub fn detect_gpus(&mut self) -> Vec<GpuInfo> {
        let mut nvml_devices = Vec::new();
        if let Some(ref nvml) = self.nvml {
            for i in 0..nvml.device_count().unwrap_or(0) {
                if let Ok(device) = nvml.device_by_index(i) {
                    let pci = device.pci_info().ok();
                    let id = GpuId {
                        name: device.name().unwrap_or_else(|_| format!("NVIDIA GPU #{}", i)),
                        pci_bus: pci.as_ref().map(|p| p.bus),
                        pci_device: pci.as_ref().map(|p| p.pci_device_id),
                    };
                    let vram_total = device.memory_info().map(|m| m.total).unwrap_or(0);
                    nvml_devices.push((i, id, vram_total));
                }
            }
        }

        let dxgi_gpus = drop_mirrors(query_dxgi_gpus());
        let nvml_match = match_nvml(
            &dxgi_gpus.iter().map(|g| &g.id).collect::<Vec<_>>(),
            &nvml_devices.iter().map(|(_, id, _)| id).collect::<Vec<_>>(),
        );

        let mut list = Vec::new();
        self.adapters.clear();
        for (gpu, matched) in dxgi_gpus.into_iter().zip(&nvml_match) {
            let mut info = gpu.info;
            let nvml_device = matched.map(|m| &nvml_devices[m]);
            if let Some((_, _, vram_total)) = nvml_device {
                if *vram_total > 0 {
                    info.vram_total_bytes = *vram_total;
                }
            }
            self.adapters.push(Adapter {
                name: info.name.clone(),
                nvml_index: nvml_device.map(|(i, _, _)| *i),
                luid: gpu.luid,
            });
            list.push(info);
        }
        for (j, (i, id, vram_total)) in nvml_devices.into_iter().enumerate() {
            if nvml_match.contains(&Some(j)) {
                continue;
            }
            self.adapters.push(Adapter {
                name: id.name.clone(),
                nvml_index: Some(i),
                luid: String::new(),
            });
            list.push(GpuInfo {
                name: id.name,
                vendor: GpuVendor::Nvidia,
                vram_total_bytes: vram_total,
                shared_ram_total_bytes: 0,
            });
        }
        list
    }

    /// Read real-time statistics of every GPU, in the order returned by `detect_gpus`.
    pub fn sample(&mut self, lhm_gpus: &[GpuSensor], lhm_gpu_temp: Option<f64>) -> Vec<GpuSample> {
        let memory = self.memory_pdh.collect();
        let lhm_match = match_lhm(
            &self.adapters.iter().map(|a| normalize_name(&a.name)).collect::<Vec<_>>(),
            &lhm_gpus.iter().map(|g| normalize_name(&g.name)).collect::<Vec<_>>(),
        );

        let mut samples = Vec::with_capacity(self.adapters.len());
        for (adapter, matched) in self.adapters.iter().zip(lhm_match) {
            let mut sample = match adapter.nvml_index {
                Some(i) => self.sample_nvml(i),
                None => {
                    // LHM reports a missing temperature, power or clock as 0
                    let present = |v: f64| (v > 0.0).then_some(v);
                    let lhm = matched.map(|m| &lhm_gpus[m]);
                    // With a single GPU the overall LHM GPU temperature can only be this one's
                    let only_gpu_temp = lhm_gpu_temp.filter(|_| self.adapters.len() == 1);
                    GpuSample {
                        usage: lhm.and_then(|g| g.load),
                        vram_used: memory.dedicated.get(&adapter.luid).map(|v| *v as f64),
                        temp: lhm.and_then(|g| present(g.temp)).or(only_gpu_temp),
                        power_mw: lhm.and_then(|g| present(g.power * 1000.0)),
                        clock: lhm.and_then(|g| present(g.clock)),
                        fan: lhm.and_then(|g| g.fan_pct),
                        shared_used: 0,
                    }
                }
            };
            sample.shared_used = memory.shared.get(&adapter.luid).copied().unwrap_or(0);
            samples.push(sample);
        }
        samples
    }

    fn sample_nvml(&self, index: u32) -> GpuSample {
        let Some(device) = self.nvml.as_ref().and_then(|n| n.device_by_index(index).ok()) else {
            return GpuSample::default();
        };
        GpuSample {
            usage: device.utilization_rates().ok().map(|u| u.gpu as f64),
            vram_used: device.memory_info().ok().map(|m| m.used as f64),
            temp: device.temperature(TemperatureSensor::Gpu).ok().map(|v| v as f64),
            power_mw: device.power_usage().ok().map(|v| v as f64),
            clock: device.clock_info(Clock::Graphics).ok().map(|v| v as f64),
            fan: device.fan_speed(0).ok().map(|v| v as f64),
            shared_used: 0,
        }
    }
}

/// Record a GPU sample; metrics without a live value are cleared.
pub fn store_gpus(store: &mut MetricStore, samples: &[GpuSample], time: f64) {
    for (idx, s) in samples.iter().enumerate().take(store.gpu_usage.len()) {
        record_or_clear(&mut store.gpu_usage[idx], time, s.usage);
        record_or_clear(&mut store.gpu_vram_used[idx], time, s.vram_used);
        record_or_clear(&mut store.gpu_temp[idx], time, s.temp);
        record_or_clear(&mut store.gpu_power[idx], time, s.power_mw);
        record_or_clear(&mut store.gpu_clock[idx], time, s.clock);
        record_or_clear(&mut store.gpu_fan[idx], time, s.fan);
        store.gpu_shared_used[idx] = s.shared_used;
    }
}

/// Bus number Windows reports for adapters that are not PCI devices.
const NO_PCI_BUS: u32 = u32::MAX;

/// Virtual display drivers (remote desktop, screen streaming) add a second adapter that copies the
/// name and IDs of the real card but sits on no PCI bus. Keep only the real card.
fn drop_mirrors(mut gpus: Vec<DxgiGpu>) -> Vec<DxgiGpu> {
    let real: Vec<u32> = gpus
        .iter()
        .filter(|g| g.id.pci_bus.is_some_and(|b| b != NO_PCI_BUS))
        .filter_map(|g| g.id.pci_device)
        .collect();
    gpus.retain(|g| {
        g.id.pci_bus != Some(NO_PCI_BUS) || !g.id.pci_device.is_some_and(|d| real.contains(&d))
    });
    gpus
}

/// For each DXGI adapter, the position of its NVML device: matched by PCI bus, then by PCI device
/// ID, then by name. Each device is used once.
fn match_nvml(adapters: &[&GpuId], devices: &[&GpuId]) -> Vec<Option<usize>> {
    let same_bus = |a: &GpuId, d: &GpuId| a.pci_bus.is_some() && a.pci_bus == d.pci_bus;
    let same_device = |a: &GpuId, d: &GpuId| a.pci_device.is_some() && a.pci_device == d.pci_device;
    let same_name = |a: &GpuId, d: &GpuId| {
        let (a, d) = (normalize_name(&a.name), normalize_name(&d.name));
        !a.is_empty() && !d.is_empty() && (a.contains(&d) || d.contains(&a))
    };
    #[allow(clippy::type_complexity)]
    let rules: [&dyn Fn(&GpuId, &GpuId) -> bool; 3] = [&same_bus, &same_device, &same_name];

    let mut result = vec![None; adapters.len()];
    for rule in rules {
        for (i, adapter) in adapters.iter().enumerate() {
            if result[i].is_none() {
                result[i] = (0..devices.len())
                    .find(|&j| !result.contains(&Some(j)) && rule(adapter, devices[j]));
            }
        }
    }
    result
}

/// For each adapter, the position of its LHM GPU. Names must already be normalized.
/// Equal names are paired in order; a partial match only counts if it is unique on both sides.
fn match_lhm(adapters: &[String], sensors: &[String]) -> Vec<Option<usize>> {
    let mut exact: Vec<Option<usize>> = vec![None; adapters.len()];
    for (i, a) in adapters.iter().enumerate() {
        exact[i] = (0..sensors.len())
            .find(|&j| !a.is_empty() && *a == sensors[j] && !exact.contains(&Some(j)));
    }

    let similar = |i: usize, j: usize| {
        let (a, s) = (&adapters[i], &sensors[j]);
        exact[i].is_none()
            && !exact.contains(&Some(j))
            && !a.is_empty()
            && !s.is_empty()
            && (a.contains(s.as_str()) || s.contains(a.as_str()))
    };
    (0..adapters.len())
        .map(|i| {
            exact[i].or_else(|| {
                let mut candidates = (0..sensors.len()).filter(|&j| similar(i, j));
                let j = candidates.next()?;
                let unique = candidates.next().is_none()
                    && (0..adapters.len()).filter(|&k| similar(k, j)).count() == 1;
                unique.then_some(j)
            })
        })
        .collect()
}

// ─── Windows PDH System-wide GPU Memory ─────────────────────────────

/// System-wide GPU memory in use, by adapter LUID.
/// (Unlike DXGI QueryVideoMemoryInfo, which only reports the current process's own usage.)
#[derive(Default)]
struct GpuMemoryUsage {
    dedicated: HashMap<String, u64>,
    shared: HashMap<String, u64>,
}

/// Largest value per LUID: "luid_0x00000000_0x0000E706_phys_0" -> "luid_0x00000000_0x0000e706".
fn memory_by_luid(items: Vec<(String, f64)>) -> HashMap<String, u64> {
    let mut result: HashMap<String, u64> = HashMap::new();
    for (name, val) in items {
        let name = name.to_lowercase();
        let luid = name.split_once("_phys_").map_or(name.as_str(), |(prefix, _)| prefix);
        let entry = result.entry(luid.to_string()).or_insert(0);
        *entry = (*entry).max(val as u64);
    }
    result
}

#[cfg(windows)]
struct PdhGpuMemoryCollector {
    query: isize,
    dedicated: isize,
    shared: isize,
}

#[cfg(windows)]
impl PdhGpuMemoryCollector {
    fn new() -> Self {
        use windows::core::PCWSTR;
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhOpenQueryW};

        let mut query: isize = 0;
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                query = 0;
            }
        }
        let add_counter = |path: &str| {
            let mut counter: isize = 0;
            let path_w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
            if query == 0
                || unsafe { PdhAddEnglishCounterW(query, PCWSTR(path_w.as_ptr()), 0, &mut counter) } != 0
            {
                counter = 0;
            }
            counter
        };
        Self {
            query,
            dedicated: add_counter("\\GPU Adapter Memory(*)\\Dedicated Usage"),
            shared: add_counter("\\GPU Adapter Memory(*)\\Shared Usage"),
        }
    }

    fn collect(&mut self) -> GpuMemoryUsage {
        use crate::collector::gpu_proc::read_counter_array;
        use windows::Win32::System::Performance::PdhCollectQueryData;

        if self.query == 0 || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return GpuMemoryUsage::default();
        }
        GpuMemoryUsage {
            dedicated: memory_by_luid(read_counter_array(self.dedicated)),
            shared: memory_by_luid(read_counter_array(self.shared)),
        }
    }
}

#[cfg(windows)]
impl Drop for PdhGpuMemoryCollector {
    fn drop(&mut self) {
        use windows::Win32::System::Performance::PdhCloseQuery;
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

#[cfg(not(windows))]
struct PdhGpuMemoryCollector;

#[cfg(not(windows))]
impl PdhGpuMemoryCollector {
    fn new() -> Self { Self }
    fn collect(&mut self) -> GpuMemoryUsage { GpuMemoryUsage::default() }
}

// ─── Windows DXGI adapters ──────────────────────────────────────────

/// List hardware adapters, skipping software renderers and repeated LUIDs.
#[cfg(windows)]
fn query_dxgi_gpus() -> Vec<DxgiGpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

    let mut gpus: Vec<DxgiGpu> = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return gpus;
        };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            let is_basic_render = desc.VendorId == 0x1414 && desc.DeviceId == 0x8c;
            if is_basic_render || desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let luid = format!(
                "luid_0x{:08x}_0x{:08x}",
                desc.AdapterLuid.HighPart as u32,
                desc.AdapterLuid.LowPart
            );
            if gpus.iter().any(|g| g.luid == luid) {
                continue;
            }
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_matches(char::from(0))
                .trim()
                .to_string();
            let vendor = match desc.VendorId {
                0x10DE => GpuVendor::Nvidia,
                0x1002 | 0x1022 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                _ => GpuVendor::Unknown,
            };
            gpus.push(DxgiGpu {
                id: GpuId {
                    name: name.clone(),
                    pci_bus: query_pci_bus(desc.AdapterLuid),
                    pci_device: Some(desc.DeviceId << 16 | desc.VendorId),
                },
                info: GpuInfo {
                    name,
                    vendor,
                    vram_total_bytes: desc.DedicatedVideoMemory as u64,
                    shared_ram_total_bytes: desc.SharedSystemMemory as u64,
                },
                luid,
            });
        }
    }
    gpus
}

#[cfg(not(windows))]
fn query_dxgi_gpus() -> Vec<DxgiGpu> {
    Vec::new()
}

/// PCI bus number of a display adapter, the only property telling two identical cards apart.
#[cfg(windows)]
fn query_pci_bus(luid: windows::Win32::Foundation::LUID) -> Option<u32> {
    use std::ffi::c_void;

    #[repr(C)]
    struct OpenAdapterFromLuid {
        luid: windows::Win32::Foundation::LUID,
        adapter: u32,
    }
    #[repr(C)]
    struct QueryAdapterInfo {
        adapter: u32,
        info_type: u32,
        data: *mut c_void,
        data_size: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct AdapterAddress {
        bus: u32,
        device: u32,
        function: u32,
    }
    const KMTQAITYPE_ADAPTERADDRESS: u32 = 6;

    #[link(name = "gdi32")]
    extern "system" {
        fn D3DKMTOpenAdapterFromLuid(arg: *mut OpenAdapterFromLuid) -> i32;
        fn D3DKMTQueryAdapterInfo(arg: *mut QueryAdapterInfo) -> i32;
        fn D3DKMTCloseAdapter(adapter: *const u32) -> i32;
    }

    unsafe {
        let mut open = OpenAdapterFromLuid { luid, adapter: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open) != 0 {
            return None;
        }
        let mut address = AdapterAddress::default();
        let status = D3DKMTQueryAdapterInfo(&mut QueryAdapterInfo {
            adapter: open.adapter,
            info_type: KMTQAITYPE_ADAPTERADDRESS,
            data: &mut address as *mut _ as *mut c_void,
            data_size: std::mem::size_of::<AdapterAddress>() as u32,
        });
        let _ = D3DKMTCloseAdapter(&open.adapter);
        (status == 0).then_some(address.bus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str, pci_bus: Option<u32>, pci_device: Option<u32>) -> GpuId {
        GpuId { name: name.to_string(), pci_bus, pci_device }
    }

    #[test]
    fn test_match_nvml_single_card_with_igpu() {
        let igpu = id("Intel(R) UHD Graphics 770", Some(0), Some(0x4680_8086));
        let card = id("NVIDIA GeForce RTX 3060", Some(1), Some(0x2503_10DE));
        let nvml = id("NVIDIA GeForce RTX 3060", Some(1), Some(0x2503_10DE));
        assert_eq!(match_nvml(&[&igpu, &card], &[&nvml]), vec![None, Some(0)]);

        // Name only
        let card = id("NVIDIA GeForce RTX 3060", None, None);
        assert_eq!(match_nvml(&[&igpu, &card], &[&nvml]), vec![None, Some(0)]);
        assert!(match_nvml(&[], &[&nvml]).is_empty());
    }

    #[test]
    fn test_drop_mirrors() {
        let gpu = |bus, luid: &str| DxgiGpu {
            id: id("NVIDIA GeForce RTX 3060", bus, Some(0x2487_10DE)),
            info: GpuInfo {
                name: String::new(),
                vendor: GpuVendor::Nvidia,
                vram_total_bytes: 0,
                shared_ram_total_bytes: 0,
            },
            luid: luid.to_string(),
        };
        let left = |gpus| drop_mirrors(gpus).into_iter().map(|g| g.luid).collect::<Vec<_>>();
        assert_eq!(left(vec![gpu(Some(NO_PCI_BUS), "mirror"), gpu(Some(3), "card")]), ["card"]);
        // Two real cards, unknown buses and a lone virtual adapter are kept
        assert_eq!(left(vec![gpu(Some(3), "a"), gpu(Some(4), "b")]), ["a", "b"]);
        assert_eq!(left(vec![gpu(Some(3), "a"), gpu(None, "b")]), ["a", "b"]);
        assert_eq!(left(vec![gpu(Some(NO_PCI_BUS), "a")]), ["a"]);
    }

    #[test]
    fn test_match_nvml_identical_cards() {
        let on_bus = |bus| id("NVIDIA GeForce RTX 3060", bus, Some(0x2503_10DE));
        let (a, b) = (on_bus(Some(1)), on_bus(Some(2)));
        // NVML order differs from DXGI order
        assert_eq!(match_nvml(&[&a, &b], &[&b, &a]), vec![Some(1), Some(0)]);
        // Without bus numbers each device is still used only once
        let unknown = on_bus(None);
        assert_eq!(match_nvml(&[&unknown, &unknown], &[&a, &b]), vec![Some(0), Some(1)]);
    }

    #[test]
    fn test_match_lhm() {
        let names = |v: &[&str]| v.iter().map(|s| normalize_name(s)).collect::<Vec<_>>();
        // Exact name wins over a longer similar one, whatever the order
        assert_eq!(
            match_lhm(
                &names(&["AMD Radeon RX 6700", "AMD Radeon RX 6700 XT"]),
                &names(&["AMD Radeon RX 6700 XT", "AMD Radeon RX 6700"]),
            ),
            vec![Some(1), Some(0)]
        );
        // Partial match
        assert_eq!(
            match_lhm(&names(&["Intel(R) UHD Graphics 770"]), &names(&["Intel UHD", "UHD Graphics 770"])),
            vec![Some(1)]
        );
        // Different names are never paired by position, ambiguous ones not at all
        assert_eq!(match_lhm(&names(&["Intel(R) Arc A380"]), &names(&["AMD Radeon"])), vec![None]);
        assert_eq!(match_lhm(&names(&["Radeon"]), &names(&["Radeon 1", "Radeon 2"])), vec![None]);
    }

    #[test]
    fn test_store_gpus_clears_unavailable_metrics() {
        let mut store = MetricStore::new();
        store.init_gpu_buffers(1);
        let sample = GpuSample { usage: Some(5.0), temp: Some(50.0), ..Default::default() };
        store_gpus(&mut store, &[sample], 0.0);
        store_gpus(&mut store, &[GpuSample { usage: Some(0.0), ..Default::default() }], 2.0);
        assert_eq!(store.gpu_usage[0].last().unwrap().value, 0.0);
        assert!(store.gpu_temp[0].is_empty());
    }

    #[test]
    fn test_memory_by_luid() {
        let usage = memory_by_luid(vec![
            ("luid_0x00000000_0x0000E706_phys_0".to_string(), 100.0),
            ("luid_0x00000000_0x0000E706_phys_1".to_string(), 50.0),
        ]);
        assert_eq!(usage["luid_0x00000000_0x0000e706"], 100);
    }
}
