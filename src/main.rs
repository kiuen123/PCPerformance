#![windows_subsystem = "windows"] // Always hide console window

mod alerts;
mod leak;
mod settings;
mod tray;
mod utils;
mod buffer;
mod collector;
mod mcp;
mod ui;

use std::sync::Arc;
use parking_lot::RwLock;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use eframe::egui;
use buffer::store::{AppLanguage, AppTheme, MetricStore};
use collector::lhm_client::LhmClient;
use collector::system_tools;
use ui::PerfMonApp;
use utils::NetworkUnit;

fn default_dashboard_window() -> usize {
    60
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PersistedSettings {
    sidebar_collapsed: bool,
    language: AppLanguage,
    theme: AppTheme,
    network_unit: NetworkUnit,
    #[serde(default = "default_dashboard_window")]
    dashboard_window: usize,
    #[serde(default)]
    app: settings::AppSettings,
}

fn main() -> eframe::Result<()> {
    // Optional read-only MCP stdio server mode for AI assistants
    if std::env::args().any(|a| a == "--mcp") {
        mcp::run_mcp_stdio();
        return Ok(());
    }

    let elevated = system_tools::is_elevated();
    let mut wait_for_other_ms = 0;
    if let Some(pid) = tray::running_instance() {
        if !elevated || system_tools::is_process_elevated(pid) {
            tray::activate_running_instance();
            return Ok(());
        }
        // Started as administrator while one without those rights is running: replace it.
        tray::ask_running_instance_to_quit();
        wait_for_other_ms = 10_000;
    }

    // Sensors, services and most process actions need admin rights. They are requested here rather
    // than in the manifest, so that `--mcp` can be started by an ordinary program. If the user
    // declines, continue with what works without them. The flag stops a relaunch loop.
    const ELEVATED_FLAG: &str = "--elevated";
    if !elevated && !std::env::args().any(|a| a == ELEVATED_FLAG) && system_tools::relaunch_elevated(ELEVATED_FLAG) {
        return Ok(());
    }
    if !tray::claim_single_instance(wait_for_other_ms) {
        tray::activate_running_instance();
        return Ok(());
    }
    if elevated {
        std::thread::spawn(system_tools::repair_taskmgr_replacement);
    }

    // 1. Initialize Thread-safe central MetricStore
    let store = Arc::new(RwLock::new(MetricStore::new()));
    
    // 2. Configure window properties
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PC Performance Monitor")
        .with_inner_size([1024.0, 600.0])
        .with_min_inner_size([720.0, 480.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../pcpef_icon_256.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    
    let store_clone = Arc::clone(&store);
    
    // 3. Launch Native App
    eframe::run_native(
        "PC Performance Monitor",
        options,
        Box::new(move |cc| {
            if let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|h| h.as_raw()) {
                tray::start(handle.hwnd.get());
            }

            // Initialize LHM helper client once and share between collector and UI (for clean shutdown)
            let lhm_client = LhmClient::new();

            // Spawn hardware polling collector thread, passing the GUI Context
            collector::start_collector_thread(store_clone, cc.egui_ctx.clone(), lhm_client.clone());
            
            // Restore persisted settings (with fallback to legacy bool key)
            if let Some(storage) = cc.storage {
                if let Some(settings) = eframe::get_value::<PersistedSettings>(storage, eframe::APP_KEY) {
                    let mut w_store = store.write();
                    w_store.sidebar_collapsed = settings.sidebar_collapsed;
                    w_store.language = settings.language;
                    w_store.theme = settings.theme;
                    w_store.network_unit = settings.network_unit;
                    w_store.settings = settings.app;
                    w_store.dashboard_window = match settings.dashboard_window {
                        30 | 60 | 120 | 300 => settings.dashboard_window,
                        _ => 60,
                    };
                } else if let Some(collapsed) = eframe::get_value::<bool>(storage, eframe::APP_KEY) {
                    store.write().sidebar_collapsed = collapsed;
                }
            }

            // Build App UI
            let app = PerfMonApp::new(store.clone(), lhm_client);
            Ok(Box::new(app))
        }),
    )
}
