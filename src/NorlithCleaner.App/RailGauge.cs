using System.Globalization;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;

namespace NorlithCleaner;

/// <summary>
/// One ring on the rail: a value, its name, and an arc showing how full it is.
/// </summary>
/// <remarks>
/// <para>
/// The arc is drawn rather than animated by a control so a reading can arrive at any moment
/// without restarting a storyboard, and so an unavailable reading is a plain dash instead of
/// an arc that has to be told to stop.
/// </para>
/// <para>
/// The label is always visible. A ring with no name is decoration; with one it is a gauge.
/// </para>
/// </remarks>
internal sealed class RailGauge
{
    private const double RingSize = 52;
    private const double RingThickness = 5;
    private const double Radius = (RingSize - RingThickness) / 2;

    private static readonly SolidColorBrush TrackBrush = new(Windows.UI.Color.FromArgb(0x40, 0xFF, 0xFF, 0xFF));
    private static readonly SolidColorBrush FillBrush = new(Windows.UI.Color.FromArgb(0xFF, 0x8A, 0xB4, 0xF8));
    private static readonly SolidColorBrush InkBrush = new(Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF));
    private static readonly SolidColorBrush QuietBrush = new(Windows.UI.Color.FromArgb(0xB0, 0xFF, 0xFF, 0xFF));

    private readonly Microsoft.UI.Xaml.Shapes.Path _arc = new()
    {
        Stroke = FillBrush,
        StrokeThickness = RingThickness,
        StrokeStartLineCap = PenLineCap.Round,
        StrokeEndLineCap = PenLineCap.Round,
    };

    private readonly TextBlock _value = new()
    {
        FontSize = 12,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        Foreground = InkBrush,
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
    };

    private readonly TextBlock _label = new()
    {
        FontSize = 10,
        Foreground = QuietBrush,
        HorizontalAlignment = HorizontalAlignment.Center,
    };

    /// <summary>Creates a gauge.</summary>
    /// <param name="label">The short name under the ring.</param>
    /// <param name="accessibleName">What a screen reader should say for the ring.</param>
    public RailGauge(string label, string accessibleName)
    {
        _label.Text = label;

        var ring = new Grid
        {
            Width = RingSize,
            Height = RingSize,
            HorizontalAlignment = HorizontalAlignment.Center,
        };

        ring.Children.Add(new Ellipse
        {
            Width = RingSize,
            Height = RingSize,
            Stroke = TrackBrush,
            StrokeThickness = RingThickness,
            Fill = null,
        });
        ring.Children.Add(_arc);
        ring.Children.Add(_value);

        var stack = new StackPanel
        {
            Spacing = 4,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        stack.Children.Add(ring);
        stack.Children.Add(_label);

        Root = new Grid
        {
            Width = 76,
            Height = 84,
            Background = new SolidColorBrush(Colors.Transparent),
            Children = { stack },
        };

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Root, accessibleName);
    }

    /// <summary>The element to put on the rail.</summary>
    public FrameworkElement Root { get; }

    /// <summary>
    /// Shows a reading, or the dash that means there is none.
    /// </summary>
    /// <param name="percent">The percentage, or null when it could not be read.</param>
    public void Show(double? percent)
    {
        if (percent is not { } value || double.IsNaN(value))
        {
            _value.Text = "—";
            _arc.Data = null;
            return;
        }

        var clamped = Math.Clamp(value, 0, 100);

        _value.Text = ((int)Math.Round(clamped, MidpointRounding.AwayFromZero))
            .ToString(CultureInfo.InvariantCulture);
        _arc.Data = Arc(clamped);
    }

    /// <summary>Draws an arc from twelve o'clock, clockwise, for a share of a full turn.</summary>
    /// <param name="percent">The share, already clamped.</param>
    /// <returns>The geometry.</returns>
    private static PathGeometry Arc(double percent)
    {
        // A full turn cannot be drawn as one arc: its start and end are the same point, and
        // the renderer takes that as nothing to draw at all. At 100% the ring is closed by a
        // hair, which nobody can see and every renderer accepts.
        var sweep = Math.Min(percent, 99.95) / 100 * 360;
        var start = PointAt(-90);
        var end = PointAt(-90 + sweep);

        var figure = new PathFigure
        {
            StartPoint = start,
            IsClosed = false,
        };

        figure.Segments.Add(new ArcSegment
        {
            Point = end,
            Size = new Size(Radius, Radius),
            SweepDirection = SweepDirection.Clockwise,
            IsLargeArc = sweep > 180,
        });

        var geometry = new PathGeometry();
        geometry.Figures.Add(figure);

        return geometry;
    }

    private static Point PointAt(double degrees)
    {
        var radians = degrees * Math.PI / 180;

        return new Point(
            (RingSize / 2) + (Radius * Math.Cos(radians)),
            (RingSize / 2) + (Radius * Math.Sin(radians)));
    }
}
