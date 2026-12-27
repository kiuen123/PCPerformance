use crate::buffer::store::MetricStore;
use crate::utils::{DataPoint, DiskInfo};
use crate::collector::disk_collector::PlatformDiskCollector;
use crate::collector::lhm_client::DiskSensor;
use crate::collector::normalize_name;
use sysinfo::Disks;

/// Whether two model strings name the same drive. The vendor prefix may be missing on either side.
/// Only a missing prefix is accepted: a differing suffix ("970 EVO" / "970 EVO Plus") is another model.
fn same_model(a: &str, b: &str) -> bool {
    const MIN_LEN: usize = 6; // shorter strings ("SSD", "Disk") are too generic for a partial match
    let (a, b) = (normalize_name(a), normalize_name(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    !short.is_empty() && (short == long || (short.len() >= MIN_LEN && long.ends_with(&short)))
}

/// Temperature of the only LHM disk matching `model`; None when there is no match or it is ambiguous.
fn match_disk_temp(model: &str, sensors: &[DiskSensor]) -> Option<f64> {
    let mut matches = sensors.iter().filter(|s| same_model(model, &s.name));
    match (matches.next(), matches.next()) {
        (Some(sensor), None) if sensor.temp > 0.0 => Some(sensor.temp),
        _ => None,
    }
}

/// Read disk properties, capacity, active time, R/W throughput, and SMART temperature.
pub fn sample_disks(
    disks: &mut Disks,
    collector: &mut PlatformDiskCollector,
    lhm_disks: &[DiskSensor],
) -> Vec<DiskInfo> {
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
        // Only drive roots: a volume mounted in a folder ("C:\mnt") is not drive C:
        let drive_letter = if matches!(mount_str.len(), 2 | 3) && mount_str.as_bytes()[1] == b':' {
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
            temperature_c: None,
        });
    }

    // Update active times and R/W throughput using IOCTL_DISK_PERFORMANCE collector
    collector.update_drives(&drive_letters);
    let perf_map = collector.collect();
    for info in &mut disk_infos {
        if let Some(ref letter) = info.drive_letter {
            if let Some(sample) = perf_map.get(letter) {
                info.active_time_pct = Some(sample.active_pct);
                info.read_bytes_per_sec = sample.read_bytes_per_sec;
                info.write_bytes_per_sec = sample.write_bytes_per_sec;
            }
            info.temperature_c = collector
                .model(letter)
                .and_then(|model| match_disk_temp(model, lhm_disks));
        }
    }
    disk_infos
}

/// Record a disk sample: per-disk history (by mount point), overall activity and throughput.
pub fn store_disks(store: &mut MetricStore, disk_infos: Vec<DiskInfo>, time: f64) {
    store
        .disk_history
        .retain(|mount, _| disk_infos.iter().any(|d| &d.mount_point == mount));
    for info in &disk_infos {
        if let Some(pct) = info.active_time_pct {
            store
                .disk_history
                .entry(info.mount_point.clone())
                .or_insert_with(|| crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY))
                .push(DataPoint::new(time, pct));
        } else {
            store.disk_history.remove(&info.mount_point);
        }
    }

    // Overall active time (C: drive preferred); nothing to record until counters have two readings
    let dashboard_pct = disk_infos
        .iter()
        .find(|d| d.drive_letter.as_deref() == Some("C:"))
        .and_then(|d| d.active_time_pct)
        .or_else(|| disk_infos.iter().filter_map(|d| d.active_time_pct).reduce(f64::max));
    if let Some(pct) = dashboard_pct {
        let total_read_bps = disk_infos.iter().map(|d| d.read_bytes_per_sec).sum();
        let total_write_bps = disk_infos.iter().map(|d| d.write_bytes_per_sec).sum();
        store.disk_percent.push(DataPoint::new(time, pct));
        store.disk_read_bps.push(DataPoint::new(time, total_read_bps));
        store.disk_write_bps.push(DataPoint::new(time, total_write_bps));
    } else {
        store.disk_percent.clear();
        store.disk_read_bps.clear();
        store.disk_write_bps.clear();
    }
    store.disks = disk_infos;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensors(items: &[(&str, f64)]) -> Vec<DiskSensor> {
        items
            .iter()
            .map(|(name, temp)| DiskSensor { name: name.to_string(), temp: *temp, ..Default::default() })
            .collect()
    }

    #[test]
    fn test_match_disk_temp_by_model() {
        let lhm = sensors(&[
            ("SK hynix PC801 HFS512GEJ9X101N", 41.0),
            ("WDC WD10EZEX-60WN4A0", 33.0),
            ("WDC  WDS500G2B0A-00SM50 ", 35.0),
            ("ST1000DM003-1ER162", 30.0),
            ("YSSDJQB-512GSQ", 0.0),
        ]);
        assert_eq!(match_disk_temp("SK hynix PC801 HFS512GEJ9X101N", &lhm), Some(41.0));
        assert_eq!(match_disk_temp("PC801 HFS512GEJ9X101N", &lhm), Some(41.0)); // vendor missing here
        assert_eq!(match_disk_temp("Seagate ST1000DM003-1ER162", &lhm), Some(30.0)); // vendor missing in LHM
        assert_eq!(match_disk_temp("WDC WDS500G2B0A-00SM50", &lhm), Some(35.0));
        assert_eq!(match_disk_temp("WDC WD10EZEX-60WN4A0", &lhm), Some(33.0));
        assert_eq!(match_disk_temp("YSSDJQB-512GSQ", &lhm), None); // 0 = no reading
        assert_eq!(match_disk_temp("Samsung SSD 980 1TB", &lhm), None);
        assert_eq!(match_disk_temp("", &lhm), None);
    }

    #[test]
    fn test_match_disk_temp_never_guesses() {
        let twins = sensors(&[("ST1000DM003-1ER162", 30.0), ("ST1000DM003-1ER162", 45.0)]);
        assert_eq!(match_disk_temp("ST1000DM003-1ER162", &twins), None);

        let other = sensors(&[("Samsung SSD 970 EVO Plus", 50.0), ("", 20.0), ("SSD", 25.0)]);
        assert_eq!(match_disk_temp("Samsung SSD 970 EVO", &other), None);
        assert_eq!(match_disk_temp("Generic SSD", &other), None);
    }

    #[test]
    fn test_history_follows_mount_point() {
        let disk = |mount: &str, pct: f64| DiskInfo {
            name: String::new(),
            mount_point: mount.to_string(),
            total_bytes: 0,
            available_bytes: 0,
            fs_type: String::new(),
            is_removable: false,
            drive_letter: Some(mount[..2].to_string()),
            active_time_pct: Some(pct),
            read_bytes_per_sec: 0.0,
            write_bytes_per_sec: 0.0,
            disk_type: String::new(),
            temperature_c: None,
        };
        let mut store = MetricStore::new();
        store_disks(&mut store, vec![disk("C:\\", 1.0), disk("D:\\", 2.0), disk("E:\\", 3.0)], 0.0);
        store_disks(&mut store, vec![disk("C:\\", 4.0), disk("E:\\", 6.0)], 3.0);

        assert!(!store.disk_history.contains_key("D:\\"));
        let e: Vec<f64> = store.disk_history["E:\\"].iter_ordered().map(|p| p.value).collect();
        assert_eq!(e, vec![3.0, 6.0]);
        assert_eq!(store.disk_percent.last().unwrap().value, 4.0);
    }
}
