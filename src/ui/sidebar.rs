/// Task Manager / Argus inspired navigation rail with live embedded sparklines.

use std::sync::Arc;
use eframe::egui::{self, CornerRadius, Pos2, Rect, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{ActiveTab, AppLanguage, MetricStore};
use crate::buffer::RingBuffer;
use crate::ui::translation::tr;
use crate::ui::{theme, widgets};
use crate::utils::{format_throughput, DataPoint};

pub fn render_sidebar(ui: &mut egui::Ui, store: &Arc<RwLock<MetricStore>>) {
    let (
        active_tab,
        lang,
        collapsed,
        cpu_buf,
        cpu_pct,
        ram_buf,
        ram_pct,
        gpu_buf,
        gpu_pct,
        disk_buf,
        disk_pct,
        net_buf,
        net_rx,
        net_unit,
        hostname,
        os_name,
    ) = {
        let r = store.read();
        (
            r.active_tab,
            r.language,
            r.sidebar_collapsed,
            r.cpu_total.clone(),
            r.cpu_total.last().map(|d| d.value).unwrap_or(0.0),
            r.ram_percent.clone(),
            r.ram_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.gpu_usage.first().cloned(),
            r.gpu_usage.first().and_then(|b| b.last().map(|d| d.value)).unwrap_or(0.0),
            r.disk_percent.clone(),
            r.disk_percent.last().map(|d| d.value).unwrap_or(0.0),
            r.net_rx.clone(),
            r.net_rx.last().map(|d| d.value).unwrap_or(0.0),
            r.network_unit,
            r.system_info.hostname.clone(),
            r.system_info.os_name.clone(),
        )
    };
    let ctx = ui.ctx().clone();

    ui.painter()
        .rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::sidebar(&ctx));

    ui.vertical(|ui| {
        ui.add_space(14.0);

        if collapsed {
            ui.vertical_centered(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("PC")
                                .size(theme::TYPE_BODY)
                                .color(theme::COLOR_ACCENT)
                                .strong(),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    store.write().sidebar_collapsed = false;
                }
            });
        } else {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("PC Monitor")
                                .size(theme::TYPE_TITLE)
                                .color(theme::text_primary(&ctx))
                                .strong(),
                        )
                        .frame(false),
                    )
                    .on_hover_text(if lang == AppLanguage::English {
                        "Click to collapse"
                    } else {
                        "Nhấn để thu gọn"
                    })
                    .clicked()
                {
                    store.write().sidebar_collapsed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(if lang == AppLanguage::English {
                        "Live performance monitor"
                    } else {
                        "Giám sát hiệu năng trực tiếp"
                    })
                    .size(theme::TYPE_META)
                    .color(theme::text_secondary(&ctx)),
                );
            });
        }

        ui.add_space(14.0);

        // Overview item
        if render_text_nav(ui, &ctx, "OV", tr(lang, "dashboard"), active_tab == ActiveTab::Dashboard, collapsed) {
            store.write().active_tab = ActiveTab::Dashboard;
        }
        ui.add_space(6.0);

        // Live sparkline performance items (Windows 11 Task Manager style)
        if render_spark_nav(ui, &ctx, "CP", tr(lang, "cpu"), &format!("{:.0}%", cpu_pct), theme::color_for_percent(cpu_pct), &cpu_buf, Some((0.0, 100.0)), theme::COLOR_ACCENT, active_tab == ActiveTab::Cpu, collapsed) {
            store.write().active_tab = ActiveTab::Cpu;
        }
        if render_spark_nav(ui, &ctx, "RM", tr(lang, "memory"), &format!("{:.0}%", ram_pct), theme::color_for_percent(ram_pct), &ram_buf, Some((0.0, 100.0)), theme::COLOR_ACCENT_VIOLET, active_tab == ActiveTab::Memory, collapsed) {
            store.write().active_tab = ActiveTab::Memory;
        }
        if let Some(ref gb) = gpu_buf {
            if render_spark_nav(ui, &ctx, "GP", tr(lang, "gpu"), &format!("{:.0}%", gpu_pct), theme::color_for_percent(gpu_pct), gb, Some((0.0, 100.0)), theme::COLOR_ACCENT, active_tab == ActiveTab::Gpu, collapsed) {
                store.write().active_tab = ActiveTab::Gpu;
            }
        } else if render_text_nav(ui, &ctx, "GP", tr(lang, "gpu"), active_tab == ActiveTab::Gpu, collapsed) {
            store.write().active_tab = ActiveTab::Gpu;
        }
        if render_spark_nav(ui, &ctx, "DK", tr(lang, "disk"), &format!("{:.0}%", disk_pct), theme::color_for_percent(disk_pct), &disk_buf, Some((0.0, 100.0)), theme::COLOR_ACCENT_SOFT, active_tab == ActiveTab::Disk, collapsed) {
            store.write().active_tab = ActiveTab::Disk;
        }
        if render_spark_nav(ui, &ctx, "NT", tr(lang, "network"), &format_throughput(net_rx, net_unit), theme::text_primary(&ctx), &net_buf, None, theme::COLOR_ACCENT_VIOLET, active_tab == ActiveTab::Network, collapsed) {
            store.write().active_tab = ActiveTab::Network;
        }

        ui.add_space(10.0);

        // Management items
        for (code, key, tab) in [
            ("PR", "processes", ActiveTab::Processes),
            ("HS", "history", ActiveTab::History),
            ("SN", "sensors", ActiveTab::Sensors),
            ("TL", "tools", ActiveTab::Tools),
            ("ST", "settings", ActiveTab::Settings),
        ] {
            if render_text_nav(ui, &ctx, code, tr(lang, key), active_tab == tab, collapsed) {
                store.write().active_tab = tab;
            }
        }

        if !collapsed {
            let remaining = ui.available_height();
            let footer_h = 56.0_f32;
            if remaining > footer_h {
                ui.add_space(remaining - footer_h);
            }
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new(hostname)
                            .size(theme::TYPE_BODY)
                            .color(theme::text_primary(&ctx))
                            .strong(),
                    );
                    ui.label(
                        egui::RichText::new(os_name)
                            .size(theme::TYPE_META)
                            .color(theme::text_secondary(&ctx)),
                    );
                });
            });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_spark_nav(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    code: &str,
    label: &str,
    value: &str,
    value_color: egui::Color32,
    buf: &RingBuffer<DataPoint>,
    y_bounds: Option<(f64, f64)>,
    color: egui::Color32,
    is_active: bool,
    collapsed: bool,
) -> bool {
    if collapsed {
        return render_text_nav(ui, ctx, code, label, is_active, true);
    }

    let size = Vec2::new(ui.available_width() - 12.0, 44.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let rect = rect.translate(Vec2::new(6.0, 0.0));
    let painter = ui.painter();

    if is_active {
        painter.rect_filled(rect, CornerRadius::same(6), theme::active_color(ctx));
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 9.0), Vec2::new(3.0, rect.height() - 18.0)),
            CornerRadius::same(2),
            theme::COLOR_ACCENT,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), theme::hover_color(ctx));
    }

    // Mini live filled area sparkline on left
    let spark_rect = Rect::from_min_size(Pos2::new(rect.left() + 10.0, rect.top() + 8.0), Vec2::new(54.0, 28.0));
    widgets::paint_mini_area_in_rect(painter, spark_rect, buf, color, theme::track_color(ctx), y_bounds);

    // Label + live value on right
    let title_galley = painter.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(theme::TYPE_BODY),
        if is_active { theme::text_primary(ctx) } else { theme::text_secondary(ctx) },
    );
    let val_galley = painter.layout_no_wrap(
        value.to_string(),
        egui::FontId::proportional(theme::TYPE_META),
        value_color,
    );
    let tx = spark_rect.right() + 10.0;
    painter.galley(Pos2::new(tx, rect.top() + 7.0), title_galley, theme::text_primary(ctx));
    painter.galley(Pos2::new(tx, rect.top() + 24.0), val_galley, value_color);

    response.clicked()
}

fn render_text_nav(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    code: &str,
    label: &str,
    is_active: bool,
    collapsed: bool,
) -> bool {
    let size = Vec2::new(ui.available_width() - 12.0, 32.0);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    let rect = rect.translate(Vec2::new(6.0, 0.0));
    if collapsed {
        response = response.on_hover_text(label);
    }

    let painter = ui.painter();
    if is_active {
        painter.rect_filled(rect, CornerRadius::same(6), theme::active_color(ctx));
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 7.0), Vec2::new(3.0, rect.height() - 14.0)),
            CornerRadius::same(2),
            theme::COLOR_ACCENT,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), theme::hover_color(ctx));
    }

    let text = if collapsed { code } else { label };
    let color = if is_active || response.hovered() {
        theme::text_primary(ctx)
    } else {
        theme::text_secondary(ctx)
    };
    let galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(theme::TYPE_BODY), color);
    let pos = if collapsed {
        Pos2::new(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0)
    } else {
        Pos2::new(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0)
    };
    painter.galley(pos, galley, color);
    response.clicked()
}
