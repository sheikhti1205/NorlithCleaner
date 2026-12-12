namespace NorlithCleaner.Core.Monitoring;

/// <summary>The kind of core a logical processor belongs to on a hybrid machine.</summary>
public enum CpuClass
{
    /// <summary>The class could not be determined.</summary>
    Unknown,

    /// <summary>A performance core.</summary>
    Performance,

    /// <summary>An efficiency core.</summary>
    Efficiency,
}

/// <summary>How hard one logical processor is working.</summary>
/// <param name="Index">Its position in the processor set, counting from zero.</param>
/// <param name="Percent">Its utilisation, already clamped to 0 to 100.</param>
/// <param name="Class">Whether it is a performance or an efficiency core.</param>
public sealed record CpuCoreSample(int Index, double Percent, CpuClass Class);

/// <summary>
/// One observation of processor use.
/// </summary>
/// <remarks>
/// The headline is the figure Task Manager shows, which is not the plain idle-time
/// percentage: it accounts for how hard a core runs, not only whether it is busy. When the
/// counters behind it are unavailable the headline comes from a tick delta and
/// <see cref="Cores"/> is empty, because that reading has no per-core detail to give.
/// </remarks>
/// <param name="Total">Overall processor use.</param>
/// <param name="Cores">Per-processor use, or empty when only the headline is available.</param>
/// <param name="CapturedAt">When the reading was taken.</param>
public sealed record CpuSample(
    MetricReading Total,
    IReadOnlyList<CpuCoreSample> Cores,
    DateTimeOffset CapturedAt)
{
    /// <summary>Share of the per-processor readings that are performance cores.</summary>
    /// <remarks>
    /// Null when there is no per-core detail or when the machine reports no hybrid classes,
    /// so the card can leave the caption out instead of claiming every core is one kind.
    /// </remarks>
    public double? PerformanceShare
    {
        get
        {
            var known = Cores.Where(core => core.Class != CpuClass.Unknown).ToList();

            return known.Count == 0
                ? null
                : (double)known.Count(core => core.Class == CpuClass.Performance) / known.Count;
        }
    }
}
