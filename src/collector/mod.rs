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

use crate::buffer::history::{self, HistoryRecord, TopProcessSnap};
use crate::buffer::store::{MetricStore, ActiveTab};
use crate::utils::SystemInfo;
use self::gpu::GpuCollector;
use self::network::NetworkCollector;
use self::lhm_client::LhmClient;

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
        let gpus = gpu_collector.get_gpu_info();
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

        // Prune local history older than 30 days once at startup
        history::prune_old_records();
        
        // Initial disk refresh
        disk::collect_disks(&mut disks, &mut store.write(), &mut disk_collector, &lhm_client, 0.0);
        
        let start_time = Instant::now();
        let mut last_network_time = Instant::now();
        let mut tick = 0u64;

        loop {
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
            if tick % 2 == 0 {
                components.refresh(true);
                let now = Instant::now();
                let net_delta = now.duration_since(last_network_time).as_secs_f64();
                last_network_time = now;
                
                {
                    let mut w_store = store.write();
                    w_store.lhm_sensors = lhm_client.get_snapshot();
                    gpu_collector.collect(&mut w_store, elapsed_time, &lhm_client);
                    network_collector.collect(&mut w_store, elapsed_time, net_delta);
                }
            }

            // Execute any queued process actions immediately
            let actions = {
                let mut w_store = store.write();
                std::mem::take(&mut w_store.pending_process_actions)
            };
            if !actions.is_empty() {
                sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                process::execute_actions(&sys, actions);
                sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                let mut w_store = store.write();
                process::collect_processes(&sys, &last_gpu_by_pid, &mut w_store);
            }

            // Tier 3: Disk & Processes (every 3s)
            if tick % 3 == 0 {
                if current_tab == ActiveTab::Processes || current_tab == ActiveTab::Dashboard || current_tab == ActiveTab::Network {
                    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                    if current_tab == ActiveTab::Processes || current_tab == ActiveTab::Dashboard {
                        last_gpu_by_pid = gpu_proc_collector.collect();
                        let mut w_store = store.write();
                        process::collect_processes(&sys, &last_gpu_by_pid, &mut w_store);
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
                {
                    let mut w_store = store.write();
                    disk::collect_disks(&mut disks, &mut w_store, &mut disk_collector, &lhm_client, elapsed_time);
                }
            }

            // Tier 4: Append local history snapshot every 10s (with top 5 CPU processes)
            if tick % 10 == 0 || (tick == 1 && current_tab == ActiveTab::Dashboard) {
                sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                if current_tab == ActiveTab::Dashboard {
                    last_gpu_by_pid = gpu_proc_collector.collect();
                    let mut w_store = store.write();
                    process::collect_processes(&sys, &last_gpu_by_pid, &mut w_store);
                }
                if tick % 10 == 0 {
                    let mut top: Vec<TopProcessSnap> = sys
                        .processes()
                        .iter()
                        .map(|(pid, p)| TopProcessSnap {
                            pid: pid.as_u32(),
                            name: p.name().to_string_lossy().to_string(),
                            cpu_pct: p.cpu_usage(),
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

            // Request UI thread to repaint
            ctx.request_repaint();

            // Wait 1 second before next iteration
            thread::sleep(Duration::from_secs(1));
            tick = tick.wrapping_add(1);
        }
    })
}
