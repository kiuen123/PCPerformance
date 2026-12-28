use eframe::egui::{RichText, Ui, Vec2};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, trim_name};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, DataPoint, NetworkInterfaceInfo, NetworkUnit};

struct InterfaceSnapshot {
    info: NetworkInterfaceInfo,
    rx: Vec<DataPoint>,
    tx: Vec<DataPoint>,
}

fn interface_tile(
    ui: &mut Ui,
    iface: &NetworkInterfaceInfo,
    rx: &[DataPoint],
    tx: &[DataPoint],
    width: f32,
    unit: NetworkUnit,
    is_en: bool,
) {
    let ctx = ui.ctx().clone();
    let max_v = rx
        .iter()
        .chain(tx.iter())
        .map(|d| d.value)
        .fold(0.0_f64, f64::max)
        * 1.15;
    let max_v = max_v.max(1024.0);

    ui.allocate_ui(Vec2::new(width, 138.0), |ui| {
        components::sub_card(ui, &ctx, width, |ui| {
            components::split_row(
                ui,
                |ui| {
                    ui.label(components::body(&ctx, trim_name(&iface.name, 30)).strong());
                },
                |ui| {
                    ui.label(
                        RichText::new(format!("TX {}", format_throughput(iface.tx_bytes_per_sec, unit)))
                            .color(theme::COLOR_NET_TX)
                            .size(theme::TYPE_META)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!("RX {}", format_throughput(iface.rx_bytes_per_sec, unit)))
                            .color(theme::COLOR_NET_RX)
                            .size(theme::TYPE_META)
                            .strong(),
                    );
                },
            );
            ui.add_space(4.0);
            components::dual_line_chart(
                ui,
                rx,
                theme::COLOR_NET_RX,
                tx,
                theme::COLOR_NET_TX,
                Vec2::new(ui.available_width(), 72.0),
                [
                    &format_throughput(max_v, unit),
                    &format_throughput(max_v / 2.0, unit),
                    "0",
                ],
            );
            ui.add_space(4.0);
            ui.label(components::meta(
                &ctx,
                format!(
                    "{total} RX {} | {total} TX {}",
                    format_bytes(iface.total_rx_bytes),
                    format_bytes(iface.total_tx_bytes),
                    total = if is_en { "Total" } else { "Tổng" }
                ),
            ));
        });
    });
}

/// Per-interface dual RX/TX charts.
pub struct NetworkPanel {
    lang: AppLanguage,
    net_unit: NetworkUnit,
    active_ifaces: Vec<InterfaceSnapshot>,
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
        let active_ifaces = active
            .into_iter()
            .map(|i| {
                let (rx, tx) = store
                    .net_if_history
                    .get(&i.name)
                    .map(|(rb, tb)| (rb.window(window), tb.window(window)))
                    .unwrap_or_default();
                InterfaceSnapshot { info: i.clone(), rx, tx }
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
            components::split_row(
                ui,
                |ui| {
                    ui.label(components::title(&ctx, tr(self.lang, "network")));
                    ui.add_space(12.0);
                    ui.label(RichText::new(if is_en { "Download (RX)" } else { "Tải xuống (RX)" }).color(theme::COLOR_NET_RX).size(theme::TYPE_META).strong());
                    ui.label(components::meta(&ctx, "|"));
                    ui.label(RichText::new(if is_en { "Upload (TX)" } else { "Tải lên (TX)" }).color(theme::COLOR_NET_TX).size(theme::TYPE_META).strong());
                },
                |ui| {
                    if ui.button(if is_en { "Details" } else { "Chi tiết" }).clicked() {
                        open_details = true;
                    }
                },
            );
            ui.add_space(8.0);

            if self.active_ifaces.is_empty() {
                ui.label(components::meta(
                    &ctx,
                    if is_en { "No network adapters active" } else { "Chưa có đường mạng hoạt động" },
                ));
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
                let n_w = components::column_width(inner_w, n_gap, n_cols);

                for chunk in self.active_ifaces.chunks(n_cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = n_gap;
                        for entry in chunk {
                            interface_tile(ui, &entry.info, &entry.rx, &entry.tx, n_w, self.net_unit, is_en);
                        }
                    });
                    ui.add_space(n_gap);
                }
            }
        });

        open_details
    }
}
