namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// One reading of the machine's battery, or the statement that it has none.
/// </summary>
/// <remarks>
/// <para>
/// A desktop has no battery to read. It reports <see cref="Present"/> as false and leaves
/// the charge and the remaining time unknown, so the rail can leave the battery item out
/// instead of drawing an empty one.
/// </para>
/// <para>
/// Both figures are nullable because Windows can report a battery whose charge it has not
/// measured yet, and a battery held at full while plugged in has no time left to report.
/// </para>
/// </remarks>
/// <param name="Present">Whether the machine has a battery at all.</param>
/// <param name="Percent">Charge as a whole percentage, or null when Windows has not measured it.</param>
/// <param name="Charging">Whether the battery is on charge.</param>
/// <param name="Remaining">Time until empty or full, or null when there is no estimate.</param>
public sealed record BatterySample(bool Present, int? Percent, bool Charging, TimeSpan? Remaining);
