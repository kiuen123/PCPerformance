use std::collections::HashMap;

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
        use windows::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W,
            PDH_FMT_DOUBLE, PDH_MORE_DATA,
        };

        let mut result: HashMap<u32, f32> = HashMap::new();
        if self.query == 0 || self.counter == 0 {
            return result;
        }

        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return result;
            }
            if !self.primed {
                self.primed = true;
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

            // Allocate aligned byte buffer for PDH_FMT_COUNTERVALUE_ITEM_W array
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
                if !val.is_finite() || val <= 0.0 {
                    continue;
                }
                // Parse instance name of form "pid_1234_luid_..."
                let mut len = 0usize;
                let p = item.szName.0;
                while len < 256 && *p.add(len) != 0 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                if let Some(rest) = name.strip_prefix("pid_") {
                    if let Some((pid_str, _)) = rest.split_once('_') {
                        if let Ok(pid) = pid_str.parse::<u32>() {
                            let e = result.entry(pid).or_insert(0.0);
                            *e = (*e + val as f32).min(100.0);
                        }
                    }
                }
            }
        }
        result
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
