namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The arithmetic of a scrollable side strip: which row is at the top, which offsets are
/// allowed, and how paging moves between them.
/// </summary>
/// <remarks>
/// <para>
/// Rows are named by their index in the strip's own order, so the same figure means the same
/// reading before and after a rebuild. Every offset is a multiple of the row pitch, which is
/// what makes a settled strip show whole readings at both ends instead of half of one.
/// </para>
/// <para>
/// Nothing here touches a scroll view or a clock. A viewport that cannot show every row
/// stops at the last index whose row still fills it, and a list with no overflow has one
/// possible offset, zero, so callers never have to special-case an empty strip.
/// </para>
/// </remarks>
public static class RailSideScroll
{
    /// <summary>The last index whose row can sit at the top of the viewport.</summary>
    /// <param name="count">How many readings the strip holds.</param>
    /// <param name="visible">How many readings the viewport shows at once.</param>
    /// <returns>The highest usable row index; zero when there is nothing to scroll.</returns>
    public static int MaxStart(int count, int visible)
    {
        var rows = Math.Max(1, visible);

        return Math.Max(0, Math.Max(0, count) - rows);
    }

    /// <summary>How many readings the viewport shows from a given row.</summary>
    /// <param name="start">The row at the top.</param>
    /// <param name="count">How many readings the strip holds.</param>
    /// <param name="visible">How many readings the viewport shows at once.</param>
    /// <returns>The number of rows inside the viewport, from zero to the visible count.</returns>
    /// <remarks>
    /// A short list fills only part of the viewport. The remainder is empty space under the
    /// last reading, which is why a caller may want the range it is really showing.
    /// </remarks>
    public static int ShownFrom(int start, int count, int visible)
    {
        var rows = Math.Max(1, visible);
        var first = Math.Clamp(start, 0, MaxStart(count, rows));

        return Math.Clamp(Math.Min(rows, Math.Max(0, count) - first), 0, rows);
    }

    /// <summary>The offset that puts a row at the top of the viewport.</summary>
    /// <param name="index">The row.</param>
    /// <param name="pitch">The height of one row, in the same unit as the offset.</param>
    /// <param name="count">How many readings the strip holds.</param>
    /// <param name="visible">How many readings the viewport shows at once.</param>
    /// <returns>The offset to scroll to.</returns>
    public static double Offset(int index, double pitch, int count, int visible)
    {
        var step = Pitch(pitch);

        return Math.Clamp(index, 0, MaxStart(count, visible)) * step;
    }

    /// <summary>The row an offset has settled on.</summary>
    /// <param name="offset">The viewport's scroll offset.</param>
    /// <param name="pitch">The height of one row, in the same unit as the offset.</param>
    /// <param name="count">How many readings the strip holds.</param>
    /// <param name="visible">How many readings the viewport shows at once.</param>
    /// <returns>The row at the top, clamped to a position that fills the viewport.</returns>
    /// <remarks>
    /// A viewport left exactly between two rows belongs to the one above it, so a tie never
    /// skips a reading on its way past.
    /// </remarks>
    public static int Settle(double offset, double pitch, int count, int visible)
    {
        var step = Pitch(pitch);
        var raw = double.IsFinite(offset) ? offset / step : 0;
        var lower = (int)Math.Floor(raw);
        var index = raw - lower > 0.5 ? lower + 1 : lower;

        return Math.Clamp(index, 0, MaxStart(count, visible));
    }

    /// <summary>Moves a paging target one row towards the start or the end.</summary>
    /// <param name="target">The row the last page asked for.</param>
    /// <param name="delta">-1 for the previous reading, 1 for the next.</param>
    /// <param name="count">How many readings the strip holds.</param>
    /// <param name="visible">How many readings the viewport shows at once.</param>
    /// <returns>The row to page to, which does not wrap at either end.</returns>
    public static int Page(int target, int delta, int count, int visible)
    {
        var max = MaxStart(count, visible);
        var moved = Math.Clamp(target, 0, max) + Math.Sign(delta);

        return Math.Clamp(moved, 0, max);
    }

    /// <summary>Substitutes a usable row height for one that cannot be divided by.</summary>
    private static double Pitch(double pitch) =>
        double.IsFinite(pitch) && pitch > 0 ? pitch : 1;
}
