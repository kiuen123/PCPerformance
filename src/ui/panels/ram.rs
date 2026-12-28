use eframe::egui::{self, RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, DataPoint};

pub struct RamPanel {
    lang: AppLanguage,
    ram_pct: f64,
    ram_used: u64,
    ram_total: u64,
    ram_avail: u64,
    swap_used: u64,
    swap_total: u64,
    commit_used: u64,
    commit_total: u64,
    ram_hist: Vec<DataPoint>,
}

impl RamPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        Self {
            lang: store.language,
            ram_pct: store.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            ram_used: store.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            ram_total: store.system_info.ram_total_bytes,
            ram_avail: store.ram_available_bytes,
            swap_used: store.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            swap_total: store.swap_total_bytes,
            commit_used: store.commit_used_bytes,
            commit_total: store.commit_total_bytes,
            ram_hist: store.ram_percent.window(store.dashboard_window as f64),
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(self.lang, "memory"))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_TITLE)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.1}%", self.ram_pct))
                            .color(theme::color_for_percent(self.ram_pct))
                            .size(theme::TYPE_KPI)
                            .strong(),
                    );
                });
            });
            ui.add_space(6.0);
            components::labeled_area_chart(
                ui,
                &self.ram_hist,
                theme::COLOR_ACCENT_VIOLET,
                Vec2::new(ui.available_width(), 82.0),
                Some((0.0, 100.0)),
                ["100%", "50%", "0%"],
            );
            ui.add_space(8.0);
            components::flat_bar(ui, &ctx, self.ram_pct, theme::color_for_percent(self.ram_pct), 4.0);
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} / {}", format_bytes(self.ram_used), format_bytes(self.ram_total)))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_BODY)
                        .strong(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}: {}",
                            if is_en { "Available" } else { "Khả dụng" },
                            format_bytes(self.ram_avail)
                        ))
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                    );
                });
            });
            ui.add_space(8.0);

            // Swap & Committed on 1 row split into 2 equal columns
            let mem_cols_w = ui.available_width();
            let col_gap = 12.0_f32;
            let col_w = ((mem_cols_w - col_gap) / 2.0).max(80.0);
            let swap_pct = if self.swap_total > 0 {
                (self.swap_used as f64 / self.swap_total as f64) * 100.0
            } else {
                0.0
            };
            let commit_pct = if self.commit_total > 0 {
                (self.commit_used as f64 / self.commit_total as f64) * 100.0
            } else {
                0.0
            };

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = col_gap;
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Swap (Pagefile)")
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META)
                                .strong(),
                        );
                        if self.swap_total > 0 {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.0}%", swap_pct))
                                        .color(theme::color_for_percent(swap_pct))
                                        .size(theme::TYPE_META)
                                        .strong(),
                                );
                            });
                        }
                    });
                    components::flat_bar(ui, &ctx, swap_pct, theme::color_for_percent(swap_pct), 3.0);
                    let swap_val = if self.swap_total > 0 {
                        format!("{} / {}", format_bytes(self.swap_used), format_bytes(self.swap_total))
                    } else if is_en {
                        "Disabled / 0 B".to_string()
                    } else {
                        "Không bật / 0 B".to_string()
                    };
                    ui.label(RichText::new(swap_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                });
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if is_en { "Committed" } else { "Đã cam kết" })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META)
                                .strong(),
                        );
                        if self.commit_total > 0 {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.0}%", commit_pct))
                                        .color(theme::color_for_percent(commit_pct))
                                        .size(theme::TYPE_META)
                                        .strong(),
                                );
                            });
                        }
                    });
                    components::flat_bar(ui, &ctx, commit_pct, theme::color_for_percent(commit_pct), 3.0);
                    let commit_val = if self.commit_total > 0 {
                        format!("{} / {}", format_bytes(self.commit_used), format_bytes(self.commit_total))
                    } else {
                        "N/A".to_string()
                    };
                    ui.label(RichText::new(commit_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                });
            });
        });
    }
}
