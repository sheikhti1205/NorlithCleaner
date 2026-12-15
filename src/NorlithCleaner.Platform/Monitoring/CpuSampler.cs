using System.Globalization;
using System.Runtime.InteropServices;
using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>Reads the machine's cumulative processor times.</summary>
/// <param name="idle">Time spent idle.</param>
/// <param name="kernel">Time spent in the kernel, which includes idle time.</param>
/// <param name="user">Time spent in user mode.</param>
/// <returns>False when the reading could not be taken.</returns>
public delegate bool SystemTimesReader(out long idle, out long kernel, out long user);

/// <summary>
/// Samples processor use.
/// </summary>
/// <remarks>
/// <para>
/// The headline comes from <c>% Processor Utility</c>, which is the figure Task Manager
/// shows: it rises above a plain busy percentage when a core runs at a boosted clock. When
/// that counter cannot be opened, the sampler falls back to the processor time counters,
/// which every Windows installation has, and then to a delta of the processor's own tick
/// totals, which needs nothing opened at all.
/// </para>
/// <para>
/// Both performance counters and tick deltas need two readings before they mean anything, so
/// the first one is taken here, in the constructor. That costs one call at startup and makes
/// the first figure on screen a real one rather than a placeholder.
/// </para>
/// </remarks>
public sealed partial class CpuSampler : IDisposable
{
    private const string UtilityCounter = @"\Processor Information(_Total)\% Processor Utility";
    private const string BusyCounter = @"\Processor Information(_Total)\% Processor Time";
    private const string CoreCounterPattern = @"\Processor Information(*)\% Processor Utility";

    private readonly IPdhSource _source;
    private readonly TimeProvider _time;
    private readonly SystemTimesReader _readTimes;
    private readonly IPdhCounter? _utility;
    private readonly IPdhCounter? _busy;
    private readonly List<(IPdhCounter Counter, int Index)> _cores = [];
    private readonly CpuClass[] _classes;

    private long _lastIdle;
    private long _lastKernel;
    private long _lastUser;
    private bool _hasTimes;
    private bool _disposed;

    /// <summary>Prepares the counters and takes the first reading.</summary>
    /// <param name="source">The counters to read, or a stand-in in a test.</param>
    /// <param name="time">Where the timestamp comes from.</param>
    /// <param name="readTimes">
    /// Reads the tick totals, or null for the platform call. A test supplies its own so the
    /// fallback can be checked without waiting for a real interval.
    /// </param>
    /// <exception cref="ArgumentNullException">An argument is null.</exception>
    public CpuSampler(IPdhSource source, TimeProvider time, SystemTimesReader? readTimes = null)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(time);

        _source = source;
        _time = time;
        _readTimes = readTimes ?? ReadSystemTimes;

        _utility = _source.Open(UtilityCounter);
        _busy = _source.Open(BusyCounter);

        foreach (var counter in _source.OpenMany(CoreCounterPattern))
        {
            if (TryReadIndex(counter.Path, out var index))
            {
                _cores.Add((counter, index));
            }
        }

        _classes = ProcessorTopology.ReadClasses();

        Prime();
    }

    /// <summary>Takes one reading.</summary>
    /// <returns>The reading. Never null, and never throws for an unavailable counter.</returns>
    public CpuSample Sample()
    {
        var capturedAt = _time.GetUtcNow();

        _source.Collect();

        var total = ReadTotal();

        var cores = new List<CpuCoreSample>(_cores.Count);

        foreach (var (counter, index) in _cores)
        {
            if (!counter.TryRead(out var value) || double.IsNaN(value) || double.IsInfinity(value))
            {
                continue;
            }

            cores.Add(new CpuCoreSample(index, Math.Clamp(value, 0, 100), ClassOf(index)));
        }

        return new CpuSample(total, cores, capturedAt);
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

    /// <summary>Takes the reading the rate counters need before they can mean anything.</summary>
    private void Prime()
    {
        _source.Collect();

        // The core counters and the total counters are collected by the same call, so the
        // first one primes every counter at once.
        _hasTimes = _readTimes(out _lastIdle, out _lastKernel, out _lastUser);
    }

    /// <summary>Reads the headline, preferring the counter that matches what Windows shows.</summary>
    /// <returns>The reading, or the reason there is none.</returns>
    private MetricReading ReadTotal()
    {
        foreach (var counter in new[] { _utility, _busy })
        {
            if (counter is not null
                && counter.TryRead(out var value)
                && !double.IsNaN(value)
                && !double.IsInfinity(value))
            {
                return MetricReading.Of(value);
            }
        }

        return ReadFromTicks();
    }

    /// <summary>
    /// Reads the headline from the processor's own tick totals.
    /// </summary>
    /// <returns>The reading, or the reason there is none.</returns>
    private MetricReading ReadFromTicks()
    {
        if (!_readTimes(out var idle, out var kernel, out var user))
        {
            return MetricReading.Unavailable("the processor's time counters could not be read");
        }

        if (!_hasTimes)
        {
            _lastIdle = idle;
            _lastKernel = kernel;
            _lastUser = user;
            _hasTimes = true;

            return MetricReading.Unavailable("the processor has no reading yet");
        }

        // Kernel time already contains idle time, so the busy share is everything that is
        // neither. A delta of zero means the two readings were taken too close together to
        // divide, not that the processor was idle.
        var idleDelta = idle - _lastIdle;
        var busyDelta = (kernel - _lastKernel) + (user - _lastUser) - idleDelta;
        var totalDelta = idleDelta + busyDelta;

        _lastIdle = idle;
        _lastKernel = kernel;
        _lastUser = user;

        if (totalDelta <= 0)
        {
            return MetricReading.Unavailable("the processor has no reading yet");
        }

        return MetricReading.Of(busyDelta * 100.0 / totalDelta);
    }

    private CpuClass ClassOf(int index) =>
        index >= 0 && index < _classes.Length ? _classes[index] : CpuClass.Unknown;

    /// <summary>Reads the logical processor number out of a counter's instance name.</summary>
    /// <param name="path">The counter path, such as <c>...\(0,3)\...</c>.</param>
    /// <param name="index">The processor number within the first group.</param>
    /// <returns>False when the instance name is not the expected shape.</returns>
    private static bool TryReadIndex(string path, out int index)
    {
        index = 0;

        var open = path.IndexOf('(', StringComparison.Ordinal);

        if (open < 0)
        {
            return false;
        }

        var close = path.IndexOf(')', open + 1);

        if (close < 0)
        {
            return false;
        }

        var instance = path[(open + 1)..close];
        var comma = instance.IndexOf(',', StringComparison.Ordinal);

        if (comma < 0)
        {
            return false;
        }

        return int.TryParse(
            instance[(comma + 1)..],
            NumberStyles.Integer,
            CultureInfo.InvariantCulture,
            out index);
    }

    private static bool ReadSystemTimes(out long idle, out long kernel, out long user)
    {
        var ok = GetSystemTimes(out var idleTime, out var kernelTime, out var userTime);

        idle = idleTime;
        kernel = kernelTime;
        user = userTime;

        return ok;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetSystemTimes(out long idleTime, out long kernelTime, out long userTime);
}
