use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use serde_json::{json, Value};

use crate::buffer::history;
use crate::collector::ports;

/// Lightweight read-only MCP JSON-RPC 2.0 server over stdio (`--mcp`).
/// Exposes: `get_system_snapshot`, `get_top_processes`, `get_history`, `get_ports`.
pub fn run_mcp_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines().flatten() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        let response = match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "pc-performance", "version": "0.1.0" }
                }
            })),
            "notifications/initialized" => None,
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "get_system_snapshot",
                            "description": "Get current CPU, RAM, and disk snapshot (read-only).",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "get_top_processes",
                            "description": "Get top processes by CPU or memory usage (read-only).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "limit": { "type": "integer", "default": 15 },
                                    "sort_by": { "type": "string", "enum": ["cpu", "memory"], "default": "cpu" }
                                }
                            }
                        },
                        {
                            "name": "get_history",
                            "description": "Read historical performance snapshots (in seconds, up to 30 days).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "seconds": { "type": "integer", "default": 3600 }
                                }
                            }
                        },
                        {
                            "name": "get_ports",
                            "description": "List active TCP/UDP ports mapped to process names (read-only).",
                            "inputSchema": { "type": "object", "properties": {} }
                        }
                    ]
                }
            })),
            "tools/call" => {
                let name = req
                    .pointer("/params/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let args = req
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let text = handle_tool_call(name, &args);
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }]
                    }
                }))
            }
            _ => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {}", method) }
            })),
        };

        if let Some(resp) = response {
            if let Ok(s) = serde_json::to_string(&resp) {
                let _ = writeln!(out, "{}", s);
                let _ = out.flush();
            }
        }
    }
}

fn handle_tool_call(name: &str, args: &Value) -> String {
    match name {
        "get_system_snapshot" => {
            let mut sys = sysinfo::System::new_all();
            sys.refresh_cpu_usage();
            std::thread::sleep(std::time::Duration::from_millis(150));
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let v = json!({
                "cpu_usage_pct": sys.global_cpu_usage(),
                "ram_used_bytes": sys.used_memory(),
                "ram_total_bytes": sys.total_memory(),
                "swap_used_bytes": sys.used_swap(),
                "hostname": sysinfo::System::host_name(),
                "os": sysinfo::System::name(),
            });
            serde_json::to_string_pretty(&v).unwrap_or_default()
        }
        "get_top_processes" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(15) as usize;
            let sort_by = args.get("sort_by").and_then(|v| v.as_str()).unwrap_or("cpu");
            let mut sys = sysinfo::System::new_all();
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            std::thread::sleep(std::time::Duration::from_millis(150));
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);

            let mut list: Vec<_> = sys
                .processes()
                .iter()
                .map(|(pid, p)| {
                    json!({
                        "pid": pid.as_u32(),
                        "name": p.name().to_string_lossy(),
                        "cpu_pct": p.cpu_usage(),
                        "memory_bytes": p.memory(),
                    })
                })
                .collect();

            if sort_by == "memory" {
                list.sort_by(|a, b| {
                    b["memory_bytes"]
                        .as_u64()
                        .unwrap_or(0)
                        .cmp(&a["memory_bytes"].as_u64().unwrap_or(0))
                });
            } else {
                list.sort_by(|a, b| {
                    b["cpu_pct"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .partial_cmp(&a["cpu_pct"].as_f64().unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            list.truncate(limit);
            serde_json::to_string_pretty(&list).unwrap_or_default()
        }
        "get_history" => {
            let secs = args.get("seconds").and_then(|v| v.as_i64()).unwrap_or(3600);
            let recs = history::load_recent_records(secs);
            serde_json::to_string_pretty(&recs).unwrap_or_default()
        }
        "get_ports" => {
            let mut sys = sysinfo::System::new();
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
            let pid_names: HashMap<u32, String> = sys
                .processes()
                .iter()
                .map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().to_string()))
                .collect();
            let entries = ports::collect_ports(&pid_names);
            let list: Vec<_> = entries
                .into_iter()
                .map(|e| {
                    json!({
                        "protocol": e.protocol,
                        "local": format!("{}:{}", e.local_addr, e.local_port),
                        "remote": format!("{}:{}", e.remote_addr, e.remote_port),
                        "state": e.state,
                        "pid": e.pid,
                        "process": e.process_name,
                    })
                })
                .collect();
            serde_json::to_string_pretty(&list).unwrap_or_default()
        }
        _ => format!("Unknown tool: {}", name),
    }
}
