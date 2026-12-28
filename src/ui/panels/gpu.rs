use eframe::egui::{RichText, Ui};

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::buffer::RingBuffer;
use crate::ui::components::{self, trim_name, Meter};
use crate::ui::panels::missing;
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_temperature, DataPoint, GpuInfo};

struct GpuReading {
    info: GpuInfo,
    history: Vec<DataPoint>,
    usage: Option<f64>,
    temp: Option<f64>,
    vram_used: Option<f64>,
    shared_used: u64,
    power_mw: Option<f64>,
    clock: Option<f64>,
    fan: Option<f64>,
}

fn gpu_unit(ui: &mut Ui, gpu: &GpuReading, index: usize, only_one: bool, is_en: bool) {
    let ctx = ui.ctx().clone();
    let avail_g = ui.available_width();
    let max_name_chars = ((avail_g - 80.0) / 7.2).floor().max(12.0) as usize;
    let g_title = trim_name(&format!("GPU {} | {}", index, gpu.info.name), max_name_chars);

    components::split_row(
        ui,
        |ui| {
            let label = if only_one {
                components::title(&ctx, g_title)
            } else {
                components::body(&ctx, g_title).strong()
            };
            ui.label(label);
        },
        |ui| {
            ui.label(
                RichText::new(gpu.usage.map_or("N/A".to_string(), |p| format!("{:.1}%", p)))
                    .color(gpu.usage.map_or(theme::text_secondary(&ctx), theme::color_for_percent))
                    .size(if only_one { theme::TYPE_KPI } else { theme::TYPE_TITLE })
                    .strong(),
            );
        },
    );

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (temp_text, temp_col) = match gpu.temp {
            Some(t) => (format_temperature(t), theme::color_for_temperature(t)),
            None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
        };
        ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
        ui.label(components::body(
            &ctx,
            match gpu.clock {
                Some(c) => format!("{:.0} MHz", c),
                None => missing(is_en, "Clock", "Xung nhịp"),
            },
        ));
        ui.label(components::body_muted(
            &ctx,
            match gpu.power_mw {
                Some(mw) => format!("{:.0} W", mw / 1000.0),
                None => missing(is_en, "Power", "Công suất"),
            },
        ));
        ui.label(components::meta(
            &ctx,
            match gpu.fan {
                Some(f) => format!("{} {:.0}%", if is_en { "Fan" } else { "Quạt" }, f),
                None => missing(is_en, "Fan", "Quạt"),
            },
        ));
    });

    ui.add_space(4.0);
    components::percent_chart(ui, &gpu.history, theme::COLOR_ACCENT, 68.0);
    ui.add_space(6.0);

    // None while VRAM usage has no live reading or the total is unknown
    let vram_pct = gpu
        .vram_used
        .filter(|_| gpu.info.vram_total_bytes > 0)
        .map(|v| (v / gpu.info.vram_total_bytes as f64) * 100.0);
    let shared_total = gpu.info.shared_ram_total_bytes;
    let shared_pct = if shared_total > 0 {
        (gpu.shared_used as f64 / shared_total as f64) * 100.0
    } else {
        0.0
    };
    let vram_val = format!(
        "{} / {}",
        gpu.vram_used.map_or("N/A".to_string(), |v| format_bytes(v as u64)),
        format_bytes(gpu.info.vram_total_bytes)
    );
    let shared_val = if shared_total > 0 {
        format!("{} / {}", format_bytes(gpu.shared_used), format_bytes(shared_total))
    } else {
        format_bytes(gpu.shared_used)
    };

    components::meter_pair(
        ui,
        4.0,
        70.0,
        [
            Meter {
                label: "VRAM".to_string(),
                percent: vram_pct,
                percent_text: Some(vram_pct.map_or("N/A".to_string(), |p| format!("{:.0}%", p))),
                color: vram_pct.map_or(theme::text_secondary(&ctx), theme::color_for_percent),
                value: vram_val,
            },
            Meter {
                label: if is_en { "Shared RAM" } else { "RAM dùng chung" }.to_string(),
                percent: Some(shared_pct),
                percent_text: Some(format!("{:.0}%", shared_pct)),
                color: theme::color_for_percent(shared_pct),
                value: shared_val,
            },
        ],
    );
}

pub struct GpuPanel {
    lang: AppLanguage,
    gpus: Vec<GpuReading>,
}

impl GpuPanel {
    pub fn from_store(store: &MetricStore) -> Self {
        // An empty buffer means "no live reading" and stays None
        let last = |bufs: &[RingBuffer<DataPoint>], gi: usize| bufs.get(gi).and_then(|b| b.last()).map(|d| d.value);
        let gpus = store
            .system_info
            .gpus
            .iter()
            .enumerate()
            .map(|(gi, info)| GpuReading {
                info: info.clone(),
                history: store.gpu_usage.get(gi).map(|b| b.window(store.dashboard_window as f64)).unwrap_or_default(),
                usage: last(&store.gpu_usage, gi),
                temp: last(&store.gpu_temp, gi),
                vram_used: last(&store.gpu_vram_used, gi),
                shared_used: store.gpu_shared_used.get(gi).copied().unwrap_or(0),
                power_mw: last(&store.gpu_power, gi),
                clock: last(&store.gpu_clock, gi),
                fan: last(&store.gpu_fan, gi),
            })
            .collect();
        Self { lang: store.language, gpus }
    }

    pub fn show(&self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let is_en = self.lang == AppLanguage::English;

        components::bento_card(ui, &ctx, |ui| {
            if self.gpus.is_empty() {
                ui.label(components::title(&ctx, tr(self.lang, "gpu")));
                ui.label(components::meta(
                    &ctx,
                    if is_en { "No GPU detected" } else { "Chưa phát hiện GPU" },
                ));
            } else {
                let inner_w = ui.available_width();
                let only_one = self.gpus.len() == 1;
                if !only_one {
                    components::split_row(
                        ui,
                        |ui| {
                            ui.label(components::title(&ctx, tr(self.lang, "gpu")));
                        },
                        |ui| {
                            ui.label(components::meta(&ctx, format!("{} GPU", self.gpus.len())));
                        },
                    );
                    ui.add_space(6.0);
                }

                for (gi, gpu) in self.gpus.iter().enumerate() {
                    if only_one {
                        ui.vertical(|ui| {
                            ui.set_width(inner_w);
                            gpu_unit(ui, gpu, gi, true, is_en);
                        });
                    } else {
                        components::sub_card(ui, &ctx, inner_w, |ui| gpu_unit(ui, gpu, gi, false, is_en));
                        if gi + 1 < self.gpus.len() {
                            ui.add_space(10.0);
                        }
                    }
                }
            }
        });
    }
}
