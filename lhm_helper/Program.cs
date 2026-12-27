using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using LibreHardwareMonitor.Hardware;

namespace LhmHelper;

class UpdateVisitor : IVisitor
{
    public void VisitComputer(IComputer computer)
    {
        computer.Traverse(this);
    }
    public void VisitHardware(IHardware hardware)
    {
        hardware.Update();
        foreach (IHardware subHardware in hardware.SubHardware)
            subHardware.Accept(this);
    }
    public void VisitSensor(ISensor sensor) { }
    public void VisitParameter(IParameter parameter) { }
}

class FanSensorDto
{
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("hardware")] public string Hardware { get; set; } = "";
    [JsonPropertyName("rpm")] public double Rpm { get; set; }
}

class VoltageSensorDto
{
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("hardware")] public string Hardware { get; set; } = "";
    [JsonPropertyName("volts")] public double Volts { get; set; }
}

class GpuSensorDto
{
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("load")] public double? Load { get; set; }
    [JsonPropertyName("temp")] public double Temp { get; set; }
    [JsonPropertyName("power")] public double Power { get; set; }
    [JsonPropertyName("clock")] public double Clock { get; set; }
    [JsonPropertyName("fan_pct")] public double? FanPct { get; set; }
    [JsonPropertyName("fan_rpm")] public double FanRpm { get; set; }
}

class DiskSensorDto
{
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("temp")] public double Temp { get; set; }
    [JsonPropertyName("life_pct")] public double? LifePct { get; set; }
    [JsonPropertyName("total_read_gb")] public double? TotalReadGb { get; set; }
    [JsonPropertyName("total_written_gb")] public double? TotalWrittenGb { get; set; }
    [JsonPropertyName("power_on_hours")] public double? PowerOnHours { get; set; }
    [JsonPropertyName("available_spare_pct")] public double? AvailableSparePct { get; set; }
    [JsonPropertyName("warn_temp")] public double? WarnTemp { get; set; }
}

class BatterySensorDto
{
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("charge_pct")] public double? ChargePct { get; set; }
    [JsonPropertyName("charge_rate_w")] public double? ChargeRateW { get; set; }
    [JsonPropertyName("voltage_v")] public double? VoltageV { get; set; }
}

class TelemetryDto
{
    [JsonPropertyName("cpu_temp")] public double CpuTemp { get; set; }
    [JsonPropertyName("gpu_temp")] public double GpuTemp { get; set; }
    [JsonPropertyName("cpu_load")] public double CpuLoad { get; set; }
    [JsonPropertyName("cpu_power")] public double CpuPower { get; set; }
    [JsonPropertyName("cpu_clock")] public double CpuClock { get; set; }
    [JsonPropertyName("memory_temp")] public double MemoryTemp { get; set; }
    [JsonPropertyName("fans")] public List<FanSensorDto> Fans { get; set; } = new();
    [JsonPropertyName("voltages")] public List<VoltageSensorDto> Voltages { get; set; } = new();
    [JsonPropertyName("gpus")] public List<GpuSensorDto> Gpus { get; set; } = new();
    [JsonPropertyName("disks")] public List<DiskSensorDto> Disks { get; set; } = new();
    [JsonPropertyName("battery")] public BatterySensorDto? Battery { get; set; }
}

class Program
{
    static double Round1(double v) => double.IsFinite(v) ? Math.Round(v, 1) : 0.0;
    static double Round3(double v) => double.IsFinite(v) ? Math.Round(v, 3) : 0.0;

    // Drives and memory modules also list their limits (e.g. "Critical Temperature") as temperatures.
    static bool IsTempLimit(string nameLower) =>
        nameLower.Contains("warning") || nameLower.Contains("critical") || nameLower.Contains("limit") ||
        nameLower.Contains("threshold") || nameLower.Contains("distance");

    static void Main()
    {
        // stdin is a pipe held by the main app. It closes when that app ends, even by a crash.
        new Thread(() =>
        {
            while (Console.In.Read() != -1) { }
            Environment.Exit(0);
        }) { IsBackground = true }.Start();

        var computer = new Computer
        {
            IsCpuEnabled = true,
            IsGpuEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsStorageEnabled = true,
            IsMemoryEnabled = true,
            IsBatteryEnabled = true
        };

        try
        {
            computer.Open();
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Failed to open computer: {ex.Message}");
            return;
        }

        var updateVisitor = new UpdateVisitor();
        var jsonOptions = new JsonSerializerOptions
        {
            DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull
        };

        while (true)
        {
            try
            {
                computer.Accept(updateVisitor);
                var dto = ReadMetrics(computer);
                string json = JsonSerializer.Serialize(dto, jsonOptions);

                Console.WriteLine(json);
                Console.Out.Flush();
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine($"Sensor update error: {ex.Message}");
            }

            Thread.Sleep(1000);
        }
    }

    static void CollectFansAndVoltages(IHardware hardware, TelemetryDto dto)
    {
        foreach (ISensor sensor in hardware.Sensors)
        {
            if (!sensor.Value.HasValue) continue;
            double val = sensor.Value.Value;
            if (!double.IsFinite(val)) continue;

            if (sensor.SensorType == SensorType.Fan && val >= 0)
            {
                dto.Fans.Add(new FanSensorDto
                {
                    Name = sensor.Name,
                    Hardware = hardware.Name,
                    Rpm = Round1(val)
                });
            }
            else if (sensor.SensorType == SensorType.Voltage && val > 0)
            {
                dto.Voltages.Add(new VoltageSensorDto
                {
                    Name = sensor.Name,
                    Hardware = hardware.Name,
                    Volts = Round3(val)
                });
            }
        }

        foreach (IHardware sub in hardware.SubHardware)
        {
            CollectFansAndVoltages(sub, dto);
        }
    }

    static TelemetryDto ReadMetrics(Computer computer)
    {
        var dto = new TelemetryDto();
        double mbCpuTemp = 0.0;

        foreach (IHardware hardware in computer.Hardware)
        {
            CollectFansAndVoltages(hardware, dto);

            if (hardware.HardwareType == HardwareType.Cpu)
            {
                double packageTemp = 0.0;
                double tdieTemp = 0.0;
                double coreMaxTemp = 0.0;
                double anyTemp = 0.0;
                double clockSum = 0.0;
                int clockCount = 0;

                foreach (ISensor sensor in hardware.Sensors)
                {
                    if (!sensor.Value.HasValue) continue;
                    string nameLower = sensor.Name.ToLower(CultureInfo.InvariantCulture);
                    double val = sensor.Value.Value;
                    if (!double.IsFinite(val)) continue;

                    if (sensor.SensorType == SensorType.Temperature && val > 0 && !IsTempLimit(nameLower))
                    {
                        if (nameLower.Contains("package"))
                            packageTemp = val;
                        else if (nameLower.Contains("tdie") || nameLower.Contains("tctl"))
                            tdieTemp = val;
                        else if ((nameLower.Contains("core") || nameLower.Contains("ccd")) && nameLower.Contains("max"))
                            coreMaxTemp = val;

                        if (val > anyTemp)
                            anyTemp = val;
                    }
                    else if (sensor.SensorType == SensorType.Load && nameLower.Contains("total"))
                    {
                        dto.CpuLoad = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Power && val > 0)
                    {
                        if (nameLower.Contains("package") || nameLower.Contains("total"))
                            dto.CpuPower = Round1(val);
                        else if (dto.CpuPower == 0.0 && nameLower.Contains("cpu"))
                            dto.CpuPower = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Clock && val > 0 &&
                             !nameLower.Contains("bus") && !nameLower.Contains("memory"))
                    {
                        if (nameLower.Contains("core"))
                        {
                            clockSum += val;
                            clockCount++;
                        }
                    }
                }

                if (clockCount > 0) dto.CpuClock = Round1(clockSum / clockCount);
                if (packageTemp > 0) dto.CpuTemp = Round1(packageTemp);
                else if (tdieTemp > 0) dto.CpuTemp = Round1(tdieTemp);
                else if (coreMaxTemp > 0) dto.CpuTemp = Round1(coreMaxTemp);
                else if (anyTemp > 0) dto.CpuTemp = Round1(anyTemp);
            }
            else if (hardware.HardwareType == HardwareType.Motherboard)
            {
                foreach (IHardware sub in hardware.SubHardware)
                {
                    if (sub.HardwareType == HardwareType.SuperIO)
                    {
                        foreach (ISensor sensor in sub.Sensors)
                        {
                            if (sensor.SensorType == SensorType.Temperature && sensor.Value.HasValue && sensor.Value.Value > 0)
                            {
                                string nameLower = sensor.Name.ToLower(CultureInfo.InvariantCulture);
                                if (nameLower.Contains("cpu") || nameLower.Contains("peci"))
                                {
                                    mbCpuTemp = sensor.Value.Value;
                                }
                            }
                        }
                    }
                }
            }
            else if (hardware.HardwareType == HardwareType.GpuNvidia ||
                     hardware.HardwareType == HardwareType.GpuAmd ||
                     hardware.HardwareType == HardwareType.GpuIntel)
            {
                var gpuDto = new GpuSensorDto { Name = hardware.Name };
                foreach (ISensor sensor in hardware.Sensors)
                {
                    if (!sensor.Value.HasValue) continue;
                    double val = sensor.Value.Value;
                    if (!double.IsFinite(val)) continue;
                    string nameLower = sensor.Name.ToLower(CultureInfo.InvariantCulture);

                    if (sensor.SensorType == SensorType.Temperature && val > 0)
                    {
                        if (gpuDto.Temp == 0.0 || nameLower.Contains("core"))
                            gpuDto.Temp = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Load && nameLower.Contains("core") && val >= 0)
                    {
                        gpuDto.Load = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Load && nameLower == "d3d 3d" && val >= 0)
                    {
                        gpuDto.Load ??= Round1(val); // integrated GPUs only report Direct3D engines
                    }
                    else if (sensor.SensorType == SensorType.Power && val > 0)
                    {
                        if (gpuDto.Power == 0.0 || nameLower.Contains("package") || nameLower.Contains("total") || nameLower.Contains("core"))
                            gpuDto.Power = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Clock && nameLower.Contains("core") && val > 0)
                    {
                        gpuDto.Clock = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Control && nameLower.Contains("fan") && val >= 0)
                    {
                        gpuDto.FanPct = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Fan && val >= 0)
                    {
                        if (gpuDto.FanRpm == 0.0) gpuDto.FanRpm = Round1(val);
                    }
                }

                if (dto.GpuTemp == 0.0 && gpuDto.Temp > 0.0)
                    dto.GpuTemp = gpuDto.Temp;

                dto.Gpus.Add(gpuDto);
            }
            else if (hardware.HardwareType == HardwareType.Storage)
            {
                var diskDto = new DiskSensorDto { Name = hardware.Name };
                double mainTemp = 0.0;
                foreach (ISensor sensor in hardware.Sensors)
                {
                    if (!sensor.Value.HasValue) continue;
                    double val = sensor.Value.Value;
                    if (!double.IsFinite(val)) continue;
                    string nameLower = sensor.Name.ToLower(CultureInfo.InvariantCulture);

                    if (sensor.SensorType == SensorType.Temperature && val > 0 && !IsTempLimit(nameLower))
                    {
                        if (val > diskDto.Temp) diskDto.Temp = Round1(val);
                        if (nameLower == "temperature" || nameLower == "composite temperature") mainTemp = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Temperature && val > 0 && nameLower.Contains("warning"))
                    {
                        diskDto.WarnTemp = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Level && (nameLower.Contains("life") || nameLower.Contains("health")))
                    {
                        diskDto.LifePct = Round1(val);
                    }
                    // What older versions report instead of the life left
                    else if (sensor.SensorType == SensorType.Level && nameLower == "percentage used")
                    {
                        diskDto.LifePct ??= Round1(Math.Max(0.0, 100.0 - val));
                    }
                    // Exact name: "Available Spare Threshold" is a limit.
                    else if (sensor.SensorType == SensorType.Level && nameLower == "available spare")
                    {
                        diskDto.AvailableSparePct = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Factor && nameLower == "power on hours" && val > 0)
                    {
                        diskDto.PowerOnHours = Round1(val);
                    }
                    else if (sensor.SensorType == SensorType.Data)
                    {
                        if (nameLower.Contains("written"))
                            diskDto.TotalWrittenGb = Round1(val);
                        else if (nameLower.Contains("read"))
                            diskDto.TotalReadGb = Round1(val);
                    }
                }
                // The drive's limits refer to its main temperature. Extra sensors may run much hotter.
                if (mainTemp > 0) diskDto.Temp = mainTemp;
                dto.Disks.Add(diskDto);
            }
            else if (hardware.HardwareType == HardwareType.Memory)
            {
                foreach (ISensor sensor in hardware.Sensors)
                {
                    if (sensor.SensorType == SensorType.Temperature && sensor.Value.HasValue && sensor.Value.Value > 0)
                    {
                        double val = sensor.Value.Value;
                        if (double.IsFinite(val) && val > dto.MemoryTemp && !IsTempLimit(sensor.Name.ToLowerInvariant()))
                            dto.MemoryTemp = Round1(val);
                    }
                }
            }
            else if (hardware.HardwareType == HardwareType.Battery)
            {
                var bat = new BatterySensorDto { Name = hardware.Name };
                foreach (ISensor sensor in hardware.Sensors)
                {
                    if (!sensor.Value.HasValue) continue;
                    double val = sensor.Value.Value;
                    if (!double.IsFinite(val)) continue;
                    string nameLower = sensor.Name.ToLower(CultureInfo.InvariantCulture);

                    if (sensor.SensorType == SensorType.Level && nameLower.Contains("charge"))
                        bat.ChargePct = Round1(val);
                    else if (sensor.SensorType == SensorType.Power && nameLower.Contains("rate"))
                        bat.ChargeRateW = Round1(val);
                    else if (sensor.SensorType == SensorType.Voltage)
                        bat.VoltageV = Round3(val);
                }
                if (bat.ChargePct.HasValue || bat.VoltageV.HasValue)
                    dto.Battery = bat;
            }
        }

        if (dto.CpuTemp == 0.0 && mbCpuTemp > 0.0)
        {
            dto.CpuTemp = Round1(mbCpuTemp);
        }

        return dto;
    }
}
