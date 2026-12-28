use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::buffer::history;
use crate::collector::{path_trust, system_tools};

const LHM_WEB_ADDR: &str = "127.0.0.1:8085";
/// Readings older than this are treated as missing rather than shown as current.
const MAX_READING_AGE: Duration = Duration::from_secs(5);
/// Minimum time between two starts of the helper, and how long it may stay silent.
const HELPER_RESTART_DELAY: Duration = Duration::from_secs(10);
const HELPER_SILENCE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum SensorSource {
    #[default]
    None,
    /// Connected to standalone LibreHardwareMonitor Remote Web Server (no helper spawned).
    ExternalWeb,
    /// Standalone LibreHardwareMonitor.exe is running, but Remote Web Server (port 8085) is disabled.
    ExternalNoWeb,
    /// Using bundled lhm_helper.exe.
    Helper,
    /// The bundled helper was not started: users without admin rights could have replaced it.
    HelperBlocked,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct FanSensor {
    pub name: String,
    pub hardware: String,
    pub rpm: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct VoltageSensor {
    pub name: String,
    #[allow(dead_code)]
    pub hardware: String,
    pub volts: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct GpuSensor {
    pub name: String,
    pub load: Option<f64>,
    pub temp: f64,
    pub power: f64,
    pub clock: f64,
    pub fan_pct: Option<f64>,
    pub fan_rpm: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DiskSensor {
    pub name: String,
    pub temp: f64,
    pub life_pct: Option<f64>,
    pub total_read_gb: Option<f64>,
    pub total_written_gb: Option<f64>,
    pub power_on_hours: Option<f64>,
    /// Remaining spare blocks (NVMe).
    pub available_spare_pct: Option<f64>,
    /// Temperature from which the drive itself warns.
    pub warn_temp: Option<f64>,
}

/// Remaining life / spare blocks (percent) at or below which a drive is judged worn.
const LIFE_REPLACE_PCT: f64 = 10.0;
const LIFE_ATTENTION_PCT: f64 = 30.0;
const SPARE_REPLACE_PCT: f64 = 10.0;
const SPARE_ATTENTION_PCT: f64 = 50.0;
/// Degrees below the drive's own warning limit from which it counts as hot.
const WARN_TEMP_MARGIN_C: f64 = 5.0;
pub const HOURS_PER_YEAR: f64 = 8766.0;
/// Five years of continuous use. Says nothing about a fault, so it never means "replace".
const LONG_USE_HOURS: f64 = 5.0 * HOURS_PER_YEAR;

/// Ordered by severity, so the worst finding wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiskHealth {
    Unknown,
    Good,
    Attention,
    ReplaceSoon,
}

impl DiskHealth {
    pub fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Unknown, true) => "Unknown",
            (Self::Unknown, false) => "Không rõ",
            (Self::Good, true) => "Good",
            (Self::Good, false) => "Tốt",
            (Self::Attention, true) => "Attention",
            (Self::Attention, false) => "Cần chú ý",
            (Self::ReplaceSoon, true) => "Replace soon",
            (Self::ReplaceSoon, false) => "Nên thay sớm",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HealthReason {
    LowLife(f64),
    LowSpare(f64),
    Hot { temp: f64, limit: f64 },
    LongUse { hours: f64 },
    /// Neither life left nor spare blocks are reported, as with hard disks.
    NoWearData,
}

impl HealthReason {
    pub fn text(self, english: bool) -> String {
        match (self, english) {
            (Self::LowLife(p), true) => format!("Only {p:.0}% of its rated life is left."),
            (Self::LowLife(p), false) => format!("Chỉ còn {p:.0}% tuổi thọ theo thiết kế."),
            (Self::LowSpare(p), true) => format!("Only {p:.0}% of its spare blocks are left."),
            (Self::LowSpare(p), false) => format!("Chỉ còn {p:.0}% khối dự phòng."),
            (Self::Hot { temp, limit }, true) => {
                format!("Running at {temp:.0} °C, close to or above its own warning limit of {limit:.0} °C.")
            }
            (Self::Hot { temp, limit }, false) => {
                format!("Đang ở {temp:.0} °C, gần hoặc vượt ngưỡng cảnh báo {limit:.0} °C của chính ổ đĩa.")
            }
            (Self::LongUse { hours }, true) => {
                format!("Powered on for {:.1} years in total. That is long use, not a sign of a fault.", hours / HOURS_PER_YEAR)
            }
            (Self::LongUse { hours }, false) => {
                format!("Tổng thời gian bật là {:.1} năm. Đây là dùng lâu, không phải dấu hiệu hỏng.", hours / HOURS_PER_YEAR)
            }
            (Self::NoWearData, true) => "Reports no life or spare block data, so wear cannot be judged.".into(),
            (Self::NoWearData, false) => "Không báo tuổi thọ hay khối dự phòng nên không đánh giá được độ hao mòn.".into(),
        }
    }
}

/// Estimate a drive's condition from what it reports. "Good" needs at least one wear value.
pub fn health(disk: &DiskSensor) -> (DiskHealth, Vec<HealthReason>) {
    let mut verdict = DiskHealth::Unknown;
    let mut reasons = Vec::new();

    let wear = [
        disk.life_pct.map(|p| (p, LIFE_REPLACE_PCT, LIFE_ATTENTION_PCT, HealthReason::LowLife(p))),
        disk.available_spare_pct.map(|p| (p, SPARE_REPLACE_PCT, SPARE_ATTENTION_PCT, HealthReason::LowSpare(p))),
    ];
    for (pct, replace_at, attention_at, reason) in wear.into_iter().flatten() {
        let level = if pct <= replace_at {
            DiskHealth::ReplaceSoon
        } else if pct <= attention_at {
            DiskHealth::Attention
        } else {
            DiskHealth::Good
        };
        if level > DiskHealth::Good {
            reasons.push(reason);
        }
        verdict = verdict.max(level);
    }
    if verdict == DiskHealth::Unknown {
        reasons.push(HealthReason::NoWearData);
    }

    if let Some(limit) = disk.warn_temp.filter(|limit| disk.temp > 0.0 && disk.temp >= limit - WARN_TEMP_MARGIN_C) {
        reasons.push(HealthReason::Hot { temp: disk.temp, limit });
        verdict = verdict.max(DiskHealth::Attention);
    }
    if let Some(hours) = disk.power_on_hours.filter(|h| *h >= LONG_USE_HOURS) {
        reasons.push(HealthReason::LongUse { hours });
        verdict = verdict.max(DiskHealth::Attention);
    }
    (verdict, reasons)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct BatterySensor {
    pub name: String,
    pub charge_pct: Option<f64>,
    pub charge_rate_w: Option<f64>,
    pub voltage_v: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LhmSnapshot {
    pub source: SensorSource,
    pub memory_temp: Option<f64>,
    pub fans: Vec<FanSensor>,
    pub voltages: Vec<VoltageSensor>,
    pub gpus: Vec<GpuSensor>,
    pub disks: Vec<DiskSensor>,
    pub battery: Option<BatterySensor>,
}

#[derive(Deserialize, Debug)]
struct LhmTelemetry {
    pub cpu_temp: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub cpu_load: Option<f64>,
    pub cpu_power: Option<f64>,
    pub cpu_clock: Option<f64>,
    pub memory_temp: Option<f64>,
    #[serde(default)]
    pub fans: Vec<FanSensor>,
    #[serde(default)]
    pub voltages: Vec<VoltageSensor>,
    #[serde(default)]
    pub gpus: Vec<GpuSensor>,
    #[serde(default)]
    pub disks: Vec<DiskSensor>,
    pub battery: Option<BatterySensor>,
}

/// Headline CPU/GPU values. None when the source does not report them.
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub struct Readings {
    pub cpu_temp: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub cpu_load: Option<f64>,
    pub cpu_power: Option<f64>,
    pub cpu_clock: Option<f64>,
}

#[derive(Default)]
struct SensorState {
    readings: Readings,
    snapshot: LhmSnapshot,
    updated: Option<Instant>,
}

impl SensorState {
    fn is_live(&self) -> bool {
        self.updated.is_some_and(|t| t.elapsed() < MAX_READING_AGE)
    }
}

fn positive(v: f64) -> Option<f64> {
    (v > 0.0).then_some(v)
}

/// Drives and memory modules also list their limits (e.g. "Critical Temperature") as temperatures.
fn is_temp_limit(name_lower: &str) -> bool {
    ["warning", "critical", "limit", "threshold", "distance"].iter().any(|w| name_lower.contains(w))
}

fn is_main_drive_temp(name_lower: &str) -> bool {
    name_lower == "temperature" || name_lower == "composite temperature"
}

/// The latest readings, written by the app for its separate `--mcp` process.
#[derive(Deserialize, Serialize)]
pub struct SavedSensors {
    /// Unix timestamp (seconds).
    pub ts: i64,
    pub readings: Readings,
    pub snapshot: LhmSnapshot,
}

fn saved_sensors_path() -> PathBuf {
    history::history_file_path().with_file_name("sensors.json")
}

pub fn read_saved_sensors() -> Option<SavedSensors> {
    serde_json::from_slice(&std::fs::read(saved_sensors_path()).ok()?).ok()
}

#[derive(Default)]
struct SharedState {
    state: RwLock<SensorState>,
}

impl SharedState {
    fn publish(&self, readings: Readings, snapshot: LhmSnapshot) {
        *self.state.write() = SensorState { readings, snapshot, updated: Some(Instant::now()) };
    }

    /// Record which source is expected while there is no data from it.
    fn set_source_without_data(&self, source: SensorSource) {
        *self.state.write() = SensorState {
            snapshot: LhmSnapshot { source, ..Default::default() },
            ..Default::default()
        };
    }

    fn is_live(&self) -> bool {
        self.state.read().is_live()
    }

    fn live_readings(&self) -> Readings {
        let state = self.state.read();
        if state.is_live() { state.readings } else { Readings::default() }
    }

    fn parse_and_store_helper(&self, line: &str) {
        let Ok(t) = serde_json::from_str::<LhmTelemetry>(line) else {
            return;
        };
        self.publish(
            Readings {
                cpu_temp: t.cpu_temp.and_then(positive),
                gpu_temp: t.gpu_temp.and_then(positive),
                cpu_load: t.cpu_load.and_then(positive),
                cpu_power: t.cpu_power.and_then(positive),
                cpu_clock: t.cpu_clock.and_then(positive),
            },
            LhmSnapshot {
                source: SensorSource::Helper,
                memory_temp: t.memory_temp.and_then(positive),
                fans: t.fans,
                voltages: t.voltages,
                gpus: t.gpus,
                disks: t.disks,
                battery: t.battery,
            },
        );
    }

    /// Parse the recursive JSON tree served by LibreHardwareMonitor's Remote Web Server (/data.json).
    fn parse_and_store_lhm_web(&self, body: &str) -> bool {
        let root: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(_) => return false,
        };

        let mut acc = WebAcc::default();
        walk_lhm_node(&root, "", "", &mut acc);
        if !acc.found_hardware {
            return false; // some other program is using the port
        }

        let cpu_temp = if acc.cpu_package_temp > 0.0 {
            acc.cpu_package_temp
        } else if acc.cpu_tdie_temp > 0.0 {
            acc.cpu_tdie_temp
        } else if acc.cpu_core_max_temp > 0.0 {
            acc.cpu_core_max_temp
        } else if acc.cpu_any_temp > 0.0 {
            acc.cpu_any_temp
        } else {
            acc.mb_cpu_temp
        };

        let cpu_clock = if acc.cpu_clock_count > 0 {
            acc.cpu_clock_sum / acc.cpu_clock_count as f64
        } else {
            acc.cpu_any_clock
        };

        self.publish(
            Readings {
                cpu_temp: positive(cpu_temp),
                gpu_temp: positive(acc.gpu_temp),
                cpu_load: positive(acc.cpu_load),
                cpu_power: positive(acc.cpu_power),
                cpu_clock: positive(cpu_clock),
            },
            LhmSnapshot {
                source: SensorSource::ExternalWeb,
                memory_temp: positive(acc.memory_temp),
                fans: acc.fans,
                voltages: acc.voltages,
                gpus: acc.gpus,
                disks: acc.disks,
                battery: acc.battery,
            },
        );
        true
    }
}

#[derive(Default)]
struct WebAcc {
    found_hardware: bool,
    cpu_package_temp: f64,
    cpu_tdie_temp: f64,
    cpu_core_max_temp: f64,
    cpu_any_temp: f64,
    mb_cpu_temp: f64,
    cpu_load: f64,
    cpu_power: f64,
    cpu_clock_sum: f64,
    cpu_clock_count: u32,
    cpu_any_clock: f64,
    gpu_temp: f64,
    memory_temp: f64,
    fans: Vec<FanSensor>,
    voltages: Vec<VoltageSensor>,
    gpus: Vec<GpuSensor>,
    disks: Vec<DiskSensor>,
    battery: Option<BatterySensor>,
}

fn parse_lhm_number(s: &str) -> Option<f64> {
    let token = s.split_whitespace().next()?;
    if token.is_empty() || token == "-" {
        return None;
    }
    let normalized = token.replace(',', ".");
    let val = normalized.parse::<f64>().ok()?;
    if val.is_finite() { Some(val) } else { None }
}

fn detect_hw_kind(node: &Value) -> Option<&'static str> {
    let img = node.get("ImageURL").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    if img.contains("cpu") {
        Some("cpu")
    } else if img.contains("mainboard") || img.contains("chip") {
        Some("mb")
    } else if img.contains("nvidia") || img.contains("ati") || img.contains("amd") || img.contains("intel") {
        Some("gpu")
    } else if img.contains("hdd") || img.contains("ssd") || img.contains("nvme") {
        Some("storage")
    } else if img.contains("ram") {
        Some("memory")
    } else if img.contains("battery") {
        Some("battery")
    } else {
        None
    }
}

fn collect_gpu_node(node: &Value, name: &str, acc: &mut WebAcc) {
    let mut gpu = GpuSensor {
        name: name.to_string(),
        ..Default::default()
    };
    fn walk_gpu(n: &Value, category: &str, gpu: &mut GpuSensor) {
        let text = n.get("Text").and_then(|v| v.as_str()).unwrap_or("");
        let lower = text.to_lowercase();
        let next_cat = if n.get("Children").and_then(|c| c.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            match lower.as_str() {
                "temperatures" | "load" | "powers" | "clocks" | "controls" | "fans" => lower.as_str(),
                _ => category,
            }
        } else {
            category
        };
        if let Some(val_str) = n.get("Value").and_then(|v| v.as_str()) {
            if let Some(val) = parse_lhm_number(val_str) {
                match next_cat {
                    "temperatures" if val > 0.0 => {
                        if gpu.temp == 0.0 || lower.contains("core") {
                            gpu.temp = val;
                        }
                    }
                    "load" if lower.contains("core") && val >= 0.0 => gpu.load = Some(val),
                    // Integrated GPUs only report Direct3D engines
                    "load" if lower == "d3d 3d" && val >= 0.0 => gpu.load = gpu.load.or(Some(val)),
                    "powers" if val > 0.0 => {
                        if gpu.power == 0.0 || lower.contains("package") || lower.contains("total") || lower.contains("core") {
                            gpu.power = val;
                        }
                    }
                    "clocks" if lower.contains("core") && val > 0.0 => gpu.clock = val,
                    "controls" if lower.contains("fan") && val >= 0.0 => gpu.fan_pct = Some(val),
                    "fans" if val >= 0.0 && gpu.fan_rpm == 0.0 => gpu.fan_rpm = val,
                    _ => {}
                }
            }
        }
        if let Some(children) = n.get("Children").and_then(|c| c.as_array()) {
            for ch in children {
                walk_gpu(ch, next_cat, gpu);
            }
        }
    }
    walk_gpu(node, "", &mut gpu);
    if acc.gpu_temp == 0.0 && gpu.temp > 0.0 {
        acc.gpu_temp = gpu.temp;
    }
    acc.gpus.push(gpu);
}

fn collect_storage_node(node: &Value, name: &str, acc: &mut WebAcc) {
    let mut disk = DiskSensor {
        name: name.to_string(),
        ..Default::default()
    };
    // The drive's limits refer to its main temperature. Extra sensors may run much hotter.
    fn walk_disk(n: &Value, category: &str, disk: &mut DiskSensor, main_temp: &mut Option<f64>) {
        let text = n.get("Text").and_then(|v| v.as_str()).unwrap_or("");
        let lower = text.to_lowercase();
        let next_cat = if n.get("Children").and_then(|c| c.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            match lower.as_str() {
                "temperatures" | "levels" | "factors" | "data" => lower.as_str(),
                _ => category,
            }
        } else {
            category
        };
        if let Some(val_str) = n.get("Value").and_then(|v| v.as_str()) {
            if let Some(val) = parse_lhm_number(val_str) {
                match next_cat {
                    "temperatures" if val > 0.0 && !is_temp_limit(&lower) => {
                        if val > disk.temp { disk.temp = val; }
                        if is_main_drive_temp(&lower) { *main_temp = Some(val); }
                    }
                    "temperatures" if val > 0.0 && lower.contains("warning") => disk.warn_temp = Some(val),
                    "levels" if lower.contains("life") || lower.contains("health") => {
                        disk.life_pct = Some(val);
                    }
                    // What older versions report instead of the life left
                    "levels" if lower == "percentage used" && disk.life_pct.is_none() => {
                        disk.life_pct = Some((100.0 - val).max(0.0));
                    }
                    // Exact name: "Available Spare Threshold" is a limit.
                    "levels" if lower == "available spare" => disk.available_spare_pct = Some(val),
                    "factors" if lower == "power on hours" => disk.power_on_hours = positive(val),
                    "data" => {
                        if lower.contains("written") {
                            disk.total_written_gb = Some(val);
                        } else if lower.contains("read") {
                            disk.total_read_gb = Some(val);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(children) = n.get("Children").and_then(|c| c.as_array()) {
            for ch in children {
                walk_disk(ch, next_cat, disk, main_temp);
            }
        }
    }
    let mut main_temp = None;
    walk_disk(node, "", &mut disk, &mut main_temp);
    disk.temp = main_temp.unwrap_or(disk.temp);
    acc.disks.push(disk);
}

fn walk_lhm_node(node: &Value, hw_kind: &str, hw_name: &str, acc: &mut WebAcc) {
    let text = node.get("Text").and_then(|v| v.as_str()).unwrap_or("");
    let lower = text.to_lowercase();
    let detected = detect_hw_kind(node);
    acc.found_hardware |= detected.is_some();

    // Dispatch dedicated collectors for GPU and Storage hardware nodes
    if let Some("gpu") = detected {
        collect_gpu_node(node, text, acc);
        return;
    }
    if let Some("storage") = detected {
        collect_storage_node(node, text, acc);
        return;
    }

    let (next_kind, next_name) = match detected {
        Some(k) => (k, text),
        None => (hw_kind, hw_name),
    };

    // Leaf sensor check using Type or category inferred from parent Value unit
    if let Some(val_str) = node.get("Value").and_then(|v| v.as_str()) {
        let typ = node.get("Type").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let unit_lower = val_str.to_lowercase();
        if let Some(val) = parse_lhm_number(val_str) {
            let is_temp = typ == "temperature" || unit_lower.contains("°c");
            let is_fan = typ == "fan" || unit_lower.contains("rpm");
            let is_volt = typ == "voltage" || (unit_lower.ends_with(" v") && !unit_lower.contains("mv"));
            let is_power = typ == "power" || (unit_lower.ends_with(" w") && !unit_lower.contains("kw"));
            let is_load = typ == "load" || unit_lower.ends_with('%');
            let is_clock = typ == "clock" || unit_lower.contains("mhz");

            if is_fan && val >= 0.0 {
                acc.fans.push(FanSensor {
                    name: text.to_string(),
                    hardware: next_name.to_string(),
                    rpm: val,
                });
            } else if is_volt && val > 0.0 {
                acc.voltages.push(VoltageSensor {
                    name: text.to_string(),
                    hardware: next_name.to_string(),
                    volts: val,
                });
            }

            match next_kind {
                "cpu" => {
                    if is_temp && val > 0.0 && !is_temp_limit(&lower) {
                        if lower.contains("package") { acc.cpu_package_temp = val; }
                        else if lower.contains("tdie") || lower.contains("tctl") { acc.cpu_tdie_temp = val; }
                        else if (lower.contains("core") || lower.contains("ccd")) && lower.contains("max") { acc.cpu_core_max_temp = val; }
                        if val > acc.cpu_any_temp { acc.cpu_any_temp = val; }
                    } else if is_load && lower.contains("total") {
                        acc.cpu_load = val;
                    } else if is_power && val > 0.0 {
                        if lower.contains("package")
                            || lower.contains("total")
                            || (acc.cpu_power == 0.0 && lower.contains("cpu"))
                        {
                            acc.cpu_power = val;
                        }
                    } else if is_clock && val > 0.0 && !lower.contains("bus") && !lower.contains("memory") {
                        if lower.contains("core") {
                            acc.cpu_clock_sum += val;
                            acc.cpu_clock_count += 1;
                        } else if val > acc.cpu_any_clock {
                            acc.cpu_any_clock = val;
                        }
                    }
                }
                "mb" => {
                    if is_temp && val > 0.0 && (lower.contains("cpu") || lower.contains("peci")) {
                        acc.mb_cpu_temp = val;
                    }
                }
                "memory" => {
                    if is_temp && !is_temp_limit(&lower) && val > acc.memory_temp {
                        acc.memory_temp = val;
                    }
                }
                "battery" => {
                    let bat = acc.battery.get_or_insert_with(|| BatterySensor {
                        name: next_name.to_string(),
                        ..Default::default()
                    });
                    if is_load && lower.contains("charge") {
                        bat.charge_pct = Some(val);
                    } else if is_power && lower.contains("rate") {
                        bat.charge_rate_w = Some(val);
                    } else if is_volt {
                        bat.voltage_v = Some(val);
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(children) = node.get("Children").and_then(|c| c.as_array()) {
        for ch in children {
            walk_lhm_node(ch, next_kind, next_name, acc);
        }
    }
}

/// Lightweight HTTP GET to http://127.0.0.1:8085/data.json with short timeout.
fn fetch_lhm_web_json() -> Option<String> {
    let addr: SocketAddr = LHM_WEB_ADDR.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(350)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(350)));

    let req = format!(
        "GET /data.json HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        LHM_WEB_ADDR
    );
    stream.write_all(req.as_bytes()).ok()?;

    // Generous cap; a real sensor tree is around 100 KB.
    let mut resp = Vec::new();
    stream.take(16 * 1024 * 1024).read_to_end(&mut resp).ok()?;
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_lowercase();
    let body = &resp[split + 4..];
    if !head.starts_with("http/1.") || !head.lines().next()?.contains(" 200") {
        return None;
    }
    let body = if head.contains("transfer-encoding: chunked") { decode_chunked(body) } else { body.to_vec() };
    Some(String::from_utf8_lossy(&body).into_owned())
}

/// Read a running LibreHardwareMonitor web server once, without a client or the helper.
pub fn read_web_once() -> Option<(Readings, LhmSnapshot)> {
    let shared = SharedState::default();
    shared.parse_and_store_lhm_web(&fetch_lhm_web_json()?).then(|| {
        let state = shared.state.into_inner();
        (state.readings, state.snapshot)
    })
}

/// Join an HTTP chunked body. Works on bytes: a chunk may end in the middle of a character.
fn decode_chunked(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&rest[..eol]);
        let Ok(len) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        rest = &rest[eol + 2..];
        if len == 0 || len > rest.len() {
            out.extend_from_slice(&rest[..len.min(rest.len())]);
            break;
        }
        out.extend_from_slice(&rest[..len]);
        rest = rest[len..].strip_prefix(b"\r\n").unwrap_or(&rest[len..]);
    }
    out
}

/// Check if standalone LibreHardwareMonitor.exe is currently running.
fn is_standalone_lhm_running() -> bool {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let name = p.name().to_string_lossy().to_lowercase();
        name == "librehardwaremonitor.exe" || name == "librehardwaremonitor"
    })
}

/// The bundled sensor reader process.
#[derive(Default)]
struct Helper {
    child: Option<(Child, thread::JoinHandle<()>)>,
    /// Last start, or last time the computer woke up.
    started: Option<Instant>,
    last_check: Option<Instant>,
    /// Set on exit so the supervisor cannot start another one afterwards.
    shut_down: bool,
}

impl Helper {
    fn stop(&mut self) {
        if let Some((mut child, reader)) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            // Its last lines must not be published over data from another source afterwards.
            let _ = reader.join();
        }
    }

    /// Keep one working helper running: start it, and replace it if it died or went silent.
    fn ensure_running(&mut self, shared: &Arc<SharedState>) {
        // This runs every second. After a long gap the computer was asleep, and so was the helper.
        let slept = self.last_check.replace(Instant::now()).is_some_and(|t| t.elapsed() > HELPER_RESTART_DELAY);
        if slept && self.child.is_some() {
            self.started = Some(Instant::now());
        }
        let age = self.started.map(|t| t.elapsed());
        if let Some((child, _)) = &mut self.child {
            let exited = !matches!(child.try_wait(), Ok(None));
            let silent = is_silent(age, shared.state.read().updated.map(|t| t.elapsed()));
            if !exited && !silent {
                return;
            }
            self.stop();
        }
        if self.shut_down || age.is_some_and(|a| a < HELPER_RESTART_DELAY) {
            return;
        }
        self.started = Some(Instant::now());
        match find_helper() {
            HelperExe::Usable(exe) => self.child = spawn_helper(&exe, shared),
            HelperExe::Unsafe => shared.set_source_without_data(SensorSource::HelperBlocked),
            HelperExe::Missing => {}
        }
    }
}

/// Whether the helper sent nothing for too long, counted from its last line or else from its start.
fn is_silent(since_start: Option<Duration>, since_reading: Option<Duration>) -> bool {
    since_start.is_some_and(|start| since_reading.map_or(start, |r| r.min(start)) > HELPER_SILENCE_LIMIT)
}

enum HelperExe {
    Usable(PathBuf),
    /// Found, but in a folder that users without admin rights can change.
    Unsafe,
    Missing,
}

fn find_helper() -> HelperExe {
    let mut found = helper_candidates().unwrap_or_default().into_iter().filter(|p| p.exists()).peekable();
    if found.peek().is_none() {
        return HelperExe::Missing;
    }
    // The resolved path is the one that was checked, so it is also the one to start.
    found
        .filter_map(|p| path_trust::resolve_local(&p))
        .find(|p| p.parent().is_some_and(path_trust::is_admin_only))
        .map_or(HelperExe::Unsafe, HelperExe::Usable)
}

fn helper_candidates() -> Option<Vec<PathBuf>> {
    // Only places next to this executable: the helper runs with this app's admin rights, so it
    // must never be picked up from the current directory.
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    let bundled = Path::new("lhm_helper").join("bin_out").join("lhm_helper.exe");
    let mut candidates = vec![exe_dir.join("lhm_helper.exe"), exe_dir.join(&bundled)];
    // Development layout: <repo>/target/<profile>/pc-performance.exe
    if let Some(target) = exe_dir.parent().filter(|p| p.ends_with("target")) {
        candidates.extend(target.parent().map(|repo| repo.join(&bundled)));
    }
    Some(candidates)
}

fn spawn_helper(exe: &Path, shared: &Arc<SharedState>) -> Option<(Child, thread::JoinHandle<()>)> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;

    let mut cmd = Command::new(exe);
    // The helper exits when its stdin closes, so it cannot outlive this app even after a crash.
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    cmd.current_dir(exe.parent()?);
    // Any program of the user can set the user's environment variables. These make .NET load other
    // files, and PATH is searched for DLLs, so neither may reach a process with admin rights.
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_uppercase();
        if ["DOTNET_", "CORECLR_", "COR_", "COMPLUS_"].iter().any(|prefix| upper.starts_with(prefix)) {
            cmd.env_remove(&name);
        }
    }
    cmd.env("PATH", system_tools::system_dir());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let shared = Arc::clone(shared);
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            shared.parse_and_store_helper(line.trim());
        }
    });
    Some((child, reader))
}

/// Pick the sensor source every second: a running LibreHardwareMonitor wins, because two programs
/// reading the same chips disturb each other; otherwise the bundled helper is used.
fn supervise(shared: Arc<SharedState>, helper: Arc<Mutex<Helper>>) {
    // The helper needs admin rights to read most sensors.
    let elevated = system_tools::is_elevated();
    let mut standalone_running = false;
    for tick in 0u64.. {
        if helper.lock().shut_down {
            return;
        }
        let web = fetch_lhm_web_json().filter(|body| shared.parse_and_store_lhm_web(body));
        if let Some(body) = web {
            let mut helper = helper.lock();
            if helper.child.is_some() {
                helper.stop();
                shared.parse_and_store_lhm_web(&body);
            }
            standalone_running = true;
        } else {
            if tick % 5 == 0 {
                standalone_running = is_standalone_lhm_running();
            }
            if standalone_running {
                helper.lock().stop();
                // One slow web answer must not blank the display.
                if !shared.is_live() || shared.state.read().snapshot.source == SensorSource::Helper {
                    shared.set_source_without_data(SensorSource::ExternalNoWeb);
                }
            } else {
                let source = shared.state.read().snapshot.source;
                if source == SensorSource::ExternalNoWeb {
                    shared.set_source_without_data(SensorSource::None);
                }
                if elevated {
                    helper.lock().ensure_running(&shared);
                }
            }
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[derive(Clone)]
pub struct LhmClient {
    shared: Arc<SharedState>,
    helper: Arc<Mutex<Helper>>,
}

impl LhmClient {
    pub fn new() -> Self {
        let client = Self { shared: Arc::default(), helper: Arc::default() };
        let (shared, helper) = (Arc::clone(&client.shared), Arc::clone(&client.helper));
        thread::spawn(move || supervise(shared, helper));
        client
    }

    /// Terminate the helper process cleanly when the application exits.
    pub fn shutdown(&self) {
        let mut helper = self.helper.lock();
        helper.shut_down = true;
        helper.stop();
    }

    pub fn get_cpu_temp(&self) -> Option<f64> {
        self.shared.live_readings().cpu_temp
    }

    pub fn get_gpu_temp(&self) -> Option<f64> {
        self.shared.live_readings().gpu_temp
    }

    pub fn get_cpu_load(&self) -> Option<f64> {
        self.shared.live_readings().cpu_load
    }

    pub fn get_cpu_power(&self) -> Option<f64> {
        self.shared.live_readings().cpu_power
    }

    pub fn get_cpu_clock(&self) -> Option<f64> {
        self.shared.live_readings().cpu_clock
    }

    /// Save the current readings for the `--mcp` process. Does nothing without live data.
    pub fn save_sensors(&self) {
        let saved = {
            let state = self.shared.state.read();
            if !state.is_live() {
                return;
            }
            SavedSensors { ts: chrono::Utc::now().timestamp(), readings: state.readings, snapshot: state.snapshot.clone() }
        };
        let path = saved_sensors_path();
        let tmp = path.with_extension("tmp");
        // Written elsewhere first, so a reader never sees half a file.
        let _ = serde_json::to_vec(&saved).map_err(std::io::Error::from).and_then(|json| std::fs::write(&tmp, json)).and_then(|()| std::fs::rename(&tmp, &path));
    }

    /// Latest sensor lists; only the source is set while there is no current data.
    pub fn get_snapshot(&self) -> LhmSnapshot {
        let state = self.shared.state.read();
        match state.snapshot.source {
            _ if state.is_live() => state.snapshot.clone(),
            source @ (SensorSource::ExternalNoWeb | SensorSource::HelperBlocked) => LhmSnapshot { source, ..Default::default() },
            _ => LhmSnapshot::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sensor(name: &str, value: &str, kind: &str) -> Value {
        json!({ "Text": name, "Value": value, "Type": kind, "Children": [] })
    }

    fn sample_tree() -> String {
        json!({ "Text": "Sensor", "Children": [{ "Text": "PC", "ImageURL": "images_icon/computer.png", "Children": [
            { "Text": "Xeon", "ImageURL": "images_icon/cpu.png", "Children": [
                { "Text": "Temperatures", "ImageURL": "images_icon/temperature.png", "Children": [
                    sensor("CPU Core #1", "36,0 °C", "Temperature"),
                    sensor("CPU Core #1 Distance to TjMax", "60,0 °C", "Temperature")] }] },
            { "Text": "SK hynix PC801", "ImageURL": "images_icon/hdd.png", "Children": [
                { "Text": "Temperatures", "ImageURL": "images_icon/temperature.png", "Children": [
                    sensor("Composite Temperature", "38,0 °C", "Temperature"),
                    sensor("Temperature #2", "71,0 °C", "Temperature"),
                    sensor("Warning Temperature", "84,0 °C", "Temperature"),
                    sensor("Critical Temperature", "85,0 °C", "Temperature")] },
                { "Text": "Levels", "ImageURL": "images_icon/level.png", "Children": [
                    sensor("Life", "94,0 %", "Level"),
                    sensor("Available Spare", "100,0 %", "Level"),
                    sensor("Available Spare Threshold", "5,0 %", "Level"),
                    sensor("Percentage Used", "6,0 %", "Level")] },
                { "Text": "Factors", "ImageURL": "images_icon/factor.png", "Children": [
                    sensor("Power On Count", "361,000", "Factor"),
                    sensor("Power On Hours", "12377,000", "Factor")] }] },
        ] }] })
        .to_string()
    }

    #[test]
    fn limits_are_not_read_as_temperatures() {
        let shared = SharedState::default();
        assert!(!shared.parse_and_store_lhm_web("{}"), "not LibreHardwareMonitor");
        assert!(!shared.is_live());
        assert!(shared.parse_and_store_lhm_web(&sample_tree()));
        assert_eq!(shared.state.read().snapshot.disks[0].temp, 38.0);
        assert_eq!(shared.live_readings().cpu_temp, Some(36.0));
    }

    #[test]
    fn drive_wear_values_are_read_from_both_sources() {
        let shared = SharedState::default();
        assert!(shared.parse_and_store_lhm_web(&sample_tree()));
        let values = |shared: &SharedState| {
            let d = shared.state.read().snapshot.disks[0].clone();
            (d.life_pct, d.available_spare_pct, d.warn_temp, d.power_on_hours)
        };
        let expected = (Some(94.0), Some(100.0), Some(84.0), Some(12377.0));
        assert_eq!(values(&shared), expected);

        shared.parse_and_store_helper(
            r#"{"disks":[{"name":"d","temp":30.0,"life_pct":94,"available_spare_pct":100,"warn_temp":84,"power_on_hours":12377}]}"#,
        );
        assert_eq!(values(&shared), expected);
        // An older helper does not send the new fields.
        shared.parse_and_store_helper(r#"{"disks":[{"name":"d","temp":30.0}]}"#);
        assert_eq!(values(&shared), (None, None, None, None));
    }

    #[test]
    fn health_follows_wear_and_heat() {
        let ssd = |life, spare| DiskSensor {
            temp: 40.0,
            life_pct: Some(life),
            available_spare_pct: Some(spare),
            warn_temp: Some(84.0),
            ..Default::default()
        };
        assert_eq!(health(&ssd(94.0, 100.0)), (DiskHealth::Good, vec![]));
        assert_eq!(health(&ssd(30.0, 100.0)), (DiskHealth::Attention, vec![HealthReason::LowLife(30.0)]));
        assert_eq!(health(&ssd(10.0, 100.0)).0, DiskHealth::ReplaceSoon);
        assert_eq!(health(&ssd(94.0, 40.0)).0, DiskHealth::Attention);
        assert_eq!(health(&ssd(94.0, 5.0)), (DiskHealth::ReplaceSoon, vec![HealthReason::LowSpare(5.0)]));

        let hot = DiskSensor { temp: 85.0, ..ssd(94.0, 100.0) };
        assert_eq!(health(&hot), (DiskHealth::Attention, vec![HealthReason::Hot { temp: 85.0, limit: 84.0 }]));
    }

    #[test]
    fn hours_alone_never_mean_replace_and_no_data_is_not_good() {
        let hdd = |hours| DiskSensor { temp: 30.0, power_on_hours: Some(hours), ..Default::default() };
        assert_eq!(health(&hdd(20_000.0)), (DiskHealth::Unknown, vec![HealthReason::NoWearData]));
        let (verdict, reasons) = health(&hdd(200_000.0));
        assert_eq!(verdict, DiskHealth::Attention);
        assert!(reasons.contains(&HealthReason::LongUse { hours: 200_000.0 }));
        assert_eq!(health(&DiskSensor::default()).0, DiskHealth::Unknown);
    }

    #[test]
    fn percentage_used_is_the_fallback_for_life() {
        let life = |levels: Value| {
            let node = json!({ "Text": "Drive", "Children": [{ "Text": "Levels", "Children": levels }] });
            let mut acc = WebAcc::default();
            collect_storage_node(&node, "Drive", &mut acc);
            acc.disks[0].life_pct
        };
        let used = sensor("Percentage Used", "96,0 %", "Level");
        assert_eq!(life(json!([used])), Some(4.0));
        assert_eq!(life(json!([used, sensor("Life", "93,0 %", "Level")])), Some(93.0));
        assert_eq!(life(json!([sensor("Life", "93,0 %", "Level"), used])), Some(93.0));
    }

    #[test]
    fn helper_silence_counts_from_its_last_line() {
        let secs = |s| Some(Duration::from_secs(s));
        assert!(!is_silent(secs(3600), secs(6)), "one slow reading");
        assert!(is_silent(secs(3600), secs(31)));
        assert!(!is_silent(secs(5), secs(600)), "just started; the reading is from another source");
        assert!(!is_silent(secs(29), None));
        assert!(is_silent(secs(31), None));
    }

    #[test]
    fn blocked_helper_is_reported() {
        let client = LhmClient { shared: Arc::default(), helper: Arc::default() };
        client.shared.set_source_without_data(SensorSource::HelperBlocked);
        assert_eq!(client.get_snapshot().source, SensorSource::HelperBlocked);
    }

    #[test]
    fn old_readings_disappear() {
        let client = LhmClient { shared: Arc::default(), helper: Arc::default() };
        client.shared.parse_and_store_helper(r#"{"cpu_temp":50.0,"disks":[{"name":"d","temp":30.0}]}"#);
        assert_eq!(client.get_cpu_temp(), Some(50.0));
        assert_eq!(client.get_snapshot().disks.len(), 1);

        client.shared.state.write().updated = Instant::now().checked_sub(MAX_READING_AGE);
        assert_eq!(client.get_cpu_temp(), None);
        assert_eq!(client.get_snapshot().source, SensorSource::None);
        assert!(client.get_snapshot().disks.is_empty());
    }

    #[test]
    fn chunk_border_inside_a_character() {
        let text = "36 °C".as_bytes(); // "°" is two bytes; split between them
        let mut body = b"4\r\n".to_vec();
        body.extend_from_slice(&text[..4]);
        body.extend_from_slice(b"\r\n2;x=y\r\n");
        body.extend_from_slice(&text[4..]);
        body.extend_from_slice(b"\r\n0\r\n\r\n");
        assert_eq!(decode_chunked(&body), text);
        assert_eq!(decode_chunked(b"ff\r\nabc"), b"abc");
    }
}
