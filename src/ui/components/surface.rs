use eframe::egui::{Color32, CornerRadius, Frame, Ui};

use crate::ui::theme;

fn framed<R>(
    ui: &mut Ui,
    fill: Color32,
    width: f32,
    radius: u8,
    margin: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width((width - 2.0 * margin).max(40.0));
            ui.vertical(add_contents).inner
        })
        .inner
}

/// Flat borderless tonal surface card (always enforces vertical layout and full width).
pub fn card<R>(ui: &mut Ui, ctx: &eframe::egui::Context, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let target_w = ui.available_width();
    framed(ui, theme::surface(ctx), target_w, 8, 14.0, add_contents)
}

/// Compact nested tonal sub-card (always enforces vertical layout and explicit width).
pub fn sub_card<R>(
    ui: &mut Ui,
    ctx: &eframe::egui::Context,
    width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    framed(ui, theme::track_color(ctx), width, 4, 10.0, add_contents)
}

/// Compact flat tile card with tighter padding & square radius (PhoneBox + RustWTM aesthetic).
pub fn bento_card<R>(ui: &mut Ui, ctx: &eframe::egui::Context, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let target_w = ui.available_width();
    framed(ui, theme::surface(ctx), target_w, 4, 12.0, add_contents)
}
