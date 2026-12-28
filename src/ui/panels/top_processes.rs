use eframe::egui::{self, RichText, Ui};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components;
use crate::ui::panels::trim_name;
use crate::ui::theme;
use crate::utils::{format_bytes, ProcessInfo};

/// Top 5 processes by CPU, GPU and RAM.
pub struct TopProcessesPanel {
    lang: AppLanguage,
    ram_total: u64,
    total_procs: usize,
    top_cpu: Vec<ProcessInfo>,
    top_gpu: Vec<ProcessInfo>,
    top_ram: Vec<ProcessInfo>,
}

impl TopProcessesPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        Self {
            lang: store.language,
            ram_total: store.system_info.ram_total_bytes,
            total_procs: store.processes.len(),
            top_cpu: store.top_cpu.clone(),
            top_gpu: store.top_gpu.clone(),
            top_ram: store.top_ram.clone(),
        }
    }

    pub fn show(&self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;
        let mut open_all = false;

        components::bento_card(ui, &ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if is_en { "Top Processes" } else { "Tiến trình tải cao" })
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_TITLE)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(if is_en { "View all" } else { "Xem tất cả" }).clicked() {
                        open_all = true;
                    }
                });
            });
            ui.add_space(8.0);

            let inner_w = ui.available_width();
            let p_cols = if inner_w >= 720.0 { 3 } else { 1 };
            let p_gap = 14.0_f32;
            let p_w = (inner_w - p_gap * (p_cols - 1) as f32) / p_cols as f32;

            let draw_proc_col = |ui: &mut Ui, title: &str, mode: u8, items: &[ProcessInfo]| {
                ui.set_width(p_w);
                ui.label(RichText::new(title).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY).strong());
                ui.add_space(4.0);
                if items.is_empty() {
                    ui.label(
                        RichText::new(if is_en { "Sampling..." } else { "Đang lấy mẫu..." })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                    return;
                }
                for p in items {
                    let (val_text, pct, col) = match mode {
                        0 => (
                            format!("{:.1}%", p.cpu_usage),
                            p.cpu_usage as f64,
                            theme::color_for_percent(p.cpu_usage as f64),
                        ),
                        1 => (
                            format!("{:.1}%", p.gpu_usage),
                            p.gpu_usage as f64,
                            theme::color_for_percent(p.gpu_usage as f64),
                        ),
                        _ => {
                            let rp = if self.ram_total > 0 {
                                (p.memory_bytes as f64 / self.ram_total as f64) * 100.0
                            } else {
                                0.0
                            };
                            (format_bytes(p.memory_bytes), rp, theme::color_for_percent(rp))
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(trim_name(&p.name, 22))
                                .color(theme::text_primary(&ctx))
                                .size(theme::TYPE_BODY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(val_text).color(col).size(theme::TYPE_BODY).strong());
                        });
                    });
                    components::flat_bar(ui, &ctx, pct, col, 3.0);
                    ui.add_space(5.0);
                }
            };

            if p_cols == 3 {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = p_gap;
                    ui.vertical(|ui| draw_proc_col(ui, "Top 5 CPU", 0, &self.top_cpu));
                    ui.vertical(|ui| draw_proc_col(ui, "Top 5 GPU", 1, &self.top_gpu));
                    ui.vertical(|ui| draw_proc_col(ui, "Top 5 RAM", 2, &self.top_ram));
                });
            } else {
                draw_proc_col(ui, "Top 5 CPU", 0, &self.top_cpu);
                ui.add_space(8.0);
                draw_proc_col(ui, "Top 5 GPU", 1, &self.top_gpu);
                ui.add_space(8.0);
                draw_proc_col(ui, "Top 5 RAM", 2, &self.top_ram);
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(if is_en {
                    format!("Showing top 5 per resource out of {} running processes", self.total_procs)
                } else {
                    format!("Hiển thị 5 tiến trình cao nhất mỗi mục trên tổng {} tiến trình", self.total_procs)
                })
                .color(theme::text_secondary(&ctx))
                .size(theme::TYPE_META),
            );
        });

        open_all
    }
}
