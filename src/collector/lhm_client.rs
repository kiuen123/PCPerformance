use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use serde_json::Value;

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

const LHM_WEB_ADDR: &str = "127.0.0.1:8085";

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
    pub load: f64,
    pub temp: f64,
    pub power: f64,
    pub clock: f64,
    pub fan_pct: f64,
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
    pub disk_temp: Option<f64>,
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

struct SharedState {
    cpu_temp_bits: AtomicU64,
    gpu_temp_bits: AtomicU64,
    cpu_load_bits: AtomicU64,
    cpu_power_bits: AtomicU64,
    cpu_clock_bits: AtomicU64,
    disk_temp_bits: AtomicU64,
    snapshot: RwLock<LhmSnapshot>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            cpu_temp_bits: AtomicU64::new(0f64.to_bits()),
            gpu_temp_bits: AtomicU64::new(0f64.to_bits()),
            cpu_load_bits: AtomicU64::new(0f64.to_bits()),
            cpu_power_bits: AtomicU64::new(0f64.to_bits()),
            cpu_clock_bits: AtomicU64::new(0f64.to_bits()),
            disk_temp_bits: AtomicU64::new(0f64.to_bits()),
            snapshot: RwLock::new(LhmSnapshot::default()),
        }
    }

    fn set_source(&self, source: SensorSource) {
        self.snapshot.write().source = source;
    }

    fn store_scalars(&self, cpu_temp: f64, gpu_temp: f64, cpu_load: f64, cpu_power: f64, cpu_clock: f64, disk_temp: f64) {
        if cpu_temp > 0.0 {
            self.cpu_temp_bits.store(cpu_temp.to_bits(), Ordering::Relaxed);
        }
        if gpu_temp > 0.0 {
            self.gpu_temp_bits.store(gpu_temp.to_bits(), Ordering::Relaxed);
        }
        if cpu_load > 0.0 {
            self.cpu_load_bits.store(cpu_load.to_bits(), Ordering::Relaxed);
        }
        if cpu_power > 0.0 {
            self.cpu_power_bits.store(cpu_power.to_bits(), Ordering::Relaxed);
        }
        if cpu_clock > 0.0 {
            self.cpu_clock_bits.store(cpu_clock.to_bits(), Ordering::Relaxed);
        }
        if disk_temp > 0.0 {
            self.disk_temp_bits.store(disk_temp.to_bits(), Ordering::Relaxed);
        }
    }

    fn parse_and_store_helper(&self, line: &str) {
        if !line.starts_with('{') {
            return;
        }
        if let Ok(t) = serde_json::from_str::<LhmTelemetry>(line) {
            self.store_scalars(
                t.cpu_temp.unwrap_or(0.0),
                t.gpu_temp.unwrap_or(0.0),
                t.cpu_load.unwrap_or(0.0),
                t.cpu_power.unwrap_or(0.0),
                t.cpu_clock.unwrap_or(0.0),
                t.disk_temp.unwrap_or(0.0),
            );

            let mut snap = self.snapshot.write();
            snap.source = SensorSource::Helper;
            snap.memory_temp = t.memory_temp.filter(|v| *v > 0.0);
            snap.fans = t.fans;
            snap.voltages = t.voltages;
            snap.gpus = t.gpus;
            snap.disks = t.disks;
            snap.battery = t.battery;
        }
    }

    /// Parse the recursive JSON tree served by LibreHardwareMonitor's Remote Web Server (/data.json).
    fn parse_and_store_lhm_web(&self, body: &str) -> bool {
        let root: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(_) => return false,
        };

        let mut acc = WebAcc::default();
        walk_lhm_node(&root, "", "", &mut acc);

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

        self.store_scalars(cpu_temp, acc.gpu_temp, acc.cpu_load, acc.cpu_power, cpu_clock, acc.disk_temp);

        let mut snap = self.snapshot.write();
        snap.source = SensorSource::ExternalWeb;
        snap.memory_temp = if acc.memory_temp > 0.0 { Some(acc.memory_temp) } else { None };
        snap.fans = acc.fans;
        snap.voltages = acc.voltages;
        snap.gpus = acc.gpus;
        snap.disks = acc.disks;
        snap.battery = acc.battery;
        true
    }
}

#[derive(Default)]
struct WebAcc {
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
    disk_temp: f64,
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
        // Intel icon can be cpu too, checked above
        if img.contains("cpu") { Some("cpu") } else { Some("gpu") }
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
                    "load" if lower.contains("core") && val >= 0.0 => gpu.load = val,
                    "powers" if val > 0.0 => {
                        if gpu.power == 0.0 || lower.contains("package") || lower.contains("total") || lower.contains("core") {
                            gpu.power = val;
                        }
                    }
                    "clocks" if lower.contains("core") && val > 0.0 => gpu.clock = val,
                    "controls" if lower.contains("fan") && val >= 0.0 => gpu.fan_pct = val,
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
                    "temperatures" if val > 0.0 => {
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
    if disk.temp > acc.disk_temp {
        acc.disk_temp = disk.temp;
    }
    acc.disks.push(disk);
}

fn walk_lhm_node(node: &Value, hw_kind: &str, hw_name: &str, acc: &mut WebAcc) {
    let text = node.get("Text").and_then(|v| v.as_str()).unwrap_or("");
    let lower = text.to_lowercase();
    let detected = detect_hw_kind(node);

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
                    if is_temp && val > 0.0 {
                        if lower.contains("package") { acc.cpu_package_temp = val; }
                        else if lower.contains("tdie") || lower.contains("tctl") { acc.cpu_tdie_temp = val; }
                        else if (lower.contains("core") || lower.contains("ccd")) && lower.contains("max") { acc.cpu_core_max_temp = val; }
                        if val > acc.cpu_any_temp { acc.cpu_any_temp = val; }
                    } else if is_load && lower.contains("total") {
                        acc.cpu_load = val;
                    } else if is_power && val > 0.0 {
                        if lower.contains("package") || lower.contains("total") {
                            acc.cpu_power = val;
                        } else if acc.cpu_power == 0.0 && lower.contains("cpu") {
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
                    if is_temp && val > acc.memory_temp {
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

    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).ok()?;
    let text = String::from_utf8_lossy(&resp);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.") || !head.contains(" 200 ") {
        return None;
    }

    let cleaned = if head.to_lowercase().contains("transfer-encoding: chunked") {
        decode_chunked(body)
    } else {
        body.to_string()
    };
    let trimmed = cleaned.trim().to_string();
    if trimmed.starts_with('{') { Some(trimmed) } else { None }
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((len_line, after)) = rest.split_once("\r\n") else {
            break;
        };
        let len_hex = len_line.split(';').next().unwrap_or("").trim();
        let Ok(len) = usize::from_str_radix(len_hex, 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        if after.len() < len {
            out.push_str(after);
            break;
        }
        out.push_str(&after[..len]);
        rest = after[len..].strip_prefix("\r\n").unwrap_or(&after[len..]);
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

#[derive(Clone)]
pub struct LhmClient {
    shared: Arc<SharedState>,
    child: Arc<Mutex<Option<Child>>>,
}

impl LhmClient {
    fn exe_dir() -> Option<PathBuf> {
        std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }

    fn find_helper() -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(exe_dir) = Self::exe_dir() {
            candidates.push(exe_dir.join("lhm_helper.exe"));
            candidates.push(exe_dir.join("lhm_helper").join("bin_out").join("lhm_helper.exe"));
            if let Some(parent) = exe_dir.parent() {
                if let Some(grandparent) = parent.parent() {
                    candidates.push(grandparent.join("lhm_helper").join("bin_out").join("lhm_helper.exe"));
                }
            }
        }
        candidates.push(PathBuf::from("lhm_helper.exe"));
        candidates.push(PathBuf::from("lhm_helper/bin_out/lhm_helper.exe"));

        for p in &candidates {
            if p.exists() {
                return Some(p.clone());
            }
        }
        None
    }

    /// Get a PID-scoped temp data file path (in TEMP directory) to avoid multi-instance collisions.
    #[cfg(windows)]
    fn temp_file_path() -> PathBuf {
        std::env::temp_dir().join(format!("pcperf_lhm_data_{}.json", std::process::id()))
    }

    /// Check if the current process has admin privileges
    #[cfg(windows)]
    fn is_elevated() -> bool {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_ok() {
                let mut elevation = TOKEN_ELEVATION::default();
                let mut size = 0u32;
                let elevation_size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
                let ok = GetTokenInformation(
                    token,
                    TokenElevation,
                    Some(&mut elevation as *mut _ as *mut _),
                    elevation_size,
                    &mut size,
                ).is_ok();
                let _ = windows::Win32::Foundation::CloseHandle(token);
                if ok {
                    return elevation.TokenIsElevated != 0;
                }
            }
        }
        false
    }

    /// Spawn lhm_helper.exe elevated using ShellExecuteW with "runas"
    #[cfg(windows)]
    fn spawn_elevated(exe_path: &PathBuf, data_file: &PathBuf) {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::core::PCWSTR;

        let exe_str: Vec<u16> = exe_path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let args = format!("--file \"{}\"", data_file.display());
        let args_wide: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let working_dir = exe_path.parent().unwrap_or(exe_path);
        let wd_wide: Vec<u16> = working_dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();

        unsafe {
            let result = ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(exe_str.as_ptr()),
                PCWSTR(args_wide.as_ptr()),
                PCWSTR(wd_wide.as_ptr()),
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
            let result_int = result.0 as usize;
            if result_int <= 32 {
                eprintln!("[LhmClient] ShellExecuteW failed with code: {}", result_int);
            }
        }
    }

    /// Spawn lhm_helper normally (when already admin) using stdout pipe
    fn spawn_normal(
        exe_path: &PathBuf,
        shared: &Arc<SharedState>,
        child_slot: &Arc<Mutex<Option<Child>>>,
    ) {
        use std::process::{Command, Stdio};
        use std::io::{BufRead, BufReader};
        #[cfg(windows)]
        use std::os::windows::process::CommandExt;

        let working_dir = exe_path.parent().map(|p| p.to_path_buf());
        let mut cmd = Command::new(exe_path);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Some(ref wd) = working_dir {
            cmd.current_dir(wd);
        }

        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(stderr) = child.stderr.take() {
                    thread::spawn(move || {
                        let reader = BufReader::new(stderr);
                        for line in reader.lines().flatten() {
                            eprintln!("[lhm_helper stderr] {}", line);
                        }
                    });
                }
                if let Some(stdout) = child.stdout.take() {
                    let shared_clone = Arc::clone(shared);
                    thread::spawn(move || {
                        let reader = BufReader::new(stdout);
                        for line in reader.lines().flatten() {
                            shared_clone.parse_and_store_helper(line.trim());
                        }
                    });
                }
                *child_slot.lock() = Some(child);
            }
            Err(e) => {
                eprintln!("[LhmClient] Failed to spawn lhm_helper: {}", e);
            }
        }
    }

    fn spawn_web_poller(shared: Arc<SharedState>, initial_body: Option<String>) {
        if let Some(body) = initial_body {
            shared.parse_and_store_lhm_web(&body);
        }
        thread::spawn(move || loop {
            if let Some(body) = fetch_lhm_web_json() {
                shared.parse_and_store_lhm_web(&body);
            } else if is_standalone_lhm_running() {
                shared.set_source(SensorSource::ExternalNoWeb);
            }
            thread::sleep(Duration::from_millis(1000));
        });
    }

    pub fn new() -> Self {
        let shared = Arc::new(SharedState::new());
        let child = Arc::new(Mutex::new(None));

        // Prefer standalone LibreHardwareMonitor Remote Web Server if active (zero contention).
        if let Some(body) = fetch_lhm_web_json() {
            Self::spawn_web_poller(Arc::clone(&shared), Some(body));
            return Self { shared, child };
        }

        // If standalone LibreHardwareMonitor.exe is running without Remote Web Server,
        // do NOT spawn lhm_helper.exe (avoid WinRing0/SuperIO contention); watch port 8085 instead.
        if is_standalone_lhm_running() {
            shared.set_source(SensorSource::ExternalNoWeb);
            Self::spawn_web_poller(Arc::clone(&shared), None);
            return Self { shared, child };
        }

        if let Some(exe_path) = Self::find_helper() {
            #[cfg(windows)]
            {
                if Self::is_elevated() {
                    Self::spawn_normal(&exe_path, &shared, &child);
                } else {
                    let data_file = Self::temp_file_path();
                    Self::spawn_elevated(&exe_path, &data_file);

                    let shared_clone = Arc::clone(&shared);
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(2));
                        loop {
                            if let Ok(content) = std::fs::read_to_string(&data_file) {
                                shared_clone.parse_and_store_helper(content.trim());
                            }
                            thread::sleep(Duration::from_millis(1000));
                        }
                    });
                }
            }

            #[cfg(not(windows))]
            {
                Self::spawn_normal(&exe_path, &shared, &child);
            }
        }

        Self { shared, child }
    }

    /// Terminate the spawned helper process cleanly when the application exits.
    pub fn shutdown(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn get_cpu_temp(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.cpu_temp_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_gpu_temp(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.gpu_temp_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_cpu_load(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.cpu_load_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_cpu_power(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.cpu_power_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_cpu_clock(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.cpu_clock_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_disk_temp(&self) -> Option<f64> {
        let val = f64::from_bits(self.shared.disk_temp_bits.load(Ordering::Relaxed));
        if val > 0.0 { Some(val) } else { None }
    }

    pub fn get_snapshot(&self) -> LhmSnapshot {
        self.shared.snapshot.read().clone()
    }
}
