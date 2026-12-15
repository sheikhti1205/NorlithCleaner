using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>One performance counter that can be read once per collection.</summary>
public interface IPdhCounter
{
    /// <summary>The counter path, kept for a failure message the user can read.</summary>
    string Path { get; }

    /// <summary>Reads the value collected by the last call to <see cref="IPdhSource.Collect"/>.</summary>
    /// <param name="value">The value, when this reading is usable.</param>
    /// <returns>False when the counter has no usable value yet.</returns>
    bool TryRead(out double value);
}

/// <summary>
/// A group of performance counters collected together.
/// </summary>
/// <remarks>
/// Rate counters are meaningless until two collections have happened, and every counter in a
/// query is updated by one collection. Reading a counter on its own would measure the gap
/// since the last read instead of the sampling interval, so the caller collects once and then
/// reads them all.
/// </remarks>
public interface IPdhSource : IDisposable
{
    /// <summary>Adds one counter.</summary>
    /// <param name="counterPath">A counter path with no wildcard.</param>
    /// <returns>The counter, or null when this machine does not have it.</returns>
    IPdhCounter? Open(string counterPath);

    /// <summary>Adds every counter an instance wildcard matches.</summary>
    /// <param name="wildcardPath">A path such as <c>\GPU Engine(*)\Utilization Percentage</c>.</param>
    /// <returns>The counters that could be added; empty when none matched.</returns>
    IReadOnlyList<IPdhCounter> OpenMany(string wildcardPath);

    /// <summary>Collects every counter in the query once.</summary>
    void Collect();
}

/// <summary>
/// Opens performance counters by their English names.
/// </summary>
/// <remarks>
/// <para>
/// The English name matters: a counter's display name is localised, so asking for the name
/// this program reads in a help file works only on an English Windows. The platform has a
/// call for exactly this, and it is used here rather than a translated lookup table.
/// </para>
/// <para>
/// Nothing in this type throws for a missing counter. A machine without a GPU has no
/// <c>GPU Engine</c> counters at all, and that is an answer, not a fault.
/// </para>
/// </remarks>
public sealed partial class PdhQuerySource : IPdhSource
{
    private const uint PdhMoreData = 0x800007D2;
    private const uint PdhFormatDouble = 0x00000200;
    private const int ErrorSuccess = 0;

    /// <summary>A formatted reading that was produced from no previous value.</summary>
    private const uint PdhCStatusNewData = 0x00000001;

    private nint _query;
    private bool _disposed;

    /// <summary>Opens an empty query.</summary>
    public PdhQuerySource()
    {
        var status = PdhOpenQuery(null, 0, out _query);

        if (status != ErrorSuccess)
        {
            _query = 0;
        }
    }

    /// <inheritdoc />
    public IPdhCounter? Open(string counterPath)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(counterPath);

        if (_query == 0 || _disposed)
        {
            return null;
        }

        var status = PdhAddEnglishCounter(_query, counterPath, 0, out var handle);

        return status == ErrorSuccess ? new Counter(counterPath, handle) : null;
    }

    /// <inheritdoc />
    public IReadOnlyList<IPdhCounter> OpenMany(string wildcardPath)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(wildcardPath);

        if (_query == 0 || _disposed)
        {
            return [];
        }

        var paths = Expand(wildcardPath);
        var counters = new List<IPdhCounter>(paths.Count);

        foreach (var path in paths)
        {
            var status = PdhAddEnglishCounter(_query, path, 0, out var handle);

            if (status == ErrorSuccess)
            {
                counters.Add(new Counter(path, handle));
            }
        }

        return counters;
    }

    /// <inheritdoc />
    public void Collect()
    {
        if (_query == 0 || _disposed)
        {
            return;
        }

        // The collection itself can fail, and when it does every counter read reports that it
        // has no value, which the gauges already show as unavailable. There is nothing to
        // repair at this level, so the code is dropped rather than turned into a false zero.
        _ = PdhCollectQueryData(_query);
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        if (_query != 0)
        {
            // Closing a query cannot be retried or repaired, and the handle is dropped either
            // way, so a failed close is not worth reporting from Dispose.
            _ = PdhCloseQuery(_query);
            _query = 0;
        }
    }

    /// <summary>Turns an instance wildcard into the concrete counter paths it matches.</summary>
    /// <param name="wildcardPath">The path with a wildcard instance.</param>
    /// <returns>The concrete paths, or none when the counter does not exist here.</returns>
    private static List<string> Expand(string wildcardPath)
    {
        var length = 0u;

        // The first call asks how much room the answer needs. A build with no such counter
        // answers with an error instead, which is why nothing here is treated as fatal.
        _ = PdhExpandWildCardPath(null, wildcardPath, null, ref length, 0);

        if (length == 0)
        {
            return [];
        }

        var buffer = new char[length];
        var status = PdhExpandWildCardPath(null, wildcardPath, buffer, ref length, 0);

        if (status != ErrorSuccess && status != PdhMoreData)
        {
            return [];
        }

        var paths = new List<string>();
        var start = 0;

        for (var index = 0; index < buffer.Length; index++)
        {
            if (buffer[index] != '\0')
            {
                continue;
            }

            if (index > start)
            {
                paths.Add(new string(buffer, start, index - start));
            }

            start = index + 1;
        }

        return paths;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FormatValue
    {
        public uint Status;

        public double Value;
    }

    private sealed class Counter(string path, nint handle) : IPdhCounter
    {
        public string Path { get; } = path;

        public bool TryRead(out double value)
        {
            var formatted = new FormatValue();
            var status = PdhGetFormattedCounterValue(handle, PdhFormatDouble, out _, ref formatted);

            // PDH_CSTATUS_VALID_DATA is a reading; PDH_CSTATUS_NEW_DATA is a reading the
            // collection has just produced from a counter that had none before (common on the
            // first sample after Collect). Both carry a usable value. Only a failed call or
            // any other status means there is nothing to show.
            if (status != ErrorSuccess
                || (formatted.Status != ErrorSuccess && formatted.Status != PdhCStatusNewData))
            {
                value = 0;
                return false;
            }

            value = formatted.Value;
            return true;
        }
    }

    [LibraryImport("pdh.dll", EntryPoint = "PdhOpenQueryW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint PdhOpenQuery(string? dataSource, nint userData, out nint query);

    [LibraryImport("pdh.dll", EntryPoint = "PdhAddEnglishCounterW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint PdhAddEnglishCounter(nint query, string path, nint userData, out nint counter);

    [DllImport("pdh.dll", EntryPoint = "PdhExpandWildCardPathW", CharSet = CharSet.Unicode)]
    private static extern uint PdhExpandWildCardPath(
        string? dataSource,
        string wildcardPath,
        [Out] char[]? buffer,
        ref uint bufferLength,
        uint flags);

    [LibraryImport("pdh.dll")]
    private static partial uint PdhCollectQueryData(nint query);

    [LibraryImport("pdh.dll")]
    private static partial uint PdhGetFormattedCounterValue(
        nint counter,
        uint format,
        out uint type,
        ref FormatValue value);

    [LibraryImport("pdh.dll")]
    private static partial uint PdhCloseQuery(nint query);
}
