namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Decides whether a window covers a monitor the way a fullscreen program does.
/// </summary>
/// <remarks>
/// <para>
/// A fullscreen window sits on the monitor rectangle edge for edge, or a little beyond it
/// when it has a drop shadow around a borderless body. A maximised window stops at the work
/// area instead, short of the taskbar, so comparing against the rectangle on every side
/// separates the two.
/// </para>
/// <para>
/// The shell is excluded by class name: the desktop, its wallpaper host, the taskbar and the
/// core window all cover the screen by design and are never the reason to hide the rail.
/// </para>
/// <para>
/// It never throws. A null area, a null class name or a hostile rectangle is answered with
/// false or true on the geometry alone.
/// </para>
/// </remarks>
public static class FullscreenPredicate
{
    /// <summary>
    /// How far an edge may sit from the monitor edge and still count as fullscreen.
    /// </summary>
    /// <remarks>
    /// The allowance runs both ways: a window may sit this far outside the monitor, as a
    /// borderless window with a shadow does, and this far inside it, as a window placed by
    /// whole pixels often does.
    /// </remarks>
    public const int TolerancePixels = 2;

    /// <summary>Whether the rectangle covers the monitor that <paramref name="area"/> describes.</summary>
    /// <param name="area">The monitor rectangle the window is tested against.</param>
    /// <param name="left">The window's left edge in physical pixels.</param>
    /// <param name="top">The window's top edge in physical pixels.</param>
    /// <param name="right">The window's right edge in physical pixels.</param>
    /// <param name="bottom">The window's bottom edge in physical pixels.</param>
    /// <param name="className">
    /// The window's class name, or null when it could not be read. Only the shell's own
    /// classes are rejected.
    /// </param>
    /// <returns>True when every edge is within <see cref="TolerancePixels"/> of the matching one.</returns>
    public static bool IsFullscreen(
        RailMonitorArea area,
        int left,
        int top,
        int right,
        int bottom,
        string? className)
    {
        if (area is null || IsShellClass(className))
        {
            return false;
        }

        // The totals are widened before they are compared, so a monitor placed far enough to
        // the right that its right edge leaves the integer range still gives an answer.
        long monitorRight = (long)area.X + area.Width;
        long monitorBottom = (long)area.Y + area.Height;

        return IsWithinTolerance(left, area.X)
            && IsWithinTolerance(top, area.Y)
            && IsWithinTolerance(right, monitorRight)
            && IsWithinTolerance(bottom, monitorBottom);
    }

    private static bool IsWithinTolerance(long edge, long monitorEdge) =>
        Math.Abs(edge - monitorEdge) <= TolerancePixels;

    private static bool IsShellClass(string? className) =>
        !string.IsNullOrEmpty(className)
        && (string.Equals(className, "Progman", StringComparison.OrdinalIgnoreCase)
            || string.Equals(className, "WorkerW", StringComparison.OrdinalIgnoreCase)
            || string.Equals(className, "Shell_TrayWnd", StringComparison.OrdinalIgnoreCase)
            || string.Equals(className, "Windows.UI.Core.CoreWindow", StringComparison.OrdinalIgnoreCase));
}
