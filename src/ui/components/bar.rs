use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Ui, Vec2};

use crate::ui::components::layout;
use crate::ui::theme;

pub struct Meter {
    pub label: String,
    pub percent: Option<f64>,
    pub percent_text: Option<String>,
    pub color: Color32,
    pub value: String,
}

/// Two labelled bars in equal columns, 12 apart.
pub fn meter_pair(ui: &mut Ui, bar_height: f32, min_column: f32, meters: [Meter; 2]) {
    let ctx = ui.ctx().clone();
    let gap = 12.0_f32;
    let col_w = layout::column_width(ui.available_width(), gap, 2).max(min_column);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for meter in meters {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(meter.label)
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META)
                            .strong(),
                    );
                    if let Some(pct_text) = meter.percent_text {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(pct_text)
                                    .color(meter.color)
                                    .size(theme::TYPE_META)
                                    .strong(),
                            );
                        });
                    }
                });
                flat_bar(ui, &ctx, meter.percent.unwrap_or(0.0), meter.color, bar_height);
                ui.label(RichText::new(meter.value).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
            });
        }
    });
}

/// Choose balanced column count so many-core CPUs wrap neatly into 2, 3, or 4 even rows.
fn core_grid_dims(count: usize, avail_w: f32) -> (usize, usize) {
    if count == 0 {
        return (1, 0);
    }
    let cols = if count <= 10 {
        count
    } else if count <= 16 {
        if avail_w >= 760.0 { count } else { count.div_ceil(2) }
    } else if count <= 32 {
        // e.g. 28 threads -> 14 x 2 rows
        count.div_ceil(2)
    } else if count <= 64 {
        // e.g. 48 threads -> 16 x 3 rows
        count.div_ceil(3)
    } else {
        count.div_ceil(4)
    };
    let rows = count.div_ceil(cols);
    (cols.max(1), rows)
}

/// Render per-core vertical columns (1 column per core showing current %) with numeric value below.
pub fn core_columns(ui: &mut Ui, values: &[f64]) {
    if values.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    let avail_w = ui.available_width();
    let (cols, rows) = core_grid_dims(values.len(), avail_w);

    let bar_h = 34.0_f32;
    let num_h = 16.0_f32;
    let row_h = bar_h + num_h + 2.0;
    let gap_x = 6.0_f32;
    let gap_y = 6.0_f32;
    let total_h = rows as f32 * row_h + (rows.saturating_sub(1)) as f32 * gap_y;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, total_h), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let cell_w = ((avail_w - gap_x * (cols.saturating_sub(1)) as f32) / cols as f32).max(16.0);
    let painter = ui.painter();
    let track = theme::track_color(&ctx);
    let text_col = theme::text_secondary(&ctx);
    let font = egui::FontId::proportional(theme::TYPE_META);

    for (idx, &pct) in values.iter().enumerate() {
        let r = idx / cols;
        let c = idx % cols;
        let x = rect.left() + c as f32 * (cell_w + gap_x);
        let y = rect.top() + r as f32 * (row_h + gap_y);

        // Background column track
        let col_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, bar_h));
        painter.rect_filled(col_rect, CornerRadius::same(2), track);

        // Vertical fill growing upward from bottom
        let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
        if frac > 0.01 {
            let fill_h = (bar_h * frac).max(2.0);
            let fill_rect = Rect::from_min_size(
                Pos2::new(x, col_rect.bottom() - fill_h),
                Vec2::new(cell_w, fill_h),
            );
            painter.rect_filled(fill_rect, CornerRadius::same(2), theme::color_for_percent(pct));
        }

        // Numeric value directly below the column (colored by load severity)
        let label_col = if pct >= 1.0 { theme::color_for_percent(pct) } else { text_col };
        let g = painter.layout_no_wrap(format!("{:.0}", pct), font.clone(), label_col);
        painter.galley(
            Pos2::new(col_rect.center().x - g.size().x / 2.0, col_rect.bottom() + 2.0),
            g,
            label_col,
        );
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_grid_is_balanced() {
        assert_eq!(core_grid_dims(0, 900.0), (1, 0));
        assert_eq!(core_grid_dims(16, 760.0), (16, 1));
        assert_eq!(core_grid_dims(16, 700.0), (8, 2));
        assert_eq!(core_grid_dims(28, 900.0), (14, 2));
        assert_eq!(core_grid_dims(48, 900.0), (16, 3));
        assert_eq!(core_grid_dims(128, 900.0), (32, 4));
    }
}
