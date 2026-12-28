use crate::buffer::store::MetricStore;
use crate::collector::record_or_clear;
use crate::utils::DataPoint;

fn get_cpu_temp_from_sysinfo(components: &sysinfo::Components) -> Option<f64> {
    let mut max_temp = -273.15;
    let mut found = false;

    for component in components.iter() {
        let label = component.label().to_lowercase();
        if label.contains("cpu")
            || label.contains("core")
            || label.contains("package")
            || label.contains("tdie")
            || label.contains("tctl")
        {
            if let Some(temp_f32) = component.temperature() {
                let temp = temp_f32 as f64;
                if temp > max_temp && temp < 130.0 {
                    max_temp = temp;
                    found = true;
                }
            }
        }
    }

    if found {
        Some(max_temp)
    } else {
        None
    }
}

#[cfg(windows)]
fn get_cpu_temperature(
    components: &sysinfo::Components,
    lhm_client: &crate::collector::lhm_client::LhmClient,
) -> Option<f64> {
    // 1. Try LHM Helper Client (Direct CPU MSR Driver Reading — non-blocking atomic read)
    if let Some(temp) = lhm_client.get_cpu_temp() {
        return Some(temp);
    }

    // 2. Try sysinfo Components (Native OS / Driver sensors — non-blocking)
    if let Some(temp) = get_cpu_temp_from_sysinfo(components) {
        return Some(temp);
    }

    None
}

#[cfg(not(windows))]
fn get_cpu_temperature(
    components: &sysinfo::Components,
    _lhm_client: &crate::collector::lhm_client::LhmClient,
) -> Option<f64> {
    get_cpu_temp_from_sysinfo(components)
}

/// Current CPU speed in percent of the nominal frequency, above 100 while boosting. This is what
/// Task Manager bases its speed on.
#[cfg(windows)]
pub struct CpuPerformance {
    query: isize,
    counter: isize,
}

#[cfg(windows)]
impl CpuPerformance {
    pub fn new() -> Self {
        use windows::core::{w, PCWSTR};
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhCollectQueryData, PdhOpenQueryW};

        let (mut query, mut counter) = (0isize, 0isize);
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == 0 {
                if PdhAddEnglishCounterW(query, w!(r"\Processor Information(_Total)\% Processor Performance"), 0, &mut counter) != 0 {
                    counter = 0;
                }
                PdhCollectQueryData(query); // the counter needs two samples
            }
        }
        Self { query, counter }
    }

    /// Average since the previous call.
    pub fn sample(&mut self) -> Option<f64> {
        use windows::Win32::System::Performance::{PdhCollectQueryData, PDH_FMT, PDH_FMT_DOUBLE};

        // Missing in the `windows` crate. Without it PDH cuts everything off at 100 %.
        const PDH_FMT_NOCAP100: u32 = 0x8000;

        if self.counter == 0 || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100);
        super::gpu_proc::read_counter_array_as(self.counter, format).first().map(|(_, pct)| *pct).filter(|pct| *pct > 0.0)
    }
}

#[cfg(windows)]
impl Drop for CpuPerformance {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe { windows::Win32::System::Performance::PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(not(windows))]
pub struct CpuPerformance;

#[cfg(not(windows))]
impl CpuPerformance {
    pub fn new() -> Self { Self }
    pub fn sample(&mut self) -> Option<f64> { None }
}

/// Collect CPU metrics: total usage, per-core usage, and average frequency.
pub fn collect_cpu(
    sys: &sysinfo::System,
    components: &sysinfo::Components,
    lhm_client: &crate::collector::lhm_client::LhmClient,
    performance_pct: Option<f64>,
    store: &mut MetricStore,
    time: f64,
) {
    // 1. Total CPU usage
    let mut global_usage = sys.global_cpu_usage() as f64;
    // Fallback to LHM's load if sysinfo fails (e.g. broken Windows Performance Counters)
    if global_usage == 0.0 {
        if let Some(lhm_load) = lhm_client.get_cpu_load() {
            global_usage = lhm_load;
        }
    }
    store.cpu_total.push(DataPoint::new(time, global_usage));
    
    // 2. Per-core CPU usage
    let cpus = sys.cpus();
    for (i, cpu) in cpus.iter().enumerate() {
        if i < store.cpu_per_core.len() {
            store.cpu_per_core[i].push(DataPoint::new(time, cpu.cpu_usage() as f64));
        }
    }
    
    // 3. CPU Frequency: prefer the Libre Hardware Monitor sensor. sysinfo only knows the nominal
    //    frequency, which never changes, so it is scaled by the measured performance.
    if let Some(lhm_clock) = lhm_client.get_cpu_clock() {
        store.cpu_frequency.push(DataPoint::new(time, lhm_clock));
    } else if !cpus.is_empty() {
        let total_freq: u64 = cpus.iter().map(|cpu| cpu.frequency()).sum();
        let avg_freq = total_freq as f64 / cpus.len() as f64;
        store.cpu_frequency.push(DataPoint::new(time, avg_freq * performance_pct.unwrap_or(100.0) / 100.0));
    }

    // 4. CPU Temperature via LHM Client & Fallbacks
    record_or_clear(&mut store.cpu_temp, time, get_cpu_temperature(components, lhm_client));

    // 5. CPU Package Power (Watts) via LHM Client
    record_or_clear(&mut store.cpu_power, time, lhm_client.get_cpu_power());
}

/// Helper to collect CPU metadata at startup
pub fn collect_cpu_info(sys: &sysinfo::System) -> (String, usize, usize, u64) {
    let cpus = sys.cpus();
    let cpu_name = if let Some(cpu) = cpus.first() {
        cpu.brand().trim().to_string()
    } else {
        "Unknown CPU".to_string()
    };
    
    let physical_cores = sysinfo::System::physical_core_count().unwrap_or(cpus.len());
    let logical_threads = cpus.len();
    
    // Attempt to parse base frequency from name (e.g. "@ 2.40GHz")
    let mut base_freq = 0;
    if let Some(idx) = cpu_name.find('@') {
        let freq_str = cpu_name[idx + 1..].trim().to_lowercase();
        if let Some(g_idx) = freq_str.find("ghz") {
            if let Ok(val) = freq_str[..g_idx].trim().parse::<f64>() {
                base_freq = (val * 1000.0) as u64;
            }
        } else if let Some(m_idx) = freq_str.find("mhz") {
            if let Ok(val) = freq_str[..m_idx].trim().parse::<f64>() {
                base_freq = val as u64;
            }
        }
    }
    
    // Fallback: If not found in name, try first core's frequency or default to 3000 MHz
    if base_freq == 0 {
        if let Some(first_cpu) = cpus.first() {
            base_freq = first_cpu.frequency();
        } else {
            base_freq = 3000;
        }
    }
    
    (cpu_name, physical_cores, logical_threads, base_freq)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn performance_is_a_plausible_percentage() {
        let mut performance = CpuPerformance::new();
        std::thread::sleep(std::time::Duration::from_millis(300));
        // None is allowed: performance counters can be broken or missing in a virtual machine.
        let pct = performance.sample();
        println!("{pct:?}");
        assert!(pct.is_none_or(|p| (1.0..1000.0).contains(&p)), "{pct:?}");
    }
}
