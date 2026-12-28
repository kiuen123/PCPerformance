/// File Lock Finder using Windows Restart Manager API (`rstrtmgr.dll`).
#[derive(Clone, Debug)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
    pub app_type: String,
    /// Seconds since the Unix epoch.
    pub start_time: u64,
}

#[derive(Clone, Debug)]
pub struct LockReport {
    pub processes: Vec<LockingProcess>,
    pub files_checked: usize,
    pub complete: bool,
}

#[cfg(windows)]
const MAX_FILES: usize = 5000;
#[cfg(windows)]
const RM_FIRST_BATCH_SIZE: usize = 50;
#[cfg(windows)]
const RM_BATCH_SIZE: usize = 500;
/// No further batch is started after this long; files used by many programs take seconds each.
#[cfg(windows)]
const MAX_TIME: std::time::Duration = std::time::Duration::from_secs(15);

/// Collect files under `root` in breadth-first order without following symlinks/junctions.
/// Returns `(files, complete)` where `complete` is false if more files remain past `max`
/// or if any subdirectory or entry could not be read.
#[cfg(windows)]
fn collect_files(root: &std::path::Path, max: usize) -> std::io::Result<(Vec<std::path::PathBuf>, bool)> {
    use std::collections::VecDeque;

    let mut files = Vec::new();
    let mut complete = true;
    let mut queue = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root => return Err(e),
            Err(_) => {
                complete = false;
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            let ft = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_file() {
                if files.len() >= max {
                    return Ok((files, false));
                }
                files.push(entry.path());
            } else if ft.is_dir() {
                queue.push_back(entry.path());
            }
        }
    }

    Ok((files, complete))
}

/// Convert a FILETIME (100 ns ticks since 1601) to whole seconds since the Unix epoch.
#[cfg(windows)]
pub fn filetime_to_unix_secs(low: u32, high: u32) -> u64 {
    const SECS_1601_TO_1970: u64 = 11_644_473_600;
    let ticks = (u64::from(high) << 32) | u64::from(low);
    (ticks / 10_000_000).saturating_sub(SECS_1601_TO_1970)
}

/// `is_en` selects the language (English or Vietnamese) of the returned texts.
#[cfg(windows)]
pub fn find_locking_processes(path: &str, is_en: bool) -> Result<LockReport, String> {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(if is_en { "Empty path" } else { "Đường dẫn trống" }.to_string());
    }
    let p = std::path::Path::new(trimmed);
    if !p.exists() {
        return Err(if is_en { "File or folder does not exist" } else { "File hoặc thư mục không tồn tại" }.to_string());
    }

    // Restart Manager only knows files, so a folder is checked through the files in it.
    let (files, mut complete) = if p.is_dir() {
        collect_files(p, MAX_FILES).map_err(|e| {
            format!("{}: {}", if is_en { "Cannot read folder" } else { "Không đọc được thư mục" }, e)
        })?
    } else {
        (vec![p.to_path_buf()], true)
    };

    // One session per batch: Restart Manager fails as a whole for some system files, and then only
    // that batch is lost. The first one is small, because in folders such as System32 large ones fail.
    let mut processes: Vec<LockingProcess> = Vec::new();
    let mut files_checked = 0;
    let mut error = None;
    let start = std::time::Instant::now();
    let (first, rest) = files.split_at(files.len().min(RM_FIRST_BATCH_SIZE));
    for batch in first.chunks(RM_FIRST_BATCH_SIZE).chain(rest.chunks(RM_BATCH_SIZE)) {
        if start.elapsed() > MAX_TIME {
            complete = false;
            break;
        }
        match query_batch(batch, is_en) {
            Ok(found) => {
                files_checked += batch.len();
                for process in found {
                    if !processes.iter().any(|p| (p.pid, p.start_time) == (process.pid, process.start_time)) {
                        processes.push(process);
                    }
                }
            }
            Err(e) => {
                complete = false;
                error = Some(e);
            }
        }
    }
    match error {
        Some(e) if files_checked == 0 => Err(e),
        _ => Ok(LockReport { processes, files_checked, complete }),
    }
}

/// Ask Restart Manager which processes use any of `files`.
#[cfg(windows)]
fn query_batch(files: &[std::path::PathBuf], is_en: bool) -> Result<Vec<LockingProcess>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const CCH_RM_SESSION_KEY: usize = 32;
    const CCH_RM_MAX_APP_NAME: usize = 255;
    const CCH_RM_MAX_SVC_NAME: usize = 63;
    const ERROR_MORE_DATA: u32 = 234;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmUniqueProcess {
        dw_process_id: u32,
        process_start_time: FileTime,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RmProcessInfo {
        process: RmUniqueProcess,
        str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
        str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
        application_type: u32,
        app_status: u32,
        ts_session_id: u32,
        b_restartable: i32,
    }

    #[link(name = "rstrtmgr")]
    extern "system" {
        fn RmStartSession(
            p_session_handle: *mut u32,
            dw_session_flags: u32,
            str_session_key: *mut u16,
        ) -> u32;
        fn RmEndSession(dw_session_handle: u32) -> u32;
        fn RmRegisterResources(
            dw_session_handle: u32,
            n_files: u32,
            rgs_file_names: *const *const u16,
            n_applications: u32,
            rg_applications: *const c_void,
            n_services: u32,
            rgs_service_names: *const *const u16,
        ) -> u32;
        fn RmGetList(
            dw_session_handle: u32,
            pn_proc_info_needed: *mut u32,
            pn_proc_info: *mut u32,
            rg_affected_apps: *mut RmProcessInfo,
            lpdw_reboot_reasons: *mut u32,
        ) -> u32;
    }

    let wide_files: Vec<Vec<u16>> = files.iter().map(|f| f.as_os_str().encode_wide().chain(Some(0)).collect()).collect();
    let ptrs: Vec<*const u16> = wide_files.iter().map(|v| v.as_ptr()).collect();

    unsafe {
        let mut session_handle: u32 = 0;
        let mut session_key = [0u16; CCH_RM_SESSION_KEY + 1];
        let res = RmStartSession(&mut session_handle, 0, session_key.as_mut_ptr());
        if res != 0 {
            return Err(format!("RmStartSession {} {})", if is_en { "failed (code" } else { "lỗi (mã" }, res));
        }

        let reg = RmRegisterResources(
            session_handle,
            ptrs.len() as u32,
            ptrs.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        );
        if reg != 0 {
            let _ = RmEndSession(session_handle);
            return Err(format!("RmRegisterResources {} {})", if is_en { "failed (code" } else { "lỗi (mã" }, reg));
        }

        // The first call only asks for the size. The list can grow between calls, so retry.
        let mut buffer: Vec<RmProcessInfo> = Vec::new();
        let mut count: u32 = 0;
        let mut list_res = ERROR_MORE_DATA;
        for _ in 0..6 {
            let mut needed: u32 = 0;
            let mut reasons: u32 = 0;
            count = buffer.len() as u32;
            list_res = RmGetList(
                session_handle,
                &mut needed,
                &mut count,
                if buffer.is_empty() { std::ptr::null_mut() } else { buffer.as_mut_ptr() },
                &mut reasons,
            );
            if list_res != ERROR_MORE_DATA {
                break;
            }
            buffer = vec![std::mem::zeroed(); needed as usize + 4];
        }
        let _ = RmEndSession(session_handle);
        if list_res != 0 {
            return Err(format!("RmGetList {} {})", if is_en { "failed (code" } else { "lỗi (mã" }, list_res));
        }

        let mut procs = Vec::new();
        for info in buffer.into_iter().take(count as usize) {
            let end = info
                .str_app_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.str_app_name.len());
            let name = String::from_utf16_lossy(&info.str_app_name[..end]);
            let app_type = match info.application_type {
                1 => if is_en { "Main Window" } else { "Cửa sổ chính" },
                2 => if is_en { "Other Window" } else { "Cửa sổ khác" },
                3 => if is_en { "Service" } else { "Dịch vụ" },
                4 => "Explorer",
                5 => "Console",
                1000 => if is_en { "Critical" } else { "Hệ thống" },
                _ => if is_en { "Unknown" } else { "Không rõ" },
            }
            .to_string();
            procs.push(LockingProcess {
                pid: info.process.dw_process_id,
                name,
                app_type,
                start_time: filetime_to_unix_secs(
                    info.process.process_start_time.dw_low_date_time,
                    info.process.process_start_time.dw_high_date_time,
                ),
            });
        }
        Ok(procs)
    }
}

#[cfg(not(windows))]
pub fn find_locking_processes(_path: &str, is_en: bool) -> Result<LockReport, String> {
    Err(if is_en {
        "File lock detection is only supported on Windows"
    } else {
        "Chỉ hỗ trợ tìm file bị khóa trên Windows"
    }
    .to_string())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn filetime_converts_to_unix_seconds() {
        let split = |ticks: u64| filetime_to_unix_secs(ticks as u32, (ticks >> 32) as u32);
        assert_eq!(split(116_444_736_000_000_000), 0);
        assert_eq!(split(116_444_736_000_000_000 + 1_700_000_000 * 10_000_000 + 9_999_999), 1_700_000_000);
        assert_eq!(split(0), 0);
    }

    #[test]
    fn finds_this_process_holding_a_file() {
        let path = std::env::temp_dir().join(format!("pcperf_lock_{}.tmp", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let found = find_locking_processes(&path.to_string_lossy(), true);
        drop(file);
        let _ = std::fs::remove_file(&path);
        let report = found.unwrap();
        assert_eq!(report.files_checked, 1);
        assert!(report.complete);
        let me = report.processes.into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(me.start_time > 1_700_000_000);
    }

    #[test]
    fn finds_locked_file_in_nested_subdir() {
        let root = std::env::temp_dir().join(format!("pcperf_lock_dir_{}", std::process::id()));
        let nested = root.join("sub1").join("sub2");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&nested).unwrap();
        let locked = nested.join("locked.tmp");
        let file = std::fs::File::create(&locked).unwrap();
        let found = find_locking_processes(&root.to_string_lossy(), true);
        drop(file);
        let _ = std::fs::remove_dir_all(&root);
        let report = found.unwrap();
        assert_eq!(report.files_checked, 1);
        assert!(report.complete);
        let me = report.processes.into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(me.start_time > 1_700_000_000);
    }

    #[test]
    fn collect_files_respects_limit_and_bfs_order() {
        let root = std::env::temp_dir().join(format!("pcperf_collect_{}", std::process::id()));
        let sub = root.join("a").join("b");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&sub).unwrap();
        let root_file = root.join("root.txt");
        let sub1_file = root.join("a").join("s1.txt");
        let sub2_file = sub.join("s2.txt");
        std::fs::File::create(&root_file).unwrap();
        std::fs::File::create(&sub1_file).unwrap();
        std::fs::File::create(&sub2_file).unwrap();

        let (exact_files, exact_complete) = collect_files(&root, 3).unwrap();
        assert_eq!(exact_files.len(), 3);
        assert!(exact_complete);
        assert_eq!(exact_files[0], root_file);
        assert_eq!(exact_files[1], sub1_file);
        assert_eq!(exact_files[2], sub2_file);

        let (limited_files, limited_complete) = collect_files(&root, 2).unwrap();
        assert_eq!(limited_files.len(), 2);
        assert!(!limited_complete);
        assert_eq!(limited_files[0], root_file);
        assert_eq!(limited_files[1], sub1_file);

        let empty_dir = root.join("empty");
        std::fs::create_dir_all(&empty_dir).unwrap();
        let (empty_files, empty_complete) = collect_files(&empty_dir, 5).unwrap();
        assert!(empty_files.is_empty());
        assert!(empty_complete);
        let (exact_with_empty, exact_with_empty_complete) = collect_files(&root, 3).unwrap();
        assert_eq!(exact_with_empty.len(), 3);
        assert!(exact_with_empty_complete);
        assert!(collect_files(&root.join("missing"), 5).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
