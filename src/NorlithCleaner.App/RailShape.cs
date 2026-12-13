using NorlithCleaner.Core.Monitoring;
using Windows.Foundation;

namespace NorlithCleaner;

/// <summary>
/// Builds the outline the window manager uses to clip the rail and its cards to what is
/// actually drawn.
/// </summary>
/// <remarks>
/// <para>
/// Every shape here is a plain rounded rectangle. The rail used to carry a cove on the screen
/// edge and a smaller radius on the desktop side, which read as a corner cut out of the strip;
/// the strip now runs one radius past the edge of the screen, so the two corners that meet the
/// edge fall off the screen and the corners the user can see are the same round on every side.
/// </para>
/// <para>
/// A window region is a one-bit shape: its edge is never antialiased, so a coarse polygon shows
/// as steps. The step count is therefore high enough that each step is a fraction of a pixel at
/// the radii used here, and the region edge sits underneath the antialiased border that paints
/// the same shape.
/// </para>
/// </remarks>
internal static class RailShape
{
    /// <summary>Radius of every visible corner, in DIPs.</summary>
    public const double RoundDips = 12;

    /// <summary>How many line segments each quarter turn is split into.</summary>
    private const int ArcSteps = 32;

    /// <summary>Builds the outline of a rail strip turned for the edge it is on.</summary>
    /// <param name="edge">The screen edge the strip is attached to.</param>
    /// <param name="width">Width of the strip as drawn, in DIPs.</param>
    /// <param name="height">Height of the strip as drawn, in DIPs.</param>
    /// <returns>The outline's points, clockwise, in the strip's own coordinates.</returns>
    /// <remarks>
    /// The shape no longer depends on the edge: the strip is drawn a radius past the screen
    /// edge, so the same rounded rectangle is flush with every edge it can sit on. The parameter
    /// stays because the window region and the strip are built together and the caller already
    /// knows the edge.
    /// </remarks>
    public static Point[] Strip(RailEdge edge, double width, double height)
    {
        _ = edge;

        return Rounded(width, height, RoundDips);
    }

    /// <summary>Builds a rounded rectangle, the shape of a card or the control sheet.</summary>
    /// <param name="width">Width of the rectangle, in DIPs.</param>
    /// <param name="height">Height of the rectangle, in DIPs.</param>
    /// <param name="radius">Corner radius, in DIPs.</param>
    /// <returns>The outline's points, clockwise.</returns>
    public static Point[] Rounded(double width, double height, double radius)
    {
        var r = Math.Max(0, Math.Min(radius, Math.Min(width, height) / 2));
        var points = new List<Point>();

        if (r <= 0)
        {
            return
            [
                new Point(0, 0),
                new Point(width, 0),
                new Point(width, height),
                new Point(0, height),
            ];
        }

        Arc(points, r, r, r, 180, 270);
        Arc(points, width - r, r, r, 270, 360);
        Arc(points, width - r, height - r, r, 0, 90);
        Arc(points, r, height - r, r, 90, 180);

        return [.. points];
    }

    /// <summary>Adds a quarter turn of a circle to an outline.</summary>
    /// <param name="points">The outline being built.</param>
    /// <param name="centreX">Centre of the circle, in DIPs.</param>
    /// <param name="centreY">Centre of the circle, in DIPs.</param>
    /// <param name="radius">Radius of the circle, in DIPs.</param>
    /// <param name="from">First angle in degrees, zero pointing left along the screen.</param>
    /// <param name="to">Last angle in degrees.</param>
    /// <remarks>
    /// Angles are measured in screen coordinates, so a positive angle turns downwards.
    /// </remarks>
    private static void Arc(
        List<Point> points,
        double centreX,
        double centreY,
        double radius,
        double from,
        double to)
    {
        for (var step = 0; step <= ArcSteps; step++)
        {
            var angle = (from + ((to - from) * step / ArcSteps)) * Math.PI / 180;

            points.Add(new Point(
                centreX + (radius * Math.Cos(angle)),
                centreY + (radius * Math.Sin(angle))));
        }
    }
}
