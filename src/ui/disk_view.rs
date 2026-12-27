use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_bytes, format_throughput, NetworkUnit};

/// Windows 11 Task Manager style Disk Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (disks, disk_buf, read_buf, write_buf, read_bps, write_bps, disk_temp, lang) = {
        let r = store.read();
        (
            r.disks.clone(),
            r.disk_percent.clone(),
            r.disk_read_bps.clone(),
            r.disk_write_bps.clone(),
            r.disk_read_bps.last().map(|d| d.value).unwrap_or(0.0),
            r.disk_write_bps.last().map(|d| d.value).unwrap_or(0.0),
            r.disk_temp,
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    if disks.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No disks detected.").color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
        });
        return;
    }

    let active_pct = disk_buf.last().map(|d| d.value).unwrap_or(0.0);
    let total_bytes: u64 = disks.iter().filter(|d| !d.is_removable).map(|d| d.total_bytes).sum();
    let free_bytes: u64 = disks.iter().filter(|d| !d.is_removable).map(|d| d.available_bytes).sum();
    let used_bytes = total_bytes.saturating_sub(free_bytes);

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                widgets::hero_header(
                    ui,
                    &ctx,
                    tr(lang, "disk"),
                    &format!("{} {} / {}", tr(lang, "total_capacity"), format_bytes(used_bytes), format_bytes(total_bytes)),
                    &format!("{:.1}%", active_pct),
                );
                ui.add_space(12.0);

                // Active time hero area chart
                widgets::card(ui, &ctx, |ui| {
                    let d = disk_buf.to_vec();
                    let s = d.len().saturating_sub(120);
                    widgets::area_sparkline(ui, &d[s..], theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 170.0), Some((0.0, 100.0)), true);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(if is_en { "Active time over recent 120 seconds (0 to 100%)" } else { "Thời gian hoạt động trong 120 giây gần nhất (0 đến 100%)" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                    );
                });

                ui.add_space(12.0);

                // Read / Write sparklines side-by-side + stats
                let spacing = 12.0;
                let half_w = (ui.available_width() - spacing) / 2.0;
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(half_w, 130.0), |ui| {
                        widgets::card(ui, &ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tr(lang, "read_speed")).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_throughput(read_bps, NetworkUnit::Auto)).color(theme::COLOR_ACCENT_SOFT).size(theme::TYPE_TITLE).strong());
                                });
                            });
                            let rd = read_buf.to_vec();
                            widgets::area_sparkline(ui, &rd[rd.len().saturating_sub(60)..], theme::COLOR_ACCENT_SOFT, Vec2::new(ui.available_width(), 64.0), None, false);
                        });
                    });
                    ui.add_space(spacing);
                    ui.allocate_ui(Vec2::new(half_w, 130.0), |ui| {
                        widgets::card(ui, &ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tr(lang, "write_speed")).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_throughput(write_bps, NetworkUnit::Auto)).color(theme::COLOR_ACCENT).size(theme::TYPE_TITLE).strong());
                                });
                            });
                            let wd = write_buf.to_vec();
                            widgets::area_sparkline(ui, &wd[wd.len().saturating_sub(60)..], theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 64.0), None, false);
                        });
                    });
                });

                ui.add_space(12.0);

                // Per-drive cards
                let cols = ((ui.available_width() + spacing) / (260.0 + spacing)).floor().clamp(1.0, 3.0) as usize;
                let col_w = (ui.available_width() - spacing * (cols - 1) as f32) / cols as f32;
                for (ci, chunk) in disks.chunks(cols).enumerate() {
                    ui.horizontal(|ui| {
                        for (j, disk) in chunk.iter().enumerate() {
                            let used = disk.total_bytes.saturating_sub(disk.available_bytes);
                            let pct = if disk.total_bytes > 0 { (used as f64 / disk.total_bytes as f64) * 100.0 } else { 0.0 };
                            let letter = disk.drive_letter.as_deref().unwrap_or(&disk.mount_point);
                            ui.allocate_ui(Vec2::new(col_w, 128.0), |ui| {
                                widgets::card(ui, &ctx, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(format!("Disk {} ({})", ci * cols + j, letter)).color(theme::text_primary(&ctx)).size(theme::TYPE_TITLE).strong());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(RichText::new(if disk.is_removable { "Removable" } else { disk.disk_type.as_str() }).color(theme::COLOR_ACCENT).size(theme::TYPE_META).strong());
                                        });
                                    });
                                    ui.add_space(6.0);
                                    widgets::usage_bar(ui, tr(lang, "disk_capacity"), used, disk.total_bytes, theme::color_for_percent(pct));
                                    ui.add_space(4.0);
                                    let smart_txt = disk_temp.map(|t| format!(" | SMART {:.0} °C", t)).unwrap_or_default();
                                    ui.label(
                                        RichText::new(format!(
                                            "{} {} | {} {}{}",
                                            tr(lang, "used"),
                                            format_bytes(used),
                                            tr(lang, "free"),
                                            format_bytes(disk.available_bytes),
                                            smart_txt
                                        ))
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META),
                                    );
                                });
                            });
                            if j < chunk.len() - 1 {
                                ui.add_space(spacing);
                            }
                        }
                    });
                    ui.add_space(spacing);
                }
            });
        });
}
