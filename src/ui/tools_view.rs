use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::collector::file_lock::{self, LockReport, LockingProcess};
use crate::collector::system_tools;
use crate::ui::translation::tr;
use crate::ui::{poll_job, spawn_job, theme, components};
use crate::utils::{ProcessAction, ProcessTarget, ServiceEntry, StartupEntry};

#[derive(Clone, Copy, PartialEq)]
pub enum ToolsSubTab {
    FileLock,
    Startup,
    Services,
}

/// An action that waits for the user's confirmation.
enum Confirm {
    DeleteStartup(StartupEntry),
    StopService(ServiceEntry),
    EndTask(LockingProcess),
}

/// Status message plus the refreshed list, sent back by a worker thread.
type ListJob<T> = Option<Receiver<(String, Vec<T>)>>;

pub struct ToolsViewState {
    sub_tab: ToolsSubTab,
    lock_path: String,
    /// Path the current results belong to.
    lock_checked_path: String,
    lock_results: Vec<LockingProcess>,
    lock_status: String,
    lock_job: Option<Receiver<Result<LockReport, String>>>,
    startup_entries: Vec<StartupEntry>,
    startup_loaded: bool,
    startup_status: String,
    startup_job: ListJob<StartupEntry>,
    services: Vec<ServiceEntry>,
    services_loaded: bool,
    service_filter: String,
    service_status: String,
    service_job: ListJob<ServiceEntry>,
    confirm: Option<Confirm>,
}

impl Default for ToolsViewState {
    fn default() -> Self {
        Self {
            sub_tab: ToolsSubTab::FileLock,
            lock_path: String::new(),
            lock_checked_path: String::new(),
            lock_results: Vec::new(),
            lock_status: String::new(),
            lock_job: None,
            startup_entries: Vec::new(),
            startup_loaded: false,
            startup_status: String::new(),
            startup_job: None,
            services: Vec::new(),
            services_loaded: false,
            service_filter: String::new(),
            service_status: String::new(),
            service_job: None,
            confirm: None,
        }
    }
}

impl ToolsViewState {
    /// Look up `path`. With `after_actions`, first wait until the collector ran the queued actions.
    fn start_lock_lookup(
        &mut self,
        ctx: &egui::Context,
        path: String,
        is_en: bool,
        after_actions: Option<Arc<RwLock<MetricStore>>>,
    ) {
        self.lock_results.clear();
        self.lock_status.clear();
        self.lock_checked_path = path.clone();
        self.lock_job = Some(spawn_job(ctx, move || {
            if let Some(store) = after_actions {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !store.read().pending_process_actions.is_empty() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(100));
                }
                // The queue is emptied just before the actions run; give the process time to exit.
                std::thread::sleep(Duration::from_secs(1));
            }
            file_lock::find_locking_processes(&path, is_en)
        }));
    }

    fn start_startup_job(&mut self, ctx: &egui::Context, action: impl FnOnce() -> String + Send + 'static) {
        self.startup_loaded = true;
        self.startup_status.clear();
        self.startup_job = Some(spawn_job(ctx, move || (action(), system_tools::collect_startup_entries())));
    }

    fn start_service_job(&mut self, ctx: &egui::Context, action: impl FnOnce() -> String + Send + 'static) {
        self.services_loaded = true;
        self.service_status.clear();
        self.service_job = Some(spawn_job(ctx, move || (action(), system_tools::collect_services())));
    }

    fn control_service(&mut self, ctx: &egui::Context, name: String, start: bool, is_en: bool) {
        self.start_service_job(ctx, move || match (system_tools::control_service(&name, start), start) {
            (Ok(()), _) if !wait_for_service(&name, start) => {
                format!("{}: {}", if is_en { "Request sent, but the service has not changed state yet" } else { "Đã gửi yêu cầu nhưng dịch vụ chưa đổi trạng thái" }, name)
            }
            (Ok(()), true) => format!("{}: {}", if is_en { "Started" } else { "Đã bật" }, name),
            (Ok(()), false) => format!("{}: {}", if is_en { "Stopped" } else { "Đã dừng" }, name),
            (Err(e), true) => format!("{} {}: {}", if is_en { "Could not start" } else { "Không thể bật" }, name, e),
            (Err(e), false) => format!("{} {}: {}", if is_en { "Could not stop" } else { "Không thể dừng" }, name, e),
        });
    }

    fn poll_jobs(&mut self, lang: AppLanguage) {
        match poll_job(&mut self.lock_job) {
            Some(Ok(report)) => {
                self.lock_status = lock_status(lang, &report);
                self.lock_results = report.processes;
            }
            Some(Err(e)) => self.lock_status = e,
            None => {}
        }
        if let Some((status, entries)) = poll_job(&mut self.startup_job) {
            self.startup_status = status;
            self.startup_entries = entries;
        }
        if let Some((status, services)) = poll_job(&mut self.service_job) {
            self.service_status = status;
            self.services = services;
        }
    }
}

/// Says how much was checked, so that an incomplete check is not taken for "nothing is locked".
fn lock_status(lang: AppLanguage, report: &LockReport) -> String {
    let is_en = lang == AppLanguage::English;
    let files = report.files_checked;
    let mut text = if report.processes.is_empty() {
        tr(lang, "file_lock_none").to_string()
    } else {
        format!("{} {}", report.processes.len(), tr(lang, "file_lock_found"))
    };
    if files != 1 || !report.complete {
        text += &if is_en { format!(" Files checked: {files}.") } else { format!(" Số file đã kiểm tra: {files}.") };
    }
    if !report.complete {
        text += if is_en {
            " The folder was not checked completely: it has too many files, or some could not be read. Try a subfolder or a single file."
        } else {
            " Chưa kiểm tra hết thư mục: có quá nhiều file hoặc có mục không đọc được. Hãy thử một thư mục con hoặc một file cụ thể."
        };
    }
    text
}

/// `sc` returns before the service changed state; wait up to about 10 seconds for it.
fn wait_for_service(name: &str, start: bool) -> bool {
    let wanted = if start { "Running" } else { "Stopped" };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if system_tools::collect_services().iter().any(|s| s.name == name && s.state == wanted) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn busy_label(ui: &mut Ui, lang: AppLanguage) {
    ui.spinner();
    ui.label(if lang == AppLanguage::English { "Working..." } else { "Đang xử lý..." });
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, state: &mut ToolsViewState) {
    let lang = store.read().language;
    let is_en = lang == AppLanguage::English;
    let ctx = ui.ctx().clone();
    state.poll_jobs(lang);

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
        // A new path replaces a running lookup; the same path is not requested twice.
        if state.lock_job.is_none() || state.lock_checked_path != path {
            state.start_lock_lookup(&ctx, path, is_en, None);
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

    render_confirm(&ctx, store, state, lang);
}

/// Ask before running a destructive action.
fn render_confirm(
    ctx: &egui::Context,
    store: &Arc<RwLock<MetricStore>>,
    state: &mut ToolsViewState,
    lang: AppLanguage,
) {
    let is_en = lang == AppLanguage::English;
    let Some(confirm) = &state.confirm else { return };
    let (question, details, action_label) = match confirm {
        Confirm::DeleteStartup(entry) => (
            if is_en { "Delete this startup entry? This cannot be undone." } else { "Xóa mục khởi động này? Không thể hoàn tác." },
            format!("{} [{}]\n{}", entry.name, entry.hive, entry.command),
            tr(lang, "delete"),
        ),
        Confirm::StopService(svc) => (
            if is_en { "Stop this service? Programs that need it may stop working." } else { "Dừng dịch vụ này? Các chương trình cần nó có thể ngừng hoạt động." },
            format!("{} ({})", svc.display_name, svc.name),
            tr(lang, "stop"),
        ),
        Confirm::EndTask(proc_info) => (
            if is_en { "End this process? Unsaved data will be lost." } else { "Kết thúc tiến trình này? Dữ liệu chưa lưu sẽ bị mất." },
            format!("[{}] {} ({})", proc_info.pid, proc_info.name, proc_info.app_type),
            tr(lang, "end_task"),
        ),
    };

    match components::confirm(ctx, "tools_confirm", question, &details, action_label, is_en) {
        Some(true) => {}
        Some(false) => {
            state.confirm = None;
            return;
        }
        None => return,
    }

    match state.confirm.take() {
        Some(Confirm::DeleteStartup(entry)) => state.start_startup_job(ctx, move || {
            match system_tools::delete_startup_entry(&entry.location, &entry.name) {
                Ok(()) => format!("{}: {}", if is_en { "Deleted" } else { "Đã xóa" }, entry.name),
                Err(e) => format!("{} {}: {}", if is_en { "Could not delete" } else { "Không thể xóa" }, entry.name, e),
            }
        }),
        Some(Confirm::StopService(svc)) => state.control_service(ctx, svc.name, false, is_en),
        Some(Confirm::EndTask(proc_info)) => {
            {
                let mut w_store = store.write();
                w_store.process_action_error.clear();
                w_store.pending_process_actions.push(ProcessAction::Kill(ProcessTarget {
                    pid: proc_info.pid,
                    start_time: proc_info.start_time,
                }));
            }
            let path = state.lock_checked_path.clone();
            state.start_lock_lookup(ctx, path, is_en, Some(store.clone()));
        }
        None => {}
    }
}

fn render_file_lock(
    ui: &mut Ui,
    store: &Arc<RwLock<MetricStore>>,
    state: &mut ToolsViewState,
    lang: AppLanguage,
    ctx: &egui::Context,
) {
    let busy = state.lock_job.is_some();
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
                if ui.add_enabled(!busy, egui::Button::new(tr(lang, "check"))).clicked() {
                    let path = state.lock_path.clone();
                    state.start_lock_lookup(ctx, path, lang == AppLanguage::English, None);
                }
            });

            if busy {
                ui.add_space(8.0);
                ui.horizontal(|ui| busy_label(ui, lang));
            }
            let action_error = store.read().process_action_error.clone();
            if !action_error.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(action_error).color(ui.visuals().error_fg_color));
            }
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
                                state.confirm = Some(Confirm::EndTask(proc_info.clone()));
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
    lang: AppLanguage,
    ctx: &egui::Context,
) {
    if !state.startup_loaded {
        state.start_startup_job(ctx, String::new);
    }
    let busy = state.startup_job.is_some();
    let is_en = lang == AppLanguage::English;

    ui.horizontal(|ui| {
        if ui.add_enabled(!busy, egui::Button::new(tr(lang, "refresh"))).clicked() {
            state.start_startup_job(ctx, String::new);
        }
        if busy {
            busy_label(ui, lang);
        }
        if !state.startup_status.is_empty() {
            ui.label(RichText::new(&state.startup_status).color(theme::text_secondary(ctx)));
        }
    });
    ui.add_space(8.0);
    if !busy && state.startup_entries.is_empty() {
        ui.label(if is_en { "No startup entries found." } else { "Không tìm thấy mục khởi động nào." });
    }

    let mut toggle_action: Option<(String, String, bool)> = None;
    ScrollArea::vertical().show(ui, |ui| {
        for entry in &state.startup_entries {
            let (title_text, title_color, cmd_color) = if entry.enabled {
                (
                    format!("{} [{}]", entry.name, entry.hive),
                    theme::text_primary(ctx),
                    theme::text_secondary(ctx),
                )
            } else {
                let dim = theme::text_secondary(ctx).gamma_multiply(0.65);
                (
                    format!("{} [{}] ({})", entry.name, entry.hive, if is_en { "Disabled" } else { "Đã tắt" }),
                    dim,
                    dim,
                )
            };

            Frame::NONE
                .fill(theme::surface(ctx))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(title_text).color(title_color).strong());
                            ui.label(RichText::new(&entry.command).color(cmd_color).size(11.5));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!busy, egui::Button::new(tr(lang, "delete"))).clicked() {
                                state.confirm = Some(Confirm::DeleteStartup(entry.clone()));
                            }
                            ui.add_space(8.0);
                            let mut enabled = entry.enabled;
                            let toggle_label = if is_en { "Enabled" } else { "Bật" };
                            if ui.add_enabled(!busy, egui::Checkbox::new(&mut enabled, toggle_label)).changed() {
                                toggle_action = Some((entry.hive.clone(), entry.name.clone(), enabled));
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
    });

    if let Some((hive, name, enabled)) = toggle_action {
        state.start_startup_job(ctx, move || {
            match system_tools::set_startup_enabled(&hive, &name, enabled) {
                Ok(()) => format!(
                    "{}: {}",
                    match (is_en, enabled) {
                        (true, true) => "Enabled",
                        (true, false) => "Disabled",
                        (false, true) => "Đã bật",
                        (false, false) => "Đã tắt",
                    },
                    name
                ),
                Err(e) => format!(
                    "{} {}: {}",
                    match (is_en, enabled) {
                        (true, true) => "Could not enable",
                        (true, false) => "Could not disable",
                        (false, true) => "Không thể bật",
                        (false, false) => "Không thể tắt",
                    },
                    name,
                    e
                ),
            }
        });
    }
}

fn render_services(
    ui: &mut Ui,
    state: &mut ToolsViewState,
    lang: AppLanguage,
    ctx: &egui::Context,
) {
    if !state.services_loaded {
        state.start_service_job(ctx, String::new);
    }
    let busy = state.service_job.is_some();
    let is_en = lang == AppLanguage::English;

    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.service_filter)
                .desired_width(240.0)
                .hint_text(tr(lang, "search_hint")),
        );
        if ui.add_enabled(!busy, egui::Button::new(tr(lang, "refresh"))).clicked() {
            state.start_service_job(ctx, String::new);
        }
        if busy {
            busy_label(ui, lang);
        }
        if !state.service_status.is_empty() {
            ui.label(RichText::new(&state.service_status).color(theme::text_secondary(ctx)));
        }
    });
    ui.add_space(8.0);
    if !busy && state.services.is_empty() {
        ui.label(if is_en { "Could not read the service list." } else { "Không đọc được danh sách dịch vụ." });
    }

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

    let mut start_name: Option<String> = None;
    let row_height = 30.0;
    ScrollArea::vertical().show_rows(ui, row_height, filtered.len(), |ui, row_range| {
        for svc in &filtered[row_range] {
            ui.horizontal(|ui| {
                let state_color = if svc.state == "Running" {
                    theme::COLOR_GOOD
                } else {
                    theme::text_secondary(ctx)
                };
                let state_text = match svc.state.as_str() {
                    "Running" if !is_en => "Đang chạy",
                    "Stopped" if !is_en => "Đã dừng",
                    "Paused" if !is_en => "Tạm dừng",
                    "Other" if !is_en => "Khác",
                    other => other,
                };
                ui.label(RichText::new(state_text).color(state_color).size(12.0));
                ui.label(RichText::new(&svc.display_name).color(theme::text_primary(ctx)).strong());
                ui.label(RichText::new(format!("({})", svc.name)).color(theme::text_secondary(ctx)).size(11.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if svc.state == "Running" {
                        if ui.add_enabled(!busy, egui::Button::new(tr(lang, "stop"))).clicked() {
                            state.confirm = Some(Confirm::StopService(svc.clone()));
                        }
                    } else if ui.add_enabled(!busy, egui::Button::new(tr(lang, "start"))).clicked() {
                        start_name = Some(svc.name.clone());
                    }
                });
            });
        }
    });

    if let Some(name) = start_name {
        state.control_service(ctx, name, true, is_en);
    }
}
