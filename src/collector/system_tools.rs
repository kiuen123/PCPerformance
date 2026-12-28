use std::path::PathBuf;
use std::process::{Command, Output};
use crate::utils::{ServiceEntry, StartupEntry};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const TASKMGR_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

/// Run a tool from System32 without a console window. The full path matters: this app runs
/// elevated, and a bare name would first be searched for next to the executable.
pub fn run_system_tool(program: &str, args: &[&str]) -> std::io::Result<Output> {
    let mut cmd = Command::new(system_dir().join(program));
    cmd.args(args);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}

#[cfg(windows)]
pub fn system_dir() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut buf = [0u16; 260];
    let len = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 || len > buf.len() {
        return PathBuf::from(r"C:\Windows\System32");
    }
    PathBuf::from(std::ffi::OsString::from_wide(&buf[..len]))
}

#[cfg(not(windows))]
pub fn system_dir() -> PathBuf {
    PathBuf::new()
}

/// Decode console tool output, which uses the OEM code page rather than UTF-8.
#[cfg(windows)]
pub fn decode_oem(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    if bytes.is_empty() {
        return String::new();
    }
    let mut wide = vec![0u16; bytes.len()];
    let len = unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut wide)) };
    if len <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    String::from_utf16_lossy(&wide[..len as usize])
}

#[cfg(not(windows))]
pub fn decode_oem(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Turn a finished tool run into its output, or into the error text it printed.
fn check(result: std::io::Result<Output>) -> Result<String, String> {
    let out = result.map_err(|e| e.to_string())?;
    let stdout = decode_oem(&out.stdout);
    if out.status.success() {
        return Ok(stdout);
    }
    let stderr = decode_oem(&out.stderr);
    let text = if stderr.trim().is_empty() { stdout } else { stderr };
    Err(match text.trim() {
        "" => format!("failed ({})", out.status),
        text => text.to_string(),
    })
}

/// Text values of a registry key given as `HKCU\...` or `HKLM\...`; empty if it cannot be read.
/// Uses the API instead of `reg.exe`, whose output loses characters outside the OEM code page.
#[cfg(windows)]
fn reg_values(key: &str) -> Vec<(String, String)> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ};

    let Some((root, path)) = split_key(key) else {
        return Vec::new();
    };
    let mut values = Vec::new();
    unsafe {
        let mut handle = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), 0, KEY_READ, &mut handle) != ERROR_SUCCESS {
            return values;
        }
        // Largest possible value name, and more than any command line can hold.
        let mut name = vec![0u16; 16_384];
        let mut data = vec![0u8; 128 * 1024];
        for index in 0.. {
            let (mut name_len, mut data_len, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
            let result = RegEnumValueW(
                handle,
                index,
                PWSTR(name.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            );
            if result == windows::Win32::Foundation::ERROR_MORE_DATA {
                continue;
            }
            if result != ERROR_SUCCESS {
                break;
            }
            if kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0 {
                let wide: Vec<u16> = data[..data_len as usize].as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
                let text = String::from_utf16_lossy(&wide);
                values.push((String::from_utf16_lossy(&name[..name_len as usize]), text.trim_end_matches('\0').to_string()));
            }
        }
        let _ = RegCloseKey(handle);
    }
    values
}

#[cfg(windows)]
fn split_key(key: &str) -> Option<(windows::Win32::System::Registry::HKEY, &str)> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    match key.split_once('\\')? {
        ("HKCU", path) => Some((HKEY_CURRENT_USER, path)),
        ("HKLM", path) => Some((HKEY_LOCAL_MACHINE, path)),
        _ => None,
    }
}

#[cfg(windows)]
fn reg_binary(key: &str, name: &str) -> Option<Vec<u8>> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_BINARY};

    let (root, path) = split_key(key)?;
    let mut data = [0u8; 64];
    let mut len = data.len() as u32;
    let result = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    result.ok().ok()?;
    Some(data[..len as usize].to_vec())
}

#[cfg(windows)]
fn reg_set_binary(key: &str, name: &str, data: &[u8]) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegSetKeyValueW, REG_BINARY};

    let (root, path) = split_key(key).ok_or("Unknown registry key")?;
    let result = unsafe {
        RegSetKeyValueW(
            root,
            &HSTRING::from(path),
            &HSTRING::from(name),
            REG_BINARY.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    };
    result.ok().map_err(|e| e.message().trim().to_string())
}

#[cfg(not(windows))]
fn reg_binary(_key: &str, _name: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
fn reg_set_binary(_key: &str, _name: &str, _data: &[u8]) -> Result<(), String> {
    Err("Only supported on Windows".to_string())
}

/// Write a text value (creating the key if needed), or delete it when `data` is None.
#[cfg(windows)]
fn reg_set(key: &str, name: &str, data: Option<&str>) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, REG_SZ};

    let (root, path) = split_key(key).ok_or("Unknown registry key")?;
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let result = match data {
        Some(text) => {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            unsafe { RegSetKeyValueW(root, &path, &name, REG_SZ.0, Some(wide.as_ptr().cast()), (wide.len() * 2) as u32) }
        }
        None => unsafe { RegDeleteKeyValueW(root, &path, &name) },
    };
    result.ok().map_err(|e| e.message().trim().to_string())
}

#[cfg(not(windows))]
fn reg_values(_key: &str) -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(not(windows))]
fn reg_set(_key: &str, _name: &str, _data: Option<&str>) -> Result<(), String> {
    Err("Only supported on Windows".to_string())
}

/// Full path of Explorer, so that no other `explorer.exe` can be picked up.
pub fn explorer_path() -> PathBuf {
    let system = system_dir();
    system.parent().unwrap_or(&system).join("explorer.exe")
}

/// Read startup entries from HKCU/HKLM Run registry keys.
pub fn collect_startup_entries() -> Vec<StartupEntry> {
    let mut entries = Vec::new();
    let keys = [
        ("HKCU", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"),
        ("HKLM", r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run"),
    ];

    for (hive, key) in keys {
        for (name, command) in reg_values(key) {
            entries.push(StartupEntry {
                name: name.clone(),
                command,
                location: key.to_string(),
                hive: hive.to_string(),
                enabled: startup_enabled(reg_binary(&approved_key(hive), &name).as_deref()),
            });
        }
    }

    entries
}

/// Where Windows and Task Manager keep whether an entry of the Run key is switched on.
fn approved_key(hive: &str) -> String {
    format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run")
}

/// The first byte is odd for a disabled entry; entries never switched off have no value.
fn startup_enabled(approved: Option<&[u8]>) -> bool {
    approved.and_then(|data| data.first()).is_none_or(|flag| flag & 1 == 0)
}

/// Switch a startup entry on or off the way Task Manager does. The entry itself stays.
pub fn set_startup_enabled(hive: &str, name: &str, enabled: bool) -> Result<(), String> {
    // 4 bytes of flags, then the time it was disabled as a FILETIME (0 when enabled).
    let mut data = [0u8; 12];
    data[0] = if enabled { 2 } else { 3 };
    if !enabled {
        let since_1970 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let filetime = (since_1970.as_secs() + 11_644_473_600) * 10_000_000;
        data[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    reg_set_binary(&approved_key(hive), name, &data)
}

/// Delete a startup entry from its Run registry key.
pub fn delete_startup_entry(location: &str, name: &str) -> Result<(), String> {
    reg_set(location, name, None)
}

/// List Windows services via `sc query state= all`.
pub fn collect_services() -> Vec<ServiceEntry> {
    let Ok(text) = check(run_system_tool("sc.exe", &["query", "state=", "all"])) else {
        return Vec::new();
    };
    let mut services = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_display: Option<String> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(v) = trimmed.strip_prefix("SERVICE_NAME:") {
            cur_name = Some(v.trim().to_string());
            cur_display = None;
        } else if let Some(v) = trimmed.strip_prefix("DISPLAY_NAME:") {
            cur_display = Some(v.trim().to_string());
        } else if let Some(v) = trimmed.strip_prefix("STATE") {
            let state = if v.contains("RUNNING") {
                "Running"
            } else if v.contains("STOPPED") {
                "Stopped"
            } else if v.contains("PAUSED") {
                "Paused"
            } else {
                "Other"
            }
            .to_string();

            if let Some(name) = cur_name.take() {
                services.push(ServiceEntry {
                    display_name: cur_display.take().unwrap_or_else(|| name.clone()),
                    name,
                    state,
                });
            }
        }
    }

    services.sort_by_cached_key(|s| s.display_name.to_lowercase());
    services
}

/// Start or stop a Windows service.
pub fn control_service(name: &str, start: bool) -> Result<(), String> {
    let verb = if start { "start" } else { "stop" };
    check(run_system_tool("sc.exe", &[verb, name])).map(drop)
}

/// The program Windows currently starts instead of Task Manager, if any.
fn taskmgr_debugger() -> Option<String> {
    reg_values(TASKMGR_KEY).into_iter().find(|(name, _)| name.eq_ignore_ascii_case("Debugger")).map(|(_, data)| data)
}

/// Whether a Debugger value points at `exe` (quoted or not).
fn points_to(debugger: &str, exe: &str) -> bool {
    debugger.trim().trim_matches('"').eq_ignore_ascii_case(exe)
}

/// Whether a Debugger value points at some copy of this app, which runs as `exe`. The user may
/// have renamed it, so the current file name counts as well as the original one.
fn is_ours(debugger: &str, exe: &str) -> bool {
    let file_name = |path: &str| path.rsplit('\\').next().unwrap_or_default().to_lowercase();
    let name = file_name(debugger.trim().trim_matches('"'));
    name == "pc-performance.exe" || name == file_name(exe)
}

fn current_exe() -> Result<String, String> {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string())
}

/// Check if Task Manager is replaced by this executable.
pub fn is_replacing_taskmgr() -> bool {
    matches!((taskmgr_debugger(), current_exe()), (Some(debugger), Ok(exe)) if points_to(&debugger, &exe))
}

/// Toggle replacing Windows Task Manager via standard IFEO Debugger key (requires Admin).
pub fn set_replace_taskmgr(enable: bool) -> Result<(), String> {
    // Another tool (e.g. Process Explorer) may own this setting; never overwrite or remove it.
    let exe = current_exe()?;
    if let Some(other) = taskmgr_debugger().filter(|d| !is_ours(d, &exe)) {
        return Err(format!("Task Manager is already replaced by another program: {other}"));
    }
    if enable {
        // Quoted, or Windows would try "C:\Program.exe" for a path under "C:\Program Files".
        reg_set(TASKMGR_KEY, "Debugger", Some(&format!("\"{exe}\"")))
    } else {
        reg_set(TASKMGR_KEY, "Debugger", None)
    }
}

/// If the user replaced Task Manager and then moved this app, point the setting at the new
/// location. Otherwise Task Manager could not be opened at all.
pub fn repair_taskmgr_replacement() {
    let (Some(debugger), Ok(exe)) = (taskmgr_debugger(), current_exe()) else {
        return;
    };
    let target = debugger.trim().trim_matches('"');
    let unquoted = !debugger.trim().starts_with('"');
    if is_ours(&debugger, &exe) && (unquoted && points_to(&debugger, &exe) || !std::path::Path::new(target).exists()) {
        let _ = set_replace_taskmgr(true);
    }
}

/// Check if the current process has admin privileges.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    unsafe { has_elevated_token(windows::Win32::System::Threading::GetCurrentProcess()) }
}

/// Check if another process has admin privileges. If it cannot be examined it is taken to have them.
#[cfg(windows)]
pub fn is_process_elevated(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true;
        };
        let elevated = has_elevated_token(process);
        let _ = CloseHandle(process);
        elevated
    }
}

#[cfg(windows)]
unsafe fn has_elevated_token(process: windows::Win32::Foundation::HANDLE) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::OpenProcessToken;

    let mut token = HANDLE::default();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_err() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0u32;
    let ok = GetTokenInformation(
        token,
        TokenElevation,
        Some(&mut elevation as *mut _ as *mut _),
        std::mem::size_of::<TOKEN_ELEVATION>() as u32,
        &mut size,
    )
    .is_ok();
    let _ = CloseHandle(token);
    ok && elevation.TokenIsElevated != 0
}

#[cfg(not(windows))]
pub fn is_process_elevated(_pid: u32) -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Start this app again with admin rights. Returns false if the user declined the prompt.
#[cfg(windows)]
pub fn relaunch_elevated(arg: &str) -> bool {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let result = unsafe {
        ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(arg), None, SW_SHOWNORMAL)
    };
    result.0 as usize > 32
}

#[cfg(not(windows))]
pub fn relaunch_elevated(_arg: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn registry_round_trip_keeps_vietnamese_text() {
        use windows::core::HSTRING;
        use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
        let path = format!(r"Software\PCPerformanceTest{}", std::process::id());
        let key = format!(r"HKCU\{path}");
        let (name, data) = ("Ứng dụng REG_ĐỌC", "\"C:\\Phần mềm\\ứng dụng.exe\" -q");

        reg_set_binary(&key, "bin", &[3, 0, 0]).unwrap();
        let binary = reg_binary(&key, "bin");
        reg_set(&key, "bin", None).unwrap();
        reg_set(&key, name, Some(data)).unwrap();
        let stored = reg_values(&key);
        let deleted = reg_set(&key, name, None);
        let left = reg_values(&key);
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path)) };

        assert_eq!(binary.as_deref(), Some(&[3u8, 0, 0][..]));
        assert!(!startup_enabled(binary.as_deref()) && startup_enabled(None) && startup_enabled(Some(&[2])));
        assert_eq!(stored, vec![(name.to_string(), data.to_string())]);
        assert!(deleted.is_ok() && left.is_empty());
        assert!(reg_set(&key, name, None).is_err(), "deleting a missing value must be reported");
    }

    #[test]
    fn taskmgr_debugger_ownership() {
        assert!(points_to("\"C:\\Apps\\pc-performance.exe\"", "c:\\apps\\PC-Performance.exe"));
        let renamed = r"C:\Apps\PerfMon.exe";
        assert!(is_ours(r"D:\old place\pc-performance.exe", renamed));
        assert!(is_ours(r#""D:\old place\perfmon.exe""#, renamed));
        assert!(!is_ours(r#""C:\Tools\procexp64.exe""#, renamed));
    }

    #[cfg(windows)]
    #[test]
    fn system_tools_run_from_system32() {
        assert_eq!(is_elevated(), is_process_elevated(std::process::id()));
        assert!(collect_services().iter().any(|s| s.state == "Running"));
        assert!(control_service("NoSuchServicePcPerf", false).is_err());
    }
}
