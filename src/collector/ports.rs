use std::collections::HashMap;
use std::process::Command;
use crate::utils::PortEntry;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Collect active TCP/UDP listening & established ports mapped to process names.
pub fn collect_ports(pid_names: &HashMap<u32, String>) -> Vec<PortEntry> {
    let mut cmd = Command::new("netstat");
    cmd.args(["-ano"]);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = match cmd.output() {
        Ok(o) => o,
        Err(_) => return Vec::new(),
    };

    let text = String::from_utf8_lossy(&output.stdout);
    let mut entries = Vec::new();

    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let proto = parts[0];
        if proto != "TCP" && proto != "UDP" {
            continue;
        }

        let (local_addr, local_port) = split_addr_port(parts[1]);
        let (remote_addr, remote_port) = split_addr_port(parts[2]);

        let (state, pid_str) = if proto == "TCP" && parts.len() >= 5 {
            (parts[3].to_string(), parts[4])
        } else {
            ("*".to_string(), parts[3])
        };

        let pid: u32 = match pid_str.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };

        let process_name = pid_names
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| if pid == 0 { "System Idle".to_string() } else { format!("PID {}", pid) });

        entries.push(PortEntry {
            protocol: proto.to_string(),
            local_addr,
            local_port,
            remote_addr,
            remote_port,
            state,
            pid,
            process_name,
        });
    }

    entries
}

fn split_addr_port(endpoint: &str) -> (String, u16) {
    if let Some(pos) = endpoint.rfind(':') {
        let addr = endpoint[..pos].to_string();
        let port = endpoint[pos + 1..].parse::<u16>().unwrap_or(0);
        (addr, port)
    } else {
        (endpoint.to_string(), 0)
    }
}
