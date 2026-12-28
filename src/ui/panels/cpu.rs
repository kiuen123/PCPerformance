use eframe::egui::{RichText, Ui};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::components;
use crate::ui::panels::missing;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_frequency, format_temperature, DataPoint};

pub struct CpuPanel {
    lang: AppLanguage,
    cpu_name: String,
    cpu_pct: f64,
    cpu_freq: u64,
    cpu_temp: Option<f64>,
    cpu_power: Option<f64>,
    cpu_hist: Vec<DataPoint>,
    core_vals: Vec<f64>,
}

impl CpuPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        let core_vals: Vec<f64> = store
            .cpu_per_core
            .iter()
            .map(|b| b.last().map(|d| d.value).unwrap_or(0.0))
            .collect();
        Self {
            lang: store.language,
            cpu_name: store.system_info.cpu_name.clone(),
            cpu_pct: store.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            cpu_freq: store.cpu_frequency.last().map(|d| d.value as u64).unwrap_or(0),
            cpu_temp: store.cpu_temp.last().map(|d| d.value),
            cpu_power: store.cpu_power.last().map(|d| d.value),
            cpu_hist: store.cpu_total.window(store.dashboard_window as f64),
            core_vals,
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            components::split_row(
                ui,
                |ui| {
                    ui.vertical(|ui| {
                        ui.label(components::title(
                            &ctx,
                            format!(
                                "CPU | {}",
                                if self.cpu_name.is_empty() { tr(self.lang, "processor") } else { self.cpu_name.as_str() }
                            ),
                        ));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (temp_text, temp_col) = match self.cpu_temp {
                                Some(t) => (format_temperature(t), theme::color_for_temperature(t)),
                                None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
                            };
                            ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
                            ui.label(components::body(&ctx, format_frequency(self.cpu_freq)));
                            ui.label(components::body_muted(
                                &ctx,
                                match self.cpu_power {
                                    Some(w) => format!("{:.1} W", w),
                                    None => missing(is_en, "Power", "Công suất"),
                                },
                            ));
                        });
                    });
                },
                |ui| {
                    ui.label(
                        RichText::new(format!("{:.1}%", self.cpu_pct))
                            .color(theme::color_for_percent(self.cpu_pct))
                            .size(theme::TYPE_KPI)
                            .strong(),
                    );
                },
            );

            ui.add_space(6.0);
            components::percent_chart(ui, &self.cpu_hist, theme::COLOR_ACCENT, 120.0);

            ui.add_space(8.0);
            ui.label(components::meta(
                &ctx,
                if is_en {
                    format!("Per-core current load ({} logical threads)", self.core_vals.len())
                } else {
                    format!("Mức tải hiện tại từng nhân ({} luồng logic)", self.core_vals.len())
                },
            ));
            ui.add_space(4.0);
            components::core_columns(ui, &self.core_vals);
        });
    }
}
