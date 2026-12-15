using NorlithCleaner.Core.Memory;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Everything the rail shows, taken at one moment.
/// </summary>
/// <remarks>
/// One object rather than six events: the gauges are read together, and a card that showed a
/// processor figure from one moment beside a memory figure from another would be describing a
/// machine that never existed.
/// </remarks>
/// <param name="Cpu">Processor use.</param>
/// <param name="Gpu">Graphics use.</param>
/// <param name="Memory">Memory use.</param>
/// <param name="Disk">Disk activity and capacity.</param>
/// <param name="Battery">Battery state, or null when the machine has none.</param>
/// <param name="Media">The current media session, or null when nothing is playing.</param>
/// <param name="CapturedAt">When the readings were taken.</param>
/// <param name="CaptureSequence">
/// The sampler's monotonic capture number, taken at the same moment as
/// <paramref name="CapturedAt"/>; zero when the caller does not track capture order.
/// </param>
public sealed record RailSample(
    CpuSample Cpu,
    GpuSample Gpu,
    MemorySnapshot Memory,
    DiskSample Disk,
    BatterySample? Battery,
    MediaSample? Media,
    DateTimeOffset CapturedAt,
    long CaptureSequence = 0);
