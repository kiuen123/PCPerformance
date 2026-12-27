use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use serde_json::Value;

use crate::collector::system_tools;

const LHM_WEB_ADDR: &str = "127.0.0.1:8085";
/// Readings older than this are treated as missing rather than shown as current.
const MAX_READING_AGE: Duration = Duration::from_secs(5);
/// Minimum time between two starts of the helper, and how long it may stay silent.
const HELPER_RESTART_DELAY: Duration = Duration::from_secs(10);
const HELPER_SILENCE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SensorSource {
    #[default]
    None,
    /// Connected to standalone LibreHardwareMonitor Remote Web Server (no helper spawned).
    ExternalWeb,
    /// Standalone LibreHardwareMonitor.exe is running, but Remote Web Server (port 8085) is disabled.
    ExternalNoWeb,
    /// Using bundled lhm_helper.exe.
    Helper,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FanSensor {
    pub name: String,
    pub hardware: String,
    pub rpm: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VoltageSensor {
    pub name: String,
    #[allow(dead_code)]
    pub hardware: String,
    pub volts: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct GpuSensor {
    pub name: String,
    pub load: Option<f64>,
    pub temp: f64,
    pub power: f64,
    pub clock: f64,
    pub fan_pct: Option<f64>,
    #[allow(dead_code)]
    pub fan_rpm: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DiskSensor {
    pub name: String,
    pub temp: f64,
    pub life_pct: Option<f64>,
    pub total_read_gb: Option<f64>,
    pub total_written_gb: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct BatterySensor {
    pub name: String,
    pub charge_pct: Option<f64>,
    pub charge_rate_w: Option<f64>,
    pub voltage_v: Option<f64>,
}

#[derive(Clone, Debug, Default)]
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
#[derive(Clone, Copy, Default)]
struct Readings {
    cpu_temp: Option<f64>,
    gpu_temp: Option<f64>,
    cpu_load: Option<f64>,
    cpu_power: Option<f64>,
    cpu_clock: Option<f64>,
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
    fn walk_disk(n: &Value, category: &str, disk: &mut DiskSensor) {
        let text = n.get("Text").and_then(|v| v.as_str()).unwrap_or("");
        let lower = text.to_lowercase();
        let next_cat = if n.get("Children").and_then(|c| c.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            match lower.as_str() {
                "temperatures" | "levels" | "data" => lower.as_str(),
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
                    }
                    "levels" if lower.contains("life") || lower.contains("health") => {
                        disk.life_pct = Some(val);
                    }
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
                walk_disk(ch, next_cat, disk);
            }
        }
    }
    walk_disk(node, "", &mut disk);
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
    started: Option<Instant>,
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
        let age = self.started.map(|t| t.elapsed());
        if let Some((child, _)) = &mut self.child {
            let exited = !matches!(child.try_wait(), Ok(None));
            let silent = !shared.is_live() && age.is_some_and(|a| a > HELPER_SILENCE_LIMIT);
            if !exited && !silent {
                return;
            }
            self.stop();
        }
        if self.shut_down || age.is_some_and(|a| a < HELPER_RESTART_DELAY) {
            return;
        }
        let Some(exe) = find_helper() else {
            return;
        };
        self.started = Some(Instant::now());
        self.child = spawn_helper(&exe, shared);
    }
}

fn find_helper() -> Option<PathBuf> {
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
    candidates.into_iter().find(|p| p.exists())
}

fn spawn_helper(exe: &Path, shared: &Arc<SharedState>) -> Option<(Child, thread::JoinHandle<()>)> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;

    let mut cmd = Command::new(exe);
    // The helper exits when its stdin closes, so it cannot outlive this app even after a crash.
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    cmd.current_dir(exe.parent()?);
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

    /// Latest sensor lists; only the source is set while there is no current data.
    pub fn get_snapshot(&self) -> LhmSnapshot {
        let state = self.shared.state.read();
        match state.snapshot.source {
            _ if state.is_live() => state.snapshot.clone(),
            SensorSource::ExternalNoWeb => LhmSnapshot { source: SensorSource::ExternalNoWeb, ..Default::default() },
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
                    sensor("Warning Temperature", "84,0 °C", "Temperature"),
                    sensor("Critical Temperature", "85,0 °C", "Temperature")] }] },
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
