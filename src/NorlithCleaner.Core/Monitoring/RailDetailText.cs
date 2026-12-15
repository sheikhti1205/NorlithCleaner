using System.Collections.ObjectModel;
using System.Globalization;
using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>One labelled figure in a reading's larger panel.</summary>
/// <param name="Label">What the figure is, written for a person.</param>
/// <param name="Value">The figure, already formatted, or an em dash when it is missing.</param>
public sealed record RailDetailRow(string Label, string Value);

/// <summary>One per-processor tile in a reading's larger panel.</summary>
/// <param name="Label">The processor's number as a person counts them.</param>
/// <param name="Percent">Its use, or null when the counter returned no usable value.</param>
/// <param name="Class">Whether the processor is <c>P</c> or <c>E</c>, or null when unknown.</param>
public sealed record RailDetailTile(string Label, double? Percent, string? Class);

/// <summary>
/// What the larger panel shows for one reading: the figure, the supporting rows and the
/// per-processor tiles, or the sentence that says why there is nothing to show.
/// </summary>
/// <param name="Title">The reading's name.</param>
/// <param name="Headline">The current figure, in the same form the card leads with.</param>
/// <param name="Status">
/// <see cref="RailDetailText.Unavailable"/> when the current figure could not be measured,
/// otherwise null.
/// </param>
/// <param name="Rows">The labelled figures under the chart.</param>
/// <param name="TilesHeading">The heading over the tiles, or null when the reading has none.</param>
/// <param name="Tiles">One tile per logical processor, in processor-index order.</param>
/// <param name="TilesNote">Why there are no tiles, or null when there are tiles or none are due.</param>
public sealed record RailDetail(
    string Title,
    string Headline,
    string? Status,
    IReadOnlyList<RailDetailRow> Rows,
    string? TilesHeading,
    IReadOnlyList<RailDetailTile> Tiles,
    string? TilesNote);

/// <summary>
/// The words the larger panel shows for one reading, and the rule that decides whether its
/// chart has anything to join yet.
/// </summary>
/// <remarks>
/// <para>
/// The panel is about one reading, so what belongs in it is decided here, away from the
/// window: a row is omitted when its measurement does not exist rather than filled with a
/// zero, a per-processor figure keeps its own number, and a class letter appears only when
/// the sampler reported one. A test can then hold the machine's awkward answers - no GPU
/// memory, one missing disk rate, no battery - against the text without a window on screen.
/// </para>
/// <para>
/// Nothing here samples, formats a chart or knows the time. The figures come from one
/// <see cref="RailSample"/>, and the chart's points come from the history the rail already
/// keeps.
/// </para>
/// </remarks>
public static class RailDetailText
{
    /// <summary>The sentence shown when the current figure could not be measured.</summary>
    public const string Unavailable = "Reading unavailable";

    /// <summary>The sentence shown until the chart has a line to draw.</summary>
    public const string Collecting = "Collecting readings\u2026";

    /// <summary>The sentence shown when the processor could not be read one by one.</summary>
    public const string NoPerProcessor = "Per-processor readings unavailable";

    /// <summary>The heading over the per-processor tiles.</summary>
    public const string LogicalProcessors = "Logical processors";

    /// <summary>How many engines one graphics adapter may list.</summary>
    public const int AdapterEngineLimit = 3;

    /// <summary>Builds the larger panel's content for one reading.</summary>
    /// <param name="item">The reading to describe.</param>
    /// <param name="sample">The observation to draw from.</param>
    /// <returns>The figure, the supporting rows and the tiles for that reading.</returns>
    public static RailDetail Build(RailItem item, RailSample sample)
    {
        ArgumentNullException.ThrowIfNull(sample);

        var rows = new List<RailDetailRow>();
        IReadOnlyList<RailDetailTile> tiles = [];
        string? tilesHeading = null;
        string? tilesNote = null;

        switch (item)
        {
            case RailItem.Cpu:
                tilesHeading = LogicalProcessors;
                tiles = BuildTiles(sample.Cpu);
                tilesNote = sample.Cpu.Cores.Count == 0 ? NoPerProcessor : null;
                break;

            case RailItem.Gpu:
                BuildGpuRows(sample.Gpu, rows);
                break;

            case RailItem.Memory:
                BuildMemoryRows(sample.Memory, rows);
                break;

            case RailItem.Disk:
                BuildDiskRows(sample.Disk, rows);
                break;

            default:
                BuildBatteryRows(sample.Battery, rows);
                break;
        }

        return new RailDetail(
            RailItemText.Name(item),
            RailCardText.Headline(item, sample),
            PercentOf(item, sample) is null ? Unavailable : null,
            rows.AsReadOnly(),
            tilesHeading,
            tiles,
            tilesNote);
    }

    /// <summary>Whether a chart has two readings it may join into a line.</summary>
    /// <param name="series">The points the history returned, oldest first.</param>
    /// <returns>True when at least one break-free run holds two readings.</returns>
    /// <remarks>
    /// A single point is not connectable: a line needs two ends, so the status stays
    /// <see cref="Collecting"/> until a run holds two readings. A missing reading or a forced
    /// break ends the run, so the check counts within a run rather than across the series.
    /// </remarks>
    public static bool HasConnectableReadings(IReadOnlyList<RailHistoryPoint> series)
    {
        ArgumentNullException.ThrowIfNull(series);

        var run = 0;

        foreach (var point in series)
        {
            if (point.Percent is null)
            {
                run = 0;
                continue;
            }

            run = point.BreakBefore ? 1 : run + 1;

            if (run >= 2)
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>The reading's current figure, in the same normalised form the rail draws.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="sample">The observation to read from.</param>
    /// <returns>The figure, or null when it could not be measured.</returns>
    private static double? PercentOf(RailItem item, RailSample sample) => item switch
    {
        RailItem.Cpu => sample.Cpu.Total.Percent,
        RailItem.Gpu => sample.Gpu.Total.Percent,
        RailItem.Memory => sample.Memory.TotalPhysicalBytes == 0
            ? null
            : sample.Memory.UsedPhysicalBytes * 100.0 / sample.Memory.TotalPhysicalBytes,
        RailItem.Disk => sample.Disk.Activity.Percent,
        _ => sample.Battery?.Percent,
    };

    private static ReadOnlyCollection<RailDetailTile> BuildTiles(CpuSample cpu)
    {
        if (cpu.Cores.Count == 0)
        {
            return Array.AsReadOnly(Array.Empty<RailDetailTile>());
        }

        var tiles = new List<RailDetailTile>(cpu.Cores.Count);

        // The list is ordered by the processor's own number, so a tile keeps its place while
        // the readings change. The number a person sees counts from one; the counter's index
        // does not.
        foreach (var core in cpu.Cores.OrderBy(core => core.Index))
        {
            tiles.Add(new RailDetailTile(
                (core.Index + 1).ToString(CultureInfo.CurrentCulture),
                core.Percent,
                core.Class switch
                {
                    CpuClass.Performance => "P",
                    CpuClass.Efficiency => "E",
                    _ => null,
                }));
        }

        return tiles.AsReadOnly();
    }

    private static void BuildGpuRows(GpuSample gpu, List<RailDetailRow> rows)
    {
        foreach (var adapter in gpu.Adapters)
        {
            rows.Add(new RailDetailRow(adapter.Name, MetricFormat.Percent(adapter.Percent)));

            var shown = 0;

            foreach (var engine in adapter.Engines)
            {
                if (shown >= AdapterEngineLimit)
                {
                    break;
                }

                rows.Add(new RailDetailRow(
                    adapter.Name + " \u00b7 " + engine.EngineType,
                    MetricFormat.Percent(engine.Percent)));

                shown++;
            }
        }

        // A device memory figure is a pair: the amount in use and the amount it may use.
        // One without the other is not a proportion, so neither is drawn.
        if (gpu.DedicatedUsedBytes is { } used
            && gpu.DedicatedBudgetBytes is { } budget
            && budget > 0)
        {
            rows.Add(new RailDetailRow(
                "Dedicated memory",
                MetricFormat.Bytes(used) + " of " + MetricFormat.Bytes(budget)));
        }
    }

    private static void BuildMemoryRows(MemorySnapshot memory, List<RailDetailRow> rows)
    {
        if (memory.TotalPhysicalBytes == 0)
        {
            return;
        }

        rows.Add(new RailDetailRow(
            "Physical memory",
            MetricFormat.Bytes(memory.UsedPhysicalBytes)
                + " of "
                + MetricFormat.Bytes(memory.TotalPhysicalBytes)));
    }

    private static void BuildDiskRows(DiskSample disk, List<RailDetailRow> rows)
    {
        // Read and write are separate counters and either can be missing on its own. The
        // dash says which one is missing rather than turning it into no traffic at all.
        rows.Add(new RailDetailRow("Read", MetricFormat.BytesPerSecond(disk.ReadBytesPerSecond)));
        rows.Add(new RailDetailRow("Write", MetricFormat.BytesPerSecond(disk.WriteBytesPerSecond)));

        foreach (var volume in disk.Volumes)
        {
            if (volume.TotalBytes == 0)
            {
                continue;
            }

            rows.Add(new RailDetailRow(
                volume.Name,
                MetricFormat.Bytes(volume.UsedBytes) + " of " + MetricFormat.Bytes(volume.TotalBytes)));
        }
    }

    /// <remarks>
    /// The state reports only what the sample carries: charging or not charging. A battery
    /// that is not charging may be on the adapter or merely full, and the sample does not say
    /// which, so no finer state is claimed.
    /// </remarks>
    private static void BuildBatteryRows(BatterySample? battery, List<RailDetailRow> rows)
    {
        if (battery is not { Present: true })
        {
            return;
        }

        rows.Add(new RailDetailRow("State", battery.Charging ? "Charging" : "Not charging"));

        if (battery.Remaining is { } remaining)
        {
            rows.Add(new RailDetailRow("Remaining", MetricFormat.Duration(remaining)));
        }
    }
}
