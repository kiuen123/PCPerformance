use crate::buffer::store::MetricStore;
use crate::utils::{DataPoint, DiskInfo};
use crate::collector::disk_collector::PlatformDiskCollector;
use crate::collector::lhm_client::LhmClient;
use sysinfo::Disks;

/// Collect disk properties, capacity, active time, R/W throughput, and SMART temperature.
pub fn collect_disks(
    disks: &mut Disks,
    store: &mut MetricStore,
    collector: &mut PlatformDiskCollector,
    lhm_client: &LhmClient,
    time: f64,
) {
    disks.refresh(true);
    let mut disk_infos = Vec::new();
    let mut drive_letters = Vec::new();
    
    for disk in disks.iter() {
        let name = disk.name().to_string_lossy().to_string();
        let display_name = if name.is_empty() {
            disk.mount_point().to_string_lossy().to_string()
        } else {
            name
        };
        
        let mount_str = disk.mount_point().to_string_lossy().to_string();
        let drive_letter = if mount_str.len() >= 2 && mount_str.as_bytes()[1] == b':' {
            let letter = mount_str[0..2].to_string();
            drive_letters.push(letter.clone());
            Some(letter)
        } else {
            None
        };
        
        disk_infos.push(DiskInfo {
            name: display_name,
            mount_point: mount_str,
            total_bytes: disk.total_space(),
            available_bytes: disk.available_space(),
            fs_type: disk.file_system().to_string_lossy().to_string(),
            is_removable: disk.is_removable(),
            drive_letter,
            active_time_pct: None,
            read_bytes_per_sec: 0.0,
            write_bytes_per_sec: 0.0,
            disk_type: match disk.kind() {
                sysinfo::DiskKind::HDD => "HDD".to_string(),
                sysinfo::DiskKind::SSD => "SSD".to_string(),
                _ => "Unknown".to_string(),
            },
        });
    }
    
    // Update active times and R/W throughput using IOCTL_DISK_PERFORMANCE collector
    collector.update_counters(&drive_letters);
    let perf_map = collector.collect();
    let mut total_read_bps = 0.0;
    let mut total_write_bps = 0.0;
    for info in &mut disk_infos {
        if let Some(ref letter) = info.drive_letter {
            if let Some(sample) = perf_map.get(letter) {
                info.active_time_pct = Some(sample.active_pct);
                info.read_bytes_per_sec = sample.read_bytes_per_sec;
                info.write_bytes_per_sec = sample.write_bytes_per_sec;
                total_read_bps += sample.read_bytes_per_sec;
                total_write_bps += sample.write_bytes_per_sec;
            }
        }
    }
    
    // Maintain per-disk active time history buffers
    if store.disk_history.len() < disk_infos.len() {
        for _ in store.disk_history.len()..disk_infos.len() {
            store.disk_history.push(crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY));
        }
    } else if store.disk_history.len() > disk_infos.len() {
        store.disk_history.truncate(disk_infos.len());
    }

    for (i, info) in disk_infos.iter().enumerate() {
        let pct = info.active_time_pct.unwrap_or(0.0);
        store.disk_history[i].push(DataPoint::new(time, pct));
    }
    
    // Calculate overall active time (C: drive preferred)
    let dashboard_pct = perf_map.get("C:")
        .map(|s| s.active_pct)
        .unwrap_or_else(|| {
            perf_map.values().map(|s| s.active_pct).fold(0.0, f64::max)
        });
    
    store.disk_percent.push(DataPoint::new(time, dashboard_pct));
    store.disk_read_bps.push(DataPoint::new(time, total_read_bps));
    store.disk_write_bps.push(DataPoint::new(time, total_write_bps));
    store.disk_temp = lhm_client.get_disk_temp();
    store.disks = disk_infos;
}
