use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default)]
pub struct DiskPerfSample {
    pub active_pct: f64,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug)]
pub struct DiskCounterInfo {
    last_active_time: i64,
    last_query_time: i64,
    last_bytes_read: i64,
    last_bytes_written: i64,
}

#[cfg(windows)]
pub struct PlatformDiskCollector {
    counters: HashMap<String, DiskCounterInfo>,
}

#[cfg(windows)]
impl PlatformDiskCollector {
    pub fn new() -> Self {
        Self {
            counters: HashMap::new(),
        }
    }

    pub fn update_counters(&mut self, drive_letters: &[String]) {
        self.counters.retain(|k, _| drive_letters.contains(k));
        for drive in drive_letters {
            if !self.counters.contains_key(drive) {
                self.counters.insert(drive.clone(), DiskCounterInfo {
                    last_active_time: 0,
                    last_query_time: 0,
                    last_bytes_read: 0,
                    last_bytes_written: 0,
                });
            }
        }
    }

    pub fn collect(&mut self) -> HashMap<String, DiskPerfSample> {
        let mut results = HashMap::new();
        
        unsafe {
            for (drive, info) in self.counters.iter_mut() {
                let path = format!("\\\\.\\{}", drive);
                let path_w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
                
                let handle_res = windows::Win32::Storage::FileSystem::CreateFileW(
                    windows::core::PCWSTR(path_w.as_ptr()),
                    0,
                    windows::Win32::Storage::FileSystem::FILE_SHARE_READ | windows::Win32::Storage::FileSystem::FILE_SHARE_WRITE,
                    None,
                    windows::Win32::Storage::FileSystem::OPEN_EXISTING,
                    windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
                    None
                );
                
                if let Ok(handle) = handle_res {
                    let mut perf = windows::Win32::System::Ioctl::DISK_PERFORMANCE::default();
                    let mut bytes_returned = 0;
                    
                    let res = windows::Win32::System::IO::DeviceIoControl(
                        handle,
                        windows::Win32::System::Ioctl::IOCTL_DISK_PERFORMANCE,
                        None,
                        0,
                        Some(&mut perf as *mut _ as *mut _),
                        std::mem::size_of::<windows::Win32::System::Ioctl::DISK_PERFORMANCE>() as u32,
                        Some(&mut bytes_returned),
                        None
                    );
                    
                    let _ = windows::Win32::Foundation::CloseHandle(handle);
                    
                    if res.is_ok() {
                        let current_active = perf.ReadTime + perf.WriteTime;
                        let current_query = perf.QueryTime;
                        let current_read = perf.BytesRead;
                        let current_written = perf.BytesWritten;
                        
                        if info.last_query_time > 0 {
                            let active_diff = current_active - info.last_active_time;
                            let query_diff = current_query - info.last_query_time;
                            
                            if query_diff > 0 {
                                // QueryTime is in 100-nanosecond ticks on Windows
                                let elapsed_secs = query_diff as f64 / 10_000_000.0;
                                let pct = ((active_diff as f64 / query_diff as f64) * 100.0).clamp(0.0, 100.0);
                                let read_bps = if elapsed_secs > 0.0 && current_read >= info.last_bytes_read {
                                    (current_read - info.last_bytes_read) as f64 / elapsed_secs
                                } else {
                                    0.0
                                };
                                let write_bps = if elapsed_secs > 0.0 && current_written >= info.last_bytes_written {
                                    (current_written - info.last_bytes_written) as f64 / elapsed_secs
                                } else {
                                    0.0
                                };
                                results.insert(drive.clone(), DiskPerfSample {
                                    active_pct: pct,
                                    read_bytes_per_sec: read_bps,
                                    write_bytes_per_sec: write_bps,
                                });
                            }
                        }
                        
                        info.last_active_time = current_active;
                        info.last_query_time = current_query;
                        info.last_bytes_read = current_read;
                        info.last_bytes_written = current_written;
                    }
                }
            }
        }
        
        results
    }
}

#[cfg(not(windows))]
pub struct PlatformDiskCollector;

#[cfg(not(windows))]
impl PlatformDiskCollector {
    pub fn new() -> Self {
        Self
    }
    pub fn update_counters(&mut self, _drive_letters: &[String]) {}
    pub fn collect(&mut self) -> HashMap<String, DiskPerfSample> {
        HashMap::new()
    }
}
