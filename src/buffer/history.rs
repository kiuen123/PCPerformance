use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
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
    let path = history_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(line) = serde_json::to_string(record) {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{}", line);
        }
    }
}

pub fn load_recent_records(max_age_secs: i64) -> Vec<HistoryRecord> {
    let path = history_file_path();
    let file = match fs::File::open(&path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };

    let cutoff = Utc::now().timestamp() - max_age_secs.min(MAX_AGE_SECS);
    let reader = BufReader::new(file);
    let mut records = Vec::new();
    for line in reader.lines().flatten() {
        if let Ok(rec) = serde_json::from_str::<HistoryRecord>(&line) {
            if rec.ts >= cutoff {
                records.push(rec);
            }
        }
    }
    records
}

/// Prune records older than 30 days on startup so the file stays bounded.
pub fn prune_old_records() {
    let path = history_file_path();
    if !path.exists() {
        return;
    }
    let kept = load_recent_records(MAX_AGE_SECS);
    let tmp = path.with_extension("tmp");
    if let Ok(mut file) = fs::File::create(&tmp) {
        for rec in &kept {
            if let Ok(line) = serde_json::to_string(rec) {
                let _ = writeln!(file, "{}", line);
            }
        }
        let _ = fs::rename(&tmp, &path);
    }
}
