use std::sync::Arc;
use eframe::egui::{RichText, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, Rate};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, NetworkUnit};

/// Windows 11 Task Manager style Disk Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (disks, active_pct, disk_hist, read_hist, write_hist, read_bps, write_bps, lang) = {
        let r = store.read();
        (
            r.disks.clone(),
            r.disk_percent.last().map(|d| d.value),
            r.disk_percent.window(120.0),
            r.disk_read_bps.window(60.0),
            r.disk_write_bps.window(60.0),
            r.disk_read_bps.last().map(|d| d.value).unwrap_or(0.0),
            r.disk_write_bps.last().map(|d| d.value).unwrap_or(0.0),
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    if disks.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(components::body_muted(&ctx, if is_en { "No disks detected." } else { "Không phát hiện ổ đĩa." }));
        });
        return;
    }

    let total_bytes: u64 = disks.iter().filter(|d| !d.is_removable).map(|d| d.total_bytes).sum();
    let free_bytes: u64 = disks.iter().filter(|d| !d.is_removable).map(|d| d.available_bytes).sum();
    let used_bytes = total_bytes.saturating_sub(free_bytes);

    components::scroll_page(ui, |ui| {
        components::hero_header(
            ui,
            &ctx,
            tr(lang, "disk"),
            &format!("{} {} / {}", tr(lang, "total_capacity"), format_bytes(used_bytes), format_bytes(total_bytes)),
            &active_pct.map_or("N/A".to_string(), |v| format!("{:.1}%", v)),
        );
        ui.add_space(12.0);

        // Active time hero area chart
        components::hero_chart_card(
            ui,
            &disk_hist,
            theme::COLOR_ACCENT,
            170.0,
            if is_en { "Active time over recent 120 seconds (0 to 100%)" } else { "Thời gian hoạt động trong 120 giây gần nhất (0 đến 100%)" },
        );

        ui.add_space(12.0);

        // Read / Write sparklines side-by-side + stats
        components::rate_cards(
            ui,
            130.0,
            64.0,
            [
                Rate {
                    label: tr(lang, "read_speed"),
                    value: format_throughput(read_bps, NetworkUnit::Auto),
                    data: &read_hist,
                    color: theme::COLOR_ACCENT_SOFT,
                    caption: None,
                },
                Rate {
                    label: tr(lang, "write_speed"),
                    value: format_throughput(write_bps, NetworkUnit::Auto),
                    data: &write_hist,
                    color: theme::COLOR_ACCENT,
                    caption: None,
                },
            ],
        );

        ui.add_space(12.0);

        // Per-drive cards
        let spacing = 12.0;
        let cols = ((ui.available_width() + spacing) / (260.0 + spacing)).floor().clamp(1.0, 3.0) as usize;
        let col_w = (ui.available_width() - spacing * (cols - 1) as f32) / cols as f32;
        for (ci, chunk) in disks.chunks(cols).enumerate() {
            ui.horizontal(|ui| {
                for (j, disk) in chunk.iter().enumerate() {
                    let used = disk.total_bytes.saturating_sub(disk.available_bytes);
                    let pct = if disk.total_bytes > 0 { (used as f64 / disk.total_bytes as f64) * 100.0 } else { 0.0 };
                    let letter = disk.drive_letter.as_deref().unwrap_or(&disk.mount_point);
                    ui.allocate_ui(Vec2::new(col_w, 128.0), |ui| {
                        components::card(ui, &ctx, |ui| {
                            components::split_row(
                                ui,
                                |ui| {
                                    ui.label(components::title(&ctx, format!("{} {} ({})", tr(lang, "disk"), ci * cols + j, letter)));
                                },
                                |ui| {
                                    ui.label(RichText::new(if disk.is_removable { if is_en { "Removable" } else { "Tháo rời" } } else { disk.disk_type.as_str() }).color(theme::COLOR_ACCENT).size(theme::TYPE_META).strong());
                                },
                            );
                            ui.add_space(6.0);
                            components::usage_bar(ui, tr(lang, "disk_capacity"), used, disk.total_bytes, theme::color_for_percent(pct));
                            ui.add_space(4.0);
                            let smart_txt = disk.temperature_c.map(|t| format!(" | SMART {:.0} °C", t)).unwrap_or_default();
                            ui.label(components::meta(
                                &ctx,
                                format!(
                                    "{} {} | {} {}{}",
                                    tr(lang, "used"),
                                    format_bytes(used),
                                    tr(lang, "free"),
                                    format_bytes(disk.available_bytes),
                                    smart_txt
                                ),
                            ));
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
}
