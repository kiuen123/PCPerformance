use crate::buffer::store::MetricStore;
use crate::utils::DataPoint;

#[cfg(windows)]
#[repr(C)]
struct PerformanceInformation {
    cb: u32,
    commit_total: usize,
    commit_limit: usize,
    commit_peak: usize,
    physical_total: usize,
    physical_available: usize,
    system_cache: usize,
    kernel_total: usize,
    kernel_paged: usize,
    kernel_nonpaged: usize,
    page_size: usize,
    handle_count: u32,
    process_count: u32,
    thread_count: u32,
}

#[cfg(windows)]
extern "system" {
    fn K32GetPerformanceInfo(info: *mut PerformanceInformation, cb: u32) -> i32;
}

/// Collect Windows Commit Charge & physical RAM via K32GetPerformanceInfo.
#[cfg(windows)]
fn query_commit_bytes() -> Option<(u64, u64)> {
    unsafe {
        let mut info: PerformanceInformation = std::mem::zeroed();
        info.cb = std::mem::size_of::<PerformanceInformation>() as u32;
        if K32GetPerformanceInfo(&mut info, info.cb) != 0 && info.page_size > 0 {
            let ps = info.page_size as u64;
            let commit_used = (info.commit_total as u64).saturating_mul(ps);
            let commit_total = (info.commit_limit as u64).saturating_mul(ps);
            return Some((commit_used, commit_total));
        }
    }
    None
}

#[cfg(not(windows))]
fn query_commit_bytes() -> Option<(u64, u64)> {
    None
}

/// Collect memory (RAM, Swap/Pagefile, and Windows Committed) metrics.
pub fn collect_memory(sys: &sysinfo::System, store: &mut MetricStore, time: f64) {
    let total_ram = sys.total_memory();
    let used_ram = sys.used_memory();
    let avail_ram = sys.available_memory();

    let ram_percent = if total_ram > 0 {
        (used_ram as f64 / total_ram as f64) * 100.0
    } else {
        0.0
    };

    let swap_total = sys.total_swap();
    let swap_used = sys.used_swap();

    store.ram_percent.push(DataPoint::new(time, ram_percent));
    store.ram_used.push(DataPoint::new(time, used_ram as f64));
    store.ram_available_bytes = avail_ram;
    store.swap_used.push(DataPoint::new(time, swap_used as f64));
    store.swap_total_bytes = swap_total;

    if let Some((c_used, c_total)) = query_commit_bytes() {
        store.commit_used_bytes = c_used;
        store.commit_total_bytes = c_total;
    } else {
        store.commit_used_bytes = used_ram.saturating_add(swap_used);
        store.commit_total_bytes = total_ram.saturating_add(swap_total);
    }
}
