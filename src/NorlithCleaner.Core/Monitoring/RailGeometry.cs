namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The rectangle the rail occupies on one monitor, in physical pixels.
/// </summary>
/// <param name="X">Left edge.</param>
/// <param name="Y">Top edge.</param>
/// <param name="Width">Width.</param>
/// <param name="Height">Height.</param>
/// <param name="Expanded">
/// Whether this is the open rail rather than the collapsed strip.
/// </param>
/// <param name="Scale">Dots per DIP the rectangle was computed at.</param>
public sealed record RailLayout(
    int X,
    int Y,
    int Width,
    int Height,
    bool Expanded,
    double Scale);

/// <summary>
/// Works out where the rail and its cards sit on a monitor.
/// </summary>
/// <remarks>
/// <para>
/// The design is written in DIPs and every result here is physical pixels, so each figure
/// is multiplied by the monitor's scale and rounded once. A 1.5 scale therefore cannot
/// drift a pixel per widget down the rail.
/// </para>
/// <para>
/// Nothing here touches a window. The caller applies the rectangles to whatever surface it
/// draws the rail on, which keeps the arithmetic testable on a machine with no rail.
/// </para>
/// </remarks>
public static class RailGeometry
{
    /// <summary>Width of the rail when it is collapsed, in DIPs.</summary>
    public const int CollapsedWidthDips = 56;

    /// <summary>Height of a collapsed top rail, in DIPs.</summary>
    public const int TopHeightDips = 52;

    /// <summary>Width of one card, in DIPs.</summary>
    public const int CardWidthDips = 240;

    /// <summary>Height of one card, in DIPs.</summary>
    public const int CardHeightDips = 180;

    /// <summary>The gap between the rail and a card beside it, in DIPs.</summary>
    public const int CardGapDips = 6;

    /// <summary>Height of one widget slot in a side rail, in DIPs.</summary>
    public const int WidgetHeightDips = 62;

    /// <summary>Width of one widget slot in a top rail, in DIPs.</summary>
    public const int TopWidgetWidthDips = 72;

    /// <summary>Padding above the first widget and below the last one, in DIPs.</summary>
    public const int WindowPaddingDips = 6;

    /// <summary>Works out the collapsed strip.</summary>
    /// <param name="edge">The edge the rail is attached to.</param>
    /// <param name="fullEdge">
    /// Whether a side rail runs the full height of the screen instead of hugging its gauges.
    /// </param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="widgetCount">How many gauges the rail shows.</param>
    /// <returns>The collapsed rectangle, in physical pixels.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="area"/> is null.</exception>
    /// <remarks>
    /// <para>
    /// A side rail is centred on the monitor's height so it does not read as belonging to
    /// the top or the bottom of the screen.
    /// </para>
    /// <para>
    /// A top rail always spans the work area and ignores <paramref name="fullEdge"/>: it is
    /// already as wide as the screen, so there is nothing left to run out to. Any edge value
    /// other than <see cref="RailEdge.Left"/> and <see cref="RailEdge.Top"/> is treated as
    /// the right edge, which is the default.
    /// </para>
    /// </remarks>
    public static RailLayout Collapse(
        RailEdge edge,
        bool fullEdge,
        RailMonitorArea area,
        int widgetCount)
    {
        ArgumentNullException.ThrowIfNull(area);

        if (edge == RailEdge.Top)
        {
            return new RailLayout(
                area.X,
                area.Y,
                area.Width,
                Pixels(TopHeightDips, area.Scale),
                Expanded: false,
                area.Scale);
        }

        var height = SideHeight(fullEdge, area, widgetCount);
        var width = Pixels(CollapsedWidthDips, area.Scale);
        var x = edge == RailEdge.Left ? area.X : area.X + area.Width - width;

        return new RailLayout(x, CentreY(area, height), width, height, Expanded: false, area.Scale);
    }

    /// <summary>Works out the open rail, with room for a card beside it.</summary>
    /// <param name="edge">The edge the rail is attached to.</param>
    /// <param name="fullEdge">
    /// Whether a side rail runs the full height of the screen instead of hugging its gauges.
    /// </param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="widgetCount">How many gauges the rail shows.</param>
    /// <returns>The open rectangle, in physical pixels.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="area"/> is null.</exception>
    /// <remarks>
    /// The open rail keeps the collapsed strip and adds one card's width, with the gap
    /// between them. It stays flush against its edge, so opening it never moves the strip
    /// the pointer is on. Any edge value other than <see cref="RailEdge.Left"/> and
    /// <see cref="RailEdge.Top"/> is treated as the right edge.
    /// </remarks>
    public static RailLayout Expand(
        RailEdge edge,
        bool fullEdge,
        RailMonitorArea area,
        int widgetCount)
    {
        ArgumentNullException.ThrowIfNull(area);

        if (edge == RailEdge.Top)
        {
            return new RailLayout(
                area.X,
                area.Y,
                area.Width,
                Pixels(TopHeightDips + CardGapDips + CardHeightDips, area.Scale),
                Expanded: true,
                area.Scale);
        }

        var height = SideHeight(fullEdge, area, widgetCount);
        var width = Pixels(CollapsedWidthDips + CardGapDips + CardWidthDips, area.Scale);
        var x = edge == RailEdge.Left ? area.X : area.X + area.Width - width;

        return new RailLayout(x, CentreY(area, height), width, height, Expanded: true, area.Scale);
    }

    /// <summary>Works out the rail while a card is expected but has not been drawn yet.</summary>
    /// <param name="edge">The edge the rail is attached to.</param>
    /// <param name="fullEdge">
    /// Whether a side rail runs the full height of the screen instead of hugging its gauges.
    /// </param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="widgetCount">How many gauges the rail shows.</param>
    /// <returns>The rectangle, in physical pixels.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="area"/> is null.</exception>
    /// <remarks>
    /// The strip is the only thing drawn while the pointer is on a gauge and the card it opens
    /// has not appeared yet. The window is one gap wider than the strip so the card, when it
    /// arrives, lands in space the window already covers and the strip does not move under the
    /// pointer. A card's width belongs to the window only while the card is on it, which is what
    /// keeps the open space from painting a surface that has nothing on it.
    /// </remarks>
    public static RailLayout Hover(
        RailEdge edge,
        bool fullEdge,
        RailMonitorArea area,
        int widgetCount)
    {
        ArgumentNullException.ThrowIfNull(area);

        if (edge == RailEdge.Top)
        {
            return new RailLayout(
                area.X,
                area.Y,
                area.Width,
                Pixels(TopHeightDips + CardGapDips, area.Scale),
                Expanded: true,
                area.Scale);
        }

        var height = SideHeight(fullEdge, area, widgetCount);
        var width = Pixels(CollapsedWidthDips + CardGapDips, area.Scale);
        var x = edge == RailEdge.Left ? area.X : area.X + area.Width - width;

        return new RailLayout(x, CentreY(area, height), width, height, Expanded: true, area.Scale);
    }

    /// <summary>Works out where one gauge's card sits when the rail is open.</summary>
    /// <param name="expanded">The layout <see cref="Expand"/> returned for this rail.</param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="gaugeIndex">Which gauge's card to place, counting from zero.</param>
    /// <returns>The card's rectangle, in physical pixels, inside the work area.</returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="expanded"/> or <paramref name="area"/> is null.
    /// </exception>
    /// <remarks>
    /// <para>
    /// The card is placed beside its gauge and then pushed back inside the work area, so a
    /// rail near the bottom of the screen shows its last card above the edge instead of past
    /// it. A card is never pushed above or left of the work area.
    /// </para>
    /// <para>
    /// The edge is read from the layout rather than passed in: a top rail is the only one as
    /// wide as the monitor, and a side rail's cards start from the same inset whether the
    /// rail is on the left or the right. That inset is measured from the edge the strip is
    /// not on, so the card never covers the strip the pointer has to reach.
    /// </para>
    /// </remarks>
    public static RailLayout CardBounds(
        RailLayout expanded,
        RailMonitorArea area,
        int gaugeIndex)
    {
        ArgumentNullException.ThrowIfNull(expanded);
        ArgumentNullException.ThrowIfNull(area);

        var onTopEdge = expanded.Width >= area.Width;

        // A side rail is flush with one edge of the work area. The card goes on the side away
        // from that edge, so it is beside the strip on a left rail and before it on a right one.
        var onRightEdge = !onTopEdge && expanded.X + expanded.Width >= area.X + area.Width;

        var width = Pixels(CardWidthDips, expanded.Scale);
        var height = Pixels(CardHeightDips, expanded.Scale);

        int x;

        if (onTopEdge)
        {
            x = expanded.X + Pixels(
                WindowPaddingDips + (gaugeIndex * TopWidgetWidthDips),
                expanded.Scale);
        }
        else if (onRightEdge)
        {
            x = expanded.X + expanded.Width
                - Pixels(CollapsedWidthDips + CardGapDips + CardWidthDips, expanded.Scale);
        }
        else
        {
            x = expanded.X + Pixels(CollapsedWidthDips + CardGapDips, expanded.Scale);
        }

        var y = onTopEdge
            ? expanded.Y + Pixels(TopHeightDips + CardGapDips, expanded.Scale)
            : expanded.Y + Pixels(
                WindowPaddingDips + (gaugeIndex * WidgetHeightDips),
                expanded.Scale);

        return new RailLayout(
            ClampInside(x, width, area.X, area.Width),
            ClampInside(y, height, area.Y, area.Height),
            width,
            height,
            Expanded: false,
            expanded.Scale);
    }

    private static int SideHeight(bool fullEdge, RailMonitorArea area, int widgetCount) =>
        fullEdge
            ? area.Height
            : Pixels((WindowPaddingDips * 2) + (widgetCount * WidgetHeightDips), area.Scale);

    /// <summary>Reports whether a granted rectangle holds the whole strip.</summary>
    /// <param name="strip">The rectangle the rail's window occupies.</param>
    /// <param name="left">Left side of the granted rectangle.</param>
    /// <param name="top">Top side of the granted rectangle.</param>
    /// <param name="right">Right side of the granted rectangle.</param>
    /// <param name="bottom">Bottom side of the granted rectangle.</param>
    /// <returns>True when the granted rectangle covers the strip.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="strip"/> is null.</exception>
    /// <remarks>
    /// The shell answers an appbar position request with the part of the rectangle that is
    /// still free, and it reports success either way, so this is the only test that tells a
    /// real reservation from a refused one. A pixel of rounding is allowed on each side
    /// because a scaled display can land a fraction of a pixel out; anything more, including a
    /// rectangle that is the right size but shifted, means part of the strip belongs to the
    /// taskbar or to another reserved area and the rail must not sit there. A grant larger
    /// than the strip is accepted, because it takes nothing away from anything else.
    /// </remarks>
    public static bool Covers(RailLayout strip, int left, int top, int right, int bottom)
    {
        ArgumentNullException.ThrowIfNull(strip);

        return left <= strip.X + 1
            && top <= strip.Y + 1
            && right >= strip.X + strip.Width - 1
            && bottom >= strip.Y + strip.Height - 1;
    }

    private static int CentreY(RailMonitorArea area, int height) =>
        area.Y + ((area.Height - height) / 2);

    private static int Pixels(int dips, double scale) =>
        (int)Math.Round(dips * scale, MidpointRounding.AwayFromZero);

    private static int ClampInside(int start, int size, int origin, int extent)
    {
        var latest = origin + extent - size;

        return Math.Min(Math.Max(start, origin), Math.Max(latest, origin));
    }
}
