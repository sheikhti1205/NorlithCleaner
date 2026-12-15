using System.Globalization;
using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The two lines a compact side card shows for one reading: the figure, and one supporting
/// detail that says what the figure is about.
/// </summary>
/// <remarks>
/// <para>
/// The card is narrow, so each reading gets exactly one supporting line rather than a list.
/// What belongs on that line is chosen here, away from the window, so the rule can be tested
/// against a fixture instead of a screenshot: an unavailable counter keeps its reason, a
/// missing figure stays missing instead of becoming zero, and nothing that is not measured
/// is guessed.
/// </para>
/// <para>
/// The side card never shows volume fullness or a media title. Those belong to the larger
/// panel; a strip of one-line cards stays about what the machine is doing right now.
/// </para>
/// </remarks>
public static class RailCardText
{
    /// <summary>The figure the card leads with.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="sample">The observation to draw from.</param>
    /// <returns>A short figure such as <c>42%</c>, or an em dash when there is none.</returns>
    public static string Headline(RailItem item, RailSample sample)
    {
        ArgumentNullException.ThrowIfNull(sample);

        return item switch
        {
            RailItem.Cpu => Reading(sample.Cpu.Total),
            RailItem.Gpu => Reading(sample.Gpu.Total),
            RailItem.Memory => MemoryPercent(sample.Memory),
            RailItem.Disk => Reading(sample.Disk.Activity),
            _ => sample.Battery?.Percent is { } percent
                ? MetricFormat.Percent(percent)
                : "—",
        };
    }

    /// <summary>The one line of detail under the figure.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="sample">The observation to draw from.</param>
    /// <returns>One short sentence, or null when the figure needs nothing more.</returns>
    public static string? Line(RailItem item, RailSample sample)
    {
        ArgumentNullException.ThrowIfNull(sample);

        return item switch
        {
            RailItem.Cpu => CpuLine(sample.Cpu),
            RailItem.Gpu => GpuLine(sample.Gpu),
            RailItem.Memory => MemoryLine(sample.Memory),
            RailItem.Disk => DiskLine(sample.Disk),
            _ => BatteryLine(sample.Battery),
        };
    }

    private static string Reading(MetricReading reading) =>
        reading.Percent is { } percent ? MetricFormat.Percent(percent) : "—";

    private static string MemoryPercent(MemorySnapshot memory) =>
        memory.TotalPhysicalBytes == 0
            ? "—"
            : MetricFormat.Percent(
                memory.UsedPhysicalBytes * 100.0 / memory.TotalPhysicalBytes);

    private static string? MemoryLine(MemorySnapshot memory) =>
        memory.TotalPhysicalBytes == 0
            ? null
            : MetricFormat.Bytes(memory.UsedPhysicalBytes)
                + " of "
                + MetricFormat.Bytes(memory.TotalPhysicalBytes)
                + " in use";

    private static string? CpuLine(CpuSample cpu)
    {
        if (cpu.Total.UnavailableReason is { } reason)
        {
            return reason;
        }

        if (cpu.Cores.Count == 0)
        {
            return null;
        }

        // A count is a count of what was measured, not of what the machine claims: the
        // sampler fills this list from the per-processor counters it actually read.
        return cpu.Cores.Count.ToString(CultureInfo.CurrentCulture)
            + (cpu.Cores.Count == 1 ? " logical processor" : " logical processors");
    }

    private static string? GpuLine(GpuSample gpu)
    {
        GpuAdapterLoad? busiest = null;

        // The list is ordered by adapter identifier, and the comparison keeps the first of
        // two equal loads, so the same sample always names the same adapter.
        foreach (var adapter in gpu.Adapters)
        {
            if (busiest is null || adapter.Percent > busiest.Percent)
            {
                busiest = adapter;
            }
        }

        if (busiest is not null)
        {
            return busiest.Name;
        }

        return gpu.Total.UnavailableReason is { } reason ? reason : null;
    }

    private static string? DiskLine(DiskSample disk)
    {
        if (disk.Activity.UnavailableReason is { } reason)
        {
            return reason;
        }

        // Read and write are separate counters and either can be missing on its own; the
        // dash says which half is missing rather than presenting a zero as a measurement.
        if (disk.ReadBytesPerSecond is null && disk.WriteBytesPerSecond is null)
        {
            return null;
        }

        return "Read "
            + MetricFormat.BytesPerSecond(disk.ReadBytesPerSecond)
            + " · Write "
            + MetricFormat.BytesPerSecond(disk.WriteBytesPerSecond);
    }

    /// <remarks>
    /// Only <c>Charging</c> is ever stated. A battery that is not charging may be on the
    /// adapter or merely full, and the sample does not say which, so the card stays quiet
    /// rather than claiming a power source it was not told about.
    /// </remarks>
    private static string? BatteryLine(BatterySample? battery) =>
        battery is not { Present: true }
            ? "No battery on this machine"
            : battery.Charging ? "Charging" : null;
}
