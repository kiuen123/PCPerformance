use std::collections::HashMap;

/// Split a `GPU Engine` instance name ("pid_1234_luid_0x..._0x..._phys_0_eng_3_engtype_3D")
/// into the PID and the engine it refers to ("luid_0x..._0x..._phys_0_eng_3").
fn parse_engine_instance(name: &str) -> Option<(u32, &str)> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once('_')?;
    let (engine, _) = rest.split_once("_engtype_")?;
    if !engine.starts_with("luid_") || !engine.contains("_eng_") {
        return None;
    }
    Some((pid.parse().ok()?, engine))
}

/// Per-process GPU % as Task Manager shows it: the load of the busiest engine used by the process.
fn busiest_engine_by_pid(items: &[(String, f64)]) -> HashMap<u32, f32> {
    let mut by_engine: HashMap<(u32, &str), f64> = HashMap::new();
    for (name, value) in items {
        if let Some(key) = parse_engine_instance(name) {
            *by_engine.entry(key).or_insert(0.0) += value;
        }
    }
    let mut result: HashMap<u32, f32> = HashMap::new();
    for ((pid, _), value) in by_engine {
        let e = result.entry(pid).or_insert(0.0);
        *e = e.max(value.min(100.0) as f32);
    }
    result
}

/// Read every (instance name, value) of a wildcard PDH counter after `PdhCollectQueryData`.
#[cfg(windows)]
pub(super) fn read_counter_array(counter: isize) -> Vec<(String, f64)> {
    read_counter_array_as(counter, windows::Win32::System::Performance::PDH_FMT_DOUBLE)
}

/// `format` must include `PDH_FMT_DOUBLE`.
#[cfg(windows)]
pub(super) fn read_counter_array_as(
    counter: isize,
    format: windows::Win32::System::Performance::PDH_FMT,
) -> Vec<(String, f64)> {
    use windows::Win32::System::Performance::{PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_MORE_DATA};

    let mut result = Vec::new();
    if counter == 0 {
        return result;
    }

    unsafe {
        let mut buf_size: u32 = 0;
        let mut item_count: u32 = 0;
        let status = PdhGetFormattedCounterArrayW(
            counter,
            format,
            &mut buf_size,
            &mut item_count,
            None,
        );
        if status != PDH_MORE_DATA || buf_size == 0 {
            return result;
        }

        // Allocate aligned byte buffer for PDH_FMT_COUNTERVALUE_ITEM_W array
        let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut raw = vec![0u64; (buf_size as usize).div_ceil(8)];
        let ptr = raw.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let status2 = PdhGetFormattedCounterArrayW(
            counter,
            format,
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
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            result.push((name, val));
        }
    }
    result
}

/// Per-process GPU utilization collector using Windows PDH (`\GPU Engine(*)\Utilization Percentage`),
/// matching Task Manager's GPU % breakdown across NVIDIA, AMD, and Intel GPUs.
#[cfg(windows)]
pub struct GpuProcCollector {
    query: isize,
    counter: isize,
    primed: bool,
}

#[cfg(windows)]
impl GpuProcCollector {
    pub fn new() -> Self {
        use windows::core::PCWSTR;
        use windows::Win32::System::Performance::{PdhAddEnglishCounterW, PdhOpenQueryW};

        let mut query: isize = 0;
        let mut counter: isize = 0;
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == 0 {
                let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0".encode_utf16().collect();
                if PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) != 0 {
                    counter = 0;
                }
            }
        }
        Self { query, counter, primed: false }
    }

    pub fn collect(&mut self) -> HashMap<u32, f32> {
        use windows::Win32::System::Performance::PdhCollectQueryData;

        if self.query == 0 || self.counter == 0 {
            return HashMap::new();
        }
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return HashMap::new();
        }
        if !self.primed {
            self.primed = true;
            return HashMap::new();
        }
        busiest_engine_by_pid(&read_counter_array(self.counter))
    }
}

#[cfg(windows)]
impl Drop for GpuProcCollector {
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
pub struct GpuProcCollector;

#[cfg(not(windows))]
impl GpuProcCollector {
    pub fn new() -> Self { Self }
    pub fn collect(&mut self) -> HashMap<u32, f32> { HashMap::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_engine_instance() {
        assert_eq!(
            parse_engine_instance("pid_1234_luid_0x00000000_0x0000E706_phys_0_eng_3_engtype_VideoDecode"),
            Some((1234, "luid_0x00000000_0x0000E706_phys_0_eng_3"))
        );
        assert!(parse_engine_instance("pid_7_luid_0x00000000_0x0000E706_phys_0_eng_0_engtype_").is_some());
        assert_eq!(parse_engine_instance("pid_abc_luid_0x0_0x1_phys_0_eng_0_engtype_3D"), None);
        assert_eq!(parse_engine_instance("pid_1234"), None);
        assert_eq!(parse_engine_instance("luid_0x0_0x1_phys_0_eng_0_engtype_3D"), None);
        assert_eq!(parse_engine_instance(""), None);
    }

    #[test]
    fn test_busiest_engine_not_sum_of_engines() {
        let item = |pid: u32, luid: u32, eng: u32, value: f64| {
            (format!("pid_{pid}_luid_0x00000000_0x{luid:08X}_phys_0_eng_{eng}_engtype_3D"), value)
        };
        let usage = busiest_engine_by_pid(&[
            item(1, 0xA, 0, 40.0),
            item(1, 0xA, 1, 30.0),
            item(1, 0xB, 0, 20.0), // same engine number on another adapter
            item(2, 0xA, 0, 10.0),
            item(2, 0xA, 0, 15.0), // same engine reported twice
            item(3, 0xA, 0, 99.0),
            item(3, 0xA, 0, 9.0),
        ]);
        assert_eq!(usage[&1], 40.0);
        assert_eq!(usage[&2], 25.0);
        assert_eq!(usage[&3], 100.0);
    }
}
