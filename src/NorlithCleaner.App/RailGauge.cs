using System.Globalization;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using NorlithCleaner.Core.Monitoring;
using Windows.Foundation;
using XamlPath = Microsoft.UI.Xaml.Shapes.Path;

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
/// The arc is not one colour. It is built from short segments, each coloured for the reading
/// that segment stands for, so a ring runs from green through amber to red as the figure rises
/// and the colour alone says whether the number is comfortable or urgent. The figure and the
/// accessible name stay, so colour is never the only carrier of the reading. Battery rings run
/// the other way: a nearly empty battery is the urgent one.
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
    /// <summary>How big one gauge is drawn and how large its two lines of text are.</summary>
    /// <param name="RingSize">Diameter of the ring, in DIPs.</param>
    /// <param name="RingThickness">Thickness of the ring's stroke, in DIPs.</param>
    /// <param name="SlotWidth">Width the gauge takes on the strip, in DIPs.</param>
    /// <param name="SlotHeight">Height the gauge takes on the strip, in DIPs.</param>
    /// <param name="ValueFontSize">Size of the reading inside the ring, in DIPs.</param>
    /// <param name="LabelFontSize">Size of the name under the ring, in DIPs.</param>
    internal readonly record struct Metrics(
        double RingSize,
        double RingThickness,
        double SlotWidth,
        double SlotHeight,
        double ValueFontSize,
        double LabelFontSize);

    /// <summary>The gauges a top rail draws: shorter, because the bar has one row of height.</summary>
    internal static Metrics TopMetrics { get; } = new(30, 3, RailGeometry.TopWidgetWidthDips, RailGeometry.TopHeightDips, 11, 10);

    /// <summary>The gauges the old wide side strip drew.</summary>
    internal static Metrics WideSideMetrics { get; } = new(
        40,
        4,
        RailGeometry.CollapsedWidthDips,
        RailGeometry.WidgetHeightDips,
        12,
        10);

    /// <summary>The gauges for a side strip at a density and text scale.</summary>
    /// <param name="density">How much room one reading takes.</param>
    /// <param name="zoom">The text scale, which grows the ring and slot but not the font size.</param>
    /// <returns>The measurements for that size.</returns>
    /// <remarks>
    /// The platform scales text on its own. The ring and the slot have to grow with it so the
    /// reading stays inside them; the font size stays its base value, or the platform would
    /// scale it a second time.
    /// </remarks>
    internal static Metrics ForDensity(RailDensity density, double zoom = 1)
    {
        var factor = double.IsFinite(zoom) ? Math.Clamp(zoom, 1d, 3d) : 1d;
        var baseMetrics = density switch
        {
            RailDensity.Comfortable => new Metrics(
                32,
                4,
                RailGeometry.ComfortableStripWidthDips,
                RailGeometry.ComfortableRowPitchDips,
                12,
                10),
            RailDensity.Large => new Metrics(
                36,
                4,
                RailGeometry.LargeStripWidthDips,
                RailGeometry.LargeRowPitchDips,
                13,
                10),
            _ => new Metrics(
                28,
                3.5,
                RailGeometry.CompactStripWidthDips,
                RailGeometry.CompactRowPitchDips,
                11,
                9),
        };

        return baseMetrics with
        {
            RingSize = baseMetrics.RingSize * factor,
            RingThickness = baseMetrics.RingThickness * factor,
            SlotWidth = baseMetrics.SlotWidth * factor,
            SlotHeight = baseMetrics.SlotHeight * factor,
        };
    }

    /// <summary>How many pieces the arc is cut into for its colour ramp.</summary>
    /// <remarks>
    /// Each piece covers a fixed share of the whole circle, not of the reading, so a ring at
    /// 20% is drawn in the green end of the ramp and a ring at 100% has run the whole way to
    /// red. A ramp that restarted at the tip would call a light load urgent.
    /// </remarks>
    private const int Segments = 24;

    private static readonly Windows.UI.Color Good = Windows.UI.Color.FromArgb(0xFF, 0x5F, 0xD3, 0x9A);
    private static readonly Windows.UI.Color Warning = Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xC2, 0x4D);
    private static readonly Windows.UI.Color Urgent = Windows.UI.Color.FromArgb(0xFF, 0xFF, 0x6B, 0x5E);

    /// <summary>The colours the rail draws in, which follow the app's theme.</summary>
    /// <param name="Track">The unfilled part of every ring.</param>
    /// <param name="Text">The reading inside the ring.</param>
    /// <param name="Quiet">The name under the ring.</param>
    public readonly record struct Ink(Windows.UI.Color Track, Windows.UI.Color Text, Windows.UI.Color Quiet);

    private readonly SolidColorBrush _track = new();
    private readonly SolidColorBrush _ink = new();
    private readonly SolidColorBrush _quiet = new();
    private readonly SolidColorBrush _accent = new();
    private readonly Ellipse _accentMark;

    /// <summary>Side of the square that carries a reading's own colour, in DIPs.</summary>
    private const double AccentMarkSize = 5;

    /// <summary>How far the colour mark sits from the slot's corner, in DIPs.</summary>
    private const double AccentMarkInset = 2;

    private readonly double _ringSize;
    private readonly double _radius;
    private readonly double _thickness;
    private readonly bool _invert;
    private readonly Segment[] _segments;

    private readonly TextBlock _value;
    private readonly TextBlock _label;

    /// <summary>Creates a gauge.</summary>
    /// <param name="label">The short name under the ring.</param>
    /// <param name="accessibleName">What a screen reader should say for the ring.</param>
    /// <param name="compact">Whether the gauge is for a top rail, where height is scarce.</param>
    /// <param name="invert">
    /// Whether a low reading is the urgent one, as it is for a battery.
    /// </param>
    public RailGauge(
        string label,
        string accessibleName,
        bool compact,
        bool invert = false)
        : this(label, accessibleName, compact ? TopMetrics : WideSideMetrics, invert)
    {
    }

    /// <summary>Creates a gauge at a given size.</summary>
    /// <param name="label">The short name under the ring.</param>
    /// <param name="accessibleName">What a screen reader should say for the ring.</param>
    /// <param name="metrics">How big the ring, its slot and its text are.</param>
    /// <param name="invert">
    /// Whether a low reading is the urgent one, as it is for a battery.
    /// </param>
    public RailGauge(
        string label,
        string accessibleName,
        Metrics metrics,
        bool invert = false)
    {
        _invert = invert;
        _ringSize = metrics.RingSize;
        _thickness = metrics.RingThickness;
        _radius = (_ringSize - _thickness) / 2;
        _segments = new Segment[Segments];

        _value = new TextBlock
        {
            FontSize = metrics.ValueFontSize,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Foreground = _ink,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        _label = new TextBlock
        {
            FontSize = metrics.LabelFontSize,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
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
            StrokeThickness = _thickness,
            Fill = null,
        });

        for (var index = 0; index < Segments; index++)
        {
            var share = (double)index / Segments;
            var brush = new SolidColorBrush(Ramp(share + (0.5 / Segments)));

            var path = new XamlPath
            {
                Stroke = brush,
                StrokeThickness = _thickness,
                StrokeStartLineCap = PenLineCap.Round,
                StrokeEndLineCap = PenLineCap.Round,
                Data = null,
            };

            _segments[index] = new Segment(share, 1.0 / Segments, path);
            ring.Children.Add(path);
        }

        ring.Children.Add(_value);

        var stack = new StackPanel
        {
            Spacing = 2,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        stack.Children.Add(ring);
        stack.Children.Add(_label);

        // The reading's own colour, when it has one, is a small mark in the corner of the
        // slot. It sits inside the corner the ring leaves free, so a ring and its name are
        // the same size and in the same place whether a palette is in force or not, and a
        // rail that is scrolled cannot shift because a colour arrived.
        var accentMark = new Ellipse
        {
            Width = AccentMarkSize,
            Height = AccentMarkSize,
            Fill = _accent,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(AccentMarkInset),
            Visibility = Visibility.Collapsed,
            IsHitTestVisible = false,
        };

        Root = new Grid
        {
            Width = metrics.SlotWidth,
            Height = metrics.SlotHeight,
            Background = new SolidColorBrush(Colors.Transparent),
            Children = { stack, accentMark },
        };

        _accentMark = accentMark;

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

    /// <summary>Shows the colour this reading is painted in, or hides the mark.</summary>
    /// <param name="color">
    /// The resolved colour, or null when the theme's own colours are the answer.
    /// </param>
    /// <remarks>
    /// The ring keeps its utilisation gradient and the value keeps the theme's ink: colour
    /// identifies a reading, and a reading that is urgent has to look urgent in every palette.
    /// </remarks>
    public void ShowAccent(Windows.UI.Color? color)
    {
        if (color is { } value)
        {
            _accent.Color = value;
            _accentMark.Visibility = Visibility.Visible;
        }
        else
        {
            _accentMark.Visibility = Visibility.Collapsed;
        }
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

            foreach (var segment in _segments)
            {
                segment.Path.Data = null;
            }

            return;
        }

        var clamped = Math.Clamp(value, 0, 100);
        var filled = clamped / 100;

        _value.Text = ((int)Math.Round(clamped, MidpointRounding.AwayFromZero))
            .ToString(CultureInfo.InvariantCulture);

        foreach (var segment in _segments)
        {
            segment.Path.Data = segment.Start >= filled
                ? null
                : Arc(segment.Start, Math.Min(segment.Start + segment.Length, filled));
        }
    }

    /// <summary>Draws one piece of the ring between two shares of a full turn.</summary>
    /// <param name="from">Start of the piece, from zero to one.</param>
    /// <param name="to">End of the piece, from zero to one.</param>
    /// <returns>The geometry.</returns>
    private PathGeometry Arc(double from, double to)
    {
        var start = PointAt(-90 + (from * 360));

        var figure = new PathFigure
        {
            StartPoint = start,
            IsClosed = false,
        };

        figure.Segments.Add(new ArcSegment
        {
            Point = PointAt(-90 + (to * 360)),
            Size = new Size(_radius, _radius),
            SweepDirection = SweepDirection.Clockwise,
            IsLargeArc = (to - from) > 0.5,
        });

        var geometry = new PathGeometry();
        geometry.Figures.Add(figure);

        return geometry;
    }

    /// <summary>The colour for a share of the ring, on the green-to-red ramp.</summary>
    /// <param name="share">How far round the ring the piece sits, from zero to one.</param>
    /// <returns>The colour, reversed for a battery.</returns>
    private Windows.UI.Color Ramp(double share)
    {
        var t = Math.Clamp(_invert ? 1 - share : share, 0, 1);

        return t <= 0.5
            ? Blend(Good, Warning, t * 2)
            : Blend(Warning, Urgent, (t - 0.5) * 2);
    }

    private static Windows.UI.Color Blend(Windows.UI.Color from, Windows.UI.Color to, double amount)
    {
        var t = Math.Clamp(amount, 0, 1);

        return Windows.UI.Color.FromArgb(
            0xFF,
            (byte)Math.Round(from.R + ((to.R - from.R) * t)),
            (byte)Math.Round(from.G + ((to.G - from.G) * t)),
            (byte)Math.Round(from.B + ((to.B - from.B) * t)));
    }

    private Point PointAt(double degrees)
    {
        var radians = degrees * Math.PI / 180;

        return new Point(
            (_ringSize / 2) + (_radius * Math.Cos(radians)),
            (_ringSize / 2) + (_radius * Math.Sin(radians)));
    }

    /// <summary>One piece of the ring, with the brush that colours it.</summary>
    /// <param name="Start">Where the piece starts, as a share of a full turn.</param>
    /// <param name="Length">How much of the turn the piece covers.</param>
    /// <param name="Path">The element that draws it.</param>
    private readonly record struct Segment(double Start, double Length, XamlPath Path);
}
