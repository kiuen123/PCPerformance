use std::process::Command;
use crate::utils::{ServiceEntry, StartupEntry};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

fn hidden_cmd(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Read startup entries from HKCU/HKLM Run registry keys.
pub fn collect_startup_entries() -> Vec<StartupEntry> {
    let mut entries = Vec::new();
    let keys = [
        ("HKCU", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"),
        ("HKLM", r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run"),
    ];

    for (hive, key) in keys {
        let output = match hidden_cmd("reg").args(["query", key]).output() {
            Ok(o) if o.status.success() => o,
            _ => continue,
        };
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("HKEY_") {
                continue;
            }
            // Format: <Name>    REG_SZ|REG_EXPAND_SZ    <Command>
            if let Some(idx) = trimmed.find("REG_") {
                let name = trimmed[..idx].trim().to_string();
                let rest = &trimmed[idx..];
                if let Some(space_pos) = rest.find(char::is_whitespace) {
                    let command = rest[space_pos..].trim().to_string();
                    if !name.is_empty() {
                        entries.push(StartupEntry {
                            name,
                            command,
                            location: key.to_string(),
                            hive: hive.to_string(),
                        });
                    }
                }
            }
        }
    }

    entries
}

/// Delete a startup entry from its Run registry key.
pub fn delete_startup_entry(location: &str, name: &str) -> Result<(), String> {
    let out = hidden_cmd("reg")
        .args(["delete", location, "/v", name, "/f"])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// List Windows services via `sc query state= all`.
pub fn collect_services() -> Vec<ServiceEntry> {
    let output = match hidden_cmd("sc").args(["query", "state=", "all"]).output() {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };

    let text = String::from_utf8_lossy(&output.stdout);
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

    services.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    services
}

/// Start or stop a Windows service.
pub fn control_service(name: &str, start: bool) -> Result<(), String> {
    let verb = if start { "start" } else { "stop" };
    let out = hidden_cmd("sc")
        .args([verb, name])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if err.is_empty() {
            String::from_utf8_lossy(&out.stderr).trim().to_string()
        } else {
            err
        })
    }
}

/// Check if Task Manager replacement IFEO key is set to this executable.
pub fn is_replacing_taskmgr() -> bool {
    let key = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
    let out = hidden_cmd("reg").args(["query", key, "/v", "Debugger"]).output();
    if let Ok(o) = out {
        if o.status.success() {
            let text = String::from_utf8_lossy(&o.stdout).to_lowercase();
            return text.contains("pc-performance");
        }
    }
    false
}

/// Toggle replacing Windows Task Manager via standard IFEO Debugger key (requires Admin).
pub fn set_replace_taskmgr(enable: bool) -> Result<(), String> {
    let key = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
    let out = if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe_str = exe.to_string_lossy().to_string();
        hidden_cmd("reg")
            .args(["add", key, "/v", "Debugger", "/t", "REG_SZ", "/d", &exe_str, "/f"])
            .output()
            .map_err(|e| e.to_string())?
    } else {
        hidden_cmd("reg")
            .args(["delete", key, "/v", "Debugger", "/f"])
            .output()
            .map_err(|e| e.to_string())?
    };

    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}
