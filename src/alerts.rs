//! Decides when the user should be notified.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::buffer::store::AppLanguage;
use crate::leak::LeakSuspect;
use crate::settings::AlertSettings;
use crate::utils::{format_bytes, format_temperature};

/// A notification that was raised, in the language active at that time.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    /// Unix timestamp (seconds).
    pub ts: i64,
    pub title: String,
    pub message: String,
}

/// Current readings; missing sensors are None or left out.
#[derive(Default)]
pub struct AlertInput<'a> {
    pub cpu_temp: Option<f64>,
    /// (name, temperature)
    pub gpu_temps: Vec<(String, f64)>,
    /// (name, temperature, warning temperature reported by the drive)
    pub disk_temps: Vec<(String, f64, Option<f64>)>,
    pub ram_pct: Option<f64>,
    /// (mount point, free bytes, total bytes) of fixed drives
    pub volumes: Vec<(String, u64, u64)>,
    pub leaks: &'a [LeakSuspect],
}

/// How long a temperature or RAM usage must stay over its limit.
const HOLD: Duration = Duration::from_secs(30);
/// Shortest time between two alerts about the same thing.
const REPEAT: Duration = Duration::from_secs(30 * 60);
/// A value must fall this far (°C or %) below its limit before it can alert again.
const HYSTERESIS: f64 = 5.0;
/// Volumes with more free space than this never alert, however large they are.
const LOW_SPACE_BYTES: f64 = 20.0 * 1024.0 * 1024.0 * 1024.0;

/// What is known about one thing that can alert, such as a drive.
#[derive(Default)]
struct Subject {
    over_since: Option<Instant>,
    /// Alerted and not yet recovered.
    fired: bool,
    last_alert: Option<Instant>,
}

impl Subject {
    /// Returns true if an alert is due now.
    fn update(&mut self, now: Instant, over: bool, recovered: bool, hold: Duration) -> bool {
        if recovered {
            self.fired = false;
        }
        if !over {
            self.over_since = None;
            return false;
        }
        let since = *self.over_since.get_or_insert(now);
        let due = !self.fired
            && now.saturating_duration_since(since) >= hold
            && self.last_alert.is_none_or(|t| now.saturating_duration_since(t) >= REPEAT);
        if due {
            self.fired = true;
            self.last_alert = Some(now);
        }
        due
    }
}

#[derive(Default)]
pub struct AlertEngine {
    subjects: HashMap<String, Subject>,
    leaks_reported: HashSet<(u32, u64)>,
    last_run: Option<Instant>,
}

impl AlertEngine {
    /// Called every few seconds. Returns only alerts that should be shown now.
    pub fn evaluate(&mut self, now: Instant, settings: &AlertSettings, input: &AlertInput, lang: AppLanguage) -> Vec<Alert> {
        // After a pause (sleep) nothing is known about the time in between
        let paused = self.last_run.is_some_and(|t| now.saturating_duration_since(t) > HOLD);
        self.last_run = Some(now);
        if !settings.enabled || paused {
            self.clear_waits(&HashSet::new());
        }
        if !settings.enabled {
            return Vec::new();
        }

        let is_en = lang == AppLanguage::English;
        let mut seen = HashSet::new();
        let mut texts: Vec<(String, String)> = Vec::new();

        let hot = |name: &str, temp: f64, limit: f64| {
            let (temp, limit) = (format_temperature(temp), format_temperature(limit));
            if is_en { format!("{name} is at {temp} (limit {limit}).") } else { format!("{name} đang ở {temp} (giới hạn {limit}).") }
        };
        if let Some(temp) = input.cpu_temp {
            if self.over_limit(now, &mut seen, "cpu", temp, settings.cpu_temp_c) {
                let title = if is_en { "CPU is too hot" } else { "CPU quá nóng" };
                texts.push((title.into(), hot("CPU", temp, settings.cpu_temp_c)));
            }
        }
        for (name, temp) in &input.gpu_temps {
            if self.over_limit(now, &mut seen, &format!("gpu {name}"), *temp, settings.gpu_temp_c) {
                let title = if is_en { "GPU is too hot" } else { "GPU quá nóng" };
                texts.push((title.into(), hot(name, *temp, settings.gpu_temp_c)));
            }
        }
        for (name, temp, warn) in &input.disk_temps {
            let limit = warn.filter(|w| *w > 0.0).unwrap_or(settings.disk_temp_c);
            if self.over_limit(now, &mut seen, &format!("disk {name}"), *temp, limit) {
                let title = if is_en { "Drive is too hot" } else { "Ổ đĩa quá nóng" };
                texts.push((title.into(), hot(name, *temp, limit)));
            }
        }
        if let Some(pct) = input.ram_pct {
            if self.over_limit(now, &mut seen, "ram", pct, settings.ram_pct) {
                let limit = settings.ram_pct;
                texts.push(if is_en {
                    ("RAM is almost full".into(), format!("{pct:.0}% of RAM is in use (limit {limit:.0}%)."))
                } else {
                    ("RAM sắp đầy".into(), format!("Đang dùng {pct:.0}% RAM (giới hạn {limit:.0}%)."))
                });
            }
        }

        for (mount, free, total) in &input.volumes {
            let limit = (*total as f64 * settings.disk_free_pct / 100.0).min(LOW_SPACE_BYTES);
            let free_bytes = *free as f64;
            let key = unique_key(&mut seen, &format!("volume {mount}"));
            // 10 % more than the limit counts as recovered, so small changes do not alert again
            let recovered = free_bytes >= limit * 1.1;
            if self.subjects.entry(key).or_default().update(now, free_bytes < limit, recovered, Duration::ZERO) {
                let free = format_bytes(*free);
                let pct = free_bytes / *total as f64 * 100.0;
                texts.push(if is_en {
                    ("Drive is almost full".into(), format!("{mount} has only {free} free ({pct:.1}%)."))
                } else {
                    ("Ổ đĩa sắp đầy".into(), format!("{mount} chỉ còn trống {free} ({pct:.1}%)."))
                });
            }
        }

        if settings.memory_leaks {
            for leak in input.leaks {
                if self.leaks_reported.insert((leak.target.pid, leak.target.start_time)) {
                    let (name, pid, hours) = (&leak.name, leak.target.pid, leak.hours);
                    let (from, to) = (format_bytes(leak.from_bytes), format_bytes(leak.to_bytes));
                    texts.push(if is_en {
                        ("Possible memory leak".into(), format!("{name} (PID {pid}) grew from {from} to {to} in {hours:.1} hours."))
                    } else {
                        ("Có thể rò rỉ bộ nhớ".into(), format!("{name} (PID {pid}) tăng từ {from} lên {to} trong {hours:.1} giờ."))
                    });
                }
            }
        }

        // Things without a reading this time
        self.clear_waits(&seen);

        let ts = chrono::Utc::now().timestamp();
        texts.into_iter().map(|(title, message)| Alert { ts, title, message }).collect()
    }

    fn over_limit(&mut self, now: Instant, seen: &mut HashSet<String>, key: &str, value: f64, limit: f64) -> bool {
        let key = unique_key(seen, key);
        self.subjects.entry(key).or_default().update(now, value > limit, value <= limit - HYSTERESIS, HOLD)
    }

    fn clear_waits(&mut self, except: &HashSet<String>) {
        for (key, subject) in &mut self.subjects {
            if !except.contains(key) {
                subject.over_since = None;
            }
        }
    }
}

/// Two identical drives or GPUs have the same name, so later ones get a number.
fn unique_key(seen: &mut HashSet<String>, base: &str) -> String {
    let mut key = base.to_string();
    let mut n = 2;
    while !seen.insert(key.clone()) {
        key = format!("{base} #{n}");
        n += 1;
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::ProcessTarget;

    const GB: u64 = 1024 * 1024 * 1024;

    struct Sim {
        start: Instant,
        engine: AlertEngine,
        settings: AlertSettings,
    }

    impl Sim {
        fn new() -> Self {
            Self { start: Instant::now(), engine: AlertEngine::default(), settings: AlertSettings::default() }
        }

        fn at(&mut self, secs: u64, input: &AlertInput) -> Vec<Alert> {
            self.engine.evaluate(self.start + Duration::from_secs(secs), &self.settings, input, AppLanguage::English)
        }

        /// Evaluate every 5 s in `from..to`; returns the seconds at which something was raised.
        fn run(&mut self, from: u64, to: u64, input: &AlertInput) -> Vec<u64> {
            (from..to).step_by(5).filter(|&s| !self.at(s, input).is_empty()).collect()
        }
    }

    fn cpu(temp: f64) -> AlertInput<'static> {
        AlertInput { cpu_temp: Some(temp), ..Default::default() }
    }

    fn disks(list: &[(f64, Option<f64>)]) -> AlertInput<'static> {
        AlertInput { disk_temps: list.iter().map(|(t, w)| ("SSD".to_string(), *t, *w)).collect(), ..Default::default() }
    }

    fn volume(free: u64, total: u64) -> AlertInput<'static> {
        AlertInput { volumes: vec![("C:\\".to_string(), free, total)], ..Default::default() }
    }

    #[test]
    fn alerts_once_after_30_seconds() {
        assert_eq!(Sim::new().run(0, 7200, &cpu(95.0)), [30]);
        assert!(Sim::new().run(0, 300, &cpu(90.0)).is_empty());
        let ram = AlertInput { ram_pct: Some(97.0), ..Default::default() };
        assert_eq!(Sim::new().run(0, 300, &ram), [30]);
        let gpu = AlertInput { gpu_temps: vec![("RTX".into(), 88.0)], ..Default::default() };
        assert_eq!(Sim::new().run(0, 300, &gpu), [30]);
    }

    #[test]
    fn dip_missing_reading_or_pause_restarts_the_wait() {
        for interruption in [cpu(89.0), AlertInput::default()] {
            let mut sim = Sim::new();
            assert!(sim.run(0, 30, &cpu(95.0)).is_empty());
            assert!(sim.at(30, &interruption).is_empty());
            assert_eq!(sim.run(35, 200, &cpu(95.0)), [65]);
        }
        let mut sim = Sim::new();
        sim.at(0, &cpu(95.0));
        assert_eq!(sim.run(3600, 3700, &cpu(95.0)), [3630]);
    }

    #[test]
    fn rearms_only_clearly_below_the_limit() {
        let mut sim = Sim::new();
        assert_eq!(sim.run(0, 60, &cpu(95.0)), [30]);
        assert!(sim.run(60, 2000, &cpu(86.0)).is_empty());
        assert!(sim.run(2000, 3000, &cpu(95.0)).is_empty());
        assert!(sim.run(3000, 3010, &cpu(85.0)).is_empty());
        assert_eq!(sim.run(3010, 4000, &cpu(95.0)), [3040]);
    }

    #[test]
    fn does_not_repeat_within_30_minutes() {
        let mut sim = Sim::new();
        assert_eq!(sim.run(0, 60, &cpu(95.0)), [30]);
        sim.run(60, 100, &cpu(50.0));
        assert_eq!(sim.run(100, 4000, &cpu(95.0)), [1830]);
    }

    #[test]
    fn drive_limit_comes_from_the_drive_if_known() {
        assert!(Sim::new().run(0, 100, &disks(&[(65.0, Some(80.0))])).is_empty());
        assert_eq!(Sim::new().run(0, 100, &disks(&[(82.0, Some(80.0))])), [30]);
        assert_eq!(Sim::new().run(0, 100, &disks(&[(65.0, None)])), [30]);
        assert_eq!(Sim::new().run(0, 100, &disks(&[(65.0, Some(0.0))])), [30]);
    }

    #[test]
    fn drives_with_the_same_name_are_separate() {
        let input = disks(&[(65.0, None), (40.0, None), (70.0, None)]);
        let mut sim = Sim::new();
        sim.run(0, 30, &input);
        assert_eq!(sim.at(30, &input).len(), 2);
    }

    #[test]
    fn low_space_needs_both_limits_and_alerts_once() {
        // 4 % of 1 TB is 40 GB, and 10 GB of 100 GB is 10 %
        assert!(Sim::new().run(0, 100, &volume(40 * GB, 1000 * GB)).is_empty());
        assert!(Sim::new().run(0, 100, &volume(10 * GB, 100 * GB)).is_empty());

        let mut sim = Sim::new();
        assert_eq!(sim.run(0, 4000, &volume(4 * GB, 100 * GB)), [0]);
        assert!(sim.run(4000, 4100, &volume(5 * GB, 100 * GB)).is_empty());
        assert!(sim.run(4100, 4200, &volume(4 * GB, 100 * GB)).is_empty());
        assert!(sim.run(4200, 4300, &volume(30 * GB, 100 * GB)).is_empty());
        assert_eq!(sim.run(4300, 8000, &volume(4 * GB, 100 * GB)), [4300]);
    }

    #[test]
    fn leaks_alert_once_per_process() {
        let leak = |pid, start_time| LeakSuspect {
            target: ProcessTarget { pid, start_time },
            name: "app.exe".into(),
            from_bytes: GB,
            to_bytes: 2 * GB,
            hours: 2.5,
        };
        let (first, reused) = ([leak(7, 1)], [leak(7, 2)]);
        let first = AlertInput { leaks: &first, ..Default::default() };
        let reused = AlertInput { leaks: &reused, ..Default::default() };

        let mut sim = Sim::new();
        sim.settings.memory_leaks = false;
        assert!(sim.at(0, &first).is_empty());
        sim.settings.memory_leaks = true;
        assert_eq!(sim.at(5, &first)[0].message, "app.exe (PID 7) grew from 1.00 GB to 2.00 GB in 2.5 hours.");
        assert!(sim.at(10, &AlertInput::default()).is_empty());
        assert!(sim.run(15, 4000, &first).is_empty());
        assert_eq!(sim.at(4000, &reused).len(), 1);
    }

    #[test]
    fn disabled_gives_nothing_and_clears_waits() {
        let mut sim = Sim::new();
        sim.run(0, 30, &cpu(95.0));
        sim.settings.enabled = false;
        assert!(sim.run(30, 100, &cpu(95.0)).is_empty());
        assert!(sim.at(100, &volume(GB, 100 * GB)).is_empty());
        sim.settings.enabled = true;
        assert_eq!(sim.run(105, 200, &cpu(95.0)), [135]);
    }

    #[test]
    fn texts_follow_the_language() {
        let start = Instant::now();
        for (lang, title, message) in [
            (AppLanguage::English, "CPU is too hot", "CPU is at 95°C (limit 90°C)."),
            (AppLanguage::Vietnamese, "CPU quá nóng", "CPU đang ở 95°C (giới hạn 90°C)."),
        ] {
            let mut engine = AlertEngine::default();
            engine.evaluate(start, &AlertSettings::default(), &cpu(95.0), lang);
            let alerts = engine.evaluate(start + HOLD, &AlertSettings::default(), &cpu(95.0), lang);
            assert_eq!((alerts[0].title.as_str(), alerts[0].message.as_str()), (title, message));
        }
    }

    #[test]
    fn an_earlier_now_does_not_panic() {
        let mut sim = Sim::new();
        sim.at(100, &cpu(95.0));
        assert!(sim.at(0, &cpu(95.0)).is_empty());
    }
}
