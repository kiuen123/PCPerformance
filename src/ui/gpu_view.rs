use std::sync::Arc;
use eframe::egui::Ui;
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, Stat};
use crate::ui::theme;
use crate::ui::translation::tr;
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
            ui.label(components::body_muted(&ctx, tr(lang, "no_gpu")));
        });
        return;
    }

    components::scroll_page(ui, |ui| {
        for (i, (name, vram_total, load, usage_data, temp, vram_used, power, clock, fan)) in gpu_snaps.iter().enumerate() {
            let load_text = load.map(|v| format!("{:.1}%", v)).unwrap_or_else(|| "N/A".to_string());
            components::hero_header(ui, &ctx, &format!("GPU {}", i), name, &load_text);
            ui.add_space(12.0);

            components::hero_chart_card(
                ui,
                usage_data,
                theme::COLOR_ACCENT,
                200.0,
                if is_en { "3D core utilization over recent 120 seconds" } else { "Mức tải nhân GPU trong 120 giây gần nhất" },
            );

            ui.add_space(12.0);

            let stats = [
                Stat {
                    label: tr(lang, "core_temp"),
                    value: temp.map(format_temperature).unwrap_or_else(|| "N/A".to_string()),
                    caption: if is_en { "Die sensor" } else { "Nhiệt độ lõi" }.to_string(),
                },
                Stat {
                    label: tr(lang, "power_draw"),
                    value: power.map(format_power).unwrap_or_else(|| "N/A".to_string()),
                    caption: if is_en { "Board / core" } else { "Công suất" }.to_string(),
                },
                Stat {
                    label: tr(lang, "core_clock"),
                    value: clock.map(|c| format!("{} MHz", c)).unwrap_or_else(|| "N/A".to_string()),
                    caption: if is_en { "Graphics clock" } else { "Xung nhịp" }.to_string(),
                },
                Stat {
                    label: tr(lang, "fan_speed"),
                    value: fan.map(|f| format!("{}%", f)).unwrap_or_else(|| "N/A".to_string()),
                    caption: if is_en { "Fan duty" } else { "Tốc độ quạt" }.to_string(),
                },
            ];
            components::stat_grid(ui, 600.0, 4, &stats);

            ui.add_space(12.0);

            components::card(ui, &ctx, |ui| {
                match *vram_used {
                    Some(used) if *vram_total > 0 => {
                        components::usage_bar(ui, tr(lang, "vram_title"), used, *vram_total, theme::COLOR_ACCENT_VIOLET);
                        ui.add_space(4.0);
                        ui.label(components::meta(
                            &ctx,
                            format!("{} / {}", format_bytes(used), format_bytes(*vram_total)),
                        ));
                    }
                    _ => {
                        components::split_row(
                            ui,
                            |ui| {
                                ui.label(components::body(&ctx, tr(lang, "vram_title")).strong());
                            },
                            |ui| {
                                ui.label(components::body_muted(&ctx, "N/A").strong());
                            },
                        );
                        ui.add_space(4.0);
                        ui.label(components::meta(
                            &ctx,
                            format!("N/A / {}", format_bytes(*vram_total)),
                        ));
                    }
                }
            });

            ui.add_space(20.0);
        }
    });
}
