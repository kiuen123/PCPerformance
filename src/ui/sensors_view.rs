use std::sync::Arc;
use eframe::egui::{self, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore};
use crate::collector::lhm_client::{health, DiskHealth, SensorSource, HOURS_PER_YEAR};
use crate::ui::translation::tr;
use crate::ui::{theme, components};

pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (snap, lang) = {
        let r = store.read();
        (r.lhm_sensors.clone(), r.language)
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.label(
                    RichText::new(tr(lang, "sensors_title"))
                        .color(theme::text_primary(&ctx))
                        .size(theme::TYPE_KPI)
                        .strong(),
                );
                let source_text = match snap.source {
                    SensorSource::ExternalWeb => tr(lang, "sensors_src_ext_web"),
                    SensorSource::ExternalNoWeb => tr(lang, "sensors_src_ext_noweb"),
                    SensorSource::Helper => tr(lang, "sensors_src_helper"),
                    SensorSource::HelperBlocked | SensorSource::None => tr(lang, "sensors_subtitle"),
                };
                ui.label(
                    RichText::new(source_text)
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
                ui.add_space(14.0);

                let has_any = !snap.fans.is_empty()
                    || !snap.voltages.is_empty()
                    || !snap.disks.is_empty()
                    || snap.memory_temp.is_some()
                    || snap.battery.is_some();

                if !has_any {
                    let empty_key = match snap.source {
                        SensorSource::ExternalNoWeb => "sensors_src_ext_noweb",
                        SensorSource::HelperBlocked => "sensors_blocked",
                        _ => "sensors_empty",
                    };
                    components::card(ui, &ctx, |ui| {
                        ui.label(
                            RichText::new(tr(lang, empty_key))
                                .color(theme::text_secondary(&ctx))
                                .size(theme::TYPE_BODY),
                        );
                    });
                    return;
                }

                if !snap.disks.is_empty() {
                    sensor_section(ui, &ctx, tr(lang, "sensors_smart"), tr(lang, "sensors_smart_sub"), |ui| {
                        for d in &snap.disks {
                            let (verdict, reasons) = health(d);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&d.name).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(verdict.label(is_en)).color(health_color(&ctx, verdict)).size(theme::TYPE_BODY).strong());
                                });
                            });
                            let mut parts = Vec::new();
                            if d.temp > 0.0 {
                                parts.push(format!("{:.0} °C", d.temp));
                            }
                            if let Some(life) = d.life_pct {
                                parts.push(format!("{}: {:.0}%", tr(lang, "sensors_life"), life));
                            }
                            if let Some(hours) = d.power_on_hours {
                                let years = hours / HOURS_PER_YEAR;
                                parts.push(if is_en {
                                    format!("Powered on: {hours:.0} h ({years:.1} years)")
                                } else {
                                    format!("Đã bật: {hours:.0} giờ ({years:.1} năm)")
                                });
                            }
                            if let Some(r) = d.total_read_gb {
                                parts.push(format!("{}: {:.0} GB", if is_en { "Read" } else { "Đã đọc" }, r));
                            }
                            if let Some(w) = d.total_written_gb {
                                parts.push(format!("{}: {:.0} GB", if is_en { "Written" } else { "Đã ghi" }, w));
                            }
                            if !parts.is_empty() {
                                ui.label(RichText::new(parts.join("   ")).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                            }
                            for reason in reasons {
                                ui.label(RichText::new(reason.text(is_en)).color(theme::text_primary(&ctx)).size(theme::TYPE_META));
                            }
                            ui.add_space(8.0);
                        }
                        let note = if is_en {
                            "The verdict is an estimate from what each drive reports. A drive can fail without warning, so keep backups."
                        } else {
                            "Đánh giá chỉ là ước tính từ số liệu ổ đĩa tự báo. Ổ có thể hỏng mà không báo trước, hãy luôn sao lưu dữ liệu."
                        };
                        ui.label(RichText::new(note).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                    });
                    ui.add_space(12.0);
                }

                let active_fans: Vec<_> = snap.fans.iter().filter(|f| f.rpm.round() > 0.0).collect();
                let hidden_fans = snap.fans.len() - active_fans.len();
                if !active_fans.is_empty() || hidden_fans > 0 {
                    sensor_section(ui, &ctx, tr(lang, "sensors_fans"), tr(lang, "sensors_fans_sub"), |ui| {
                        for f in &active_fans {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{} ({})", f.name, f.hardware)).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{:.0} RPM", f.rpm)).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                                });
                            });
                        }
                        if hidden_fans > 0 {
                            let hidden_msg = if is_en {
                                format!("{} fan header(s) hidden (0 RPM)", hidden_fans)
                            } else {
                                format!("Đang ẩn {} cổng quạt (0 RPM)", hidden_fans)
                            };
                            ui.label(RichText::new(hidden_msg).color(theme::text_secondary(&ctx)).size(theme::TYPE_META));
                        }
                    });
                    ui.add_space(12.0);
                }

                if snap.memory_temp.is_some() || snap.battery.is_some() {
                    sensor_section(ui, &ctx, tr(lang, "sensors_misc"), tr(lang, "sensors_misc_sub"), |ui| {
                        if let Some(mt) = snap.memory_temp {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tr(lang, "sensors_ram_temp")).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{:.1} °C", mt)).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                                });
                            });
                        }
                        if let Some(ref bat) = snap.battery {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&bat.name).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let mut parts = Vec::new();
                                    if let Some(pct) = bat.charge_pct {
                                        parts.push(format!("{:.0}%", pct));
                                    }
                                    if let Some(w) = bat.charge_rate_w {
                                        parts.push(format!("{:.1} W", w));
                                    }
                                    if let Some(v) = bat.voltage_v {
                                        parts.push(format!("{:.2} V", v));
                                    }
                                    ui.label(RichText::new(parts.join("   ")).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY).strong());
                                });
                            });
                        }
                    });
                    ui.add_space(12.0);
                }

                if !snap.voltages.is_empty() {
                    sensor_section(ui, &ctx, tr(lang, "sensors_voltages"), tr(lang, "sensors_voltages_sub"), |ui| {
                        let cols = if ui.available_width() >= 640.0 { 2 } else { 1 };
                        let col_w = (ui.available_width() - 20.0 * (cols - 1) as f32) / cols as f32;
                        for chunk in snap.voltages.chunks(cols) {
                            ui.horizontal(|ui| {
                                for (idx, v) in chunk.iter().enumerate() {
                                    ui.allocate_ui(egui::vec2(col_w, 20.0), |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(&v.name).color(theme::text_primary(&ctx)).size(theme::TYPE_BODY));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(format!("{:.3} V", v.volts)).color(theme::text_secondary(&ctx)).size(theme::TYPE_BODY));
                                            });
                                        });
                                    });
                                    if idx < chunk.len() - 1 {
                                        ui.add_space(20.0);
                                    }
                                }
                            });
                        }
                    });
                }
            });
        });
}

fn health_color(ctx: &egui::Context, verdict: DiskHealth) -> egui::Color32 {
    // Same green / amber / red as the load colours.
    match verdict {
        DiskHealth::Unknown => theme::text_secondary(ctx),
        DiskHealth::Good => theme::color_for_percent(0.0),
        DiskHealth::Attention => theme::color_for_percent(50.0),
        DiskHealth::ReplaceSoon => theme::color_for_percent(100.0),
    }
}

fn sensor_section(
    ui: &mut Ui,
    ctx: &egui::Context,
    title: &str,
    subtitle: &str,
    content: impl FnOnce(&mut Ui),
) {
    components::card(ui, ctx, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).color(theme::text_primary(ctx)).size(theme::TYPE_TITLE).strong());
            ui.label(RichText::new(subtitle).color(theme::text_secondary(ctx)).size(theme::TYPE_META));
            ui.add_space(10.0);
            content(ui);
        });
    });
}
