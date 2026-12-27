use eframe::egui::{self, Color32, CornerRadius, Frame, Pos2, RichText, Shape, Stroke, Ui, Vec2};
use egui_plot::{Line, Plot, PlotPoints};

use crate::buffer::RingBuffer;
use crate::ui::theme;
use crate::utils::DataPoint;

/// Flat borderless tonal surface card (always enforces vertical layout and full width).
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

/// Filled area sparkline inspired by Windows 11 Task Manager / Argus.
pub fn area_sparkline(
    ui: &mut Ui,
    data: &[&DataPoint],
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

    let (min_val, max_val, val_range) = if let Some((min, max)) = y_bounds {
        (min, max, if max > min { max - min } else { 1.0 })
    } else {
        let mut min_v = 0.0_f64;
        let mut max_v = f64::MIN;
        for dp in data {
            if dp.value < min_v { min_v = dp.value; }
            if dp.value > max_v { max_v = dp.value; }
        }
        let max_v = (max_v * 1.15).max(1.0);
        (min_v, max_v, max_v - min_v)
    };

    let len = data.len();
    let pts: Vec<Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, dp)| {
            let v = if dp.value.is_finite() { dp.value } else { min_val };
            let x = rect.left() + (i as f32 / (len - 1) as f32) * rect.width();
            let norm = ((v.clamp(min_val, max_val) - min_val) / val_range) as f32;
            let y = rect.bottom() - norm * rect.height();
            Pos2::new(x, y)
        })
        .collect();

    // Clip strictly inside the chart rect so miter joins or AA feathers never bleed outside
    let chart_painter = painter.with_clip_rect(rect);

    // Subtle translucent area fill under curve (skip zero-area quads to avoid degenerate AA spikes)
    let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if ctx.style().visuals.dark_mode { 58 } else { 44 });
    let bottom = rect.bottom();
    for pair in pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        if (bottom - p0.y) >= 0.5 || (bottom - p1.y) >= 0.5 {
            chart_painter.add(Shape::convex_polygon(
                vec![p0, p1, Pos2::new(p1.x, bottom), Pos2::new(p0.x, bottom)],
                fill_col,
                Stroke::NONE,
            ));
        }
    }

    // Crisp top curve (individual segments avoid extreme miter spikes on sharp peaks)
    let stroke = Stroke::new(1.8_f32, color);
    for pair in pts.windows(2) {
        chart_painter.line_segment([pair[0], pair[1]], stroke);
    }
}

/// Filled area sparkline with optional Y-axis min/mid/max labels (RustWTM style).
pub fn labeled_area_chart(
    ui: &mut Ui,
    data: &[&DataPoint],
    color: Color32,
    size: Vec2,
    y_bounds: Option<(f64, f64)>,
    top_label: &str,
    mid_label: &str,
    bottom_label: &str,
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
    series_a: &[&DataPoint],
    color_a: Color32,
    series_b: &[&DataPoint],
    color_b: Color32,
    size: Vec2,
    top_label: &str,
    mid_label: &str,
    bottom_label: &str,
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

        let chart_painter = painter.with_clip_rect(rect);
        let draw_series = |data: &[&DataPoint], col: Color32, fill_alpha: u8| {
            if data.len() < 2 {
                return;
            }
            let len = data.len();
            let pts: Vec<Pos2> = data
                .iter()
                .enumerate()
                .map(|(i, dp)| {
                    let v = if dp.value.is_finite() { dp.value } else { 0.0 };
                    let x = rect.left() + (i as f32 / (len - 1) as f32) * rect.width();
                    let norm = (v.clamp(0.0, max_val) / max_val) as f32;
                    Pos2::new(x, rect.bottom() - norm * rect.height())
                })
                .collect();
            let fill_col = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), fill_alpha);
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
            let stroke = Stroke::new(1.8_f32, col);
            for pair in pts.windows(2) {
                chart_painter.line_segment([pair[0], pair[1]], stroke);
            }
        };

        draw_series(series_a, color_a, 34);
        draw_series(series_b, color_b, 26);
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
    let data = buf.to_vec();
    let start = data.len().saturating_sub(36);
    let slice = &data[start..];
    if slice.len() < 2 {
        return;
    }

    let (min_val, max_val, range) = if let Some((lo, hi)) = y_bounds {
        (lo, hi, (hi - lo).max(1.0))
    } else {
        let max_v = slice.iter().map(|d| d.value).fold(1.0_f64, f64::max) * 1.15;
        (0.0, max_v, max_v)
    };

    let len = slice.len();
    let pts: Vec<Pos2> = slice
        .iter()
        .enumerate()
        .map(|(i, dp)| {
            let v = if dp.value.is_finite() { dp.value } else { min_val };
            let x = rect.left() + (i as f32 / (len - 1) as f32) * rect.width();
            let norm = ((v.clamp(min_val, max_val) - min_val) / range) as f32;
            Pos2::new(x, rect.bottom() - norm * rect.height())
        })
        .collect();

    let chart_painter = painter.with_clip_rect(rect);
    let fill_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 48);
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
    let stroke = Stroke::new(1.3_f32, color);
    for pair in pts.windows(2) {
        chart_painter.line_segment([pair[0], pair[1]], stroke);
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

/// Minimal radial arc gauge (full 360-degree track starting at 12 o'clock).
#[allow(dead_code)]
pub fn ring_gauge(ui: &mut Ui, percent: f64, color: Color32, diameter: f32, center_text: &str) {
    let ctx = ui.ctx().clone();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let center = rect.center();
    let stroke_w = (diameter * 0.11).clamp(4.5, 9.0);
    let radius = (diameter - stroke_w) * 0.44;
    let track = if ctx.style().visuals.dark_mode {
        Color32::from_rgb(52, 56, 65)
    } else {
        Color32::from_rgb(224, 228, 235)
    };

    let segments = 56;
    let start_angle = -std::f32::consts::FRAC_PI_2; // 12 o'clock
    let sweep = std::f32::consts::TAU;

    let arc_pts = |frac: f32| -> Vec<Pos2> {
        let count = ((segments as f32 * frac).ceil() as usize).max(2);
        (0..=count)
            .map(|i| {
                let a = start_angle + sweep * frac * (i as f32 / count as f32);
                Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin())
            })
            .collect()
    };

    // Full closed track ring
    painter.add(Shape::closed_line(arc_pts(1.0), Stroke::new(stroke_w, track)));
    // Value arc
    let frac = (percent / 100.0).clamp(0.0, 1.0) as f32;
    if frac > 0.01 {
        painter.add(Shape::line(arc_pts(frac), Stroke::new(stroke_w, color)));
    }

    // Center bold value (only if non-empty)
    if !center_text.is_empty() {
        let galley = painter.layout_no_wrap(
            center_text.to_string(),
            egui::FontId::proportional(theme::TYPE_TITLE),
            theme::text_primary(&ctx),
        );
        painter.galley(
            Pos2::new(center.x - galley.size().x / 2.0, center.y - galley.size().y / 2.0),
            galley,
            theme::text_primary(&ctx),
        );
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

/// Real-time filled area chart using egui_plot (kept for optional detail views).
#[allow(dead_code)]
pub fn metric_chart(
    ui: &mut Ui,
    id: &str,
    data: &RingBuffer<DataPoint>,
    color: Color32,
    y_range: (f64, f64),
    height: f32,
) {
    let points: PlotPoints = data.iter_ordered().map(|dp| [dp.time, dp.value]).collect();
    let line = Line::new(points)
        .color(color)
        .width(2.0_f32)
        .fill(y_range.0 as f32);

    let mut plot = Plot::new(id)
        .height(height)
        .show_axes([false, true])
        .show_grid([true, true])
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false);

    if let Some(last) = data.last() {
        let x_max = last.time;
        let x_min = (x_max - 300.0).max(0.0);
        plot = plot.include_x(x_min).include_x(x_max);
    }

    plot = plot.include_y(y_range.0).include_y(y_range.1);
    plot.show(ui, |plot_ui| {
        plot_ui.line(line);
    });
}

/// Real-time multi-line filled area chart widget.
#[allow(dead_code)]
pub fn multi_line_chart(
    ui: &mut Ui,
    id: &str,
    lines: &[(&str, &RingBuffer<DataPoint>, Color32)],
    y_range: (f64, f64),
    height: f32,
) {
    let mut plot = Plot::new(id)
        .height(height)
        .show_axes([false, true])
        .show_grid([true, true])
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false);

    let mut max_time = 0.0;
    for (_, buf, _) in lines {
        if let Some(last) = buf.last() {
            if last.time > max_time {
                max_time = last.time;
            }
        }
    }
    if max_time > 0.0 {
        let x_min = (max_time - 300.0).max(0.0);
        plot = plot.include_x(x_min).include_x(max_time);
    }

    plot = plot.include_y(y_range.0).include_y(y_range.1);
    plot.show(ui, |plot_ui| {
        for (label, buf, color) in lines {
            let points: PlotPoints = buf.iter_ordered().map(|dp| [dp.time, dp.value]).collect();
            let line = Line::new(points)
                .color(*color)
                .width(2.0_f32)
                .fill(y_range.0 as f32)
                .name(label);
            plot_ui.line(line);
        }
    });
}
