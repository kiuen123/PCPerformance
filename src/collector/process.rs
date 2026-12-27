use std::collections::{HashMap, VecDeque};
use crate::buffer::store::{MetricStore, ProcessSortColumn};
use crate::utils::{ProcessAction, ProcessInfo, ProcessPriority};

/// Execute queued process actions (Kill, KillTree, SetPriority) safely off the UI thread.
pub fn execute_actions(sys: &sysinfo::System, actions: Vec<ProcessAction>) {
    for action in actions {
        match action {
            ProcessAction::Kill(pid) => {
                if let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) {
                    let _ = p.kill();
                }
            }
            ProcessAction::KillTree(root_pid) => {
                // Build parent -> children map and kill bottom-up
                let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
                for (pid, p) in sys.processes() {
                    if let Some(ppid) = p.parent() {
                        children_map.entry(ppid.as_u32()).or_default().push(pid.as_u32());
                    }
                }
                let mut queue = VecDeque::new();
                let mut to_kill = Vec::new();
                queue.push_back(root_pid);
                while let Some(curr) = queue.pop_front() {
                    to_kill.push(curr);
                    if let Some(children) = children_map.get(&curr) {
                        for &c in children {
                            queue.push_back(c);
                        }
                    }
                }
                for pid in to_kill.into_iter().rev() {
                    if let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) {
                        let _ = p.kill();
                    }
                }
            }
            ProcessAction::SetPriority(pid, prio) => {
                set_process_priority(pid, prio);
            }
        }
    }
}

#[cfg(windows)]
fn set_process_priority(pid: u32, prio: ProcessPriority) {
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
        if let Ok(handle) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) {
            let _ = SetPriorityClass(handle, class);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn set_process_priority(_pid: u32, _prio: ProcessPriority) {}

/// Collect process list, filter, and sort based on selected UI criteria.
pub fn collect_processes(
    sys: &sysinfo::System,
    gpu_by_pid: &HashMap<u32, f32>,
    store: &mut MetricStore,
) {
    let mut processes: Vec<ProcessInfo> = sys.processes().iter().map(|(pid, p)| {
        let pid_u32 = pid.as_u32();
        ProcessInfo {
            pid: pid_u32,
            parent_pid: p.parent().map(|pp| pp.as_u32()),
            name: p.name().to_string_lossy().to_string(),
            exe_path: p.exe().map(|path| path.to_string_lossy().to_string()),
            cpu_usage: p.cpu_usage(),
            gpu_usage: *gpu_by_pid.get(&pid_u32).unwrap_or(&0.0),
            memory_bytes: p.memory(),
            status: format!("{:?}", p.status()),
        }
    }).collect();
    
    // Sort processes based on requested column and order
    let asc = store.process_sort_ascending;
    match store.process_sort_column {
        ProcessSortColumn::Pid => {
            processes.sort_by(|a, b| if asc { a.pid.cmp(&b.pid) } else { b.pid.cmp(&a.pid) });
        }
        ProcessSortColumn::Name => {
            processes.sort_by(|a, b| {
                let cmp = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                if asc { cmp } else { cmp.reverse() }
            });
        }
        ProcessSortColumn::Cpu => {
            processes.sort_by(|a, b| {
                let cmp = a.cpu_usage.partial_cmp(&b.cpu_usage).unwrap_or(std::cmp::Ordering::Equal);
                if asc { cmp } else { cmp.reverse() }
            });
        }
        ProcessSortColumn::Memory => {
            processes.sort_by(|a, b| if asc { a.memory_bytes.cmp(&b.memory_bytes) } else { b.memory_bytes.cmp(&a.memory_bytes) });
        }
    }
    
    store.processes = processes;
}
