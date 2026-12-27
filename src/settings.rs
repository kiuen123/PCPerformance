//! User settings that are saved between runs, besides the older display settings in main.rs.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub alerts: AlertSettings,
    /// Closing the window keeps the app running in the notification area.
    pub close_to_tray: bool,
    pub tray_metric: TrayMetric,
    /// Show the small always-on-top window.
    pub overlay: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self { alerts: AlertSettings::default(), close_to_tray: true, tray_metric: TrayMetric::CpuUsage, overlay: false }
    }
}

/// The number drawn on the notification area icon.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrayMetric {
    CpuUsage,
    CpuTemp,
    GpuTemp,
    RamUsage,
}

/// Limits above (or, for free space, below) which the user is notified.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertSettings {
    pub enabled: bool,
    pub cpu_temp_c: f64,
    pub gpu_temp_c: f64,
    /// Used for drives that do not report a warning temperature themselves.
    pub disk_temp_c: f64,
    pub ram_pct: f64,
    pub disk_free_pct: f64,
    pub memory_leaks: bool,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            cpu_temp_c: 90.0,
            gpu_temp_c: 85.0,
            disk_temp_c: 60.0,
            ram_pct: 92.0,
            disk_free_pct: 5.0,
            memory_leaks: true,
        }
    }
}
