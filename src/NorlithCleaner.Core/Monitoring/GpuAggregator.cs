using System.Globalization;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Turns raw GPU engine counter readings into one <see cref="GpuSample"/>.
/// </summary>
/// <remarks>
/// The work is per adapter. Engines are matched by their type token, summed across
/// every process that reported them, and the busiest engine becomes the adapter's
/// load. Adding the engines together instead would report a card that renders and
/// copies at the same time as more than fully busy.
/// </remarks>
public static class GpuAggregator
{
    private const double MaximumPercent = 100d;

    /// <summary>
    /// Aggregates one round of GPU engine counters.
    /// </summary>
    /// <remarks>
    /// Instances that cannot be parsed and percentages that are not a finite value
    /// at or above zero are skipped, because a driver update can change the instance
    /// format without the rest of the sample becoming useless. An empty result is
    /// reported as unavailable rather than as an idle GPU, so the window can say no
    /// counters exist instead of drawing a flat line.
    /// </remarks>
    /// <param name="counters">The counter instances and their raw percentages.</param>
    /// <param name="adapters">The adapters Windows reports, as identifier and display name, used to name the aggregates.</param>
    /// <param name="capturedAt">The instant the counters were read.</param>
    /// <returns>The sample, with its adapters ordered by identifier and their engines busiest first.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="counters"/> or <paramref name="adapters"/> is <see langword="null"/>.</exception>
    public static GpuSample Aggregate(
        IEnumerable<(string Instance, double Percent)> counters,
        IReadOnlyList<(string Luid, string Name)> adapters,
        DateTimeOffset capturedAt)
    {
        ArgumentNullException.ThrowIfNull(counters);
        ArgumentNullException.ThrowIfNull(adapters);

        var loadsByLuid = new Dictionary<string, Dictionary<string, double>>(StringComparer.Ordinal);

        foreach (var (instance, percent) in counters)
        {
            if (!double.IsFinite(percent) || percent < 0d)
            {
                continue;
            }

            if (!GpuInstanceName.TryParse(instance, out var parsed))
            {
                continue;
            }

            if (!loadsByLuid.TryGetValue(parsed.Luid, out var engines))
            {
                engines = new Dictionary<string, double>(StringComparer.Ordinal);
                loadsByLuid.Add(parsed.Luid, engines);
            }

            engines[parsed.EngineType] = engines.TryGetValue(parsed.EngineType, out var running)
                ? running + percent
                : percent;
        }

        var knownNames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (luid, adapterName) in adapters)
        {
            if (!string.IsNullOrWhiteSpace(luid) && !string.IsNullOrWhiteSpace(adapterName))
            {
                knownNames.TryAdd(luid, adapterName);
            }
        }

        var aggregated = new List<GpuAdapterLoad>(loadsByLuid.Count);
        foreach (var luid in loadsByLuid.Keys.OrderBy(key => key, StringComparer.Ordinal))
        {
            var engines = new List<GpuEngineLoad>();
            foreach (var (engineType, load) in loadsByLuid[luid])
            {
                engines.Add(new GpuEngineLoad(engineType, Math.Clamp(load, 0d, MaximumPercent)));
            }

            engines.Sort(CompareEngines);

            var name = knownNames.TryGetValue(luid, out var known)
                ? known
                : "GPU " + (aggregated.Count + 1).ToString(CultureInfo.InvariantCulture);

            aggregated.Add(new GpuAdapterLoad(name, luid, engines, engines[0].Percent));
        }

        var total = aggregated.Count == 0
            ? MetricReading.Unavailable("this machine exposes no GPU performance counters")
            : MetricReading.Of(aggregated.Max(adapter => adapter.Percent));

        return new GpuSample(total, aggregated, null, null, capturedAt);
    }

    private static int CompareEngines(GpuEngineLoad left, GpuEngineLoad right)
    {
        var byPercent = right.Percent.CompareTo(left.Percent);

        return byPercent != 0
            ? byPercent
            : string.CompareOrdinal(left.EngineType, right.EngineType);
    }
}
