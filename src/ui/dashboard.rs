use std::sync::Arc;
use eframe::egui::{self, Frame, ScrollArea, Ui, Vec2};
use parking_lot::RwLock;

use crate::buffer::store::{ActiveTab, MetricStore};
use crate::ui::panels::{AlertsPanel, CpuPanel, DiskPanel, GpuPanel, NetworkPanel, RamPanel, TopProcessesPanel};

/// Two panels side by side with the given widths, or stacked when `widths` is None.
fn pair(ui: &mut Ui, gap: f32, widths: Option<(f32, f32)>, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let Some((left_w, right_w)) = widths else {
        left(ui);
        ui.add_space(gap);
        right(ui);
        return;
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), egui::Layout::top_down(egui::Align::Min), left);
        ui.allocate_ui_with_layout(Vec2::new(right_w, 0.0), egui::Layout::top_down(egui::Align::Min), right);
    });
}

/// Arranges the dashboard panels:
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
                // Left width of a row, or None when the window is too narrow for two panels
                let split = |fraction: fn(f32) -> f32| {
                    (total_w >= 860.0).then(|| {
                        let left = fraction(total_w - gap).floor();
                        (left, total_w - gap - left)
                    })
                };

                // Each `from_store` lock ends with its statement, before anything is drawn
                let alerts = AlertsPanel::from_store(&store.read());
                if !alerts.is_empty() {
                    alerts.show(ui);
                    ui.add_space(gap);
                }

                let cpu = CpuPanel::from_store(&store.read());
                let ram = RamPanel::from_store(&store.read());
                pair(ui, gap, split(|w| w * 0.62), |ui| cpu.show(ui), |ui| ram.show(ui));
                ui.add_space(gap);

                let gpu = GpuPanel::from_store(&store.read());
                let disk = DiskPanel::from_store(&store.read());
                pair(ui, gap, split(|w| w / 3.0), |ui| gpu.show(ui), |ui| disk.show(ui));
                ui.add_space(gap);

                let network = NetworkPanel::from_store(&store.read());
                if network.show(ui) {
                    store.write().active_tab = ActiveTab::Network;
                }
                ui.add_space(gap);

                let top_processes = TopProcessesPanel::from_store(&store.read());
                if top_processes.show(ui) {
                    store.write().active_tab = ActiveTab::Processes;
                }
            });
        });
}
