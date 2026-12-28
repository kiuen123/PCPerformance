use std::sync::Arc;
use eframe::egui::{self, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, Rate};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput};

/// Windows 11 Task Manager style Network Performance view with dual area sparklines & port lookup.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, port_filter: &mut String) {
    let (rx_rate, tx_rate, rx_data, tx_data, interfaces, ports, net_unit, lang) = {
        let r = store.read();
        (
            r.net_rx.last().map(|d| d.value).unwrap_or(0.0),
            r.net_tx.last().map(|d| d.value).unwrap_or(0.0),
            r.net_rx.window(90.0),
            r.net_tx.window(90.0),
            r.network_interfaces.clone(),
            r.ports.clone(),
            r.network_unit,
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::scroll_page(ui, |ui| {
        components::hero_header(
            ui,
            &ctx,
            tr(lang, "network"),
            &format!("↓ {}   ↑ {}", format_throughput(rx_rate, net_unit), format_throughput(tx_rate, net_unit)),
            &format_throughput(rx_rate + tx_rate, net_unit),
        );
        ui.add_space(12.0);

        // Side-by-side Download / Upload filled area charts
        components::rate_cards(
            ui,
            160.0,
            94.0,
            [
                Rate {
                    label: tr(lang, "rx_rate"),
                    value: format_throughput(rx_rate, net_unit),
                    data: &rx_data,
                    color: theme::COLOR_ACCENT_SOFT,
                    caption: Some(if is_en { "Incoming rate (90s)" } else { "Tốc độ tải xuống (90 giây)" }),
                },
                Rate {
                    label: tr(lang, "tx_rate"),
                    value: format_throughput(tx_rate, net_unit),
                    data: &tx_data,
                    color: theme::COLOR_ACCENT,
                    caption: Some(if is_en { "Outgoing rate (90s)" } else { "Tốc độ tải lên (90 giây)" }),
                },
            ],
        );

        ui.add_space(12.0);

        // Adapters
        components::card(ui, &ctx, |ui| {
            ui.label(components::title(&ctx, tr(lang, "net_adapters")));
            ui.label(components::meta(&ctx, if is_en { "Interfaces with observed traffic" } else { "Các giao diện có lưu lượng hoạt động" }));
            ui.add_space(8.0);
            for iface in interfaces.iter().filter(|i| i.total_rx_bytes > 0 || i.total_tx_bytes > 0) {
                components::split_row(
                    ui,
                    |ui| {
                        ui.label(components::body(&ctx, &iface.name).strong());
                    },
                    |ui| {
                        ui.label(components::body(
                            &ctx,
                            format!("↓ {}   ↑ {}", format_throughput(iface.rx_bytes_per_sec, net_unit), format_throughput(iface.tx_bytes_per_sec, net_unit)),
                        ));
                    },
                );
                ui.label(components::meta(
                    &ctx,
                    format!("{}: {}   {}: {}", tr(lang, "total_received"), format_bytes(iface.total_rx_bytes), tr(lang, "total_sent"), format_bytes(iface.total_tx_bytes)),
                ));
                ui.add_space(6.0);
            }
        });

        ui.add_space(12.0);

        // Active Ports lookup
        components::card(ui, &ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(components::title(&ctx, tr(lang, "ports_title")));
                ui.add_space(12.0);
                ui.add(egui::TextEdit::singleline(port_filter).desired_width(220.0).hint_text(tr(lang, "port_filter_hint")));
            });
            ui.label(components::meta(&ctx, if is_en { "Mapped from active netstat entries" } else { "Ánh xạ từ các kết nối đang hoạt động" }));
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
                    components::split_row(
                        ui,
                        |ui| {
                            ui.label(RichText::new(&p.protocol).color(theme::COLOR_ACCENT).size(theme::TYPE_BODY).strong());
                            ui.label(components::body(&ctx, format!("{}:{}", p.local_addr, p.local_port)));
                            ui.label(components::body_muted(&ctx, "→"));
                            ui.label(components::body_muted(&ctx, format!("{}:{}", p.remote_addr, p.remote_port)));
                            ui.label(components::meta(&ctx, &p.state));
                        },
                        |ui| {
                            ui.label(components::body(&ctx, format!("{} ({})", p.process_name, p.pid)));
                        },
                    );
                }
            });
        });
    });
}
