namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Decides how often the machine is sampled and whether it is sampled at all.
/// </summary>
/// <remarks>
/// <para>
/// The rail is the only part of this program that reads the machine on a timer, and it earns
/// that cost by being looked at. A rail nobody is looking at still has to be roughly current
/// the moment the pointer arrives, so it keeps sampling at half the rate rather than stopping.
/// </para>
/// <para>
/// The one case that stops sampling altogether is a rail that is not on screen at all, because
/// a fullscreen program or an excluded one is in front. Nothing can be looking at it then.
/// </para>
/// </remarks>
public static class SamplingCadence
{
    /// <summary>How long to wait between samples while the rail is being used.</summary>
    public static TimeSpan AttentiveInterval => TimeSpan.FromSeconds(1);

    /// <summary>How long to wait between samples while the rail is idle.</summary>
    public static TimeSpan IdleInterval => TimeSpan.FromSeconds(2);

    /// <summary>The interval to use for the next wait.</summary>
    /// <param name="attentive">Whether the rail is hovered, open or beside a visible window.</param>
    /// <returns>One second when attentive, two otherwise.</returns>
    public static TimeSpan IntervalFor(bool attentive) => attentive ? AttentiveInterval : IdleInterval;

    /// <summary>Whether a sample should be taken at all.</summary>
    /// <param name="hiddenByFullscreen">Whether a fullscreen program is in front.</param>
    /// <param name="hiddenByExclusion">Whether an excluded program is in front.</param>
    /// <returns>False only when the rail could not be seen.</returns>
    /// <remarks>
    /// A rail collapsed by auto-hide still counts as seen: it is a visible strip, and the
    /// gauges have to be current the instant it expands.
    /// </remarks>
    public static bool ShouldSample(bool hiddenByFullscreen, bool hiddenByExclusion) =>
        !hiddenByFullscreen && !hiddenByExclusion;
}
