use eframe::egui::{self, RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components;
use crate::ui::panels::trim_name;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, DataPoint, NetworkInterfaceInfo, NetworkUnit};

/// Per-interface dual RX/TX charts.
pub struct NetworkPanel {
    lang: AppLanguage,
    net_unit: NetworkUnit,
    active_ifaces: Vec<(NetworkInterfaceInfo, Vec<DataPoint>, Vec<DataPoint>)>,
}

impl NetworkPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        let mut active: Vec<_> = store
            .network_interfaces
            .iter()
            .filter(|i| i.total_rx_bytes > 0 || i.total_tx_bytes > 0)
            .collect();
        if active.is_empty() {
            active.extend(store.network_interfaces.first());
        }
        active.sort_by_key(|i| std::cmp::Reverse(i.total_rx_bytes + i.total_tx_bytes));
        let window = store.dashboard_window as f64;
        let active_ifaces: Vec<_> = active
            .into_iter()
            .map(|i| {
                let (rx, tx) = store
                    .net_if_history
                    .get(&i.name)
                    .map(|(rb, tb)| (rb.window(window), tb.window(window)))
                    .unwrap_or_default();
                (i.clone(), rx, tx)
            })
            .collect();
        Self {
            lang: store.language,
            net_unit: store.network_unit,
            active_ifaces,
        }
    }

    pub fn show(&self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;
        let mut open_details = false;

        components::bento_card(ui, &ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(self.lang, "network"))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_TITLE)
                        .strong(),
                );
                ui.add_space(12.0);
                ui.label(RichText::new(if is_en { "Download (RX)" } else { "Tải xuống (RX)" }).color(theme::COLOR_NET_RX).size(theme::TYPE_META).strong());
                ui.label(RichText::new("|").color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                ui.label(RichText::new(if is_en { "Upload (TX)" } else { "Tải lên (TX)" }).color(theme::COLOR_NET_TX).size(theme::TYPE_META).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(if is_en { "Details" } else { "Chi tiết" }).clicked() {
                        open_details = true;
                    }
                });
            });
            ui.add_space(8.0);

            if self.active_ifaces.is_empty() {
                ui.label(
                    RichText::new(if is_en { "No network adapters active" } else { "Chưa có đường mạng hoạt động" })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
            } else {
                let inner_w = ui.available_width();
                let n_cols = if self.active_ifaces.len() == 1 {
                    1
                } else if inner_w >= 640.0 {
                    2
                } else {
                    1
                };
                let n_gap = 10.0_f32;
                let n_w = (inner_w - n_gap * (n_cols - 1) as f32) / n_cols as f32;

                for chunk in self.active_ifaces.chunks(n_cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = n_gap;
                        for (iface, rx_s, tx_s) in chunk {
                            let max_v = rx_s
                                .iter()
                                .chain(tx_s.iter())
                                .map(|d| d.value)
                                .fold(0.0_f64, f64::max)
                                * 1.15;
                            let max_v = max_v.max(1024.0);

                            ui.allocate_ui(Vec2::new(n_w, 138.0), |ui| {
                                components::sub_card(ui, &ctx, n_w, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(trim_name(&iface.name, 30))
                                                .color(theme::text_primary(&ctx))
                                                .size(theme::TYPE_BODY)
                                                .strong(),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!("TX {}", format_throughput(iface.tx_bytes_per_sec, self.net_unit)))
                                                    .color(theme::COLOR_NET_TX)
                                                    .size(theme::TYPE_META)
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new(format!("RX {}", format_throughput(iface.rx_bytes_per_sec, self.net_unit)))
                                                    .color(theme::COLOR_NET_RX)
                                                    .size(theme::TYPE_META)
                                                    .strong(),
                                            );
                                        });
                                    });
                                    ui.add_space(4.0);
                                    components::dual_line_chart(
                                        ui,
                                        rx_s,
                                        theme::COLOR_NET_RX,
                                        tx_s,
                                        theme::COLOR_NET_TX,
                                        Vec2::new(ui.available_width(), 72.0),
                                        [
                                            &format_throughput(max_v, self.net_unit),
                                            &format_throughput(max_v / 2.0, self.net_unit),
                                            "0",
                                        ],
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "{total} RX {} | {total} TX {}",
                                            format_bytes(iface.total_rx_bytes),
                                            format_bytes(iface.total_tx_bytes),
                                            total = if is_en { "Total" } else { "Tổng" }
                                        ))
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META),
                                    );
                                });
                            });
                        }
                    });
                    ui.add_space(n_gap);
                }
            }
        });

        open_details
    }
}
