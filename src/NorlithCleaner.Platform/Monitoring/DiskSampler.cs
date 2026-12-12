using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Samples disk activity and the fixed volumes' capacity.
/// </summary>
/// <remarks>
/// <para>
/// The headline is <c>% Disk Time</c>, which reports how much of the time the disk had work
/// outstanding. Windows lets that figure pass 100 on a queue of parallel requests, so it is
/// clamped before it is shown; the raw figure is not a percentage of anything a person can
/// act on.
/// </para>
/// <para>
/// Capacity comes from the file system rather than from a performance counter, so it is read
/// on every sample at almost no cost and stays correct when a drive is added or removed.
/// </para>
/// </remarks>
public sealed class DiskSampler : IDisposable
{
    private const string ActivityCounter = @"\PhysicalDisk(_Total)\% Disk Time";
    private const string ReadCounter = @"\PhysicalDisk(_Total)\Disk Read Bytes/sec";
    private const string WriteCounter = @"\PhysicalDisk(_Total)\Disk Write Bytes/sec";

    private readonly IPdhSource _source;
    private readonly TimeProvider _time;
    private readonly IPdhCounter? _activity;
    private readonly IPdhCounter? _read;
    private readonly IPdhCounter? _write;
    private bool _disposed;

    /// <summary>Prepares the counters and takes the first reading.</summary>
    /// <param name="source">The counters to read, or a stand-in in a test.</param>
    /// <param name="time">Where the timestamp comes from.</param>
    /// <exception cref="ArgumentNullException">An argument is null.</exception>
    public DiskSampler(IPdhSource source, TimeProvider time)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(time);

        _source = source;
        _time = time;

        _activity = _source.Open(ActivityCounter);
        _read = _source.Open(ReadCounter);
        _write = _source.Open(WriteCounter);

        _source.Collect();
    }

    /// <summary>Takes one reading.</summary>
    /// <returns>The reading. Never null, and never throws for an unavailable counter.</returns>
    public DiskSample Sample()
    {
        _source.Collect();

        var activity = _activity is not null && _activity.TryRead(out var value)
            ? MetricReading.Of(value)
            : MetricReading.Unavailable("this machine reports no disk activity counter");

        return new DiskSample(
            activity,
            Read(_read),
            Read(_write),
            ReadVolumes(),
            _time.GetUtcNow());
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

    /// <summary>Reads the fixed volumes, newest reading of their free space.</summary>
    /// <returns>The volumes that could be read, in the order Windows lists them.</returns>
    private static IReadOnlyList<VolumeUsage> ReadVolumes()
    {
        var volumes = new List<VolumeUsage>();

        try
        {
            foreach (var drive in DriveInfo.GetDrives())
            {
                if (drive.DriveType != DriveType.Fixed || !drive.IsReady)
                {
                    continue;
                }

                var total = (ulong)drive.TotalSize;
                var free = (ulong)drive.TotalFreeSpace;

                volumes.Add(new VolumeUsage(drive.Name, total, free));
            }
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // A drive that disappears between being listed and being read is a change in the
            // machine, not a fault here; the volumes that were read are still worth showing.
        }

        return volumes;
    }

    private static double? Read(IPdhCounter? counter) =>
        counter is not null && counter.TryRead(out var value) && !double.IsNaN(value) && !double.IsInfinity(value)
            ? Math.Max(value, 0)
            : null;
}
