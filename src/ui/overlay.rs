use std::sync::Arc;
use eframe::egui::{self, Color32, Context, CornerRadius, Frame, Margin, RichText, ViewportBuilder, ViewportCommand};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, AppTheme, MetricStore};
use crate::ui::theme;
use crate::utils::{format_temperature, format_throughput};

/// Small always-on-top window with the most important readings.
pub fn show(ctx: &Context, store: &Arc<RwLock<MetricStore>>) {
    let store_cb = Arc::clone(store);
    let builder = ViewportBuilder::default()
        .with_title("PC Performance Overlay")
        .with_inner_size([210.0, 110.0])
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_transparent(true)
        .with_resizable(false);

    ctx.show_viewport_deferred(crate::ui::overlay_id(), builder, move |ctx, _class| {
        let snap = {
            let r = store_cb.read();
            if !r.settings.overlay {
                None
            } else {
                Some((
                    r.language,
                    r.theme == AppTheme::Dark,
                    r.network_unit,
                    r.cpu_total.last().map(|p| p.value),
                    r.cpu_temp.last().map(|p| p.value),
                    r.gpu_usage.first().and_then(|b| b.last()).map(|p| p.value),
                    r.gpu_temp.first().and_then(|b| b.last()).map(|p| p.value),
                    r.ram_percent.last().map(|p| p.value),
                    r.net_rx.last().map(|p| p.value),
                    r.net_tx.last().map(|p| p.value),
                ))
            }
        };

        let Some((lang, is_dark, net_unit, cpu_pct, cpu_temp, gpu_pct, gpu_temp, ram_pct, net_rx, net_tx)) = snap else {
            return;
        };

        let is_en = lang == AppLanguage::English;
        let bg_fill = if is_dark {
            Color32::from_rgba_unmultiplied(20, 21, 23, 218)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 228)
        };
        let ink_primary = if is_dark {
            theme::COLOR_TEXT_PRIMARY
        } else {
            Color32::from_rgb(28, 29, 31)
        };
        let ink_secondary = if is_dark {
            theme::COLOR_TEXT_SECONDARY
        } else {
            Color32::from_rgb(96, 102, 110)
        };

        let frame = Frame::NONE
            .fill(bg_fill)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8));

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            egui::Grid::new("overlay_metrics_grid")
                .num_columns(3)
                .spacing([12.0, 2.0])
                .show(ui, |ui| {
                    // CPU
                    ui.label(RichText::new("CPU").color(ink_secondary).size(theme::TYPE_BODY).strong());
                    match cpu_pct {
                        Some(v) => ui.label(RichText::new(format!("{:.0}%", v)).color(theme::color_for_percent(v)).size(theme::TYPE_BODY).strong()),
                        None => ui.label(RichText::new("N/A").color(ink_secondary).size(theme::TYPE_BODY)),
                    };
                    match cpu_temp {
                        Some(t) => ui.label(RichText::new(format_temperature(t)).color(theme::color_for_percent(t)).size(theme::TYPE_BODY)),
                        None => ui.label(RichText::new("N/A").color(ink_secondary).size(theme::TYPE_BODY)),
                    };
                    ui.end_row();

                    // GPU
                    ui.label(RichText::new("GPU").color(ink_secondary).size(theme::TYPE_BODY).strong());
                    match gpu_pct {
                        Some(v) => ui.label(RichText::new(format!("{:.0}%", v)).color(theme::color_for_percent(v)).size(theme::TYPE_BODY).strong()),
                        None => ui.label(RichText::new("N/A").color(ink_secondary).size(theme::TYPE_BODY)),
                    };
                    match gpu_temp {
                        Some(t) => ui.label(RichText::new(format_temperature(t)).color(theme::color_for_percent(t)).size(theme::TYPE_BODY)),
                        None => ui.label(RichText::new("N/A").color(ink_secondary).size(theme::TYPE_BODY)),
                    };
                    ui.end_row();

                    // RAM
                    ui.label(RichText::new("RAM").color(ink_secondary).size(theme::TYPE_BODY).strong());
                    match ram_pct {
                        Some(v) => ui.label(RichText::new(format!("{:.0}%", v)).color(theme::color_for_percent(v)).size(theme::TYPE_BODY).strong()),
                        None => ui.label(RichText::new("N/A").color(ink_secondary).size(theme::TYPE_BODY)),
                    };
                    ui.label(RichText::new("").size(theme::TYPE_BODY));
                    ui.end_row();
                });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let rx_text = match net_rx {
                    Some(v) => format!("↓ {}", format_throughput(v, net_unit)),
                    None => "↓ N/A".to_string(),
                };
                let tx_text = match net_tx {
                    Some(v) => format!("↑ {}", format_throughput(v, net_unit)),
                    None => "↑ N/A".to_string(),
                };
                let rx_col = if net_rx.is_some() { ink_primary } else { ink_secondary };
                let tx_col = if net_tx.is_some() { Color32::from_rgb(34, 197, 94) } else { ink_secondary };
                ui.label(RichText::new(rx_text).color(rx_col).size(theme::TYPE_META));
                ui.label(RichText::new(tx_text).color(tx_col).size(theme::TYPE_META));
            });

            ui.add_space(2.0);
            ui.label(
                RichText::new(if is_en {
                    "Drag to move | Right-click: Close"
                } else {
                    "Kéo di chuyển | Chuột phải: Đóng"
                })
                .color(ink_secondary)
                .size(theme::TYPE_META),
            );
        });

        let drag_resp = {
            let mut interacted = None;
            egui::Area::new(egui::Id::new("overlay_drag_layer"))
                .fixed_pos(egui::Pos2::ZERO)
                .order(egui::Order::Background)
                .show(ctx, |ui| {
                    interacted = Some(ui.interact(
                        ctx.screen_rect(),
                        egui::Id::new("overlay_drag"),
                        egui::Sense::click_and_drag(),
                    ));
                });
            interacted
        };

        if let Some(resp) = drag_resp {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            resp.context_menu(|ui| {
                if ui.button(if is_en { "Close" } else { "Đóng" }).clicked() {
                    store_cb.write().settings.overlay = false;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                    ui.close_menu();
                }
            });
        }
    });
}
