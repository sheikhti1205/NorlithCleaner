using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using NorlithCleaner.Core.Monitoring;
using Windows.Foundation;

namespace NorlithCleaner;

/// <summary>
/// The 0-100% plot of one reading's last minute, drawn with the platform's own shapes.
/// </summary>
/// <remarks>
/// <para>
/// The plot is a canvas of grid lines and one line per unbroken run of readings. Both are
/// created once and then have their points replaced, so a new reading moves a line rather
/// than taking the drawing apart under the panel that is showing it. Nothing is animated:
/// a chart that has no reading to draw keeps its axis and its caption and shows no line.
/// </para>
/// <para>
/// A run of one reading is drawn as a mark at that point rather than as a line, because a
/// line needs two ends and stretching one point across the plot would claim readings that
/// were never taken.
/// </para>
/// </remarks>
internal sealed class RailChartView
{
    /// <summary>How wide the plot is drawn, in DIPs.</summary>
    public const double PlotWidthDips = 210;

    /// <summary>How tall the plot is drawn, in DIPs.</summary>
    public const double PlotHeightDips = 96;

    private const double AxisWidthDips = 34;
    private const double MarkDiameterDips = 4;
    private const int AxisSteps = 4;

    private static readonly string[] AxisLabels = ["100%", "75%", "50%", "25%", "0%"];

    private readonly Canvas _plot = new() { Width = PlotWidthDips, Height = PlotHeightDips };
    private readonly SolidColorBrush _lineBrush = new();
    private readonly SolidColorBrush _gridBrush = new();
    private readonly List<Polyline> _lines = [];
    private readonly List<Ellipse> _marks = [];

    /// <summary>Creates the plot with its axis and grid in place.</summary>
    internal RailChartView()
    {
        Root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Root.ColumnSpacing = 6;
        Root.RowSpacing = 2;

        var axis = new Grid { Width = AxisWidthDips, Height = PlotHeightDips };

        for (var step = 0; step < AxisLabels.Length; step++)
        {
            axis.RowDefinitions.Add(
                new RowDefinition { Height = new GridLength(PlotHeightDips / AxisLabels.Length) });

            var label = new TextBlock
            {
                Text = AxisLabels[step],
                FontSize = 10,
                Opacity = 0.7,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
            };

            Grid.SetRow(label, step);
            axis.Children.Add(label);
        }

        Grid.SetColumn(axis, 0);
        Root.Children.Add(axis);

        BuildGrid();

        Grid.SetColumn(_plot, 1);
        Root.Children.Add(_plot);

        var times = new Grid();

        times.Children.Add(new TextBlock
        {
            Text = "60 s ago",
            FontSize = 10,
            Opacity = 0.7,
            HorizontalAlignment = HorizontalAlignment.Left,
        });

        times.Children.Add(new TextBlock
        {
            Text = "now",
            FontSize = 10,
            Opacity = 0.7,
            HorizontalAlignment = HorizontalAlignment.Right,
        });

        Grid.SetRow(times, 1);
        Grid.SetColumn(times, 1);
        Root.Children.Add(times);
    }

    /// <summary>The plot and its axis, as one element.</summary>
    internal Grid Root { get; } = new();

    /// <summary>Draws the readings retained in the window the chart is given.</summary>
    /// <param name="series">The points the history returned, oldest first.</param>
    /// <param name="from">The instant at the plot's left edge.</param>
    /// <param name="to">The instant at the plot's right edge.</param>
    /// <param name="colour">The colour the reading's line takes on this surface.</param>
    /// <param name="ink">The theme's own text colour, which the grid is drawn from.</param>
    internal void Update(
        IReadOnlyList<RailHistoryPoint> series,
        DateTimeOffset from,
        DateTimeOffset to,
        Windows.UI.Color colour,
        Windows.UI.Color ink)
    {
        ArgumentNullException.ThrowIfNull(series);

        _lineBrush.Color = colour;
        _gridBrush.Color = Windows.UI.Color.FromArgb(0x38, ink.R, ink.G, ink.B);

        var runs = RailChartLayout.Runs(series, from, to);

        EnsureElements(runs.Count);

        for (var index = 0; index < _lines.Count; index++)
        {
            var line = _lines[index];
            var mark = _marks[index];

            if (index >= runs.Count)
            {
                line.Visibility = Visibility.Collapsed;
                mark.Visibility = Visibility.Collapsed;
                continue;
            }

            var points = runs[index].Points;

            if (points.Count < 2)
            {
                // A single reading has no second end to join, so it is shown as itself.
                line.Visibility = Visibility.Collapsed;
                mark.Visibility = Visibility.Visible;
                Canvas.SetLeft(mark, (points[0].X * PlotWidthDips) - (MarkDiameterDips / 2));
                Canvas.SetTop(mark, (points[0].Y * PlotHeightDips) - (MarkDiameterDips / 2));
                continue;
            }

            mark.Visibility = Visibility.Collapsed;
            line.Visibility = Visibility.Visible;
            line.Points.Clear();

            foreach (var point in points)
            {
                line.Points.Add(new Point(point.X * PlotWidthDips, point.Y * PlotHeightDips));
            }
        }
    }

    private void BuildGrid()
    {
        for (var step = 0; step <= AxisSteps; step++)
        {
            // The grid lines and the axis labels share one inset, so the 100% label sits on
            // the 100% line and a reading drawn at 100% meets both.
            var fraction = RailChartLayout.Inset
                + ((double)step / AxisSteps * (1 - (2 * RailChartLayout.Inset)));
            var y = fraction * PlotHeightDips;

            var grid = new Line
            {
                X1 = 0,
                Y1 = y,
                X2 = PlotWidthDips,
                Y2 = y,
                Stroke = _gridBrush,
                StrokeThickness = 1,
            };

            _plot.Children.Add(grid);
        }
    }

    private void EnsureElements(int count)
    {
        while (_lines.Count < count)
        {
            var line = new Polyline
            {
                Stroke = _lineBrush,
                StrokeThickness = 2,
                StrokeLineJoin = PenLineJoin.Round,
                Visibility = Visibility.Collapsed,
            };

            var mark = new Ellipse
            {
                Width = MarkDiameterDips,
                Height = MarkDiameterDips,
                Fill = _lineBrush,
                Visibility = Visibility.Collapsed,
            };

            _plot.Children.Add(line);
            _plot.Children.Add(mark);
            _lines.Add(line);
            _marks.Add(mark);
        }
    }
}

/// <summary>
/// The larger panel for one reading: its figure, its last minute, its rows and - for the
/// processor - one tile per logical processor.
/// </summary>
/// <remarks>
/// <para>
/// The elements are created with the view and only their text is replaced as readings
/// arrive. A panel that was rebuilt from each sample would take its Close button out from
/// under the pointer, and a tile would lose the place that shows which processor it is.
/// </para>
/// <para>
/// Nothing here decides what a reading means. The rows, the tiles and the sentences come
/// from <see cref="RailDetailText"/>; this class places them.
/// </para>
/// </remarks>
internal sealed class RailDetailView
{
    private const int TileColumns = 4;
    private const double TileMinimumWidthDips = 60;
    private const double TileSpacingDips = 4;

    private readonly TextBlock _headline = new()
    {
        FontSize = 28,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        TextTrimming = TextTrimming.CharacterEllipsis,
    };

    private readonly TextBlock _status = new()
    {
        FontSize = 12,
        Opacity = 0.85,
        TextWrapping = TextWrapping.Wrap,
        Visibility = Visibility.Collapsed,
    };

    private readonly TextBlock _chartCaption = new()
    {
        Text = "Last 60 seconds",
        FontSize = 11,
        Opacity = 0.7,
    };

    private readonly RailChartView _chart = new();

    private readonly StackPanel _rows = new() { Spacing = 4 };
    private readonly List<(TextBlock Label, TextBlock Value)> _rowText = [];

    private readonly TextBlock _tilesHeading = new()
    {
        FontSize = 12,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        Opacity = 0.85,
        Visibility = Visibility.Collapsed,
    };

    private readonly TextBlock _tilesNote = new()
    {
        FontSize = 12,
        Opacity = 0.85,
        TextWrapping = TextWrapping.Wrap,
        Visibility = Visibility.Collapsed,
    };

    private readonly Grid _tiles = new()
    {
        ColumnSpacing = TileSpacingDips,
        RowSpacing = TileSpacingDips,
        Visibility = Visibility.Collapsed,
    };

    private readonly List<(Border Tile, TextBlock Label, TextBlock Value, TextBlock Class)> _tileViews = [];

    /// <summary>Creates the panel's elements once, empty.</summary>
    internal RailDetailView()
    {
        for (var column = 0; column < TileColumns; column++)
        {
            _tiles.ColumnDefinitions.Add(
                new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }

        Body.Children.Add(_headline);
        Body.Children.Add(_status);
        Body.Children.Add(_chartCaption);
        Body.Children.Add(_chart.Root);
        Body.Children.Add(_rows);
        Body.Children.Add(_tilesHeading);
        Body.Children.Add(_tiles);
        Body.Children.Add(_tilesNote);
    }

    /// <summary>The panel's content, which the rail puts inside its scrolling body.</summary>
    internal StackPanel Body { get; } = new() { Spacing = 8 };

    /// <summary>How many supporting rows are shown.</summary>
    internal int ShownRows { get; private set; }

    /// <summary>How many per-processor tiles are shown.</summary>
    internal int ShownTiles { get; private set; }

    /// <summary>Shows one reading's content, replacing whatever the panel held.</summary>
    /// <param name="detail">The rows and sentences for the reading.</param>
    /// <param name="series">The reading's retained history.</param>
    /// <param name="now">The instant the panel is updated for.</param>
    /// <param name="colour">The reading's colour on this surface.</param>
    /// <param name="ink">The theme's own text colour, which the grid is drawn from.</param>
    internal void Show(
        RailDetail detail,
        IReadOnlyList<RailHistoryPoint> series,
        DateTimeOffset now,
        Windows.UI.Color colour,
        Windows.UI.Color ink)
    {
        ArgumentNullException.ThrowIfNull(detail);
        ArgumentNullException.ThrowIfNull(series);

        _headline.Text = detail.Headline;

        var collecting = detail.Status is null && !RailDetailText.HasConnectableReadings(series);
        var status = detail.Status ?? (collecting ? RailDetailText.Collecting : null);

        _status.Text = status ?? string.Empty;
        _status.Visibility = status is null ? Visibility.Collapsed : Visibility.Visible;

        _chart.Update(series, now.AddSeconds(-RailHistory.WindowSeconds), now, colour, ink);

        ShowRows(detail.Rows);
        ShowTiles(detail);
    }

    private void ShowRows(IReadOnlyList<RailDetailRow> rows)
    {
        ShownRows = rows.Count;

        while (_rowText.Count < rows.Count)
        {
            var label = new TextBlock
            {
                FontSize = 12,
                Opacity = 0.8,
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center,
            };

            var value = new TextBlock
            {
                FontSize = 12,
                FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
                TextTrimming = TextTrimming.CharacterEllipsis,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
            };

            var row = new Grid
            {
                ColumnSpacing = 8,
                Visibility = Visibility.Visible,
            };

            row.ColumnDefinitions.Add(
                new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(
                new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            Grid.SetColumn(label, 0);
            Grid.SetColumn(value, 1);
            row.Children.Add(label);
            row.Children.Add(value);
            _rows.Children.Add(row);
            _rowText.Add((label, value));
        }

        for (var index = 0; index < _rowText.Count; index++)
        {
            var (label, value) = _rowText[index];
            var shown = index < rows.Count;

            label.Visibility = shown ? Visibility.Visible : Visibility.Collapsed;
            value.Visibility = shown ? Visibility.Visible : Visibility.Collapsed;

            if (shown)
            {
                label.Text = rows[index].Label;
                value.Text = rows[index].Value;
            }
        }
    }

    private void ShowTiles(RailDetail detail)
    {
        var tiles = detail.Tiles;
        ShownTiles = tiles.Count;

        _tilesHeading.Text = detail.TilesHeading ?? string.Empty;
        _tilesHeading.Visibility = detail.TilesHeading is null
            ? Visibility.Collapsed
            : Visibility.Visible;

        _tilesNote.Text = detail.TilesNote ?? string.Empty;
        _tilesNote.Visibility = detail.TilesNote is null
            ? Visibility.Collapsed
            : Visibility.Visible;

        _tiles.Visibility = tiles.Count == 0 ? Visibility.Collapsed : Visibility.Visible;

        while (_tileViews.Count < tiles.Count)
        {
            BuildTile(_tileViews.Count);
        }

        for (var index = 0; index < _tileViews.Count; index++)
        {
            var (tile, label, value, kind) = _tileViews[index];
            var shown = index < tiles.Count;

            tile.Visibility = shown ? Visibility.Visible : Visibility.Collapsed;

            if (!shown)
            {
                continue;
            }

            label.Text = tiles[index].Label;
            value.Text = tiles[index].Percent is { } percent
                ? MetricFormat.Percent(percent)
                : "\u2014";
            kind.Text = tiles[index].Class ?? string.Empty;
            kind.Visibility = tiles[index].Class is null ? Visibility.Collapsed : Visibility.Visible;
        }
    }

    private void BuildTile(int index)
    {
        var label = new TextBlock { FontSize = 11, Opacity = 0.75 };

        var value = new TextBlock
        {
            FontSize = 13,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };

        var kind = new TextBlock
        {
            FontSize = 10,
            Opacity = 0.7,
            Visibility = Visibility.Collapsed,
        };

        var stack = new StackPanel { Spacing = 1 };

        stack.Children.Add(label);
        stack.Children.Add(value);
        stack.Children.Add(kind);

        var tile = new Border
        {
            MinWidth = TileMinimumWidthDips,
            Padding = new Thickness(6, 3, 6, 3),
            CornerRadius = new CornerRadius(4),
            BorderThickness = new Thickness(0),
            Child = stack,
            Background = new SolidColorBrush(Windows.UI.Color.FromArgb(0x18, 0x80, 0x80, 0x80)),
        };

        Grid.SetRow(tile, index / TileColumns);
        Grid.SetColumn(tile, index % TileColumns);

        _tiles.Children.Add(tile);
        _tileViews.Add((tile, label, value, kind));
    }
}
