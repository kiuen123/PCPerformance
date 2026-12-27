use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskPerfSample {
    pub active_pct: f64,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
}

/// Cumulative volume counters; times are in 100-nanosecond ticks.
#[derive(Clone, Copy, Debug)]
struct DiskCounters {
    idle_time: i64,
    query_time: i64,
    bytes_read: i64,
    bytes_written: i64,
}

/// Rates between two counter readings. None if no time passed or any counter went backwards.
fn perf_between(prev: &DiskCounters, cur: &DiskCounters) -> Option<DiskPerfSample> {
    let idle = cur.idle_time.checked_sub(prev.idle_time)?;
    let query = cur.query_time.checked_sub(prev.query_time)?;
    let read = cur.bytes_read.checked_sub(prev.bytes_read)?;
    let written = cur.bytes_written.checked_sub(prev.bytes_written)?;
    if query <= 0 || idle < 0 || read < 0 || written < 0 {
        return None;
    }
    let elapsed_secs = query as f64 / 10_000_000.0;
    Some(DiskPerfSample {
        active_pct: (100.0 * (1.0 - idle as f64 / query as f64)).clamp(0.0, 100.0),
        read_bytes_per_sec: read as f64 / elapsed_secs,
        write_bytes_per_sec: written as f64 / elapsed_secs,
    })
}

/// Product string of a STORAGE_DEVICE_DESCRIPTOR. `data` must hold only the bytes returned.
fn product_from_descriptor(data: &[u8]) -> Option<String> {
    // ProductIdOffset is the u32 at byte 16; 0 means the device reports no product id
    let offset = u32::from_ne_bytes(data.get(16..20)?.try_into().ok()?) as usize;
    if offset == 0 {
        return None;
    }
    let text = data.get(offset..)?;
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    let product = String::from_utf8_lossy(&text[..end]).trim().to_string();
    (!product.is_empty()).then_some(product)
}

#[cfg(windows)]
struct DriveState {
    /// Product string of the physical drive, queried once when the drive letter appears.
    model: Option<String>,
    last: Option<DiskCounters>,
}

#[cfg(windows)]
pub struct PlatformDiskCollector {
    drives: HashMap<String, DriveState>,
}

#[cfg(windows)]
impl PlatformDiskCollector {
    pub fn new() -> Self {
        Self {
            drives: HashMap::new(),
        }
    }

    pub fn update_drives(&mut self, drive_letters: &[String]) {
        self.drives.retain(|k, _| drive_letters.contains(k));
        for drive in drive_letters {
            self.drives.entry(drive.clone()).or_insert_with(|| DriveState {
                model: query_model(drive),
                last: None,
            });
        }
    }

    /// Model of the physical drive behind a drive letter.
    pub fn model(&self, drive: &str) -> Option<&str> {
        self.drives.get(drive)?.model.as_deref()
    }

    pub fn collect(&mut self) -> HashMap<String, DiskPerfSample> {
        let mut results = HashMap::new();
        for (drive, state) in self.drives.iter_mut() {
            if let Some(current) = query_counters(drive) {
                if let Some(sample) = state.last.and_then(|last| perf_between(&last, &current)) {
                    results.insert(drive.clone(), sample);
                }
                state.last = Some(current);
            }
        }
        results
    }
}

/// Send an IOCTL to a volume ("C:") and return the number of bytes written to `output`.
#[cfg(windows)]
fn volume_ioctl<I, O>(drive: &str, code: u32, input: Option<&I>, output: &mut O) -> Option<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    let path_w: Vec<u16> = format!("\\\\.\\{}", drive).encode_utf16().chain(Some(0)).collect();
    let input_size = if input.is_some() { std::mem::size_of::<I>() as u32 } else { 0 };
    let mut bytes_returned = 0;

    unsafe {
        let handle = CreateFileW(
            windows::core::PCWSTR(path_w.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let res = DeviceIoControl(
            handle,
            code,
            input.map(|i| i as *const I as *const _),
            input_size,
            Some(output as *mut O as *mut _),
            std::mem::size_of::<O>() as u32,
            Some(&mut bytes_returned),
            None,
        );
        let _ = CloseHandle(handle);
        res.ok()?;
    }
    Some(bytes_returned)
}

#[cfg(windows)]
fn query_counters(drive: &str) -> Option<DiskCounters> {
    use windows::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};

    let mut perf = DISK_PERFORMANCE::default();
    volume_ioctl(drive, IOCTL_DISK_PERFORMANCE, None::<&()>, &mut perf)?;
    Some(DiskCounters {
        idle_time: perf.IdleTime,
        query_time: perf.QueryTime,
        bytes_read: perf.BytesRead,
        bytes_written: perf.BytesWritten,
    })
}

#[cfg(windows)]
fn query_model(drive: &str) -> Option<String> {
    use windows::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY,
        STORAGE_PROPERTY_QUERY,
    };

    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut raw = [0u32; 256]; // u32 for descriptor alignment
    let returned = volume_ioctl(drive, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), &mut raw)?;
    let bytes: Vec<u8> = raw.iter().flat_map(|v| v.to_ne_bytes()).collect();
    product_from_descriptor(bytes.get(..returned as usize)?)
}

#[cfg(not(windows))]
pub struct PlatformDiskCollector;

#[cfg(not(windows))]
impl PlatformDiskCollector {
    pub fn new() -> Self {
        Self
    }
    pub fn update_drives(&mut self, _drive_letters: &[String]) {}
    pub fn model(&self, _drive: &str) -> Option<&str> {
        None
    }
    pub fn collect(&mut self) -> HashMap<String, DiskPerfSample> {
        HashMap::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREV: DiskCounters = DiskCounters {
        idle_time: 50_000_000,
        query_time: 100_000_000,
        bytes_read: 1_000,
        bytes_written: 2_000,
    };

    #[test]
    fn test_active_time_from_idle_time() {
        // 2 s elapsed, 1.5 s of it idle
        let cur = DiskCounters {
            idle_time: 65_000_000,
            query_time: 120_000_000,
            bytes_read: 5_000,
            bytes_written: 2_000,
        };
        assert_eq!(
            perf_between(&PREV, &cur),
            Some(DiskPerfSample {
                active_pct: 25.0,
                read_bytes_per_sec: 2_000.0,
                write_bytes_per_sec: 0.0,
            })
        );
    }

    #[test]
    fn test_active_time_is_clamped() {
        // Idle time may exceed query time slightly because of rounding
        let cur = DiskCounters { idle_time: 60_000_100, query_time: 110_000_000, ..PREV };
        assert_eq!(perf_between(&PREV, &cur).unwrap().active_pct, 0.0);
    }

    #[test]
    fn test_backwards_or_stalled_counters_are_ignored() {
        let next = DiskCounters { query_time: 110_000_000, ..PREV };
        assert!(perf_between(&PREV, &next).is_some());
        assert!(perf_between(&PREV, &PREV).is_none());
        assert!(perf_between(&next, &PREV).is_none());
        assert!(perf_between(&PREV, &DiskCounters { idle_time: 0, ..next }).is_none());
        assert!(perf_between(&PREV, &DiskCounters { bytes_read: 0, ..next }).is_none());
        assert!(perf_between(&PREV, &DiskCounters { bytes_written: 0, ..next }).is_none());
    }

    #[test]
    fn test_product_from_descriptor() {
        let mut data = vec![0u8; 40];
        data[16..20].copy_from_slice(&40u32.to_ne_bytes());
        data.extend_from_slice(b"WDC  WDS500G2B0A-00SM50 \0serial\0");
        assert_eq!(product_from_descriptor(&data).as_deref(), Some("WDC  WDS500G2B0A-00SM50"));

        // Offset outside the returned bytes, truncated header, no product id
        assert_eq!(product_from_descriptor(&data[..40]), None);
        assert_eq!(product_from_descriptor(&data[..18]), None);
        assert_eq!(product_from_descriptor(&[0u8; 40]), None);
    }
}
