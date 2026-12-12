namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// One number to show on a gauge, or the reason there is none.
/// </summary>
/// <remarks>
/// <para>
/// A missing counter is not a zero. This machine may have no GPU counters at all, the drive
/// may not report activity, or a rate counter may not have a second reading yet; drawing any
/// of those as 0% would tell the user the machine is idle when the truth is that nothing is
/// being measured. The two states are kept apart here so the interface can say which one it
/// is showing.
/// </para>
/// <para>
/// The value is a percentage for every reading this program takes. Counters that are not
/// percentages are formatted by <see cref="MetricFormat"/> instead of being forced into one.
/// </para>
/// </remarks>
/// <param name="Percent">The percentage, or null when there is no usable reading.</param>
/// <param name="UnavailableReason">Why there is no reading, for the card beside the gauge.</param>
public sealed record MetricReading(double? Percent, string? UnavailableReason)
{
    /// <summary>Whether there is a reading to draw.</summary>
    public bool Available => Percent.HasValue;

    /// <summary>A reading, clamped to what a percentage can be.</summary>
    /// <param name="percent">The value.</param>
    /// <returns>The reading, or an unavailable one when the value cannot be drawn.</returns>
    /// <remarks>
    /// Performance counters overshoot: <c>% Disk Time</c> reports above 100 on a busy
    /// queue, and a sum across processes can too. A gauge that reads 240% means nothing to
    /// someone looking at it, so the figure is clamped rather than shown raw. A value that is
    /// not a number at all is unavailable, not zero.
    /// </remarks>
    public static MetricReading Of(double percent)
    {
        if (double.IsNaN(percent) || double.IsInfinity(percent))
        {
            return Unavailable("the counter returned no usable value");
        }

        return new MetricReading(Math.Clamp(percent, 0, 100), null);
    }

    /// <summary>A reading that could not be taken.</summary>
    /// <param name="reason">One sentence saying why, written for the person reading it.</param>
    /// <returns>The reading.</returns>
    /// <exception cref="ArgumentException"><paramref name="reason"/> is blank.</exception>
    public static MetricReading Unavailable(string reason)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(reason);

        return new MetricReading(null, reason);
    }
}
