use eframe::egui::{self, Color32, CornerRadius, Frame, Pos2, RichText, Shape, Stroke, Ui, Vec2};

use crate::buffer::RingBuffer;
use crate::ui::theme;
use crate::utils::DataPoint;

/// Flat borderless tonal surface card (always enforces vertical layout and full width).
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

pub fn card<R>(ui: &mut Ui, ctx: &egui::Context, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let target_w = ui.available_width();
    Frame::NONE
        .fill(theme::surface(ctx))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width((target_w - 28.0).max(40.0));
            ui.vertical(add_contents).inner
        })
        .inner
}

/// Paint a filled line of `data` across the full width of `rect`, scaled to `(min, max)`.
fn paint_area(
    painter: &egui::Painter,
    rect: egui::Rect,
    data: &[DataPoint],
    (min_val, max_val): (f64, f64),
    color: Color32,
    fill_alpha: u8,
    line_width: f32,
) {
    let len = data.len();
    if len < 2 {
        return;
    }
    let range = if max_val > min_val { max_val - min_val } else { 1.0 };
    let pts: Vec<Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, dp)| {
            let v = if dp.value.is_finite() { dp.value } else { min_val };
            let x = rect.left() + (i as f32 / (len - 1) as f32) * rect.width();
            let norm = ((v.clamp(min_val, max_val) - min_val) / range) as f32;
            Pos2::new(x, rect.bottom() - norm * rect.height())
        })
        .collect();

    // Clip strictly inside the chart rect so miter joins or AA feathers never bleed outside
    let chart_painter = painter.with_clip_rect(rect);

    // Subtle translucent area fill under curve (skip zero-area quads to avoid degenerate AA spikes)
    let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), fill_alpha);
    let bottom = rect.bottom();
    for pair in pts.windows(2) {
        if (bottom - pair[0].y) >= 0.5 || (bottom - pair[1].y) >= 0.5 {
            chart_painter.add(Shape::convex_polygon(
                vec![pair[0], pair[1], Pos2::new(pair[1].x, bottom), Pos2::new(pair[0].x, bottom)],
                fill_col,
                Stroke::NONE,
            ));
        }
    }

    // Crisp top curve (individual segments avoid extreme miter spikes on sharp peaks)
    let stroke = Stroke::new(line_width, color);
    for pair in pts.windows(2) {
        chart_painter.line_segment([pair[0], pair[1]], stroke);
    }
}

/// Filled area sparkline inspired by Windows 11 Task Manager / Argus.
pub fn area_sparkline(
    ui: &mut Ui,
    data: &[DataPoint],
    color: Color32,
    size: Vec2,
    y_bounds: Option<(f64, f64)>,
    show_grid: bool,
) {
    let (rect, _resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let ctx = ui.ctx();
    painter.rect_filled(rect, CornerRadius::same(6), theme::track_color(ctx));

    if show_grid {
        let grid_col = if ctx.style().visuals.dark_mode {
            Color32::from_rgba_unmultiplied(255, 255, 255, 18)
        } else {
            Color32::from_rgba_unmultiplied(15, 23, 42, 16)
        };
        let gs = Stroke::new(0.8_f32, grid_col);
        for pct in [25.0_f32, 50.0, 75.0] {
            let y = rect.bottom() - (pct / 100.0) * rect.height();
            painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], gs);
        }
        for i in 1..6 {
            let x = rect.left() + (i as f32 / 6.0) * rect.width();
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], gs);
        }
    }

    if data.len() < 2 {
        return;
    }

    let bounds = y_bounds.unwrap_or_else(|| {
        let mut min_v = 0.0_f64;
        let mut max_v = f64::MIN;
        for dp in data {
            if dp.value < min_v { min_v = dp.value; }
            if dp.value > max_v { max_v = dp.value; }
        }
        (min_v, (max_v * 1.15).max(1.0))
    });
    let fill_alpha = if ctx.style().visuals.dark_mode { 58 } else { 44 };
    paint_area(painter, rect, data, bounds, color, fill_alpha, 1.8);
}

/// Filled area sparkline with optional Y-axis min/mid/max labels (RustWTM style).
pub fn labeled_area_chart(
    ui: &mut Ui,
    data: &[DataPoint],
    color: Color32,
    size: Vec2,
    y_bounds: Option<(f64, f64)>,
    [top_label, mid_label, bottom_label]: [&str; 3],
) {
    let ctx = ui.ctx().clone();
    let label_w = 40.0_f32;
    let chart_w = (size.x - label_w - 6.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (lrect, _) = ui.allocate_exact_size(Vec2::new(label_w, size.y), egui::Sense::hover());
        let painter = ui.painter();
        let text_col = theme::text_secondary(&ctx);
        let font = egui::FontId::proportional(theme::TYPE_META);

        let top_g = painter.layout_no_wrap(top_label.to_string(), font.clone(), text_col);
        painter.galley(Pos2::new(lrect.right() - top_g.size().x, lrect.top()), top_g, text_col);

        let mid_g = painter.layout_no_wrap(mid_label.to_string(), font.clone(), text_col);
        painter.galley(
            Pos2::new(lrect.right() - mid_g.size().x, lrect.center().y - mid_g.size().y / 2.0),
            mid_g,
            text_col,
        );

        let bot_g = painter.layout_no_wrap(bottom_label.to_string(), font, text_col);
        painter.galley(Pos2::new(lrect.right() - bot_g.size().x, lrect.bottom() - bot_g.size().y), bot_g, text_col);

        area_sparkline(ui, data, color, Vec2::new(chart_w, size.y), y_bounds, true);
    });
}

/// Dual-series line chart merging RX and TX on the same plot with distinct colors.
pub fn dual_line_chart(
    ui: &mut Ui,
    series_a: &[DataPoint],
    color_a: Color32,
    series_b: &[DataPoint],
    color_b: Color32,
    size: Vec2,
    [top_label, mid_label, bottom_label]: [&str; 3],
) {
    let ctx = ui.ctx().clone();
    let label_w = 54.0_f32;
    let chart_w = (size.x - label_w - 6.0).max(40.0);

    let max_val = series_a
        .iter()
        .chain(series_b.iter())
        .map(|d| d.value)
        .fold(0.0_f64, f64::max)
        * 1.15;
    let max_val = max_val.max(1024.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (lrect, _) = ui.allocate_exact_size(Vec2::new(label_w, size.y), egui::Sense::hover());
        let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, size.y), egui::Sense::hover());
        let painter = ui.painter();
        let text_col = theme::text_secondary(&ctx);
        let font = egui::FontId::proportional(theme::TYPE_META);

        let top_g = painter.layout_no_wrap(top_label.to_string(), font.clone(), text_col);
        painter.galley(Pos2::new(lrect.right() - top_g.size().x, lrect.top()), top_g, text_col);

        let mid_g = painter.layout_no_wrap(mid_label.to_string(), font.clone(), text_col);
        painter.galley(
            Pos2::new(lrect.right() - mid_g.size().x, lrect.center().y - mid_g.size().y / 2.0),
            mid_g,
            text_col,
        );

        let bot_g = painter.layout_no_wrap(bottom_label.to_string(), font, text_col);
        painter.galley(Pos2::new(lrect.right() - bot_g.size().x, lrect.bottom() - bot_g.size().y), bot_g, text_col);

        if !ui.is_rect_visible(rect) {
            return;
        }
        painter.rect_filled(rect, CornerRadius::same(4), theme::track_color(&ctx));

        let grid_col = if ctx.style().visuals.dark_mode {
            Color32::from_rgba_unmultiplied(255, 255, 255, 18)
        } else {
            Color32::from_rgba_unmultiplied(15, 23, 42, 16)
        };
        let gs = Stroke::new(0.8_f32, grid_col);
        for pct in [25.0_f32, 50.0, 75.0] {
            let y = rect.bottom() - (pct / 100.0) * rect.height();
            painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], gs);
        }
        for i in 1..6 {
            let x = rect.left() + (i as f32 / 6.0) * rect.width();
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], gs);
        }

        paint_area(painter, rect, series_a, (0.0, max_val), color_a, 34, 1.8);
        paint_area(painter, rect, series_b, (0.0, max_val), color_b, 26, 1.8);
    });
}

/// Compact nested tonal sub-card (always enforces vertical layout and explicit width).
pub fn sub_card<R>(
    ui: &mut Ui,
    ctx: &egui::Context,
    width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    Frame::NONE
        .fill(theme::track_color(ctx))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width((width - 20.0).max(40.0));
            ui.vertical(add_contents).inner
        })
        .inner
}

/// Compact flat tile card with tighter padding & square radius (PhoneBox + RustWTM aesthetic).
pub fn bento_card<R>(ui: &mut Ui, ctx: &egui::Context, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let target_w = ui.available_width();
    Frame::NONE
        .fill(theme::surface(ctx))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width((target_w - 24.0).max(40.0));
            ui.vertical(add_contents).inner
        })
        .inner
}

/// Draw a compact filled area sparkline directly inside a given rect (used in sidebar nav).
pub fn paint_mini_area_in_rect(
    painter: &egui::Painter,
    rect: egui::Rect,
    buf: &RingBuffer<DataPoint>,
    color: Color32,
    track: Color32,
    y_bounds: Option<(f64, f64)>,
) {
    painter.rect_filled(rect, CornerRadius::same(4), track);
    let data = buf.window(36.0);
    let bounds = y_bounds.unwrap_or_else(|| (0.0, data.iter().map(|d| d.value).fold(1.0_f64, f64::max) * 1.15));
    paint_area(painter, rect, &data, bounds, color, 48, 1.3);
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
