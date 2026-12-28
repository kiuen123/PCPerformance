use eframe::egui::{self, Color32, CornerRadius, RichText, Ui, Vec2};

use crate::ui::theme;

/// Flat, non-animated horizontal bar painted strictly within `ui.available_width()`.
pub fn flat_bar(ui: &mut Ui, ctx: &egui::Context, percent: f64, color: Color32, height: f32) {
    let w = ui.available_width().max(20.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let track = if ctx.style().visuals.dark_mode {
        Color32::from_rgb(48, 52, 60)
    } else {
        Color32::from_rgb(226, 230, 236)
    };
    painter.rect_filled(rect, CornerRadius::same(2), track);
    let frac = (percent / 100.0).clamp(0.0, 1.0) as f32;
    if frac > 0.005 {
        let fill_rect = egui::Rect::from_min_size(rect.min, Vec2::new(rect.width() * frac, rect.height()));
        painter.rect_filled(fill_rect, CornerRadius::same(2), color);
    }
}

/// Render a flat, non-animated usage progress bar with percentage.
pub fn usage_bar(ui: &mut Ui, label: &str, used: u64, total: u64, color: Color32) {
    let ctx = ui.ctx().clone();
    ui.vertical(|ui| {
        let percent = if total > 0 {
            (used as f64 / total as f64) * 100.0
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{:.1}%", percent)).color(color).size(theme::TYPE_BODY).strong());
            });
        });
        ui.add_space(4.0);
        ui.add(
            egui::ProgressBar::new((percent / 100.0).clamp(0.0, 1.0) as f32)
                .fill(color)
                .corner_radius(CornerRadius::same(4))
                .animate(false),
        );
    });
}
