namespace NorlithCleaner.Core.Monitoring;

/// <summary>How full one fixed volume is.</summary>
/// <param name="Name">The drive name, such as <c>C:\</c>.</param>
/// <param name="TotalBytes">Its size.</param>
/// <param name="FreeBytes">What is free on it.</param>
public sealed record VolumeUsage(string Name, ulong TotalBytes, ulong FreeBytes)
{
    /// <summary>What is in use on it.</summary>
    public ulong UsedBytes => TotalBytes > FreeBytes ? TotalBytes - FreeBytes : 0UL;

    /// <summary>How full it is, as a percentage.</summary>
    /// <remarks>
    /// A volume whose size cannot be read reports zero rather than a division by nothing.
    /// </remarks>
    public double PercentUsed =>
        TotalBytes == 0 ? 0 : UsedBytes * 100.0 / TotalBytes;
}

/// <summary>
/// One observation of disk activity and capacity.
/// </summary>
/// <remarks>
/// The headline is activity, not capacity: a disk that is 80% full has not changed, while a
/// disk at 80% busy explains why the machine has stopped answering. Capacity is what the card
/// shows underneath.
/// </remarks>
/// <param name="Activity">How busy the physical disks are, as a percentage.</param>
/// <param name="ReadBytesPerSecond">Read throughput, or null when it cannot be read.</param>
/// <param name="WriteBytesPerSecond">Write throughput, or null when it cannot be read.</param>
/// <param name="Volumes">The fixed volumes, in the order Windows reports them.</param>
/// <param name="CapturedAt">When the reading was taken.</param>
public sealed record DiskSample(
    MetricReading Activity,
    double? ReadBytesPerSecond,
    double? WriteBytesPerSecond,
    IReadOnlyList<VolumeUsage> Volumes,
    DateTimeOffset CapturedAt);
