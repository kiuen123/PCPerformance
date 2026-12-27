use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use chrono::Utc;
use serde::{Deserialize, Serialize};

const MAX_AGE_SECS: i64 = 30 * 24 * 3600; // 30 days retention

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TopProcessSnap {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub ts: i64, // Unix timestamp (seconds)
    pub cpu_pct: f64,
    pub ram_pct: f64,
    pub disk_active_pct: f64,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    pub top_processes: Vec<TopProcessSnap>,
}

pub fn history_file_path() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("PCPerformance").join("history.jsonl")
    } else {
        std::env::temp_dir().join("pcperf_history.jsonl")
    }
}

pub fn append_record(record: &HistoryRecord) {
    let _ = append_to(&history_file_path(), record);
}

fn append_to(path: &Path, record: &HistoryRecord) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
}

pub fn load_recent_records(max_age_secs: i64) -> Vec<HistoryRecord> {
    let file = match fs::File::open(history_file_path()) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };

    let cutoff = Utc::now().timestamp() - max_age_secs.min(MAX_AGE_SECS);
    BufReader::new(file)
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice::<HistoryRecord>(&line).ok())
        .filter(|rec| rec.ts >= cutoff)
        .collect()
}

/// Prune records older than 30 days on startup so the file stays bounded.
pub fn prune_old_records() {
    let _ = prune_file(&history_file_path(), Utc::now().timestamp() - MAX_AGE_SECS);
}

/// Drop records older than `cutoff`. On any error the original file stays as it was.
fn prune_file(path: &Path, cutoff: i64) -> io::Result<()> {
    let mut has_expired = false;
    for line in BufReader::new(fs::File::open(path)?).split(b'\n') {
        if serde_json::from_slice::<HistoryRecord>(&line?).is_ok_and(|rec| rec.ts < cutoff) {
            has_expired = true;
            break;
        }
    }
    if !has_expired {
        return Ok(());
    }

    let tmp = path.with_extension("tmp");
    let result = write_fresh_records(path, &tmp, cutoff).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_fresh_records(path: &Path, tmp: &Path, cutoff: i64) -> io::Result<()> {
    let reader = BufReader::new(fs::File::open(path)?);
    let mut writer = BufWriter::new(fs::File::create(tmp)?);
    for line in reader.split(b'\n') {
        let mut line = line?;
        if serde_json::from_slice::<HistoryRecord>(&line).is_ok_and(|rec| rec.ts >= cutoff) {
            line.push(b'\n');
            writer.write_all(&line)?;
        }
    }
    writer.flush()?;
    writer.get_ref().sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUTOFF: i64 = 1_000;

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
    fn prune_drops_expired_and_keeps_fresh() {
        let dir = TestDir::new("prune");
        let path = dir.file();
        for ts in [1, CUTOFF - 1, CUTOFF, CUTOFF + 5] {
            append(&path, ts);
        }
        prune_file(&path, CUTOFF).unwrap();
        assert_eq!(timestamps(&path), [CUTOFF, CUTOFF + 5]);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn prune_leaves_file_without_expired_rows_alone() {
        let dir = TestDir::new("fresh");
        let path = dir.file();
        append(&path, CUTOFF + 1);
        OpenOptions::new().append(true).open(&path).unwrap().write_all(b"not json\n").unwrap();
        let before = fs::read(&path).unwrap();
        prune_file(&path, CUTOFF).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);

        fs::write(&path, b"garbage\n\xff\xfe\n").unwrap();
        prune_file(&path, CUTOFF).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"garbage\n\xff\xfe\n");
    }

    #[test]
    fn prune_write_failure_keeps_original() {
        let dir = TestDir::new("failure");
        let path = dir.file();
        append(&path, 1);
        append(&path, CUTOFF + 1);
        let before = fs::read(&path).unwrap();
        fs::create_dir(path.with_extension("tmp")).unwrap();
        assert!(prune_file(&path, CUTOFF).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}
