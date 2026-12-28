use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, components};
use crate::utils::{format_bytes, format_power, format_temperature, DataPoint};

/// Windows 11 Task Manager style GPU Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (gpu_snaps, lang) = {
        let r = store.read();
        #[allow(clippy::type_complexity)]
        let snaps: Vec<(String, u64, Option<f64>, Vec<DataPoint>, Option<f64>, Option<u64>, Option<u32>, Option<u32>, Option<u32>)> = r
            .system_info
            .gpus
            .iter()
            .enumerate()
            .map(|(i, gpu)| {
                let u_buf = r.gpu_usage.get(i);
                (
                    gpu.name.clone(),
                    gpu.vram_total_bytes,
                    u_buf.and_then(|b| b.last()).map(|d| d.value),
                    u_buf.map(|b| b.window(120.0)).unwrap_or_default(),
                    r.gpu_temp.get(i).and_then(|b| b.last()).map(|d| d.value),
                    r.gpu_vram_used.get(i).and_then(|b| b.last()).map(|d| d.value as u64),
                    r.gpu_power.get(i).and_then(|b| b.last()).map(|d| d.value as u32),
                    r.gpu_clock.get(i).and_then(|b| b.last()).map(|d| d.value as u32),
                    r.gpu_fan.get(i).and_then(|b| b.last()).map(|d| d.value as u32),
                )
            })
            .collect();
        (snaps, r.language)
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    if gpu_snaps.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(tr(lang, "no_gpu")).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
        });
        return;
    }

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                for (i, (name, vram_total, load, usage_data, temp, vram_used, power, clock, fan)) in gpu_snaps.iter().enumerate() {
                    let load_text = load.map(|v| format!("{:.1}%", v)).unwrap_or_else(|| "N/A".to_string());
                    components::hero_header(ui, &ctx, &format!("GPU {}", i), name, &load_text);
                    ui.add_space(12.0);

                    components::card(ui, &ctx, |ui| {
                        components::area_sparkline(ui, usage_data, theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 200.0), Some((0.0, 100.0)), true);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if is_en { "3D core utilization over recent 120 seconds" } else { "Mức tải nhân GPU trong 120 giây gần nhất" })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                        );
                    });

                    ui.add_space(12.0);

                    components::card(ui, &ctx, |ui| {
                        let cols = if ui.available_width() >= 600.0 { 4 } else { 2 };
                        let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
                        let stats = [
                            (tr(lang, "core_temp"), temp.map(format_temperature).unwrap_or_else(|| "N/A".to_string()), if is_en { "Die sensor" } else { "Nhiệt độ lõi" }),
                            (tr(lang, "power_draw"), power.map(format_power).unwrap_or_else(|| "N/A".to_string()), if is_en { "Board / core" } else { "Công suất" }),
                            (tr(lang, "core_clock"), clock.map(|c| format!("{} MHz", c)).unwrap_or_else(|| "N/A".to_string()), if is_en { "Graphics clock" } else { "Xung nhịp" }),
                            (tr(lang, "fan_speed"), fan.map(|f| format!("{}%", f)).unwrap_or_else(|| "N/A".to_string()), if is_en { "Fan duty" } else { "Tốc độ quạt" }),
                        ];
                        for chunk in stats.chunks(cols) {
                            ui.horizontal(|ui| {
                                for (j, (lbl, val, cap)) in chunk.iter().enumerate() {
                                    ui.allocate_ui(Vec2::new(w, 54.0), |ui| {
                                        components::stat_cell(ui, &ctx, lbl, val, cap);
                                    });
                                    if j < chunk.len() - 1 {
                                        ui.add_space(12.0);
                                    }
                                }
                            });
                        }
                    });

                    ui.add_space(12.0);

                    components::card(ui, &ctx, |ui| {
                        match *vram_used {
                            Some(used) if *vram_total > 0 => {
                                components::usage_bar(ui, tr(lang, "vram_title"), used, *vram_total, theme::COLOR_ACCENT_VIOLET);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("{} / {}", format_bytes(used), format_bytes(*vram_total)))
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META),
                                );
                            }
                            _ => {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(tr(lang, "vram_title")).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new("N/A").color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY).strong());
                                    });
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("N/A / {}", format_bytes(*vram_total)))
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META),
                                );
                            }
                        }
                    });

                    ui.add_space(20.0);
                }
            });
        });
}
