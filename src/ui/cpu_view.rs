use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_frequency, format_temperature};

/// Windows 11 Task Manager style CPU Performance view with hero filled chart and per-core sparklines.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (cpu_name, cores, threads, avg_freq, base_freq, cpu_temp, cpu_power, cpu_pct, cpu_buf, per_core, lang) = {
        let r = store.read();
        (
            r.system_info.cpu_name.clone(),
            r.system_info.cpu_cores,
            r.system_info.cpu_threads,
            r.cpu_frequency.last().map(|d| d.value).unwrap_or(0.0),
            r.system_info.cpu_base_frequency_mhz,
            r.cpu_temp.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_power.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_total.clone(),
            r.cpu_per_core.clone(),
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                widgets::hero_header(ui, &ctx, "CPU", &cpu_name, &format!("{:.1}%", cpu_pct));
                ui.add_space(12.0);

                // Hero Filled Area Chart
                widgets::card(ui, &ctx, |ui| {
                    let data = cpu_buf.to_vec();
                    let start = data.len().saturating_sub(120);
                    widgets::area_sparkline(ui, &data[start..], theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 210.0), Some((0.0, 100.0)), true);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(if is_en { "Utilization over recent 120 seconds (0 to 100%)" } else { "Mức sử dụng trong 120 giây gần nhất (0 đến 100%)" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                });

                ui.add_space(12.0);

                // Task Manager style bottom stat grid
                widgets::card(ui, &ctx, |ui| {
                    let cols = if ui.available_width() >= 640.0 { 5 } else { 2 };
                    let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
                    let stats = [
                        (tr(lang, "cpu_usage"), format!("{:.1}%", cpu_pct), if is_en { "Aggregate load".to_string() } else { "Tải tổng thể".to_string() }),
                        (tr(lang, "frequency"), format_frequency(avg_freq as u64), format!("Base {}", format_frequency(base_freq))),
                        (tr(lang, "temperature"), if cpu_temp > 0.0 { format_temperature(cpu_temp) } else { "N/A".to_string() }, if is_en { "Package / Tdie".to_string() } else { "Cảm biến gói".to_string() }),
                        (tr(lang, "power"), if cpu_power > 0.0 { format!("{:.1} W", cpu_power) } else { "N/A".to_string() }, if is_en { "Package draw".to_string() } else { "Công suất CPU".to_string() }),
                        (tr(lang, "cores_threads"), format!("{} / {}", cores, threads), if is_en { "Physical / Logical".to_string() } else { "Nhân / Luồng".to_string() }),
                    ];
                    for chunk in stats.chunks(cols) {
                        ui.horizontal(|ui| {
                            for (i, (lbl, val, cap)) in chunk.iter().enumerate() {
                                ui.allocate_ui(Vec2::new(w, 54.0), |ui| {
                                    widgets::stat_cell(ui, &ctx, lbl, val, cap);
                                });
                                if i < chunk.len() - 1 {
                                    ui.add_space(12.0);
                                }
                            }
                        });
                    }
                });

                ui.add_space(12.0);

                // Logical Processors mini area sparklines grid (like Windows Task Manager)
                widgets::card(ui, &ctx, |ui| {
                    ui.label(RichText::new(tr(lang, "per_core")).color(theme::text_primary(&ctx)).size(theme::TYPE_TITLE).strong());
                    ui.label(
                        RichText::new(if is_en { "Live utilization per logical processor" } else { "Biểu đồ tải trực tiếp từng luồng xử lý" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                    ui.add_space(10.0);

                    let spacing = 8.0;
                    let cols = ((ui.available_width() + spacing) / (150.0 + spacing)).floor().clamp(1.0, 4.0) as usize;
                    let col_w = (ui.available_width() - spacing * (cols - 1) as f32) / cols as f32;

                    for (ci, chunk) in per_core.chunks(cols).enumerate() {
                        ui.horizontal(|ui| {
                            for (j, buf) in chunk.iter().enumerate() {
                                let idx = ci * cols + j;
                                let val = buf.last().map(|d| d.value).unwrap_or(0.0);
                                ui.allocate_ui(Vec2::new(col_w, 64.0), |ui| {
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(format!("Core {}", idx)).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(format!("{:.0}%", val)).color(theme::text_primary(&ctx)).size(theme::TYPE_META).strong());
                                            });
                                        });
                                        let d = buf.to_vec();
                                        let s = d.len().saturating_sub(40);
                                        widgets::area_sparkline(ui, &d[s..], theme::color_for_percent(val), Vec2::new(col_w, 42.0), Some((0.0, 100.0)), false);
                                    });
                                });
                                if j < chunk.len() - 1 {
                                    ui.add_space(spacing);
                                }
                            }
                        });
                        ui.add_space(spacing);
                    }
                });
            });
        });
}
