/// File Lock Finder using Windows Restart Manager API (`rstrtmgr.dll`).
#[derive(Clone, Debug)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
    pub app_type: String,
}

#[cfg(windows)]
pub fn find_locking_processes(path: &str) -> Result<Vec<LockingProcess>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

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

    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err("Empty path".to_string());
    }
    if !Path::new(trimmed).exists() {
        return Err("File or folder does not exist".to_string());
    }

    // Restart Manager works directly on files; for folders we check up to 50 direct child files.
    let mut wide_files: Vec<Vec<u16>> = Vec::new();
    let p = Path::new(trimmed);
    if p.is_file() {
        wide_files.push(p.as_os_str().encode_wide().chain(Some(0)).collect());
    } else if p.is_dir() {
        if let Ok(entries) = std::fs::read_dir(p) {
            for entry in entries.flatten().take(50) {
                let ep = entry.path();
                if ep.is_file() {
                    wide_files.push(ep.as_os_str().encode_wide().chain(Some(0)).collect());
                }
            }
        }
        if wide_files.is_empty() {
            return Ok(Vec::new());
        }
    }

    let ptrs: Vec<*const u16> = wide_files.iter().map(|v| v.as_ptr()).collect();

    unsafe {
        let mut session_handle: u32 = 0;
        let mut session_key = [0u16; CCH_RM_SESSION_KEY + 1];
        let res = RmStartSession(&mut session_handle, 0, session_key.as_mut_ptr());
        if res != 0 {
            return Err(format!("RmStartSession failed (code {})", res));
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
            return Err(format!("RmRegisterResources failed (code {})", reg));
        }

        let mut needed: u32 = 0;
        let mut count: u32 = 0;
        let mut reasons: u32 = 0;
        let mut list_res = RmGetList(
            session_handle,
            &mut needed,
            &mut count,
            std::ptr::null_mut(),
            &mut reasons,
        );

        let mut procs = Vec::new();
        if list_res == ERROR_MORE_DATA && needed > 0 {
            let mut buffer: Vec<RmProcessInfo> = vec![std::mem::zeroed(); needed as usize];
            count = needed;
            list_res = RmGetList(
                session_handle,
                &mut needed,
                &mut count,
                buffer.as_mut_ptr(),
                &mut reasons,
            );
            if list_res == 0 {
                for info in buffer.into_iter().take(count as usize) {
                    let end = info
                        .str_app_name
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.str_app_name.len());
                    let name = String::from_utf16_lossy(&info.str_app_name[..end]);
                    let app_type = match info.application_type {
                        1 => "Main Window",
                        2 => "Other Window",
                        3 => "Service",
                        4 => "Explorer",
                        5 => "Console",
                        1000 => "Critical",
                        _ => "Unknown",
                    }
                    .to_string();
                    procs.push(LockingProcess {
                        pid: info.process.dw_process_id,
                        name,
                        app_type,
                    });
                }
            }
        }

        let _ = RmEndSession(session_handle);
        if list_res != 0 && list_res != ERROR_MORE_DATA {
            return Err(format!("RmGetList failed (code {})", list_res));
        }
        Ok(procs)
    }
}

#[cfg(not(windows))]
pub fn find_locking_processes(_path: &str) -> Result<Vec<LockingProcess>, String> {
    Err("File lock detection is only supported on Windows".to_string())
}
