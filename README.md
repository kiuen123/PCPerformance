# PC Performance

A native Windows performance monitor built with Rust and [egui](https://github.com/emilk/egui).

- CPU, RAM, GPU, disk and network charts, per-process usage, 30 days of local history
- Temperatures, fans, voltages and drive health through [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
- Tools: find what locks a file, startup entries, Windows services, optional Task Manager replacement
- Read-only MCP server for AI assistants
- English and Vietnamese

## Build

Requires Rust, and the .NET 10 SDK or newer for the sensor helper.

```powershell
dotnet build lhm_helper -c Release -o lhm_helper/bin_out
cargo build --release
```

The app is `target/release/pc-performance.exe`. To move it elsewhere, copy the contents of
`lhm_helper/bin_out` next to it, or into `lhm_helper/bin_out` beside it.

## Sensors

If LibreHardwareMonitor is running with its Remote Web Server on port 8085, the app reads from it.
Otherwise it starts the bundled helper, and it switches between the two by itself.

The app asks for administrator rights at startup, which most sensors, services and process actions
need. If you decline, everything else still works.

## MCP

`pc-performance.exe --mcp` serves `get_system_snapshot`, `get_top_processes`, `get_history` and
`get_ports` over stdio. It needs no administrator rights.

```json
{ "mcpServers": { "pc-performance": { "command": "C:\\path\\to\\pc-performance.exe", "args": ["--mcp"] } } }
```

## Test

```powershell
cargo test
```
