pub mod cpu;
pub mod file_lock;
pub mod memory;
pub mod gpu;
pub mod gpu_proc;
pub mod disk;
pub mod disk_collector;
pub mod network;
pub mod ports;
pub mod process;
pub mod lhm_client;
pub mod system_tools;

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use chrono::Utc;
use parking_lot::RwLock;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};

use crate::buffer::history::{self, HistoryRecord, TopProcessSnap};
use crate::buffer::store::{MetricStore, ActiveTab};
use crate::buffer::RingBuffer;
use crate::utils::{DataPoint, SystemInfo};
use self::gpu::GpuCollector;
use self::network::NetworkCollector;
use self::lhm_client::LhmClient;

/// How often history records older than 30 days are dropped.
const HISTORY_PRUNE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Hardware name reduced to lowercase letters and digits, for comparing names across sources.
fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Push a live reading, or empty the buffer when there is none so the UI shows N/A.
fn record_or_clear(buffer: &mut RingBuffer<DataPoint>, time: f64, value: Option<f64>) {
    match value {
        Some(v) => buffer.push(DataPoint::new(time, v)),
        None => buffer.clear(),
    }
}

/// Start the background thread that periodically polls hardware metrics.
pub fn start_collector_thread(
    store: Arc<RwLock<MetricStore>>,
    ctx: eframe::egui::Context,
    lhm_client: LhmClient,
) -> JoinHandle<()> {
    thread::spawn(move || {
        // Initialize sysinfo System instance
        let mut sys = sysinfo::System::new_all();
        
        // Initial warm up for CPU usage calculation
        sys.refresh_cpu_usage();
        thread::sleep(Duration::from_millis(100));
        sys.refresh_cpu_usage();

        // 1. Collect static system info once at startup
        let (cpu_name, physical_cores, logical_threads, base_freq) = cpu::collect_cpu_info(&sys);
        let ram_total = sys.total_memory();
        
        let os_name = sysinfo::System::name().unwrap_or_else(|| "Unknown OS".to_string());
        let os_version = sysinfo::System::os_version().unwrap_or_default();
        let os_string = if os_version.is_empty() {
            os_name
        } else {
            format!("{} {}", os_name, os_version)
        };
        
        let hostname = sysinfo::System::host_name().unwrap_or_else(|| "Unknown".to_string());
        
        // Initialize GPU collector
        let mut gpu_collector = GpuCollector::new();
        let gpus = gpu_collector.detect_gpus();
        let gpu_count = gpus.len();
        
        // Store static system info
        {
            let mut w_store = store.write();
            w_store.system_info = SystemInfo {
                cpu_name,
                cpu_cores: physical_cores,
                cpu_threads: logical_threads,
                cpu_base_frequency_mhz: base_freq,
                ram_total_bytes: ram_total,
                gpus,
                os_name: os_string,
                hostname,
            };
            w_store.init_cpu_core_buffers(logical_threads);
            w_store.init_gpu_buffers(gpu_count);
        }

        // Initialize stateful collectors
        let mut network_collector = NetworkCollector::new();
        let mut gpu_proc_collector = gpu_proc::GpuProcCollector::new();
        let mut disk_collector = disk_collector::PlatformDiskCollector::new();
        let mut last_gpu_by_pid: HashMap<u32, f32> = HashMap::new();
        let mut disks = sysinfo::Disks::new_with_refreshed_list();
        let mut components = sysinfo::Components::new_with_refreshed_list();

        // Prune local history older than 30 days at startup, then once a day
        history::prune_old_records();
        let mut last_prune = Instant::now();

        let start_time = Instant::now();
        let mut last_network_time = Instant::now();
        let mut tick = 0u64;

        // Device I/O always happens before `store.write()`, so the UI never waits for hardware.
        loop {
            let tick_start = Instant::now();
            let elapsed_time = start_time.elapsed().as_secs_f64();
            let current_tab = store.read().active_tab;

            // Tier 1: CPU and RAM metrics (every 1s)
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            
            {
                let mut w_store = store.write();
                cpu::collect_cpu(&sys, &components, &lhm_client, &mut w_store, elapsed_time);
                memory::collect_memory(&sys, &mut w_store, elapsed_time);
            }

            // Tier 2: GPU, Network metrics, and sensor refresh (every 2s)
            if tick.is_multiple_of(2) {
                components.refresh(true);
                let now = Instant::now();
                let net_delta = now.duration_since(last_network_time).as_secs_f64();
                last_network_time = now;
                
                let lhm_sensors = lhm_client.get_snapshot();
                let gpu_samples = gpu_collector.sample(&lhm_sensors.gpus, lhm_client.get_gpu_temp());
                let interfaces = network_collector.sample(net_delta);

                let mut w_store = store.write();
                w_store.lhm_sensors = lhm_sensors;
                gpu::store_gpus(&mut w_store, &gpu_samples, elapsed_time);
                network::store_network(&mut w_store, interfaces, elapsed_time);
            }

            // Execute any queued process actions immediately
            // CPU % is a delta since the last refresh, so processes are measured at most once per tick
            let mut processes_fresh = false;
            let actions = std::mem::take(&mut store.write().pending_process_actions);
            if !actions.is_empty() {
                sys.refresh_processes(ProcessesToUpdate::All, true);
                processes_fresh = true;
                let error = process::execute_actions(&sys, actions);
                // Only drop the processes that are gone
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
                let procs = process::collect_processes(&sys, &last_gpu_by_pid);
                let mut w_store = store.write();
                w_store.process_action_error = error;
                process::store_processes(&mut w_store, procs);
            }

            // Tier 3: Disk & Processes (every 3s)
            let mut process_list_fresh = false;
            if tick.is_multiple_of(3) {
                if current_tab == ActiveTab::Processes || current_tab == ActiveTab::Dashboard || current_tab == ActiveTab::Network {
                    if !processes_fresh {
                        sys.refresh_processes(ProcessesToUpdate::All, true);
                        processes_fresh = true;
                    }
                    if current_tab == ActiveTab::Processes || current_tab == ActiveTab::Dashboard {
                        last_gpu_by_pid = gpu_proc_collector.collect();
                        let procs = process::collect_processes(&sys, &last_gpu_by_pid);
                        process::store_processes(&mut store.write(), procs);
                        process_list_fresh = true;
                    }
                    if current_tab == ActiveTab::Network {
                        let pid_names: HashMap<u32, String> = sys
                            .processes()
                            .iter()
                            .map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().to_string()))
                            .collect();
                        let port_list = ports::collect_ports(&pid_names);
                        store.write().ports = port_list;
                    }
                }
                let lhm_disks = lhm_client.get_snapshot().disks;
                let disk_infos = disk::sample_disks(&mut disks, &mut disk_collector, &lhm_disks);
                disk::store_disks(&mut store.write(), disk_infos, elapsed_time);
            }

            // Tier 4: Append local history snapshot every 10s (with top 5 CPU processes)
            if tick.is_multiple_of(10) || (tick == 1 && current_tab == ActiveTab::Dashboard) {
                if !processes_fresh {
                    sys.refresh_processes(ProcessesToUpdate::All, true);
                }
                if current_tab == ActiveTab::Dashboard && !process_list_fresh {
                    last_gpu_by_pid = gpu_proc_collector.collect();
                    let procs = process::collect_processes(&sys, &last_gpu_by_pid);
                    process::store_processes(&mut store.write(), procs);
                }
                if tick.is_multiple_of(10) {
                    // sysinfo reports 100% per logical CPU; scale to total capacity like the process list
                    let cpu_count = sys.cpus().len().max(1) as f32;
                    let mut top: Vec<TopProcessSnap> = sys
                        .processes()
                        .iter()
                        .map(|(pid, p)| TopProcessSnap {
                            pid: pid.as_u32(),
                            name: p.name().to_string_lossy().to_string(),
                            cpu_pct: p.cpu_usage() / cpu_count,
                            memory_bytes: p.memory(),
                        })
                        .collect();
                    top.sort_by(|a, b| {
                        b.cpu_pct
                            .partial_cmp(&a.cpu_pct)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    top.truncate(5);

                    let record = {
                        let r = store.read();
                        HistoryRecord {
                            ts: Utc::now().timestamp(),
                            cpu_pct: r.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
                            ram_pct: r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
                            disk_active_pct: r.disk_percent.last().map(|d| d.value).unwrap_or(0.0),
                            net_rx_bps: r.net_rx.last().map(|d| d.value).unwrap_or(0.0),
                            net_tx_bps: r.net_tx.last().map(|d| d.value).unwrap_or(0.0),
                            top_processes: top,
                        }
                    };
                    history::append_record(&record);
                }
            }

            if last_prune.elapsed() >= HISTORY_PRUNE_INTERVAL {
                history::prune_old_records();
                last_prune = Instant::now();
            }

            // Request UI thread to repaint
            ctx.request_repaint();

            // Keep a 1 second period including the time spent above
            thread::sleep(Duration::from_secs(1).saturating_sub(tick_start.elapsed()));
            tick = tick.wrapping_add(1);
        }
    })
}
