use std::sync::Arc;
use eframe::egui::Ui;
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, Stat};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::format_bytes;

/// Windows 11 Task Manager style Memory Performance view.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (ram_pct, ram_used, ram_total, swap_used, ram_data, lang) = {
        let r = store.read();
        (
            r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.system_info.ram_total_bytes,
            r.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.ram_percent.window(120.0),
            r.language,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::scroll_page(ui, |ui| {
        components::hero_header(
            ui,
            &ctx,
            tr(lang, "memory"),
            &format!("{} / {}", format_bytes(ram_used), format_bytes(ram_total)),
            &format!("{:.1}%", ram_pct),
        );
        ui.add_space(12.0);

        components::hero_chart_card(
            ui,
            &ram_data,
            theme::COLOR_ACCENT_VIOLET,
            220.0,
            if is_en { "Memory usage over recent 120 seconds (0 to 100%)" } else { "Mức dùng RAM trong 120 giây gần nhất (0 đến 100%)" },
        );

        ui.add_space(12.0);

        let stats = [
            Stat {
                label: tr(lang, "used_memory"),
                value: format_bytes(ram_used),
                caption: if is_en { "Currently active" } else { "Đang sử dụng" }.to_string(),
            },
            Stat {
                label: tr(lang, "available_memory"),
                value: format_bytes(ram_total.saturating_sub(ram_used)),
                caption: if is_en { "Free and standby" } else { "Còn khả dụng" }.to_string(),
            },
            Stat {
                label: tr(lang, "used_swap"),
                value: format_bytes(swap_used),
                caption: if is_en { "Paged virtual memory" } else { "Bộ nhớ ảo" }.to_string(),
            },
            Stat {
                label: tr(lang, "total_installed_ram"),
                value: format_bytes(ram_total),
                caption: if is_en { "Physical capacity" } else { "Tổng RAM vật lý" }.to_string(),
            },
        ];
        components::stat_grid(ui, 560.0, 4, &stats);

        ui.add_space(12.0);

        components::card(ui, &ctx, |ui| {
            components::usage_bar(ui, tr(lang, "ram_allocation"), ram_used, ram_total, theme::COLOR_ACCENT_VIOLET);
            ui.add_space(4.0);
            ui.label(components::meta(
                &ctx,
                if is_en { "Share of physical RAM allocated to system and apps" } else { "Tỷ lệ RAM vật lý đã cấp phát cho hệ thống và ứng dụng" },
            ));
        });
    });
}
