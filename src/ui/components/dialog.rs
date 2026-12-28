use eframe::egui::{self, RichText};

use crate::ui::theme;

/// Ask before a destructive action. Returns the answer, or None while the question is still open.
pub fn confirm(ctx: &egui::Context, id: &str, question: &str, details: &str, action_label: &str, is_en: bool) -> Option<bool> {
    let modal = egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.label(RichText::new(question).color(theme::text_primary(ctx)).strong());
        ui.add_space(8.0);
        ui.label(RichText::new(details).color(theme::text_secondary(ctx)));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let cancelled = ui.button(if is_en { "Cancel" } else { "Hủy" }).clicked();
            (ui.button(action_label).clicked(), cancelled)
        })
        .inner
    });
    let (accepted, cancelled) = modal.inner;
    if accepted {
        Some(true)
    } else {
        (cancelled || modal.should_close()).then_some(false)
    }
}
