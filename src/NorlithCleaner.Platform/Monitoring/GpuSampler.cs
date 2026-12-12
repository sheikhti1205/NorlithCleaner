using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Samples GPU use by summing the engine counters Windows keeps for every process.
/// </summary>
/// <remarks>
/// <para>
/// There is no single "GPU busy" counter. Windows publishes one instance per process, per
/// engine and per adapter, and this sampler pairs each with the adapter names from DXGI so
/// <see cref="GpuAggregator"/> can add them up.
/// </para>
/// <para>
/// Many machines expose no GPU counters at all: a virtual machine, a remote session, and the
/// hosted build runner all do this. That is reported as an unavailable reading with a reason,
/// never as an idle GPU, because the difference matters to whoever is looking at it.
/// </para>
/// </remarks>
public sealed class GpuSampler : IDisposable
{
    private const string EngineCounterPattern = @"\GPU Engine(*)\Utilization Percentage";
    private const string DedicatedCounterPattern = @"\GPU Adapter Memory(*)\Dedicated Usage";
    private const string BudgetCounterPattern = @"\GPU Adapter Memory(*)\Dedicated Limit";

    private readonly IPdhSource _source;
    private readonly TimeProvider _time;
    private readonly List<IPdhCounter> _engines;
    private readonly List<IPdhCounter> _dedicated;
    private readonly List<IPdhCounter> _budget;
    private readonly IReadOnlyList<(string Luid, string Name)> _adapters;
    private bool _disposed;

    /// <summary>Prepares the counters and reads the adapter list once.</summary>
    /// <param name="source">The counters to read, or a stand-in in a test.</param>
    /// <param name="time">Where the timestamp comes from.</param>
    /// <param name="adapters">The adapters, or null to ask DXGI.</param>
    /// <exception cref="ArgumentNullException">An argument is null.</exception>
    public GpuSampler(
        IPdhSource source,
        TimeProvider time,
        IReadOnlyList<(string Luid, string Name)>? adapters = null)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(time);

        _source = source;
        _time = time;
        _adapters = adapters ?? DxgiAdapters.Enumerate();

        _engines = [.. _source.OpenMany(EngineCounterPattern)];
        _dedicated = [.. _source.OpenMany(DedicatedCounterPattern)];
        _budget = [.. _source.OpenMany(BudgetCounterPattern)];

        _source.Collect();
    }

    /// <summary>Takes one reading.</summary>
    /// <returns>The reading. Never null, and never throws for a missing counter.</returns>
    public GpuSample Sample()
    {
        _source.Collect();

        var counters = new List<(string Instance, double Percent)>(_engines.Count);

        foreach (var counter in _engines)
        {
            if (!counter.TryRead(out var value))
            {
                continue;
            }

            // The instance name is what carries the adapter and engine; the path has the
            // instance between the first pair of brackets.
            counters.Add((InstanceOf(counter.Path), value));
        }

        var aggregate = GpuAggregator.Aggregate(counters, _adapters, _time.GetUtcNow());

        return aggregate with
        {
            DedicatedUsedBytes = Sum(_dedicated),
            DedicatedBudgetBytes = Sum(_budget),
        };
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _source.Dispose();
    }

    /// <summary>Takes the instance name out of a counter path.</summary>
    /// <param name="path">A path such as <c>\GPU Engine(pid_1_luid_0x0_0x0_phys_0_eng_0_engtype_3D)\...</c>.</param>
    /// <returns>The instance name, or an empty string when the path has none.</returns>
    private static string InstanceOf(string path)
    {
        var open = path.IndexOf('(', StringComparison.Ordinal);
        var close = open < 0 ? -1 : path.IndexOf(')', open + 1);

        return open < 0 || close < 0 ? string.Empty : path[(open + 1)..close];
    }

    /// <summary>Adds up a set of memory counters.</summary>
    /// <param name="counters">The counters to read.</param>
    /// <returns>The total, or null when none of them could be read.</returns>
    private static ulong? Sum(List<IPdhCounter> counters)
    {
        ulong total = 0;
        var any = false;

        foreach (var counter in counters)
        {
            if (!counter.TryRead(out var value)
                || double.IsNaN(value)
                || double.IsInfinity(value)
                || value < 0)
            {
                continue;
            }

            total += (ulong)value;
            any = true;
        }

        return any ? total : null;
    }
}
