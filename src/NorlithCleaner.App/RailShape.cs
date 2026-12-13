using Microsoft.UI.Xaml.Media;
using NorlithCleaner.Core.Monitoring;
using Windows.Foundation;

namespace NorlithCleaner;

/// <summary>
/// Builds the outline of the rail strip and its cards: rounded on the side that faces the
/// desktop and notched where the strip meets the screen edge.
/// </summary>
/// <remarks>
/// The outline is drawn as a path rather than given to a border, because a border can only
/// round a corner outwards. The rail's edge side is a cove — the corner curves into the strip
/// rather than away from it — so the strip reads as part of the screen edge instead of a pill
/// resting against it. The same points are used for the window region, so the cove is a real
/// part of the window and the backdrop cannot show through the cut corner.
/// </remarks>
internal static class RailShape
{
    /// <summary>Radius of the two corners that face the desktop, in DIPs.</summary>
    private const double RoundDips = 14;

    /// <summary>Depth of the cove cut into each corner on the screen edge, in DIPs.</summary>
    private const double CoveDips = 6;

    /// <summary>How many line segments each quarter turn is split into.</summary>
    /// <remarks>
    /// A region is built from straight edges, so every curve is a polygon. Eight steps on the
    /// largest radius here is within half a pixel of the curve, which is finer than the edge
    /// can be placed on screen anyway.
    /// </remarks>
    private const int ArcSteps = 8;

    /// <summary>Builds the outline of a rail strip, turned for the edge it is on.</summary>
    /// <param name="edge">The screen edge the strip is attached to.</param>
    /// <param name="width">Width of the strip as drawn, in DIPs.</param>
    /// <param name="height">Height of the strip as drawn, in DIPs.</param>
    /// <returns>The outline's points, clockwise, in the strip's own coordinates.</returns>
    public static Point[] Strip(RailEdge edge, double width, double height)
    {
        var onTopEdge = edge == RailEdge.Top;

        // The strip is drawn as a right-edge strip first: thickness is the reach from the
        // edge and length is the run along it.
        var thickness = onTopEdge ? height : width;
        var length = onTopEdge ? width : height;

        var shortest = Math.Min(thickness, length);
        var round = Math.Min(RoundDips, shortest / 3);
        var cove = Math.Min(CoveDips, shortest / 4);

        var points = new List<Point>();

        // Round on the desktop-facing side and coved on the screen edge, taken clockwise from
        // the top-left corner.
        Arc(points, round, round, round, 180, 270);
        Arc(points, thickness, 0, cove, 180, 90);
        Arc(points, thickness, length, cove, 270, 180);
        Arc(points, round, length - round, round, 90, 180);

        var turned = new Point[points.Count];

        for (var index = 0; index < points.Count; index++)
        {
            var point = points[index];

            turned[index] = edge switch
            {
                RailEdge.Left => new Point(width - point.X, point.Y),
                RailEdge.Top => new Point(point.Y, height - point.X),
                _ => point,
            };
        }

        return turned;
    }

    /// <summary>Builds a rounded rectangle, the shape of a card or the control sheet.</summary>
    /// <param name="width">Width of the rectangle, in DIPs.</param>
    /// <param name="height">Height of the rectangle, in DIPs.</param>
    /// <param name="radius">Corner radius, in DIPs.</param>
    /// <returns>The outline's points, clockwise.</returns>
    public static Point[] Rounded(double width, double height, double radius)
    {
        var r = Math.Min(radius, Math.Min(width, height) / 2);
        var points = new List<Point>();

        Arc(points, r, r, r, 180, 270);
        Arc(points, width - r, r, r, 270, 360);
        Arc(points, width - r, height - r, r, 0, 90);
        Arc(points, r, height - r, r, 90, 180);

        return [.. points];
    }

    /// <summary>Builds the path that paints a rail strip.</summary>
    /// <param name="edge">The screen edge the strip is attached to.</param>
    /// <param name="width">Width of the strip as drawn, in DIPs.</param>
    /// <param name="height">Height of the strip as drawn, in DIPs.</param>
    /// <returns>The geometry to hand to a path's data.</returns>
    public static PathGeometry Build(RailEdge edge, double width, double height)
    {
        var points = Strip(edge, width, height);

        var figure = new PathFigure
        {
            StartPoint = points[0],
            IsClosed = true,
            IsFilled = true,
        };

        for (var index = 1; index < points.Length; index++)
        {
            figure.Segments.Add(new LineSegment { Point = points[index] });
        }

        var geometry = new PathGeometry();
        geometry.Figures.Add(figure);

        return geometry;
    }

    /// <summary>Adds a quarter or half turn of a circle to an outline.</summary>
    /// <param name="points">The outline being built.</param>
    /// <param name="centreX">Centre of the circle, in DIPs.</param>
    /// <param name="centreY">Centre of the circle, in DIPs.</param>
    /// <param name="radius">Radius of the circle, in DIPs.</param>
    /// <param name="from">First angle in degrees, zero pointing left along the screen.</param>
    /// <param name="to">Last angle in degrees.</param>
    /// <remarks>
    /// Angles are measured in screen coordinates, so a positive angle turns downwards. The
    /// points run from <paramref name="from"/> to <paramref name="to"/> whichever way is
    /// shorter, which is what makes one call a corner and the next a notch.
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
