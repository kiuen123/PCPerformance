use std::sync::Arc;
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::MetricStore;
use crate::collector::file_lock::{self, LockingProcess};
use crate::collector::system_tools;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{ProcessAction, ServiceEntry, StartupEntry};

#[derive(Clone, Copy, PartialEq)]
pub enum ToolsSubTab {
    FileLock,
    Startup,
    Services,
}

pub struct ToolsViewState {
    pub sub_tab: ToolsSubTab,
    pub lock_path: String,
    pub lock_results: Vec<LockingProcess>,
    pub lock_status: String,
    pub startup_entries: Vec<StartupEntry>,
    pub startup_loaded: bool,
    pub startup_status: String,
    pub services: Vec<ServiceEntry>,
    pub services_loaded: bool,
    pub service_filter: String,
    pub service_status: String,
}

impl Default for ToolsViewState {
    fn default() -> Self {
        Self {
            sub_tab: ToolsSubTab::FileLock,
            lock_path: String::new(),
            lock_results: Vec::new(),
            lock_status: String::new(),
            startup_entries: Vec::new(),
            startup_loaded: false,
            startup_status: String::new(),
            services: Vec::new(),
            services_loaded: false,
            service_filter: String::new(),
            service_status: String::new(),
        }
    }
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, state: &mut ToolsViewState) {
    let lang = store.read().language;
    let ctx = ui.ctx().clone();

    // Handle drag-and-drop file onto window for File Lock Finder
    let dropped_path: Option<String> = ctx.input(|i| {
        i.raw
            .dropped_files
            .first()
            .and_then(|f| f.path.as_ref().map(|p| p.to_string_lossy().to_string()))
    });
    if let Some(path) = dropped_path {
        state.sub_tab = ToolsSubTab::FileLock;
        state.lock_path = path.clone();
        match file_lock::find_locking_processes(&path) {
            Ok(list) => {
                state.lock_status = if list.is_empty() {
                    tr(lang, "file_lock_none").to_string()
                } else {
                    format!("{} {}", list.len(), tr(lang, "file_lock_found"))
                };
                state.lock_results = list;
            }
            Err(e) => {
                state.lock_results.clear();
                state.lock_status = e;
            }
        }
    }

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ui.label(
                RichText::new(tr(lang, "tools_title"))
                    .color(theme::text_primary(&ctx))
                    .strong()
                    .size(theme::TYPE_KPI),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut state.sub_tab, ToolsSubTab::FileLock, tr(lang, "tab_file_lock"));
                ui.selectable_value(&mut state.sub_tab, ToolsSubTab::Startup, tr(lang, "tab_startup"));
                ui.selectable_value(&mut state.sub_tab, ToolsSubTab::Services, tr(lang, "tab_services"));
            });
            ui.add_space(12.0);

            match state.sub_tab {
                ToolsSubTab::FileLock => render_file_lock(ui, store, state, lang, &ctx),
                ToolsSubTab::Startup => render_startup(ui, state, lang, &ctx),
                ToolsSubTab::Services => render_services(ui, state, lang, &ctx),
            }
        });
}

fn render_file_lock(
    ui: &mut Ui,
    store: &Arc<RwLock<MetricStore>>,
    state: &mut ToolsViewState,
    lang: crate::buffer::store::AppLanguage,
    ctx: &egui::Context,
) {
    Frame::NONE
        .fill(theme::surface(ctx))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new(tr(lang, "file_lock_hint"))
                    .color(theme::text_secondary(ctx))
                    .size(12.0),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.lock_path)
                        .desired_width((ui.available_width() - 100.0).max(160.0))
                        .hint_text("C:\\path\\to\\locked-file.ext"),
                );
                if ui.button(tr(lang, "check")).clicked() {
                    match file_lock::find_locking_processes(&state.lock_path) {
                        Ok(list) => {
                            state.lock_status = if list.is_empty() {
                                tr(lang, "file_lock_none").to_string()
                            } else {
                                format!("{} {}", list.len(), tr(lang, "file_lock_found"))
                            };
                            state.lock_results = list;
                        }
                        Err(e) => {
                            state.lock_results.clear();
                            state.lock_status = e;
                        }
                    }
                }
            });

            if !state.lock_status.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(&state.lock_status).color(theme::text_primary(ctx)));
            }

            ui.add_space(8.0);
            ScrollArea::vertical().show(ui, |ui| {
                for proc_info in &state.lock_results {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("[{}] {} ({})", proc_info.pid, proc_info.name, proc_info.app_type))
                                .color(theme::text_primary(ctx)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr(lang, "end_task")).clicked() {
                                store
                                    .write()
                                    .pending_process_actions
                                    .push(ProcessAction::Kill(proc_info.pid));
                            }
                        });
                    });
                }
            });
        });
}

fn render_startup(
    ui: &mut Ui,
    state: &mut ToolsViewState,
    lang: crate::buffer::store::AppLanguage,
    ctx: &egui::Context,
) {
    if !state.startup_loaded {
        state.startup_entries = system_tools::collect_startup_entries();
        state.startup_loaded = true;
    }

    ui.horizontal(|ui| {
        if ui.button(tr(lang, "refresh")).clicked() {
            state.startup_entries = system_tools::collect_startup_entries();
            state.startup_status.clear();
        }
        if !state.startup_status.is_empty() {
            ui.label(RichText::new(&state.startup_status).color(theme::text_secondary(ctx)));
        }
    });
    ui.add_space(8.0);

    let mut delete_target: Option<(String, String)> = None;
    ScrollArea::vertical().show(ui, |ui| {
        for entry in &state.startup_entries {
            Frame::NONE
                .fill(theme::surface(ctx))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!("{} [{}]", entry.name, entry.hive))
                                    .color(theme::text_primary(ctx))
                                    .strong(),
                            );
                            ui.label(
                                RichText::new(&entry.command)
                                    .color(theme::text_secondary(ctx))
                                    .size(11.5),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr(lang, "delete")).clicked() {
                                delete_target = Some((entry.location.clone(), entry.name.clone()));
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
    });

    if let Some((loc, name)) = delete_target {
        match system_tools::delete_startup_entry(&loc, &name) {
            Ok(()) => {
                state.startup_status = format!("Deleted: {}", name);
                state.startup_entries = system_tools::collect_startup_entries();
            }
            Err(e) => state.startup_status = e,
        }
    }
}

fn render_services(
    ui: &mut Ui,
    state: &mut ToolsViewState,
    lang: crate::buffer::store::AppLanguage,
    ctx: &egui::Context,
) {
    if !state.services_loaded {
        state.services = system_tools::collect_services();
        state.services_loaded = true;
    }

    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.service_filter)
                .desired_width(240.0)
                .hint_text(tr(lang, "search_hint")),
        );
        if ui.button(tr(lang, "refresh")).clicked() {
            state.services = system_tools::collect_services();
            state.service_status.clear();
        }
        if !state.service_status.is_empty() {
            ui.label(RichText::new(&state.service_status).color(theme::text_secondary(ctx)));
        }
    });
    ui.add_space(8.0);

    let filter = state.service_filter.to_lowercase();
    let filtered: Vec<ServiceEntry> = state
        .services
        .iter()
        .filter(|s| {
            filter.is_empty()
                || s.name.to_lowercase().contains(&filter)
                || s.display_name.to_lowercase().contains(&filter)
        })
        .cloned()
        .collect();

    let mut action: Option<(String, bool)> = None;
    let row_height = 30.0;
    ScrollArea::vertical().show_rows(ui, row_height, filtered.len(), |ui, row_range| {
        for svc in &filtered[row_range] {
            ui.horizontal(|ui| {
                let state_color = if svc.state == "Running" {
                    theme::COLOR_GOOD
                } else {
                    theme::text_secondary(ctx)
                };
                ui.label(RichText::new(&svc.state).color(state_color).size(12.0));
                ui.label(RichText::new(&svc.display_name).color(theme::text_primary(ctx)).strong());
                ui.label(RichText::new(format!("({})", svc.name)).color(theme::text_secondary(ctx)).size(11.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if svc.state == "Running" {
                        if ui.button(tr(lang, "stop")).clicked() {
                            action = Some((svc.name.clone(), false));
                        }
                    } else if ui.button(tr(lang, "start")).clicked() {
                        action = Some((svc.name.clone(), true));
                    }
                });
            });
        }
    });

    if let Some((name, start)) = action {
        match system_tools::control_service(&name, start) {
            Ok(()) => {
                state.service_status = format!("{}: {}", if start { "Started" } else { "Stopped" }, name);
                state.services = system_tools::collect_services();
            }
            Err(e) => state.service_status = e,
        }
    }
}
