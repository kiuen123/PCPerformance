use std::collections::HashMap;
use std::sync::Arc;
use eframe::egui::{self, CornerRadius, Frame, RichText, ScrollArea, Ui};
use parking_lot::RwLock;

use crate::buffer::store::{AppLanguage, MetricStore, ProcessSortColumn};
use crate::collector::{process, system_tools};
use crate::ui::{theme, components};
use crate::ui::translation::tr;
use crate::utils::{format_bytes, format_throughput, NetworkUnit, ProcessAction, ProcessInfo, ProcessPriority, ProcessTarget};

/// Indices of the processes matching `query`, in the chosen sort order.
fn sorted_indices(procs: &[ProcessInfo], query: &str, col: ProcessSortColumn, asc: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..procs.len())
        .filter(|&i| {
            let p = &procs[i];
            query.is_empty() || p.name.to_lowercase().contains(query) || p.pid.to_string().contains(query)
        })
        .collect();
    // PID breaks ties so equal rows keep their place between refreshes.
    match col {
        ProcessSortColumn::Pid => order.sort_by_key(|&i| procs[i].pid),
        ProcessSortColumn::Name => order.sort_by_cached_key(|&i| (procs[i].name.to_lowercase(), procs[i].pid)),
        ProcessSortColumn::Cpu => order.sort_by(|&a, &b| {
            procs[a].cpu_usage.total_cmp(&procs[b].cpu_usage).then(procs[a].pid.cmp(&procs[b].pid))
        }),
        ProcessSortColumn::Memory => order.sort_by_key(|&i| (procs[i].memory_bytes, procs[i].pid)),
        ProcessSortColumn::Io => order.sort_by(|&a, &b| {
            procs[a].io_bytes_per_sec.total_cmp(&procs[b].io_bytes_per_sec).then(procs[a].pid.cmp(&procs[b].pid))
        }),
        ProcessSortColumn::Net => order.sort_by(|&a, &b| {
            let net = |i: usize| procs[i].net_bytes_per_sec.unwrap_or(-1.0);
            net(a).total_cmp(&net(b)).then(procs[a].pid.cmp(&procs[b].pid))
        }),
    }
    if !asc {
        order.reverse();
    }
    order
}

/// Arrange `order` as a flattened parent-child tree of (indentation depth, index).
fn build_tree_order(procs: &[ProcessInfo], order: &[usize]) -> Vec<(usize, usize)> {
    let by_pid: HashMap<u32, &ProcessInfo> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut roots: Vec<usize> = Vec::new();

    for &i in order {
        let p = &procs[i];
        // A parent that started later only reuses the PID of the real, dead parent. Comparing the PID
        // too keeps the order strict, so a cycle cannot hide processes.
        match p.parent_pid.and_then(|ppid| by_pid.get(&ppid)) {
            Some(parent) if (parent.start_time, parent.pid) < (p.start_time, p.pid) => {
                children.entry(parent.pid).or_default().push(i);
            }
            _ => roots.push(i),
        }
    }

    let mut out = Vec::with_capacity(order.len());
    let mut stack: Vec<(usize, usize)> = roots.into_iter().rev().map(|i| (0, i)).collect();
    while let Some((depth, i)) = stack.pop() {
        out.push((depth, i));
        if let Some(ch) = children.get(&procs[i].pid) {
            stack.extend(ch.iter().rev().map(|&c| (depth + 1, c)));
        }
    }
    out
}

/// A process the user wants to end, until they confirm it.
#[derive(Clone)]
struct EndRequest {
    target: ProcessTarget,
    name: String,
    tree: bool,
}

fn end_request_id() -> egui::Id {
    egui::Id::new("process_end_request")
}

/// Ask before ending a process or a process tree.
fn confirm_end(ctx: &egui::Context, store: &RwLock<MetricStore>, processes: &[ProcessInfo], lang: AppLanguage) {
    let Some(request) = ctx.data(|d| d.get_temp::<EndRequest>(end_request_id())) else { return };
    let is_en = lang == AppLanguage::English;
    let mut details = format!("{} (PID {})", request.name, request.target.pid);
    let (question, action_label) = if request.tree {
        let list: Vec<_> = processes.iter().map(|p| (p.pid, p.parent_pid, p.start_time)).collect();
        let count = process::tree_kill_order(&list, request.target.pid).into_iter().filter(|pid| *pid != std::process::id()).count();
        details += &if is_en { format!("\nProcesses that will be ended: {count}") } else { format!("\nSố tiến trình sẽ bị kết thúc: {count}") };
        (
            if is_en { "End this process and everything it started? Unsaved data will be lost." } else { "Kết thúc tiến trình này và mọi tiến trình do nó mở? Dữ liệu chưa lưu sẽ bị mất." },
            tr(lang, "end_tree"),
        )
    } else {
        (
            if is_en { "End this process? Unsaved data will be lost." } else { "Kết thúc tiến trình này? Dữ liệu chưa lưu sẽ bị mất." },
            tr(lang, "end_task"),
        )
    };
    let Some(accepted) = components::confirm(ctx, "process_confirm", question, &details, action_label, is_en) else { return };
    ctx.data_mut(|d| d.remove::<EndRequest>(end_request_id()));
    if accepted {
        let mut w_store = store.write();
        w_store.process_action_error.clear();
        w_store.pending_process_actions.push(if request.tree {
            ProcessAction::KillTree(request.target)
        } else {
            ProcessAction::Kill(request.target)
        });
    }
}

/// Render the Process list tab with search, tree view, virtual scrolling, and actions.
pub fn render(ui: &mut Ui, store: &Arc<RwLock<MetricStore>>) {
    let (processes, sort_col, sort_asc, lang, net_unit, mut search, mut tree_view, action_error) = {
        let r_store = store.read();
        (
            Arc::clone(&r_store.processes),
            r_store.process_sort_column,
            r_store.process_sort_ascending,
            r_store.language,
            r_store.network_unit,
            r_store.process_search.clone(),
            r_store.process_tree_view,
            r_store.process_action_error.clone(),
        )
    };
    let ctx = ui.ctx().clone();
    let is_en = lang == AppLanguage::English;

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
                    RichText::new(match lang {
                        AppLanguage::English => "Right-click a row for End Task, End Tree, Priority, or Open Location",
                        AppLanguage::Vietnamese => "Nhấp chuột phải vào một dòng để kết thúc tác vụ, kết thúc cây, đổi ưu tiên hoặc mở vị trí tệp",
                    })
                        .color(theme::text_secondary(&ctx))
                        .size(theme::TYPE_META),
                );
                if !action_error.is_empty() {
                    ui.label(RichText::new(&action_error).color(ui.visuals().error_fg_color).size(theme::TYPE_META));
                }
                ui.add_space(10.0);

                let scroll_bar_w = ui.spacing().scroll.bar_width;
                let total_width = ui.available_width() - scroll_bar_w - 4.0;
                let col_gap = 6.0;
                let row_padding = 8.0;
                let total_content_width = (total_width - 2.0 * row_padding).max(200.0);

                let pid_w = 52.0;
                let cpu_w = 56.0;
                let mem_w = 72.0;
                let io_w = 74.0;
                let net_w = 74.0;
                let fixed_w = pid_w + cpu_w + mem_w + io_w + net_w + 5.0 * col_gap;
                let name_w = (total_content_width - fixed_w).max(40.0);

                // Table Header
                Frame::NONE
                    .fill(theme::surface(&ctx))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = col_gap;
                            let mem_label = if is_en { "Memory" } else { "Bộ nhớ" };
                            let net_label = if is_en { "Net" } else { "Mạng" };
                            let col_specs = [
                                (ProcessSortColumn::Pid, pid_w, tr(lang, "pid")),
                                (ProcessSortColumn::Name, name_w, tr(lang, "process_name")),
                                (ProcessSortColumn::Cpu, cpu_w, tr(lang, "cpu_pct")),
                                (ProcessSortColumn::Memory, mem_w, mem_label),
                                (ProcessSortColumn::Io, io_w, "I/O"),
                                (ProcessSortColumn::Net, net_w, net_label),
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
                                let response = match col {
                                    ProcessSortColumn::Io => response.on_hover_text(if is_en {
                                        "Includes files, devices, and pipes combined (read + write)."
                                    } else {
                                        "Số này gồm cả tệp, thiết bị và pipe (đọc + ghi)."
                                    }),
                                    ProcessSortColumn::Net => response.on_hover_text(if is_en {
                                        "Requires Administrator privileges to measure per-process network usage."
                                    } else {
                                        "Cần quyền Administrator để đo lưu lượng mạng theo tiến trình."
                                    }),
                                    _ => response,
                                };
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
                                    ProcessSortColumn::Cpu | ProcessSortColumn::Memory | ProcessSortColumn::Io | ProcessSortColumn::Net => {
                                        egui::pos2(rect.right() - galley.size().x - 4.0, rect.center().y - galley.size().y / 2.0)
                                    }
                                };
                                ui.painter().with_clip_rect(rect).galley(text_pos, galley, text_color);
                            }
                        });
                    });

                ui.add_space(4.0);

                // Filter & optional tree ordering
                let q = search.trim().to_lowercase();
                let order = sorted_indices(&processes, &q, sort_col, sort_asc);
                let ordered: Vec<(usize, usize)> = if tree_view && q.is_empty() {
                    build_tree_order(&processes, &order)
                } else {
                    order.into_iter().map(|i| (0, i)).collect()
                };

                let mut queued_action: Option<ProcessAction> = None;
                let row_height = 28.0;

                ScrollArea::vertical().show_rows(ui, row_height, ordered.len(), |ui, row_range| {
                    for idx in row_range {
                        let (depth, p) = (ordered[idx].0, &processes[ordered[idx].1]);
                        let bg_color = if idx % 2 == 0 {
                            theme::surface(&ctx)
                        } else {
                            theme::bg(&ctx)
                        };

                        // The ID follows the process, not the row: an open menu must keep acting on the
                        // process it was opened for when the list is re-sorted underneath it. (`push_id` is not
                        // enough: egui still mixes the position into automatic IDs.)
                        let resp = Frame::NONE
                            .fill(bg_color)
                            .inner_margin(egui::Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(total_content_width, 20.0), egui::Sense::hover());
                                let r = ui.interact(rect, egui::Id::new(("process_row", p.pid, p.start_time)), egui::Sense::click());
                                if r.hovered() {
                                    ui.painter().rect_filled(rect, CornerRadius::same(2), theme::hover_color(&ctx));
                                }

                                // 1. PID
                                let pid_rect = egui::Rect::from_min_size(rect.left_top(), egui::vec2(pid_w, 20.0));
                                let pid_galley = ui.painter().layout_no_wrap(p.pid.to_string(), egui::FontId::proportional(theme::TYPE_BODY), theme::text_secondary(&ctx));
                                ui.painter().with_clip_rect(pid_rect).galley(egui::pos2(pid_rect.left() + 4.0, pid_rect.center().y - pid_galley.size().y / 2.0), pid_galley, theme::text_secondary(&ctx));

                                // 2. Name (indented in tree view)
                                let indent = depth.min(6) as f32 * 14.0;
                                let name_rect = egui::Rect::from_min_size(pid_rect.right_top() + egui::vec2(col_gap, 0.0), egui::vec2(name_w, 20.0));
                                let display_name = if depth > 0 {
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
                                let cpu_rect = egui::Rect::from_min_size(name_rect.right_top() + egui::vec2(col_gap, 0.0), egui::vec2(cpu_w, 20.0));
                                let cpu_color = if p.cpu_usage >= 50.0 {
                                    theme::COLOR_ACCENT
                                } else if p.cpu_usage >= 15.0 {
                                    theme::COLOR_ACCENT_VIOLET
                                } else {
                                    theme::text_primary(&ctx)
                                };
                                let cpu_galley = ui.painter().layout_no_wrap(format!("{:.1}%", p.cpu_usage), egui::FontId::proportional(theme::TYPE_BODY), cpu_color);
                                ui.painter().with_clip_rect(cpu_rect).galley(egui::pos2(cpu_rect.right() - cpu_galley.size().x - 4.0, cpu_rect.center().y - cpu_galley.size().y / 2.0), cpu_galley, cpu_color);

                                // 4. Memory
                                let mem_rect = egui::Rect::from_min_size(cpu_rect.right_top() + egui::vec2(col_gap, 0.0), egui::vec2(mem_w, 20.0));
                                let mem_galley = ui.painter().layout_no_wrap(format_bytes(p.memory_bytes), egui::FontId::proportional(theme::TYPE_BODY), theme::text_primary(&ctx));
                                ui.painter().with_clip_rect(mem_rect).galley(egui::pos2(mem_rect.right() - mem_galley.size().x - 4.0, mem_rect.center().y - mem_galley.size().y / 2.0), mem_galley, theme::text_primary(&ctx));

                                // 5. I/O (files, devices and pipes combined)
                                let io_rect = egui::Rect::from_min_size(mem_rect.right_top() + egui::vec2(col_gap, 0.0), egui::vec2(io_w, 20.0));
                                let io_color = if p.io_bytes_per_sec > 0.0 { theme::text_primary(&ctx) } else { theme::text_secondary(&ctx) };
                                let io_galley = ui.painter().layout_no_wrap(format_throughput(p.io_bytes_per_sec, NetworkUnit::Auto), egui::FontId::proportional(theme::TYPE_BODY), io_color);
                                ui.painter().with_clip_rect(io_rect).galley(egui::pos2(io_rect.right() - io_galley.size().x - 4.0, io_rect.center().y - io_galley.size().y / 2.0), io_galley, io_color);

                                // 6. Network (None when not measured without Admin rights)
                                let net_rect = egui::Rect::from_min_size(io_rect.right_top() + egui::vec2(col_gap, 0.0), egui::vec2(net_w, 20.0));
                                let (net_text, net_color) = match p.net_bytes_per_sec {
                                    Some(v) => (
                                        format_throughput(v, net_unit),
                                        if v > 0.0 { theme::text_primary(&ctx) } else { theme::text_secondary(&ctx) },
                                    ),
                                    None => ("N/A".to_string(), theme::text_secondary(&ctx)),
                                };
                                let net_galley = ui.painter().layout_no_wrap(net_text, egui::FontId::proportional(theme::TYPE_BODY), net_color);
                                ui.painter().with_clip_rect(net_rect).galley(egui::pos2(net_rect.right() - net_galley.size().x - 4.0, net_rect.center().y - net_galley.size().y / 2.0), net_galley, net_color);

                                r
                            })
                            .inner;

                        let target = ProcessTarget { pid: p.pid, start_time: p.start_time };
                        resp.context_menu(|ui| {
                            ui.label(RichText::new(format!("{} (PID {})", p.name, p.pid)).strong());
                            ui.separator();
                            for (key, tree) in [("end_task", false), ("end_tree", true)] {
                                if ui.button(tr(lang, key)).clicked() {
                                    let request = EndRequest { target, name: p.name.clone(), tree };
                                    ui.data_mut(|d| d.insert_temp(end_request_id(), request));
                                    ui.close_menu();
                                }
                            }
                            ui.menu_button(tr(lang, "priority"), |ui| {
                                for (label, prio) in [
                                    (if is_en { "Idle" } else { "Rất thấp" }, ProcessPriority::Idle),
                                    (if is_en { "Below Normal" } else { "Dưới bình thường" }, ProcessPriority::BelowNormal),
                                    (if is_en { "Normal" } else { "Bình thường" }, ProcessPriority::Normal),
                                    (if is_en { "Above Normal" } else { "Trên bình thường" }, ProcessPriority::AboveNormal),
                                    (if is_en { "High" } else { "Cao" }, ProcessPriority::High),
                                ] {
                                    if ui.button(label).clicked() {
                                        queued_action = Some(ProcessAction::SetPriority(target, prio));
                                        ui.close_menu();
                                    }
                                }
                            });
                            if let Some(ref exe) = p.exe_path {
                                if ui.button(tr(lang, "open_location")).clicked() {
                                    let _ = std::process::Command::new(system_tools::explorer_path())
                                        .args(["/select,", exe])
                                        .spawn();
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                });

                if let Some(act) = queued_action {
                    let mut w_store = store.write();
                    w_store.process_action_error.clear();
                    w_store.pending_process_actions.push(act);
                }
            });
        });

    confirm_end(ui.ctx(), store, &processes, lang);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent_pid: Option<u32>, start_time: u64, cpu_usage: f32) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent_pid,
            name: format!("p{pid}"),
            exe_path: None,
            cpu_usage,
            gpu_usage: 0.0,
            memory_bytes: 0,
            private_bytes: 0,
            io_bytes_per_sec: 0.0,
            net_bytes_per_sec: None,
            start_time,
        }
    }

    #[test]
    fn sorts_and_filters() {
        let procs = [proc(1, None, 1, 5.0), proc(2, None, 1, 9.0), proc(30, None, 1, 7.0)];
        assert_eq!(sorted_indices(&procs, "", ProcessSortColumn::Cpu, false), vec![1, 2, 0]);
        assert_eq!(sorted_indices(&procs, "p3", ProcessSortColumn::Cpu, false), vec![2]);
    }

    #[test]
    fn tree_shows_every_process_even_with_a_parent_cycle() {
        let procs = [proc(1, Some(2), 5, 0.0), proc(2, Some(1), 5, 0.0), proc(3, Some(1), 6, 0.0)];
        assert_eq!(build_tree_order(&procs, &[0, 1, 2]), vec![(0, 0), (1, 1), (1, 2)]);
    }

    /// Run one frame of the real view and return the drawn texts with their positions.
    fn frame(ctx: &egui::Context, store: &Arc<RwLock<MetricStore>>, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| render(ui, store));
        });
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                _ => None,
            })
            .collect()
    }

    fn click(pos: egui::Pos2, button: egui::PointerButton) -> [Vec<egui::Event>; 2] {
        let press = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        [vec![egui::Event::PointerMoved(pos), press(true)], vec![press(false)]]
    }

    /// The menu must act on the process it was opened for, even if the list is re-sorted meanwhile.
    #[test]
    fn open_menu_survives_a_resort() {
        let store = Arc::new(RwLock::new(MetricStore::new()));
        store.write().language = AppLanguage::English;
        store.write().processes = Arc::new(vec![proc(10, None, 1, 90.0), proc(20, None, 1, 50.0), proc(30, None, 1, 10.0)]);
        let ctx = egui::Context::default();
        let find = |texts: &[(String, egui::Pos2)], text: &str| {
            texts.iter().find(|(t, _)| t == text).unwrap_or_else(|| panic!("{text:?} not in {texts:?}")).1
        };

        frame(&ctx, &store, vec![]);
        let row = find(&frame(&ctx, &store, vec![]), "p10");
        for events in click(row, egui::PointerButton::Secondary) {
            frame(&ctx, &store, events);
        }
        frame(&ctx, &store, vec![]);

        // p10 drops to the bottom and another process takes over its row.
        store.write().processes = Arc::new(vec![proc(10, None, 1, 1.0), proc(20, None, 1, 50.0), proc(30, None, 1, 95.0)]);
        frame(&ctx, &store, vec![]);
        let texts = frame(&ctx, &store, vec![]);
        assert_eq!(find(&texts, "p30").y, row.y, "p30 should now be in the clicked row");
        find(&texts, "p10 (PID 10)");

        for events in click(find(&texts, tr(AppLanguage::English, "end_task")), egui::PointerButton::Primary) {
            frame(&ctx, &store, events);
        }
        assert!(store.read().pending_process_actions.is_empty(), "nothing may end before the user confirms");
        frame(&ctx, &store, vec![]);
        let texts = frame(&ctx, &store, vec![]);
        find(&texts, "End this process? Unsaved data will be lost.");
        for events in click(find(&texts, tr(AppLanguage::English, "end_task")), egui::PointerButton::Primary) {
            frame(&ctx, &store, events);
        }
        let actions = std::mem::take(&mut store.write().pending_process_actions);
        assert!(
            matches!(actions[..], [ProcessAction::Kill(ProcessTarget { pid: 10, start_time: 1 })]),
            "wrong action: {actions:?}"
        );
    }
}
