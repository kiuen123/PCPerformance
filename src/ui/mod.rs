use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use eframe::egui::{self, Context, CentralPanel, SidePanel};
use parking_lot::RwLock;

use crate::buffer::store::{MetricStore, ActiveTab};
use crate::collector::lhm_client::LhmClient;
use crate::tray;
use crate::PersistedSettings;

mod theme;
mod sidebar;
mod dashboard;
mod cpu_view;
mod memory_view;
mod gpu_view;
mod disk_view;
mod history_view;
mod network_view;
mod overlay;
mod panels;
mod process_view;
mod sensors_view;
mod settings_view;
mod tools_view;
mod translation;
mod components;

/// Viewport of the small always-on-top window.
pub fn overlay_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("overlay")
}

/// Run a blocking call on a worker thread and repaint once its result is ready.
fn spawn_job<T: Send + 'static>(ctx: &Context, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job());
        ctx.request_repaint();
    });
    rx
}

/// Take the result of a `spawn_job` call if it is ready; the slot is emptied once the job ended.
fn poll_job<T>(slot: &mut Option<Receiver<T>>) -> Option<T> {
    let result = match slot.as_ref()?.try_recv() {
        Ok(value) => Some(value),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => None,
    };
    *slot = None;
    result
}

/// Main application structure managing the shared metric store thread interface.
pub struct PerfMonApp {
    store: Arc<RwLock<MetricStore>>,
    lhm_client: LhmClient,
    last_applied_dark: Option<bool>,
    history_state: history_view::HistoryViewState,
    tools_state: tools_view::ToolsViewState,
    port_filter: String,
    taskmgr_state: settings_view::TaskmgrState,
}

impl PerfMonApp {
    /// Create new PerfMonApp wrapper.
    pub fn new(store: Arc<RwLock<MetricStore>>, lhm_client: LhmClient) -> Self {
        Self {
            store,
            lhm_client,
            last_applied_dark: None,
            history_state: history_view::HistoryViewState::default(),
            tools_state: tools_view::ToolsViewState::default(),
            port_filter: String::new(),
            taskmgr_state: settings_view::TaskmgrState::default(),
        }
    }

    fn draw(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) && tray::should_hide_on_close(self.store.read().settings.close_to_tray) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray::hide_window();
        }
        if self.store.read().settings.overlay {
            overlay::show(ctx, &self.store);
        }
        if tray::is_window_hidden() {
            return; // still called about once a second, but nobody sees it
        }

        // 1. Check for F11 key press to toggle fullscreen
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            let is_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fullscreen));
        }

        // 2. Fetch current active tab and theme settings
        let (active_tab, is_dark, sidebar_collapsed) = {
            let r_store = self.store.read();
            (
                r_store.active_tab,
                r_store.theme == crate::buffer::store::AppTheme::Dark,
                r_store.sidebar_collapsed,
            )
        };
        
        // 3. Apply customized styling theme only when it changes
        if self.last_applied_dark != Some(is_dark) {
            theme::apply_theme(ctx, is_dark);
            self.last_applied_dark = Some(is_dark);
        }
        
        let sidebar_width = if sidebar_collapsed { 56.0 } else { 224.0 };
        
        // 4. Render Navigation Sidebar
        SidePanel::left("sidebar_panel")
            .exact_width(sidebar_width)
            .resizable(false)
            .show(ctx, |ui| {
                sidebar::render_sidebar(ui, &self.store);
            });
            
        if active_tab != ActiveTab::History {
            self.history_state.unload();
        }

        // 5. Render Main Active Tab Content
        CentralPanel::default().show(ctx, |ui| {
            match active_tab {
                ActiveTab::Dashboard => dashboard::render(ui, &self.store),
                ActiveTab::Cpu => cpu_view::render(ui, &self.store),
                ActiveTab::Memory => memory_view::render(ui, &self.store),
                ActiveTab::Gpu => gpu_view::render(ui, &self.store),
                ActiveTab::Disk => disk_view::render(ui, &self.store),
                ActiveTab::Network => network_view::render(ui, &self.store, &mut self.port_filter),
                ActiveTab::Processes => process_view::render(ui, &self.store),
                ActiveTab::History => history_view::render(ui, &self.store, &mut self.history_state),
                ActiveTab::Sensors => sensors_view::render(ui, &self.store),
                ActiveTab::Tools => tools_view::render(ui, &self.store, &mut self.tools_state),
                ActiveTab::Settings => settings_view::render(ui, &self.store, &mut self.taskmgr_state),
            }
        });
    }
}

impl eframe::App for PerfMonApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.draw(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let r_store = self.store.read();
        let settings = PersistedSettings {
            sidebar_collapsed: r_store.sidebar_collapsed,
            language: r_store.language,
            theme: r_store.theme,
            network_unit: r_store.network_unit,
            dashboard_window: r_store.dashboard_window,
            app: r_store.settings.clone(),
        };
        eframe::set_value(storage, eframe::APP_KEY, &settings);
    }

    fn on_exit(&mut self) {
        self.lhm_client.shutdown();
        crate::collector::net_proc::stop();
        tray::remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::Alert;
    use crate::buffer::store::{AppLanguage, AppTheme, BUFFER_CAPACITY};
    use crate::buffer::RingBuffer;
    use crate::collector::lhm_client::{BatterySensor, DiskSensor, FanSensor, GpuSensor, LhmSnapshot, SensorSource, VoltageSensor};
    use crate::leak::LeakSuspect;
    use crate::utils::{DataPoint, DiskInfo, GpuInfo, GpuVendor, NetworkInterfaceInfo, PortEntry, ProcessInfo, ProcessTarget};

    fn fill(buf: &mut RingBuffer<DataPoint>) {
        for i in 0..400 {
            buf.push(DataPoint::new(i as f64, (i % 100) as f64));
        }
    }

    fn populate(store: &mut MetricStore) {
        store.system_info.gpus = vec![GpuInfo {
            name: "GPU".into(),
            vendor: GpuVendor::Nvidia,
            vram_total_bytes: 1 << 30,
            shared_ram_total_bytes: 1 << 30,
        }];
        store.init_gpu_buffers(1);
        store.init_cpu_core_buffers(28);
        store.disks = vec![DiskInfo {
            name: "D".into(),
            mount_point: "C:\\".into(),
            total_bytes: 100,
            available_bytes: 40,
            fs_type: "NTFS".into(),
            is_removable: false,
            drive_letter: Some("C:".into()),
            active_time_pct: Some(3.0),
            read_bytes_per_sec: 1.0,
            write_bytes_per_sec: 1.0,
            disk_type: "SSD".into(),
            temperature_c: Some(38.0),
        }];
        store.disk_history.insert("C:\\".into(), RingBuffer::new(BUFFER_CAPACITY));
        store.network_interfaces = vec![NetworkInterfaceInfo {
            name: "Ethernet".into(),
            rx_bytes_per_sec: 1200.0,
            tx_bytes_per_sec: 340.0,
            total_rx_bytes: 1 << 28,
            total_tx_bytes: 1 << 26,
        }];
        let (mut eth_rx, mut eth_tx) = (RingBuffer::new(BUFFER_CAPACITY), RingBuffer::new(BUFFER_CAPACITY));
        fill(&mut eth_rx);
        fill(&mut eth_tx);
        store.net_if_history.insert("Ethernet".into(), (eth_rx, eth_tx));
        store.swap_total_bytes = 8 << 30;
        store.swap_used.push(DataPoint::new(399.0, (2 << 30) as f64));
        store.commit_total_bytes = 32 << 30;
        store.commit_used_bytes = 12 << 30;
        let procs: Vec<ProcessInfo> = (1..200)
            .map(|pid| ProcessInfo {
                pid,
                parent_pid: Some(pid / 2),
                name: format!("p{pid}"),
                exe_path: None,
                cpu_usage: 1.0,
                gpu_usage: 1.0,
                memory_bytes: 1,
                private_bytes: 1,
                io_bytes_per_sec: 1.0,
                net_bytes_per_sec: Some(1.0),
                start_time: pid as u64,
            })
            .collect();
        crate::collector::process::store_processes(store, procs);
        store.process_tree_view = true;
        for buf in [&mut store.cpu_total, &mut store.cpu_temp, &mut store.ram_percent, &mut store.net_rx, &mut store.net_tx] {
            fill(buf);
        }
        fill(&mut store.gpu_usage[0]);
        store.cpu_per_core.iter_mut().for_each(fill);
        store.disk_history.values_mut().for_each(fill);
    }

    fn populate_multi(store: &mut MetricStore) {
        let long_gpu_name = "NVIDIA GeForce RTX 4090 Ti Super Ultra Extreme Edition 24 GB";
        debug_assert_eq!(long_gpu_name.chars().count(), 60);
        store.system_info.gpus = vec![
            GpuInfo {
                name: "RTX 4070".into(),
                vendor: GpuVendor::Nvidia,
                vram_total_bytes: 12 << 30,
                shared_ram_total_bytes: 16 << 30,
            },
            GpuInfo {
                name: long_gpu_name.into(),
                vendor: GpuVendor::Nvidia,
                vram_total_bytes: 0,
                shared_ram_total_bytes: 0,
            },
        ];
        store.init_gpu_buffers(2);
        fill(&mut store.gpu_usage[0]);
        fill(&mut store.gpu_temp[0]);
        store.gpu_vram_used[0].push(DataPoint::new(399.0, (4 << 30) as f64));
        store.gpu_shared_used[0] = 1 << 30;
        fill(&mut store.gpu_power[0]);
        fill(&mut store.gpu_clock[0]);
        fill(&mut store.gpu_fan[0]);

        store.disks = vec![
            DiskInfo {
                name: "System".into(),
                mount_point: "C:\\".into(),
                total_bytes: 500 << 30,
                available_bytes: 200 << 30,
                fs_type: "NTFS".into(),
                is_removable: false,
                drive_letter: Some("C:".into()),
                active_time_pct: Some(12.0),
                read_bytes_per_sec: 2048.0,
                write_bytes_per_sec: 1024.0,
                disk_type: "SSD".into(),
                temperature_c: Some(40.0),
            },
            DiskInfo {
                name: "Data".into(),
                mount_point: "D:\\".into(),
                total_bytes: 1000 << 30,
                available_bytes: 600 << 30,
                fs_type: "NTFS".into(),
                is_removable: false,
                drive_letter: Some("D:".into()),
                active_time_pct: None,
                read_bytes_per_sec: 512.0,
                write_bytes_per_sec: 256.0,
                disk_type: "HDD".into(),
                temperature_c: None,
            },
            DiskInfo {
                name: "Volume".into(),
                mount_point: "Volume3".into(),
                total_bytes: 0,
                available_bytes: 0,
                fs_type: "NTFS".into(),
                is_removable: false,
                drive_letter: None,
                active_time_pct: Some(0.0),
                read_bytes_per_sec: 0.0,
                write_bytes_per_sec: 0.0,
                disk_type: "SSD".into(),
                temperature_c: None,
            },
        ];
        store.disk_history.clear();
        for mount in ["C:\\", "D:\\"] {
            let mut buf = RingBuffer::new(BUFFER_CAPACITY);
            fill(&mut buf);
            store.disk_history.insert(mount.into(), buf);
        }

        store.network_interfaces = vec![
            NetworkInterfaceInfo {
                name: "Ethernet".into(),
                rx_bytes_per_sec: 2500.0,
                tx_bytes_per_sec: 800.0,
                total_rx_bytes: 1 << 30,
                total_tx_bytes: 1 << 28,
            },
            NetworkInterfaceInfo {
                name: "Wi-Fi".into(),
                rx_bytes_per_sec: 5120.0,
                tx_bytes_per_sec: 1024.0,
                total_rx_bytes: 2 << 30,
                total_tx_bytes: 512 << 20,
            },
            NetworkInterfaceInfo {
                name: "vEthernet (WSL)".into(),
                rx_bytes_per_sec: 320.0,
                tx_bytes_per_sec: 128.0,
                total_rx_bytes: 64 << 20,
                total_tx_bytes: 32 << 20,
            },
        ];
        store.net_if_history.clear();
        for name in ["Ethernet", "Wi-Fi"] {
            let (mut rx, mut tx) = (RingBuffer::new(BUFFER_CAPACITY), RingBuffer::new(BUFFER_CAPACITY));
            fill(&mut rx);
            fill(&mut tx);
            store.net_if_history.insert(name.into(), (rx, tx));
        }

        store.swap_total_bytes = 0;
        store.swap_used.clear();
        store.commit_total_bytes = 0;
        store.commit_used_bytes = 0;

        store.alerts = std::collections::VecDeque::from([
            Alert {
                ts: 1_600_086_400,
                title: "CPU is too hot".into(),
                message: "CPU is at 95°C (limit 90°C).".into(),
            },
            Alert {
                ts: 1_600_000_000,
                title: "Drive is almost full".into(),
                message: "C:\\ has only 4.00 GB free (4.0%).".into(),
            },
        ]);
        store.leaks = vec![LeakSuspect {
            target: ProcessTarget { pid: 42, start_time: 100 },
            name: "leaky.exe".into(),
            from_bytes: 512 << 20,
            to_bytes: 2 << 30,
            hours: 3.0,
        }];

        store.process_action_error = "Access denied".into();
        store.ports = (0..3)
            .map(|i| PortEntry {
                protocol: if i == 0 { "UDP" } else { "TCP" }.into(),
                local_addr: "127.0.0.1".into(),
                local_port: 8080 + i,
                remote_addr: "10.0.0.2".into(),
                remote_port: 443,
                state: "ESTABLISHED".into(),
                pid: 100 + i as u32,
                process_name: format!("server{i}.exe"),
            })
            .collect();
        let disk = |name: &str, life_pct, warn_temp| DiskSensor {
            name: name.into(),
            temp: 45.0,
            life_pct,
            total_read_gb: Some(1200.0),
            total_written_gb: Some(3400.0),
            power_on_hours: Some(9000.0),
            available_spare_pct: life_pct,
            warn_temp,
        };
        store.lhm_sensors = LhmSnapshot {
            source: SensorSource::Helper,
            memory_temp: Some(41.5),
            fans: (0..3).map(|i| FanSensor { name: format!("Fan {i}"), hardware: "Board".into(), rpm: 900.0 * i as f64 }).collect(),
            voltages: vec![VoltageSensor { name: "+12V".into(), hardware: "Board".into(), volts: 12.096 }],
            gpus: vec![GpuSensor { name: "GPU".into(), load: Some(30.0), temp: 61.0, power: 120.0, clock: 1800.0, fan_pct: Some(40.0), fan_rpm: 1300.0 }],
            // Good, worn, hot, and one without wear data
            disks: vec![disk("NVMe", Some(97.0), None), disk("Old", Some(5.0), None), disk("Hot", Some(90.0), Some(40.0)), DiskSensor { name: "HDD".into(), temp: 35.0, ..Default::default() }],
            battery: Some(BatterySensor { name: "Battery".into(), charge_pct: Some(80.0), charge_rate_w: Some(-12.5), voltage_v: Some(11.4) }),
        };
    }

    /// Writes every shape of every tab to UI_SNAPSHOT_DIR, to compare the UI before and after a refactor.
    /// History is left out: it loads this computer's own records on a worker thread.
    #[test]
    #[ignore]
    fn ui_snapshot() {
        let dir = std::path::PathBuf::from(std::env::var("UI_SNAPSHOT_DIR").expect("set UI_SNAPSHOT_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(RwLock::new(MetricStore::new()));
        let mut app = PerfMonApp::new(Arc::clone(&store), LhmClient::new());
        let ctx = Context::default();
        for state in ["empty", "single", "multi"] {
            match state {
                "single" => populate(&mut store.write()),
                "multi" => populate_multi(&mut store.write()),
                _ => {}
            }
            // One state per process lets the three of them run side by side
            if std::env::var("UI_SNAPSHOT_STATE").is_ok_and(|only| only != state) {
                continue;
            }
            for theme in [AppTheme::Dark, AppTheme::Light] {
                for lang in [AppLanguage::English, AppLanguage::Vietnamese] {
                    for tab in [
                        ActiveTab::Dashboard, ActiveTab::Cpu, ActiveTab::Memory, ActiveTab::Gpu, ActiveTab::Disk,
                        ActiveTab::Network, ActiveTab::Processes, ActiveTab::Sensors, ActiveTab::Tools, ActiveTab::Settings,
                    ] {
                        {
                            let mut s = store.write();
                            (s.theme, s.language, s.active_tab) = (theme, lang, tab);
                        }
                        for width in [720.0, 1000.0, 1300.0, 1900.0] {
                            let mut text = String::new();
                            for _ in 0..2 { // the second frame is the settled layout
                                let input = egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 3000.0))),
                                    time: Some(0.0),
                                    ..Default::default()
                                };
                                let out = ctx.run(input, |ctx| app.draw(ctx));
                                text = out.shapes.iter().map(|s| format!("{s:?}\n")).collect();
                            }
                            std::fs::write(dir.join(format!("{state}-{theme:?}-{lang:?}-{tab:?}-{width}.txt")), text).unwrap();
                        }
                    }
                }
            }
        }
        app.lhm_client.shutdown();
    }

    /// Every tab must draw without panicking, both before the first samples arrive and with data.
    #[test]
    fn every_tab_draws() {
        let store = Arc::new(RwLock::new(MetricStore::new()));
        let mut app = PerfMonApp::new(Arc::clone(&store), LhmClient::new());
        let ctx = Context::default();
        for with_data in [false, true] {
            if with_data {
                populate(&mut store.write());
            }
            for lang in [AppLanguage::English, AppLanguage::Vietnamese] {
                for collapsed in [false, true] {
                    for tab in [
                        ActiveTab::Dashboard, ActiveTab::Cpu, ActiveTab::Memory, ActiveTab::Gpu, ActiveTab::Disk, ActiveTab::Network,
                        ActiveTab::Processes, ActiveTab::History, ActiveTab::Sensors, ActiveTab::Tools, ActiveTab::Settings,
                    ] {
                        {
                            let mut s = store.write();
                            (s.language, s.active_tab, s.sidebar_collapsed) = (lang, tab, collapsed);
                        }
                        for size in [egui::vec2(720.0, 480.0), egui::vec2(1900.0, 1000.0)] {
                            let input = egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                                ..Default::default()
                            };
                            let out = ctx.run(input, |ctx| app.draw(ctx));
                            assert!(out.shapes.len() > 5, "{tab:?} drew nothing");
                        }
                    }
                }
            }
        }
        app.lhm_client.shutdown();
    }

    /// Run one frame and return the drawn texts with the centers of their positions.
    fn texts(ctx: &Context, width: f32, events: Vec<egui::Event>, draw: impl FnMut(&Context)) -> Vec<(String, egui::Pos2)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 6000.0))),
            events,
            ..Default::default()
        };
        ctx.run(input, draw)
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                _ => None,
            })
            .collect()
    }

    /// A panel needs neither the dashboard around it nor a wide window, and may appear twice.
    #[test]
    fn panels_draw_anywhere_and_twice() {
        for with_data in [false, true] {
            let mut store = MetricStore::new();
            store.language = AppLanguage::English;
            if with_data {
                populate(&mut store);
                populate_multi(&mut store);
            }
            for width in [320.0, 1200.0] {
                let ctx = Context::default();
                ctx.options_mut(|o| o.warn_on_id_clash = true); // off by default in release builds
                let draw = || {
                    texts(&ctx, width, vec![], |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            for _ in 0..2 {
                                panels::AlertsPanel::from_store(&store).show(ui);
                                panels::CpuPanel::from_store(&store).show(ui);
                                panels::RamPanel::from_store(&store).show(ui);
                                panels::GpuPanel::from_store(&store).show(ui);
                                panels::DiskPanel::from_store(&store).show(ui);
                                panels::NetworkPanel::from_store(&store).show(ui);
                                panels::TopProcessesPanel::from_store(&store).show(ui);
                            }
                        });
                    })
                };
                draw();
                let texts = draw();
                assert!(!texts.iter().any(|(t, _)| t.contains("First use of")), "ID clash: {texts:?}");
                for expected in ["CPU |", "Top 5 GPU"] {
                    let count = texts.iter().filter(|(t, _)| t.starts_with(expected)).count();
                    assert_eq!(count, 2, "{expected:?} at width {width}: {texts:?}");
                }
            }
        }
    }

    /// The panels only report a click; the dashboard must still switch the tab.
    #[test]
    fn dashboard_buttons_open_their_tab() {
        for (label, tab) in [("Details", ActiveTab::Network), ("View all", ActiveTab::Processes)] {
            let store = Arc::new(RwLock::new(MetricStore::new()));
            populate(&mut store.write());
            store.write().language = AppLanguage::English;
            let ctx = Context::default();
            let frame = |events| {
                texts(&ctx, 1200.0, events, |ctx| {
                    CentralPanel::default().show(ctx, |ui| dashboard::render(ui, &store));
                })
            };
            frame(vec![]);
            let texts = frame(vec![]);
            let pos = texts.iter().find(|(t, _)| t == label).unwrap_or_else(|| panic!("{label:?} not in {texts:?}")).1;
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            assert_eq!(store.read().active_tab, ActiveTab::Dashboard);
            frame(vec![button(false)]);
            assert_eq!(store.read().active_tab, tab, "after clicking {label:?}");
        }
    }
}
