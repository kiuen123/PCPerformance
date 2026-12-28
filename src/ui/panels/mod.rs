mod alerts;
mod cpu;
mod disk;
mod gpu;
mod network;
mod ram;
mod top_processes;

pub use alerts::AlertsPanel;
pub use cpu::CpuPanel;
pub use disk::DiskPanel;
pub use gpu::GpuPanel;
pub use network::NetworkPanel;
pub use ram::RamPanel;
pub use top_processes::TopProcessesPanel;

/// Text for a sensor without a live reading, e.g. "Temp N/A".
fn missing(is_en: bool, en: &str, vi: &str) -> String {
    format!("{} N/A", if is_en { en } else { vi })
}
