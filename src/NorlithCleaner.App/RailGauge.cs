using System.Globalization;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using NorlithCleaner.Core.Monitoring;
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
/// <para>
/// A side rail stacks the ring above its name in a square slot. A top rail has only the
/// height of one bar to work with, so it uses a smaller ring in a wide slot: the same reading
/// and the same name, arranged to fit the edge it is on.
/// </para>
/// </remarks>
internal sealed class RailGauge
{
    private const double SideRingSize = 38;
    private const double SideRingThickness = 4;
    private const double TopRingSize = 30;
    private const double TopRingThickness = 3;

    private static readonly SolidColorBrush AmberBrush =
        new(Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xC2, 0x4D));

    private static readonly SolidColorBrush AlertBrush =
        new(Windows.UI.Color.FromArgb(0xFF, 0xFF, 0x6B, 0x62));

    /// <summary>The colours the rail draws in, which follow the app's theme.</summary>
    /// <param name="Track">The unfilled part of every ring.</param>
    /// <param name="Text">The reading inside the ring.</param>
    /// <param name="Quiet">The name under the ring.</param>
    public readonly record struct Ink(Windows.UI.Color Track, Windows.UI.Color Text, Windows.UI.Color Quiet);

    private readonly SolidColorBrush _track = new();
    private readonly SolidColorBrush _ink = new();
    private readonly SolidColorBrush _quiet = new();

    /// <summary>How a gauge's arc is coloured between the quiet and the urgent ends.</summary>
    private readonly Windows.UI.Color _accent;

    private readonly double _ringSize;
    private readonly double _radius;
    private readonly SolidColorBrush _fill;
    private readonly Microsoft.UI.Xaml.Shapes.Path _arc;

    private readonly TextBlock _value;
    private readonly TextBlock _label;

    /// <summary>Creates a gauge.</summary>
    /// <param name="label">The short name under the ring.</param>
    /// <param name="accessibleName">What a screen reader should say for the ring.</param>
    /// <param name="compact">Whether the gauge is for a top rail, where height is scarce.</param>
    /// <param name="accent">The ring's colour while the reading is ordinary.</param>
    public RailGauge(
        string label,
        string accessibleName,
        bool compact,
        Windows.UI.Color accent)
    {
        _accent = accent;
        _ringSize = compact ? TopRingSize : SideRingSize;
        _radius = (_ringSize - (compact ? TopRingThickness : SideRingThickness)) / 2;
        _fill = new SolidColorBrush(accent);

        _arc = new Microsoft.UI.Xaml.Shapes.Path
        {
            Stroke = _fill,
            StrokeThickness = compact ? TopRingThickness : SideRingThickness,
            StrokeStartLineCap = PenLineCap.Round,
            StrokeEndLineCap = PenLineCap.Round,
        };

        _value = new TextBlock
        {
            FontSize = compact ? 10 : 11,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Foreground = _ink,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        _label = new TextBlock
        {
            FontSize = 9,
            Foreground = _quiet,
            HorizontalAlignment = HorizontalAlignment.Center,
        };

        _label.Text = label;

        var ring = new Grid
        {
            Width = _ringSize,
            Height = _ringSize,
            HorizontalAlignment = HorizontalAlignment.Center,
        };

        ring.Children.Add(new Ellipse
        {
            Width = _ringSize,
            Height = _ringSize,
            Stroke = _track,
            StrokeThickness = compact ? TopRingThickness : SideRingThickness,
            Fill = null,
        });
        ring.Children.Add(_arc);
        ring.Children.Add(_value);

        var stack = new StackPanel
        {
            Spacing = 2,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        stack.Children.Add(ring);
        stack.Children.Add(_label);

        Root = new Grid
        {
            Width = compact ? RailGeometry.TopWidgetWidthDips : RailGeometry.CollapsedWidthDips,
            Height = compact ? RailGeometry.TopHeightDips : RailGeometry.WidgetHeightDips,
            Background = new SolidColorBrush(Colors.Transparent),
            Children = { stack },
        };

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(Root, accessibleName);
    }

    /// <summary>The element to put on the rail.</summary>
    public FrameworkElement Root { get; }

    /// <summary>Paints the gauge in the colours of the theme now in force.</summary>
    /// <param name="ink">The three colours the gauge draws with.</param>
    public void ApplyTheme(Ink ink)
    {
        _track.Color = ink.Track;
        _ink.Color = ink.Text;
        _quiet.Color = ink.Quiet;
    }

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
            _fill.Color = _accent;
            return;
        }

        var clamped = Math.Clamp(value, 0, 100);

        _value.Text = ((int)Math.Round(clamped, MidpointRounding.AwayFromZero))
            .ToString(CultureInfo.InvariantCulture);
        _arc.Data = Arc(clamped);

        // Colour says the same thing as the number, one glance sooner. It never carries a
        // meaning on its own: the figure and the accessible name are always there.
        _fill.Color = clamped >= 92
            ? AlertBrush.Color
            : clamped >= 80
                ? AmberBrush.Color
                : _accent;
    }

    /// <summary>Draws an arc from twelve o'clock, clockwise, for a share of a full turn.</summary>
    /// <param name="percent">The share, already clamped.</param>
    /// <returns>The geometry.</returns>
    private PathGeometry Arc(double percent)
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
            Size = new Size(_radius, _radius),
            SweepDirection = SweepDirection.Clockwise,
            IsLargeArc = sweep > 180,
        });

        var geometry = new PathGeometry();
        geometry.Figures.Add(figure);

        return geometry;
    }

    private Point PointAt(double degrees)
    {
        var radians = degrees * Math.PI / 180;

        return new Point(
            (_ringSize / 2) + (_radius * Math.Cos(radians)),
            (_ringSize / 2) + (_radius * Math.Sin(radians)));
    }
}
