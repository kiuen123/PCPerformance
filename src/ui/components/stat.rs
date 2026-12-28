use eframe::egui::{self, RichText, Ui};

use crate::ui::theme;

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
