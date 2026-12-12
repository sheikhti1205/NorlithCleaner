using System.Runtime.InteropServices;
using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Samples the battery, when the machine has one.
/// </summary>
/// <remarks>
/// Windows reports "unknown" for the time remaining in several ordinary states: while the
/// battery is charging, when it is nearly full, and on some firmware. The figure is left out
/// rather than shown as zero, so a card never claims the machine will die in no time at all.
/// </remarks>
public sealed partial class BatterySampler
{
    private const byte BatteryFlagNoSystemBattery = 128;
    private const uint BatteryLifeTimeUnknown = 0xFFFFFFFF;
    private const byte BatteryFlagCharging = 8;

    /// <summary>Takes one reading.</summary>
    /// <returns>The reading. A machine with no battery reports that, not 0%.</returns>
    public static BatterySample Sample()
    {
        if (!GetSystemPowerStatus(out var status))
        {
            return new BatterySample(Present: false, Percent: null, Charging: false, Remaining: null);
        }

        var present = (status.BatteryFlag & BatteryFlagNoSystemBattery) == 0;

        if (!present)
        {
            return new BatterySample(Present: false, Percent: null, Charging: false, Remaining: null);
        }

        var percent = status.BatteryLifePercent == 255 ? (int?)null : status.BatteryLifePercent;
        var charging = (status.BatteryFlag & BatteryFlagCharging) != 0;
        var remaining = status.BatteryLifeTime == BatteryLifeTimeUnknown || charging
            ? (TimeSpan?)null
            : TimeSpan.FromSeconds(status.BatteryLifeTime);

        return new BatterySample(true, percent, charging, remaining);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PowerStatus
    {
        public byte AcLineStatus;

        public byte BatteryFlag;

        public byte BatteryLifePercent;

        public byte SystemStatusFlag;

        public uint BatteryLifeTime;

        public uint BatteryFullLifeTime;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetSystemPowerStatus(out PowerStatus status);
}
