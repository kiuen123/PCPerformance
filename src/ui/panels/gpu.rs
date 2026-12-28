use eframe::egui::{self, RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::buffer::RingBuffer;
use crate::ui::components::{self, trim_name};
use crate::ui::panels::missing;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_temperature, DataPoint, GpuInfo};

type GpuSnapshot = (
    GpuInfo,
    Vec<DataPoint>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    u64,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

pub struct GpuPanel {
    lang: AppLanguage,
    gpus: Vec<GpuSnapshot>,
}

impl GpuPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        // An empty buffer means "no live reading" and stays None
        let last = |bufs: &[RingBuffer<DataPoint>], gi: usize| bufs.get(gi).and_then(|b| b.last()).map(|d| d.value);
        let gpus: Vec<_> = store
            .system_info
            .gpus
            .iter()
            .enumerate()
            .map(|(gi, info)| {
                (
                    info.clone(),
                    store.gpu_usage.get(gi).map(|b| b.window(store.dashboard_window as f64)).unwrap_or_default(),
                    last(&store.gpu_usage, gi),
                    last(&store.gpu_temp, gi),
                    last(&store.gpu_vram_used, gi),
                    store.gpu_shared_used.get(gi).copied().unwrap_or(0),
                    last(&store.gpu_power, gi),
                    last(&store.gpu_clock, gi),
                    last(&store.gpu_fan, gi),
                )
            })
            .collect();
        Self { lang: store.language, gpus }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            if self.gpus.is_empty() {
                ui.label(
                    RichText::new(tr(self.lang, "gpu"))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_TITLE)
                        .strong(),
                );
                ui.label(
                    RichText::new(if is_en { "No GPU detected" } else { "Chưa phát hiện GPU" })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
            } else {
                let inner_w = ui.available_width();
                if self.gpus.len() > 1 {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(self.lang, "gpu"))
                                .color(theme::text_primary(&ctx))
                                .size(theme::TYPE_TITLE)
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} GPU", self.gpus.len()))
                                    .color(theme::text_secondary(&ctx))
                                    .size(theme::TYPE_META),
                            );
                        });
                    });
                    ui.add_space(6.0);
                }

                for (gi, (ginfo, g_hist, g_pct, g_temp, g_vram, g_shared_used, g_pow_mw, g_clk, g_fan)) in self.gpus.iter().enumerate() {
                    let g_shared_used = *g_shared_used;
                    let g_shared_total = ginfo.shared_ram_total_bytes;

                    let draw_gpu_inner = |ui: &mut Ui| {
                        let avail_g = ui.available_width();
                        let max_name_chars = ((avail_g - 80.0) / 7.2).floor().max(12.0) as usize;
                        let g_title = trim_name(&format!("GPU {} | {}", gi, ginfo.name), max_name_chars);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(g_title)
                                    .color(theme::text_primary(&ctx))
                                    .size(if self.gpus.len() == 1 { theme::TYPE_TITLE } else { theme::TYPE_BODY })
                                    .strong(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(g_pct.map_or("N/A".to_string(), |p| format!("{:.1}%", p)))
                                        .color(g_pct.map_or(theme::text_secondary(&ctx), theme::color_for_percent))
                                        .size(if self.gpus.len() == 1 { theme::TYPE_KPI } else { theme::TYPE_TITLE })
                                        .strong(),
                                );
                            });
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (temp_text, temp_col) = match *g_temp {
                                Some(t) => (format_temperature(t), theme::color_for_temperature(t)),
                                None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
                            };
                            ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
                            ui.label(
                                RichText::new(match g_clk {
                                    Some(c) => format!("{:.0} MHz", c),
                                    None => missing(is_en, "Clock", "Xung nhịp"),
                                })
                                .color(theme::text_primary(&ctx))
                                .size(theme::TYPE_BODY),
                            );
                            ui.label(
                                RichText::new(match g_pow_mw {
                                    Some(mw) => format!("{:.0} W", mw / 1000.0),
                                    None => missing(is_en, "Power", "Công suất"),
                                })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_BODY),
                            );
                            ui.label(
                                RichText::new(match g_fan {
                                    Some(f) => format!("{} {:.0}%", if is_en { "Fan" } else { "Quạt" }, f),
                                    None => missing(is_en, "Fan", "Quạt"),
                                })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                            );
                        });

                        ui.add_space(4.0);
                        components::labeled_area_chart(
                            ui,
                            g_hist,
                            theme::COLOR_ACCENT,
                            Vec2::new(ui.available_width(), 68.0),
                            Some((0.0, 100.0)),
                            ["100%", "50%", "0%"],
                        );
                        ui.add_space(6.0);

                        // None while VRAM usage has no live reading or the total is unknown
                        let vram_pct = g_vram
                            .filter(|_| ginfo.vram_total_bytes > 0)
                            .map(|v| (v / ginfo.vram_total_bytes as f64) * 100.0);
                        let shared_pct = if g_shared_total > 0 {
                            (g_shared_used as f64 / g_shared_total as f64) * 100.0
                        } else {
                            0.0
                        };
                        // VRAM & Shared RAM always on 1 row split into 2 equal columns
                        let mem_w = ui.available_width();
                        let m_gap = 12.0_f32;
                        let half_m = ((mem_w - m_gap) / 2.0).max(70.0);
                        let vram_col = vram_pct.map_or(theme::text_secondary(&ctx), theme::color_for_percent);
                        let shared_col = theme::color_for_percent(shared_pct);
                        let vram_val = format!(
                            "{} / {}",
                            g_vram.map_or("N/A".to_string(), |v| format_bytes(v as u64)),
                            format_bytes(ginfo.vram_total_bytes)
                        );
                        let shared_val = if g_shared_total > 0 {
                            format!("{} / {}", format_bytes(g_shared_used), format_bytes(g_shared_total))
                        } else {
                            format_bytes(g_shared_used)
                        };

                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = m_gap;
                            ui.vertical(|ui| {
                                ui.set_width(half_m);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("VRAM")
                                            .color(theme::text_secondary(&ctx))
                                            .size(theme::TYPE_META)
                                            .strong(),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(vram_pct.map_or("N/A".to_string(), |p| format!("{:.0}%", p))).color(vram_col).size(theme::TYPE_META).strong());
                                    });
                                });
                                components::flat_bar(ui, &ctx, vram_pct.unwrap_or(0.0), vram_col, 4.0);
                                ui.label(RichText::new(vram_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                            });
                            ui.vertical(|ui| {
                                ui.set_width(half_m);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(if is_en { "Shared RAM" } else { "RAM dùng chung" })
                                            .color(theme::text_secondary(&ctx))
                                            .size(theme::TYPE_META)
                                            .strong(),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(format!("{:.0}%", shared_pct)).color(shared_col).size(theme::TYPE_META).strong());
                                    });
                                });
                                components::flat_bar(ui, &ctx, shared_pct, shared_col, 4.0);
                                ui.label(RichText::new(shared_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                            });
                        });
                    };

                    if self.gpus.len() == 1 {
                        ui.vertical(|ui| {
                            ui.set_width(inner_w);
                            draw_gpu_inner(ui);
                        });
                    } else {
                        components::sub_card(ui, &ctx, inner_w, draw_gpu_inner);
                        if gi + 1 < self.gpus.len() {
                            ui.add_space(10.0);
                        }
                    }
                }
            }
        });
    }
}
