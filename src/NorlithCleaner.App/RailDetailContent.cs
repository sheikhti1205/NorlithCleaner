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
    /// <summary>How wide the plot is drawn before it is fitted to the panel, in DIPs.</summary>
    public const double PlotWidthDips = 210;

    /// <summary>How tall the plot is drawn before text scaling grows it, in DIPs.</summary>
    public const double PlotHeightDips = 96;

    private const double AxisWidthDips = 34;
    private const double MarkDiameterDips = 4;
    private const double MinimumPlotWidthDips = 40;
    private const int AxisSteps = 4;

    private static readonly string[] AxisLabels = ["100%", "75%", "50%", "25%", "0%"];

    private readonly Canvas _plot = new();
    private readonly Grid _axis = new();
    private readonly Grid _times = new();
    private readonly SolidColorBrush _lineBrush = new();
    private readonly SolidColorBrush _gridBrush = new();
    private readonly List<Line> _gridLines = [];
    private readonly List<Polyline> _lines = [];
    private readonly List<Ellipse> _marks = [];
    private double _plotWidth = PlotWidthDips;
    private double _plotHeight = PlotHeightDips;
    private IReadOnlyList<RailHistoryPoint>? _series;
    private DateTimeOffset _from;
    private DateTimeOffset _to;

    /// <summary>Creates the plot with its axis and grid in place.</summary>
    internal RailChartView()
    {
        Root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Root.ColumnSpacing = 6;
        Root.RowSpacing = 2;

        for (var step = 0; step < AxisLabels.Length; step++)
        {
            _axis.RowDefinitions.Add(
                new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

            var label = new TextBlock
            {
                Text = AxisLabels[step],
                FontSize = 10,
                Opacity = 0.7,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
            };

            Grid.SetRow(label, step);
            _axis.Children.Add(label);
        }

        Grid.SetColumn(_axis, 0);
        Root.Children.Add(_axis);

        BuildGrid();

        Grid.SetColumn(_plot, 1);
        Root.Children.Add(_plot);

        _times.Children.Add(new TextBlock
        {
            Text = "60 s ago",
            FontSize = 10,
            Opacity = 0.7,
            HorizontalAlignment = HorizontalAlignment.Left,
        });

        _times.Children.Add(new TextBlock
        {
            Text = "now",
            FontSize = 10,
            Opacity = 0.7,
            HorizontalAlignment = HorizontalAlignment.Right,
        });

        Grid.SetRow(_times, 1);
        Grid.SetColumn(_times, 1);
        Root.Children.Add(_times);

        SetSize(PlotWidthDips + AxisWidthDips + Root.ColumnSpacing);
    }

    /// <summary>The plot and its axis, as one element.</summary>
    internal Grid Root { get; } = new();

    /// <summary>Fits the plot, axis and labels inside the width the panel actually has.</summary>
    /// <param name="widthDips">The content width available to the chart, in DIPs.</param>
    internal void SetSize(double widthDips)
    {
        var width = double.IsFinite(widthDips) && widthDips > 0
            ? widthDips
            : PlotWidthDips + AxisWidthDips + Root.ColumnSpacing;

        // The axis is measured unconstrained so a larger text scale widens the label column
        // and heightens the plot instead of clipping the labels.
        _axis.Width = double.NaN;
        _axis.Height = double.NaN;
        _axis.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));

        var axisWidth = Math.Max(AxisWidthDips, Math.Ceiling(_axis.DesiredSize.Width));
        var height = Math.Max(PlotHeightDips, Math.Ceiling(_axis.DesiredSize.Height));
        var plotWidth = Math.Max(
            MinimumPlotWidthDips,
            Math.Floor(width - axisWidth - Root.ColumnSpacing));

        _axis.Width = axisWidth;
        _axis.Height = height;
        _plotWidth = plotWidth;
        _plotHeight = height;
        _plot.Width = plotWidth;
        _plot.Height = height;
        Root.Width = width;

        for (var step = 0; step < _gridLines.Count; step++)
        {
            var fraction = RailChartLayout.Inset
                + ((double)step / AxisSteps * (1 - (2 * RailChartLayout.Inset)));
            var y = fraction * _plotHeight;
            var line = _gridLines[step];
            line.X1 = 0;
            line.Y1 = y;
            line.X2 = _plotWidth;
            line.Y2 = y;
        }

        Draw();
    }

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

        _series = series;
        _from = from;
        _to = to;
        _lineBrush.Color = colour;
        _gridBrush.Color = Windows.UI.Color.FromArgb(0x38, ink.R, ink.G, ink.B);

        Draw();
    }

    private void Draw()
    {
        if (_series is not { } series)
        {
            return;
        }

        var runs = RailChartLayout.Runs(series, _from, _to);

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
                Canvas.SetLeft(mark, (points[0].X * _plotWidth) - (MarkDiameterDips / 2));
                Canvas.SetTop(mark, (points[0].Y * _plotHeight) - (MarkDiameterDips / 2));
                continue;
            }

            mark.Visibility = Visibility.Collapsed;
            line.Visibility = Visibility.Visible;
            line.Points.Clear();

            foreach (var point in points)
            {
                line.Points.Add(new Point(point.X * _plotWidth, point.Y * _plotHeight));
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

            _gridLines.Add(grid);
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
        TextWrapping = TextWrapping.Wrap,
    };

    private readonly RailChartView _chart = new();

    private readonly StackPanel _rows = new() { Spacing = 4 };
    private readonly List<(TextBlock Label, TextBlock Value)> _rowText = [];

    private readonly TextBlock _tilesHeading = new()
    {
        FontSize = 12,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        Opacity = 0.85,
        TextWrapping = TextWrapping.Wrap,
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
    private int _tileColumns = TileColumns;
    private double _zoom = 1;

    /// <summary>Creates the panel's elements once, empty.</summary>
    internal RailDetailView()
    {
        SetTileColumns(TileColumns);

        Body.Width = (TileColumns * TileMinimumWidthDips) + ((TileColumns - 1) * TileSpacingDips);
        _chart.SetSize(Body.Width);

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

    /// <summary>The tile grid's column count for the width it is drawn at.</summary>
    internal int TileColumnCount => _tileColumns;

    /// <summary>The tile grid's row count for the shown tiles.</summary>
    internal int TileRowCount => ShownTiles == 0 ? 0 : (ShownTiles + _tileColumns - 1) / _tileColumns;

    /// <summary>The last shown tile, for checking that it can be scrolled to.</summary>
    internal FrameworkElement? LastVisibleTile =>
        ShownTiles > 0 && ShownTiles <= _tileViews.Count ? _tileViews[ShownTiles - 1].Tile : null;

    /// <summary>Sets the width the detail content is laid out at, and reflows the tile grid.</summary>
    /// <param name="widthDips">The content width inside the panel padding, in DIPs.</param>
    /// <param name="zoom">
    /// The text scale, so tiles keep enough width for the larger text they carry.
    /// </param>
    internal void SetContentWidth(double widthDips, double zoom = 1)
    {
        if (!(widthDips > 0) || !double.IsFinite(widthDips))
        {
            return;
        }

        _zoom = double.IsFinite(zoom) ? Math.Clamp(zoom, 1d, 3d) : 1d;
        Body.Width = widthDips;
        _chart.SetSize(widthDips);

        var minimumTileWidth = TileMinimumWidthDips * _zoom;
        var columns = Math.Max(
            1,
            (int)Math.Floor((widthDips + TileSpacingDips) / (minimumTileWidth + TileSpacingDips)));

        foreach (var view in _tileViews)
        {
            view.Tile.MinWidth = minimumTileWidth;
        }

        if (columns == _tileColumns)
        {
            ArrangeTiles();
            return;
        }

        _tileColumns = columns;
        ArrangeTiles();
    }

    /// <summary>Measures the laid-out content for the self-check.</summary>
    /// <returns>The content width and the rightmost edge any child reached.</returns>
    internal DetailBoundsReport CheckContentBounds()
    {
        Body.UpdateLayout();
        var maxRight = 0d;
        var contentWidth = Body.ActualWidth;
        var contentHeight = Body.ActualHeight;

        foreach (var child in Body.Children)
        {
            if (child is FrameworkElement element)
            {
                var origin = element.TransformToVisual(Body).TransformPoint(new Point(0, 0));
                maxRight = Math.Max(maxRight, origin.X + element.ActualWidth);
            }
        }

        return new DetailBoundsReport(
            contentWidth,
            contentHeight,
            maxRight,
            _chart.Root.ActualWidth,
            _chart.Root.ActualHeight,
            _tiles.ActualWidth,
            _tileColumns);
    }

    /// <summary>Measures the laid-out tiles for the self-check.</summary>
    /// <returns>Where every tile actually landed and whether any of them is clipped.</returns>
    internal TileLayoutReport CheckTileLayout()
    {
        Body.UpdateLayout();
        _tiles.UpdateLayout();

        var width = _tiles.ActualWidth;
        var height = _tiles.ActualHeight;
        var rects = new List<Rect>(ShownTiles);

        for (var index = 0; index < ShownTiles && index < _tileViews.Count; index++)
        {
            var tile = _tileViews[index].Tile;
            var origin = tile.TransformToVisual(_tiles).TransformPoint(new Point(0, 0));
            rects.Add(new Rect(origin.X, origin.Y, tile.ActualWidth, tile.ActualHeight));
        }

        var laidOut = 0;
        var clipped = 0;
        var overlaps = 0;

        foreach (var rect in rects)
        {
            if (rect.Width > 0 && rect.Height > 0)
            {
                laidOut++;
            }

            if (rect.X < -0.5 || rect.Y < -0.5 || rect.X + rect.Width > width + 1 || rect.Y + rect.Height > height + 1)
            {
                clipped++;
            }
        }

        for (var first = 0; first < rects.Count; first++)
        {
            for (var second = first + 1; second < rects.Count; second++)
            {
                var left = rects[first];
                var right = rects[second];

                if (left.X < right.X + right.Width - 0.5
                    && right.X < left.X + left.Width - 0.5
                    && left.Y < right.Y + right.Height - 0.5
                    && right.Y < left.Y + left.Height - 0.5)
                {
                    overlaps++;
                }
            }
        }

        var lastBottom = 0d;
        var lastTop = 0d;

        if (LastVisibleTile is { } last)
        {
            var tileOrigin = last.TransformToVisual(_tiles).TransformPoint(new Point(0, 0));
            var gridOrigin = _tiles.TransformToVisual(Body).TransformPoint(new Point(0, 0));
            lastTop = tileOrigin.Y + gridOrigin.Y;
            lastBottom = lastTop + last.ActualHeight;
        }

        return new TileLayoutReport(
            ShownTiles,
            TileRowCount,
            _tileColumns,
            laidOut,
            clipped,
            overlaps,
            width,
            height,
            lastTop,
            lastBottom);
    }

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

        ArrangeTiles();
    }

    private void SetTileColumns(int columns)
    {
        var wanted = Math.Max(1, columns);

        while (_tiles.ColumnDefinitions.Count < wanted)
        {
            _tiles.ColumnDefinitions.Add(
                new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }

        while (_tiles.ColumnDefinitions.Count > wanted)
        {
            _tiles.ColumnDefinitions.RemoveAt(_tiles.ColumnDefinitions.Count - 1);
        }
    }

    private void ArrangeTiles()
    {
        SetTileColumns(_tileColumns);

        var rows = TileRowCount;

        while (_tiles.RowDefinitions.Count < rows)
        {
            _tiles.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        }

        while (_tiles.RowDefinitions.Count > rows)
        {
            _tiles.RowDefinitions.RemoveAt(_tiles.RowDefinitions.Count - 1);
        }

        for (var index = 0; index < ShownTiles && index < _tileViews.Count; index++)
        {
            var tile = _tileViews[index].Tile;
            Grid.SetRow(tile, index / _tileColumns);
            Grid.SetColumn(tile, index % _tileColumns);
        }
    }

    private void BuildTile(int index)
    {
        var label = new TextBlock
        {
            FontSize = 11,
            Opacity = 0.75,
            TextWrapping = TextWrapping.Wrap,
        };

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
            TextWrapping = TextWrapping.Wrap,
            Visibility = Visibility.Collapsed,
        };

        var stack = new StackPanel { Spacing = 1 };

        stack.Children.Add(label);
        stack.Children.Add(value);
        stack.Children.Add(kind);

        var tile = new Border
        {
            MinWidth = TileMinimumWidthDips * _zoom,
            Padding = new Thickness(6, 3, 6, 3),
            CornerRadius = new CornerRadius(4),
            BorderThickness = new Thickness(0),
            Child = stack,
            Background = new SolidColorBrush(Windows.UI.Color.FromArgb(0x18, 0x80, 0x80, 0x80)),
        };

        _tiles.Children.Add(tile);
        _tileViews.Add((tile, label, value, kind));
    }
}

/// <summary>The measured tile grid, reported to the self-check.</summary>
/// <param name="Count">How many tiles the view was asked to show.</param>
/// <param name="Rows">How many rows the grid was given.</param>
/// <param name="Columns">How many columns the grid was given.</param>
/// <param name="LaidOut">How many tiles actually received a non-zero layout rectangle.</param>
/// <param name="Clipped">How many tile rectangles fall outside the grid.</param>
/// <param name="Overlaps">How many pairs of tile rectangles overlap.</param>
/// <param name="Width">The grid's laid-out width, in DIPs.</param>
/// <param name="Height">The grid's laid-out height, in DIPs.</param>
/// <param name="LastTop">The last shown tile's top edge relative to the panel body.</param>
/// <param name="LastBottom">The last shown tile's bottom edge relative to the panel body.</param>
internal readonly record struct TileLayoutReport(
    int Count,
    int Rows,
    int Columns,
    int LaidOut,
    int Clipped,
    int Overlaps,
    double Width,
    double Height,
    double LastTop,
    double LastBottom);

/// <summary>The measured detail content bounds, reported to the self-check.</summary>
/// <param name="Width">The content panel's laid-out width, in DIPs.</param>
/// <param name="Height">The content panel's laid-out height, in DIPs.</param>
/// <param name="MaxRight">The rightmost edge reached by any direct child, in DIPs.</param>
/// <param name="ChartWidth">The chart's laid-out width, in DIPs.</param>
/// <param name="ChartHeight">The chart's laid-out height, in DIPs.</param>
/// <param name="TileWidth">The tile grid's laid-out width, in DIPs.</param>
/// <param name="TileColumns">The tile grid's column count.</param>
internal readonly record struct DetailBoundsReport(
    double Width,
    double Height,
    double MaxRight,
    double ChartWidth,
    double ChartHeight,
    double TileWidth,
    int TileColumns);
