namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// One percentage reading that a machine may or may not expose.
/// </summary>
/// <remarks>
/// Performance counters are not promiseable: a virtual machine can hide GPU counters,
/// a driver update can rename them, and a reading that should exist can simply come
/// back empty. This type keeps "no value, and here is why" distinct from a real zero,
/// so a monitor never draws an idle machine when the truth is that nothing was
/// measured.
/// </remarks>
/// <param name="Percent">The value in the range 0 to 100, or <see langword="null"/> when no usable value was read.</param>
/// <param name="UnavailableReason">Why no value could be read, or <see langword="null"/> when <paramref name="Percent"/> carries one.</param>
public sealed record MetricReading(double? Percent, string? UnavailableReason)
{
    /// <summary>Whether this reading carries a value rather than the reason it is missing.</summary>
    public bool Available => Percent.HasValue;

    /// <summary>
    /// Creates a reading from a raw percentage.
    /// </summary>
    /// <remarks>
    /// A non-finite value is treated as no reading at all, because a driver that
    /// reports <see cref="double.NaN"/> has not measured anything. Finite values are
    /// clamped into 0 to 100 so a counter that overshoots cannot produce a bar wider
    /// than its track. Nothing is rounded: the display decides its own precision.
    /// </remarks>
    /// <param name="percent">The raw percentage to store.</param>
    public static MetricReading Of(double percent)
    {
        if (!double.IsFinite(percent))
        {
            return Unavailable("the counter returned no usable value");
        }

        return new MetricReading(Math.Clamp(percent, 0d, 100d), null);
    }

    /// <summary>
    /// Creates a reading that explains why no value is available.
    /// </summary>
    /// <param name="reason">Why the reading is missing. Shown to the user, so it is a sentence, not a code.</param>
    /// <exception cref="ArgumentException"><paramref name="reason"/> is empty or whitespace.</exception>
    public static MetricReading Unavailable(string reason)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(reason);

        return new MetricReading(null, reason);
    }
}
