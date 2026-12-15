namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The work area of one monitor in physical pixels, and the scale it is drawn at.
/// </summary>
/// <param name="DeviceName">The device name Windows reports for the display.</param>
/// <param name="X">Left edge of the work area.</param>
/// <param name="Y">Top edge of the work area.</param>
/// <param name="Width">Width of the work area.</param>
/// <param name="Height">Height of the work area.</param>
/// <param name="Scale">Dots per DIP, so 1.0 at 96 dpi and 1.5 at 144 dpi.</param>
/// <remarks>
/// The rectangle is the work area rather than the whole monitor: the taskbar and any
/// docked application bar are already excluded, so a rail placed against an edge lands
/// beside them instead of under them. The design figures are in DIPs and every one of them
/// is multiplied by <paramref name="Scale"/> before it becomes a pixel.
/// </remarks>
public sealed record RailMonitorArea(
    string DeviceName,
    int X,
    int Y,
    int Width,
    int Height,
    double Scale);
