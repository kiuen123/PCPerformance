use std::sync::mpsc::Receiver;
use std::sync::Arc;
use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, CornerRadius, Frame, RichText, ScrollArea, Ui};
use egui_plot::{GridInput, GridMark, Line, Plot, PlotPoint, PlotPoints, VLine};
use parking_lot::RwLock;

use crate::buffer::history::{self, Cause, HistoryRecord, ProgramUse};
use crate::buffer::store::{AppLanguage, MetricStore};
use crate::ui::{poll_job, spawn_job, theme};
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, NetworkUnit};

/// Most points drawn per chart series.
const MAX_CHART_POINTS: usize = 1500;

/// Records further apart than this mean the app was not running (one is saved every 10 s).
const MAX_GAP_SECS: f64 = 60.0;
const DAY_SECS: f64 = 86_400.0;

struct Series {
    label: &'static str,
    unit: &'static str,
    color: Color32,
    shown_by_default: bool,
    value: fn(&HistoryRecord) -> Option<f64>,
}

/// Everything the chart can show, on one 0-100 axis. Percentages are blue or teal, temperatures warm.
const SERIES: [Series; 7] = [
    Series { label: "CPU", unit: "%", color: theme::COLOR_ACCENT, shown_by_default: true, value: |r| Some(r.cpu_pct) },
    Series { label: "RAM", unit: "%", color: Color32::from_rgb(168, 85, 247), shown_by_default: true, value: |r| Some(r.ram_pct) },
    Series { label: "Disk", unit: "%", color: Color32::from_rgb(34, 197, 94), shown_by_default: true, value: |r| Some(r.disk_active_pct) },
    Series { label: "GPU", unit: "%", color: Color32::from_rgb(13, 148, 136), shown_by_default: false, value: |r| r.gpu_pct },
    Series { label: "CPU", unit: "°C", color: Color32::from_rgb(220, 38, 38), shown_by_default: false, value: |r| r.cpu_temp_c },
    Series { label: "GPU", unit: "°C", color: Color32::from_rgb(249, 115, 22), shown_by_default: false, value: |r| r.gpu_temp_c },
    Series { label: "Disk", unit: "°C", color: Color32::from_rgb(202, 138, 4), shown_by_default: false, value: |r| r.disk_temp_c },
];

/// Records of one range plus their chart points, built once on the loader thread.
#[derive(Default)]
struct LoadedHistory {
    /// Sorted by time.
    records: Vec<HistoryRecord>,
    /// Lines to draw per entry of `SERIES`. Empty if the range has no such readings.
    lines: [Vec<Vec<PlotPoint>>; SERIES.len()],
    /// Record with the highest load.
    busiest: Option<usize>,
}

impl LoadedHistory {
    fn load(range_secs: i64) -> Self {
        Self::new(history::load_recent_records(range_secs))
    }

    fn new(mut records: Vec<HistoryRecord>) -> Self {
        // Out of order after the clock was set back
        records.sort_by_key(|r| r.ts);
        Self {
            lines: std::array::from_fn(|i| chart_lines(&records, SERIES[i].value)),
            busiest: (0..records.len()).max_by(|&a, &b| load_score(&records[a]).total_cmp(&load_score(&records[b]))),
            records,
        }
    }
}

/// Combined load, to find the moment when the PC was busiest.
fn load_score(r: &HistoryRecord) -> f64 {
    r.cpu_pct + r.ram_pct + r.disk_active_pct + r.gpu_pct.unwrap_or(0.0)
}

/// Turn one series into lines over time (x = Unix seconds) with at most `MAX_CHART_POINTS` points in
/// total, keeping the min and max of each bucket. A new line starts wherever readings are missing for
/// more than `MAX_GAP_SECS`.
fn chart_lines(records: &[HistoryRecord], value: impl Fn(&HistoryRecord) -> Option<f64>) -> Vec<Vec<PlotPoint>> {
    let points: Vec<PlotPoint> = records.iter().filter_map(|r| Some(PlotPoint::new(r.ts as f64, value(r)?))).collect();
    let mut runs: Vec<&[PlotPoint]> = points.chunk_by(|a, b| b.x - a.x <= MAX_GAP_SECS).collect();
    if points.len() <= MAX_CHART_POINTS {
        return runs.into_iter().map(<[_]>::to_vec).collect();
    }

    // Each bucket gives up to two points, and each run may end with a bucket that is not full
    let max_buckets = MAX_CHART_POINTS / 2;
    let total_runs = runs.len();
    if total_runs > max_buckets / 2 {
        // Too many short runs to draw them all: keep the most important points, whichever run they are in
        runs = vec![&points];
    }
    let bucket = points.len().div_ceil(max_buckets - runs.len());
    let reduced = runs.iter().map(|run| run.chunks(bucket).flat_map(min_max).collect::<Vec<_>>());
    if total_runs == runs.len() {
        return reduced.collect();
    }
    let run_starts: Vec<f64> =
        points.windows(2).filter(|w| w[1].x - w[0].x > MAX_GAP_SECS).map(|w| w[1].x).collect();
    let run_of = |p: &PlotPoint| run_starts.partition_point(|start| *start <= p.x);
    reduced.flat_map(|line| line.chunk_by(|a, b| run_of(a) == run_of(b)).map(<[_]>::to_vec).collect::<Vec<_>>()).collect()
}

/// Lowest and highest point of a bucket in time order, or just one if they are the same.
fn min_max(bucket: &[PlotPoint]) -> impl Iterator<Item = PlotPoint> {
    let (mut min, mut max) = (0, 0);
    for (i, p) in bucket.iter().enumerate() {
        if p.y < bucket[min].y {
            min = i;
        }
        if p.y > bucket[max].y {
            max = i;
        }
    }
    let second = (min != max).then(|| bucket[min.max(max)]);
    std::iter::once(bucket[min.min(max)]).chain(second)
}

/// Index of the record closest in time to `ts`. `records` must be sorted by time.
fn nearest_record(records: &[HistoryRecord], ts: f64) -> Option<usize> {
    let after = records.partition_point(|r| (r.ts as f64) < ts);
    let distance = |i: usize| (records[i].ts as f64 - ts).abs();
    (after.saturating_sub(1)..records.len().min(after + 1)).min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
}

fn local_time(ts: f64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(ts as i64, 0).map(|utc| utc.with_timezone(&Local))
}

fn format_local(ts: f64, format: &str) -> String {
    local_time(ts).map_or_else(String::new, |t| t.format(format).to_string())
}

/// Grid lines at round local times, far enough apart for a "28/12 14:00" label.
fn time_grid(input: GridInput) -> Vec<GridMark> {
    const STEPS: [f64; 14] = [
        1.0, 5.0, 15.0, 30.0, 60.0, 300.0, 600.0, 1800.0, 3600.0, 10_800.0, 21_600.0, 43_200.0, DAY_SECS, 2.0 * DAY_SECS,
    ];
    let (start, end) = input.bounds;
    // `base_step_size` spans 8 points on screen
    let min_step = input.base_step_size * 12.0;
    let step_size = STEPS.into_iter().find(|s| *s >= min_step).unwrap_or_else(|| (min_step / DAY_SECS).ceil() * DAY_SECS);
    let utc_offset = local_time(start).map_or(0.0, |t| f64::from(t.offset().local_minus_utc()));
    let first = ((start + utc_offset) / step_size).ceil() * step_size - utc_offset;
    (0..200)
        .map(|i| GridMark { value: first + f64::from(i) * step_size, step_size })
        .take_while(|mark| mark.value <= end)
        .collect()
}

fn axis_time(lang: AppLanguage, mark: GridMark, visible_secs: f64) -> String {
    let format = match (visible_secs > DAY_SECS, lang) {
        (true, AppLanguage::English) => "%d %b %H:%M",
        (true, AppLanguage::Vietnamese) => "%d/%m %H:%M",
        (false, _) if mark.step_size < 60.0 => "%H:%M:%S",
        (false, _) => "%H:%M",
    };
    format_local(mark.value, format)
}

/// "12.3 °C", or "N/A" without a reading.
fn reading(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "N/A".to_string(), |v| format!("{v:.1} {unit}"))
}

/// One plain sentence about a cause.
fn cause_text(lang: AppLanguage, cause: &Cause) -> String {
    let en = lang == AppLanguage::English;
    // " <intro>: a (1), b (2)." or nothing if the record does not name anyone
    let named = |intro: &str, names: Vec<String>| {
        if names.is_empty() { String::new() } else { format!(" {intro}: {}.", names.join(", ")) }
    };
    let programs = |list: &[ProgramUse], value: fn(u64) -> String| -> Vec<String> {
        list.iter().map(|p| format!("{} ({})", p.name, value(p.value))).collect()
    };
    match cause {
        Cause::CpuSaturated { pct, processes } => {
            let names = processes.iter().map(|(name, pct)| format!("{name} ({pct:.0}%)")).collect();
            if en {
                format!("The CPU was almost fully loaded ({pct:.0}%).{}", named("Using the most", names))
            } else {
                format!("CPU gần như chạy hết công suất ({pct:.0}%).{}", named("Dùng nhiều nhất", names))
            }
        }
        Cause::CpuHog { name, pid, pct } => {
            if en {
                format!("{name} (PID {pid}) alone was using {pct:.0}% of the whole CPU.")
            } else {
                format!("Riêng {name} (PID {pid}) đã dùng {pct:.0}% toàn bộ CPU.")
            }
        }
        Cause::RamNearlyFull { pct, programs: list } => {
            let names = programs(list, format_bytes);
            if en {
                format!(
                    "Memory was nearly full ({pct:.0}%), so Windows may have had to use the much slower disk instead.{}",
                    named("Using the most", names)
                )
            } else {
                format!(
                    "RAM gần đầy ({pct:.0}%), Windows có thể phải dùng tạm ổ đĩa vốn chậm hơn nhiều.{}",
                    named("Dùng nhiều nhất", names)
                )
            }
        }
        Cause::DiskSaturated { pct, programs: list } => {
            let names = programs(list, |v| format_throughput(v as f64, NetworkUnit::Auto));
            if en {
                format!(
                    "The disk was busy almost all the time ({pct:.0}%), so opening and saving files had to wait.{}",
                    named("Reading and writing the most", names)
                )
            } else {
                format!(
                    "Ổ đĩa bận gần như liên tục ({pct:.0}%) nên việc mở và lưu tệp phải chờ.{}",
                    named("Đọc ghi nhiều nhất", names)
                )
            }
        }
        Cause::GpuSaturated { pct } => {
            if en {
                format!("The GPU was fully loaded ({pct:.0}%). This is normal in games, but other graphics may stutter.")
            } else {
                format!("GPU chạy hết công suất ({pct:.0}%). Điều này bình thường khi chơi game, nhưng hình ảnh khác có thể bị giật.")
            }
        }
        Cause::CpuHot { temp_c } => {
            if en {
                format!("The CPU was hot ({temp_c:.0}°C). At such temperatures it may slow itself down.")
            } else {
                format!("CPU nóng ({temp_c:.0}°C). Ở nhiệt độ này CPU có thể tự giảm tốc độ.")
            }
        }
        Cause::GpuHot { temp_c } => {
            if en {
                format!("The GPU was hot ({temp_c:.0}°C). At such temperatures it may slow itself down.")
            } else {
                format!("GPU nóng ({temp_c:.0}°C). Ở nhiệt độ này GPU có thể tự giảm tốc độ.")
            }
        }
    }
}

pub struct HistoryViewState {
    range_secs: i64,
    data: LoadedHistory,
    /// Which entries of `SERIES` are drawn.
    shown: [bool; SERIES.len()],
    selected_idx: Option<usize>,
    /// Show the whole range again on the next frame, whatever the user zoomed to.
    reset_zoom: bool,
    loaded: bool,
    /// Pending load. Replacing it drops the result of an outdated request.
    pending: Option<Receiver<LoadedHistory>>,
}

impl Default for HistoryViewState {
    fn default() -> Self {
        Self {
            range_secs: 3600, // 1h default
            data: LoadedHistory::default(),
            shown: SERIES.map(|s| s.shown_by_default),
            selected_idx: None,
            reset_zoom: false,
            loaded: false,
            pending: None,
        }
    }
}

impl HistoryViewState {
    /// Free the records while another tab is shown; they are loaded again on return.
    pub fn unload(&mut self) {
        if self.loaded {
            *self = Self { range_secs: self.range_secs, shown: self.shown, ..Self::default() };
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
    let (lang, save_error) = {
        let r = store.read();
        (r.language, r.history_error.clone())
    };
    let ctx = ui.ctx().clone();

    if !state.loaded {
        state.start_load(&ctx);
    }
    if let Some(data) = poll_job(&mut state.pending) {
        state.selected_idx = data.records.len().checked_sub(1);
        state.data = data;
        state.reset_zoom = true;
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

                if let Some(error) = save_error {
                    ui.add_space(6.0);
                    let text = if lang == AppLanguage::English { "Could not write the history file" } else { "Không ghi được file lịch sử" };
                    ui.label(RichText::new(format!("{text}: {error}")).color(ui.visuals().error_fg_color));
                }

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
                        // Series switches, which are the legend as well
                        ui.horizontal_wrapped(|ui| {
                            for ((series, lines), shown) in SERIES.iter().zip(&state.data.lines).zip(&mut state.shown) {
                                let (swatch, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                ui.painter().rect_filled(swatch, CornerRadius::same(2), series.color);
                                ui.add_enabled(
                                    !lines.is_empty(),
                                    egui::Checkbox::new(shown, format!("{} {}", series.label, series.unit)),
                                )
                                .on_disabled_hover_text(if lang == AppLanguage::English {
                                    "N/A: no readings in this range"
                                } else {
                                    "N/A: không có số liệu trong khoảng này"
                                });
                                ui.add_space(8.0);
                            }
                        });
                        ui.add_space(6.0);

                        let selected_ts =
                            state.selected_idx.and_then(|i| state.data.records.get(i)).map(|r| r.ts as f64);
                        let mut plot = Plot::new(("history_time_chart", state.range_secs))
                            .height(200.0)
                            .include_y(0.0)
                            .include_y(100.0)
                            .allow_zoom(true)
                            .allow_drag(true)
                            .x_grid_spacer(time_grid)
                            .x_axis_formatter(move |mark, range| axis_time(lang, mark, range.end() - range.start()))
                            .label_formatter(|name, point| {
                                let time = format_local(point.x, "%Y-%m-%d %H:%M:%S");
                                if name.is_empty() { time } else { format!("{name}: {:.1}\n{time}", point.y) }
                            });
                        if std::mem::take(&mut state.reset_zoom) {
                            plot = plot.reset();
                        }
                        let clicked_ts = plot
                            .show(ui, |plot_ui| {
                                for ((series, lines), _) in
                                    SERIES.iter().zip(&state.data.lines).zip(state.shown).filter(|(_, shown)| *shown)
                                {
                                    for points in lines {
                                        plot_ui.line(
                                            Line::new(PlotPoints::Borrowed(points))
                                                .name(format!("{} {}", series.label, series.unit))
                                                .color(series.color)
                                                .width(2.0_f32),
                                        );
                                    }
                                }
                                if let Some(ts) = selected_ts {
                                    plot_ui.vline(VLine::new(ts).color(theme::text_secondary(&ctx)).width(1.0_f32));
                                }
                                plot_ui.pointer_coordinate().filter(|_| plot_ui.response().clicked()).map(|p| p.x)
                            })
                            .inner;
                        if let Some(idx) = clicked_ts.and_then(|ts| nearest_record(&state.data.records, ts)) {
                            state.selected_idx = Some(idx);
                        }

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
                            let jump = if lang == AppLanguage::English { "Go to the busiest moment" } else { "Đến lúc máy tải nặng nhất" };
                            let hint = if lang == AppLanguage::English {
                                "Highest CPU, RAM, disk and GPU load combined"
                            } else {
                                "Tổng tải CPU, RAM, ổ đĩa và GPU cao nhất"
                            };
                            if ui.button(jump).on_hover_text(hint).clicked() {
                                sel = state.data.busiest.unwrap_or(sel);
                                state.reset_zoom = true;
                            }
                        });
                        state.selected_idx = Some(sel);
                    });

                ui.add_space(12.0);

                // Selected snapshot details
                if let Some(idx) = state.selected_idx {
                    if let Some(rec) = state.data.records.get(idx) {
                        let dt_str = format_local(rec.ts as f64, "%Y-%m-%d %H:%M:%S");

                        Frame::NONE
                            .fill(theme::surface(&ctx))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(14.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(if lang == AppLanguage::English { "Why was it slow?" } else { "Vì sao máy chậm?" })
                                        .color(theme::text_primary(&ctx))
                                        .size(theme::TYPE_TITLE)
                                        .strong(),
                                );
                                ui.add_space(6.0);
                                let causes = history::diagnose(rec);
                                for cause in &causes {
                                    ui.label(cause_text(lang, cause));
                                }
                                if causes.is_empty() {
                                    ui.label(if lang == AppLanguage::English {
                                        "Nothing unusual was found at this moment."
                                    } else {
                                        "Không thấy điều gì bất thường tại thời điểm này."
                                    });
                                }
                            });
                        ui.add_space(12.0);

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
                                ui.horizontal_wrapped(|ui| {
                                    for (label, value, unit) in [
                                        ("GPU", rec.gpu_pct, "%"),
                                        ("CPU", rec.cpu_temp_c, "°C"),
                                        ("GPU", rec.gpu_temp_c, "°C"),
                                        ("Disk", rec.disk_temp_c, "°C"),
                                        ("CPU", rec.cpu_power_w, "W"),
                                        ("GPU", rec.gpu_power_w, "W"),
                                    ] {
                                        ui.label(format!("{label} ({unit}): {}", reading(value, unit)));
                                        ui.add_space(16.0);
                                    }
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
                ..Default::default()
            })
            .collect()
    }

    /// Records every 10 s from `start` on.
    fn records_from(start: i64, n: usize) -> Vec<HistoryRecord> {
        records(n).into_iter().map(|r| HistoryRecord { ts: start + r.ts * 10, ..r }).collect()
    }

    fn cpu_lines(recs: &[HistoryRecord]) -> Vec<Vec<PlotPoint>> {
        chart_lines(recs, |r| Some(r.cpu_pct))
    }

    #[test]
    fn short_series_is_not_reduced() {
        assert!(cpu_lines(&[]).is_empty());
        let recs = records(MAX_CHART_POINTS);
        let lines = cpu_lines(&recs);
        assert_eq!((lines.len(), lines[0].len()), (1, recs.len()));
        assert!(lines[0].iter().zip(&recs).all(|(p, r)| p.x == r.ts as f64 && p.y == r.cpu_pct));
    }

    #[test]
    fn long_series_keeps_spikes_and_order() {
        for n in [MAX_CHART_POINTS + 1, 10_007, 259_200] {
            let mut recs = records(n);
            recs[1_003].cpu_pct = 100.0;
            recs[1_400].cpu_pct = 0.0;
            let lines = cpu_lines(&recs);
            assert_eq!(lines.len(), 1);
            let pts = &lines[0];
            assert!(pts.len() <= MAX_CHART_POINTS);
            assert!(pts.iter().any(|p| p.x == 1_003.0 && p.y == 100.0));
            assert!(pts.iter().any(|p| p.x == 1_400.0 && p.y == 0.0));
            assert!(pts.windows(2).all(|w| w[0].x < w[1].x));
            assert!(pts.iter().all(|p| p.y == recs[p.x as usize].cpu_pct));
        }
    }

    #[test]
    fn lines_break_where_the_app_was_not_running() {
        let mut recs = records_from(0, 3);
        recs.extend(records_from(80, 2)); // 60 s after the last one: still connected
        recs.extend(records_from(151, 1)); // 61 s
        let lens: Vec<_> = cpu_lines(&recs).iter().map(Vec::len).collect();
        assert_eq!(lens, [5, 1]);

        // Reduced: every session stays visible with its own ends
        let mut recs = records_from(0, 5_000);
        recs.extend(records_from(100_000, 20));
        recs.extend(records_from(200_000, 5_000));
        let lines = cpu_lines(&recs);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().map(Vec::len).sum::<usize>() <= MAX_CHART_POINTS);
        assert!(lines[0].iter().all(|p| p.x < 50_000.0) && lines[2].iter().all(|p| p.x >= 200_000.0));
    }

    #[test]
    fn many_short_sessions_stay_within_the_limit() {
        let recs: Vec<_> = (0..4_000).flat_map(|i| records_from(i * 1_000, 2)).collect();
        let lines = cpu_lines(&recs);
        assert!(lines.iter().map(Vec::len).sum::<usize>() <= MAX_CHART_POINTS);
        assert!(lines.iter().all(|l| l.windows(2).all(|w| w[1].x - w[0].x <= MAX_GAP_SECS)));
    }

    #[test]
    fn missing_readings_are_not_drawn_as_zero() {
        let mut recs = records_from(0, 30);
        assert!(chart_lines(&recs, |r| r.gpu_temp_c).is_empty());
        for r in recs.iter_mut().filter(|r| !(100..200).contains(&r.ts)) {
            r.gpu_temp_c = Some(50.0);
        }
        let lines = chart_lines(&recs, |r| r.gpu_temp_c);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().flatten().all(|p| p.y == 50.0));
        assert_eq!(reading(None, "W"), "N/A");
    }

    #[test]
    fn nearest_record_in_time() {
        let recs = records_from(100, 3);
        assert_eq!(nearest_record(&[], 5.0), None);
        for (ts, expected) in [(0.0, 0), (104.0, 0), (106.0, 1), (110.0, 1), (999.0, 2)] {
            assert_eq!(nearest_record(&recs, ts), Some(expected), "{ts}");
        }
    }

    #[test]
    fn busiest_moment_and_sorting() {
        let mut recs = records_from(0, 5);
        recs[1].disk_active_pct = 90.0;
        recs[3].gpu_pct = Some(99.0);
        recs.reverse();
        let data = LoadedHistory::new(recs);
        assert!(data.records.windows(2).all(|w| w[0].ts < w[1].ts));
        assert_eq!(data.busiest, Some(3));
        assert_eq!(LoadedHistory::new(Vec::new()).busiest, None);
    }

    #[test]
    fn time_grid_has_round_local_times() {
        let start = 1_766_900_123.0;
        for (range, base_step_size) in [(3_600.0, 30.0), (DAY_SECS, 800.0), (30.0 * DAY_SECS, 24_000.0)] {
            let marks = time_grid(GridInput { bounds: (start, start + range), base_step_size });
            assert!((2..=20).contains(&marks.len()), "{} marks for {range}", marks.len());
            assert!(marks.iter().all(|m| m.value >= start && m.value <= start + range));
            assert_eq!(format_local(marks[0].value, "%S"), "00");
        }
    }

    #[test]
    fn every_cause_has_a_sentence_in_both_languages() {
        let programs = vec![ProgramUse { name: "web.exe".into(), value: 2048 }];
        let causes = [
            Cause::CpuSaturated { pct: 97.0, processes: vec![("web.exe".into(), 40.0)] },
            Cause::CpuHog { name: "web.exe".into(), pid: 4, pct: 60.0 },
            Cause::RamNearlyFull { pct: 95.0, programs: programs.clone() },
            Cause::DiskSaturated { pct: 99.0, programs },
        ];
        for lang in [AppLanguage::English, AppLanguage::Vietnamese] {
            for cause in &causes {
                let text = cause_text(lang, cause);
                assert!(text.contains("web.exe") && text.ends_with('.'), "{text}");
            }
        }
        let text = cause_text(AppLanguage::English, &Cause::DiskSaturated { pct: 99.0, programs: vec![] });
        assert!(text.ends_with("had to wait."), "{text}");
    }
}
