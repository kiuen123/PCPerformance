use std::sync::mpsc::Receiver;
use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, AppTheme, MetricStore};
use crate::collector::system_tools;
use crate::settings::{AppSettings, TrayMetric};
use crate::ui::translation::tr;
use crate::ui::{poll_job, spawn_job, theme, components};
use crate::utils::NetworkUnit;

/// Cached Task Manager replacement state; reading or changing it runs a process.
#[derive(Default)]
pub struct TaskmgrState {
    active: Option<bool>,
    status: String,
    /// Pending check or toggle: the current state and, for a toggle, its message.
    pending: Option<Receiver<(bool, String)>>,
    /// The user is being asked whether to replace Task Manager.
    confirming: bool,
}

impl TaskmgrState {
    fn start_toggle(&mut self, ctx: &egui::Context, active: bool, is_en: bool) {
        self.pending = Some(spawn_job(ctx, move || {
            let status = match system_tools::set_replace_taskmgr(!active) {
                Ok(()) if active => if is_en { "Disabled" } else { "Đã tắt" }.to_string(),
                Ok(()) => if is_en { "Enabled" } else { "Đã bật" }.to_string(),
                Err(e) => format!("{}: {}", if is_en { "Failed" } else { "Thất bại" }, e),
            };
            (system_tools::is_replacing_taskmgr(), status)
        }));
    }
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, taskmgr: &mut TaskmgrState) {
    let (current_lang, current_theme, current_unit, current_window, current_settings) = {
        let r = store.read();
        (r.language, r.theme, r.network_unit, r.dashboard_window, r.settings.clone())
    };
    let ctx = ui.ctx().clone();
    let is_en = current_lang == AppLanguage::English;

    if let Some((active, status)) = poll_job(&mut taskmgr.pending) {
        taskmgr.active = Some(active);
        taskmgr.status = status;
    }
    if taskmgr.active.is_none() && taskmgr.pending.is_none() {
        taskmgr.pending = Some(spawn_job(&ctx, || (system_tools::is_replacing_taskmgr(), String::new())));
    }

    if taskmgr.confirming {
        let (question, details) = if is_en {
            (
                "Replace Windows Task Manager with this app?",
                "Ctrl+Shift+Esc will open this app for every user of this PC. Turn this off again before you delete the app, or Task Manager will no longer open.",
            )
        } else {
            (
                "Thay Task Manager của Windows bằng ứng dụng này?",
                "Ctrl+Shift+Esc sẽ mở ứng dụng này với mọi người dùng trên máy. Hãy tắt tùy chọn này trước khi xóa ứng dụng, nếu không Task Manager sẽ không mở được nữa.",
            )
        };
        if let Some(accepted) = components::confirm(&ctx, "taskmgr_confirm", question, details, tr(current_lang, "replace_taskmgr_enable"), is_en) {
            taskmgr.confirming = false;
            if accepted {
                taskmgr.start_toggle(&ctx, false, is_en);
            }
        }
    }

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.label(
                    RichText::new(tr(current_lang, "settings_title"))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_KPI)
                        .strong(),
                );
                ui.label(
                    RichText::new(if is_en { "Display preferences and Windows integration" } else { "Tùy chọn hiển thị và tích hợp Windows" })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
                ui.add_space(14.0);

                components::card(ui, &ctx, |ui| {
                    // 1. Language
                    setting_row(
                        ui,
                        &ctx,
                        tr(current_lang, "language"),
                        if is_en { "Changes interface labels immediately" } else { "Thay đổi ngôn ngữ giao diện ngay lập tức" },
                        |ui| {
                            let mut selected_lang = current_lang;
                            egui::ComboBox::from_id_salt("language_combobox")
                                .selected_text(match selected_lang {
                                    AppLanguage::English => tr(current_lang, "english"),
                                    AppLanguage::Vietnamese => tr(current_lang, "vietnamese"),
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut selected_lang, AppLanguage::English, tr(current_lang, "english"));
                                    ui.selectable_value(&mut selected_lang, AppLanguage::Vietnamese, tr(current_lang, "vietnamese"));
                                });
                            if selected_lang != current_lang {
                                store.write().language = selected_lang;
                            }
                        },
                    );
                    ui.add_space(16.0);

                    // 2. Theme
                    setting_row(
                        ui,
                        &ctx,
                        tr(current_lang, "theme"),
                        if is_en { "Two-color neutral and steel blue palette" } else { "Bảng màu trung tính và xanh lam tối giản" },
                        |ui| {
                            let mut selected_theme = current_theme;
                            egui::ComboBox::from_id_salt("theme_combobox")
                                .selected_text(match selected_theme {
                                    AppTheme::Dark => tr(current_lang, "dark"),
                                    AppTheme::Light => tr(current_lang, "light"),
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut selected_theme, AppTheme::Dark, tr(current_lang, "dark"));
                                    ui.selectable_value(&mut selected_theme, AppTheme::Light, tr(current_lang, "light"));
                                });
                            if selected_theme != current_theme {
                                store.write().theme = selected_theme;
                            }
                        },
                    );
                    ui.add_space(16.0);

                    // 3. Network unit
                    setting_row(
                        ui,
                        &ctx,
                        tr(current_lang, "network_unit"),
                        if is_en { "Applies to dashboard and network throughput" } else { "Áp dụng cho tốc độ mạng trên toàn ứng dụng" },
                        |ui| {
                            let mut selected_unit = current_unit;
                            egui::ComboBox::from_id_salt("network_unit_combobox")
                                .selected_text(match selected_unit {
                                    NetworkUnit::Auto => tr(current_lang, "net_unit_auto"),
                                    NetworkUnit::KBps => tr(current_lang, "net_unit_kbps"),
                                    NetworkUnit::MBps => tr(current_lang, "net_unit_mbps"),
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut selected_unit, NetworkUnit::Auto, tr(current_lang, "net_unit_auto"));
                                    ui.selectable_value(&mut selected_unit, NetworkUnit::KBps, tr(current_lang, "net_unit_kbps"));
                                    ui.selectable_value(&mut selected_unit, NetworkUnit::MBps, tr(current_lang, "net_unit_mbps"));
                                });
                            if selected_unit != current_unit {
                                store.write().network_unit = selected_unit;
                            }
                        },
                    );
                    ui.add_space(16.0);

                    // 4. Dashboard chart sample window
                    setting_row(
                        ui,
                        &ctx,
                        if is_en { "Chart time window" } else { "Khung thời gian biểu đồ" },
                        if is_en { "Time span shown on Dashboard charts" } else { "Khoảng thời gian hiển thị trên biểu đồ bảng điều khiển" },
                        |ui| {
                            let mut selected_window = current_window;
                            let label_for = |w: usize| match w {
                                30 => "30s",
                                60 => "60s",
                                120 => "2m",
                                300 => "5m",
                                _ => "60s",
                            };
                            egui::ComboBox::from_id_salt("dashboard_window_combobox")
                                .selected_text(label_for(selected_window))
                                .show_ui(ui, |ui| {
                                    for (val, lbl) in [(30_usize, "30s"), (60, "60s"), (120, "2m"), (300, "5m")] {
                                        ui.selectable_value(&mut selected_window, val, lbl);
                                    }
                                });
                            if selected_window != current_window {
                                store.write().dashboard_window = selected_window;
                            }
                        },
                    );
                    ui.add_space(16.0);

                    // 5. Replace Windows Task Manager
                    let taskmgr_caption = if taskmgr.status.is_empty() {
                        if is_en {
                            "Intercept Ctrl+Shift+Esc using IFEO".to_string()
                        } else {
                            "Thay thế Task Manager qua registry IFEO".to_string()
                        }
                    } else {
                        taskmgr.status.clone()
                    };
                    setting_row(
                        ui,
                        &ctx,
                        tr(current_lang, "replace_taskmgr"),
                        &taskmgr_caption,
                        |ui| {
                            let active = taskmgr.active.unwrap_or(false);
                            let btn_label = if taskmgr.pending.is_some() {
                                if is_en { "Please wait..." } else { "Vui lòng chờ..." }
                            } else if active {
                                tr(current_lang, "replace_taskmgr_disable")
                            } else {
                                tr(current_lang, "replace_taskmgr_enable")
                            };
                            if ui.add_enabled(taskmgr.pending.is_none(), egui::Button::new(btn_label)).clicked() {
                                // Going back to the Windows Task Manager needs no question
                                if active {
                                    taskmgr.start_toggle(&ctx, active, is_en);
                                } else {
                                    taskmgr.confirming = true;
                                }
                            }
                        },
                    );
                });

                let mut settings = current_settings.clone();
                ui.add_space(12.0);
                alerts_card(ui, &ctx, is_en, &mut settings);
                ui.add_space(12.0);
                tray_card(ui, &ctx, is_en, &mut settings);
                ui.add_space(12.0);
                overlay_card(ui, &ctx, is_en, &mut settings);
                if settings != current_settings {
                    store.write().settings = settings;
                }

                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr(current_lang, "mcp_hint"))
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
            });
        });
}

fn alerts_card(ui: &mut Ui, ctx: &egui::Context, is_en: bool, settings: &mut AppSettings) {
    let alerts = &mut settings.alerts;
    components::card(ui, ctx, |ui| {
        card_title(ui, ctx, if is_en { "Alerts" } else { "Cảnh báo" });
        switch_row(
            ui,
            ctx,
            is_en,
            if is_en { "Show alerts" } else { "Hiện cảnh báo" },
            if is_en { "Windows notification when a limit is passed" } else { "Thông báo Windows khi vượt giới hạn" },
            &mut alerts.enabled,
        );
        ui.add_enabled_ui(alerts.enabled, |ui| {
            let over = if is_en { "Alert when higher for 30 seconds" } else { "Báo khi cao hơn trong 30 giây" };
            for (title, caption, value, range, suffix) in [
                (if is_en { "CPU temperature" } else { "Nhiệt độ CPU" }, over, &mut alerts.cpu_temp_c, 50.0..=110.0, " °C"),
                (if is_en { "GPU temperature" } else { "Nhiệt độ GPU" }, over, &mut alerts.gpu_temp_c, 50.0..=110.0, " °C"),
                (
                    if is_en { "Drive temperature" } else { "Nhiệt độ ổ đĩa" },
                    if is_en { "For drives that report no limit of their own" } else { "Cho ổ đĩa không tự báo giới hạn" },
                    &mut alerts.disk_temp_c,
                    40.0..=90.0,
                    " °C",
                ),
                (if is_en { "RAM usage" } else { "Mức dùng RAM" }, over, &mut alerts.ram_pct, 50.0..=99.0, " %"),
                (
                    if is_en { "Free drive space" } else { "Dung lượng ổ đĩa trống" },
                    if is_en { "Alert when lower and under 20 GB" } else { "Báo khi thấp hơn và dưới 20 GB" },
                    &mut alerts.disk_free_pct,
                    1.0..=50.0,
                    " %",
                ),
            ] {
                ui.add_space(16.0);
                setting_row(ui, ctx, title, caption, |ui| {
                    ui.add(egui::DragValue::new(value).range(range).speed(0.5).max_decimals(0).suffix(suffix));
                });
            }
            ui.add_space(16.0);
            switch_row(
                ui,
                ctx,
                is_en,
                if is_en { "Memory leaks" } else { "Rò rỉ bộ nhớ" },
                if is_en { "Report programs whose memory grows for hours" } else { "Báo chương trình có bộ nhớ tăng suốt nhiều giờ" },
                &mut alerts.memory_leaks,
            );
        });
    });
}

fn tray_card(ui: &mut Ui, ctx: &egui::Context, is_en: bool, settings: &mut AppSettings) {
    components::card(ui, ctx, |ui| {
        card_title(ui, ctx, if is_en { "Notification area" } else { "Khay hệ thống" });
        switch_row(
            ui,
            ctx,
            is_en,
            if is_en { "Keep running when closed" } else { "Chạy tiếp khi đóng cửa sổ" },
            if is_en { "Closing the window leaves the icon by the clock" } else { "Đóng cửa sổ vẫn giữ biểu tượng cạnh đồng hồ" },
            &mut settings.close_to_tray,
        );
        ui.add_space(16.0);
        setting_row(
            ui,
            ctx,
            if is_en { "Number on the icon" } else { "Số trên biểu tượng" },
            if is_en { "Value drawn on the icon by the clock" } else { "Giá trị hiện trên biểu tượng cạnh đồng hồ" },
            |ui| {
                let label = |metric: TrayMetric| match metric {
                    TrayMetric::CpuUsage => if is_en { "CPU usage" } else { "Mức dùng CPU" },
                    TrayMetric::CpuTemp => if is_en { "CPU temperature" } else { "Nhiệt độ CPU" },
                    TrayMetric::GpuTemp => if is_en { "GPU temperature" } else { "Nhiệt độ GPU" },
                    TrayMetric::RamUsage => if is_en { "RAM usage" } else { "Mức dùng RAM" },
                };
                egui::ComboBox::from_id_salt("tray_metric_combobox")
                    .selected_text(label(settings.tray_metric))
                    .show_ui(ui, |ui| {
                        for metric in [TrayMetric::CpuUsage, TrayMetric::CpuTemp, TrayMetric::GpuTemp, TrayMetric::RamUsage] {
                            ui.selectable_value(&mut settings.tray_metric, metric, label(metric));
                        }
                    });
            },
        );
    });
}

fn overlay_card(ui: &mut Ui, ctx: &egui::Context, is_en: bool, settings: &mut AppSettings) {
    components::card(ui, ctx, |ui| {
        card_title(ui, ctx, if is_en { "Small window" } else { "Cửa sổ nhỏ" });
        switch_row(
            ui,
            ctx,
            is_en,
            if is_en { "Show the small window" } else { "Hiện cửa sổ nhỏ" },
            if is_en { "Main readings, always on top of other windows" } else { "Các chỉ số chính, luôn nằm trên cửa sổ khác" },
            &mut settings.overlay,
        );
    });
}

fn card_title(ui: &mut Ui, ctx: &egui::Context, title: &str) {
    ui.label(RichText::new(title).color(theme::text_primary(ctx)).size(theme::TYPE_TITLE).strong());
    ui.add_space(10.0);
}

fn switch_row(ui: &mut Ui, ctx: &egui::Context, is_en: bool, title: &str, caption: &str, value: &mut bool) {
    setting_row(ui, ctx, title, caption, |ui| {
        ui.checkbox(value, if is_en { "On" } else { "Bật" });
    });
}

fn setting_row(
    ui: &mut Ui,
    ctx: &egui::Context,
    title: &str,
    caption: &str,
    control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).color(theme::text_primary(ctx)).size(theme::TYPE_BODY).strong());
            ui.label(RichText::new(caption).color(theme::text_secondary(ctx)).size(theme::TYPE_META));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_task_manager_asks_first() {
        let store = Arc::new(RwLock::new(MetricStore::new()));
        store.write().language = AppLanguage::English;
        let mut state = TaskmgrState { active: Some(false), confirming: true, ..Default::default() };
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render(ui, &store, &mut state));
            });
            texts = out.shapes.into_iter().filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            }).collect();
        }
        assert!(texts.iter().any(|t| t.contains("Turn this off again before you delete the app")), "{texts:?}");
        assert!(state.confirming && state.pending.is_none(), "nothing may change before the answer");
    }
}
