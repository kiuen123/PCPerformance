use chrono::{DateTime, Local};
use eframe::egui::{RichText, Ui};

use crate::alerts::Alert;
use crate::buffer::store::{AppLanguage, MetricStore};
use crate::leak::LeakSuspect;
use crate::ui::components;
use crate::ui::panels::trim_name;
use crate::ui::theme;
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
            let secondary = |text: String| RichText::new(text).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY);
            let primary = |text: String| RichText::new(text).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY);

            ui.label(
                RichText::new(if is_en { "Recent alerts" } else { "Cảnh báo gần đây" })
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.add_space(4.0);
            let today = Local::now().date_naive();
            for alert in &self.alerts {
                let time = DateTime::from_timestamp(alert.ts, 0).map(|t| t.with_timezone(&Local));
                let time = time.map(|t| t.format(if t.date_naive() == today { "%H:%M" } else { "%d/%m %H:%M" }).to_string());
                ui.horizontal_wrapped(|ui| {
                    ui.label(secondary(time.unwrap_or_default()));
                    ui.label(primary(alert.title.clone()).strong());
                    ui.label(primary(alert.message.clone()));
                });
            }

            if !self.leaks.is_empty() {
                if !self.alerts.is_empty() {
                    ui.add_space(6.0);
                }
                ui.label(secondary(if is_en { "Memory keeps growing" } else { "Bộ nhớ tăng liên tục" }.to_string()).strong());
                for leak in &self.leaks {
                    let growth = format_bytes(leak.to_bytes.saturating_sub(leak.from_bytes));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(primary(trim_name(&leak.name, 40)));
                        ui.label(secondary(format!("PID {}", leak.target.pid)));
                        ui.label(primary(if is_en {
                            format!("+{growth} in {:.1} hours", leak.hours)
                        } else {
                            format!("+{growth} trong {:.1} giờ", leak.hours)
                        }));
                    });
                }
            }
        });
    }
}
