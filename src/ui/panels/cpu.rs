use eframe::egui::{self, CornerRadius, Pos2, Rect, RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components;
use crate::ui::panels::missing;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_frequency, format_temperature, DataPoint};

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
fn paint_core_columns(ui: &mut Ui, ctx: &egui::Context, values: &[f64]) {
    if values.is_empty() {
        return;
    }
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
    let track = theme::track_color(ctx);
    let text_col = theme::text_secondary(ctx);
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

pub struct CpuPanel {
    lang: AppLanguage,
    cpu_name: String,
    cpu_pct: f64,
    cpu_freq: u64,
    cpu_temp: Option<f64>,
    cpu_power: Option<f64>,
    cpu_hist: Vec<DataPoint>,
    core_vals: Vec<f64>,
}

impl CpuPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        let core_vals: Vec<f64> = store
            .cpu_per_core
            .iter()
            .map(|b| b.last().map(|d| d.value).unwrap_or(0.0))
            .collect();
        Self {
            lang: store.language,
            cpu_name: store.system_info.cpu_name.clone(),
            cpu_pct: store.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            cpu_freq: store.cpu_frequency.last().map(|d| d.value as u64).unwrap_or(0),
            cpu_temp: store.cpu_temp.last().map(|d| d.value),
            cpu_power: store.cpu_power.last().map(|d| d.value),
            cpu_hist: store.cpu_total.window(store.dashboard_window as f64),
            core_vals,
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "CPU | {}",
                            if self.cpu_name.is_empty() { tr(self.lang, "processor") } else { self.cpu_name.as_str() }
                        ))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_TITLE)
                        .strong(),
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (temp_text, temp_col) = match self.cpu_temp {
                            Some(t) => (format_temperature(t), theme::color_for_temperature(t)),
                            None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
                        };
                        ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
                        ui.label(
                            RichText::new(format_frequency(self.cpu_freq))
                                .color(theme::text_primary(&ctx))
                                .size(theme::TYPE_BODY),
                        );
                        ui.label(
                            RichText::new(match self.cpu_power {
                                Some(w) => format!("{:.1} W", w),
                                None => missing(is_en, "Power", "Công suất"),
                            })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_BODY),
                        );
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:.1}%", self.cpu_pct))
                            .color(theme::color_for_percent(self.cpu_pct))
                            .size(theme::TYPE_KPI)
                            .strong(),
                    );
                });
            });

            ui.add_space(6.0);
            components::labeled_area_chart(
                ui,
                &self.cpu_hist,
                theme::COLOR_ACCENT,
                Vec2::new(ui.available_width(), 120.0),
                Some((0.0, 100.0)),
                ["100%", "50%", "0%"],
            );

            ui.add_space(8.0);
            ui.label(
                RichText::new(if is_en {
                    format!("Per-core current load ({} logical threads)", self.core_vals.len())
                } else {
                    format!("Mức tải hiện tại từng nhân ({} luồng logic)", self.core_vals.len())
                })
                .color(theme::text_secondary(&ctx))
                .size(theme::TYPE_META),
            );
            ui.add_space(4.0);
            paint_core_columns(ui, &ctx, &self.core_vals);
        });
    }
}
