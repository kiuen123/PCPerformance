use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use chrono::{DateTime, Local};
use serde_json::{json, Value};

use crate::buffer::history::{self, HistoryRecord};
use crate::collector::lhm_client::{self, LhmSnapshot, Readings};
use crate::collector::ports;

/// History records older than this are not offered as current readings.
const MAX_RECORD_AGE_SECS: i64 = 60;
const SOURCE_WEB: &str = "LibreHardwareMonitor web server (live)";
const SOURCE_APP: &str = "PC Performance (latest reading of the running app)";
const SOURCE_HISTORY: &str = "PC Performance history (latest record)";
const NO_SENSOR_DATA: &str = "No sensor data available. Start PC Performance as administrator (it saves its readings every 10 seconds), or start LibreHardwareMonitor and turn on its Remote Web Server (port 8085), then try again.";

/// Lightweight read-only MCP JSON-RPC 2.0 server over stdio (`--mcp`).
/// Exposes: `get_system_snapshot`, `get_top_processes`, `get_history`, `get_ports`,
/// `get_sensors`, `get_disk_health`.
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
                            "description": "Read recent performance history (up to 30 days). Long ranges are averaged down to 500 rows; each row keeps the time and top processes of its busiest sample. Temperature, power and GPU fields are left out where there was no reading.",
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
                        },
                        {
                            "name": "get_sensors",
                            "description": "Get temperatures, fans, power and GPU readings, with their source and time (read-only). null means not reported.",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "get_disk_health",
                            "description": "Get per-drive temperature, life left, power-on hours, data read/written and an estimated verdict with reasons (read-only). null means not reported. The verdict is an estimate, not a substitute for backups.",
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
        "get_sensors" | "get_disk_health" => {
            let now = Local::now().timestamp();
            let live = lhm_client::read_web_once()
                .map(|(readings, snapshot)| Live { source: SOURCE_WEB, ts: now, readings, snapshot })
                .or_else(|| {
                    let saved = lhm_client::read_saved_sensors().filter(|s| (0..MAX_RECORD_AGE_SECS).contains(&(now - s.ts)))?;
                    Some(Live { source: SOURCE_APP, ts: saved.ts, readings: saved.readings, snapshot: saved.snapshot })
                });
            let recent = if live.is_none() { newest_record(history::load_recent_records(MAX_RECORD_AGE_SECS), now) } else { None };
            let report = if name == "get_sensors" {
                sensors_report(live.as_ref(), recent.as_ref(), now)
            } else {
                disk_health_report(live.as_ref(), recent.as_ref(), now)
            };
            serde_json::to_string_pretty(&report).unwrap_or_default()
        }
        _ => return None,
    })
}

fn newest_record(records: Vec<HistoryRecord>, now: i64) -> Option<HistoryRecord> {
    records.into_iter().filter(|r| (0..MAX_RECORD_AGE_SECS).contains(&(now - r.ts))).max_by_key(|r| r.ts)
}

fn local_time(ts: i64) -> Option<String> {
    Some(DateTime::from_timestamp(ts, 0)?.with_timezone(&Local).to_rfc3339())
}

/// The sensor code uses 0 for "not reported" in plain number fields.
fn reported(v: f64) -> Option<f64> {
    (v > 0.0).then_some(v)
}

/// Full sensor data and where it came from.
struct Live {
    source: &'static str,
    ts: i64,
    readings: Readings,
    snapshot: LhmSnapshot,
}

fn sensors_report(live: Option<&Live>, recent: Option<&HistoryRecord>, now: i64) -> Value {
    if let Some(live) = live {
        let (cpu, snap) = (&live.readings, &live.snapshot);
        let gpus: Vec<_> = snap
            .gpus
            .iter()
            .map(|g| {
                json!({
                    "name": g.name,
                    "load_pct": g.load,
                    "temp_c": reported(g.temp),
                    "power_w": reported(g.power),
                    "clock_mhz": reported(g.clock),
                    "fan_pct": g.fan_pct,
                    // 0 RPM is only believable when the fan is also set to 0 %.
                    "fan_rpm": reported(g.fan_rpm).or(g.fan_pct.filter(|p| *p == 0.0)),
                })
            })
            .collect();
        let fans: Vec<_> =
            snap.fans.iter().map(|f| json!({ "name": f.name, "hardware": f.hardware, "rpm": f.rpm })).collect();
        let disks: Vec<_> = snap.disks.iter().map(|d| json!({ "name": d.name, "temp_c": reported(d.temp) })).collect();
        return json!({
            "source": live.source,
            "time": local_time(live.ts),
            "cpu": { "temp_c": cpu.cpu_temp, "power_w": cpu.cpu_power, "load_pct": cpu.cpu_load, "clock_mhz": cpu.cpu_clock },
            "memory_temp_c": snap.memory_temp,
            "gpus": gpus,
            "fans": fans,
            "disks": disks,
        });
    }
    let Some(r) = recent else {
        return json!({ "source": null, "message": NO_SENSOR_DATA });
    };
    json!({
        "source": SOURCE_HISTORY,
        "time": local_time(r.ts),
        "age_seconds": now - r.ts,
        "cpu": { "temp_c": r.cpu_temp_c, "power_w": r.cpu_power_w, "load_pct": r.cpu_pct },
        "gpu": { "load_pct": r.gpu_pct, "temp_c": r.gpu_temp_c, "power_w": r.gpu_power_w },
        "hottest_disk_temp_c": r.disk_temp_c,
        "fans": null,
        "message": "The history holds no fan or per-device values. For those, start LibreHardwareMonitor with its Remote Web Server on (port 8085).",
    })
}

fn disk_health_report(live: Option<&Live>, recent: Option<&HistoryRecord>, now: i64) -> Value {
    if let Some(live) = live {
        let snap = &live.snapshot;
        let drives: Vec<_> = snap
            .disks
            .iter()
            .map(|d| {
                let (verdict, reasons) = lhm_client::health(d);
                json!({
                    "name": d.name,
                    "verdict": verdict.label(true),
                    "reasons": reasons.into_iter().map(|r| r.text(true)).collect::<Vec<_>>(),
                    "temp_c": reported(d.temp),
                    "warning_temp_c": d.warn_temp,
                    "life_left_pct": d.life_pct,
                    "available_spare_pct": d.available_spare_pct,
                    "power_on_hours": d.power_on_hours,
                    "total_read_gb": d.total_read_gb,
                    "total_written_gb": d.total_written_gb,
                })
            })
            .collect();
        let message = if drives.is_empty() {
            "No drives are reported. If LibreHardwareMonitor is running, run it as administrator and enable storage devices in its Hardware menu."
        } else {
            "Verdicts are estimates from what each drive reports, not a substitute for backups."
        };
        return json!({ "source": live.source, "time": local_time(live.ts), "drives": drives, "message": message });
    }
    let Some(r) = recent else {
        return json!({ "source": null, "drives": null, "message": NO_SENSOR_DATA });
    };
    json!({
        "source": SOURCE_HISTORY,
        "time": local_time(r.ts),
        "age_seconds": now - r.ts,
        "drives": null,
        "hottest_disk_temp_c": r.disk_temp_c,
        "message": "The history holds only the hottest drive temperature, so no drive can be judged. See the Sensors page of PC Performance, or start LibreHardwareMonitor with its Remote Web Server on (port 8085).",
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
            // Only over the samples that have a reading; None if there are none.
            let avg_present = |f: fn(&HistoryRecord) -> Option<f64>| {
                let values: Vec<f64> = chunk.iter().filter_map(f).collect();
                (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
            };
            HistoryRecord {
                cpu_pct: avg(|r| r.cpu_pct),
                ram_pct: avg(|r| r.ram_pct),
                disk_active_pct: avg(|r| r.disk_active_pct),
                net_rx_bps: avg(|r| r.net_rx_bps),
                net_tx_bps: avg(|r| r.net_tx_bps),
                cpu_temp_c: avg_present(|r| r.cpu_temp_c),
                cpu_power_w: avg_present(|r| r.cpu_power_w),
                gpu_pct: avg_present(|r| r.gpu_pct),
                gpu_temp_c: avg_present(|r| r.gpu_temp_c),
                gpu_power_w: avg_present(|r| r.gpu_power_w),
                disk_temp_c: avg_present(|r| r.disk_temp_c),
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
            ..Default::default()
        };
        let out = downsample((0..1001).map(rec).collect(), 500);
        assert!(out.len() <= 500);
        assert_eq!((out[0].cpu_pct, out[0].ts), (1.0, 2));
        assert_eq!(downsample((0..3).map(rec).collect(), 500).len(), 3);
    }

    #[test]
    fn missing_history_sensors_do_not_count_as_zero() {
        let rec = |cpu_temp_c| HistoryRecord { cpu_temp_c, ..Default::default() };
        let out = downsample(vec![rec(Some(40.0)), rec(None), rec(Some(60.0)), rec(None), rec(None), rec(None)], 2);
        assert_eq!((out[0].cpu_temp_c, out[1].cpu_temp_c), (Some(50.0), None));
    }

    #[test]
    fn new_tools_are_listed() {
        let list = handle_request(&json!({ "id": 1, "method": "tools/list" })).unwrap();
        let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"get_sensors") && names.contains(&"get_disk_health"));
    }

    #[test]
    fn live_sensors_report_missing_values_as_null() {
        let snap = LhmSnapshot {
            gpus: vec![lhm_client::GpuSensor { name: "gpu".into(), temp: 50.0, ..Default::default() }],
            disks: vec![lhm_client::DiskSensor { name: "ssd".into(), life_pct: Some(5.0), ..Default::default() }],
            ..Default::default()
        };
        let live = Live { source: SOURCE_WEB, ts: 1_000, readings: Readings::default(), snapshot: snap };
        let health = disk_health_report(Some(&live), None, 1_000);
        assert_eq!(health["drives"][0]["verdict"], "Replace soon");
        assert_eq!(health["drives"][0]["reasons"].as_array().unwrap().len(), 1);
        assert!(health["drives"][0]["temp_c"].is_null());

        let v = sensors_report(Some(&live), None, 1_000);
        assert_eq!((&v["source"], &v["gpus"][0]["temp_c"]), (&json!(SOURCE_WEB), &json!(50.0)));
        assert!(v["cpu"]["temp_c"].is_null() && v["gpus"][0]["power_w"].is_null() && v["gpus"][0]["fan_rpm"].is_null());
    }

    #[test]
    fn history_is_used_only_while_fresh() {
        let rec = |ts| HistoryRecord { ts, cpu_temp_c: Some(ts as f64), ..Default::default() };
        assert!(newest_record(vec![rec(940), rec(1_010)], 1_000).is_none(), "too old, or in the future");
        let newest = newest_record(vec![rec(950), rec(990), rec(980)], 1_000).unwrap();
        let v = sensors_report(None, Some(&newest), 1_000);
        assert_eq!((&v["source"], &v["age_seconds"], &v["cpu"]["temp_c"]), (&json!(SOURCE_HISTORY), &json!(10), &json!(990.0)));
        assert!(v["gpu"]["temp_c"].is_null());
        assert!(disk_health_report(None, Some(&newest), 1_000)["drives"].is_null());

        for v in [sensors_report(None, None, 1_000), disk_health_report(None, None, 1_000)] {
            assert_eq!((&v["source"], &v["message"]), (&Value::Null, &json!(NO_SENSOR_DATA)));
        }
    }
}
