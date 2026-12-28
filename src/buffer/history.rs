use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::store::MetricStore;
use super::RingBuffer;
use crate::utils::{DataPoint, ProcessInfo};

const MAX_AGE_SECS: i64 = 30 * 24 * 3600; // older records are not shown
/// 30 days of uninterrupted use, at one record every 10 seconds.
const MAX_RECORDS: usize = 30 * 24 * 360;
/// One more day, so the file is not rewritten every time.
const PRUNE_SLACK: usize = 24 * 360;
/// Records further ahead than this were written while the clock was wrong.
const MAX_CLOCK_SKEW_SECS: i64 = 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TopProcessSnap {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub ts: i64, // Unix timestamp (seconds)
    pub cpu_pct: f64,
    pub ram_pct: f64,
    pub disk_active_pct: f64,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    /// Top 5 by CPU.
    pub top_processes: Vec<TopProcessSnap>,
    // Missing in files written by older versions, and whenever there is no live reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_temp_c: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_power_w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_temp_c: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_power_w: Option<f64>,
    /// Hottest drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_temp_c: Option<f64>,
    /// Programs using the most memory (bytes). Only saved while RAM is filling up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_mem: Vec<ProgramUse>,
    /// Programs with the most I/O (bytes per second). Only saved while the disk is working.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_io: Vec<ProgramUse>,
}

/// What all processes with the same name use together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramUse {
    pub name: String,
    pub value: u64,
}

/// From these levels on, the programs behind RAM and disk load are saved too.
const SAVE_TOP_MEM_RAM_PCT: f64 = 80.0;
const SAVE_TOP_IO_DISK_PCT: f64 = 30.0;

/// Build a record from the current readings and process list.
pub fn make_record(store: &MetricStore, processes: &[ProcessInfo]) -> HistoryRecord {
    // One decimal is all the UI shows, and it keeps the file small
    let reading = |buf: &RingBuffer<DataPoint>| buf.last().map(|d| d.value).filter(|v| v.is_finite());
    let last = |buf: &RingBuffer<DataPoint>| reading(buf).map_or(0.0, round1);
    let mut top: Vec<&ProcessInfo> = processes.iter().collect();
    top.sort_by(|a, b| b.cpu_usage.total_cmp(&a.cpu_usage));

    let busiest_gpu = store
        .gpu_usage
        .iter()
        .enumerate()
        .filter_map(|(i, buf)| Some((i, reading(buf)?)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let gpu_power_mw = store.gpu_power.get(busiest_gpu.map_or(0, |(i, _)| i)).and_then(reading);
    let ram_pct = last(&store.ram_percent);
    let disk_active_pct = last(&store.disk_percent);
    HistoryRecord {
        ts: Utc::now().timestamp(),
        cpu_pct: last(&store.cpu_total),
        ram_pct,
        disk_active_pct,
        net_rx_bps: last(&store.net_rx).round(),
        net_tx_bps: last(&store.net_tx).round(),
        top_processes: top
            .into_iter()
            .take(5)
            .map(|p| TopProcessSnap {
                pid: p.pid,
                name: p.name.clone(),
                cpu_pct: (p.cpu_usage * 10.0).round() / 10.0,
                memory_bytes: p.memory_bytes,
            })
            .collect(),
        cpu_temp_c: reading(&store.cpu_temp).map(round1),
        cpu_power_w: reading(&store.cpu_power).map(round1),
        gpu_pct: busiest_gpu.map(|(_, pct)| round1(pct)),
        gpu_temp_c: store.gpu_temp.iter().filter_map(reading).reduce(f64::max).map(round1),
        gpu_power_w: gpu_power_mw.map(|mw| round1(mw / 1000.0)),
        disk_temp_c: store.lhm_sensors.disks.iter().map(|d| d.temp).filter(|t| *t > 0.0).reduce(f64::max).map(round1),
        top_mem: if ram_pct >= SAVE_TOP_MEM_RAM_PCT { top_programs(processes, |p| p.memory_bytes) } else { Vec::new() },
        top_io: if disk_active_pct >= SAVE_TOP_IO_DISK_PCT {
            top_programs(processes, |p| p.io_bytes_per_sec as u64)
        } else {
            Vec::new()
        },
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Top 3 by `value`. Processes with the same name count as one, otherwise a browser fills the list.
fn top_programs(processes: &[ProcessInfo], value: impl Fn(&ProcessInfo) -> u64) -> Vec<ProgramUse> {
    let mut by_name: HashMap<&str, u64> = HashMap::new();
    for p in processes {
        *by_name.entry(&p.name).or_default() += value(p);
    }
    let mut list: Vec<_> = by_name.into_iter().filter(|(_, v)| *v > 0).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    list.truncate(3);
    list.into_iter().map(|(name, value)| ProgramUse { name: name.to_string(), value }).collect()
}

const CPU_SATURATED_PCT: f64 = 90.0;
/// One process above this share of the whole CPU uses more than everything else can.
const CPU_HOG_PCT: f32 = 50.0;
/// Processes below this share are not worth naming when the CPU is saturated.
const CPU_NAMED_PCT: f32 = 5.0;
/// From here on Windows starts moving memory to the much slower disk.
const RAM_NEARLY_FULL_PCT: f64 = 90.0;
const DISK_SATURATED_PCT: f64 = 90.0;
const GPU_SATURATED_PCT: f64 = 95.0;
// Same limits as the default temperature alerts
const CPU_HOT_C: f64 = 90.0;
const GPU_HOT_C: f64 = 85.0;

/// A likely reason why the PC was slow. Program lists are empty when the record does not say.
#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    /// Processes with their share of the CPU. Empty if a `CpuHog` follows, which names the process.
    CpuSaturated { pct: f64, processes: Vec<(String, f32)> },
    CpuHog { name: String, pid: u32, pct: f32 },
    RamNearlyFull { pct: f64, programs: Vec<ProgramUse> },
    DiskSaturated { pct: f64, programs: Vec<ProgramUse> },
    GpuSaturated { pct: f64 },
    /// Hot enough that it may slow itself down. The record cannot tell whether it did.
    CpuHot { temp_c: f64 },
    GpuHot { temp_c: f64 },
}

/// Likely reasons for a slow PC at this moment, most important first. Empty if nothing stands out.
/// Network load is left out: without the speed of the connection no rate can be called busy.
pub fn diagnose(rec: &HistoryRecord) -> Vec<Cause> {
    let mut causes = Vec::new();
    // PID 0 is idle time, not a program
    let processes = || rec.top_processes.iter().filter(|p| p.pid != 0);
    let hog = processes().filter(|p| p.cpu_pct >= CPU_HOG_PCT).max_by(|a, b| a.cpu_pct.total_cmp(&b.cpu_pct));

    if rec.cpu_pct >= CPU_SATURATED_PCT {
        let mut named: Vec<(String, f32)> = Vec::new();
        if hog.is_none() {
            for p in processes().filter(|p| p.cpu_pct >= CPU_NAMED_PCT) {
                match named.iter_mut().find(|(name, _)| *name == p.name) {
                    Some((_, pct)) => *pct += p.cpu_pct,
                    None => named.push((p.name.clone(), p.cpu_pct)),
                }
            }
            named.sort_by(|a, b| b.1.total_cmp(&a.1));
            named.truncate(3);
        }
        causes.push(Cause::CpuSaturated { pct: rec.cpu_pct, processes: named });
    }
    if let Some(p) = hog {
        causes.push(Cause::CpuHog { name: p.name.clone(), pid: p.pid, pct: p.cpu_pct });
    }
    if rec.ram_pct >= RAM_NEARLY_FULL_PCT {
        causes.push(Cause::RamNearlyFull { pct: rec.ram_pct, programs: rec.top_mem.clone() });
    }
    if rec.disk_active_pct >= DISK_SATURATED_PCT {
        causes.push(Cause::DiskSaturated { pct: rec.disk_active_pct, programs: rec.top_io.clone() });
    }
    if let Some(pct) = rec.gpu_pct.filter(|v| *v >= GPU_SATURATED_PCT) {
        causes.push(Cause::GpuSaturated { pct });
    }
    if let Some(temp_c) = rec.cpu_temp_c.filter(|v| *v >= CPU_HOT_C) {
        causes.push(Cause::CpuHot { temp_c });
    }
    if let Some(temp_c) = rec.gpu_temp_c.filter(|v| *v >= GPU_HOT_C) {
        causes.push(Cause::GpuHot { temp_c });
    }
    causes
}

pub fn history_file_path() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("PCPerformance").join("history.jsonl")
    } else {
        std::env::temp_dir().join("pcperf_history.jsonl")
    }
}

pub fn append_record(record: &HistoryRecord) -> io::Result<()> {
    append_to(&history_file_path(), record)
}

fn append_to(path: &Path, record: &HistoryRecord) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).read(true).append(true).open(path)?;
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    // A write cut short by a full drive or a power failure leaves half a line behind.
    if file.metadata()?.len() > 0 {
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            line.insert(0, '\n');
        }
    }
    file.write_all(line.as_bytes())
}

pub fn load_recent_records(max_age_secs: i64) -> Vec<HistoryRecord> {
    let file = match fs::File::open(history_file_path()) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };

    let now = Utc::now().timestamp();
    let wanted = now - max_age_secs.min(MAX_AGE_SECS)..=now + MAX_CLOCK_SKEW_SECS;
    BufReader::new(file)
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice::<HistoryRecord>(&line).ok())
        .filter(|rec| wanted.contains(&rec.ts))
        .collect()
}

/// Limit the size of the history file. The limit is a number of records and not an age: with a clock
/// that is wrong for a while, every record could look expired and the whole history would be lost.
/// Records older than 30 days are never loaded, even while they are still in the file.
pub fn prune_old_records() -> io::Result<()> {
    match prune_file(&history_file_path(), MAX_RECORDS, PRUNE_SLACK) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Keep the newest `max` lines once there are more than `max + slack`. On any error the original
/// file stays as it was.
fn prune_file(path: &Path, max: usize, slack: usize) -> io::Result<()> {
    let mut count = 0;
    for line in BufReader::new(fs::File::open(path)?).split(b'\n') {
        line?;
        count += 1;
    }
    if count <= max + slack {
        return Ok(());
    }

    let tmp = path.with_extension("tmp");
    let result = write_newest_lines(path, &tmp, count - max).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_newest_lines(path: &Path, tmp: &Path, skip: usize) -> io::Result<()> {
    let reader = BufReader::new(fs::File::open(path)?);
    let mut writer = BufWriter::new(fs::File::create(tmp)?);
    for line in reader.split(b'\n').skip(skip) {
        let mut line = line?;
        line.push(b'\n');
        writer.write_all(&line)?;
    }
    writer.flush()?;
    writer.get_ref().sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique directory per test, removed again on drop.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("pcperf_test_{}_{}", std::process::id(), name));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("history.jsonl")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn append(path: &Path, ts: i64) {
        let rec = HistoryRecord {
            ts,
            cpu_pct: 1.0,
            ram_pct: 2.0,
            disk_active_pct: 3.0,
            net_rx_bps: 0.0,
            net_tx_bps: 0.0,
            top_processes: Vec::new(),
            ..Default::default()
        };
        append_to(path, &rec).unwrap();
    }

    fn timestamps(path: &Path) -> Vec<i64> {
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<HistoryRecord>(l).unwrap().ts)
            .collect()
    }

    #[test]
    fn prune_keeps_the_newest_records_whatever_the_clock_says() {
        let dir = TestDir::new("prune");
        let path = dir.file();
        for ts in [5, 1, 9_999_999_999, 2] {
            append(&path, ts);
        }
        let before = fs::read(&path).unwrap();
        prune_file(&path, 3, 1).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before, "within the slack");

        append(&path, 3);
        prune_file(&path, 3, 1).unwrap();
        assert_eq!(timestamps(&path), [9_999_999_999, 2, 3]);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn prune_write_failure_keeps_original() {
        let dir = TestDir::new("failure");
        let path = dir.file();
        append(&path, 1);
        append(&path, 2);
        let before = fs::read(&path).unwrap();
        fs::create_dir(path.with_extension("tmp")).unwrap();
        assert!(prune_file(&path, 1, 0).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn half_a_line_does_not_spoil_the_next_record() {
        let dir = TestDir::new("torn");
        let path = dir.file();
        append(&path, 1);
        OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"ts\":2,\"cpu").unwrap();
        append(&path, 3);
        let text = fs::read_to_string(&path).unwrap();
        let readable: Vec<i64> = text.lines().filter_map(|l| serde_json::from_str::<HistoryRecord>(l).ok()).map(|r| r.ts).collect();
        assert_eq!(readable, [1, 3]);
    }

    fn process(pid: u32, name: &str, cpu_usage: f32, memory_bytes: u64, io_bytes_per_sec: f64) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent_pid: None,
            name: name.into(),
            exe_path: None,
            cpu_usage,
            gpu_usage: 0.0,
            memory_bytes,
            private_bytes: 0,
            io_bytes_per_sec,
            net_bytes_per_sec: None,
            start_time: 0,
        }
    }

    fn program(name: &str, value: u64) -> ProgramUse {
        ProgramUse { name: name.into(), value }
    }

    #[test]
    fn record_without_readings_has_no_optional_fields() {
        let rec = make_record(&MetricStore::new(), &[process(1, "a", 1.0, 5, 5.0)]);
        assert_eq!((rec.cpu_temp_c, rec.cpu_power_w, rec.gpu_pct), (None, None, None));
        assert_eq!((rec.gpu_temp_c, rec.gpu_power_w, rec.disk_temp_c), (None, None, None));
        let json = serde_json::to_string(&rec).unwrap();
        for key in ["temp", "power", "gpu", "top_mem", "top_io"] {
            assert!(!json.contains(key), "{key} in {json}");
        }
    }

    #[test]
    fn record_is_filled_and_rounded() {
        let mut store = MetricStore::new();
        store.init_gpu_buffers(3); // the third GPU never reports
        let point = |v| DataPoint::new(0.0, v);
        store.cpu_total.push(point(12.3456));
        store.cpu_temp.push(point(61.27));
        store.cpu_power.push(point(45.678));
        store.ram_percent.push(point(80.0));
        store.disk_percent.push(point(30.0));
        store.net_rx.push(point(1234.567));
        for (i, (usage, temp, milliwatts)) in [(10.0, 70.0, 9_000.0), (55.55, 60.0, 123_456.0)].into_iter().enumerate() {
            store.gpu_usage[i].push(point(usage));
            store.gpu_temp[i].push(point(temp));
            store.gpu_power[i].push(point(milliwatts));
        }
        for temp in [0.0, 41.0, 48.0] {
            store.lhm_sensors.disks.push(crate::collector::lhm_client::DiskSensor { temp, ..Default::default() });
        }
        let procs = [
            process(1, "web", 3.333, 40, 0.0),
            process(2, "web", 1.0, 40, 0.0),
            process(3, "game", 9.0, 70, 10.0),
            process(4, "sync", 0.0, 5, 99.9),
            process(5, "tiny", 0.0, 1, 0.0),
        ];
        let rec = make_record(&store, &procs);
        assert_eq!((rec.cpu_pct, rec.net_rx_bps), (12.3, 1235.0));
        assert_eq!((rec.cpu_temp_c, rec.cpu_power_w), (Some(61.3), Some(45.7)));
        assert_eq!((rec.gpu_pct, rec.gpu_temp_c, rec.gpu_power_w), (Some(55.6), Some(70.0), Some(123.5)));
        assert_eq!(rec.disk_temp_c, Some(48.0));
        assert_eq!((rec.top_processes[0].pid, rec.top_processes[1].cpu_pct), (3, 3.3));
        assert_eq!(rec.top_mem, [program("web", 80), program("game", 70), program("sync", 5)]);
        assert_eq!(rec.top_io, [program("sync", 99), program("game", 10)]);

        let back: HistoryRecord = serde_json::from_str(&serde_json::to_string(&rec).unwrap()).unwrap();
        assert_eq!((back.gpu_pct, back.top_mem), (rec.gpu_pct, rec.top_mem));

        store.ram_percent.push(point(79.0));
        store.disk_percent.push(point(29.0));
        let rec = make_record(&store, &procs);
        assert!(rec.top_mem.is_empty() && rec.top_io.is_empty());
    }

    #[test]
    fn diagnose_old_record() {
        let old = |cpu: f64, ram: f64, disk: f64| -> HistoryRecord {
            serde_json::from_str(&format!(
                r#"{{"ts":1,"cpu_pct":{cpu},"ram_pct":{ram},"disk_active_pct":{disk},"net_rx_bps":0.0,"net_tx_bps":0.0,
                "top_processes":[{{"pid":7,"name":"a.exe","cpu_pct":20.0,"memory_bytes":1}}]}}"#
            ))
            .unwrap()
        };
        assert!(diagnose(&old(20.0, 50.0, 10.0)).is_empty());
        assert_eq!(
            diagnose(&old(95.0, 93.0, 100.0)),
            [
                Cause::CpuSaturated { pct: 95.0, processes: vec![("a.exe".into(), 20.0)] },
                Cause::RamNearlyFull { pct: 93.0, programs: vec![] },
                Cause::DiskSaturated { pct: 100.0, programs: vec![] },
            ]
        );
    }

    #[test]
    fn diagnose_names_cpu_users() {
        let snap = |pid, name: &str, cpu_pct| TopProcessSnap { pid, name: name.into(), cpu_pct, memory_bytes: 0 };
        let mut rec = HistoryRecord {
            cpu_pct: 97.0,
            top_processes: vec![snap(0, "idle", 80.0), snap(1, "x", 30.0), snap(2, "web", 25.0), snap(3, "web", 20.0), snap(4, "y", 1.0)],
            ..Default::default()
        };
        assert_eq!(
            diagnose(&rec),
            [Cause::CpuSaturated { pct: 97.0, processes: vec![("web".into(), 45.0), ("x".into(), 30.0)] }]
        );

        let hog = Cause::CpuHog { name: "x".into(), pid: 1, pct: 60.0 };
        rec.top_processes[1].cpu_pct = 60.0;
        assert_eq!(diagnose(&rec), [Cause::CpuSaturated { pct: 97.0, processes: vec![] }, hog.clone()]);
        rec.cpu_pct = 65.0;
        assert_eq!(diagnose(&rec), [hog]);
    }

    #[test]
    fn diagnose_gpu_heat_and_programs() {
        let rec = HistoryRecord {
            ram_pct: RAM_NEARLY_FULL_PCT,
            disk_active_pct: DISK_SATURATED_PCT,
            gpu_pct: Some(GPU_SATURATED_PCT),
            cpu_temp_c: Some(CPU_HOT_C),
            gpu_temp_c: Some(GPU_HOT_C),
            top_mem: vec![program("web", 9)],
            top_io: vec![program("sync", 8)],
            ..Default::default()
        };
        assert_eq!(
            diagnose(&rec),
            [
                Cause::RamNearlyFull { pct: RAM_NEARLY_FULL_PCT, programs: vec![program("web", 9)] },
                Cause::DiskSaturated { pct: DISK_SATURATED_PCT, programs: vec![program("sync", 8)] },
                Cause::GpuSaturated { pct: GPU_SATURATED_PCT },
                Cause::CpuHot { temp_c: CPU_HOT_C },
                Cause::GpuHot { temp_c: GPU_HOT_C },
            ]
        );
    }
}
