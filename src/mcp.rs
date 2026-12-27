use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use serde_json::{json, Value};

use crate::buffer::history::{self, HistoryRecord};
use crate::collector::ports;

/// Lightweight read-only MCP JSON-RPC 2.0 server over stdio (`--mcp`).
/// Exposes: `get_system_snapshot`, `get_top_processes`, `get_history`, `get_ports`.
pub fn run_mcp_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                send(&mut out, &error(Value::Null, -32700, &format!("Parse error: {e}")));
                continue;
            }
        };
        if let Some(response) = handle_request(&req) {
            send(&mut out, &response);
        }
    }
}

fn send(out: &mut impl Write, response: &Value) {
    let _ = writeln!(out, "{response}");
    let _ = out.flush();
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Answer one JSON-RPC message. Notifications (no `id`) never get a response.
fn handle_request(req: &Value) -> Option<Value> {
        let id = req.get("id").cloned()?;
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

        let result = match method {
            "initialize" => json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "pc-performance", "version": env!("CARGO_PKG_VERSION") }
            }),
            "ping" => json!({}),
            "tools/list" => json!({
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
                            "description": "Read recent performance history (up to 30 days). Long ranges are averaged down to 500 rows; each row keeps the time and top processes of its busiest sample.",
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
            }),
            "tools/call" => {
                let name = req
                    .pointer("/params/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let args = req
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let Some(text) = handle_tool_call(name, &args) else {
                    return Some(error(id, -32602, &format!("Unknown tool: {name}")));
                };
                json!({ "content": [{ "type": "text", "text": text }] })
            }
            _ => return Some(error(id, -32601, &format!("Method not found: {method}"))),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Run a tool. Returns None if there is no tool with this name.
fn handle_tool_call(name: &str, args: &Value) -> Option<String> {
    Some(match name {
        "get_system_snapshot" => {
            let mut sys = sysinfo::System::new_all();
            sys.refresh_cpu_usage();
            std::thread::sleep(std::time::Duration::from_millis(250));
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let disks: Vec<_> = sysinfo::Disks::new_with_refreshed_list()
                .iter()
                .map(|d| {
                    json!({
                        "mount": d.mount_point().to_string_lossy(),
                        "total_bytes": d.total_space(),
                        "available_bytes": d.available_space(),
                    })
                })
                .collect();
            let v = json!({
                "disks": disks,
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
            std::thread::sleep(std::time::Duration::from_millis(250));
            sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);

            // Share of the whole CPU (0-100), like the app itself shows.
            let cpus = sys.cpus().len().max(1) as f32;
            let mut list: Vec<_> = sys
                .processes()
                .iter()
                .map(|(pid, p)| {
                    json!({
                        "pid": pid.as_u32(),
                        "name": p.name().to_string_lossy(),
                        "cpu_pct": p.cpu_usage() / cpus,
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
            let secs = args.get("seconds").and_then(|v| v.as_i64()).unwrap_or(3600).max(0);
            let recs = history::load_recent_records(secs);
            serde_json::to_string(&downsample(recs, 500)).unwrap_or_default()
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
        _ => return None,
    })
}

/// Average `records` down to at most `max` rows, so 30 days do not flood the client.
fn downsample(records: Vec<HistoryRecord>, max: usize) -> Vec<HistoryRecord> {
    let size = records.len().div_ceil(max).max(1);
    if size == 1 {
        return records;
    }
    records
        .chunks(size)
        .map(|chunk| {
            let avg = |f: fn(&HistoryRecord) -> f64| chunk.iter().map(f).sum::<f64>() / chunk.len() as f64;
            HistoryRecord {
                cpu_pct: avg(|r| r.cpu_pct),
                ram_pct: avg(|r| r.ram_pct),
                disk_active_pct: avg(|r| r.disk_active_pct),
                net_rx_bps: avg(|r| r.net_rx_bps),
                net_tx_bps: avg(|r| r.net_tx_bps),
                // Timestamp and processes come from the busiest moment, which is what gets investigated.
                ..chunk.iter().max_by(|a, b| a.cpu_pct.total_cmp(&b.cpu_pct)).unwrap().clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_get_no_response_and_ping_does() {
        assert!(handle_request(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled" })).is_none());
        let pong = handle_request(&json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" })).unwrap();
        assert_eq!(pong, json!({ "jsonrpc": "2.0", "id": 7, "result": {} }));
    }

    #[test]
    fn unknown_tool_is_an_error() {
        let req = json!({ "id": 1, "method": "tools/call", "params": { "name": "nope" } });
        assert_eq!(handle_request(&req).unwrap()["error"]["code"], -32602);
    }

    #[test]
    fn long_history_is_averaged() {
        let rec = |i: i64| HistoryRecord {
            ts: i,
            cpu_pct: i as f64,
            ram_pct: 50.0,
            disk_active_pct: 0.0,
            net_rx_bps: 0.0,
            net_tx_bps: 0.0,
            top_processes: Vec::new(),
        };
        let out = downsample((0..1001).map(rec).collect(), 500);
        assert!(out.len() <= 500);
        assert_eq!((out[0].cpu_pct, out[0].ts), (1.0, 2));
        assert_eq!(downsample((0..3).map(rec).collect(), 500).len(), 3);
    }
}
