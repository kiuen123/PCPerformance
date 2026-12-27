use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_bytes, format_throughput};

/// Windows 11 Task Manager style Network Performance view with dual area sparklines & port lookup.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, port_filter: &mut String) {
    let (rx_rate, tx_rate, rx_buf, tx_buf, interfaces, ports, net_unit, lang) = {
        let r = store.read();
        (
            r.net_rx.last().map(|d| d.value).unwrap_or(0.0),
            r.net_tx.last().map(|d| d.value).unwrap_or(0.0),
            r.net_rx.clone(),
            r.net_tx.clone(),
            r.network_interfaces.clone(),
            r.ports.clone(),
            r.network_unit,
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
                    tr(lang, "network"),
                    &format!("↓ {}   ↑ {}", format_throughput(rx_rate, net_unit), format_throughput(tx_rate, net_unit)),
                    &format_throughput(rx_rate + tx_rate, net_unit),
                );
                ui.add_space(12.0);

                // Side-by-side Download / Upload filled area charts
                let spacing = 12.0;
                let half_w = (ui.available_width() - spacing) / 2.0;
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(half_w, 160.0), |ui| {
                        widgets::card(ui, &ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tr(lang, "rx_rate")).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_throughput(rx_rate, net_unit)).color(theme::COLOR_ACCENT_SOFT).size(theme::TYPE_TITLE).strong());
                                });
                            });
                            let d = rx_buf.to_vec();
                            widgets::area_sparkline(ui, &d[d.len().saturating_sub(90)..], theme::COLOR_ACCENT_SOFT, Vec2::new(ui.available_width(), 94.0), None, false);
                            ui.label(RichText::new(if is_en { "Incoming rate (90s)" } else { "Tốc độ tải xuống (90 giây)" }).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                        });
                    });
                    ui.add_space(spacing);
                    ui.allocate_ui(Vec2::new(half_w, 160.0), |ui| {
                        widgets::card(ui, &ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tr(lang, "tx_rate")).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_throughput(tx_rate, net_unit)).color(theme::COLOR_ACCENT).size(theme::TYPE_TITLE).strong());
                                });
                            });
                            let d = tx_buf.to_vec();
                            widgets::area_sparkline(ui, &d[d.len().saturating_sub(90)..], theme::COLOR_ACCENT, Vec2::new(ui.available_width(), 94.0), None, false);
                            ui.label(RichText::new(if is_en { "Outgoing rate (90s)" } else { "Tốc độ tải lên (90 giây)" }).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                        });
                    });
                });

                ui.add_space(12.0);

                // Adapters
                widgets::card(ui, &ctx, |ui| {
                    ui.label(RichText::new(tr(lang, "net_adapters")).color(theme::text_primary(&ctx)).size(theme::TYPE_TITLE).strong());
                    ui.label(RichText::new(if is_en { "Interfaces with observed traffic" } else { "Các giao diện có lưu lượng hoạt động" }).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                    ui.add_space(8.0);
                    for iface in interfaces.iter().filter(|i| i.total_rx_bytes > 0 || i.total_tx_bytes > 0) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&iface.name).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("↓ {}   ↑ {}", format_throughput(iface.rx_bytes_per_sec, net_unit), format_throughput(iface.tx_bytes_per_sec, net_unit)))
                                        .color(theme::text_primary(&ctx))
                                        .size(theme::TYPE_BODY),
                                );
                            });
                        });
                        ui.label(
                            RichText::new(format!("{}: {}   {}: {}", tr(lang, "total_received"), format_bytes(iface.total_rx_bytes), tr(lang, "total_sent"), format_bytes(iface.total_tx_bytes)))
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                        );
                        ui.add_space(6.0);
                    }
                });

                ui.add_space(12.0);

                // Active Ports lookup
                widgets::card(ui, &ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr(lang, "ports_title")).color(theme::text_primary(&ctx)).size(theme::TYPE_TITLE).strong());
                        ui.add_space(12.0);
                        ui.add(egui::TextEdit::singleline(port_filter).desired_width(220.0).hint_text(tr(lang, "port_filter_hint")));
                    });
                    ui.label(RichText::new(if is_en { "Mapped from active netstat entries" } else { "Ánh xạ từ các kết nối đang hoạt động" }).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                    ui.add_space(8.0);

                    let q = port_filter.to_lowercase();
                    let filtered_ports: Vec<_> = ports
                        .iter()
                        .filter(|p| {
                            q.is_empty()
                                || p.local_port.to_string().contains(&q)
                                || p.remote_port.to_string().contains(&q)
                                || p.pid.to_string().contains(&q)
                                || p.process_name.to_lowercase().contains(&q)
                                || p.state.to_lowercase().contains(&q)
                        })
                        .collect();

                    ScrollArea::vertical().id_salt("ports_scroll").max_height(220.0).show_rows(ui, 22.0, filtered_ports.len(), |ui, range| {
                        for p in &filtered_ports[range] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&p.protocol).color(theme::COLOR_ACCENT).size(theme::TYPE_BODY).strong());
                                ui.label(RichText::new(format!("{}:{}", p.local_addr, p.local_port)).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                ui.label(RichText::new("→").color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
                                ui.label(RichText::new(format!("{}:{}", p.remote_addr, p.remote_port)).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
                                ui.label(RichText::new(&p.state).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{} ({})", p.process_name, p.pid)).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                });
                            });
                        }
                    });
                });
            });
        });
}
