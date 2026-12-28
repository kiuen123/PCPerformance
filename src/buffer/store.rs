//! MetricStore — the shared state between collector thread and UI thread.
//!
//! Contains ring buffers for all tracked metrics and static system information.
//! Shared via `Arc<RwLock<MetricStore>>` between the collector (writer) and UI (reader).

use super::RingBuffer;
#[allow(unused_imports)]
use crate::utils::{
    DataPoint, DiskInfo, GpuInfo, NetworkInterfaceInfo, NetworkUnit, PortEntry, ProcessAction,
    ProcessInfo, SystemInfo,
};

/// Default ring buffer capacity: 300 data points = 5 minutes at 1 sample/second.
pub const BUFFER_CAPACITY: usize = 300;

pub const MAX_ALERTS: usize = 50;

/// The central metric store shared between collector and UI threads.
pub struct MetricStore {
    // ─── CPU ───
    /// Total CPU usage percentage over time.
    pub cpu_total: RingBuffer<DataPoint>,
    /// Per-core CPU usage percentage over time.
    pub cpu_per_core: Vec<RingBuffer<DataPoint>>,
    /// CPU frequency (MHz) over time.
    pub cpu_frequency: RingBuffer<DataPoint>,
    /// CPU temperature (°C) over time. Empty while no live reading exists (show N/A);
    /// the same rule applies to CPU power and to every GPU buffer.
    pub cpu_temp: RingBuffer<DataPoint>,
    /// CPU package power (Watts) over time.
    pub cpu_power: RingBuffer<DataPoint>,

    // ─── Memory ───
    /// RAM usage percentage over time.
    pub ram_percent: RingBuffer<DataPoint>,
    /// RAM used bytes over time.
    pub ram_used: RingBuffer<DataPoint>,
    /// RAM available bytes (latest snapshot).
    pub ram_available_bytes: u64,
    /// Swap (pagefile) used bytes over time.
    pub swap_used: RingBuffer<DataPoint>,
    /// Swap (pagefile) total bytes (latest snapshot).
    pub swap_total_bytes: u64,
    /// Windows Committed Memory (RAM + Pagefile) used bytes.
    pub commit_used_bytes: u64,
    /// Windows Committed Memory limit bytes.
    pub commit_total_bytes: u64,

    // ─── GPU (per GPU) ───
    /// GPU utilization percentage over time (one buffer per GPU).
    pub gpu_usage: Vec<RingBuffer<DataPoint>>,
    /// GPU temperature over time (one buffer per GPU).
    pub gpu_temp: Vec<RingBuffer<DataPoint>>,
    /// GPU VRAM used bytes over time (one buffer per GPU).
    pub gpu_vram_used: Vec<RingBuffer<DataPoint>>,
    /// GPU shared system memory (Shared RAM) used bytes (latest snapshot per GPU).
    pub gpu_shared_used: Vec<u64>,
    /// GPU power draw (milliwatts) over time (one buffer per GPU).
    pub gpu_power: Vec<RingBuffer<DataPoint>>,
    /// GPU clock speed (MHz) over time (one buffer per GPU).
    pub gpu_clock: Vec<RingBuffer<DataPoint>>,
    /// GPU fan speed percentage over time (one buffer per GPU).
    pub gpu_fan: Vec<RingBuffer<DataPoint>>,

    // ─── Network ───
    /// Network receive throughput (bytes/sec) over time.
    pub net_rx: RingBuffer<DataPoint>,
    /// Network transmit throughput (bytes/sec) over time.
    pub net_tx: RingBuffer<DataPoint>,
    /// Current network interfaces info.
    pub network_interfaces: Vec<NetworkInterfaceInfo>,
    /// Per-interface RX/TX ring buffers keyed by interface name.
    pub net_if_history: std::collections::HashMap<String, (RingBuffer<DataPoint>, RingBuffer<DataPoint>)>,
    /// Active TCP/UDP ports mapped to process names.
    pub ports: Vec<PortEntry>,

    // ─── Disk ───
    /// Current disk information (not time-series, snapshot).
    pub disks: Vec<DiskInfo>,
    /// Disk capacity usage percentage over time (non-removable drives).
    pub disk_percent: RingBuffer<DataPoint>,
    /// Total disk read throughput (bytes/sec) over time.
    pub disk_read_bps: RingBuffer<DataPoint>,
    /// Total disk write throughput (bytes/sec) over time.
    pub disk_write_bps: RingBuffer<DataPoint>,
    /// Per-disk active time percentage over time, keyed by mount point.
    pub disk_history: std::collections::HashMap<String, RingBuffer<DataPoint>>,

    // ─── Processes ───
    /// Current process list (snapshot, unsorted). Shared so the UI can hold it without copying.
    pub processes: std::sync::Arc<Vec<ProcessInfo>>,
    /// Top 5 processes by CPU, GPU and RAM, computed once per collection.
    pub top_cpu: Vec<ProcessInfo>,
    pub top_gpu: Vec<ProcessInfo>,
    pub top_ram: Vec<ProcessInfo>,
    /// Outcome of the last user-triggered process action that failed (empty when none).
    pub process_action_error: String,
    /// Processes whose memory keeps growing, largest growth first.
    pub leaks: Vec<crate::leak::LeakSuspect>,
    /// Alerts raised since the app started, newest first, at most `MAX_ALERTS`.
    pub alerts: std::collections::VecDeque<crate::alerts::Alert>,
    /// Why the history file could not be written or shortened; None while all is well.
    pub history_error: Option<String>,
    /// Column to sort processes by.
    pub process_sort_column: ProcessSortColumn,
    /// Sort direction (ascending = true).
    pub process_sort_ascending: bool,
    /// Search filter text for process list.
    pub process_search: String,
    /// Whether to display processes as a parent-child tree.
    pub process_tree_view: bool,
    /// Queued process actions from UI (executed on collector thread).
    pub pending_process_actions: Vec<ProcessAction>,

    // ─── Static system info ───
    /// Static system information collected at startup.
    pub system_info: SystemInfo,

    /// Active tab or UI state shared with collector
    /// Extended hardware sensors from LibreHardwareMonitor helper.
    pub lhm_sensors: crate::collector::lhm_client::LhmSnapshot,

    // ─── UI state shared with collector ───
    /// Which tab the user currently has open (so collector knows what to poll).
    pub active_tab: ActiveTab,
    /// Selected UI language
    pub language: AppLanguage,
    /// Selected UI theme mode
    pub theme: AppTheme,
    /// Selected network speed unit
    pub network_unit: NetworkUnit,
    /// Sidebar collapsed state
    pub sidebar_collapsed: bool,
    /// Dashboard chart window in seconds (30, 60, 120, 300)
    pub dashboard_window: usize,
    /// Alerts, tray and overlay settings
    pub settings: crate::settings::AppSettings,
}

/// Which tab is currently active in the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ActiveTab {
    #[default]
    Dashboard,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Processes,
    History,
    Sensors,
    Tools,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AppLanguage {
    English,
    Vietnamese,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AppTheme {
    Dark,
    Light,
}

/// Which column to sort the process list by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ProcessSortColumn {
    Pid,
    Name,
    #[default]
    Cpu,
    Memory,
    Io,
    Net,
}

impl MetricStore {
    /// Create a new MetricStore with empty buffers.
    /// GPU buffers will be initialized after detecting GPU count.
    pub fn new() -> Self {
        Self {
            cpu_total: RingBuffer::new(BUFFER_CAPACITY),
            cpu_per_core: Vec::new(),
            cpu_frequency: RingBuffer::new(BUFFER_CAPACITY),
            cpu_temp: RingBuffer::new(BUFFER_CAPACITY),
            cpu_power: RingBuffer::new(BUFFER_CAPACITY),

            ram_percent: RingBuffer::new(BUFFER_CAPACITY),
            ram_used: RingBuffer::new(BUFFER_CAPACITY),
            ram_available_bytes: 0,
            swap_used: RingBuffer::new(BUFFER_CAPACITY),
            swap_total_bytes: 0,
            commit_used_bytes: 0,
            commit_total_bytes: 0,

            gpu_usage: Vec::new(),
            gpu_temp: Vec::new(),
            gpu_vram_used: Vec::new(),
            gpu_shared_used: Vec::new(),
            gpu_power: Vec::new(),
            gpu_clock: Vec::new(),
            gpu_fan: Vec::new(),

            net_rx: RingBuffer::new(BUFFER_CAPACITY),
            net_tx: RingBuffer::new(BUFFER_CAPACITY),
            network_interfaces: Vec::new(),
            net_if_history: std::collections::HashMap::new(),
            ports: Vec::new(),

            disks: Vec::new(),
            disk_percent: RingBuffer::new(BUFFER_CAPACITY),
            disk_read_bps: RingBuffer::new(BUFFER_CAPACITY),
            disk_write_bps: RingBuffer::new(BUFFER_CAPACITY),
            disk_history: std::collections::HashMap::new(),

            processes: std::sync::Arc::new(Vec::new()),
            top_cpu: Vec::new(),
            top_gpu: Vec::new(),
            top_ram: Vec::new(),
            process_action_error: String::new(),
            leaks: Vec::new(),
            alerts: Default::default(),
            history_error: None,
            process_sort_column: ProcessSortColumn::default(),
            process_sort_ascending: false,
            process_search: String::new(),
            process_tree_view: false,
            pending_process_actions: Vec::new(),

            system_info: SystemInfo::default(),
            lhm_sensors: crate::collector::lhm_client::LhmSnapshot::default(),

            active_tab: ActiveTab::default(),
            language: AppLanguage::Vietnamese,
            theme: AppTheme::Light,
            network_unit: NetworkUnit::Auto,
            sidebar_collapsed: false,
            dashboard_window: 60,
            settings: Default::default(),
        }
    }

    /// Initialize per-GPU buffers after detecting GPU count.
    pub fn init_gpu_buffers(&mut self, gpu_count: usize) {
        self.gpu_usage = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
        self.gpu_temp = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
        self.gpu_vram_used = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
        self.gpu_shared_used = vec![0; gpu_count];
        self.gpu_power = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
        self.gpu_clock = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
        self.gpu_fan = (0..gpu_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
    }

    /// Initialize per-core CPU buffers.
    pub fn init_cpu_core_buffers(&mut self, core_count: usize) {
        self.cpu_per_core = (0..core_count)
            .map(|_| RingBuffer::new(BUFFER_CAPACITY))
            .collect();
    }
}
