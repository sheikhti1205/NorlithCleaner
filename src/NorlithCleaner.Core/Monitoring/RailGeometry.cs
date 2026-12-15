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
/// Where one side rail, its viewport, its controls and its hidden handle sit on a monitor.
/// </summary>
/// <param name="Strip">The strip's client rectangle, including both padding bands.</param>
/// <param name="Viewport">The part of the strip the readings scroll inside.</param>
/// <param name="Tab">The actions tab under the strip, or beside it when room is short.</param>
/// <param name="Hide">The hide button, or null when it is not shown.</param>
/// <param name="Handle">The hidden handle, or null in a reserved rail.</param>
/// <param name="VisibleRows">How many readings the viewport shows at once.</param>
/// <param name="RowPitch">Height of one reading, in physical pixels.</param>
/// <param name="RingDiameter">Diameter of one ring, in physical pixels.</param>
/// <param name="ControlsInward">
/// Whether the controls sit beside the strip because stacking them would not fit.
/// </param>
public sealed record RailSideLayout(
    RailLayout Strip,
    RailLayout Viewport,
    RailLayout Tab,
    RailLayout? Hide,
    RailLayout? Handle,
    int VisibleRows,
    int RowPitch,
    int RingDiameter,
    bool ControlsInward);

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
    public const int CardHeightDips = 200;

    /// <summary>Width of the legacy control sheet, in DIPs.</summary>
    public const int SheetWidthDips = 200;

    /// <summary>The gap between the rail and a card beside it, in DIPs.</summary>
    public const int CardGapDips = 6;

    /// <summary>Height of one widget slot in a side rail, in DIPs.</summary>
    public const int WidgetHeightDips = 62;

    /// <summary>Width of one widget slot in a top rail, in DIPs.</summary>
    public const int TopWidgetWidthDips = 72;

    /// <summary>Padding above the first widget and below the last one, in DIPs.</summary>
    public const int WindowPaddingDips = 6;

    /// <summary>Width of a compact side strip, in DIPs.</summary>
    public const int CompactStripWidthDips = 38;

    /// <summary>Width of a comfortable side strip, in DIPs.</summary>
    public const int ComfortableStripWidthDips = 44;

    /// <summary>Width of a large side strip, in DIPs.</summary>
    public const int LargeStripWidthDips = 50;

    /// <summary>Height of one compact reading, in DIPs.</summary>
    public const int CompactRowPitchDips = 42;

    /// <summary>Height of one comfortable reading, in DIPs.</summary>
    public const int ComfortableRowPitchDips = 48;

    /// <summary>Height of one large reading, in DIPs.</summary>
    public const int LargeRowPitchDips = 54;

    /// <summary>Diameter of a ring on a compact strip, in DIPs.</summary>
    public const int CompactRingDiameterDips = 28;

    /// <summary>Diameter of a ring on a comfortable strip, in DIPs.</summary>
    public const int ComfortableRingDiameterDips = 32;

    /// <summary>Diameter of a ring on a large strip, in DIPs.</summary>
    public const int LargeRingDiameterDips = 36;

    /// <summary>Space between a strip's end and the first and last reading, in DIPs.</summary>
    public const int StripPaddingDips = 5;

    /// <summary>Width of the actions tab and of the hide button, in DIPs.</summary>
    public const int ControlWidthDips = 26;

    /// <summary>Height of the actions tab and of the hide button, in DIPs.</summary>
    public const int ControlHeightDips = 24;

    /// <summary>Space between the strip and its controls, and between the two controls, in DIPs.</summary>
    public const int ControlGapDips = 6;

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

    /// <summary>Width of one side strip at a density, in DIPs and before text scaling.</summary>
    /// <param name="density">How much room one reading takes.</param>
    /// <returns>The strip's width.</returns>
    public static int StripWidthDips(RailDensity density) => density switch
    {
        RailDensity.Comfortable => ComfortableStripWidthDips,
        RailDensity.Large => LargeStripWidthDips,
        _ => CompactStripWidthDips,
    };

    /// <summary>Height of one reading at a density, in DIPs and before text scaling.</summary>
    /// <param name="density">How much room one reading takes.</param>
    /// <returns>The height of one row.</returns>
    public static int RowPitchDips(RailDensity density) => density switch
    {
        RailDensity.Comfortable => ComfortableRowPitchDips,
        RailDensity.Large => LargeRowPitchDips,
        _ => CompactRowPitchDips,
    };

    /// <summary>Diameter of one ring at a density, in DIPs and before text scaling.</summary>
    /// <param name="density">How much room one reading takes.</param>
    /// <returns>The ring's diameter.</returns>
    public static int RingDiameterDips(RailDensity density) => density switch
    {
        RailDensity.Comfortable => ComfortableRingDiameterDips,
        RailDensity.Large => LargeRingDiameterDips,
        _ => CompactRingDiameterDips,
    };

    /// <summary>
    /// Works out one side rail's strip, viewport, controls and hidden handle.
    /// </summary>
    /// <param name="area">The selected monitor's work area and scale.</param>
    /// <param name="settings">The settings for the rail.</param>
    /// <param name="eligibleCount">How many readings the strip has to show.</param>
    /// <param name="textScale">The system text scale, so larger text gets larger rows.</param>
    /// <param name="modeInForce">
    /// The mode the rail is actually in, which is the saved mode unless a reservation was
    /// refused.
    /// </param>
    /// <returns>
    /// The rectangles, or null when the work area cannot hold one reading with its controls.
    /// </returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="area"/> or <paramref name="settings"/> is null.
    /// </exception>
    /// <remarks>
    /// <para>
    /// The strip hugs the edge and sits wherever the saved position puts it inside the
    /// available travel, so its centre is not the screen's centre. Its width is the design
    /// width of the chosen density and never the width of anything that opens beside it:
    /// a card is a window of its own, and a strip that grew to hold one would take screen
    /// space it does not reserve.
    /// </para>
    /// <para>
    /// The visible count is the smaller of what was asked for, what there is, and what the
    /// height allows. When the height allows nothing, one reading with its controls beside
    /// it is tried; when even that does not fit, the answer is null and the caller leaves
    /// the rail off the screen rather than drawing something unreadable.
    /// </para>
    /// <para>
    /// A reserved rail has no handle and no hide button, because its strip is part of the
    /// desktop and there is nothing to retreat from. The saved values are untouched.
    /// </para>
    /// <para>
    /// A saved top rail is described by <see cref="Collapse"/> and <see cref="Expand"/>, so
    /// asking this method about one returns null instead of inventing a side layout for it.
    /// </para>
    /// </remarks>
    public static RailSideLayout? PlaceSide(
        RailMonitorArea area,
        RailSettings settings,
        int eligibleCount,
        double textScale,
        RailMode modeInForce)
    {
        ArgumentNullException.ThrowIfNull(area);
        ArgumentNullException.ThrowIfNull(settings);

        if (settings.Edge == RailEdge.Top)
        {
            return null;
        }

        var compact = (settings.Compact ?? RailCompactSettings.Default).Sanitized();
        var edge = settings.Edge == RailEdge.Left ? RailEdge.Left : RailEdge.Right;
        var scale = double.IsFinite(area.Scale) && area.Scale > 0 ? area.Scale : 1d;

        // Larger text makes the rows taller and the strip wider instead of clipping the
        // reading. Every figure keeps its proportion, so a ring stays round and the value
        // still fits beneath it.
        var zoom = double.IsFinite(textScale) ? Math.Clamp(textScale, 1d, 3d) : 1d;

        var stripWidth = Pixels(StripWidthDips(compact.Density) * zoom, scale);
        var pitch = Pixels(RowPitchDips(compact.Density) * zoom, scale);
        var ring = Pixels(RingDiameterDips(compact.Density) * zoom, scale);
        var pad = Pixels(StripPaddingDips * zoom, scale);
        var controlWidth = Pixels(ControlWidthDips * zoom, scale);
        var controlHeight = Pixels(ControlHeightDips * zoom, scale);
        var gap = Pixels(ControlGapDips * zoom, scale);

        var docked = modeInForce == RailMode.Dock;
        var hideShown = compact.ShowHideButton && !docked;

        var stackedControls = gap + controlHeight + (hideShown ? gap + controlHeight : 0);
        var room = area.Height - (2 * pad) - stackedControls;
        var rowsThatFit = room > 0 ? room / pitch : 0;
        var inward = false;

        int rows;

        if (rowsThatFit >= 1)
        {
            rows = Math.Min(
                Math.Min(compact.VisibleItemCount, Math.Max(eligibleCount, 1)),
                rowsThatFit);
        }
        else
        {
            // One reading with its controls beside it is the last arrangement that is still
            // a rail. Smaller than that is not a rail with smaller targets, it is a line of
            // unreadable pixels, so the caller leaves the strip off the screen.
            var oneRow = pitch + (2 * pad);
            var beside = stripWidth + gap + controlWidth;

            if (oneRow > area.Height || beside > area.Width)
            {
                return null;
            }

            rows = 1;
            inward = true;
        }

        var stripHeight = (rows * pitch) + (2 * pad);
        var assemblyHeight = stripHeight
            + (inward ? 0 : gap + controlHeight + (hideShown ? gap + controlHeight : 0));
        var travel = Math.Max(0, area.Height - assemblyHeight);
        var position = Math.Clamp(
            compact.PositionPercent,
            RailCompactSettings.MinimumPositionPercent,
            RailCompactSettings.MaximumPositionPercent);
        var top = area.Y + (int)Math.Round(
            travel * position / 100d,
            MidpointRounding.AwayFromZero);
        var x = edge == RailEdge.Left ? area.X : area.X + area.Width - stripWidth;

        var strip = new RailLayout(x, top, stripWidth, stripHeight, Expanded: false, scale);
        var viewport = new RailLayout(
            x,
            top + pad,
            stripWidth,
            stripHeight - (2 * pad),
            Expanded: false,
            scale);

        var tabX = inward
            ? (edge == RailEdge.Left ? x + stripWidth + gap : x - gap - controlWidth)
            : x + ((stripWidth - controlWidth) / 2);
        var tabY = inward ? top + ((stripHeight - controlHeight) / 2) : top + stripHeight + gap;
        var tab = new RailLayout(tabX, tabY, controlWidth, controlHeight, Expanded: false, scale);

        RailLayout? hide = null;

        if (hideShown && tabY + controlHeight + gap + controlHeight <= area.Y + area.Height)
        {
            hide = new RailLayout(
                tabX,
                tabY + controlHeight + gap,
                controlWidth,
                controlHeight,
                Expanded: false,
                scale);
        }

        RailLayout? handle = null;

        if (!docked)
        {
            var handleWidth = Pixels(compact.HandleWidthDips, scale);
            var handleHeight = Pixels(compact.HandleHeightDips, scale);

            handle = new RailLayout(
                x + ((stripWidth - handleWidth) / 2),
                ClampInside(
                    top + ((stripHeight - handleHeight) / 2),
                    handleHeight,
                    area.Y,
                    area.Height),
                handleWidth,
                handleHeight,
                Expanded: false,
                scale);
        }

        return new RailSideLayout(strip, viewport, tab, hide, handle, rows, pitch, ring, inward);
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
        int gaugeIndex) =>
        CardBounds(expanded, area, gaugeIndex, CardHeightDips);

    /// <summary>Works out where one gauge's card sits when the card is its own height.</summary>
    /// <param name="expanded">The layout <see cref="Expand"/> returned for this rail.</param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="gaugeIndex">Which gauge's card to place, counting from zero.</param>
    /// <param name="heightDips">How tall the card's content made it, in DIPs.</param>
    /// <returns>The card's rectangle, in physical pixels, inside the work area.</returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="expanded"/> or <paramref name="area"/> is null.
    /// </exception>
    /// <remarks>
    /// The card is a window of its own now, so its height is whatever its content measured
    /// rather than a fixed 200 DIPs. Everything else is placed as before: beside the gauge for
    /// a side rail, below it for a top rail, and pushed back inside the work area at the bottom.
    /// A card is never pushed above or left of the work area.
    /// </remarks>
    public static RailLayout CardBounds(
        RailLayout expanded,
        RailMonitorArea area,
        int gaugeIndex,
        int heightDips) =>
        CardBounds(expanded, area, gaugeIndex, heightDips, CardWidthDips);

    /// <summary>Works out where one gauge's card sits with an explicit width and height.</summary>
    /// <param name="expanded">The layout <see cref="Expand"/> returned for this rail.</param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="gaugeIndex">Which gauge's card to place, counting from zero.</param>
    /// <param name="heightDips">How tall the card's content made it, in DIPs.</param>
    /// <param name="widthDips">How wide the card's content made it, in DIPs.</param>
    /// <returns>The card's rectangle, in physical pixels, inside the work area.</returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="expanded"/> or <paramref name="area"/> is null.
    /// </exception>
    /// <remarks>
    /// The width and height are both bounded by the work area before placement, so a very
    /// narrow work area narrows the card instead of leaving the card's fixed width hanging past
    /// its edge. A card that fits keeps the same place it had before.
    /// </remarks>
    public static RailLayout CardBounds(
        RailLayout expanded,
        RailMonitorArea area,
        int gaugeIndex,
        int heightDips,
        double widthDips)
    {
        ArgumentNullException.ThrowIfNull(expanded);
        ArgumentNullException.ThrowIfNull(area);

        var scale = expanded.Scale <= 0 ? 1 : expanded.Scale;
        var onTopEdge = expanded.Width >= area.Width;

        // A side rail is flush with one edge of the work area. The card goes on the side away
        // from that edge, so it is beside the strip on a left rail and before it on a right one.
        var onRightEdge = !onTopEdge && expanded.X + expanded.Width >= area.X + area.Width;

        var requestedWidth = double.IsFinite(widthDips) && widthDips > 0 ? widthDips : CardWidthDips;
        var width = Math.Min(
            Math.Max(1, area.Width),
            Math.Max(1, Pixels(Math.Min(requestedWidth, Math.Max(1, area.Width / scale)), scale)));
        var height = Math.Min(
            Math.Max(1, area.Height),
            Math.Max(1, Pixels(Math.Max(heightDips, 1), scale)));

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
                - Pixels(CollapsedWidthDips + CardGapDips, expanded.Scale) - width;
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

    /// <summary>Works out where the legacy control sheet hangs with an explicit width and height.</summary>
    /// <param name="edge">The edge the rail is attached to.</param>
    /// <param name="expanded">The layout <see cref="Expand"/> returned for this rail.</param>
    /// <param name="area">The monitor's work area and scale.</param>
    /// <param name="heightDips">How tall the sheet's content made it, in DIPs.</param>
    /// <param name="widthDips">How wide the sheet is drawn, in DIPs.</param>
    /// <returns>The sheet's rectangle, in physical pixels, inside the work area.</returns>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="expanded"/> or <paramref name="area"/> is null.
    /// </exception>
    /// <remarks>
    /// The sheet is bounded by the work area in both directions before it is clamped into
    /// place. A work area narrower than the sheet's design width therefore narrows the sheet
    /// instead of pushing its right side past the screen edge.
    /// </remarks>
    public static RailLayout SheetBounds(
        RailEdge edge,
        RailLayout expanded,
        RailMonitorArea area,
        int heightDips,
        double widthDips)
    {
        ArgumentNullException.ThrowIfNull(expanded);
        ArgumentNullException.ThrowIfNull(area);

        var scale = expanded.Scale <= 0 ? 1 : expanded.Scale;
        var requestedWidth = double.IsFinite(widthDips) && widthDips > 0 ? widthDips : SheetWidthDips;
        var width = Math.Min(
            Math.Max(1, area.Width),
            Math.Max(1, Pixels(Math.Min(requestedWidth, Math.Max(1, area.Width / scale)), scale)));
        var height = Math.Min(
            Math.Max(1, area.Height),
            Math.Max(1, Pixels(Math.Max(heightDips, 1), scale)));

        var left = edge switch
        {
            RailEdge.Right => expanded.X + expanded.Width
                - Pixels(CollapsedWidthDips + CardGapDips, scale) - width,
            RailEdge.Top => expanded.X + Pixels(WindowPaddingDips, scale),
            _ => expanded.X + Pixels(CollapsedWidthDips + CardGapDips, scale),
        };

        var top = edge == RailEdge.Top
            ? expanded.Y + Pixels(TopHeightDips + CardGapDips, scale)
            : expanded.Y + Pixels(WindowPaddingDips, scale);

        return new RailLayout(
            ClampInside(left, width, area.X, area.Width),
            ClampInside(top, height, area.Y, area.Height),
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

    /// <summary>
    /// Works out the rail's new position along its edge after a drag.
    /// </summary>
    /// <param name="startPercent">Where the drag started, from 0 to 100.</param>
    /// <param name="deltaDips">How far the pointer moved down the edge, in DIPs.</param>
    /// <param name="travelDips">How far the rail can travel along the edge, in DIPs.</param>
    /// <returns>The position to save, from 0 to 100.</returns>
    /// <remarks>
    /// The result is computed from the position the drag started at, not from the strip's
    /// current place, so a drag that is previewed in steps still ends where the pointer is
    /// rather than accumulating rounding. A work area with no travel leaves the position
    /// exactly as it was, because a percentage taken from a zero distance is not a position.
    /// </remarks>
    public static int PositionFromDrag(int startPercent, double deltaDips, double travelDips)
    {
        var start = Math.Clamp(
            startPercent,
            RailCompactSettings.MinimumPositionPercent,
            RailCompactSettings.MaximumPositionPercent);

        if (!(travelDips > 0) || !double.IsFinite(deltaDips))
        {
            return start;
        }

        var moved = start + (deltaDips * 100d / travelDips);

        return Math.Clamp(
            (int)Math.Round(moved, MidpointRounding.AwayFromZero),
            RailCompactSettings.MinimumPositionPercent,
            RailCompactSettings.MaximumPositionPercent);
    }

    private static int CentreY(RailMonitorArea area, int height) =>
        area.Y + ((area.Height - height) / 2);

    private static int Pixels(double dips, double scale) =>
        (int)Math.Round(dips * scale, MidpointRounding.AwayFromZero);

    private static int ClampInside(int start, int size, int origin, int extent)
    {
        var latest = origin + extent - size;

        return Math.Min(Math.Max(start, origin), Math.Max(latest, origin));
    }
}
