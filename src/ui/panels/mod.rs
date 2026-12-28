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
