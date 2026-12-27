use std::sync::mpsc::Receiver;
use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, AppTheme, MetricStore};
use crate::collector::system_tools;
use crate::ui::translation::tr;
use crate::ui::{poll_job, spawn_job, theme, widgets};
use crate::utils::NetworkUnit;

/// Cached Task Manager replacement state; reading or changing it runs a process.
#[derive(Default)]
pub struct TaskmgrState {
    active: Option<bool>,
    status: String,
    /// Pending check or toggle: the current state and, for a toggle, its message.
    pending: Option<Receiver<(bool, String)>>,
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, taskmgr: &mut TaskmgrState) {
    let (current_lang, current_theme, current_unit, current_window) = {
        let r = store.read();
        (r.language, r.theme, r.network_unit, r.dashboard_window)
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

                widgets::card(ui, &ctx, |ui| {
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
                                taskmgr.pending = Some(spawn_job(&ctx, move || {
                                    let status = match system_tools::set_replace_taskmgr(!active) {
                                        Ok(()) if active => if is_en { "Disabled" } else { "Đã tắt" }.to_string(),
                                        Ok(()) => if is_en { "Enabled" } else { "Đã bật" }.to_string(),
                                        Err(e) => format!("{}: {}", if is_en { "Failed" } else { "Thất bại" }, e),
                                    };
                                    (system_tools::is_replacing_taskmgr(), status)
                                }));
                            }
                        },
                    );
                });

                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr(current_lang, "mcp_hint"))
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
            });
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
