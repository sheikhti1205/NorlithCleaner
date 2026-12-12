namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The load on one engine of one GPU adapter.
/// </summary>
/// <param name="EngineType">The engine type token, such as <c>3D</c>, <c>Copy</c> or <c>VideoDecode</c>, exactly as the driver spelled it.</param>
/// <param name="Percent">The engine's load in the range 0 to 100.</param>
public sealed record GpuEngineLoad(string EngineType, double Percent);

/// <summary>
/// The load on one GPU adapter and the engines that make it up.
/// </summary>
/// <remarks>
/// The adapter's percentage is the busiest engine's, not the sum of the engines: a
/// GPU decoding video at 40 percent and copying data at 10 percent is doing two
/// things at once, but it is 40 percent busy, not 50.
/// </remarks>
/// <param name="Name">The adapter's display name, never empty. An adapter Windows does not name is numbered instead.</param>
/// <param name="Luid">The adapter's locally unique identifier, such as <c>0x00000000_0x0000D3A0</c>.</param>
/// <param name="Engines">The adapter's engines, busiest first.</param>
/// <param name="Percent">The adapter's load in the range 0 to 100, taken from its busiest engine.</param>
public sealed record GpuAdapterLoad(string Name, string Luid, IReadOnlyList<GpuEngineLoad> Engines, double Percent);

/// <summary>
/// One observation of GPU activity on the machine.
/// </summary>
/// <remarks>
/// The dedicated memory figures are carried here so a reader can show them when a
/// source can supply them; the aggregator itself always leaves them null, because
/// the counter instance names carry no memory information.
/// </remarks>
/// <param name="Total">The busiest adapter's load, or the reason no adapter could be measured.</param>
/// <param name="Adapters">Every adapter that reported at least one counter, ordered by identifier.</param>
/// <param name="DedicatedUsedBytes">Dedicated video memory in use in bytes, when known.</param>
/// <param name="DedicatedBudgetBytes">The dedicated video memory budget in bytes, when known.</param>
/// <param name="CapturedAt">When this observation was taken.</param>
public sealed record GpuSample(
    MetricReading Total,
    IReadOnlyList<GpuAdapterLoad> Adapters,
    ulong? DedicatedUsedBytes,
    ulong? DedicatedBudgetBytes,
    DateTimeOffset CapturedAt);
