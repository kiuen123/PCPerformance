use std::collections::HashMap;
use std::sync::Arc;
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{MetricStore, ProcessSortColumn};
use crate::ui::theme;
use crate::ui::translation::tr;
use crate::utils::{format_bytes, ProcessAction, ProcessInfo, ProcessPriority};

/// Build a flattened parent-child tree order with indentation depth.
fn build_tree_order(procs: &[ProcessInfo]) -> Vec<(usize, ProcessInfo)> {
    let by_pid: HashMap<u32, &ProcessInfo> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<&ProcessInfo>> = HashMap::new();
    let mut roots: Vec<&ProcessInfo> = Vec::new();

    for p in procs {
        match p.parent_pid {
            Some(ppid) if by_pid.contains_key(&ppid) && ppid != p.pid => {
                children.entry(ppid).or_default().push(p);
            }
            _ => roots.push(p),
        }
    }

    let mut out = Vec::with_capacity(procs.len());
    let mut stack: Vec<(usize, &ProcessInfo)> = roots.into_iter().rev().map(|p| (0, p)).collect();
    while let Some((depth, node)) = stack.pop() {
        out.push((depth, node.clone()));
        if let Some(ch) = children.get(&node.pid) {
            for &c in ch.iter().rev() {
                stack.push((depth + 1, c));
            }
        }
    }
    out
}

/// Render the Process list tab with search, tree view, virtual scrolling, and actions.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (processes, sort_col, sort_asc, lang, mut search, mut tree_view) = {
        let r_store = store.read();
        (
            r_store.processes.clone(),
            r_store.process_sort_column,
            r_store.process_sort_ascending,
            r_store.language,
            r_store.process_search.clone(),
            r_store.process_tree_view,
        )
    };
    let ctx = ui.ctx().clone();

    Frame::NONE
        .inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 16 })
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} ({})", tr(lang, "running_processes"), processes.len()))
                            .color(theme::text_primary(&ctx))
                            .strong()
                            .size(theme::TYPE_KPI),
                    );
                    ui.add_space(12.0);
                    let search_changed = ui
                        .add(
                            egui::TextEdit::singleline(&mut search)
                                .desired_width(220.0)
                                .hint_text(tr(lang, "search_hint")),
                        )
                        .changed();
                    if search_changed {
                        store.write().process_search = search.clone();
                    }

                    if ui.checkbox(&mut tree_view, tr(lang, "tree_view")).changed() {
                        store.write().process_tree_view = tree_view;
                    }
                });
                ui.label(
                    RichText::new("Right-click a row for End Task, End Tree, Priority, or Open Location")
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
                ui.add_space(10.0);

                let scroll_bar_w = ui.spacing().scroll.bar_width;
                let total_width = ui.available_width() - scroll_bar_w - 4.0;
                let spacing = ui.spacing().item_spacing.x;
                let row_padding = 8.0;
                let total_content_width = total_width - 2.0 * row_padding;

                let pid_w = 70.0;
                let cpu_w = 75.0;
                let mem_w = 90.0;
                let name_w = (total_content_width - pid_w - cpu_w - mem_w - 3.0 * spacing).max(100.0);

                // Table Header
                Frame::NONE
                    .fill(theme::surface(&ctx))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let col_specs = [
                                (ProcessSortColumn::Pid, pid_w, tr(lang, "pid")),
                                (ProcessSortColumn::Name, name_w, tr(lang, "process_name")),
                                (ProcessSortColumn::Cpu, cpu_w, tr(lang, "cpu_pct")),
                                (ProcessSortColumn::Memory, mem_w, tr(lang, "memory")),
                            ];

                            for (col, col_width, label) in col_specs {
                                let is_active = col == sort_col;
                                let dir = if is_active {
                                    if sort_asc { " ▲" } else { " ▼" }
                                } else {
                                    ""
                                };
                                let header_text = format!("{}{}", label, dir);
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(col_width, 24.0), egui::Sense::click());
                                if response.clicked() {
                                    let mut w_store = store.write();
                                    if w_store.process_sort_column == col {
                                        w_store.process_sort_ascending = !w_store.process_sort_ascending;
                                    } else {
                                        w_store.process_sort_column = col;
                                        w_store.process_sort_ascending = false;
                                    }
                                }
                                if response.hovered() {
                                    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::hover_color(&ctx));
                                }
                                let text_color = if is_active {
                                    theme::accent_color()
                                } else if response.hovered() {
                                    theme::text_primary(&ctx)
                                } else {
                                    theme::text_secondary(&ctx)
                                };
                                let galley = ui.painter().layout_no_wrap(
                                    header_text,
                                    egui::FontId::proportional(theme::TYPE_BODY),
                                    text_color,
                                );
                                let text_pos = match col {
                                    ProcessSortColumn::Pid | ProcessSortColumn::Name => {
                                        egui::pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0)
                                    }
                                    ProcessSortColumn::Cpu | ProcessSortColumn::Memory => {
                                        egui::pos2(rect.right() - galley.size().x - 4.0, rect.center().y - galley.size().y / 2.0)
                                    }
                                };
                                ui.painter().galley(text_pos, galley, text_color);
                            }
                        });
                    });

                ui.add_space(4.0);

                // Filter & optional tree ordering
                let q = search.trim().to_lowercase();
                let ordered: Vec<(usize, ProcessInfo)> = if tree_view && q.is_empty() {
                    build_tree_order(&processes)
                } else {
                    processes
                        .into_iter()
                        .filter(|p| {
                            q.is_empty()
                                || p.name.to_lowercase().contains(&q)
                                || p.pid.to_string().contains(&q)
                        })
                        .map(|p| (0, p))
                        .collect()
                };

                let mut queued_action: Option<ProcessAction> = None;
                let row_height = 28.0;

                ScrollArea::vertical().show_rows(ui, row_height, ordered.len(), |ui, row_range| {
                    for idx in row_range {
                        let (depth, p) = &ordered[idx];
                        let bg_color = if idx % 2 == 0 {
                            theme::surface(&ctx)
                        } else {
                            theme::bg(&ctx)
                        };

                        let resp = Frame::NONE
                            .fill(bg_color)
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                let (rect, r) = ui.allocate_exact_size(egui::vec2(total_content_width, 20.0), egui::Sense::click());
                                if r.hovered() {
                                    ui.painter().rect_filled(rect, CornerRadius::same(2), theme::hover_color(&ctx));
                                }

                                // 1. PID
                                let pid_rect = egui::Rect::from_min_size(rect.left_top(), egui::vec2(pid_w, 20.0));
                                let pid_galley = ui.painter().layout_no_wrap(p.pid.to_string(), egui::FontId::proportional(theme::TYPE_BODY), theme::text_secondary(&ctx));
                                ui.painter().galley(egui::pos2(pid_rect.left() + 4.0, pid_rect.center().y - pid_galley.size().y / 2.0), pid_galley, theme::text_secondary(&ctx));

                                // 2. Name (indented in tree view)
                                let indent = (*depth).min(6) as f32 * 14.0;
                                let name_rect = egui::Rect::from_min_size(pid_rect.right_top() + egui::vec2(spacing, 0.0), egui::vec2(name_w, 20.0));
                                let display_name = if *depth > 0 {
                                    format!("└ {}", p.name)
                                } else {
                                    p.name.clone()
                                };
                                let name_galley = ui.painter().layout_no_wrap(display_name, egui::FontId::proportional(theme::TYPE_BODY), theme::text_primary(&ctx));
                                ui.painter().with_clip_rect(name_rect).galley(
                                    egui::pos2(name_rect.left() + 4.0 + indent, name_rect.center().y - name_galley.size().y / 2.0),
                                    name_galley,
                                    theme::text_primary(&ctx),
                                );

                                // 3. CPU
                                let cpu_rect = egui::Rect::from_min_size(name_rect.right_top() + egui::vec2(spacing, 0.0), egui::vec2(cpu_w, 20.0));
                                let cpu_color = if p.cpu_usage >= 50.0 {
                                    theme::COLOR_ACCENT
                                } else if p.cpu_usage >= 15.0 {
                                    theme::COLOR_ACCENT_VIOLET
                                } else {
                                    theme::text_primary(&ctx)
                                };
                                let cpu_galley = ui.painter().layout_no_wrap(format!("{:.1}%", p.cpu_usage), egui::FontId::proportional(theme::TYPE_BODY), cpu_color);
                                ui.painter().galley(egui::pos2(cpu_rect.right() - cpu_galley.size().x - 4.0, cpu_rect.center().y - cpu_galley.size().y / 2.0), cpu_galley, cpu_color);

                                // 4. Memory
                                let mem_rect = egui::Rect::from_min_size(cpu_rect.right_top() + egui::vec2(spacing, 0.0), egui::vec2(mem_w, 20.0));
                                let mem_galley = ui.painter().layout_no_wrap(format_bytes(p.memory_bytes), egui::FontId::proportional(theme::TYPE_BODY), theme::text_primary(&ctx));
                                ui.painter().galley(egui::pos2(mem_rect.right() - mem_galley.size().x - 4.0, mem_rect.center().y - mem_galley.size().y / 2.0), mem_galley, theme::text_primary(&ctx));

                                r
                            })
                            .inner;

                        resp.context_menu(|ui| {
                            if ui.button(tr(lang, "end_task")).clicked() {
                                queued_action = Some(ProcessAction::Kill(p.pid));
                                ui.close_menu();
                            }
                            if ui.button(tr(lang, "end_tree")).clicked() {
                                queued_action = Some(ProcessAction::KillTree(p.pid));
                                ui.close_menu();
                            }
                            ui.menu_button(tr(lang, "priority"), |ui| {
                                for (label, prio) in [
                                    ("Idle", ProcessPriority::Idle),
                                    ("Below Normal", ProcessPriority::BelowNormal),
                                    ("Normal", ProcessPriority::Normal),
                                    ("Above Normal", ProcessPriority::AboveNormal),
                                    ("High", ProcessPriority::High),
                                ] {
                                    if ui.button(label).clicked() {
                                        queued_action = Some(ProcessAction::SetPriority(p.pid, prio));
                                        ui.close_menu();
                                    }
                                }
                            });
                            if let Some(ref exe) = p.exe_path {
                                if ui.button(tr(lang, "open_location")).clicked() {
                                    let _ = std::process::Command::new("explorer")
                                        .args(["/select,", exe])
                                        .spawn();
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                });

                if let Some(act) = queued_action {
                    store.write().pending_process_actions.push(act);
                }
            });
        });
}
