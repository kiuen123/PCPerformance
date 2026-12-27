use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::format_bytes;

/// Windows 11 Task Manager style Memory Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (ram_pct, ram_used, ram_total, swap_used, ram_buf, lang) = {
        let r = store.read();
        (
            r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.system_info.ram_total_bytes,
            r.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.ram_percent.clone(),
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                widgets::hero_header(
                    ui,
                    &ctx,
                    tr(lang, "memory"),
                    &format!("{} / {}", format_bytes(ram_used), format_bytes(ram_total)),
                    &format!("{:.1}%", ram_pct),
                );
                ui.add_space(12.0);

                widgets::card(ui, &ctx, |ui| {
                    let data = ram_buf.to_vec();
                    let start = data.len().saturating_sub(120);
                    widgets::area_sparkline(ui, &data[start..], theme::COLOR_ACCENT_VIOLET, Vec2::new(ui.available_width(), 220.0), Some((0.0, 100.0)), true);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(if is_en { "Memory usage over recent 120 seconds (0 to 100%)" } else { "Mức dùng RAM trong 120 giây gần nhất (0 đến 100%)" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                });

                ui.add_space(12.0);

                widgets::card(ui, &ctx, |ui| {
                    let cols = if ui.available_width() >= 560.0 { 4 } else { 2 };
                    let w = (ui.available_width() - 12.0 * (cols - 1) as f32) / cols as f32;
                    let stats = [
                        (tr(lang, "used_memory"), format_bytes(ram_used), if is_en { "Currently active" } else { "Đang sử dụng" }),
                        (tr(lang, "available_memory"), format_bytes(ram_total.saturating_sub(ram_used)), if is_en { "Free and standby" } else { "Còn khả dụng" }),
                        (tr(lang, "used_swap"), format_bytes(swap_used), if is_en { "Paged virtual memory" } else { "Bộ nhớ ảo" }),
                        (tr(lang, "total_installed_ram"), format_bytes(ram_total), if is_en { "Physical capacity" } else { "Tổng RAM vật lý" }),
                    ];
                    for chunk in stats.chunks(cols) {
                        ui.horizontal(|ui| {
                            for (i, (lbl, val, cap)) in chunk.iter().enumerate() {
                                ui.allocate_ui(Vec2::new(w, 54.0), |ui| {
                                    widgets::stat_cell(ui, &ctx, lbl, val, cap);
                                });
                                if i < chunk.len() - 1 {
                                    ui.add_space(12.0);
                                }
                            }
                        });
                    }
                });

                ui.add_space(12.0);

                widgets::card(ui, &ctx, |ui| {
                    widgets::usage_bar(ui, tr(lang, "ram_allocation"), ram_used, ram_total, theme::COLOR_ACCENT_VIOLET);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if is_en { "Share of physical RAM allocated to system and apps" } else { "Tỷ lệ RAM vật lý đã cấp phát cho hệ thống và ứng dụng" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                });
            });
        });
}
