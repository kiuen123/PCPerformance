use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_bytes, format_power, format_temperature};

/// Windows 11 Task Manager style GPU Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (gpus, usage_bufs, temp_bufs, vram_bufs, power_bufs, clock_bufs, fan_bufs, lang) = {
        let r = store.read();
        (
            r.system_info.gpus.clone(),
            r.gpu_usage.clone(),
            r.gpu_temp.clone(),
            r.gpu_vram_used.clone(),
            r.gpu_power.clone(),
            r.gpu_clock.clone(),
            r.gpu_fan.clone(),
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    if gpus.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(tr(lang, "no_gpu")).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
        });
        return;
    }

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                for (i, gpu) in gpus.iter().enumerate() {
                    if i >= usage_bufs.len() {
                        continue;
                    }
                    let load = usage_bufs[i].last().map(|d| d.value).unwrap_or(0.0);
                    let temp = temp_bufs[i].last().map(|d| d.value).unwrap_or(0.0);
                    let vram_used = vram_bufs[i].last().map(|d| d.value as u64).unwrap_or(0);
                    let power = power_bufs[i].last().map(|d| d.value as u32).unwrap_or(0);
                    let clock = clock_bufs[i].last().map(|d| d.value as u32).unwrap_or(0);
                    let fan = fan_bufs[i].last().map(|d| d.value as u32).unwrap_or(0);

                    widgets::hero_header(ui, &ctx, &format!("GPU {}", i), &gpu.name, &format!("{:.1}%", load));
                    ui.add_space(12.0);

                    widgets::card(ui, &ctx, |ui| {
                        let d = usage_bufs[i].to_vec();
                        let s = d.len().saturating_sub(120);
                        widgets::area_sparkline(ui, &d[s..], theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 200.0), Some((0.0, 100.0)), true);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if is_en { "3D core utilization over recent 120 seconds" } else { "Mức tải nhân GPU trong 120 giây gần nhất" })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                        );
                    });

                    ui.add_space(12.0);

                    widgets::card(ui, &ctx, |ui| {
                        let cols = if ui.available_width() >= 600.0 { 4 } else { 2 };
                        let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
                        let stats = [
                            (tr(lang, "core_temp"), format_temperature(temp), if is_en { "Die sensor" } else { "Nhiệt độ lõi" }),
                            (tr(lang, "power_draw"), format_power(power), if is_en { "Board / core" } else { "Công suất" }),
                            (tr(lang, "core_clock"), format!("{} MHz", clock), if is_en { "Graphics clock" } else { "Xung nhịp" }),
                            (tr(lang, "fan_speed"), format!("{}%", fan), if is_en { "Fan duty" } else { "Tốc độ quạt" }),
                        ];
                        for chunk in stats.chunks(cols) {
                            ui.horizontal(|ui| {
                                for (j, (lbl, val, cap)) in chunk.iter().enumerate() {
                                    ui.allocate_ui(Vec2::new(w, 54.0), |ui| {
                                        widgets::stat_cell(ui, &ctx, lbl, val, cap);
                                    });
                                    if j < chunk.len() - 1 {
                                        ui.add_space(12.0);
                                    }
                                }
                            });
                        }
                    });

                    ui.add_space(12.0);

                    widgets::card(ui, &ctx, |ui| {
                        widgets::usage_bar(ui, tr(lang, "vram_title"), vram_used, gpu.vram_total_bytes, theme::COLOR_ACCENT_VIOLET);
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("{} / {}", format_bytes(vram_used), format_bytes(gpu.vram_total_bytes)))
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                        );
                    });

                    ui.add_space(20.0);
                }
            });
        });
}
