use std::sync::Arc;
use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, CornerRadius, Frame, Pos2, Rect, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::RingBuffer;
use crate::buffer::store::{ActiveTab, AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, components};
use crate::utils::{format_bytes, format_frequency, format_temperature, format_throughput, DataPoint};

// Distinct dual-series network colors (RX Blue, TX Green)
const NET_RX_COLOR: Color32 = Color32::from_rgb(96, 165, 250);
const NET_TX_COLOR: Color32 = Color32::from_rgb(34, 197, 94);

/// Return temperature safety color per user spec:
/// < 65°C cool green, 65..=82°C warm amber, > 82°C hot red.
fn temp_safety_color(temp_c: f64) -> Color32 {
    if temp_c <= 0.0 {
        theme::COLOR_TEXT_SECONDARY
    } else if temp_c < 65.0 {
        Color32::from_rgb(34, 197, 94)
    } else if temp_c <= 82.0 {
        Color32::from_rgb(245, 158, 11)
    } else {
        Color32::from_rgb(239, 68, 68)
    }
}

fn trim_name(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        name.to_string()
    } else {
        let mut s: String = name.chars().take(max_chars.saturating_sub(3)).collect();
        s.push_str("...");
        s
    }
}

/// Text for a sensor without a live reading, e.g. "Temp N/A".
fn missing(is_en: bool, en: &str, vi: &str) -> String {
    format!("{} N/A", if is_en { en } else { vi })
}

/// Choose balanced column count so many-core CPUs wrap neatly into 2, 3, or 4 even rows.
fn core_grid_dims(count: usize, avail_w: f32) -> (usize, usize) {
    if count == 0 {
        return (1, 0);
    }
    let cols = if count <= 10 {
        count
    } else if count <= 16 {
        if avail_w >= 760.0 { count } else { count.div_ceil(2) }
    } else if count <= 32 {
        // e.g. 28 threads -> 14 x 2 rows
        count.div_ceil(2)
    } else if count <= 64 {
        // e.g. 48 threads -> 16 x 3 rows
        count.div_ceil(3)
    } else {
        count.div_ceil(4)
    };
    let rows = count.div_ceil(cols);
    (cols.max(1), rows)
}

/// Render per-core vertical columns (1 column per core showing current %) with numeric value below.
fn paint_core_columns(ui: &mut Ui, ctx: &egui::Context, values: &[f64]) {
    if values.is_empty() {
        return;
    }
    let avail_w = ui.available_width();
    let (cols, rows) = core_grid_dims(values.len(), avail_w);

    let bar_h = 34.0_f32;
    let num_h = 16.0_f32;
    let row_h = bar_h + num_h + 2.0;
    let gap_x = 6.0_f32;
    let gap_y = 6.0_f32;
    let total_h = rows as f32 * row_h + (rows.saturating_sub(1)) as f32 * gap_y;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, total_h), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let cell_w = ((avail_w - gap_x * (cols.saturating_sub(1)) as f32) / cols as f32).max(16.0);
    let painter = ui.painter();
    let track = theme::track_color(ctx);
    let text_col = theme::text_secondary(ctx);
    let font = egui::FontId::proportional(theme::TYPE_META);

    for (idx, &pct) in values.iter().enumerate() {
        let r = idx / cols;
        let c = idx % cols;
        let x = rect.left() + c as f32 * (cell_w + gap_x);
        let y = rect.top() + r as f32 * (row_h + gap_y);

        // Background column track
        let col_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, bar_h));
        painter.rect_filled(col_rect, CornerRadius::same(2), track);

        // Vertical fill growing upward from bottom
        let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
        if frac > 0.01 {
            let fill_h = (bar_h * frac).max(2.0);
            let fill_rect = Rect::from_min_size(
                Pos2::new(x, col_rect.bottom() - fill_h),
                Vec2::new(cell_w, fill_h),
            );
            painter.rect_filled(fill_rect, CornerRadius::same(2), theme::color_for_percent(pct));
        }

        // Numeric value directly below the column (colored by load severity)
        let label_col = if pct >= 1.0 { theme::color_for_percent(pct) } else { text_col };
        let g = painter.layout_no_wrap(format!("{:.0}", pct), font.clone(), label_col);
        painter.galley(
            Pos2::new(col_rect.center().x - g.size().x / 2.0, col_rect.bottom() + 2.0),
            g,
            label_col,
        );
    }
}

fn cpu_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (lang, cpu_name, cpu_pct, cpu_freq, cpu_temp, cpu_power, cpu_hist, core_vals) = {
        let r = store.read();
        let core_vals: Vec<f64> = r
            .cpu_per_core
            .iter()
            .map(|b| b.last().map(|d| d.value).unwrap_or(0.0))
            .collect();
        (
            r.language,
            r.system_info.cpu_name.clone(),
            r.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_frequency.last().map(|d| d.value as u64).unwrap_or(0),
            r.cpu_temp.last().map(|d| d.value),
            r.cpu_power.last().map(|d| d.value),
            r.cpu_total.window(r.dashboard_window as f64),
            core_vals,
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::bento_card(ui, &ctx, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!(
                        "CPU | {}",
                        if cpu_name.is_empty() { tr(lang, "processor") } else { cpu_name.as_str() }
                    ))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (temp_text, temp_col) = match cpu_temp {
                        Some(t) => (format_temperature(t), temp_safety_color(t)),
                        None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
                    };
                    ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
                    ui.label(
                        RichText::new(format_frequency(cpu_freq))
                            .color(theme::text_primary(&ctx))
                            .size(theme::TYPE_BODY),
                    );
                    ui.label(
                        RichText::new(match cpu_power {
                            Some(w) => format!("{:.1} W", w),
                            None => missing(is_en, "Power", "Công suất"),
                        })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_BODY),
                    );
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.1}%", cpu_pct))
                        .color(theme::color_for_percent(cpu_pct))
                        .size(theme::TYPE_KPI)
                        .strong(),
                );
            });
        });

        ui.add_space(6.0);
        components::labeled_area_chart(
            ui,
            &cpu_hist,
            theme::COLOR_ACCENT,
            Vec2::new(ui.available_width(), 120.0),
            Some((0.0, 100.0)),
            ["100%", "50%", "0%"],
        );

        ui.add_space(8.0);
        ui.label(
            RichText::new(if is_en {
                format!("Per-core current load ({} logical threads)", core_vals.len())
            } else {
                format!("Mức tải hiện tại từng nhân ({} luồng logic)", core_vals.len())
            })
            .color(theme::text_secondary(&ctx))
            .size(theme::TYPE_META),
        );
        ui.add_space(4.0);
        paint_core_columns(ui, &ctx, &core_vals);
    });
}

fn ram_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (
        lang,
        ram_pct,
        ram_used,
        ram_total,
        ram_avail,
        swap_used,
        swap_total,
        commit_used,
        commit_total,
        ram_hist,
    ) = {
        let r = store.read();
        (
            r.language,
            r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.system_info.ram_total_bytes,
            r.ram_available_bytes,
            r.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.swap_total_bytes,
            r.commit_used_bytes,
            r.commit_total_bytes,
            r.ram_percent.window(r.dashboard_window as f64),
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::bento_card(ui, &ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(lang, "memory"))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.1}%", ram_pct))
                        .color(theme::color_for_percent(ram_pct))
                        .size(theme::TYPE_KPI)
                        .strong(),
                );
            });
        });
        ui.add_space(6.0);
        components::labeled_area_chart(
            ui,
            &ram_hist,
            theme::COLOR_ACCENT_VIOLET,
            Vec2::new(ui.available_width(), 82.0),
            Some((0.0, 100.0)),
            ["100%", "50%", "0%"],
        );
        ui.add_space(8.0);
        components::flat_bar(ui, &ctx, ram_pct, theme::color_for_percent(ram_pct), 4.0);
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} / {}", format_bytes(ram_used), format_bytes(ram_total)))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_BODY)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: {}",
                        if is_en { "Available" } else { "Khả dụng" },
                        format_bytes(ram_avail)
                    ))
                    .color(theme::text_secondary(&ctx))
                    .size(theme::TYPE_META),
                );
            });
        });
        ui.add_space(8.0);

        // Swap & Committed on 1 row split into 2 equal columns
        let mem_cols_w = ui.available_width();
        let col_gap = 12.0_f32;
        let col_w = ((mem_cols_w - col_gap) / 2.0).max(80.0);
        let swap_pct = if swap_total > 0 {
            (swap_used as f64 / swap_total as f64) * 100.0
        } else {
            0.0
        };
        let commit_pct = if commit_total > 0 {
            (commit_used as f64 / commit_total as f64) * 100.0
        } else {
            0.0
        };

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = col_gap;
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Swap (Pagefile)")
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META)
                            .strong(),
                    );
                    if swap_total > 0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{:.0}%", swap_pct))
                                    .color(theme::color_for_percent(swap_pct))
                                    .size(theme::TYPE_META)
                                    .strong(),
                            );
                        });
                    }
                });
                components::flat_bar(ui, &ctx, swap_pct, theme::color_for_percent(swap_pct), 3.0);
                let swap_val = if swap_total > 0 {
                    format!("{} / {}", format_bytes(swap_used), format_bytes(swap_total))
                } else if is_en {
                    "Disabled / 0 B".to_string()
                } else {
                    "Không bật / 0 B".to_string()
                };
                ui.label(RichText::new(swap_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
            });
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if is_en { "Committed" } else { "Đã cam kết" })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META)
                            .strong(),
                    );
                    if commit_total > 0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{:.0}%", commit_pct))
                                    .color(theme::color_for_percent(commit_pct))
                                    .size(theme::TYPE_META)
                                    .strong(),
                            );
                        });
                    }
                });
                components::flat_bar(ui, &ctx, commit_pct, theme::color_for_percent(commit_pct), 3.0);
                let commit_val = if commit_total > 0 {
                    format!("{} / {}", format_bytes(commit_used), format_bytes(commit_total))
                } else {
                    "N/A".to_string()
                };
                ui.label(RichText::new(commit_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
            });
        });
    });
}

fn gpu_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (lang, gpus) = {
        let r = store.read();
        // An empty buffer means "no live reading" and stays None
        let last = |bufs: &[RingBuffer<DataPoint>], gi: usize| bufs.get(gi).and_then(|b| b.last()).map(|d| d.value);
        let gpus: Vec<_> = r
            .system_info
            .gpus
            .iter()
            .enumerate()
            .map(|(gi, info)| {
                (
                    info.clone(),
                    r.gpu_usage.get(gi).map(|b| b.window(r.dashboard_window as f64)).unwrap_or_default(),
                    last(&r.gpu_usage, gi),
                    last(&r.gpu_temp, gi),
                    last(&r.gpu_vram_used, gi),
                    r.gpu_shared_used.get(gi).copied().unwrap_or(0),
                    last(&r.gpu_power, gi),
                    last(&r.gpu_clock, gi),
                    last(&r.gpu_fan, gi),
                )
            })
            .collect();
        (r.language, gpus)
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::bento_card(ui, &ctx, |ui| {
        if gpus.is_empty() {
            ui.label(
                RichText::new(tr(lang, "gpu"))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.label(
                RichText::new(if is_en { "No GPU detected" } else { "Chưa phát hiện GPU" })
                    .color(theme::text_secondary(&ctx))
                    .size(theme::TYPE_META),
            );
        } else {
            let inner_w = ui.available_width();
            if gpus.len() > 1 {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(lang, "gpu"))
                            .color(theme::text_primary(&ctx))
                            .size(theme::TYPE_TITLE)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} GPU", gpus.len()))
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_META),
                        );
                    });
                });
                ui.add_space(6.0);
            }

            for (gi, (ginfo, g_hist, g_pct, g_temp, g_vram, g_shared_used, g_pow_mw, g_clk, g_fan)) in gpus.iter().enumerate() {
                let g_shared_used = *g_shared_used;
                let g_shared_total = ginfo.shared_ram_total_bytes;

                let draw_gpu_inner = |ui: &mut Ui| {
                    let avail_g = ui.available_width();
                    let max_name_chars = ((avail_g - 80.0) / 7.2).floor().max(12.0) as usize;
                    let g_title = trim_name(&format!("GPU {} | {}", gi, ginfo.name), max_name_chars);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(g_title)
                                .color(theme::text_primary(&ctx))
                                .size(if gpus.len() == 1 { theme::TYPE_TITLE } else { theme::TYPE_BODY })
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(g_pct.map_or("N/A".to_string(), |p| format!("{:.1}%", p)))
                                    .color(g_pct.map_or(theme::text_secondary(&ctx), theme::color_for_percent))
                                    .size(if gpus.len() == 1 { theme::TYPE_KPI } else { theme::TYPE_TITLE })
                                    .strong(),
                            );
                        });
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (temp_text, temp_col) = match *g_temp {
                            Some(t) => (format_temperature(t), temp_safety_color(t)),
                            None => (missing(is_en, "Temp", "Nhiệt độ"), theme::text_secondary(&ctx)),
                        };
                        ui.label(RichText::new(temp_text).color(temp_col).size(theme::TYPE_BODY).strong());
                        ui.label(
                            RichText::new(match g_clk {
                                Some(c) => format!("{:.0} MHz", c),
                                None => missing(is_en, "Clock", "Xung nhịp"),
                            })
                            .color(theme::text_primary(&ctx))
                            .size(theme::TYPE_BODY),
                        );
                        ui.label(
                            RichText::new(match g_pow_mw {
                                Some(mw) => format!("{:.0} W", mw / 1000.0),
                                None => missing(is_en, "Power", "Công suất"),
                            })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_BODY),
                        );
                        ui.label(
                            RichText::new(match g_fan {
                                Some(f) => format!("{} {:.0}%", if is_en { "Fan" } else { "Quạt" }, f),
                                None => missing(is_en, "Fan", "Quạt"),
                            })
                            .color(theme::text_secondary(&ctx))
                            .size(theme::TYPE_META),
                        );
                    });

                    ui.add_space(4.0);
                    components::labeled_area_chart(
                        ui,
                        g_hist,
                        theme::COLOR_ACCENT,
                        Vec2::new(ui.available_width(), 68.0),
                        Some((0.0, 100.0)),
                        ["100%", "50%", "0%"],
                    );
                    ui.add_space(6.0);

                    // None while VRAM usage has no live reading or the total is unknown
                    let vram_pct = g_vram
                        .filter(|_| ginfo.vram_total_bytes > 0)
                        .map(|v| (v / ginfo.vram_total_bytes as f64) * 100.0);
                    let shared_pct = if g_shared_total > 0 {
                        (g_shared_used as f64 / g_shared_total as f64) * 100.0
                    } else {
                        0.0
                    };
                    // VRAM & Shared RAM always on 1 row split into 2 equal columns
                    let mem_w = ui.available_width();
                    let m_gap = 12.0_f32;
                    let half_m = ((mem_w - m_gap) / 2.0).max(70.0);
                    let vram_col = vram_pct.map_or(theme::text_secondary(&ctx), theme::color_for_percent);
                    let shared_col = theme::color_for_percent(shared_pct);
                    let vram_val = format!(
                        "{} / {}",
                        g_vram.map_or("N/A".to_string(), |v| format_bytes(v as u64)),
                        format_bytes(ginfo.vram_total_bytes)
                    );
                    let shared_val = if g_shared_total > 0 {
                        format!("{} / {}", format_bytes(g_shared_used), format_bytes(g_shared_total))
                    } else {
                        format_bytes(g_shared_used)
                    };

                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = m_gap;
                        ui.vertical(|ui| {
                            ui.set_width(half_m);
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("VRAM")
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META)
                                        .strong(),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(vram_pct.map_or("N/A".to_string(), |p| format!("{:.0}%", p))).color(vram_col).size(theme::TYPE_META).strong());
                                });
                            });
                            components::flat_bar(ui, &ctx, vram_pct.unwrap_or(0.0), vram_col, 4.0);
                            ui.label(RichText::new(vram_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half_m);
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(if is_en { "Shared RAM" } else { "RAM dùng chung" })
                                        .color(theme::text_secondary(&ctx))
                                        .size(theme::TYPE_META)
                                        .strong(),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{:.0}%", shared_pct)).color(shared_col).size(theme::TYPE_META).strong());
                                });
                            });
                            components::flat_bar(ui, &ctx, shared_pct, shared_col, 4.0);
                            ui.label(RichText::new(shared_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                        });
                    });
                };

                if gpus.len() == 1 {
                    ui.vertical(|ui| {
                        ui.set_width(inner_w);
                        draw_gpu_inner(ui);
                    });
                } else {
                    components::sub_card(ui, &ctx, inner_w, draw_gpu_inner);
                    if gi + 1 < gpus.len() {
                        ui.add_space(10.0);
                    }
                }
            }
        }
    });
}

fn disk_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (lang, net_unit, disks, disk_hists) = {
        let r = store.read();
        let hists: Vec<Vec<DataPoint>> = r
            .disks
            .iter()
            .map(|d| {
                r.disk_history
                    .get(&d.mount_point)
                    .map(|b| b.window(r.dashboard_window as f64))
                    .unwrap_or_default()
            })
            .collect();
        (r.language, r.network_unit, r.disks.clone(), hists)
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    let d_gap = 10.0_f32;
    components::bento_card(ui, &ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(lang, "disk"))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} {}", disks.len(), if is_en { "drives" } else { "ổ đĩa" }))
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
            });
        });
        ui.add_space(8.0);

        if disks.is_empty() {
            ui.label(
                RichText::new(if is_en { "No disks detected" } else { "Không có ổ đĩa" })
                    .color(theme::text_secondary(&ctx))
                    .size(theme::TYPE_META),
            );
        } else {
            let inner_w = ui.available_width();
            let d_cols = if inner_w >= 440.0 { 2 } else { 1 };
            let d_w = (inner_w - d_gap * (d_cols - 1) as f32) / d_cols as f32;
            let card_inner_w = (d_w - 20.0).max(80.0);
            let bottom_stacked = card_inner_w < 360.0;
            let max_title_chars = ((card_inner_w - 50.0) / 7.2).floor().max(12.0) as usize;
            let row_chunks: Vec<Vec<usize>> = (0..disks.len())
                .collect::<Vec<_>>()
                .chunks(d_cols)
                .map(|c| c.to_vec())
                .collect();

            for (r_idx, row_indices) in row_chunks.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = d_gap;
                    for &di in row_indices {
                        let d = &disks[di];
                        let used = d.total_bytes.saturating_sub(d.available_bytes);
                        let cap_pct = if d.total_bytes > 0 {
                            (used as f64 / d.total_bytes as f64) * 100.0
                        } else {
                            0.0
                        };
                        let (active_text, active_col) = match d.active_time_pct {
                            Some(pct) => (format!("{:.0}%", pct), theme::color_for_percent(pct)),
                            None => ("N/A".to_string(), theme::text_secondary(&ctx)),
                        };
                        let raw_title = match &d.drive_letter {
                            Some(letter) if !d.name.is_empty() && d.name != d.mount_point => {
                                format!("{} {} ({})", letter, d.name, d.disk_type)
                            }
                            Some(letter) => format!("{} ({})", letter, d.disk_type),
                            None => format!("{} ({})", d.name, d.disk_type),
                        };
                        let title = trim_name(&raw_title, max_title_chars);

                        ui.allocate_ui_with_layout(
                            Vec2::new(d_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                let cap_col = theme::color_for_percent(cap_pct);
                                components::sub_card(ui, &ctx, d_w, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(title)
                                                .color(theme::text_primary(&ctx))
                                                .size(theme::TYPE_BODY)
                                                .strong(),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(active_text)
                                                    .color(active_col)
                                                    .size(theme::TYPE_BODY)
                                                    .strong(),
                                            );
                                        });
                                    });
                                    ui.add_space(4.0);
                                    components::labeled_area_chart(
                                        ui,
                                        &disk_hists[di],
                                        theme::COLOR_ACCENT_SOFT,
                                        Vec2::new(ui.available_width(), 54.0),
                                        Some((0.0, 100.0)),
                                        ["100%", "50%", "0%"],
                                    );
                                    ui.add_space(6.0);
                                    components::flat_bar(ui, &ctx, cap_pct, cap_col, 3.0);
                                    ui.add_space(4.0);
                                    let cap_bytes_text = format!(
                                        "{} / {}",
                                        format_bytes(used),
                                        format_bytes(d.total_bytes),
                                    );
                                    let cap_pct_text = format!("({:.0}%)", cap_pct);
                                    let rw_text = format!(
                                        "R {} | W {}",
                                        format_throughput(d.read_bytes_per_sec, net_unit),
                                        format_throughput(d.write_bytes_per_sec, net_unit)
                                    );
                                    if bottom_stacked {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(RichText::new(cap_bytes_text).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                                            ui.label(RichText::new(cap_pct_text).color(cap_col).size(theme::TYPE_META).strong());
                                        });
                                        ui.label(RichText::new(rw_text).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(RichText::new(cap_bytes_text).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                                            ui.label(RichText::new(cap_pct_text).color(cap_col).size(theme::TYPE_META).strong());
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(rw_text).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                                            });
                                        });
                                    }
                                });
                            },
                        );
                    }
                });
                if r_idx + 1 < row_chunks.len() {
                    ui.add_space(d_gap);
                }
            }
            ui.add_space(6.0);
        }
        ui.label(
            RichText::new(if is_en {
                "Each drive shows live active time (%) chart and current storage capacity"
            } else {
                "Mỗi ổ đĩa hiển thị biểu đồ active time (%) và dung lượng đang sử dụng"
            })
            .color(theme::text_secondary(&ctx))
            .size(theme::TYPE_META),
        );
    });
}

/// Per-interface dual RX/TX charts.
fn network_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (lang, net_unit, active_ifaces) = {
        let r = store.read();
        let mut active: Vec<_> = r
            .network_interfaces
            .iter()
            .filter(|i| i.total_rx_bytes > 0 || i.total_tx_bytes > 0)
            .collect();
        if active.is_empty() {
            active.extend(r.network_interfaces.first());
        }
        active.sort_by_key(|i| std::cmp::Reverse(i.total_rx_bytes + i.total_tx_bytes));
        let window = r.dashboard_window as f64;
        let active: Vec<_> = active
            .into_iter()
            .map(|i| {
                let (rx, tx) = r
                    .net_if_history
                    .get(&i.name)
                    .map(|(rb, tb)| (rb.window(window), tb.window(window)))
                    .unwrap_or_default();
                (i.clone(), rx, tx)
            })
            .collect();
        (r.language, r.network_unit, active)
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::bento_card(ui, &ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(lang, "network"))
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.add_space(12.0);
            ui.label(RichText::new(if is_en { "Download (RX)" } else { "Tải xuống (RX)" }).color(NET_RX_COLOR).size(theme::TYPE_META).strong());
            ui.label(RichText::new("|").color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
            ui.label(RichText::new(if is_en { "Upload (TX)" } else { "Tải lên (TX)" }).color(NET_TX_COLOR).size(theme::TYPE_META).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if is_en { "Details" } else { "Chi tiết" }).clicked() {
                    store.write().active_tab = ActiveTab::Network;
                }
            });
        });
        ui.add_space(8.0);

        if active_ifaces.is_empty() {
            ui.label(
                RichText::new(if is_en { "No network adapters active" } else { "Chưa có đường mạng hoạt động" })
                    .color(theme::text_secondary(&ctx))
                    .size(theme::TYPE_META),
            );
        } else {
            let inner_w = ui.available_width();
            let n_cols = if active_ifaces.len() == 1 {
                1
            } else if inner_w >= 640.0 {
                2
            } else {
                1
            };
            let n_gap = 10.0_f32;
            let n_w = (inner_w - n_gap * (n_cols - 1) as f32) / n_cols as f32;

            for chunk in active_ifaces.chunks(n_cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = n_gap;
                    for (iface, rx_s, tx_s) in chunk {
                        let max_v = rx_s
                            .iter()
                            .chain(tx_s.iter())
                            .map(|d| d.value)
                            .fold(0.0_f64, f64::max)
                            * 1.15;
                        let max_v = max_v.max(1024.0);

                        ui.allocate_ui(Vec2::new(n_w, 138.0), |ui| {
                            components::sub_card(ui, &ctx, n_w, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(trim_name(&iface.name, 30))
                                            .color(theme::text_primary(&ctx))
                                            .size(theme::TYPE_BODY)
                                            .strong(),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("TX {}", format_throughput(iface.tx_bytes_per_sec, net_unit)))
                                                .color(NET_TX_COLOR)
                                                .size(theme::TYPE_META)
                                                .strong(),
                                        );
                                        ui.label(
                                            RichText::new(format!("RX {}", format_throughput(iface.rx_bytes_per_sec, net_unit)))
                                                .color(NET_RX_COLOR)
                                                .size(theme::TYPE_META)
                                                .strong(),
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                components::dual_line_chart(
                                    ui,
                                    rx_s,
                                    NET_RX_COLOR,
                                    tx_s,
                                    NET_TX_COLOR,
                                    Vec2::new(ui.available_width(), 72.0),
                                    [
                                        &format_throughput(max_v, net_unit),
                                        &format_throughput(max_v / 2.0, net_unit),
                                        "0",
                                    ],
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{total} RX {} | {total} TX {}",
                                        format_bytes(iface.total_rx_bytes),
                                        format_bytes(iface.total_tx_bytes),
                                        total = if is_en { "Total" } else { "Tổng" }
                                    ))
                                    .color(theme::text_secondary(&ctx))
                                    .size(theme::TYPE_META),
                                );
                            });
                        });
                    }
                });
                ui.add_space(n_gap);
            }
        }
    });
}

/// Top 5 processes by CPU, GPU and RAM.
fn top_processes_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (lang, ram_total, total_procs, top_cpu, top_gpu, top_ram) = {
        let r = store.read();
        (
            r.language,
            r.system_info.ram_total_bytes,
            r.processes.len(),
            r.top_cpu.clone(),
            r.top_gpu.clone(),
            r.top_ram.clone(),
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    components::bento_card(ui, &ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if is_en { "Top Processes" } else { "Tiến trình tải cao" })
                    .color(theme::text_primary(&ctx))
                    .size(theme::TYPE_TITLE)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if is_en { "View all" } else { "Xem tất cả" }).clicked() {
                    store.write().active_tab = ActiveTab::Processes;
                }
            });
        });
        ui.add_space(8.0);

        let inner_w = ui.available_width();
        let p_cols = if inner_w >= 720.0 { 3 } else { 1 };
        let p_gap = 14.0_f32;
        let p_w = (inner_w - p_gap * (p_cols - 1) as f32) / p_cols as f32;

        let draw_proc_col = |ui: &mut Ui, title: &str, mode: u8, items: &[crate::utils::ProcessInfo]| {
            ui.set_width(p_w);
            ui.label(RichText::new(title).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY).strong());
            ui.add_space(4.0);
            if items.is_empty() {
                ui.label(
                    RichText::new(if is_en { "Sampling..." } else { "Đang lấy mẫu..." })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
                return;
            }
            for p in items {
                let (val_text, pct, col) = match mode {
                    0 => (
                        format!("{:.1}%", p.cpu_usage),
                        p.cpu_usage as f64,
                        theme::color_for_percent(p.cpu_usage as f64),
                    ),
                    1 => (
                        format!("{:.1}%", p.gpu_usage),
                        p.gpu_usage as f64,
                        theme::color_for_percent(p.gpu_usage as f64),
                    ),
                    _ => {
                        let rp = if ram_total > 0 {
                            (p.memory_bytes as f64 / ram_total as f64) * 100.0
                        } else {
                            0.0
                        };
                        (format_bytes(p.memory_bytes), rp, theme::color_for_percent(rp))
                    }
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(trim_name(&p.name, 22))
                            .color(theme::text_primary(&ctx))
                            .size(theme::TYPE_BODY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(val_text).color(col).size(theme::TYPE_BODY).strong());
                    });
                });
                components::flat_bar(ui, &ctx, pct, col, 3.0);
                ui.add_space(5.0);
            }
        };

        if p_cols == 3 {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = p_gap;
                ui.vertical(|ui| draw_proc_col(ui, "Top 5 CPU", 0, &top_cpu));
                ui.vertical(|ui| draw_proc_col(ui, "Top 5 GPU", 1, &top_gpu));
                ui.vertical(|ui| draw_proc_col(ui, "Top 5 RAM", 2, &top_ram));
            });
        } else {
            draw_proc_col(ui, "Top 5 CPU", 0, &top_cpu);
            ui.add_space(8.0);
            draw_proc_col(ui, "Top 5 GPU", 1, &top_gpu);
            ui.add_space(8.0);
            draw_proc_col(ui, "Top 5 RAM", 2, &top_ram);
        }

        ui.add_space(4.0);
        ui.label(
            RichText::new(if is_en {
                format!("Showing top 5 per resource out of {} running processes", total_procs)
            } else {
                format!("Hiển thị 5 tiến trình cao nhất mỗi mục trên tổng {} tiến trình", total_procs)
            })
            .color(theme::text_secondary(&ctx))
            .size(theme::TYPE_META),
        );
    });
}

/// Newest alerts and processes with growing memory. Draws nothing when there are none.
fn alerts_panel(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>, gap: f32) {
    let (lang, alerts, leaks) = {
        let r = store.read();
        let leak_count = if r.settings.alerts.memory_leaks { 5 } else { 0 };
        (
            r.language,
            r.alerts.iter().take(3).cloned().collect::<Vec<_>>(),
            r.leaks.iter().take(leak_count).cloned().collect::<Vec<_>>(),
        )
    };
    if alerts.is_empty() && leaks.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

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
        for alert in &alerts {
            let time = DateTime::from_timestamp(alert.ts, 0).map(|t| t.with_timezone(&Local));
            let time = time.map(|t| t.format(if t.date_naive() == today { "%H:%M" } else { "%d/%m %H:%M" }).to_string());
            ui.horizontal_wrapped(|ui| {
                ui.label(secondary(time.unwrap_or_default()));
                ui.label(primary(alert.title.clone()).strong());
                ui.label(primary(alert.message.clone()));
            });
        }

        if !leaks.is_empty() {
            if !alerts.is_empty() {
                ui.add_space(6.0);
            }
            ui.label(secondary(if is_en { "Memory keeps growing" } else { "Bộ nhớ tăng liên tục" }.to_string()).strong());
            for leak in &leaks {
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
    ui.add_space(gap);
}

/// Framed Dashboard organized into 6 clean dedicated frames:
/// Row 1: CPU + RAM | Row 2: GPU (1/3, vertical stack) + Disk (2/3, 2 cols)
/// Row 3: Network (per interface dual RX/TX) | Row 4: Top Processes (CPU/GPU/RAM top 5).
/// Recent alerts come first when there are any.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let gap = 12.0_f32;

    Frame::NONE
        .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 18 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                let total_w = ui.available_width();
                let is_side_by_side = total_w >= 860.0;

                alerts_panel(ui, store, gap);

                // ─── Row 1: CPU (left) + RAM (right) side by side ──────────────────
                if is_side_by_side {
                    let cpu_w = ((total_w - gap) * 0.62).floor();
                    let ram_w = total_w - gap - cpu_w;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(cpu_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| cpu_panel(ui, store),
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(ram_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| ram_panel(ui, store),
                        );
                    });
                } else {
                    cpu_panel(ui, store);
                    ui.add_space(gap);
                    ram_panel(ui, store);
                }

                ui.add_space(gap);

                // ─── Row 2: GPU (1/3 width, stacked vertically) + Disk (2/3 width, 2 cols) ──
                if is_side_by_side {
                    let gpu_w = ((total_w - gap) / 3.0).floor();
                    let disk_w = total_w - gap - gpu_w;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(gpu_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| gpu_panel(ui, store),
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(disk_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| disk_panel(ui, store),
                        );
                    });
                } else {
                    gpu_panel(ui, store);
                    ui.add_space(gap);
                    disk_panel(ui, store);
                }

                ui.add_space(gap);
                network_panel(ui, store);
                ui.add_space(gap);
                top_processes_panel(ui, store);
            });
        });
}
