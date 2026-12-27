use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sysinfo::{Pid, Process, System};
use crate::buffer::store::MetricStore;
#[cfg(windows)]
use crate::collector::file_lock::filetime_to_unix_secs;
use crate::utils::{ProcessAction, ProcessInfo, ProcessPriority, ProcessTarget};

/// Look up the process the user picked. Refuses if the PID was reused by another process.
fn resolve(sys: &System, target: ProcessTarget) -> Result<&Process, String> {
    sys.process(Pid::from_u32(target.pid))
        .filter(|p| p.start_time() == target.start_time)
        .ok_or_else(|| format!("PID {}: process has already exited", target.pid))
}

/// End a process. `Process::kill` is avoided: it runs whatever `taskkill.exe` is found first,
/// starting next to this (elevated) app.
#[cfg(windows)]
fn kill(p: &Process) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    let fail = |reason: String| format!("{} (PID {}): {}", p.name().to_string_lossy(), p.pid(), reason.trim());
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid().as_u32())
            .map_err(|e| fail(e.message()))?;
        // While the handle is open the PID cannot be reused, so this check is final.
        let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
        let [exited, kernel, user] = &mut other;
        let result = match GetProcessTimes(handle, &mut created, exited, kernel, user) {
            Ok(()) if filetime_to_unix_secs(created.dwLowDateTime, created.dwHighDateTime) == p.start_time() => {
                TerminateProcess(handle, 1).or_else(|e| {
                    // Windows also answers "access denied" for a process that just ended by itself.
                    const STILL_ACTIVE: u32 = 259;
                    let mut code = STILL_ACTIVE;
                    let ended = GetExitCodeProcess(handle, &mut code).is_ok() && code != STILL_ACTIVE;
                    if ended { Ok(()) } else { Err(fail(e.message())) }
                })
            }
            Ok(()) => Err(fail("process has already exited".to_string())),
            Err(e) => Err(fail(e.message())),
        };
        let _ = CloseHandle(handle);
        result
    }
}

#[cfg(not(windows))]
fn kill(p: &Process) -> Result<(), String> {
    p.kill().then_some(()).ok_or_else(|| format!("PID {}: access denied or already exited", p.pid()))
}

/// PIDs of `root` and its descendants, children before parents.
/// `procs` holds (pid, parent pid, start time). Windows keeps a dead parent's PID, which may since
/// have been reused, so a child only counts if it did not start before its parent.
fn tree_kill_order(procs: &[(u32, Option<u32>, u64)], root: u32) -> Vec<u32> {
    let started: HashMap<u32, u64> = procs.iter().map(|&(pid, _, start)| (pid, start)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(pid, parent, start) in procs {
        if let Some(parent) = parent {
            if started.get(&parent).is_some_and(|&parent_start| start >= parent_start) {
                children.entry(parent).or_default().push(pid);
            }
        }
    }

    let mut order = vec![root];
    let mut seen = HashSet::from([root]);
    let mut next = 0;
    while next < order.len() {
        for &child in children.get(&order[next]).into_iter().flatten() {
            if seen.insert(child) {
                order.push(child);
            }
        }
        next += 1;
    }
    order.reverse();
    order
}

/// Execute queued process actions off the UI thread. Returns the failures, empty when all succeeded.
/// `sys` must have been refreshed just before.
pub fn execute_actions(sys: &System, actions: Vec<ProcessAction>) -> String {
    let mut errors = Vec::new();
    for action in actions {
        match action {
            ProcessAction::Kill(target) => {
                errors.extend(resolve(sys, target).and_then(kill).err());
            }
            ProcessAction::KillTree(target) => {
                if let Err(e) = resolve(sys, target) {
                    errors.push(e);
                    continue;
                }
                let procs: Vec<_> = sys
                    .processes()
                    .iter()
                    .map(|(pid, p)| (pid.as_u32(), p.parent().map(|pp| pp.as_u32()), p.start_time()))
                    .collect();
                for pid in tree_kill_order(&procs, target.pid) {
                    // This app may itself sit in the tree (e.g. under Explorer).
                    if pid == std::process::id() {
                        continue;
                    }
                    if let Some(p) = sys.process(Pid::from_u32(pid)) {
                        errors.extend(kill(p).err());
                    }
                }
            }
            ProcessAction::SetPriority(target, prio) => {
                errors.extend(resolve(sys, target).and_then(|_| set_process_priority(target.pid, prio)).err());
            }
        }
    }
    errors.join("; ")
}

#[cfg(windows)]
fn set_process_priority(pid: u32, prio: ProcessPriority) -> Result<(), String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, SetPriorityClass,
        ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS,
        HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_SET_INFORMATION,
    };

    let class = match prio {
        ProcessPriority::Idle => IDLE_PRIORITY_CLASS,
        ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
        ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        ProcessPriority::High => HIGH_PRIORITY_CLASS,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_SET_INFORMATION, false, pid).map_err(|e| format!("PID {pid}: {}", e.message()))?;
        let result = SetPriorityClass(handle, class);
        let _ = CloseHandle(handle);
        result.map_err(|e| format!("PID {pid}: {}", e.message()))
    }
}

#[cfg(not(windows))]
fn set_process_priority(_pid: u32, _prio: ProcessPriority) -> Result<(), String> {
    Err("Priority is only supported on Windows".to_string())
}

/// Build the process list from `sys`. The view decides the order.
pub fn collect_processes(sys: &System, gpu_by_pid: &HashMap<u32, f32>) -> Vec<ProcessInfo> {
    // sysinfo reports 100% per logical CPU; show the share of the whole CPU like the system total.
    let cpus = sys.cpus().len().max(1) as f32;
    sys.processes()
        .iter()
        .map(|(pid, p)| ProcessInfo {
            pid: pid.as_u32(),
            parent_pid: p.parent().map(|pp| pp.as_u32()),
            name: p.name().to_string_lossy().to_string(),
            exe_path: p.exe().map(|path| path.to_string_lossy().to_string()),
            cpu_usage: p.cpu_usage() / cpus,
            gpu_usage: gpu_by_pid.get(&pid.as_u32()).copied().unwrap_or(0.0),
            memory_bytes: p.memory(),
            start_time: p.start_time(),
        })
        .collect()
}

fn top5(procs: &[ProcessInfo], cmp: impl Fn(&ProcessInfo, &ProcessInfo) -> Ordering) -> Vec<ProcessInfo> {
    let mut refs: Vec<&ProcessInfo> = procs.iter().collect();
    refs.sort_by(|a, b| cmp(b, a));
    refs.into_iter().take(5).cloned().collect()
}

/// Publish a freshly collected process list together with its top-5 rankings.
pub fn store_processes(store: &mut MetricStore, procs: Vec<ProcessInfo>) {
    store.top_cpu = top5(&procs, |a, b| a.cpu_usage.total_cmp(&b.cpu_usage));
    store.top_gpu = top5(&procs, |a, b| a.gpu_usage.total_cmp(&b.gpu_usage));
    store.top_ram = top5(&procs, |a, b| a.memory_bytes.cmp(&b.memory_bytes));
    store.processes = Arc::new(procs);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_lists_children_before_parents() {
        let procs = [(1, None, 10), (2, Some(1), 11), (3, Some(2), 12), (4, None, 5)];
        assert_eq!(tree_kill_order(&procs, 1), vec![3, 2, 1]);
    }

    #[test]
    fn tree_skips_orphans_of_a_reused_pid() {
        // 7 was started by an older process that also had PID 1.
        let procs = [(1, None, 100), (7, Some(1), 50), (8, Some(1), 100)];
        assert_eq!(tree_kill_order(&procs, 1), vec![8, 1]);
    }

    #[test]
    fn tree_survives_a_parent_cycle() {
        let procs = [(1, Some(2), 10), (2, Some(1), 10)];
        assert_eq!(tree_kill_order(&procs, 1), vec![2, 1]);
    }

    #[cfg(windows)]
    #[test]
    fn ends_the_chosen_process_only() {
        let mut child = std::process::Command::new(r"C:\Windows\System32\ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = Pid::from_u32(child.id());
        let mut sys = System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        let start_time = sys.process(pid).unwrap().start_time();
        let target = ProcessTarget { pid: child.id(), start_time };

        let error = execute_actions(&sys, vec![ProcessAction::Kill(ProcessTarget { start_time: 1, ..target })]);
        assert!(!error.is_empty());
        assert!(child.try_wait().unwrap().is_none(), "must still run");
        assert_eq!(execute_actions(&sys, vec![ProcessAction::Kill(target)]), "");
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }

    #[test]
    fn action_on_a_reused_pid_is_refused() {
        let mut sys = System::new();
        let me = Pid::from_u32(std::process::id());
        sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[me]), true);
        let start_time = sys.process(me).expect("own process").start_time();
        let target = ProcessTarget { pid: me.as_u32(), start_time };
        assert!(resolve(&sys, target).is_ok());
        assert!(resolve(&sys, ProcessTarget { start_time: start_time + 1, ..target }).is_err());
    }
}
