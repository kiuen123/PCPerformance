# PC Performance

A native Windows performance monitor built with Rust and [egui](https://github.com/emilk/egui).

- CPU, RAM, GPU, disk and network charts; CPU, GPU, memory, I/O and network use per process
- 30 days of local history with temperatures, and a "Why was it slow?" explanation for any moment
- Temperatures, fans, voltages and an estimate of drive health through [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
- Notifications for heat, full memory, full drives and programs whose memory keeps growing
- Keeps running in the notification area; optional small always-on-top window
- Tools: find what locks a file, switch startup entries on and off, Windows services, optional Task Manager replacement
- Read-only MCP server for AI assistants
- English and Vietnamese

## Download

Get `PCPerformance-win-x64.zip` from [Releases](https://github.com/kiuen123/PCPerformance/releases), unpack it into
`C:\Program Files` and start `pc-performance.exe`. Nothing else has to be installed. In other folders the app works too, but
usually without its own sensor readings (see [Sensors](#sensors)). The program is not signed, so Windows may warn before the first start.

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

The helper runs with administrator rights, so it is only started from a folder that nobody without those rights can change,
such as `C:\Program Files`. This also applies to your own builds. LibreHardwareMonitor's web server works from any folder.

The app asks for administrator rights at startup, which most sensors, services and process actions
need, and network use per process. If you decline, everything else still works.

## MCP

`pc-performance.exe --mcp` serves `get_system_snapshot`, `get_top_processes`, `get_history`,
`get_ports`, `get_sensors` and `get_disk_health` over stdio. It needs no administrator rights. Sensor data comes from the
running app or from LibreHardwareMonitor.

```json
{ "mcpServers": { "pc-performance": { "command": "C:\\path\\to\\pc-performance.exe", "args": ["--mcp"] } } }
```

## Test

```powershell
cargo test
```

## UI structure

`src/ui/` is split into three layers:

- `components/`: pure drawing blocks (cards, charts, bars, text styles, layout helpers, confirmation dialog) with no dependency on `MetricStore`.
- `panels/`: Dashboard cards (`AlertsPanel`, `CpuPanel`, `RamPanel`, `GpuPanel`, `DiskPanel`, `NetworkPanel`, `TopProcessesPanel`). Each exposes `from_store(&MetricStore)` for a short read lock and `show(&self, &mut Ui)` for rendering.
- `*_view.rs` and `dashboard.rs`: page layout, state and actions wired to the layers above.

To capture deterministic UI shape snapshots before and after refactoring, set `UI_SNAPSHOT_DIR` (and optionally `UI_SNAPSHOT_STATE` to `empty`, `single` or `multi` to run states separately):

```powershell
$env:UI_SNAPSHOT_DIR = "target/ui-snapshots/after"
$env:UI_SNAPSHOT_STATE = "multi" # optional
cargo test --locked ui_snapshot -- --ignored
```
