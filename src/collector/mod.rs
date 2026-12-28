pub mod cpu;
pub mod file_lock;
pub mod memory;
pub mod gpu;
pub mod gpu_proc;
pub mod disk;
pub mod disk_collector;
pub mod network;
pub mod net_proc;
pub mod path_trust;
pub mod ports;
pub mod process;
pub mod lhm_client;
pub mod system_tools;

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use parking_lot::RwLock;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};

use crate::alerts::{AlertEngine, AlertInput};
use crate::buffer::history;
use crate::buffer::store::{ActiveTab, MetricStore, MAX_ALERTS};
use crate::leak::LeakDetector;
use crate::tray;
use crate::buffer::RingBuffer;
use crate::utils::{DataPoint, SystemInfo};
use self::gpu::GpuCollector;
use self::network::NetworkCollector;
use self::lhm_client::LhmClient;

const HISTORY_INTERVAL_SECS: u64 = 10;
/// How often the history file is checked for its size limit.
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
        let mut cpu_performance = cpu::CpuPerformance::new();
        let mut network_collector = NetworkCollector::new();
        let mut gpu_proc_collector = gpu_proc::GpuProcCollector::new();
        let mut disk_collector = disk_collector::PlatformDiskCollector::new();
        let mut process_sampler = process::ProcessSampler::new();
        let mut leak_detector = LeakDetector::default();
        let mut alert_engine = AlertEngine::default();
        let mut last_gpu_by_pid: HashMap<u32, f32> = HashMap::new();
        let mut disks = sysinfo::Disks::new_with_refreshed_list();
        let mut components = sysinfo::Components::new_with_refreshed_list();

        // Limit the history file at startup, then once a day
        let mut prune_error = history::prune_old_records().err().map(|e| e.to_string());
        let mut last_prune = Instant::now();

        let start_time = Instant::now();
        let mut last_network_time = Instant::now();
        let mut tick = 0u64;

        // Device I/O always happens before `store.write()`, so the UI never waits for hardware.
        loop {
            let tick_start = Instant::now();
            let elapsed_time = start_time.elapsed().as_secs_f64();
            // In the notification area nothing is visible, so tab-specific work is skipped
            let current_tab = if tray::is_window_hidden() { ActiveTab::Settings } else { store.read().active_tab };

            // Tier 1: CPU and RAM metrics (every 1s)
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let performance_pct = cpu_performance.sample();
            
            {
                let mut w_store = store.write();
                cpu::collect_cpu(&sys, &components, &lhm_client, performance_pct, &mut w_store, elapsed_time);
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

            // CPU % and byte rates are deltas since the last sample, so processes are measured at most
            // once per tick
            let mut procs = None;

            // Execute any queued process actions immediately
            let actions = std::mem::take(&mut store.write().pending_process_actions);
            if !actions.is_empty() {
                let mut list = process_sampler.sample(&mut sys, &last_gpu_by_pid);
                let error = process::execute_actions(&sys, actions);
                // Only drop the processes that are gone
                sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
                list.retain(|p| sys.process(sysinfo::Pid::from_u32(p.pid)).is_some());
                let mut w_store = store.write();
                w_store.process_action_error = error;
                process::store_processes(&mut w_store, list.clone());
                procs = Some(list);
            }

            // Tier 3: Disk & Processes (every 3s, processes only while they are shown)
            let list_visible = current_tab == ActiveTab::Processes || current_tab == ActiveTab::Dashboard;
            let history_due = tick.is_multiple_of(HISTORY_INTERVAL_SECS);
            if tick.is_multiple_of(3) && (list_visible || current_tab == ActiveTab::Network) || tick == 1 && list_visible || history_due {
                if list_visible {
                    last_gpu_by_pid = gpu_proc_collector.collect();
                }
                let list = procs.get_or_insert_with(|| process_sampler.sample(&mut sys, &last_gpu_by_pid));
                if list_visible {
                    process::store_processes(&mut store.write(), list.clone());
                }
                if current_tab == ActiveTab::Network {
                    let pid_names = list.iter().map(|p| (p.pid, p.name.clone())).collect();
                    let port_list = ports::collect_ports(&pid_names);
                    store.write().ports = port_list;
                }
            }
            if tick.is_multiple_of(3) {
                let lhm_disks = lhm_client.get_snapshot().disks;
                let disk_infos = disk::sample_disks(&mut disks, &mut disk_collector, &lhm_disks);
                disk::store_disks(&mut store.write(), disk_infos, elapsed_time);
            }

            // Tier 4: Local history every 10s, memory leak check every minute
            if let Some(list) = procs.filter(|_| history_due) {
                let record = history::make_record(&store.read(), &list);
                let error = history::append_record(&record).err().map(|e| e.to_string());
                store.write().history_error = error.or_else(|| prune_error.clone());
                lhm_client.save_sensors();
                if tick.is_multiple_of(60) {
                    let leaks = leak_detector.observe(elapsed_time, &list);
                    store.write().leaks = leaks;
                }
            }

            // Alerts and tray icon
            if tick.is_multiple_of(5) {
                raise_alerts(&store, &mut alert_engine);
            }
            tray::set_status(&store.read());

            if last_prune.elapsed() >= HISTORY_PRUNE_INTERVAL {
                prune_error = history::prune_old_records().err().map(|e| e.to_string());
                last_prune = Instant::now();
            }

            // Request UI thread to repaint
            if tray::is_window_hidden() {
                tray::paint_hidden_window();
            } else {
                ctx.request_repaint();
            }
            if store.read().settings.overlay {
                ctx.request_repaint_of(crate::ui::overlay_id());
            }

            // Keep a 1 second period including the time spent above
            thread::sleep(Duration::from_secs(1).saturating_sub(tick_start.elapsed()));
            tick = tick.wrapping_add(1);
        }
    })
}

/// Check the current readings against the user's limits and show what is new.
fn raise_alerts(store: &RwLock<MetricStore>, engine: &mut AlertEngine) {
    let new = {
        let r = store.read();
        let sensors = &r.lhm_sensors;
        let input = AlertInput {
            cpu_temp: r.cpu_temp.last().map(|d| d.value),
            gpu_temps: r
                .system_info
                .gpus
                .iter()
                .zip(&r.gpu_temp)
                .filter_map(|(gpu, temp)| Some((gpu.name.clone(), temp.last()?.value)))
                .collect(),
            disk_temps: sensors.disks.iter().filter(|d| d.temp > 0.0).map(|d| (d.name.clone(), d.temp, d.warn_temp)).collect(),
            ram_pct: r.ram_percent.last().map(|d| d.value),
            volumes: r
                .disks
                .iter()
                .filter(|d| !d.is_removable && d.total_bytes > 0)
                .map(|d| (d.mount_point.clone(), d.available_bytes, d.total_bytes))
                .collect(),
            leaks: &r.leaks,
        };
        engine.evaluate(Instant::now(), &r.settings.alerts, &input, r.language)
    };
    if new.is_empty() {
        return;
    }
    for alert in &new {
        tray::notify(&alert.title, &alert.message);
    }
    let mut w = store.write();
    for alert in new {
        w.alerts.push_front(alert);
    }
    w.alerts.truncate(MAX_ALERTS);
}
