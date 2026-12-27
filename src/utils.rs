//! Shared data types used across all layers of the application.

/// A single data point in a time series: timestamp (seconds since app start) + value.
#[derive(Clone, Debug)]
pub struct DataPoint {
    pub time: f64,
    pub value: f64,
}

impl DataPoint {
    pub fn new(time: f64, value: f64) -> Self {
        Self { time, value }
    }
}

/// Static information about the system, collected once at startup.
#[derive(Clone, Debug)]
pub struct SystemInfo {
    pub cpu_name: String,
    pub cpu_cores: usize,
    pub cpu_threads: usize,
    pub cpu_base_frequency_mhz: u64,
    pub ram_total_bytes: u64,
    pub gpus: Vec<GpuInfo>,
    pub os_name: String,
    pub hostname: String,
}

impl Default for SystemInfo {
    fn default() -> Self {
        Self {
            cpu_name: String::from("Unknown CPU"),
            cpu_cores: 0,
            cpu_threads: 0,
            cpu_base_frequency_mhz: 0,
            ram_total_bytes: 0,
            gpus: Vec::new(),
            os_name: String::from("Unknown OS"),
            hostname: String::from("Unknown"),
        }
    }
}

/// Information about a single GPU.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_total_bytes: u64,
    pub shared_ram_total_bytes: u64,
}

/// GPU vendor classification.
#[derive(Clone, Debug, PartialEq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

/// Information about a running process.
#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe_path: Option<String>,
    /// Share of total CPU capacity, 0-100.
    pub cpu_usage: f32,
    pub gpu_usage: f32,
    pub memory_bytes: u64,
    /// Memory only this process uses, including what is paged out.
    pub private_bytes: u64,
    /// Reads plus writes. Windows counts files, devices and pipes together here.
    pub io_bytes_per_sec: f64,
    /// Sent plus received. None when not measured (needs admin rights).
    pub net_bytes_per_sec: Option<f64>,
    /// Seconds since the Unix epoch. PID + start time identify a process even after PID reuse.
    pub start_time: u64,
}

/// Process priority levels mapped to Windows priority classes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProcessPriority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

/// A process picked by the user. Actions are refused if the PID now belongs to another process.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessTarget {
    pub pid: u32,
    pub start_time: u64,
}

/// User-triggered action queued from UI to be executed by the collector thread.
#[derive(Clone, Debug)]
pub enum ProcessAction {
    Kill(ProcessTarget),
    KillTree(ProcessTarget),
    SetPriority(ProcessTarget, ProcessPriority),
}

/// Information about a disk.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct DiskInfo {
    pub name: String,
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub fs_type: String,
    pub is_removable: bool,
    pub drive_letter: Option<String>,
    pub active_time_pct: Option<f64>,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub disk_type: String,
    /// Temperature (°C) of the physical drive behind this volume, when it can be matched.
    pub temperature_c: Option<f64>,
}

/// Active TCP/UDP port entry resolved to a process.
#[derive(Clone, Debug)]
pub struct PortEntry {
    pub protocol: String,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: String,
    pub remote_port: u16,
    pub state: String,
    pub pid: u32,
    pub process_name: String,
}

/// Windows startup entry from HKCU/HKLM Run keys.
#[derive(Clone, Debug)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    pub location: String,
    pub hive: String,
    /// False if switched off here or in Task Manager.
    pub enabled: bool,
}

/// Windows service summary.
#[derive(Clone, Debug)]
pub struct ServiceEntry {
    pub name: String,
    pub display_name: String,
    pub state: String,
}

/// Network interface statistics.
#[derive(Clone, Debug)]
pub struct NetworkInterfaceInfo {
    pub name: String,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub total_rx_bytes: u64,
    pub total_tx_bytes: u64,
}

/// Selection for network throughput display unit.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum NetworkUnit {
    Auto,
    KBps,
    MBps,
}

// ─── Format helpers ───────────────────────────────────────────────────

/// Format bytes into human-readable string (e.g., 1.5 GB).
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;

    if bytes >= TB {
        format!("{:.2} TB", bytes as f64 / TB as f64)
    } else if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

/// Format bytes per second into human-readable throughput string according to the selected unit.
pub fn format_throughput(bytes_per_sec: f64, unit: NetworkUnit) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    match unit {
        NetworkUnit::Auto => {
            if bytes_per_sec >= GB {
                format!("{:.2} GB/s", bytes_per_sec / GB)
            } else if bytes_per_sec >= MB {
                format!("{:.1} MB/s", bytes_per_sec / MB)
            } else {
                format!("{:.1} KB/s", bytes_per_sec / KB)
            }
        }
        NetworkUnit::KBps => {
            format!("{:.1} KB/s", bytes_per_sec / KB)
        }
        NetworkUnit::MBps => {
            format!("{:.2} MB/s", bytes_per_sec / MB)
        }
    }
}

/// Format a percentage value with one decimal place.
#[allow(dead_code)]
pub fn format_percent(value: f64) -> String {
    format!("{:.1}%", value)
}

/// Format frequency in MHz to human-readable (e.g., 3.50 GHz).
pub fn format_frequency(mhz: u64) -> String {
    if mhz >= 1000 {
        format!("{:.2} GHz", mhz as f64 / 1000.0)
    } else {
        format!("{} MHz", mhz)
    }
}

/// Format temperature with degree symbol.
pub fn format_temperature(celsius: f64) -> String {
    format!("{:.0}°C", celsius)
}

/// Format power in milliwatts to watts.
pub fn format_power(milliwatts: u32) -> String {
    format!("{:.1} W", milliwatts as f64 / 1000.0)
}

/// Format uptime duration in seconds to human-readable string.
#[allow(dead_code)]
pub fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86400;
    let hours = (seconds % 86400) / 3600;
    let mins = (seconds % 3600) / 60;

    if days > 0 {
        format!("{}d {}h {}m", days, hours, mins)
    } else if hours > 0 {
        format!("{}h {}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}
