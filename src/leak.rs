//! Finds processes whose memory keeps growing for hours.

use std::collections::{HashMap, VecDeque};

use crate::utils::{ProcessInfo, ProcessTarget};

const HOUR: f64 = 3600.0;
const MB: f64 = 1024.0 * 1024.0;

/// One point is kept per interval, for at most a day.
const POINT_SECS: f64 = 600.0;
const MAX_POINTS: usize = 145;
/// A longer pause between two calls (sleep, stalled machine) counts as this much observed time.
const MAX_GAP_SECS: f64 = 600.0;

/// Recent periods to examine, longest first, so a leak that starts late is found too.
const WINDOWS_HOURS: [f64; 5] = [24.0, 12.0, 6.0, 3.0, MIN_HOURS];
const MIN_HOURS: f64 = 2.0;
const MIN_GROWTH: f64 = 300.0 * MB;
const MIN_GROWTH_RATIO: f64 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub struct LeakSuspect {
    pub target: ProcessTarget,
    pub name: String,
    /// Private memory at the start of the observed period and now.
    pub from_bytes: u64,
    pub to_bytes: u64,
    pub hours: f64,
}

/// (observed time in seconds, lowest private memory seen in the interval that starts there).
/// The lowest value hides short spikes and garbage collection cycles.
type Points = VecDeque<(f64, u64)>;

#[derive(Default)]
pub struct LeakDetector {
    /// Observed time in seconds, without long pauses.
    clock: f64,
    last_now: Option<f64>,
    /// Keyed by PID and start time.
    tracks: HashMap<(u32, u64), Points>,
}

impl LeakDetector {
    /// Called about once a minute with every process. `now` is in seconds and never goes back.
    /// Returns the current suspects, largest growth first.
    pub fn observe(&mut self, now: f64, processes: &[ProcessInfo]) -> Vec<LeakSuspect> {
        if let Some(last) = self.last_now {
            self.clock += (now - last).clamp(0.0, MAX_GAP_SECS);
        }
        self.last_now = Some(now);

        let mut old = std::mem::take(&mut self.tracks);
        let mut suspects = Vec::new();
        for p in processes {
            let key = (p.pid, p.start_time);
            let mut points = old.remove(&key).unwrap_or_default();
            // Zero means the value could not be read
            if p.private_bytes > 0 {
                add_point(&mut points, self.clock, p.private_bytes);
                if let Some((from_bytes, hours)) = find_growth(&points) {
                    suspects.push(LeakSuspect {
                        target: ProcessTarget { pid: p.pid, start_time: p.start_time },
                        name: p.name.clone(),
                        from_bytes,
                        to_bytes: p.private_bytes,
                        hours,
                    });
                }
            }
            self.tracks.insert(key, points);
        }
        suspects.sort_by_key(|s| std::cmp::Reverse(s.to_bytes.saturating_sub(s.from_bytes)));
        suspects
    }
}

fn add_point(points: &mut Points, time: f64, bytes: u64) {
    match points.back_mut() {
        Some(last) if time - last.0 < POINT_SECS => last.1 = last.1.min(bytes),
        _ => {
            points.push_back((time, bytes));
            if points.len() > MAX_POINTS {
                points.pop_front();
            }
        }
    }
}

/// Starting size and length in hours of the longest recent period with steady growth.
fn find_growth(points: &Points) -> Option<(u64, f64)> {
    let &(end, last) = points.back()?;
    if end - points.front()?.0 < MIN_HOURS * HOUR {
        return None;
    }
    WINDOWS_HOURS.iter().find_map(|hours| {
        // The last point that is at least `hours` old, or the oldest one
        let start = points.partition_point(|p| p.0 <= end - hours * HOUR).saturating_sub(1);
        // Memory that was about this high before is being reused, not leaked
        let new_peak_from = points[start].1.midpoint(last);
        if points.range(..start).any(|p| p.1 > new_peak_from) {
            return None;
        }
        let window: Vec<(f64, f64)> = points.range(start..).map(|p| (p.0, p.1 as f64)).collect();
        is_steady_growth(&window).then(|| (points[start].1, (end - points[start].0) / HOUR))
    })
}

fn is_steady_growth(window: &[(f64, f64)]) -> bool {
    let (Some(&(start, first)), Some(&(end, last))) = (window.first(), window.last()) else {
        return false;
    };
    let growth = last - first;
    if end - start < MIN_HOURS * HOUR || growth < MIN_GROWTH || growth < first * MIN_GROWTH_RATIO {
        return false;
    }

    // The growth is not made of a few jumps
    if window.windows(2).any(|w| w[1].1 - w[0].1 > growth * 0.2) {
        return false;
    }

    // No large part of the growth was ever given back
    let mut peak = first;
    for &(_, value) in window {
        peak = peak.max(value);
        if peak - value > growth * 0.25 {
            return false;
        }
    }

    // Share of the growth in each eighth of the period; perfectly steady growth gives 0.125 each
    let at = |eighth: usize| value_at(window, start + (end - start) * eighth as f64 / 8.0);
    let shares: Vec<f64> = (0..8).map(|i| (at(i + 1) - at(i)) / growth).collect();
    // Most parts rise, and no quarter, above all the last one, has levelled off
    shares.iter().filter(|s| **s >= 0.05).count() >= 6
        && shares.chunks(2).all(|q| q[0] + q[1] >= 0.15)
}

/// Value at `time`, interpolated between the neighbouring points. `window` is not empty.
fn value_at(window: &[(f64, f64)], time: f64) -> f64 {
    let next = window.partition_point(|p| p.0 < time);
    if next == 0 {
        return window[0].1;
    }
    let Some(b) = window.get(next) else {
        return window[window.len() - 1].1;
    };
    let a = window[next - 1];
    a.1 + (b.1 - a.1) * (time - a.0) / (b.0 - a.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, start_time: u64, mb: f64) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent_pid: None,
            name: format!("app{pid}.exe"),
            exe_path: None,
            cpu_usage: 0.0,
            gpu_usage: 0.0,
            memory_bytes: 0,
            private_bytes: (mb * MB) as u64,
            io_bytes_per_sec: 0.0,
            net_bytes_per_sec: None,
            start_time,
        }
    }

    /// Feed one process for `minutes`, once a minute; returns the minutes at which it was suspected.
    fn suspected_at(minutes: u32, mb: impl Fn(f64) -> f64) -> Vec<u32> {
        let mut detector = LeakDetector::default();
        (0..=minutes)
            .filter(|&m| !detector.observe(m as f64 * 60.0, &[proc(1, 1, mb(m as f64))]).is_empty())
            .collect()
    }

    #[test]
    fn steady_leak_is_found_after_two_hours() {
        // 4 MB a minute with some noise
        let found = suspected_at(300, |m| 400.0 + 4.0 * m + 15.0 * (m * 1.7).sin());
        assert_eq!(found.first(), Some(&120));
        assert_eq!(found.last(), Some(&300));

        let mut detector = LeakDetector::default();
        let mut last = Vec::new();
        for m in 0..=180 {
            let list = [proc(1, 1, 400.0 + 3.0 * m as f64), proc(2, 1, 400.0 + 6.0 * m as f64), proc(3, 1, 900.0)];
            last = detector.observe(m as f64 * 60.0, &list);
        }
        assert_eq!(last.iter().map(|s| s.target.pid).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(last[0].name, "app2.exe");
        assert_eq!(last[0].from_bytes, (400.0 * MB) as u64);
        assert_eq!(last[0].to_bytes, (1480.0 * MB) as u64);
        assert!((last[0].hours - 3.0).abs() < 0.01);
    }

    #[test]
    fn leak_that_starts_late_is_found() {
        let found = suspected_at(900, |m| 400.0 + 4.0 * (m - 600.0).max(0.0));
        assert!(found.first().is_some_and(|m| (690..=740).contains(m)), "{found:?}");
    }

    #[test]
    fn too_little_growth_is_ignored() {
        // Large in percent only, then large in bytes only
        assert!(suspected_at(300, |m| 50.0 + 0.9 * m).is_empty());
        assert!(suspected_at(300, |m| 4000.0 + 5.0 * m).is_empty());
    }

    #[test]
    fn jumps_are_ignored() {
        for at in [5.0, 60.0, 119.0, 200.0] {
            assert!(suspected_at(600, |m| if m < at { 300.0 } else { 1500.0 }).is_empty(), "{at}");
        }
        assert!(suspected_at(600, |m| 300.0 + 700.0 * (m / 150.0).floor()).is_empty());
    }

    #[test]
    fn plateau_is_ignored() {
        // Browsers and games: fast growth at first, then level
        for minutes in [10.0, 30.0, 60.0, 90.0] {
            assert!(suspected_at(900, |m| 200.0 + 2000.0 * (m / minutes).min(1.0)).is_empty(), "{minutes}");
        }
        for tau in [10.0, 30.0, 60.0] {
            assert!(suspected_at(900, |m| 200.0 + 3000.0 * (1.0 - (-m / tau).exp())).is_empty(), "{tau}");
        }
        // A real leak stops being reported once it has stopped
        let found = suspected_at(900, |m| 400.0 + 4.0 * m.min(240.0));
        assert!(found.contains(&200) && found.iter().all(|m| *m < 420), "{found:?}");
    }

    #[test]
    fn sawtooth_is_ignored() {
        for period in [7.0, 25.0, 60.0, 110.0] {
            assert!(suspected_at(900, |m| 300.0 + 900.0 * (m % period) / period).is_empty(), "{period}");
        }
        // Each cycle is long enough to look like a leak, but later ones only reuse memory
        let found = suspected_at(1200, |m| 300.0 + 900.0 * (m % 180.0) / 180.0);
        assert!(found.iter().all(|m| *m < 180), "{found:?}");
    }

    #[test]
    fn reused_pid_is_another_process() {
        let mut detector = LeakDetector::default();
        for m in 0..=230 {
            // Steady growth overall, but the process was replaced after 115 minutes
            let start_time = if m < 115 { 1 } else { 2 };
            assert!(detector.observe(m as f64 * 60.0, &[proc(1, start_time, 400.0 + 5.0 * m as f64)]).is_empty());
            assert_eq!(detector.tracks.len(), 1);
        }
    }

    #[test]
    fn ended_processes_are_forgotten() {
        let mut detector = LeakDetector::default();
        detector.observe(0.0, &[proc(1, 1, 100.0), proc(2, 1, 100.0)]);
        detector.observe(60.0, &[proc(2, 1, 100.0)]);
        assert_eq!(detector.tracks.keys().collect::<Vec<_>>(), [&(2, 1)]);
        assert!(detector.observe(120.0, &[]).is_empty());
        assert!(detector.tracks.is_empty());
    }

    #[test]
    fn clock_gaps_are_handled() {
        // Uneven calls do not hide a leak
        let mut detector = LeakDetector::default();
        let mut now = 0.0;
        let mut found = false;
        for i in 0..150 {
            now += if i % 10 == 0 { 400.0 } else { 75.0 };
            found = !detector.observe(now, &[proc(1, 1, 400.0 + 4.0 * now / 60.0)]).is_empty();
        }
        assert!(found);

        // Calls that are not exactly a minute apart still find a leak that starts late
        let mut detector = LeakDetector::default();
        let first = (0..800).find(|&i| {
            let mb = 400.0 + 4.0 * (i as f64 - 500.0).max(0.0);
            !detector.observe(i as f64 * 61.3, &[proc(1, 1, mb)]).is_empty()
        });
        assert!(first.is_some_and(|i| i < 650), "{first:?}");

        // A jump during a long sleep is still a jump, and the sleep is not observed time
        let mut detector = LeakDetector::default();
        for m in 0..400 {
            let (sleep, mb) = if m < 60 { (0.0, 300.0) } else { (6.0 * HOUR, 1500.0) };
            assert!(detector.observe(m as f64 * 60.0 + sleep, &[proc(1, 1, mb)]).is_empty());
        }
    }

    #[test]
    fn unreadable_memory_is_not_a_starting_point() {
        assert!(suspected_at(119, |m| if m < 60.0 { 0.0 } else { 100.0 + 10.0 * m }).is_empty());
    }

    #[test]
    fn stored_points_are_bounded() {
        let mut detector = LeakDetector::default();
        for m in 0..4000 {
            detector.observe(m as f64 * 60.0, &[proc(1, 1, 100.0)]);
        }
        assert_eq!(detector.tracks[&(1, 1)].len(), MAX_POINTS);
    }
}
