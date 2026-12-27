use std::sync::mpsc::Receiver;
use std::sync::Arc;
use chrono::{DateTime, Local};
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints};
use parking_lot::RwLock;

use crate::buffer::history::{self, HistoryRecord};
use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::{poll_job, spawn_job, theme};
use crate::ui::translation::tr;
use crate::utils::format_bytes;

/// Most points drawn per chart series.
const MAX_CHART_POINTS: usize = 1500;

/// Records of one range plus their chart points, built once on the loader thread.
#[derive(Default)]
struct LoadedHistory {
    records: Vec<HistoryRecord>,
    cpu: Vec<PlotPoint>,
    ram: Vec<PlotPoint>,
    disk: Vec<PlotPoint>,
}

impl LoadedHistory {
    fn load(range_secs: i64) -> Self {
        let records = history::load_recent_records(range_secs);
        Self {
            cpu: downsample(&records, |r| r.cpu_pct),
            ram: downsample(&records, |r| r.ram_pct),
            disk: downsample(&records, |r| r.disk_active_pct),
            records,
        }
    }
}

/// Reduce a series to at most `MAX_CHART_POINTS`, keeping the min and max of each bucket.
/// X stays the record index, the same number the snapshot slider uses.
fn downsample(records: &[HistoryRecord], value: impl Fn(&HistoryRecord) -> f64) -> Vec<PlotPoint> {
    let point = |i: usize| PlotPoint::new(i as f64, value(&records[i]));
    if records.len() <= MAX_CHART_POINTS {
        return (0..records.len()).map(point).collect();
    }
    let bucket = records.len().div_ceil(MAX_CHART_POINTS / 2);
    let mut points = Vec::with_capacity(MAX_CHART_POINTS);
    for start in (0..records.len()).step_by(bucket) {
        let (mut min, mut max) = (start, start);
        for i in start..(start + bucket).min(records.len()) {
            if value(&records[i]) < value(&records[min]) {
                min = i;
            }
            if value(&records[i]) > value(&records[max]) {
                max = i;
            }
        }
        points.push(point(min.min(max)));
        if min != max {
            points.push(point(min.max(max)));
        }
    }
    points
}

pub struct HistoryViewState {
    range_secs: i64,
    data: LoadedHistory,
    selected_idx: Option<usize>,
    loaded: bool,
    /// Pending load. Replacing it drops the result of an outdated request.
    pending: Option<Receiver<LoadedHistory>>,
}

impl Default for HistoryViewState {
    fn default() -> Self {
        Self {
            range_secs: 3600, // 1h default
            data: LoadedHistory::default(),
            selected_idx: None,
            loaded: false,
            pending: None,
        }
    }
}

impl HistoryViewState {
    /// Free the records while another tab is shown; they are loaded again on return.
    pub fn unload(&mut self) {
        if self.loaded {
            *self = Self { range_secs: self.range_secs, ..Self::default() };
        }
    }

    fn start_load(&mut self, ctx: &egui::Context) {
        let range_secs = self.range_secs;
        self.data = LoadedHistory::default();
        self.selected_idx = None;
        self.loaded = true;
        self.pending = Some(spawn_job(ctx, move || LoadedHistory::load(range_secs)));
    }
}

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, state: &mut HistoryViewState) {
    let lang = store.read().language;
    let ctx = ui.ctx().clone();

    if !state.loaded {
        state.start_load(&ctx);
    }
    if let Some(data) = poll_job(&mut state.pending) {
        state.selected_idx = data.records.len().checked_sub(1);
        state.data = data;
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
                            state.start_load(&ctx);
                        }
                    }

                    if ui.add_enabled(state.pending.is_none(), egui::Button::new(tr(lang, "refresh"))).clicked() {
                        state.start_load(&ctx);
                    }
                });

                ui.add_space(12.0);

                if state.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(if lang == AppLanguage::English { "Loading history..." } else { "Đang tải lịch sử..." })
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_BODY),
                        );
                    });
                    return;
                }

                if state.data.records.is_empty() {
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
                        Plot::new(("history_replay_chart", state.range_secs))
                            .height(200.0)
                            .include_y(0.0)
                            .include_y(100.0)
                            .allow_zoom(true)
                            .allow_drag(true)
                            .show(ui, |plot_ui| {
                                plot_ui.line(Line::new(PlotPoints::Borrowed(&state.data.cpu)).name("CPU %").color(theme::COLOR_ACCENT).width(2.0_f32));
                                plot_ui.line(Line::new(PlotPoints::Borrowed(&state.data.ram)).name("RAM %").color(theme::COLOR_ACCENT_VIOLET).width(2.0_f32));
                                plot_ui.line(Line::new(PlotPoints::Borrowed(&state.data.disk)).name("Disk %").color(theme::COLOR_GOOD).width(2.0_f32));
                            });

                        ui.add_space(8.0);
                        let max_idx = state.data.records.len().saturating_sub(1);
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
                    if let Some(rec) = state.data.records.get(idx) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn records(n: usize) -> Vec<HistoryRecord> {
        (0..n)
            .map(|i| HistoryRecord {
                ts: i as i64,
                cpu_pct: 50.0 + (i % 7) as f64,
                ram_pct: 0.0,
                disk_active_pct: 0.0,
                net_rx_bps: 0.0,
                net_tx_bps: 0.0,
                top_processes: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn short_series_is_not_reduced() {
        assert!(downsample(&[], |r| r.cpu_pct).is_empty());
        let recs = records(MAX_CHART_POINTS);
        let pts = downsample(&recs, |r| r.cpu_pct);
        assert_eq!(pts.len(), recs.len());
        assert!(pts.iter().enumerate().all(|(i, p)| p.x == i as f64 && p.y == recs[i].cpu_pct));
    }

    #[test]
    fn long_series_keeps_spikes_order_and_index() {
        for n in [MAX_CHART_POINTS + 1, 10_007, 259_200] {
            let mut recs = records(n);
            recs[1_003].cpu_pct = 100.0;
            recs[1_400].cpu_pct = 0.0;
            let pts = downsample(&recs, |r| r.cpu_pct);
            assert!(pts.len() <= MAX_CHART_POINTS);
            assert!(pts.iter().any(|p| p.x == 1_003.0 && p.y == 100.0));
            assert!(pts.iter().any(|p| p.x == 1_400.0 && p.y == 0.0));
            assert!(pts.windows(2).all(|w| w[0].x < w[1].x));
            assert!(pts.iter().all(|p| p.y == recs[p.x as usize].cpu_pct));
        }
    }
}
