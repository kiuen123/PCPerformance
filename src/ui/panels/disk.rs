use eframe::egui::{self, RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, trim_name};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, DataPoint, DiskInfo, NetworkUnit};

fn disk_tile(ui: &mut Ui, disk: &DiskInfo, history: &[DataPoint], width: f32, unit: NetworkUnit) {
    let ctx = ui.ctx().clone();
    let card_inner_w = (width - 20.0).max(80.0);
    let bottom_stacked = card_inner_w < 360.0;
    let max_title_chars = ((card_inner_w - 50.0) / 7.2).floor().max(12.0) as usize;

    let used = disk.total_bytes.saturating_sub(disk.available_bytes);
    let cap_pct = if disk.total_bytes > 0 {
        (used as f64 / disk.total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let (active_text, active_col) = match disk.active_time_pct {
        Some(pct) => (format!("{:.0}%", pct), theme::color_for_percent(pct)),
        None => ("N/A".to_string(), theme::text_secondary(&ctx)),
    };
    let raw_title = match &disk.drive_letter {
        Some(letter) if !disk.name.is_empty() && disk.name != disk.mount_point => {
            format!("{} {} ({})", letter, disk.name, disk.disk_type)
        }
        Some(letter) => format!("{} ({})", letter, disk.disk_type),
        None => format!("{} ({})", disk.name, disk.disk_type),
    };
    let title = trim_name(&raw_title, max_title_chars);

    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            let cap_col = theme::color_for_percent(cap_pct);
            components::sub_card(ui, &ctx, width, |ui| {
                components::split_row(
                    ui,
                    |ui| {
                        ui.label(components::body(&ctx, title).strong());
                    },
                    |ui| {
                        ui.label(
                            RichText::new(active_text)
                                .color(active_col)
                                .size(theme::TYPE_BODY)
                                .strong(),
                        );
                    },
                );
                ui.add_space(4.0);
                components::percent_chart(ui, history, theme::COLOR_ACCENT_SOFT, 54.0);
                ui.add_space(6.0);
                components::flat_bar(ui, &ctx, cap_pct, cap_col, 3.0);
                ui.add_space(4.0);
                let cap_bytes_text = format!(
                    "{} / {}",
                    format_bytes(used),
                    format_bytes(disk.total_bytes),
                );
                let cap_pct_text = format!("({:.0}%)", cap_pct);
                let rw_text = format!(
                    "R {} | W {}",
                    format_throughput(disk.read_bytes_per_sec, unit),
                    format_throughput(disk.write_bytes_per_sec, unit)
                );
                if bottom_stacked {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(cap_bytes_text).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                        ui.label(RichText::new(cap_pct_text).color(cap_col).size(theme::TYPE_META).strong());
                    });
                    ui.label(components::meta(&ctx, rw_text));
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(cap_bytes_text).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                        ui.label(RichText::new(cap_pct_text).color(cap_col).size(theme::TYPE_META).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(components::meta(&ctx, rw_text));
                        });
                    });
                }
            });
        },
    );
}

pub struct DiskPanel {
    lang: AppLanguage,
    net_unit: NetworkUnit,
    disks: Vec<DiskInfo>,
    disk_hists: Vec<Vec<DataPoint>>,
}

impl DiskPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        let disk_hists: Vec<Vec<DataPoint>> = store
            .disks
            .iter()
            .map(|d| {
                store
                    .disk_history
                    .get(&d.mount_point)
                    .map(|b| b.window(store.dashboard_window as f64))
                    .unwrap_or_default()
            })
            .collect();
        Self {
            lang: store.language,
            net_unit: store.network_unit,
            disks: store.disks.clone(),
            disk_hists,
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        let d_gap = 10.0_f32;
        components::bento_card(ui, &ctx, |ui| {
            components::split_row(
                ui,
                |ui| {
                    ui.label(components::title(&ctx, tr(self.lang, "disk")));
                },
                |ui| {
                    ui.label(components::meta(
                        &ctx,
                        format!("{} {}", self.disks.len(), if is_en { "drives" } else { "ổ đĩa" }),
                    ));
                },
            );
            ui.add_space(8.0);

            if self.disks.is_empty() {
                ui.label(components::meta(
                    &ctx,
                    if is_en { "No disks detected" } else { "Không có ổ đĩa" },
                ));
            } else {
                let inner_w = ui.available_width();
                let d_cols = if inner_w >= 440.0 { 2 } else { 1 };
                let d_w = components::column_width(inner_w, d_gap, d_cols);
                let row_chunks: Vec<Vec<usize>> = (0..self.disks.len())
                    .collect::<Vec<_>>()
                    .chunks(d_cols)
                    .map(|c| c.to_vec())
                    .collect();

                for (r_idx, row_indices) in row_chunks.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = d_gap;
                        for &di in row_indices {
                            disk_tile(ui, &self.disks[di], &self.disk_hists[di], d_w, self.net_unit);
                        }
                    });
                    if r_idx + 1 < row_chunks.len() {
                        ui.add_space(d_gap);
                    }
                }
                ui.add_space(6.0);
            }
            ui.label(components::meta(
                &ctx,
                if is_en {
                    "Each drive shows live active time (%) chart and current storage capacity"
                } else {
                    "Mỗi ổ đĩa hiển thị biểu đồ active time (%) và dung lượng đang sử dụng"
                },
            ));
        });
    }
}
