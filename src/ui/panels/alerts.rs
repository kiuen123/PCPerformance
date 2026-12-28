use chrono::{DateTime, Local};
use eframe::egui::Ui;

use crate::alerts::Alert;
use crate::buffer::store::{AppLanguage, MetricStore};
use crate::leak::LeakSuspect;
use crate::ui::components::{self, trim_name};
use crate::utils::format_bytes;

/// Newest alerts and processes with growing memory. Draws nothing when there are none.
pub struct AlertsPanel {
    lang: AppLanguage,
    alerts: Vec<Alert>,
    leaks: Vec<LeakSuspect>,
}

impl AlertsPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        let leak_count = if store.settings.alerts.memory_leaks { 5 } else { 0 };
        Self {
            lang: store.language,
            alerts: store.alerts.iter().take(3).cloned().collect(),
            leaks: store.leaks.iter().take(leak_count).cloned().collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.alerts.is_empty() && self.leaks.is_empty()
    }

    pub fn show(&self, ui: &mut Ui) {
        if self.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            ui.label(components::title(
                &ctx,
                if is_en { "Recent alerts" } else { "Cảnh báo gần đây" },
            ));
            ui.add_space(4.0);
            let today = Local::now().date_naive();
            for alert in &self.alerts {
                let time = DateTime::from_timestamp(alert.ts, 0).map(|t| t.with_timezone(&Local));
                let time = time.map(|t| t.format(if t.date_naive() == today { "%H:%M" } else { "%d/%m %H:%M" }).to_string());
                ui.horizontal_wrapped(|ui| {
                    ui.label(components::body_muted(&ctx, time.unwrap_or_default()));
                    ui.label(components::body(&ctx, &alert.title).strong());
                    ui.label(components::body(&ctx, &alert.message));
                });
            }

            if !self.leaks.is_empty() {
                if !self.alerts.is_empty() {
                    ui.add_space(6.0);
                }
                ui.label(
                    components::body_muted(
                        &ctx,
                        if is_en { "Memory keeps growing" } else { "Bộ nhớ tăng liên tục" },
                    )
                    .strong(),
                );
                for leak in &self.leaks {
                    let growth = format_bytes(leak.to_bytes.saturating_sub(leak.from_bytes));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(components::body(&ctx, trim_name(&leak.name, 40)));
                        ui.label(components::body_muted(&ctx, format!("PID {}", leak.target.pid)));
                        ui.label(components::body(
                            &ctx,
                            if is_en {
                                format!("+{growth} in {:.1} hours", leak.hours)
                            } else {
                                format!("+{growth} trong {:.1} giờ", leak.hours)
                            },
                        ));
                    });
                }
            }
        });
    }
}
