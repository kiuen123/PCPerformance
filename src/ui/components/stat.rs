use eframe::egui::{self, Color32, RichText, Ui, Vec2};

use crate::ui::components;
use crate::ui::theme;
use crate::utils::DataPoint;

pub struct Stat<'a> {
    pub label: &'a str,
    pub value: String,
    pub caption: String,
}

/// Cells of 54 height, 12 apart: `wide_columns` of them from `breakpoint` width on, otherwise 2.
pub fn stat_grid(ui: &mut Ui, breakpoint: f32, wide_columns: usize, stats: &[Stat]) {
    let ctx = ui.ctx().clone();
    components::card(ui, &ctx, |ui| {
        let cols = if ui.available_width() >= breakpoint { wide_columns } else { 2 };
        let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
        for chunk in stats.chunks(cols) {
            ui.horizontal(|ui| {
                for (i, stat) in chunk.iter().enumerate() {
                    ui.allocate_ui(Vec2::new(w, 54.0), |ui| {
                        stat_cell(ui, &ctx, stat.label, &stat.value, &stat.caption);
                    });
                    if i < chunk.len() - 1 {
                        ui.add_space(12.0);
                    }
                }
            });
        }
    });
}

pub fn hero_chart_card(ui: &mut Ui, data: &[DataPoint], color: Color32, height: f32, caption: &str) {
    let ctx = ui.ctx().clone();
    components::card(ui, &ctx, |ui| {
        components::area_sparkline(ui, data, color, Vec2::new(ui.available_width(), height), Some((0.0, 100.0)), true);
        ui.add_space(6.0);
        ui.label(components::meta(&ctx, caption));
    });
}

pub struct Rate<'a> {
    pub label: &'a str,
    pub value: String,
    pub data: &'a [DataPoint],
    pub color: Color32,
    pub caption: Option<&'a str>,
}

pub fn rate_cards(ui: &mut Ui, card_height: f32, chart_height: f32, rates: [Rate; 2]) {
    let ctx = ui.ctx().clone();
    let spacing = 12.0_f32;
    let half_w = (ui.available_width() - spacing) / 2.0;
    ui.horizontal(|ui| {
        for (i, rate) in rates.iter().enumerate() {
            ui.allocate_ui(Vec2::new(half_w, card_height), |ui| {
                components::card(ui, &ctx, |ui| {
                    components::split_row(
                        ui,
                        |ui| {
                            ui.label(components::meta(&ctx, rate.label));
                        },
                        |ui| {
                            ui.label(
                                RichText::new(&rate.value)
                                    .color(rate.color)
                                    .size(theme::TYPE_TITLE)
                                    .strong(),
                            );
                        },
                    );
                    components::area_sparkline(ui, rate.data, rate.color, Vec2::new(ui.available_width(), chart_height), None, false);
                    if let Some(caption) = rate.caption {
                        ui.label(components::meta(&ctx, caption));
                    }
                });
            });
            if i == 0 {
                ui.add_space(spacing);
            }
        }
    });
}

/// Task Manager style hero metric block (label + bold value + micro caption).
pub fn stat_cell(ui: &mut Ui, ctx: &egui::Context, label: &str, value: &str, caption: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::text_secondary(ctx)).size(theme::TYPE_META));
        ui.label(RichText::new(value).color(theme::text_primary(ctx)).size(theme::TYPE_TITLE).strong());
        if !caption.is_empty() {
            ui.label(RichText::new(caption).color(theme::text_secondary(ctx)).size(theme::TYPE_META));
        }
    });
}

/// Task Manager style header row: Title + micro hardware name on left, big KPI on right.
pub fn hero_header(ui: &mut Ui, ctx: &egui::Context, title: &str, subtitle: &str, kpi: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).color(theme::text_primary(ctx)).size(theme::TYPE_KPI).strong());
            ui.label(RichText::new(subtitle).color(theme::text_secondary(ctx)).size(theme::TYPE_META));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(kpi).color(theme::COLOR_ACCENT).size(theme::TYPE_KPI).strong());
        });
    });
}
