use std::sync::Arc;
use eframe::egui::{self, Color32, CornerRadius, Frame, Pos2, Rect, RichText, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{ActiveTab, AppLanguage, MetricStore};
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_bytes, format_frequency, format_temperature, format_throughput};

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

/// Choose balanced column count so many-core CPUs wrap neatly into 2, 3, or 4 even rows.
fn core_grid_dims(count: usize, avail_w: f32) -> (usize, usize) {
    if count == 0 {
        return (1, 0);
    }
    let cols = if count <= 10 {
        count
    } else if count <= 16 {
        if avail_w >= 760.0 { count } else { (count + 1) / 2 }
    } else if count <= 32 {
        // e.g. 28 threads -> 14 x 2 rows
        (count + 1) / 2
    } else if count <= 64 {
        // e.g. 48 threads -> 16 x 3 rows
        (count + 2) / 3
    } else {
        (count + 3) / 4
    };
    let rows = (count + cols - 1) / cols;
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

/// Framed Dashboard organized into 6 clean dedicated frames:
/// Row 1: CPU + RAM | Row 2: GPU (1/3, vertical stack) + Disk (2/3, 2 cols)
/// Row 3: Network (per interface dual RX/TX) | Row 4: Top Processes (CPU/GPU/RAM top 5).
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (
        cpu_name,
        cpu_pct,
        cpu_freq,
        cpu_temp,
        cpu_power,
        cpu_buf,
        core_vals,
        ram_pct,
        ram_used,
        ram_total,
        ram_avail,
        swap_used,
        swap_total,
        commit_used,
        commit_total,
        ram_buf,
        gpu_infos,
        gpu_usages,
        gpu_temps,
        gpu_vram_used,
        gpu_shared_used,
        gpu_powers,
        gpu_clocks,
        gpu_fans,
        disks,
        disk_history,
        net_ifaces,
        net_if_hist,
        net_unit,
        lang,
        window,
        top_cpu,
        top_gpu,
        top_ram,
        total_procs,
    ) = {
        let r = store.read();
        let all_procs = &r.processes;

        let mut tc = all_procs.clone();
        tc.sort_by(|a, b| b.cpu_usage.partial_cmp(&a.cpu_usage).unwrap_or(std::cmp::Ordering::Equal));
        tc.truncate(5);

        let mut tg = all_procs.clone();
        tg.sort_by(|a, b| b.gpu_usage.partial_cmp(&a.gpu_usage).unwrap_or(std::cmp::Ordering::Equal));
        tg.truncate(5);

        let mut tr_p = all_procs.clone();
        tr_p.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
        tr_p.truncate(5);

        let core_vals: Vec<f64> = r
            .cpu_per_core
            .iter()
            .map(|b| b.last().map(|d| d.value).unwrap_or(0.0))
            .collect();

        (
            r.system_info.cpu_name.clone(),
            r.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_frequency.last().map(|d| d.value as u64).unwrap_or(0),
            r.cpu_temp.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_power.last().map(|d| d.value).unwrap_or(0.0),
            r.cpu_total.clone(),
            core_vals,
            r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.ram_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.system_info.ram_total_bytes,
            r.ram_available_bytes,
            r.swap_used.last().map(|d| d.value as u64).unwrap_or(0),
            r.swap_total_bytes,
            r.commit_used_bytes,
            r.commit_total_bytes,
            r.ram_percent.clone(),
            r.system_info.gpus.clone(),
            r.gpu_usage.clone(),
            r.gpu_temp.clone(),
            r.gpu_vram_used.clone(),
            r.gpu_shared_used.clone(),
            r.gpu_power.clone(),
            r.gpu_clock.clone(),
            r.gpu_fan.clone(),
            r.disks.clone(),
            r.disk_history.clone(),
            r.network_interfaces.clone(),
            r.net_if_history.clone(),
            r.network_unit,
            r.language,
            r.dashboard_window,
            tc,
            tg,
            tr_p,
            all_procs.len(),
        )
    };

    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;
    let gap = 12.0_f32;

    Frame::NONE
        .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 18 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                let total_w = ui.available_width();

                // ─── Row 1: CPU (left) + RAM (right) side by side ──────────────────
                let cpu_all = cpu_buf.to_vec();
                let cpu_slice = &cpu_all[cpu_all.len().saturating_sub(window)..];

                let ram_all = ram_buf.to_vec();
                let ram_slice = &ram_all[ram_all.len().saturating_sub(window)..];

                let ram_chart_h = 82.0_f32;

                let render_cpu_frame = |ui: &mut Ui| {
                    widgets::bento_card(ui, &ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "CPU | {}",
                                        if cpu_name.is_empty() { "Processor" } else { cpu_name.as_str() }
                                    ))
                                    .color(theme::text_primary(&ctx))
                                    .size(theme::TYPE_TITLE)
                                    .strong(),
                                );
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if cpu_temp > 0.0 {
                                        ui.label(
                                            RichText::new(format_temperature(cpu_temp))
                                                .color(temp_safety_color(cpu_temp))
                                                .size(theme::TYPE_BODY)
                                                .strong(),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format_frequency(cpu_freq))
                                            .color(theme::text_primary(&ctx))
                                            .size(theme::TYPE_BODY),
                                    );
                                    if cpu_power > 0.0 {
                                        ui.label(
                                            RichText::new(format!("{:.1} W", cpu_power))
                                                .color(theme::text_secondary(&ctx))
                                                .size(theme::TYPE_BODY),
                                        );
                                    }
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
                        widgets::labeled_area_chart(
                            ui,
                            cpu_slice,
                            theme::COLOR_ACCENT,
                            Vec2::new(ui.available_width(), 120.0),
                            Some((0.0, 100.0)),
                            "100%",
                            "50%",
                            "0%",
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
                };

                let render_ram_frame = |ui: &mut Ui| {
                    widgets::bento_card(ui, &ctx, |ui| {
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
                        widgets::labeled_area_chart(
                            ui,
                            ram_slice,
                            theme::COLOR_ACCENT_VIOLET,
                            Vec2::new(ui.available_width(), ram_chart_h),
                            Some((0.0, 100.0)),
                            "100%",
                            "50%",
                            "0%",
                        );
                        ui.add_space(8.0);
                        widgets::flat_bar(ui, &ctx, ram_pct, theme::color_for_percent(ram_pct), 4.0);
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
                                widgets::flat_bar(ui, &ctx, swap_pct, theme::color_for_percent(swap_pct), 3.0);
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
                                        RichText::new("Committed")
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
                                widgets::flat_bar(ui, &ctx, commit_pct, theme::color_for_percent(commit_pct), 3.0);
                                let commit_val = if commit_total > 0 {
                                    format!("{} / {}", format_bytes(commit_used), format_bytes(commit_total))
                                } else {
                                    "N/A".to_string()
                                };
                                ui.label(RichText::new(commit_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                            });
                        });
                    });
                };

                if total_w >= 860.0 {
                    let cpu_w = ((total_w - gap) * 0.62).floor();
                    let ram_w = total_w - gap - cpu_w;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(cpu_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            render_cpu_frame,
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(ram_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            render_ram_frame,
                        );
                    });
                } else {
                    render_cpu_frame(ui);
                    ui.add_space(gap);
                    render_ram_frame(ui);
                }

                ui.add_space(gap);

                // ─── Row 2: GPU (1/3 width, stacked vertically) + Disk (2/3 width, 2 cols) ──
                let d_gap = 10.0_f32;
                let g_gap = 10.0_f32;
                let is_side_by_side = total_w >= 860.0;
                let gpu_w = if is_side_by_side {
                    ((total_w - gap) / 3.0).floor()
                } else {
                    total_w
                };
                let disk_w = if is_side_by_side {
                    total_w - gap - gpu_w
                } else {
                    total_w
                };
                let gpu_chart_h = 68.0_f32;

                let render_gpu_frame = |ui: &mut Ui| {
                    widgets::bento_card(ui, &ctx, |ui| {
                        if gpu_infos.is_empty() {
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
                            if gpu_infos.len() > 1 {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, "gpu"))
                                            .color(theme::text_primary(&ctx))
                                            .size(theme::TYPE_TITLE)
                                            .strong(),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("{} GPU", gpu_infos.len()))
                                                .color(theme::text_secondary(&ctx))
                                                .size(theme::TYPE_META),
                                        );
                                    });
                                });
                                ui.add_space(6.0);
                            }

                            for gi in 0..gpu_infos.len() {
                                let ginfo = &gpu_infos[gi];
                                let g_pct = gpu_usages.get(gi).and_then(|b| b.last().map(|d| d.value)).unwrap_or(0.0);
                                let g_temp = gpu_temps.get(gi).and_then(|b| b.last().map(|d| d.value)).unwrap_or(0.0);
                                let g_vram = gpu_vram_used.get(gi).and_then(|b| b.last().map(|d| d.value as u64)).unwrap_or(0);
                                let g_shared_used = gpu_shared_used.get(gi).copied().unwrap_or(0);
                                let g_shared_total = ginfo.shared_ram_total_bytes;
                                let g_pow_mw = gpu_powers.get(gi).and_then(|b| b.last().map(|d| d.value)).unwrap_or(0.0);
                                let g_clk = gpu_clocks.get(gi).and_then(|b| b.last().map(|d| d.value as u64)).unwrap_or(0);
                                let g_fan = gpu_fans.get(gi).and_then(|b| b.last().map(|d| d.value)).unwrap_or(0.0);
                                let g_all = gpu_usages.get(gi).map(|b| b.to_vec()).unwrap_or_default();
                                let g_slice = &g_all[g_all.len().saturating_sub(window)..];

                                let draw_gpu_inner = |ui: &mut Ui| {
                                    let avail_g = ui.available_width();
                                    let max_name_chars = ((avail_g - 80.0) / 7.2).floor().max(12.0) as usize;
                                    let g_title = trim_name(&format!("GPU {} | {}", gi, ginfo.name), max_name_chars);

                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(g_title)
                                                .color(theme::text_primary(&ctx))
                                                .size(if gpu_infos.len() == 1 { theme::TYPE_TITLE } else { theme::TYPE_BODY })
                                                .strong(),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!("{:.1}%", g_pct))
                                                    .color(theme::color_for_percent(g_pct))
                                                    .size(if gpu_infos.len() == 1 { theme::TYPE_KPI } else { theme::TYPE_TITLE })
                                                    .strong(),
                                            );
                                        });
                                    });

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if g_temp > 0.0 {
                                            ui.label(
                                                RichText::new(format_temperature(g_temp))
                                                    .color(temp_safety_color(g_temp))
                                                    .size(theme::TYPE_BODY)
                                                    .strong(),
                                            );
                                        }
                                        if g_clk > 0 {
                                            ui.label(
                                                RichText::new(format!("{} MHz", g_clk))
                                                    .color(theme::text_primary(&ctx))
                                                    .size(theme::TYPE_BODY),
                                            );
                                        }
                                        if g_pow_mw > 0.0 {
                                            ui.label(
                                                RichText::new(format!("{:.0} W", g_pow_mw / 1000.0))
                                                    .color(theme::text_secondary(&ctx))
                                                    .size(theme::TYPE_BODY),
                                            );
                                        }
                                        if g_fan > 0.0 {
                                            ui.label(
                                                RichText::new(format!("Fan {:.0}%", g_fan))
                                                    .color(theme::text_secondary(&ctx))
                                                    .size(theme::TYPE_META),
                                            );
                                        }
                                    });

                                    ui.add_space(4.0);
                                    widgets::labeled_area_chart(
                                        ui,
                                        g_slice,
                                        theme::COLOR_ACCENT,
                                        Vec2::new(ui.available_width(), gpu_chart_h),
                                        Some((0.0, 100.0)),
                                        "100%",
                                        "50%",
                                        "0%",
                                    );
                                    ui.add_space(6.0);

                                    let vram_pct = if ginfo.vram_total_bytes > 0 {
                                        (g_vram as f64 / ginfo.vram_total_bytes as f64) * 100.0
                                    } else {
                                        0.0
                                    };
                                    let shared_pct = if g_shared_total > 0 {
                                        (g_shared_used as f64 / g_shared_total as f64) * 100.0
                                    } else {
                                        0.0
                                    };
                                    // VRAM & Shared RAM always on 1 row split into 2 equal columns
                                    let mem_w = ui.available_width();
                                    let m_gap = 12.0_f32;
                                    let half_m = ((mem_w - m_gap) / 2.0).max(70.0);
                                    let vram_col = theme::color_for_percent(vram_pct);
                                    let shared_col = theme::color_for_percent(shared_pct);
                                    let vram_val = format!("{} / {}", format_bytes(g_vram), format_bytes(ginfo.vram_total_bytes));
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
                                                    ui.label(RichText::new(format!("{:.0}%", vram_pct)).color(vram_col).size(theme::TYPE_META).strong());
                                                });
                                            });
                                            widgets::flat_bar(ui, &ctx, vram_pct, vram_col, 4.0);
                                            ui.label(RichText::new(vram_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                                        });
                                        ui.vertical(|ui| {
                                            ui.set_width(half_m);
                                            ui.spacing_mut().item_spacing.y = 3.0;
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("Shared RAM")
                                                        .color(theme::text_secondary(&ctx))
                                                        .size(theme::TYPE_META)
                                                        .strong(),
                                                );
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    ui.label(RichText::new(format!("{:.0}%", shared_pct)).color(shared_col).size(theme::TYPE_META).strong());
                                                });
                                            });
                                            widgets::flat_bar(ui, &ctx, shared_pct, shared_col, 4.0);
                                            ui.label(RichText::new(shared_val).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                                        });
                                    });
                                };

                                if gpu_infos.len() == 1 {
                                    ui.vertical(|ui| {
                                        ui.set_width(inner_w);
                                        draw_gpu_inner(ui);
                                    });
                                } else {
                                    widgets::sub_card(ui, &ctx, inner_w, draw_gpu_inner);
                                    if gi + 1 < gpu_infos.len() {
                                        ui.add_space(g_gap);
                                    }
                                }
                            }
                        }
                    });
                };

                let render_disk_frame = |ui: &mut Ui| {
                    widgets::bento_card(ui, &ctx, |ui| {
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
                                        let active_pct = d.active_time_pct.unwrap_or(0.0);
                                        let raw_title = match &d.drive_letter {
                                            Some(letter) if !d.name.is_empty() && d.name != d.mount_point => {
                                                format!("{} {} ({})", letter, d.name, d.disk_type)
                                            }
                                            Some(letter) => format!("{} ({})", letter, d.disk_type),
                                            None => format!("{} ({})", d.name, d.disk_type),
                                        };
                                        let title = trim_name(&raw_title, max_title_chars);
                                        let hist_all = disk_history.get(di).map(|b| b.to_vec()).unwrap_or_default();
                                        let hist_s = &hist_all[hist_all.len().saturating_sub(window)..];

                                        ui.allocate_ui_with_layout(
                                            Vec2::new(d_w, 0.0),
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                let active_col = theme::color_for_percent(active_pct);
                                                let cap_col = theme::color_for_percent(cap_pct);
                                                widgets::sub_card(ui, &ctx, d_w, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(title)
                                                                .color(theme::text_primary(&ctx))
                                                                .size(theme::TYPE_BODY)
                                                                .strong(),
                                                        );
                                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                            ui.label(
                                                                RichText::new(format!("{:.0}%", active_pct))
                                                                    .color(active_col)
                                                                    .size(theme::TYPE_BODY)
                                                                    .strong(),
                                                            );
                                                        });
                                                    });
                                                    ui.add_space(4.0);
                                                    widgets::labeled_area_chart(
                                                        ui,
                                                        hist_s,
                                                        theme::COLOR_ACCENT_SOFT,
                                                        Vec2::new(ui.available_width(), 54.0),
                                                        Some((0.0, 100.0)),
                                                        "100%",
                                                        "50%",
                                                        "0%",
                                                    );
                                                    ui.add_space(6.0);
                                                    widgets::flat_bar(ui, &ctx, cap_pct, cap_col, 3.0);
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
                };

                if is_side_by_side {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.allocate_ui_with_layout(
                            Vec2::new(gpu_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            render_gpu_frame,
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(disk_w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            render_disk_frame,
                        );
                    });
                } else {
                    render_gpu_frame(ui);
                    ui.add_space(gap);
                    render_disk_frame(ui);
                }

                ui.add_space(gap);

                // ─── Frame 5: Network (per-interface dual RX/TX chart) ────────────
                widgets::bento_card(ui, &ctx, |ui| {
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

                    let mut active_ifaces: Vec<_> = net_ifaces
                        .iter()
                        .filter(|i| i.total_rx_bytes > 0 || i.total_tx_bytes > 0)
                        .collect();
                    if active_ifaces.is_empty() && !net_ifaces.is_empty() {
                        active_ifaces.push(&net_ifaces[0]);
                    }
                    active_ifaces.sort_by(|a, b| {
                        (b.total_rx_bytes + b.total_tx_bytes).cmp(&(a.total_rx_bytes + a.total_tx_bytes))
                    });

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
                                for iface in chunk {
                                    let (rx_all, tx_all) = if let Some((rb, tb)) = net_if_hist.get(&iface.name) {
                                        (rb.to_vec(), tb.to_vec())
                                    } else {
                                        (Vec::new(), Vec::new())
                                    };
                                    let rx_s = &rx_all[rx_all.len().saturating_sub(window)..];
                                    let tx_s = &tx_all[tx_all.len().saturating_sub(window)..];
                                    let max_v = rx_s
                                        .iter()
                                        .chain(tx_s.iter())
                                        .map(|d| d.value)
                                        .fold(0.0_f64, f64::max)
                                        * 1.15;
                                    let max_v = max_v.max(1024.0);

                                    ui.allocate_ui(Vec2::new(n_w, 138.0), |ui| {
                                        widgets::sub_card(ui, &ctx, n_w, |ui| {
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
                                            widgets::dual_line_chart(
                                                ui,
                                                rx_s,
                                                NET_RX_COLOR,
                                                tx_s,
                                                NET_TX_COLOR,
                                                Vec2::new(ui.available_width(), 72.0),
                                                &format_throughput(max_v, net_unit),
                                                &format_throughput(max_v / 2.0, net_unit),
                                                "0",
                                            );
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(format!(
                                                    "Total RX {} | Total TX {}",
                                                    format_bytes(iface.total_rx_bytes),
                                                    format_bytes(iface.total_tx_bytes)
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

                ui.add_space(gap);

                // ─── Frame 6: Top Processes (CPU / GPU / RAM Top 5 each) ───────────
                widgets::bento_card(ui, &ctx, |ui| {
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
                            widgets::flat_bar(ui, &ctx, pct, col, 3.0);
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
            });
        });
}
