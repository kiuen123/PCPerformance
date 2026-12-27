use std::sync::Arc;
use chrono::{DateTime, Local};
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use egui_plot::{Line, Plot, PlotPoints};
use parking_lot::RwLock;

use crate::buffer::history::{self, HistoryRecord};
use crate::buffer::store::MetricStore;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::format_bytes;

pub struct HistoryViewState {
    pub range_secs: i64,
    pub records: Vec<HistoryRecord>,
    pub selected_idx: Option<usize>,
    pub loaded: bool,
}

impl Default for HistoryViewState {
    fn default() -> Self {
        Self {
            range_secs: 3600, // 1h default
            records: Vec::new(),
            selected_idx: None,
            loaded: false,
        }
    }
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, state: &mut HistoryViewState) {
    let lang = store.read().language;
    let ctx = ui.ctx().clone();

    if !state.loaded {
        state.records = history::load_recent_records(state.range_secs);
        state.selected_idx = state.records.len().checked_sub(1);
        state.loaded = true;
    }

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.label(
                    RichText::new(tr(lang, "history_title"))
                        .color(theme::text_primary(&ctx))
                        .strong()
                        .size(theme::TYPE_KPI),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {

                    let ranges = [
                        (3600_i64, "1h"),
                        (86400_i64, "24h"),
                        (7 * 86400_i64, "7d"),
                        (30 * 86400_i64, "30d"),
                    ];
                    for (secs, label) in ranges {
                        let active = state.range_secs == secs;
                        if ui.selectable_label(active, label).clicked() && !active {
                            state.range_secs = secs;
                            state.records = history::load_recent_records(secs);
                            state.selected_idx = state.records.len().checked_sub(1);
                        }
                    }

                    if ui.button(tr(lang, "refresh")).clicked() {
                        state.records = history::load_recent_records(state.range_secs);
                        state.selected_idx = state.records.len().checked_sub(1);
                    }
                });

                ui.add_space(12.0);

                if state.records.is_empty() {
                    Frame::NONE
                        .fill(theme::surface(&ctx))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(tr(lang, "history_empty"))
                                    .color(theme::text_secondary(&ctx))
                                    .size(theme::TYPE_BODY),
                            );
                        });
                    return;
                }

                // Chart
                Frame::NONE
                    .fill(theme::surface(&ctx))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(14.0)
                    .show(ui, |ui| {
                        let cpu_pts: PlotPoints = state
                            .records
                            .iter()
                            .enumerate()
                            .map(|(i, r)| [i as f64, r.cpu_pct])
                            .collect();
                        let ram_pts: PlotPoints = state
                            .records
                            .iter()
                            .enumerate()
                            .map(|(i, r)| [i as f64, r.ram_pct])
                            .collect();
                        let disk_pts: PlotPoints = state
                            .records
                            .iter()
                            .enumerate()
                            .map(|(i, r)| [i as f64, r.disk_active_pct])
                            .collect();

                        Plot::new("history_replay_chart")
                            .height(200.0)
                            .include_y(0.0)
                            .include_y(100.0)
                            .allow_zoom(true)
                            .allow_drag(true)
                            .show(ui, |plot_ui| {
                                plot_ui.line(Line::new(cpu_pts).name("CPU %").color(theme::COLOR_ACCENT).width(2.0_f32));
                                plot_ui.line(Line::new(ram_pts).name("RAM %").color(theme::COLOR_ACCENT_VIOLET).width(2.0_f32));
                                plot_ui.line(Line::new(disk_pts).name("Disk %").color(theme::COLOR_GOOD).width(2.0_f32));
                            });

                        ui.add_space(8.0);
                        let max_idx = state.records.len().saturating_sub(1);
                        let mut sel = state.selected_idx.unwrap_or(max_idx).min(max_idx);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(tr(lang, "history_scrub"))
                                    .color(theme::text_secondary(&ctx))
                                    .size(12.0),
                            );
                            ui.add(egui::Slider::new(&mut sel, 0..=max_idx));
                        });
                        state.selected_idx = Some(sel);
                    });

                ui.add_space(12.0);

                // Selected snapshot details
                if let Some(idx) = state.selected_idx {
                    if let Some(rec) = state.records.get(idx) {
                        let dt_str = DateTime::from_timestamp(rec.ts, 0)
                            .map(|utc| utc.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
                            .unwrap_or_else(|| rec.ts.to_string());

                        Frame::NONE
                            .fill(theme::surface(&ctx))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(14.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{}: {}", tr(lang, "history_snapshot"), dt_str))
                                        .color(theme::text_primary(&ctx))
                                        .size(theme::TYPE_TITLE)
                                        .strong(),
                                );
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(format!("CPU: {:.1}%", rec.cpu_pct));
                                    ui.add_space(16.0);
                                    ui.label(format!("RAM: {:.1}%", rec.ram_pct));
                                    ui.add_space(16.0);
                                    ui.label(format!("Disk: {:.1}%", rec.disk_active_pct));
                                });
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(tr(lang, "history_top_procs"))
                                        .color(theme::text_secondary(&ctx))
                                        .size(12.0),
                                );
                                for p in &rec.top_processes {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("[{}] {}", p.pid, p.name));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(format!(
                                                "{:.1}% CPU | {}",
                                                p.cpu_pct,
                                                format_bytes(p.memory_bytes)
                                            ));
                                        });
                                    });
                                }
                            });
                    }
                }
            });
        });
}
