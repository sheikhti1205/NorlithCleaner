namespace NorlithCleaner.Core.Memory;

/// <summary>
/// One observation of the machine's physical and committed memory.
/// </summary>
/// <remarks>
/// All sizes are bytes. The snapshot is immutable so it can be published to the UI
/// from any thread without copying.
/// </remarks>
public sealed record MemorySnapshot
{
    /// <summary>Installed physical memory.</summary>
    public required ulong TotalPhysicalBytes { get; init; }

    /// <summary>Physical memory Windows reports as currently available.</summary>
    public required ulong AvailablePhysicalBytes { get; init; }

    /// <summary>Commit limit, the maximum the page file plus RAM can back.</summary>
    public required ulong CommitLimitBytes { get; init; }

    /// <summary>Commit charge, the amount currently committed across all processes.</summary>
    public required ulong CommitChargeBytes { get; init; }

    /// <summary>When this observation was taken.</summary>
    public required DateTimeOffset CapturedAt { get; init; }

    /// <summary>
    /// Physical memory in use, derived as total minus available.
    /// </summary>
    /// <remarks>
    /// The Windows API also reports a load percentage. This value is derived here so
    /// the byte figures and the percentage on screen always agree with each other;
    /// the two independent figures would otherwise disagree by a rounding step.
    /// </remarks>
    public ulong UsedPhysicalBytes =>
        TotalPhysicalBytes > AvailablePhysicalBytes
            ? TotalPhysicalBytes - AvailablePhysicalBytes
            : 0UL;
}
