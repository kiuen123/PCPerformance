use std::sync::Arc;
use eframe::egui::{self, Context, CentralPanel, SidePanel};
use parking_lot::RwLock;

use crate::buffer::store::{MetricStore, ActiveTab};
use crate::collector::lhm_client::LhmClient;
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
mod process_view;
mod sensors_view;
mod settings_view;
mod tools_view;
mod translation;
mod widgets;

/// Main application structure managing the shared metric store thread interface.
pub struct PerfMonApp {
    store: Arc<RwLock<MetricStore>>,
    lhm_client: LhmClient,
    last_applied_dark: Option<bool>,
    history_state: history_view::HistoryViewState,
    tools_state: tools_view::ToolsViewState,
    port_filter: String,
    taskmgr_status: String,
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
            taskmgr_status: String::new(),
        }
    }
}

impl eframe::App for PerfMonApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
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
                ActiveTab::Settings => settings_view::render(ui, &self.store, &mut self.taskmgr_status),
            }
        });
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let r_store = self.store.read();
        let settings = PersistedSettings {
            sidebar_collapsed: r_store.sidebar_collapsed,
            language: r_store.language,
            theme: r_store.theme,
            network_unit: r_store.network_unit,
            dashboard_window: r_store.dashboard_window,
        };
        eframe::set_value(storage, eframe::APP_KEY, &settings);
    }

    fn on_exit(&mut self) {
        self.lhm_client.shutdown();
    }
}
