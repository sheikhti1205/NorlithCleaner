namespace NorlithCleaner.Core.Monitoring;

/// <summary>One point of a chart, placed in the plot as fractions of its width and height.</summary>
/// <param name="X">How far across the plot the point sits, from 0 at the oldest edge to 1 at now.</param>
/// <param name="Y">How far down the plot the point sits, where 0 is 100% and 1 is 0%.</param>
public readonly record struct RailChartPoint(double X, double Y);

/// <summary>One unbroken line of a chart: consecutive readings that may be joined.</summary>
/// <param name="Points">The points of the line, oldest first.</param>
public sealed record RailChartRun(IReadOnlyList<RailChartPoint> Points);

/// <summary>
/// Turns a retained series into the lines a chart can draw, on elapsed wall time rather than
/// on the order the readings arrived in.
/// </summary>
/// <remarks>
/// <para>
/// A reading is placed where its own timestamp says it happened. An idle rail publishes
/// every two seconds instead of every second, and a chart that spread its points evenly by
/// index would move those readings to places they never occupied. The same rule makes a
/// missing second a visible break rather than a point silently joined to its neighbour.
/// </para>
/// <para>
/// A point whose figure is missing produces no point at all: it ends the line that reached
/// it, and the next reading starts a new one. Nothing is invented to fill the space.
/// </para>
/// </remarks>
public static class RailChartLayout
{
    /// <summary>The fraction of the plot the lowest label sits below the top.</summary>
    /// <remarks>
    /// The plot's labels sit inside its height, so the drawing spans a little less than the
    /// full box: the 100% line runs below the top edge and the 0% line above the bottom, and
    /// a stroke is never half clipped by the panel around it.
    /// </remarks>
    public const double Inset = 0.1;

    /// <summary>Builds the chart's lines from a series and the window it is drawn for.</summary>
    /// <param name="series">The points the history returned, oldest first.</param>
    /// <param name="from">The oldest instant the plot shows.</param>
    /// <param name="to">The instant at the plot's right edge.</param>
    /// <returns>
    /// One run per unbroken line; a run holds one point when the reading had no neighbour to
    /// join, and the chart draws that point as a mark rather than stretching it into a line.
    /// </returns>
    public static IReadOnlyList<RailChartRun> Runs(
        IReadOnlyList<RailHistoryPoint> series,
        DateTimeOffset from,
        DateTimeOffset to)
    {
        ArgumentNullException.ThrowIfNull(series);

        var span = to - from;

        if (span <= TimeSpan.Zero || series.Count == 0)
        {
            return [];
        }

        var runs = new List<RailChartRun>();
        var points = new List<RailChartPoint>();

        foreach (var point in series)
        {
            if (point.Percent is not { } percent
                || point.Timestamp < from
                || point.Timestamp > to)
            {
                EndRun(points, runs);
                continue;
            }

            if (point.BreakBefore && points.Count > 0)
            {
                EndRun(points, runs);
            }

            var across = Math.Clamp((point.Timestamp - from).TotalMilliseconds / span.TotalMilliseconds, 0, 1);
            var down = 1 - (Math.Clamp(percent, 0, 100) / 100);
            var placed = Inset + (down * (1 - (2 * Inset)));

            points.Add(new RailChartPoint(across, placed));
        }

        EndRun(points, runs);

        return runs.AsReadOnly();
    }

    /// <summary>Moves the points gathered so far into a run of their own.</summary>
    /// <param name="points">The points of the line being built.</param>
    /// <param name="runs">The lines finished so far.</param>
    /// <remarks>
    /// A run of one point is kept: a chart draws it as a short mark, and dropping it would
    /// hide a reading that was taken. A run of none is not a line at all.
    /// </remarks>
    private static void EndRun(List<RailChartPoint> points, List<RailChartRun> runs)
    {
        if (points.Count == 0)
        {
            return;
        }

        runs.Add(new RailChartRun(points.ToArray()));
        points.Clear();
    }
}
