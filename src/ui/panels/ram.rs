use eframe::egui::{RichText, Ui};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components::{self, Meter};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, DataPoint};

pub struct RamPanel {
    lang: AppLanguage,
    ram_pct: f64,
    ram_used: u64,
    ram_total: u64,
    ram_avail: u64,
    swap_used: u64,
    swap_total: u64,
    commit_used: u64,
    commit_total: u64,
    ram_hist: Vec<DataPoint>,
}

impl RamPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        Self {
            lang: store.language,
            ram_pct: store.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            ram_used: store.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            ram_total: store.system_info.ram_total_bytes,
            ram_avail: store.ram_available_bytes,
            swap_used: store.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            swap_total: store.swap_total_bytes,
            commit_used: store.commit_used_bytes,
            commit_total: store.commit_total_bytes,
            ram_hist: store.ram_percent.window(store.dashboard_window as f64),
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            components::split_row(
                ui,
                |ui| {
                    ui.label(components::title(&ctx, tr(self.lang, "memory")));
                },
                |ui| {
                    ui.label(
                        RichText::new(format!("{:.1}%", self.ram_pct))
                            .color(theme::color_for_percent(self.ram_pct))
                            .size(theme::TYPE_KPI)
                            .strong(),
                    );
                },
            );
            ui.add_space(6.0);
            components::percent_chart(ui, &self.ram_hist, theme::COLOR_ACCENT_VIOLET, 82.0);
            ui.add_space(8.0);
            components::flat_bar(ui, &ctx, self.ram_pct, theme::color_for_percent(self.ram_pct), 4.0);
            ui.add_space(8.0);

            components::split_row(
                ui,
                |ui| {
                    ui.label(
                        components::body(&ctx, format!("{} / {}", format_bytes(self.ram_used), format_bytes(self.ram_total)))
                            .strong(),
                    );
                },
                |ui| {
                    ui.label(components::meta(
                        &ctx,
                        format!(
                            "{}: {}",
                            if is_en { "Available" } else { "Khả dụng" },
                            format_bytes(self.ram_avail)
                        ),
                    ));
                },
            );
            ui.add_space(8.0);

            // Swap & Committed on 1 row split into 2 equal columns
            let swap_pct = (self.swap_total > 0).then(|| (self.swap_used as f64 / self.swap_total as f64) * 100.0);
            let commit_pct = (self.commit_total > 0).then(|| (self.commit_used as f64 / self.commit_total as f64) * 100.0);

            components::meter_pair(
                ui,
                3.0,
                80.0,
                [
                    Meter {
                        label: "Swap (Pagefile)".to_string(),
                        percent: swap_pct,
                        percent_text: swap_pct.map(|p| format!("{:.0}%", p)),
                        color: theme::color_for_percent(swap_pct.unwrap_or(0.0)),
                        value: if self.swap_total > 0 {
                            format!("{} / {}", format_bytes(self.swap_used), format_bytes(self.swap_total))
                        } else if is_en {
                            "Disabled / 0 B".to_string()
                        } else {
                            "Không bật / 0 B".to_string()
                        },
                    },
                    Meter {
                        label: if is_en { "Committed" } else { "Đã cam kết" }.to_string(),
                        percent: commit_pct,
                        percent_text: commit_pct.map(|p| format!("{:.0}%", p)),
                        color: theme::color_for_percent(commit_pct.unwrap_or(0.0)),
                        value: if self.commit_total > 0 {
                            format!("{} / {}", format_bytes(self.commit_used), format_bytes(self.commit_total))
                        } else {
                            "N/A".to_string()
                        },
                    },
                ],
            );
        });
    }
}
