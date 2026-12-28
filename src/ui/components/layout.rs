use eframe::egui::{self, Ui, Vec2};

/// Page margin of the detail tabs (20 at the sides, 16 above and below).
pub fn page<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, add_contents)
        .inner
}

/// `page` with a vertical scroll area inside.
pub fn scroll_page<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    page(ui, |ui| egui::ScrollArea::vertical().show(ui, add_contents).inner)
}

pub fn column_width(available: f32, gap: f32, columns: usize) -> f32 {
    (available - gap * (columns.saturating_sub(1)) as f32) / columns.max(1) as f32
}

/// Two blocks side by side with the given widths, or stacked with `gap` between them when `widths` is None.
pub fn responsive_pair(
    ui: &mut Ui,
    gap: f32,
    widths: Option<(f32, f32)>,
    left: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    let Some((left_w, right_w)) = widths else {
        left(ui);
        ui.add_space(gap);
        right(ui);
        return;
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), egui::Layout::top_down(egui::Align::Min), left);
        ui.allocate_ui_with_layout(Vec2::new(right_w, 0.0), egui::Layout::top_down(egui::Align::Min), right);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_width_leaves_room_for_gaps() {
        assert_eq!(column_width(100.0, 10.0, 2), 45.0);
        assert_eq!(column_width(100.0, 10.0, 1), 100.0);
    }
}
