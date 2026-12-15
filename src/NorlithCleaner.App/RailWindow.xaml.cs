using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Services;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;
using WinRT.Interop;

namespace NorlithCleaner;

/// <summary>
/// The rail: a thin strip at a screen edge that opens into a monitor.
/// </summary>
/// <remarks>
/// <para>
/// The window is the strip, and only the strip. A gauge's card and the control sheet are
/// windows of their own, each sized to its own content, so there is no rectangle of desktop
/// between two surfaces for this window to cover and no part of it that is drawn but not
/// wanted.
/// </para>
/// <para>
/// It never activates on hover: a pointer passing over the edge of the screen must not take
/// the keyboard from what the user is typing into. A click does activate it, which is what
/// makes Escape and Tab work in the sheet.
/// </para>
/// <para>
/// Every reading is pushed in from outside. Nothing here samples the machine, so the rail
/// window can be closed, rebuilt or moved without ever running two samplers.
/// </para>
/// </remarks>
public sealed partial class RailWindow : Window, IDisposable
{
    private const int GwlStyle = -16;
    private const int GwlExStyle = -20;
    private const long WsExNoActivate = 0x08000000L;
    private const long WsExToolWindow = 0x00000080L;

    /// <summary>Whether the window manager is holding the window back from being drawn.</summary>
    private const uint DwmaCloaked = 14;

    /// <summary>Whether the window manager draws the window's frame dark.</summary>
    private const uint DwmaUseImmersiveDarkMode = 20;

    /// <summary>The colour of the window's border; the value that means none is drawn.</summary>
    private const uint DwmaBorderColor = 34;

    /// <summary>The border colour that asks the window manager for no border at all.</summary>
    private const int DwmwaColorNone = unchecked((int)0xFFFFFFFE);

    /// <summary>
    /// How far the window runs past the screen edge, in DIPs.
    /// </summary>
    /// <remarks>
    /// The window is rounded like any other, and a corner on the screen edge would leave a
    /// notch of desktop showing at the end of the strip. The strip is drawn a little past the
    /// edge instead, so both corners on that edge fall off the screen and the visible corners
    /// are only the ones that should be round. The value is larger than the corner radius, so
    /// the rounding is entirely outside what can be seen.
    /// </remarks>
    private const double EdgeBleedDips = 16;

    private const uint SwpNoSize = 0x0001;
    private const uint SwpNoMove = 0x0002;
    private const uint SwpNoZOrder = 0x0004;
    private const uint SwpNoActivate = 0x0010;
    private const uint SwpFrameChanged = 0x0020;

    private const int WmNcHitTest = 0x0084;
    private const int WmMouseActivate = 0x0021;
    private const int WmSettingChange = 0x001A;
    private const int WmColourisationChanged = 0x0320;
    private const int WmDisplayChange = 0x007E;
    private const int WmDpiChanged = 0x02E0;
    private const int WmPowerBroadcast = 0x0218;
    private const int PbtApmSuspend = 4;
    private const int PbtApmResumeSuspend = 7;
    private const int PbtApmResumeAutomatic = 0x12;
    private const int WmLeftButtonDown = 0x0201;
    private const int WmRightButtonDown = 0x0204;
    private const int WmMiddleButtonDown = 0x0207;
    private const int MaActivate = 1;
    private const int MaNoActivate = 3;
    private const int HtClient = 1;

    private const double CollapsedWidthDips = RailGeometry.CollapsedWidthDips;
    private const double TopHeightDips = RailGeometry.TopHeightDips;
    private const double CardWidthDips = RailGeometry.CardWidthDips;
    private const double CardGapDips = RailGeometry.CardGapDips;
    private const double WidgetHeightDips = RailGeometry.WidgetHeightDips;
    private const double TopWidgetWidthDips = RailGeometry.TopWidgetWidthDips;
    private const double WindowPaddingDips = RailGeometry.WindowPaddingDips;
    private const double SheetWidthDips = RailGeometry.SheetWidthDips;

    /// <summary>How wide a side card is drawn, in DIPs.</summary>
    /// <remarks>
    /// Narrower than the top rail's card because a side card carries one figure and one
    /// detail line. The width is fixed so a reading that grows from <c>9%</c> to <c>100%</c>
    /// does not resize the window under the pointer.
    /// </remarks>
    private const double SideCardWidthDips = 180;
    private const double SideCardPaddingDips = 10;
    private const double SideCardSpacingDips = 4;
    private const double MinimumSideCardHeightDips = 48;
    private const double MinimumSideCardWidthDips = 140;

    /// <summary>How wide the larger reading panel is drawn, in DIPs.</summary>
    private const double SideDetailWidthDips = 300;
    private const double MinimumSideDetailWidthDips = 180;
    private const double MinimumSheetWidthDips = 140;

    /// <summary>The shortest a reading panel is drawn, in DIPs.</summary>
    private const double SideDetailMinimumHeightDips = 150;

    /// <summary>The tallest a reading panel is drawn, in DIPs; the rest of its content scrolls.</summary>
    private const double SideDetailMaximumHeightDips = 360;

    /// <summary>The padding the reading panel's own sections keep, in DIPs.</summary>
    private const double SideDetailPaddingDips = 12;
    private const double StripDips = 6;
    private const double MinimumCardHeightDips = 120;
    private const double MinimumSheetHeightDips = 96;

    /// <summary>How long a scroll has to be still before it counts as settled, in milliseconds.</summary>
    private const int ScrollSettleMs = 150;

    private readonly Action _openSettings;
    private readonly Action _cleanNow;
    private readonly Action _exit;
    private readonly Func<RailEdge, Task> _changeEdge;

    /// <summary>
    /// Saves a dragged position when the placement it was measured against is still current.
    /// </summary>
    /// <remarks>
    /// Arguments are the dragged percent, the committed percent the drag started from, the
    /// edge it was measured on, and a check that no newer placement has superseded it.
    /// </remarks>
    private readonly Func<int, int, RailEdge, Func<bool>, Task<bool>> _changePosition;
    private readonly Action<bool> _setAttentive;
    private readonly Action _sampleNow;
    private readonly Func<long> _captureWatermark;
    private readonly RailInteraction _interaction = new();
    private readonly RailSideState _side = new();
    private readonly RailDock _dock = new();
    private readonly List<(Gauge Key, RailGauge View)> _gauges = [];
    private readonly List<(RailItem Item, RailGauge View)> _sideGauges = [];
    private readonly DispatcherTimer _closeTimer;
    private readonly DispatcherTimer _openTimer;
    private readonly DispatcherTimer _autoHideTimer;
    private readonly DispatcherTimer _sideTimer;
    private readonly StackPanel _strip = new();
    private readonly ScrollView _scroller = new();
    private readonly Grid _handleView = new();
    private readonly Border _handleBar = new();
    private readonly RailBubbleWindow _card;
    private readonly RailBubbleWindow _sheet;
    private readonly RailBubbleWindow _tab;
    private readonly RailBubbleWindow _hideButton;
    private readonly RailBubbleWindow _details;
    private readonly RailDetailView _detailView = new();
    private readonly RailHistory _history = new();
    private readonly Grid _detailsHeader = new() { ColumnSpacing = 8 };
    private readonly TextBlock _detailsTitle = new()
    {
        FontSize = 13,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        VerticalAlignment = VerticalAlignment.Center,
        TextTrimming = TextTrimming.CharacterEllipsis,
    };

    private readonly Button _detailsClose = new()
    {
        Content = "Close",
        FontSize = 12,
        MinHeight = 26,
        MinWidth = 0,
        Padding = new Thickness(10, 0, 10, 0),
        HorizontalAlignment = HorizontalAlignment.Right,
    };

    private readonly Button _sideCardDetails = new()
    {
        Content = "Details",
        FontSize = 12,
        MinHeight = 26,
        MinWidth = 0,
        Padding = new Thickness(10, 0, 10, 0),
        HorizontalAlignment = HorizontalAlignment.Left,
    };
    private readonly SubclassProc _subclass;
    private readonly SolidColorBrush _sideCardMarkBrush = new();
    private readonly Border _sideCardMark = new()
    {
        Width = 6,
        Height = 6,
        CornerRadius = new CornerRadius(3),
        VerticalAlignment = VerticalAlignment.Center,
        Visibility = Visibility.Collapsed,
    };

    private readonly StackPanel _sideCardTitleRow = new()
    {
        Orientation = Orientation.Horizontal,
        Spacing = 6,
    };

    private IReadOnlyList<RailItem> _sideEligible = [];
    private RailSideLayout? _sideLayout;
    private RailSideLayout? _cardLayout;
    private bool _cardPlaced;
    private bool _detailsFallback;
    private bool _sheetFallback;
    private RectInt32 _sideWindow;
    private double _sideWidthDips;
    private double _sideHeightDips;
    private bool _sideHandleState;
    private bool _railWindowShown;
    private bool _sideAttentive;
    private bool _pressNeutral;
    private bool _positionSaving;
    private int _sideStart;
    private int _pagingTarget;
    private bool _userScrolling;
    private double? _snapTarget;
    private long _snapStartedAt;
    private int? _pendingStart;
    private bool _pendingQueued;
    private long _scrollIdleAt;
    private RailItem? _pressItem;
    private double _pressOffset;
    private RailSample? _pendingSideSample;
    private RailSample? _detailOverride;
    private nint _sideForeground;
    private bool _actionsKeyboard;
    private int _cleansStarted;
    private int _updates;
    private int _previewPercent;
    private int _dragStartY;
    private int _pressScreenY;
    private int _placementGeneration;
    private double _textScaleForCheck;
    private RailMonitorArea? _areaForCheck;
    private readonly Dictionary<FrameworkElement, double> _cardTextOriginals = [];
    private readonly Dictionary<FrameworkElement, double> _sheetTextOriginals = [];
    private readonly Dictionary<FrameworkElement, double> _detailsTextOriginals = [];

    private RailSettings _settings;
    private AppTheme _theme = AppTheme.System;
    private RailPalette _palette = RailPalette.Empty;
    private RailMonitorArea _area = new(string.Empty, 0, 0, 1920, 1040, 1);
    private RailLayout _collapsed = new(0, 0, 0, 0, false, 1);
    private RailLayout _expanded = new(0, 0, 0, 0, true, 1);
    private RailSample? _last;
    private nint _handle;
    private string? _cardSignature;

    // The side card keeps its three blocks for as long as it is showing the same reading,
    // so a new sample changes text instead of taking the tree down under the pointer.
    private readonly TextBlock _sideCardTitle = new()
    {
        FontSize = 13,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
    };

    private readonly TextBlock _sideCardHeadline = new()
    {
        FontSize = 20,
        FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
    };

    private readonly TextBlock _sideCardLine = new()
    {
        FontSize = 13,
        Opacity = 0.85,
        TextWrapping = TextWrapping.NoWrap,
        TextTrimming = TextTrimming.CharacterEllipsis,
    };

    private RailItem? _sideCardItem;
    private bool _sideCardBuilt;
    private bool _sideCardLineShown;

    private Button? _chevron;
    private Button? _pagePrevious;
    private Button? _pageNext;
    private TextBlock? _pageLabel;
    private bool _dockMode;
    private bool _pointerInside;
    private bool _autoHidden;
    private bool _obscured;
    private bool _disposed;
    private bool _showing;
    private bool _railWindowRevealed;
    private bool _startupExcluded;
    private bool _startupHid;
    private int _startupVisible;
    private bool _activatable;
    private bool _sideBuilt;
    private nint _previousForeground;

    /// <summary>Creates the rail window for the given settings.</summary>
    /// <param name="settings">The rail settings in force.</param>
    /// <param name="openSettings">Shows the main window on its Settings page.</param>
    /// <param name="cleanNow">Runs the saved cleanup selection.</param>
    /// <param name="exit">Ends the program.</param>
    /// <param name="changeEdge">Saves a new edge.</param>
    /// <param name="changePosition">Saves a dragged position when its placement still owns the rail.</param>
    /// <param name="setAttentive">Tells the sampler how often to read.</param>
    /// <param name="sampleNow">Asks the sampler for a reading immediately.</param>
    /// <param name="captureWatermark">
    /// Reads the sampler's last capture number, recorded when a backward clock step resets
    /// the history so delayed samples from the old timeline cannot enter the new one.
    /// </param>
    public RailWindow(
        RailSettings settings,
        Action openSettings,
        Action cleanNow,
        Action exit,
        Func<RailEdge, Task> changeEdge,
        Func<int, int, RailEdge, Func<bool>, Task<bool>> changePosition,
        Action<bool> setAttentive,
        Action sampleNow,
        Func<long> captureWatermark)
    {
        ArgumentNullException.ThrowIfNull(settings);
        ArgumentNullException.ThrowIfNull(openSettings);
        ArgumentNullException.ThrowIfNull(cleanNow);
        ArgumentNullException.ThrowIfNull(exit);
        ArgumentNullException.ThrowIfNull(changeEdge);
        ArgumentNullException.ThrowIfNull(changePosition);
        ArgumentNullException.ThrowIfNull(setAttentive);
        ArgumentNullException.ThrowIfNull(sampleNow);
        ArgumentNullException.ThrowIfNull(captureWatermark);

        _settings = settings.Sanitized();
        _dockMode = _settings.Mode == RailMode.Dock;
        _openSettings = openSettings;
        _cleanNow = cleanNow;
        _exit = exit;
        _changeEdge = changeEdge;
        _changePosition = changePosition;
        _setAttentive = setAttentive;
        _sampleNow = sampleNow;
        _captureWatermark = captureWatermark;
        _sideEligible = _settings.Compact.GetEligibleItems(batteryPresent: false);
        _previewPercent = _settings.Compact.PositionPercent;
        ApplySideOptions();

        // The subclass procedure is held by this instance for as long as the window lives:
        // Windows keeps the pointer, and a delegate that is only a local can be collected
        // while the window still routes its messages through it.
        _subclass = OnWindowMessage;

        InitializeComponent();

        Title = "Norlith Rail";

        _closeTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
        _closeTimer.Tick += OnCloseTimerTick;
        _openTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(180) };
        _openTimer.Tick += OnOpenTimerTick;
        _autoHideTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
        _autoHideTimer.Tick += OnAutoHideTick;

        // The side rail has one clock for every deadline: reveal, dwell, close and hide. A
        // single tick asks the pure state what has come due, so the window never has to
        // reason about which timer is still valid.
        _sideTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(40) };
        _sideTimer.Tick += OnSideTimerTick;

        // The card and the sheet are windows of their own, sized to their content. They are
        // created with the rail so the first hover does not pay for a window's creation, and
        // they stay hidden until the rail has something to show in them.
        _card = new RailBubbleWindow("Norlith rail card");
        _card.Panel.Spacing = 6;
        _card.Panel.Padding = new Thickness(14, 12, 14, 12);
        _card.PointerEntered += (_, _) =>
        {
            if (IsSide)
            {
                _side.EnterCard(Now);
                SyncSide();
                return;
            }

            _interaction.PointerEnteredCard();
            _closeTimer.Stop();
            _autoHideTimer.Stop();
            _setAttentive(true);
        };
        _card.PointerExited += (_, _) =>
        {
            if (IsSide)
            {
                _side.LeaveCard(Now);
                SyncSide();
                return;
            }

            _interaction.PointerLeftCard();
            _closeTimer.Start();
        };

        _sheet = new RailBubbleWindow("Norlith rail controls");
        _sheet.KeyDown += OnSheetKeyDown;
        _sheet.PointerEntered += (_, _) =>
        {
            if (IsSide)
            {
                _side.EnterActions(Now);
                SyncSide();
            }
        };
        _sheet.PointerExited += (_, _) =>
        {
            if (IsSide)
            {
                _side.LeaveActions(Now);
                SyncSide();
            }
        };

        // The actions tab and the hide button are small windows of their own. Each is sized
        // exactly, so neither leaves a rectangle of desktop for the strip window to cover.
        _tab = new RailBubbleWindow("Norlith rail tab");
        _tab.Panel.Padding = new Thickness(0);
        _tab.Panel.Spacing = 0;
        BuildTab();
        _tab.PointerEntered += (_, _) => EnterSideControl(inActions: true);
        _tab.PointerExited += (_, _) => LeaveSideControl(inActions: true);

        _hideButton = new RailBubbleWindow("Norlith rail hide");
        _hideButton.Panel.Padding = new Thickness(0);
        _hideButton.Panel.Spacing = 0;
        BuildHideButton();
        _hideButton.PointerEntered += (_, _) => EnterSideControl(inActions: false);
        _hideButton.PointerExited += (_, _) => LeaveSideControl(inActions: false);

        // The larger reading panel is a sectioned surface: its heading and Close stay put
        // while its chart, figures and tiles scroll under them.
        _details = new RailBubbleWindow("Norlith rail details");
        BuildSideDetails();

        // The card offers one explicit way into the larger panel. The reading is the one the
        // card already belongs to, so opening Details never changes what is being described.
        _sideCardDetails.Click += (_, _) =>
        {
            if (_side.Panel == RailPanel.HoverCard && _side.PanelItem is { } item)
            {
                OpenSideDetails(item, keyboard: false);
            }
        };

        ConfigureWindow();

        Root.PointerEntered += OnRootPointerEntered;
        Root.PointerExited += OnRootPointerExited;
        Root.PointerPressed += OnRootPointerPressed;
        Root.PointerMoved += OnRootPointerMoved;
        Root.PointerReleased += OnRootPointerReleased;
        Root.PointerCaptureLost += OnRootPointerCaptureLost;

        Root.ActualThemeChanged += (_, _) => QueueRestyle();

        if (IsSide)
        {
            BuildSideSurface();
            RefreshSideEligible();
            BuildSideStrip();
        }
        else
        {
            StripSurface.Children.Add(_strip);
            RebuildStrip();
        }

        Place();
    }

    /// <summary>Paints the rail in the theme the rest of the program is using.</summary>
    /// <param name="theme">The app's theme setting.</param>
    /// <remarks>
    /// The rail is a window of its own, so it does not inherit the main window's theme and
    /// starts in whatever the system is. That leaves a dark rail beside a light app, and light
    /// theme buttons on a dark panel, which is what a fixed colour looks like. The theme is
    /// handed over instead, and every colour the rail paints is read from it.
    /// </remarks>
    public void ApplyTheme(AppTheme theme)
    {
        _theme = theme;

        var element = theme switch
        {
            AppTheme.Light => ElementTheme.Light,
            AppTheme.Dark => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };

        if (Root.RequestedTheme != element)
        {
            Root.RequestedTheme = element;
        }

        // The window manager's own idea of the theme follows the rail's, so a rail told to be
        // dark is dark in every layer the system draws behind it as well as the panel itself.
        if (_handle != 0 && theme != AppTheme.System)
        {
            var dark = theme == AppTheme.Dark ? 1 : 0;
            _ = DwmSetWindowAttribute(_handle, DwmaUseImmersiveDarkMode, ref dark, sizeof(int));
        }

        // The panels are windows of their own, so they do not inherit the rail's theme either.
        _card.ApplyTheme(theme);
        _sheet.ApplyTheme(theme);
        _tab.ApplyTheme(theme);
        _hideButton.ApplyTheme(theme);
        _details.ApplyTheme(theme);

        QueueRestyle();
    }

    /// <summary>Repaints after the theme change that is under way has finished.</summary>
    /// <remarks>
    /// Changing the theme raises ActualThemeChanged from inside the pass that re-themes the
    /// tree. The code-built gauges, the chevron and an open card are rebuilt from that pass
    /// if this is called directly, and rebuilding content while layout is running is a layout
    /// cycle: the program ends without raising anything this could catch. The repaint is put
    /// on the queue instead, so it runs once the tree is at rest.
    /// </remarks>
    private void QueueRestyle()
    {
        if (_disposed)
        {
            return;
        }

        // A dispatcher that is shutting down reports false, and then there is nothing left
        // to repaint.
        _ = DispatcherQueue.TryEnqueue(() =>
        {
            // A queued repaint can outlive the rail it was asked for. Nothing in a disposed
            // window is painted, so the work is dropped rather than run against cleared trees.
            if (!_disposed)
            {
                Restyle();
            }
        });
    }

    /// <summary>Repaints the code-built parts in the theme that is now in force.</summary>
    private void Restyle()
    {
        if (_disposed)
        {
            return;
        }

        var ink = Ink();

        // The saved colours are resolved against the surface the rail is actually painted
        // on, which is why this is part of the repaint and not of loading the settings: the
        // same pick has to be lifted differently on a light panel and a dark one.
        _palette = ResolvePalette();

        foreach (var entry in _gauges)
        {
            entry.View.ApplyTheme(ink);
            entry.View.ShowAccent(null);
        }

        foreach (var entry in _sideGauges)
        {
            entry.View.ApplyTheme(ink);
            entry.View.ShowAccent(_palette.Strip(entry.Item));
        }

        if (_chevron is not null)
        {
            var grey = Windows.UI.Color.FromArgb(0xFF, 0x80, 0x80, 0x80);
            _chevron.Background = new SolidColorBrush(Colour(SwatchControl, grey));
            _chevron.BorderBrush = new SolidColorBrush(Colour(SwatchStroke, grey));
        }

        if (IsSide)
        {
            var grey = Windows.UI.Color.FromArgb(0xFF, 0x80, 0x80, 0x80);
            _handleBar.Background = new SolidColorBrush(Colour(SwatchControl, grey));
            _handleBar.BorderBrush = new SolidColorBrush(Colour(SwatchStroke, grey));

            if (_last is not null && _side.Panel == RailPanel.HoverCard)
            {
                RefreshSideCard();
            }

            if (_last is { } detailSample && _side.Panel == RailPanel.Details && _side.PanelItem is { } detailItem)
            {
                RefreshSideDetails(detailSample, detailItem);
            }
        }

        // The strip's orientation, margin and sheet buttons do not depend on the theme, so
        // they are built when the layout changes and not from a repaint. A side card is
        // refreshed above, through the reading it is showing rather than the legacy hover.
        if (!IsSide && _last is not null && _card.IsOpen)
        {
            RefreshCard();
        }
    }

    /// <summary>The colours the code-built gauges are drawn in, for the theme in force.</summary>
    private RailGauge.Ink Ink()
    {
        // A neutral grey stands in when a swatch has not resolved yet: it stays visible on a
        // light panel and on a dark one, so a first frame before the theme arrives is still
        // readable rather than white on white.
        var grey = Windows.UI.Color.FromArgb(0xFF, 0x80, 0x80, 0x80);
        var track = Colour(SwatchTrack, grey);

        // The track is the unfilled part of a ring: it has to be visible without competing
        // with the arc that carries the reading, so it keeps the theme's shade at low strength.
        return new RailGauge.Ink(
            Windows.UI.Color.FromArgb(0x40, track.R, track.G, track.B),
            Colour(SwatchInk, Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF)),
            Colour(SwatchQuiet, Windows.UI.Color.FromArgb(0xB0, 0xFF, 0xFF, 0xFF)));
    }

    /// <summary>The colour of a theme brush named in the window's own XAML.</summary>
    private static Windows.UI.Color Colour(Border swatch, Windows.UI.Color fallback) =>
        swatch.Background is SolidColorBrush brush ? brush.Color : fallback;

    /// <summary>The colour the strip is painted on, read from its own surface.</summary>
    private Windows.UI.Color Surface() =>
        Root.Background is SolidColorBrush brush
            ? brush.Color
            : Windows.UI.Color.FromArgb(0xFF, 0x20, 0x20, 0x20);

    /// <summary>Resolves the saved colours against the surfaces the rail paints on.</summary>
    /// <returns>The palette the strip and its cards draw with.</returns>
    private RailPalette ResolvePalette() =>
        RailPalette.Resolve(
            _settings.Appearance ?? RailAppearanceSettings.Default,
            Surface(),
            _card.Surface,
            Colour(SwatchInk, Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF)),
            RailPalette.SystemAccent(),
            RailPalette.HighContrastInForce());

    /// <summary>Whether the rail window is on screen.</summary>
    public bool IsShowing => _showing;

    /// <summary>The rail window's native handle, for the self-check to picture it.</summary>
    public nint Handle => _handle;

    /// <summary>The settings the rail was built from.</summary>
    public RailSettings Settings => _settings;

    /// <summary>The mode the rail is actually in.</summary>
    /// <remarks>
    /// A stored request to reserve a strip that Windows would not grant leaves the rail
    /// floating. The page that shows the setting reads this, so it never offers to turn off a
    /// retreat that is already off because the rail is not really docked.
    /// </remarks>
    public RailMode ModeInForce => _dockMode ? RailMode.Dock : RailMode.Overlay;

    /// <summary>Raised when the rail gives up a reserved strip and floats.</summary>
    /// <remarks>
    /// The rail now retreats where it did not a moment ago, so the decision about what is in
    /// front has to be taken again; without this the rail would stay over an excluded or
    /// fullscreen program until the next foreground change.
    /// </remarks>
    public event EventHandler? ModeChanged;

    /// <summary>Whether the rail may step out of the way at all.</summary>
    /// <remarks>
    /// Read from the mode in force rather than the stored request: a reservation the shell
    /// refused leaves the rail floating, and a floating rail is allowed the retreats its
    /// stored switches ask for.
    /// </remarks>
    private bool RetreatsAllowed => !_dockMode;

    /// <summary>
    /// What the window and the strip have been laid out as, for the self-check to report.
    /// </summary>
    /// <remarks>
    /// A picture of a blank window cannot say whether the content was laid out and not painted
    /// or never laid out at all. These are the figures that tell the two apart, so a failing
    /// capture comes with the reason it failed.
    /// </remarks>
    public string Describe()
    {
        static string Size(double width, double height) =>
            width.ToString("0", CultureInfo.InvariantCulture)
            + "x" + height.ToString("0", CultureInfo.InvariantCulture);

        var drawn = 0;
        var total = 0;

        foreach (var entry in _gauges)
        {
            total++;

            if (entry.View.Root.ActualWidth > 0 && entry.View.Root.ActualHeight > 0)
            {
                drawn++;
            }
        }

        foreach (var entry in _sideGauges)
        {
            total++;

            if (entry.View.Root.ActualWidth > 0 && entry.View.Root.ActualHeight > 0)
            {
                drawn++;
            }
        }

        var described = "root=" + Size(Root.ActualWidth, Root.ActualHeight)
            + " strip=" + Size(StripSurface.ActualWidth, StripSurface.ActualHeight)
            + " left=" + Canvas.GetLeft(StripSurface).ToString("0", CultureInfo.InvariantCulture)
            + " gauges=" + drawn.ToString(CultureInfo.InvariantCulture)
            + "/" + total.ToString(CultureInfo.InvariantCulture)
            + " card=" + (_card.IsOpen ? "yes" : "no")
            + " sheet=" + (_sheet.IsOpen ? "yes" : "no")
            + " showing=" + (_showing ? "yes" : "no")
            + " activatable=" + (_activatable ? "yes" : "no")
            + " visible=" + (IsWindowVisible(_handle) ? "yes" : "no")
            + " cloaked=" + (IsCloaked(_handle) ? "yes" : "no")
            + " style=" + ((long)GetWindowLongPtrW(_handle, GwlStyle)).ToString("X8", CultureInfo.InvariantCulture)
            + " exstyle=" + ((long)GetWindowLongPtrW(_handle, GwlExStyle)).ToString("X8", CultureInfo.InvariantCulture);

        if (!IsSide)
        {
            return described + " kind=top";
        }

        // A side rail is measured in DIPs of its own surface rather than by the window it
        // happens to sit in: the window runs past the screen edge to lose its corners, so its
        // client size is the strip plus a bleed that is not part of the rail.
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;

        var strip = _sideLayout?.Strip;
        var handle = _sideLayout?.Handle;

        return described
            + " kind=side"
            + " state=" + (_side.Visibility switch
            {
                RailVisibility.Handle => "handle",
                RailVisibility.Obscured => "hidden",
                _ => "strip",
            })
            + " rows=" + (_sideLayout?.VisibleRows ?? 0).ToString(CultureInfo.InvariantCulture)
            + "/" + _sideEligible.Count.ToString(CultureInfo.InvariantCulture)
            + " start=" + _sideStart.ToString(CultureInfo.InvariantCulture)
            + " target=" + _pagingTarget.ToString(CultureInfo.InvariantCulture)
            + " pitch=" + SidePitch.ToString("0", CultureInfo.InvariantCulture)
            + " strip-dips=" + (strip is null ? "none" : Size(strip.Width / scale, strip.Height / scale))
            + " handle-dips=" + (handle is null ? "none" : Size(handle.Width / scale, handle.Height / scale))
            + " tab-dips=" + (_sideLayout is null
                ? "none"
                : Size(_sideLayout.Tab.Width / scale, _sideLayout.Tab.Height / scale));
    }

    /// <summary>The card window's native handle, for the self-check to picture it.</summary>
    public nint CardHandle => _card.Handle;

    /// <summary>Drives the strip's paging for the self-check and reports where it landed.</summary>
    /// <returns>One line the probe reads as its paging verdict.</returns>
    /// <remarks>
    /// A build machine has no pointer to wheel over the strip, so this asks the same paging
    /// path the actions bubble uses and reads the row it settled on. It is a control-path
    /// check: real wheel input is the spike's job, and neither stands in for a touchpad.
    /// </remarks>
    public string SideScrollForCheck()
    {
        if (!IsSide || _sideEligible.Count == 0)
        {
            return "side-scroll=skipped";
        }

        var max = SideMaxStart;

        ScrollToRow(max, animate: false);
        var atEnd = _sideStart;

        ScrollToRow(0, animate: false);
        var atStart = _sideStart;
        var offset = _scroller.VerticalOffset;

        // The scroll view applies a move on a layout pass of its own, so a check that left
        // moving would leave the strip half way for the pictures taken after it. The state is
        // put back to the top row synchronously; the deferred move to zero agrees with it.
        _pendingStart = null;
        _snapTarget = null;
        _userScrolling = false;
        _scrollIdleAt = 0;
        _side.ScrollSettled();
        _sideStart = 0;
        _pagingTarget = 0;
        UpdatePagingControls();

        var ok = max == 0 || (atEnd == max && atStart == 0);

        return "side-scroll=" + (ok ? "ok" : "fail")
            + " max=" + max.ToString(CultureInfo.InvariantCulture)
            + " end=" + atEnd.ToString(CultureInfo.InvariantCulture)
            + " back=" + atStart.ToString(CultureInfo.InvariantCulture)
            + " offset=" + offset.ToString("0", CultureInfo.InvariantCulture)
            + " rows=" + SideVisibleRows.ToString(CultureInfo.InvariantCulture);
    }

    /// <summary>Reports the compact card's own size and where it sits beside the strip.</summary>
    /// <returns>One line the probe reads as its card-shape verdict.</returns>
    /// <remarks>
    /// A picture shows that the card has ink in it; this says what shape the ink is in. A
    /// card that covers the strip it describes, or that grew back to the size of a shared
    /// window, still reads as a card in a screenshot, so the rectangle is measured against
    /// the strip and against the work area it has to stay inside.
    /// </remarks>
    public string SideCardForCheck()
    {
        if (!IsSide || !_card.IsOpen || _sideLayout is not { } layout)
        {
            return "side-card=skipped";
        }

        var card = _card.PlacedRect;
        var strip = layout.Strip;
        var scale = Math.Max(1, Scale());
        var width = card.Width / scale;
        var height = card.Height / scale;

        // The strip's rectangle includes both padding bands, so a card that merely clears the
        // rings still touches the strip's edge; the comparison is against the whole strip.
        var overlaps = card.X < strip.X + strip.Width
            && strip.X < card.X + card.Width
            && card.Y < strip.Y + strip.Height
            && strip.Y < card.Y + card.Height;

        var inside = card.X >= _area.X
            && card.Y >= _area.Y
            && card.X + card.Width <= _area.X + _area.Width
            && card.Y + card.Height <= _area.Y + _area.Height;

        var ok = !overlaps && inside && width <= 200 && height <= 140;

        return "side-card=" + (ok ? "ok" : "fail")
            + " width=" + width.ToString("0", CultureInfo.InvariantCulture)
            + " height=" + height.ToString("0", CultureInfo.InvariantCulture)
            + " overlap=" + (overlaps ? "yes" : "no")
            + " inside=" + (inside ? "yes" : "no");
    }

    /// <summary>Switches the side rail to a narrow, short work area at 200% text for the self-check.</summary>
    /// <remarks>
    /// The audit's fault was a pop-up that kept its full width and minimum height on a small work
    /// area and a large text scale, then clamped its origin over the strip it belonged to. This
    /// puts the live rail on a 360 by 300 DIP area at 200% text so the pop-up bounds can be
    /// measured on the real windows rather than inferred from the placement arithmetic.
    /// </remarks>
    public void EnterNarrowFitForCheck() => EnterFitForCheck(360, 300);

    /// <summary>Switches the side rail to an area too narrow for a card or inward panels.</summary>
    /// <remarks>
    /// At 200% text a 200 by 240 DIP area leaves less than the card's minimum width inward of
    /// the strip, so the hover card must be skipped and the explicit Details and Actions panels
    /// must fall back to the full work area with scrolling instead of disappearing.
    /// </remarks>
    public void EnterTinyFitForCheck() => EnterFitForCheck(200, 240);

    private void EnterFitForCheck(int widthDips, int heightDips)
    {
        if (!IsSide)
        {
            return;
        }

        var real = _area;
        var scale = real.Scale <= 0 ? 1 : real.Scale;
        var width = Math.Min(real.Width, Math.Max(1, (int)Math.Round(widthDips * scale)));
        var height = Math.Min(real.Height, Math.Max(1, (int)Math.Round(heightDips * scale)));
        var x = _settings.Edge == RailEdge.Left ? real.X : real.X + real.Width - width;

        _textScaleForCheck = 2;
        _areaForCheck = new RailMonitorArea(real.DeviceName, x, real.Y, width, height, scale);

        _side.Start(Now, obscured: false, docked: _dockMode);
        ApplySideOptions();
        RebuildSideControls();
        BuildSideStrip();
        RefreshArea();
        _sideLayout = ComputeSideLayout();
        _side.SetDocked(_dockMode, Now);
        SyncSide();
    }

    /// <summary>Restores the real work area and text scale after the narrow fit scenario.</summary>
    public void ExitNarrowFitForCheck()
    {
        if (!IsSide)
        {
            return;
        }

        _details.ResetTextScaleForCheck(_detailsTextOriginals);
        _detailsTextOriginals.Clear();
        _card.ResetTextScaleForCheck(_cardTextOriginals);
        _cardTextOriginals.Clear();
        _sheet.ResetTextScaleForCheck(_sheetTextOriginals);
        _sheetTextOriginals.Clear();

        _areaForCheck = null;
        _textScaleForCheck = 0;
        _side.Start(Now, obscured: false, docked: _dockMode);
        ApplySideOptions();
        RebuildSideControls();
        BuildSideStrip();
        RefreshArea();
        _sideLayout = ComputeSideLayout();
        _side.SetDocked(_dockMode, Now);
        SyncSide();
    }

    /// <summary>Rebuilds the tab and hide buttons at the current text scale.</summary>
    private void RebuildSideControls()
    {
        _tab.Panel.Children.Clear();
        _hideButton.Panel.Children.Clear();
        BuildTab();
        BuildHideButton();
    }

    /// <summary>Reports the actual card client bounds against its source row and work area.</summary>
    /// <returns>One line the probe reads as the narrow-area card verdict.</returns>
    public string CardFitForCheck()
    {
        if (!IsSide || !_card.IsOpen || _sideLayout is not { } layout || _side.PanelItem is not { } item)
        {
            return "rail-fit-card=skipped";
        }

        var index = IndexOfRow(item);

        if (index < 0)
        {
            return "rail-fit-card=skipped";
        }

        var scale = Math.Max(1, Scale());
        var client = _card.ClientBoundsForCheck();
        var placed = _card.PlacedRect;
        var boundsMatch = client.X == placed.X
            && client.Y == placed.Y
            && client.Width == placed.Width
            && client.Height == placed.Height;
        var inside = client.X >= _area.X
            && client.Y >= _area.Y
            && (long)client.X + client.Width <= (long)_area.X + _area.Width
            && (long)client.Y + client.Height <= (long)_area.Y + _area.Height;

        var rowX = layout.Strip.X;
        var rowY = layout.Viewport.Y
            + ((Math.Max(index, 0) - _sideStart) * layout.RowPitch);
        var rowWidth = layout.Strip.Width;
        var rowHeight = layout.RowPitch;

        var coversRow = Overlaps(
            client.X,
            client.Y,
            client.Width,
            client.Height,
            rowX,
            rowY,
            rowWidth,
            rowHeight);
        var coversStrip = Overlaps(
            client.X,
            client.Y,
            client.Width,
            client.Height,
            layout.Strip.X,
            layout.Strip.Y,
            layout.Strip.Width,
            layout.Strip.Height);

        var root = _card.CheckRoot;
        var contentFits = root.DesiredSize.Width <= (client.Width / scale) + 1
            && root.DesiredSize.Height <= (client.Height / scale) + 1;

        var ok = boundsMatch
            && inside
            && !coversRow
            && !coversStrip
            && contentFits
            && client.Width > 0
            && client.Height > 0;

        return "rail-fit-card=" + (ok ? "ok" : "fail")
            + " width=" + (client.Width / scale).ToString("0", CultureInfo.InvariantCulture)
            + " height=" + (client.Height / scale).ToString("0", CultureInfo.InvariantCulture)
            + " inside=" + (inside ? "yes" : "no")
            + " client=" + (boundsMatch ? "yes" : "no")
            + " content=" + (contentFits ? "yes" : "no")
            + " source=" + (coversRow ? "yes" : "no")
            + " strip=" + (coversStrip ? "yes" : "no");
    }

    /// <summary>Reports the actual details client and content bounds at 200% text.</summary>
    /// <returns>One line the probe reads as the narrow-area details verdict.</returns>
    public string DetailsFitForCheck() => DetailsFitReport(fallback: false);

    /// <summary>Reports the details panel after it fell back to the whole work area.</summary>
    /// <returns>One line the probe reads as the fallback details verdict.</returns>
    public string DetailsFallbackForCheck() => DetailsFitReport(fallback: true);

    private string DetailsFitReport(bool fallback)
    {
        var prefix = fallback ? "rail-fit-details-fallback=" : "rail-fit-details=";

        if (!IsSide
            || _side.Panel != RailPanel.Details
            || !_details.IsOpen
            || _sideLayout is not { } layout
            || (fallback && !_detailsFallback))
        {
            return prefix + "skipped";
        }

        var scale = Math.Max(1, Scale());
        var client = _details.ClientBoundsForCheck();
        var placed = _details.PlacedRect;
        var boundsMatch = client.X == placed.X
            && client.Y == placed.Y
            && client.Width == placed.Width
            && client.Height == placed.Height;
        var inside = client.X >= _area.X
            && client.Y >= _area.Y
            && (long)client.X + client.Width <= (long)_area.X + _area.Width
            && (long)client.Y + client.Height <= (long)_area.Y + _area.Height;
        var coversStrip = Overlaps(
            client.X,
            client.Y,
            client.Width,
            client.Height,
            layout.Strip.X,
            layout.Strip.Y,
            layout.Strip.Width,
            layout.Strip.Height);
        var usesWorkArea = client.X == _area.X && client.Y == _area.Y && client.Width == _area.Width;

        var root = _details.CheckRoot;
        root.UpdateLayout();
        var content = _detailView.CheckContentBounds();
        var tiles = _detailView.CheckTileLayout();
        var clientWidthDips = client.Width / scale;
        var clientHeightDips = client.Height / scale;
        var contentWidthDips = Math.Max(0, clientWidthDips - (2 * SideDetailPaddingDips));
        var contentFits = content.Width <= contentWidthDips + 1
            && content.MaxRight <= content.Width + 1
            && content.ChartWidth <= content.Width + 1
            && content.TileWidth <= content.Width + 1
            && root.DesiredSize.Width <= clientWidthDips + 1
            && root.DesiredSize.Height <= clientHeightDips + 1;
        var scrollable = _details.BodyScrollableHeightForCheck;

        var closeOrigin = _detailsClose.TransformToVisual(root).TransformPoint(new Point(0, 0));
        var closeLeft = closeOrigin.X;
        var closeTop = closeOrigin.Y;
        var closeRight = closeLeft + _detailsClose.ActualWidth;
        var closeBottom = closeTop + _detailsClose.ActualHeight;
        var closeReachable = _detailsClose.ActualWidth > 0
            && _detailsClose.ActualHeight > 0
            && _detailsClose.Visibility == Visibility.Visible
            && closeLeft >= -0.5
            && closeTop >= -0.5
            && closeRight <= root.ActualWidth + 0.5
            && closeBottom <= root.ActualHeight + 0.5;
        var tilesOk = tiles.Clipped == 0 && tiles.Overlaps == 0;

        var ok = boundsMatch
            && inside
            && (fallback ? usesWorkArea && scrollable > 0 : !coversStrip)
            && contentFits
            && closeReachable
            && tilesOk
            && client.Width > 0
            && client.Height > 0;

        return prefix + (ok ? "ok" : "fail")
            + " width=" + clientWidthDips.ToString("0", CultureInfo.InvariantCulture)
            + " height=" + clientHeightDips.ToString("0", CultureInfo.InvariantCulture)
            + " inside=" + (inside ? "yes" : "no")
            + " client=" + (boundsMatch ? "yes" : "no")
            + " content=" + (contentFits ? "yes" : "no")
            + " close=" + (closeReachable ? "yes" : "no")
            + " strip=" + (coversStrip ? "yes" : "no")
            + " workarea=" + (usesWorkArea ? "yes" : "no")
            + " scrollable=" + (scrollable > 0 ? "yes" : "no")
            + " clipped=" + tiles.Clipped.ToString(CultureInfo.InvariantCulture)
            + " overlaps=" + tiles.Overlaps.ToString(CultureInfo.InvariantCulture)
            + " cols=" + tiles.Columns.ToString(CultureInfo.InvariantCulture)
            + " contentWidth=" + content.Width.ToString("0.#", CultureInfo.InvariantCulture)
            + " maxRight=" + content.MaxRight.ToString("0.#", CultureInfo.InvariantCulture)
            + " chartWidth=" + content.ChartWidth.ToString("0.#", CultureInfo.InvariantCulture)
            + " tileWidth=" + content.TileWidth.ToString("0.#", CultureInfo.InvariantCulture)
            + " rootDesired=" + root.DesiredSize.Width.ToString("0.#", CultureInfo.InvariantCulture)
            + "x" + root.DesiredSize.Height.ToString("0.#", CultureInfo.InvariantCulture);
    }

    private static bool Overlaps(
        int ax,
        int ay,
        int aw,
        int ah,
        int bx,
        int by,
        int bw,
        int bh) =>
        ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah;

    /// <summary>Opens the card for one reading, when the strip holds it, for the self-check.</summary>
    /// <param name="item">The reading to show.</param>
    public void ShowCardForItemForCheck(RailItem item)
    {
        var index = IndexOfRow(item);

        if (index >= 0)
        {
            ShowCardForCheck(index);
        }
    }

    /// <summary>Reports whether a hover card that cannot fit was skipped rather than shown.</summary>
    /// <param name="item">The reading whose card was requested.</param>
    /// <returns>One line the probe reads as the skip verdict.</returns>
    public string CardSkippedForCheck(RailItem item)
    {
        if (!IsSide
            || _side.Panel != RailPanel.HoverCard
            || _side.PanelItem != item
            || _sideLayout is not { } layout)
        {
            return "rail-fit-card-skip=skipped";
        }

        var visible = _card.IsOpen || IsWindowVisible(_card.Handle);
        var ok = !visible && !_cardPlaced && layout.Strip.Width > 0;

        return "rail-fit-card-skip=" + (ok ? "ok" : "fail")
            + " visible=" + (visible ? "yes" : "no")
            + " source=" + (visible ? "covered" : "no");
    }

    /// <summary>Reports the actions pane after it fell back to the whole work area.</summary>
    /// <returns>One line the probe reads as the fallback actions verdict.</returns>
    public string ActionsFallbackForCheck()
    {
        if (!IsSide
            || _side.Panel != RailPanel.Actions
            || !_sheet.IsOpen
            || _sideLayout is not { }
            || !_sheetFallback)
        {
            return "rail-fit-actions=skipped";
        }

        var scale = Math.Max(1, Scale());
        var client = _sheet.ClientBoundsForCheck();
        var placed = _sheet.PlacedRect;
        var boundsMatch = client.X == placed.X
            && client.Y == placed.Y
            && client.Width == placed.Width
            && client.Height == placed.Height;
        var inside = client.X >= _area.X
            && client.Y >= _area.Y
            && (long)client.X + client.Width <= (long)_area.X + _area.Width
            && (long)client.Y + client.Height <= (long)_area.Y + _area.Height;
        var usesWorkArea = client.X == _area.X && client.Y == _area.Y && client.Width == _area.Width;
        var root = _sheet.CheckRoot;
        root.UpdateLayout();

        var controls = _sheet.Panel.Children
            .OfType<FrameworkElement>()
            .Where(element => element.ActualWidth > 0 && element.ActualHeight > 0)
            .ToList();
        var last = controls.Count > 0 ? controls[^1] : null;
        var lastInside = false;

        if (last is not null)
        {
            var origin = last.TransformToVisual(root).TransformPoint(new Point(0, 0));
            lastInside = origin.X >= -0.5
                && origin.Y >= -0.5
                && origin.X + last.ActualWidth <= root.ActualWidth + 0.5
                && origin.Y + last.ActualHeight <= root.ActualHeight + 0.5;
        }

        var scrollable = _sheet.PanelScrollableHeightForCheck;
        var offset = _sheet.PanelVerticalOffsetForCheck;
        var contentFits = root.DesiredSize.Width <= (client.Width / scale) + 1;
        var scrollOk = scrollable <= 0.5 || offset > 0;
        var ok = boundsMatch
            && inside
            && usesWorkArea
            && controls.Count > 0
            && lastInside
            && contentFits
            && scrollOk
            && client.Width > 0
            && client.Height > 0;

        return "rail-fit-actions=" + (ok ? "ok" : "fail")
            + " width=" + (client.Width / scale).ToString("0", CultureInfo.InvariantCulture)
            + " height=" + (client.Height / scale).ToString("0", CultureInfo.InvariantCulture)
            + " inside=" + (inside ? "yes" : "no")
            + " client=" + (boundsMatch ? "yes" : "no")
            + " content=" + (contentFits ? "yes" : "no")
            + " last=" + (lastInside ? "yes" : "no")
            + " workarea=" + (usesWorkArea ? "yes" : "no")
            + " scrollable=" + (scrollable > 0.5 ? "yes" : "no")
            + " scrolled=" + (offset > 0 ? "yes" : "no")
            + " controls=" + controls.Count.ToString(CultureInfo.InvariantCulture);
    }

    /// <summary>Scrolls the open actions pane to its last control for the self-check.</summary>
    public void ScrollActionsToEndForCheck() => _sheet.ScrollPanelToEndForCheck();

    /// <summary>The sheet window's native handle, for the self-check to picture it.</summary>
    public nint SheetHandle => _sheet.Handle;

    /// <summary>The theme the rail is painted in, for the self-check to put back.</summary>
    public AppTheme ThemeInForce => _theme;

    /// <summary>Opens a gauge's card so the self-check can photograph it.</summary>
    /// <param name="index">The gauge, counting from zero.</param>
    /// <remarks>
    /// This exists only for the self-check. Nothing in the program calls it: a real user opens
    /// a card by hovering a gauge, and the picture of that state is the only way a build machine
    /// can see it.
    /// </remarks>
    public void ShowCardForCheck(int index)
    {
        if (IsSide)
        {
            if (index < 0 || index >= _sideEligible.Count)
            {
                return;
            }

            // The check opens states in order, so the panel left by the previous step (the
            // actions bubble, or a card) has to give way. Starting the state machine again is
            // the one call that clears every panel without caring which one was open.
            _side.Start(Now, obscured: false, docked: _dockMode);
            _side.EnterGauge(Now, _sideEligible[index]);
            _side.OpenCard(Now);
            SyncSide();
            return;
        }

        _interaction.Collapse();
        _interaction.PointerEnteredGauge(index, _gauges.Count);
        _sheet.Hide();
        ShowExpanded();
        RefreshCard();
        PlaceCard();
        _card.Show();
    }

    /// <summary>Opens the rail's own controls for the keyboard path out of Settings.</summary>
    /// <returns>True when the actions panel is the panel now open.</returns>
    /// <remarks>
    /// A person without a pointer needs one way to reach the rail: this reveals a hidden
    /// handle and opens its actions with the keyboard, without saving any setting. A rail
    /// that is obscured, or a saved top rail whose controls are in its own card, answers
    /// false so the page can say why nothing opened rather than appearing to do nothing.
    /// </remarks>
    public bool OpenControlsFromSettings()
    {
        if (!IsSide || _disposed)
        {
            return false;
        }

        _side.Reveal(Now);
        OpenSideActions(keyboard: true);

        return _side.Panel == RailPanel.Actions;
    }

    /// <summary>The larger reading panel's native handle, for the self-check to picture it.</summary>
    public nint DetailsHandle => _details.Handle;

    /// <summary>How many cleanups the rail has started, for the self-check's comparison.</summary>
    public int CleanCountForCheck => _cleansStarted;

    /// <summary>How many readings the rail has drawn, for the self-check's exit check.</summary>
    public int UpdatesForCheck => _updates;

    /// <summary>How many buckets the history holds, for the self-check's disposal check.</summary>
    public int HistoryCountForCheck => _history.Count;

    /// <summary>Whether any rail timer is still running, for the self-check's exit check.</summary>
    public bool TimersRunningForCheck =>
        _closeTimer.IsEnabled
        || _openTimer.IsEnabled
        || _autoHideTimer.IsEnabled
        || _sideTimer.IsEnabled;

    /// <summary>The eligible readings in strip order, for the self-check's chooser check.</summary>
    /// <returns>The readings the actions list should offer.</returns>
    public RailItem[] SideEligibleForCheck() => [.. _sideEligible];

    /// <summary>Whether the larger reading panel is open, for the self-check.</summary>
    public bool DetailsOpenForCheck => _side.Panel == RailPanel.Details && _details.IsOpen;

    /// <summary>The button labels currently in the side actions bubble, in order.</summary>
    /// <returns>The labels the self-check compares against the keyboard list.</returns>
    public string[] ActionLabelsForCheck()
    {
        var labels = new List<string>();

        foreach (var child in _sheet.Panel.Children)
        {
            if (child is Button { Content: string text })
            {
                labels.Add(text);
            }
        }

        return [.. labels];
    }

    /// <summary>One named button in the side actions bubble, for the self-check to press.</summary>
    /// <param name="label">The button's visible text.</param>
    /// <returns>The button, or null when the bubble does not hold one with that label.</returns>
    public Button? ActionButtonForCheck(string label)
    {
        foreach (var child in _sheet.Panel.Children)
        {
            if (child is Button { Content: string text } button
                && string.Equals(text, label, StringComparison.Ordinal))
            {
                return button;
            }
        }

        return null;
    }

    /// <summary>Opens the side actions through the deliberate keyboard path, for the self-check.</summary>
    public void ShowKeyboardActionsForCheck()
    {
        if (IsSide)
        {
            OpenSideActions(keyboard: true);
        }
    }

    /// <summary>The card's own Details button, for the self-check to press.</summary>
    public Button CardDetailsButtonForCheck => _sideCardDetails;

    /// <summary>The larger panel's own Close button, for the self-check to press.</summary>
    public Button DetailsCloseButtonForCheck => _detailsClose;

    /// <summary>Whether the larger panel holds the keyboard and its Close button has focus.</summary>
    /// <param name="foregroundProvable">
    /// Whether the build machine can change the foreground window at all; when it cannot, the
    /// keyboard handoff is reported as unprovable rather than as a missing feature.
    /// </param>
    /// <returns>One line the probe reads as the keyboard details verdict.</returns>
    public string DetailsKeyboardForCheck(bool foregroundProvable)
    {
        var open = _side.Panel == RailPanel.Details && _details.IsOpen;
        var keyboard = !foregroundProvable
            ? "unprovable"
            : _details.HasKeyboard ? "yes" : "no";

        return "rail-details-keyboard=open=" + (open ? "yes" : "no")
            + " keyboard=" + keyboard
            + " focus=" + (_detailsClose.FocusState == FocusState.Unfocused ? "no" : "yes");
    }

    /// <summary>Opens the larger panel for one reading, for the self-check.</summary>
    /// <param name="item">The reading to describe.</param>
    /// <param name="logicalProcessors">
    /// When above zero and the reading is the processor, the panel is shown with that many
    /// synthetic processors so a build machine can exercise a count no host here has.
    /// </param>
    public void ShowDetailsForCheck(RailItem item, int logicalProcessors = 0)
    {
        if (!IsSide || _last is null)
        {
            return;
        }

        OpenSideDetails(item, keyboard: false);

        if (logicalProcessors <= 0 || item != RailItem.Cpu || _last is not { } sample)
        {
            return;
        }

        var cores = new List<CpuCoreSample>(logicalProcessors);

        for (var index = 0; index < logicalProcessors; index++)
        {
            var kind = (index % 3) switch
            {
                0 => CpuClass.Performance,
                1 => CpuClass.Efficiency,
                _ => CpuClass.Unknown,
            };

            cores.Add(new CpuCoreSample(index, (index * 7) % 101, kind));
        }

        _detailOverride = sample with
        {
            Cpu = new CpuSample(sample.Cpu.Total, cores, sample.Cpu.CapturedAt),
        };

        RefreshSideDetails(sample, item);
    }

    /// <summary>Reports the larger panel's shape and content for the self-check.</summary>
    /// <returns>One line the probe reads as its details verdict.</returns>
    public string DetailsForCheck() => "rail-details=" + DetailsBody();

    /// <summary>Reports the larger processor panel's shape and content for the self-check.</summary>
    /// <returns>One line the probe reads as its processor details verdict.</returns>
    public string CpuDetailsForCheck() => "rail-details-cpu=" + DetailsBody();

    /// <summary>Scrolls the larger panel to its last row for the self-check.</summary>
    public void ScrollDetailsToEndForCheck() => _details.ScrollBodyToEndForCheck();

    /// <summary>Reports the measured processor tile grid and whether its last row is reachable.</summary>
    /// <returns>One line the probe reads as its tile-grid verdict.</returns>
    public string CpuDetailsTilesForCheck()
    {
        if (_side.Panel != RailPanel.Details || !_details.IsOpen)
        {
            return "rail-details-tiles=open=no";
        }

        var report = _detailView.CheckTileLayout();
        var scrollable = _details.BodyScrollableHeightForCheck;
        var viewport = _details.BodyViewportHeightForCheck;
        var offset = _details.BodyVerticalOffsetForCheck;
        var lastVisible = report.Count > 0
            && report.LastTop >= offset - 2
            && report.LastBottom <= offset + viewport + 2;

        var ok = report.Count == 128
            && report.LaidOut == 128
            && report.Rows > 1
            && report.Clipped == 0
            && report.Overlaps == 0
            && scrollable > 0
            && offset > 0
            && lastVisible;

        return "rail-details-tiles=" + (ok ? "ok" : "fail")
            + " count=" + report.Count.ToString(CultureInfo.InvariantCulture)
            + " laidout=" + report.LaidOut.ToString(CultureInfo.InvariantCulture)
            + " rows=" + report.Rows.ToString(CultureInfo.InvariantCulture)
            + " cols=" + report.Columns.ToString(CultureInfo.InvariantCulture)
            + " clipped=" + report.Clipped.ToString(CultureInfo.InvariantCulture)
            + " overlaps=" + report.Overlaps.ToString(CultureInfo.InvariantCulture)
            + " scrollable=" + (scrollable > 0 ? "yes" : "no")
            + " offset=" + offset.ToString("0", CultureInfo.InvariantCulture)
            + " viewport=" + viewport.ToString("0", CultureInfo.InvariantCulture)
            + " last=" + (lastVisible ? "yes" : "no");
    }

    /// <summary>Records that the pointer left every rail surface, for the self-check.</summary>
    /// <remarks>
    /// A details panel stays open until it is dismissed; a pointer that wanders off it is not
    /// a dismissal. This drives the same leave path the windows report so the probe can see
    /// that the panel is still there afterwards.
    /// </remarks>
    public void LeaveForCheck()
    {
        if (!IsSide)
        {
            return;
        }

        _side.LeaveStrip(Now);
        _side.LeaveCard(Now);
        SyncSide();
    }

    /// <summary>Reports what closing the larger panel left, for the self-check.</summary>
    /// <returns>One line saying the panel closed and a fresh dwell is pending.</returns>
    public string DetailsClosedForCheck() =>
        "rail-details-closed=open=" + (_details.IsOpen ? "yes" : "no")
        + " fresh=" + (_side.NeedsFreshDwell ? "yes" : "no");

    /// <summary>
    /// Queues one update on the dispatcher and disposes the rail before it can run, for the
    /// self-check's exit check.
    /// </summary>
    /// <returns>True when the update was queued before disposal.</returns>
    /// <remarks>
    /// A stopped sampler can still have one publication in the dispatcher's queue when Exit
    /// disposes the rail. This queues the same guarded callback a background publication uses,
    /// then disposes on the same turn, so the queued callback has to drop itself rather than
    /// draw on a disposed window, and disposal has to stop every timer and clear the history.
    /// </remarks>
    public bool QueueUpdateAndDisposeForCheck()
    {
        if (_last is not { } sample)
        {
            return false;
        }

        var queued = QueueUpdate(sample);
        Dispose();

        return queued;
    }

    private string DetailsBody()
    {
        if (_side.Panel != RailPanel.Details
            || !_details.IsOpen
            || _side.PanelItem is not { } item)
        {
            return "open=no";
        }

        var rect = _details.PlacedRect;
        var scale = Math.Max(1, Scale());
        var width = rect.Width / scale;
        var height = rect.Height / scale;
        var inside = rect.X >= _area.X
            && rect.Y >= _area.Y
            && (long)rect.X + rect.Width <= (long)_area.X + _area.Width
            && (long)rect.Y + rect.Height <= (long)_area.Y + _area.Height;

        var sample = _detailOverride ?? _last;
        var series = sample is null
            ? Array.Empty<RailHistoryPoint>()
            : _history.GetSeries(item, sample.CapturedAt);

        return "open=yes width=" + width.ToString("0", CultureInfo.InvariantCulture)
            + " height=" + height.ToString("0", CultureInfo.InvariantCulture)
            + " inside=" + (inside ? "yes" : "no")
            + " rows=" + _detailView.ShownRows.ToString(CultureInfo.InvariantCulture)
            + " tiles=" + _detailView.ShownTiles.ToString(CultureInfo.InvariantCulture)
            + " history=" + series.Count.ToString(CultureInfo.InvariantCulture);
    }

    /// <summary>Opens the control sheet so the self-check can photograph it.</summary>
    public void ShowSheetForCheck()
    {
        if (IsSide)
        {
            OpenSideActions(keyboard: false);
            return;
        }

        _interaction.ChevronClicked();
        _card.Hide();
        RebuildSheet();
        PlaceSheet();
        _sheet.Show();
    }

    /// <summary>Closes the rail so the self-check can photograph it at rest.</summary>
    public void CollapseForCheck()
    {
        if (IsSide)
        {
            _side.Reveal(Now);
            SyncSide();
            return;
        }

        Collapse();
    }

    /// <summary>Hides the side rail to its handle so the self-check can photograph it.</summary>
    /// <remarks>
    /// This exists only for the self-check. A user gets to the handle state through the Hide
    /// button or the auto-hide delay; the picture of the small handle is the only way a build
    /// machine can see that state.
    /// </remarks>
    public void HideForCheck()
    {
        if (!IsSide)
        {
            return;
        }

        _side.Hide(Now);
        SyncSide();
    }

    /// <summary>Whether the window manager is holding the window back from drawing.</summary>
    /// <param name="handle">The native handle of the window.</param>
    /// <returns>True when the window is cloaked.</returns>
    private static bool IsCloaked(nint handle)
    {
        // A cloaked window is laid out and composed like any other and shown to nobody. It is
        // the one state that makes a correctly drawing window read as blank on screen.
        var cloaked = 0;

        return DwmGetWindowAttribute(handle, DwmaCloaked, out cloaked, sizeof(int)) == 0 && cloaked != 0;
    }

    /// <summary>
    /// Takes the keyboard the way a deliberate click does, for the self-check's comparison.
    /// </summary>
    /// <remarks>
    /// This exists only so the self-check can picture the same window after the click path has
    /// run. Nothing in the program calls it: a real user gets here by clicking the rail.
    /// </remarks>
    public void ActivateForCheck()
    {
        MakeActivatable();
        Activate();
    }

    /// <summary>True when a cleanup from the rail is already running.</summary>
    /// <remarks>
    /// The rail's own triggers are ignored while this is set, so a second click cannot start
    /// a second run on the same operations.
    /// </remarks>
    public bool IsCleaning { get; private set; }

    /// <summary>Shows the rail without taking the keyboard.</summary>
    /// <param name="foreground">The window in front when the rail is being started, or null.</param>
    /// <remarks>
    /// <see cref="Window.Activate"/> is called because it is the call that brings a WinUI
    /// window's content to the screen: a window that has only been shown through the window
    /// manager can stay blank until it has been activated once. The foreground is asked back
    /// afterwards, so opening the rail from the Settings page does not leave the keyboard in
    /// the rail, and the style that keeps a hover from activating it is never removed here.
    /// The foreground answer is taken before anything is shown, so an excluded or fullscreen
    /// window already in front keeps every rail window hidden from the first frame.
    /// </remarks>
    public void ShowRail(ForegroundApp? foreground)
    {
        if (_disposed || _showing)
        {
            return;
        }

        if (IsSide)
        {
            ShowSideRail(foreground);
            return;
        }

        _showing = true;

        if (_dockMode && !ReserveDock())
        {
            // The shell will not hold the edge for this window. A rail that cannot reserve
            // its strip floats instead: reserving desktop space for a window that is not
            // keeping it there is worse than not reserving at all. The request stays in the
            // settings as the user made it, because Windows may hold the edge on the next
            // launch and the choice is still theirs; this window is floating until then.
            _dockMode = false;
            _dock.Release();
        }

        var obscured = foreground is { } app && ShouldHideFor(app);

        if (obscured)
        {
            // Nothing is put on screen while the policy hides the rail. The watcher lifts
            // this when a program that allows the rail comes to the front.
            _obscured = true;
            RecordStartup(foreground, hid: true);
            return;
        }

        RevealRailWindow();
        RecordStartup(foreground, hid: false);

        // The rail is shown collapsed, not after a collapse. With auto-hide on, the idle timer
        // has to start here as well, or the strip only shrinks after the pointer has visited it
        // and left, which on a machine nobody touches means never.
        if (_settings.AutoHide && RetreatsAllowed)
        {
            _autoHideTimer.Start();
        }
    }

    /// <summary>Shows the rail window for the first time and hands the keyboard back.</summary>
    private void RevealRailWindow()
    {
        var foreground = GetForegroundWindow();

        AppWindow.Show();
        Activate();

        if (foreground != 0 && foreground != _handle && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(foreground);
        }

        _railWindowRevealed = true;
    }

    /// <summary>Records the startup visibility decision for the self-check.</summary>
    /// <param name="foreground">The window that was in front when the rail started.</param>
    /// <param name="hid">Whether the policy hid the rail.</param>
    private void RecordStartup(ForegroundApp? foreground, bool hid)
    {
        _startupExcluded = foreground is { } app
            && AppExclusion.Matches(app.ProcessName, _settings.ExcludedApps);
        _startupHid = hid;
        _startupVisible = VisibleWindowCountForCheck();
    }

    /// <summary>Counts the rail windows that are visible right now.</summary>
    /// <returns>The number of visible rail, card, sheet, tab, hide and details windows.</returns>
    private int VisibleWindowCountForCheck()
    {
        var handles = new[]
        {
            _handle,
            _card.Handle,
            _sheet.Handle,
            _tab.Handle,
            _hideButton.Handle,
            _details.Handle,
        };

        var count = 0;

        foreach (var handle in handles)
        {
            if (handle != 0 && IsWindowVisible(handle))
            {
                count++;
            }
        }

        return count;
    }

    /// <summary>Reports whether any rail window appeared before the foreground policy allowed it.</summary>
    /// <returns>One line the probe reads as the startup visibility verdict.</returns>
    public string StartupForCheck() =>
        "rail-startup=excluded=" + (_startupExcluded ? "yes" : "no")
        + " hidden=" + (_startupHid ? "yes" : "no")
        + " visible=" + _startupVisible.ToString(CultureInfo.InvariantCulture)
        + " resumed=" + (_railWindowRevealed || _railWindowShown ? "yes" : "no");

    /// <summary>Registers the rail with the shell and reserves its strip.</summary>
    /// <returns>True when the strip is reserved.</returns>
    private bool ReserveDock() =>
        _dock.Register(_handle) && _dock.Reserve(_collapsed, _settings.Edge, _area);

    /// <summary>Hides the rail while a fullscreen or excluded program is in front.</summary>
    /// <param name="obscured">Whether it should be out of the way.</param>
    /// <remarks>
    /// A reserved strip never takes part: it is part of the desktop, and stepping aside would
    /// reflow everything behind it. The caller's decision already accounts for that, and this
    /// guard means a stale answer cannot move a reserved rail either.
    /// </remarks>
    public void SetObscured(bool obscured)
    {
        if (_disposed)
        {
            return;
        }

        if (IsSide)
        {
            // A reserved strip is part of the desktop; the caller's decision already leaves it
            // out, and this guard means a stale answer cannot hide it either.
            if (obscured && !RetreatsAllowed)
            {
                return;
            }

            if (obscured)
            {
                if (_side.Suppress(Now))
                {
                    // The next reading belongs to a new run of measurements: the rail was not
                    // showing while the program in front covered it.
                    _history.MarkBreak();
                }
            }
            else if (_side.Resume(Now))
            {
                _history.MarkBreak();
            }

            SyncSide();
            return;
        }

        if (_obscured == obscured || !RetreatsAllowed)
        {
            return;
        }

        _obscured = obscured;

        if (obscured)
        {
            _history.MarkBreak();
            Collapse();
            AppWindow.Hide();
            return;
        }

        // The rail comes back closed and not attended: the pointer is somewhere else, and
        // the figures should be as fresh as the moment they reappear.
        _history.MarkBreak();
        _setAttentive(false);

        if (_railWindowRevealed)
        {
            AppWindow.Show();
        }
        else
        {
            RevealRailWindow();

            if (_settings.AutoHide && RetreatsAllowed)
            {
                _autoHideTimer.Start();
            }
        }

        _sampleNow();
    }

    /// <summary>Whether the rail should stay out of the way for what is in front.</summary>
    /// <param name="app">The foreground program.</param>
    /// <returns>True when the rail should be hidden.</returns>
    public bool ShouldHideFor(ForegroundApp app)
    {
        ArgumentNullException.ThrowIfNull(app);

        // A reserved strip keeps its place even for an excluded program: it is part of the
        // desktop, and hiding it would reflow every window behind it. The exclusion applies
        // to the floating rail, which is the rail the user can actually get out of the way.
        if (!RetreatsAllowed)
        {
            return false;
        }

        // An excluded program wins over the size question: the user said the rail is in the
        // way there, and nothing about that program's size changes the answer.
        if (AppExclusion.Matches(app.ProcessName, _settings.ExcludedApps))
        {
            return true;
        }

        return _settings.HideInFullscreen
            && FullscreenPredicate.IsFullscreen(
                _area,
                app.Left,
                app.Top,
                app.Right,
                app.Bottom,
                app.ClassName);
    }

    /// <summary>Shows a new set of readings.</summary>
    /// <param name="sample">The readings.</param>
    public void Apply(RailSample sample)
    {
        ArgumentNullException.ThrowIfNull(sample);

        if (_disposed)
        {
            return;
        }

        if (DispatcherQueue.HasThreadAccess)
        {
            UpdateCore(sample);
            return;
        }

        _ = QueueUpdate(sample);
    }

    /// <summary>Queues one publication for the dispatcher, guarded against disposal.</summary>
    /// <param name="sample">The readings to draw when the callback runs.</param>
    /// <returns>True when the dispatcher accepted the callback.</returns>
    private bool QueueUpdate(RailSample sample) =>
        DispatcherQueue.TryEnqueue(() =>
        {
            // A reading can arrive after the window was replaced or closed: the sampler is
            // stopped, but the queue may already hold this call. There is no window to draw
            // on by then.
            if (!_disposed)
            {
                UpdateCore(sample);
            }
        });

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _showing = false;

        _closeTimer.Stop();
        _openTimer.Stop();
        _autoHideTimer.Stop();
        _sideTimer.Stop();
        _history.Clear();
        _dock.Dispose();
        _card.Close();
        _sheet.Close();
        _tab.Close();
        _hideButton.Close();
        _details.Close();
        _strip.Children.Clear();
        _gauges.Clear();
        _sideGauges.Clear();
        GC.SuppressFinalize(this);
    }

    private void ConfigureWindow()
    {
        AppWindow.SetPresenter(AppWindowPresenterKind.Overlapped);

        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.SetBorderAndTitleBar(hasBorder: false, hasTitleBar: false);
            presenter.IsResizable = false;
            presenter.IsMaximizable = false;
            presenter.IsMinimizable = false;
            presenter.IsAlwaysOnTop = true;
        }

        _handle = Win32Interop.GetWindowFromWindowId(AppWindow.Id);

        var styles = GetWindowLongPtrW(_handle, GwlExStyle);

        _ = SetWindowLongPtrW(
            _handle,
            GwlExStyle,
            (nint)((long)styles | WsExNoActivate | WsExToolWindow));

        _ = SetWindowPos(
            _handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);

        // A borderless window still has an invisible frame around its content. The strip is
        // laid out against the window's client area, so the window has to be placed with that
        // frame accounted for or the content sits a few pixels inside the edge it was aligned
        // to. RailWindowPlacement measures the frame and corrects for it; nothing here paints it.
        //
        // The window manager drew a one-pixel outline around the window when its frame was
        // extended into the client area. Nothing is drawn there now, and the border colour is
        // turned off as well, so no outline traces the rail.
        var noBorder = DwmwaColorNone;
        _ = DwmSetWindowAttribute(_handle, DwmaBorderColor, ref noBorder, sizeof(int));

        // The card and the sheet belong to the rail. An owner keeps them above the strip, out
        // of the task bar and the task switcher, and destroyed with it.
        _card.Own(_handle);
        _sheet.Own(_handle);
        _tab.Own(_handle);
        _hideButton.Own(_handle);
        _details.Own(_handle);

        _ = SetWindowSubclass(_handle, _subclass, 1, 0);
    }

    private void Place()
    {
        if (IsSide)
        {
            PlaceSide();
            return;
        }

        // While a strip is reserved, the shell's work area no longer includes this rail, so
        // reading it again would move the strip inward by its own width and shorten it by its
        // own height. The area captured before the reservation is kept for as long as the
        // strip is held; a floating rail reads the area afresh every time.
        if (!(_dockMode && _showing))
        {
            RefreshArea();
        }

        var count = Math.Max(_gauges.Count, 4) + 1;

        _collapsed = RailGeometry.Collapse(_settings.Edge, _settings.FullEdge, _area, count);
        _expanded = RailGeometry.Expand(_settings.Edge, _settings.FullEdge, _area, count);

        // A gauge appearing or disappearing changes how much of the edge the strip needs,
        // so the reservation has to grow or shrink with it. A refused change means part of
        // the edge has gone to something else, and the rail floats rather than covering it.
        var fellBack = false;

        if (_dockMode && _showing && !_dock.Reserve(_collapsed, _settings.Edge, _area))
        {
            _dockMode = false;
            _dock.Release();
            fellBack = true;

            // The area kept while docked is the one from before the reservation. Now that the
            // strip is free again the desktop is a different size, and placing the floating
            // rail on the old one would put it under whatever took the strip.
            RefreshArea();

            _collapsed = RailGeometry.Collapse(_settings.Edge, _settings.FullEdge, _area, count);
            _expanded = RailGeometry.Expand(_settings.Edge, _settings.FullEdge, _area, count);
        }

        ApplySurface();

        // The strip window is the strip at every moment, so opening a card no longer resizes
        // it. A card or sheet that is already open is measured again because the layout it was
        // placed against has just been worked out afresh, and a display change moves both.
        if (_card.IsOpen)
        {
            RefreshCard();
            PlaceCard();
        }

        if (_sheet.IsOpen)
        {
            PlaceSheet();
        }

        ShowCollapsed();

        if (fellBack)
        {
            ModeChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>Reads the work area of the display the rail belongs on.</summary>
    private void RefreshArea()
    {
        if (_areaForCheck is { } check)
        {
            _area = check;
            return;
        }

        var displays = RailDisplays.Read();
        var index = RailDisplaySelection.SelectIndex(displays, _settings.DisplayDeviceName);

        if (displays.Count > 0)
        {
            _area = displays[Math.Clamp(index, 0, displays.Count - 1)];
        }
    }

    private void ApplySurface()
    {
        var topEdge = _settings.Edge == RailEdge.Top;
        var bleed = EdgeBleedDips;

        _strip.Orientation = topEdge ? Orientation.Horizontal : Orientation.Vertical;
        _strip.HorizontalAlignment = topEdge
            ? HorizontalAlignment.Left
            : HorizontalAlignment.Center;
        _strip.VerticalAlignment = VerticalAlignment.Center;

        // Gauges butt up against each other and are centred in their own slot. The card for a
        // gauge is placed from the same slot, so a gap here would put every card after the
        // first one slightly out of line with the ring above it.
        _strip.Spacing = 0;

        // The strip is drawn a little past the screen edge so its corners on that edge fall
        // off the screen. The content is inset by the same amount on the side that is off the
        // screen, so the gauges stay centred in the part the user can see.
        _strip.Margin = _settings.Edge switch
        {
            RailEdge.Right => new Thickness(0, 0, bleed, 0),
            RailEdge.Left => new Thickness(bleed, 0, 0, 0),
            _ => new Thickness(bleed + WindowPaddingDips, bleed, bleed, 0),
        };

        RebuildSheet();
    }

    private void ShowCollapsed()
    {
        Show(_collapsed);

        _autoHidden = false;
    }

    /// <summary>Marks the rail as in use while a card or the sheet is open.</summary>
    /// <remarks>
    /// The strip window is the strip at every moment now, so there is nothing to widen. What
    /// used to be the "expanded" state is the rail asking the sampler for fresh figures because
    /// somebody is reading it.
    /// </remarks>
    private void ShowExpanded() => _setAttentive(true);

    /// <summary>Places the window for a layout and sizes the strip to it.</summary>
    /// <param name="layout">The rectangle the window takes.</param>
    private void Show(RailLayout layout)
    {
        PlaceWindow(WindowRectFor(layout));

        SurfaceRect(layout);
    }

    /// <summary>The window sides that run past the screen edge, in DIPs.</summary>
    /// <returns>Left, right and top bleed; the bottom edge never bleeds.</returns>
    /// <remarks>
    /// The bleed is there so the corners on the screen edge fall outside it. It is kept only
    /// where the work area reaches the monitor edge. Where the work area is inset, a taskbar or
    /// another appbar owns the strip between them, and growing the rail into it would draw the
    /// rail over that. There is no off-screen to reach there, so the bleed is dropped on that
    /// side and the corners stay rounded against whatever is beside the rail instead.
    /// </remarks>
    private (double Left, double Right, double Top) Bleed()
    {
        var (left, right, top) = _settings.Edge switch
        {
            RailEdge.Left => ((double)EdgeBleedDips, 0d, 0d),
            RailEdge.Right => (0d, (double)EdgeBleedDips, 0d),
            _ => ((double)EdgeBleedDips, (double)EdgeBleedDips, (double)EdgeBleedDips),
        };

        var inset = BleedInset();

        // A fraction of a DIP is rounding, not a taskbar: only a real inset drops the bleed.
        const double Occupied = 0.5;

        return (
            inset.Left > Occupied ? 0 : left,
            inset.Right > Occupied ? 0 : right,
            inset.Top > Occupied ? 0 : top);
    }

    /// <summary>How far the work area is inset from the monitor edge, in DIPs.</summary>
    private (double Left, double Right, double Top) BleedInset()
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;

        try
        {
            var display = DisplayArea.GetFromRect(
                new RectInt32(_area.X, _area.Y, Math.Max(_area.Width, 1), Math.Max(_area.Height, 1)),
                DisplayAreaFallback.Nearest);

            var monitor = display.OuterBounds;

            return (
                Math.Max(0, (_area.X - monitor.X) / scale),
                Math.Max(0, ((monitor.X + monitor.Width) - (_area.X + _area.Width)) / scale),
                Math.Max(0, (_area.Y - monitor.Y) / scale));
        }
        catch (Exception exception) when (exception is not OutOfMemoryException)
        {
            // Without the monitor's own rectangle the inset is unknown. Treating it as zero
            // keeps the bleed the rail always had; the only cost is drawing over a taskbar on
            // the same edge, which is the rarer case, and this is logged rather than hidden.
            Debug.WriteLine("rail: monitor bounds unavailable: " + exception.Message);

            return (0, 0, 0);
        }
    }

    /// <summary>Grows a layout by the part of it that is meant to be off the screen.</summary>
    /// <param name="layout">The visible rectangle the layout describes.</param>
    /// <returns>The rectangle to give the window manager.</returns>
    private RectInt32 WindowRectFor(RailLayout layout)
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var (left, right, top) = Bleed();
        var leftPixels = Pixels(left, scale);
        var rightPixels = Pixels(right, scale);
        var topPixels = Pixels(top, scale);

        return new RectInt32(
            layout.X - leftPixels,
            layout.Y - topPixels,
            layout.Width + leftPixels + rightPixels,
            layout.Height + topPixels);
    }

    /// <summary>
    /// Places the window so its client area is exactly the rectangle asked for.
    /// </summary>
    /// <param name="target">The client rectangle the rail is drawn in, in physical pixels.</param>
    private void PlaceWindow(RectInt32 target) =>
        RailWindowPlacement.PlaceClient(AppWindow, _handle, target);

    /// <summary>Sizes and places the strip inside the window for a layout.</summary>
    /// <param name="layout">The visible rectangle the rail takes.</param>
    private void SurfaceRect(RailLayout layout)
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var (leftBleed, rightBleed, topBleed) = Bleed();

        // The window is the strip, so it is exactly the strip's size plus the part that is
        // meant to fall past the screen edge. The strip is drawn over the whole of it and its
        // content is inset by the bleed, so the gauges stay centred in the part that is seen.
        PlaceStrip(
            (layout.Width / scale) + leftBleed + rightBleed,
            (layout.Height / scale) + topBleed);
    }

    /// <summary>Sizes the strip to the window it is drawn in.</summary>
    /// <param name="width">Width of the window, in DIPs.</param>
    /// <param name="height">Height of the window, in DIPs.</param>
    private void PlaceStrip(double width, double height)
    {
        StripSurface.Width = width;
        StripSurface.Height = height;

        Canvas.SetLeft(StripSurface, 0);
        Canvas.SetTop(StripSurface, 0);
    }

    /// <summary>Measures the card, sizes its window and places it beside its gauge.</summary>
    /// <remarks>
    /// The card window is sized to the card's own content, so the height comes from the text
    /// that was just built rather than from a fixed slot. The card keeps the width of a card and
    /// is clamped inside the work area, so a rail near the bottom of the screen shows its last
    /// card above the edge instead of past it.
    /// </remarks>
    private void PlaceCard()
    {
        if (_interaction.HoveredGauge is not { } index)
        {
            _card.Hide();
            return;
        }

        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var room = Math.Max(1, (_area.Height / scale) - (2 * WindowPaddingDips));
        var widthDips = Math.Min(CardWidthDips, Math.Max(1, _area.Width / scale));
        var height = _card.MeasureContent(widthDips, MinimumCardHeightDips, room);
        var bounds = RailGeometry.CardBounds(
            _expanded,
            _area,
            index,
            (int)Math.Ceiling(height),
            widthDips);

        _card.Place(bounds);
    }

    /// <summary>Measures the control sheet, sizes its window and places it beside the strip.</summary>
    private void PlaceSheet()
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var room = Math.Max(1, (_area.Height / scale) - (2 * WindowPaddingDips));
        var widthDips = Math.Min(SheetWidthDips, Math.Max(1, _area.Width / scale));
        var height = _sheet.MeasureContent(widthDips, MinimumSheetHeightDips, room);

        // The sheet hangs from the same corner a card does: beside the strip on a side rail and
        // below it on the top one. The shared geometry bounds its width to the work area before
        // placing it, so a narrow screen narrows the sheet instead of hanging it past an edge.
        _sheet.Place(RailGeometry.SheetBounds(
            _settings.Edge,
            _expanded,
            _area,
            (int)Math.Ceiling(height),
            widthDips));
    }

    private static int Pixels(double dips, double scale) =>
        (int)Math.Round(dips * scale, MidpointRounding.AwayFromZero);

    private void RebuildStrip()
    {
        _strip.Children.Clear();
        _gauges.Clear();

        AddGauge(Gauge.Cpu, "CPU", "Processor use");
        AddGauge(Gauge.Gpu, "GPU", "Graphics use");
        AddGauge(Gauge.Memory, "RAM", "Memory use; click to clean");
        AddGauge(Gauge.Disk, "DISK", "Disk activity");

        _strip.Children.Add(CreateChevron());
    }

    private void AddGauge(Gauge key, string label, string accessibleName)
    {
        _strip.Children.Add(CreateGauge(key, label, accessibleName).Root);
    }

    /// <summary>Builds a gauge that reports the pointer to this window.</summary>
    /// <param name="key">Which reading the gauge shows.</param>
    /// <param name="label">The short name under the ring.</param>
    /// <param name="accessibleName">What a screen reader should say for it.</param>
    /// <returns>The gauge, already added to the window's list.</returns>
    private RailGauge CreateGauge(Gauge key, string label, string accessibleName)
    {
        var gauge = new RailGauge(
            label,
            accessibleName,
            _settings.Edge == RailEdge.Top,
            key == Gauge.Battery);

        gauge.ApplyTheme(Ink());

        gauge.Root.PointerEntered += (_, _) => EnterGauge(key);
        gauge.Root.PointerExited += (_, _) =>
        {
            _openTimer.Stop();
            _interaction.PointerLeftGauge();
            _closeTimer.Start();
        };

        if (key == Gauge.Memory)
        {
            gauge.Root.PointerPressed += (_, args) =>
            {
                var point = args.GetCurrentPoint(gauge.Root);

                if (point.Properties.IsLeftButtonPressed)
                {
                    args.Handled = true;
                    TriggerClean();
                }
            };
        }

        _gauges.Add((key, gauge));

        return gauge;
    }

    private void EnsureGaugesFor(RailSample sample)
    {
        var needsBattery = sample.Battery is not null;
        var needsMedia = sample.Media is not null;

        var hasBattery = _gauges.Any(entry => entry.Key == Gauge.Battery);
        var hasMedia = _gauges.Any(entry => entry.Key == Gauge.Media);

        if (needsBattery == hasBattery && needsMedia == hasMedia)
        {
            return;
        }

        if (needsBattery && !hasBattery)
        {
            // The battery and media gauges sit after the four that are always there, and
            // before the chevron, so the order never changes under the user's pointer.
            var index = _strip.Children.Count - 1;
            _strip.Children.Insert(
                Math.Max(index, 0),
                CreateGauge(Gauge.Battery, "BAT", "Battery").Root);
        }

        if (needsMedia && !hasMedia)
        {
            var index = _strip.Children.Count - 1;
            _strip.Children.Insert(
                Math.Max(index, 0),
                CreateGauge(Gauge.Media, "PLAY", "Now playing").Root);
        }

        if (!needsBattery && hasBattery)
        {
            RemoveGauge(Gauge.Battery);
        }

        if (!needsMedia && hasMedia)
        {
            RemoveGauge(Gauge.Media);
        }

        Place();
    }

    private void RemoveGauge(Gauge key)
    {
        var index = _gauges.FindIndex(candidate => candidate.Key == key);

        if (index < 0)
        {
            return;
        }

        _strip.Children.Remove(_gauges[index].View.Root);
        _gauges.RemoveAt(index);
    }

    /// <summary>Builds the chevron that opens the control sheet.</summary>
    /// <returns>The slot the chevron occupies on the strip.</returns>
    private Grid CreateChevron()
    {
        var grey = Windows.UI.Color.FromArgb(0xFF, 0x80, 0x80, 0x80);

        // The chevron is its own control, not a transparent patch on the strip. It carries a
        // visible fill and a hairline of its own, and the slot around it leaves a gap, so it
        // reads as a button that opens something rather than as the end of the rail.
        var chevron = new Button
        {
            Width = 30,
            Height = 30,
            Padding = new Thickness(0),
            CornerRadius = new CornerRadius(8),
            BorderThickness = new Thickness(1),
            BorderBrush = new SolidColorBrush(Colour(SwatchStroke, grey)),
            Background = new SolidColorBrush(Colour(SwatchControl, grey)),
            Content = new FontIcon
            {
                Glyph = "\uE70D",
                FontSize = 12,
            },
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        _chevron = chevron;

        chevron.Click += (_, _) => ToggleSheet();

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(chevron, "Rail controls");

        // The chevron takes one slot of its own. The strip's height is worked out from its
        // slots, so a button that was not in a slot would push the last gauge out of the
        // window it is drawn in. The slot is the size of a widget on the edge in use: a top
        // rail's bar is shorter than a side rail's widget, and a side-sized slot would be
        // clipped by it.
        var topEdge = _settings.Edge == RailEdge.Top;

        var slot = new Grid
        {
            Width = topEdge ? TopWidgetWidthDips : 32,
            Height = topEdge ? TopHeightDips : WidgetHeightDips,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        slot.Children.Add(chevron);

        // The slot is what the strip holds; the button inside it takes the click.
        return slot;
    }

    private void ToggleSheet()
    {
        if (_interaction.Surface == RailSurface.Sheet)
        {
            CloseSheet();
            return;
        }

        _interaction.ChevronClicked();
        _card.Hide();
        RebuildSheet();
        ShowExpanded();
        PlaceSheet();
        _sheet.Show();
        _autoHideTimer.Stop();
    }

    private void CloseSheet()
    {
        _sheet.Hide();
        _interaction.Dismissed();

        if (_interaction.Surface == RailSurface.Expanded && _interaction.HoveredGauge.HasValue)
        {
            RefreshCard();
            PlaceCard();
            _card.Show();
        }
        else if (_interaction.Surface == RailSurface.Collapsed)
        {
            // The sheet was opened from the strip and nothing is underneath it. Waiting for
            // the pointer to leave would leave the sheet on screen for a rail that is no longer
            // open, so the rail collapses now, not on the next pointer event.
            Collapse();
        }
        else
        {
            _closeTimer.Start();
        }
    }

    private void RebuildSheet()
    {
        _sheet.Panel.Children.Clear();
        _sheet.Panel.Padding = new Thickness(10);
        _sheet.Panel.Spacing = 4;

        // The sheet is three actions beside the rail. A heading that repeats where the sheet
        // came from costs height on a rail that is meant to be short, so there is none.
        _sheet.Panel.Children.Add(SheetButton(EdgeLabel() + " - change", CycleEdge));
        _sheet.Panel.Children.Add(SheetButton("Settings", _openSettings));
        _sheet.Panel.Children.Add(SheetButton("Exit", _exit));
    }

    private string EdgeLabel() => _settings.Edge switch
    {
        RailEdge.Left => "Left edge",
        RailEdge.Top => "Top edge",
        _ => "Right edge",
    };

    private async void CycleEdge()
    {
        var next = _settings.Edge switch
        {
            RailEdge.Right => RailEdge.Top,
            RailEdge.Top => RailEdge.Left,
            _ => RailEdge.Right,
        };

        await _changeEdge(next).ConfigureAwait(true);
    }

    private static Button SheetButton(string text, Action action)
    {
        var button = new Button
        {
            Content = text,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Left,
            MinHeight = 38,
            Padding = new Thickness(12, 0, 10, 0),
            CornerRadius = new CornerRadius(8),
            BorderThickness = new Thickness(0),
            Background = new SolidColorBrush(Colors.Transparent),
            FontSize = 14,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        };

        button.Click += (_, _) => action();

        return button;
    }

    private void EnterGauge(Gauge key)
    {
        var index = _gauges.FindIndex(entry => entry.Key == key);

        _interaction.PointerEnteredGauge(index, _gauges.Count);
        _closeTimer.Stop();
        _autoHideTimer.Stop();
        _setAttentive(true);

        if (_sheet.IsOpen)
        {
            return;
        }

        if (_card.IsOpen)
        {
            // A card is already open: switching gauges is one movement, not a close and a
            // wait for the same delay again, and the card that is on screen is moved and
            // redrawn rather than closed and reopened.
            RefreshCard();
            PlaceCard();
            return;
        }

        // The card appears after a moment on the gauge, not the instant the pointer touches
        // the strip: a pointer crossing the edge of the screen on its way somewhere else is
        // not asking to read the machine.
        _openTimer.Start();
    }

    private void OnOpenTimerTick(object? sender, object args)
    {
        _openTimer.Stop();

        if (_disposed
            || _sheet.IsOpen
            || _interaction.Surface != RailSurface.Expanded
            || !_interaction.IsOnGauge
            || _interaction.HoveredGauge is null)
        {
            return;
        }

        ShowExpanded();
        RefreshCard();
        PlaceCard();
        _card.Show();
    }

    private void OnCloseTimerTick(object? sender, object args)
    {
        _closeTimer.Stop();

        if (!_interaction.ShouldCollapse)
        {
            return;
        }

        Collapse();
    }

    private void Collapse()
    {
        _openTimer.Stop();
        _interaction.Collapse();
        _card.Hide();
        _sheet.Hide();
        ShowCollapsed();
        _setAttentive(false);
        ReleaseKeyboard();

        if (_settings.AutoHide && RetreatsAllowed && !_pointerInside)
        {
            _autoHideTimer.Start();
        }
    }

    private void OnAutoHideTick(object? sender, object args)
    {
        _autoHideTimer.Stop();

        if (!_settings.AutoHide
            || !RetreatsAllowed
            || _pointerInside
            || _interaction.Surface != RailSurface.Collapsed)
        {
            return;
        }

        HideToStrip();
    }

    private void HideToStrip()
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var strip = Pixels(StripDips, scale);

        var visible = _settings.Edge switch
        {
            RailEdge.Top => new RectInt32(_collapsed.X, _collapsed.Y, _collapsed.Width, strip),
            RailEdge.Right => new RectInt32(
                _collapsed.X + _collapsed.Width - strip,
                _collapsed.Y,
                strip,
                _collapsed.Height),
            _ => new RectInt32(_collapsed.X, _collapsed.Y, strip, _collapsed.Height),
        };

        _autoHidden = true;
        ShowVisible(visible, scale);
    }

    /// <summary>Places the window around a visible rectangle, bleed included.</summary>
    /// <param name="visible">The part of the rail that stays on the screen, in pixels.</param>
    /// <param name="scale">Pixels per DIP.</param>
    private void ShowVisible(RectInt32 visible, double scale)
    {
        var (leftBleed, rightBleed, topBleed) = Bleed();
        var leftPixels = Pixels(leftBleed, scale);
        var rightPixels = Pixels(rightBleed, scale);
        var topPixels = Pixels(topBleed, scale);

        var window = new RectInt32(
            visible.X - leftPixels,
            visible.Y - topPixels,
            visible.Width + leftPixels + rightPixels,
            visible.Height + topPixels);

        PlaceWindow(window);

        PlaceStrip(window.Width / scale, window.Height / scale);
    }

    private void OnRootPointerEntered(object sender, PointerRoutedEventArgs args)
    {
        if (IsSide)
        {
            if (_side.Visibility == RailVisibility.Handle)
            {
                _side.EnterHandle(Now);
            }
            else
            {
                _side.EnterStrip(Now);
            }

            SyncSide();
            return;
        }

        _pointerInside = true;
        _autoHideTimer.Stop();

        if (_autoHidden)
        {
            ShowCollapsed();
            _setAttentive(true);
        }
    }

    private void OnRootPointerExited(object sender, PointerRoutedEventArgs args)
    {
        if (IsSide)
        {
            if (_side.Visibility == RailVisibility.Handle)
            {
                _side.LeaveHandle();
            }
            else
            {
                _side.LeaveStrip(Now);
            }

            SyncSide();
            return;
        }

        _pointerInside = false;
        _openTimer.Stop();

        if (_interaction.Surface == RailSurface.Collapsed)
        {
            _setAttentive(false);

            if (_settings.AutoHide && RetreatsAllowed)
            {
                _autoHideTimer.Start();
            }

            return;
        }

        _closeTimer.Start();
    }

    private void OnRootPointerPressed(object sender, PointerRoutedEventArgs args)
    {
        if (IsSide)
        {
            SidePointerPressed(args);
            return;
        }

        var point = args.GetCurrentPoint(Root);

        if (point.Properties.IsMiddleButtonPressed)
        {
            args.Handled = true;
            TriggerClean();
        }
    }

    private void OnRootPointerMoved(object sender, PointerRoutedEventArgs args)
    {
        if (!IsSide || !_pressNeutral)
        {
            return;
        }

        var point = args.GetCurrentPoint(Root);

        if (!point.Properties.IsLeftButtonPressed)
        {
            return;
        }

        var cursor = CursorPosition();
        var delta = cursor.Y - _pressScreenY;

        if (_side.MovePress(delta / Scale()))
        {
            PreviewSideDrag(delta);
        }
    }

    private void OnRootPointerReleased(object sender, PointerRoutedEventArgs args)
    {
        if (!IsSide)
        {
            return;
        }

        _pressItem = null;
        FlushPendingSideSample();

        if (!_pressNeutral)
        {
            // The scroll view owned this gesture. A pan, a scrollbar drag or a wheel between
            // press and release is not a clean and not a rail move.
            return;
        }

        // Releasing capture raises CaptureLost. The press is finished here, so that handler
        // must not read the release as a lost gesture and cancel the position being saved.
        _pressNeutral = false;
        Root.ReleasePointerCapture(args.Pointer);

        var dragged = _side.Dragging;
        var onHandle = _side.Visibility == RailVisibility.Handle;
        var revealed = _side.ReleasePress(Now, onHandle);

        if (revealed || !dragged)
        {
            SyncSide();
            return;
        }

        _ = SaveSidePositionAsync();
    }

    private void OnRootPointerCaptureLost(object sender, PointerRoutedEventArgs args)
    {
        if (!IsSide)
        {
            return;
        }

        _pressItem = null;
        FlushPendingSideSample();

        if (!_pressNeutral)
        {
            return;
        }

        _pressNeutral = false;
        _side.CancelPress();
        Place();
    }

    private void OnRootKeyDown(object sender, KeyRoutedEventArgs args)
    {
        if (args.Key != VirtualKey.Escape)
        {
            return;
        }

        if (IsSide)
        {
            args.Handled = true;

            if (_pressNeutral)
            {
                _pressNeutral = false;
                _side.CancelPress();
                Place();
                return;
            }

            CloseSideActions();
            return;
        }

        if (_sheet.IsOpen)
        {
            args.Handled = true;
            CloseSheet();
        }
    }

    private void TriggerClean()
    {
        if (IsCleaning || _disposed)
        {
            return;
        }

        IsCleaning = true;
        _cleansStarted++;

        // A running cleanup is not a reason to retreat: the rail that started it is the one
        // the figures change on, and hiding it mid-run would hide the result.
        if (IsSide)
        {
            _side.SetCleaning(true, Now);
        }

        _cleanNow();
    }

    /// <summary>Records that a cleanup the rail started has finished.</summary>
    public void CleanFinished()
    {
        IsCleaning = false;

        if (IsSide)
        {
            _side.SetCleaning(false, Now);
            SyncSide();

            if (_side.Panel == RailPanel.HoverCard)
            {
                RefreshSideCard();
            }
        }
        else
        {
            RefreshCard();
        }

        // The figures behind the ring are the reason the cleanup was run; asking for one
        // reading now shows what it did instead of waiting for the next tick.
        _sampleNow();
    }

    private void UpdateCore(RailSample sample)
    {
        // The wall clock is observed here and on the side timer, on the dispatcher, so a clock
        // that stepped backward is seen even when no sample is due. History is written from
        // this one thread and only while the rail is enabled. A reset discards the history and
        // asks for a reading on the new timeline rather than waiting for the next cadence.
        var reset = _history.ObserveWallClock(DateTimeOffset.Now, _captureWatermark());
        _history.Add(sample);

        _last = sample;
        _updates++;

        if (reset)
        {
            _sampleNow();
        }

        if (IsSide)
        {
            UpdateSide(sample);
            return;
        }

        EnsureGaugesFor(sample);

        foreach (var (key, view) in _gauges)
        {
            view.Show(PercentFor(key, sample));
        }

        if (_card.IsOpen)
        {
            RefreshCard();
        }
    }

    private static double? PercentFor(Gauge key, RailSample sample) => key switch
    {
        Gauge.Cpu => sample.Cpu.Total.Percent,
        Gauge.Gpu => sample.Gpu.Total.Percent,
        Gauge.Memory => sample.Memory.TotalPhysicalBytes == 0
            ? null
            : sample.Memory.UsedPhysicalBytes * 100.0 / sample.Memory.TotalPhysicalBytes,
        Gauge.Disk => sample.Disk.Activity.Percent,
        Gauge.Battery => sample.Battery?.Percent,
        Gauge.Media => null,
        _ => null,
    };

    private void RefreshCard()
    {
        if (_last is not { } sample || _interaction.HoveredGauge is not { } index)
        {
            ClearCard();
            return;
        }

        if (index < 0 || index >= _gauges.Count)
        {
            ClearCard();
            return;
        }

        _ = FillCard(_gauges[index].Key, sample);

        // The card is a window sized to this content, so a changed figure can change its
        // height. Placing it from here keeps the window and the text that justifies its size
        // in step, and a card whose text did not change is not measured again at all.
        PlaceCard();
    }

    /// <summary>Fills the card for one reading, and says whether its content changed.</summary>
    /// <param name="key">The reading.</param>
    /// <param name="sample">The readings the card describes.</param>
    /// <returns>True when the card was rebuilt.</returns>
    private bool FillCard(Gauge key, RailSample sample)
    {
        var title = TitleFor(key);
        var headline = HeadlineFor(key, sample);
        var lines = LinesFor(key, sample);

        // A card is redrawn from every reading, twice a second while it is open. Clearing it
        // each time takes the controls out from under the pointer and drops the focus the
        // sheet handed them; the same text is not a reason to draw it again.
        var signature = key + "\u001f" + title + "\u001f" + headline;

        foreach (var line in lines)
        {
            signature += "\u001f" + line;
        }

        if (signature == _cardSignature && _card.Panel.Children.Count > 0)
        {
            return false;
        }

        _cardSignature = signature;
        _sideCardBuilt = false;
        _sideCardItem = null;
        _card.Panel.Children.Clear();
        _card.Panel.Padding = new Thickness(14, 12, 14, 12);
        _card.Panel.Spacing = 6;

        _card.Panel.Children.Add(new TextBlock
        {
            Text = title,
            FontSize = 14,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });

        _card.Panel.Children.Add(new TextBlock
        {
            Text = headline,
            FontSize = 22,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Margin = new Thickness(0, 0, 0, 2),
        });

        foreach (var line in lines)
        {
            _card.Panel.Children.Add(new TextBlock
            {
                Text = line,
                TextWrapping = TextWrapping.Wrap,
                FontSize = 13,
                Opacity = 0.85,
            });
        }

        if (key == Gauge.Media)
        {
            AddMediaControls();
        }

        return true;
    }

    private void ClearCard()
    {
        _cardSignature = null;
        _sideCardBuilt = false;
        _sideCardItem = null;

        if (_card.Panel.Children.Count > 0)
        {
            _card.Panel.Children.Clear();
        }
    }

    /// <summary>Fills the compact card that belongs to one side-strip reading.</summary>
    /// <param name="item">The reading the card describes.</param>
    /// <param name="sample">The observation to draw from.</param>
    /// <returns>True when the card's size may have changed and needs measuring again.</returns>
    /// <remarks>
    /// The three blocks are created once per reading and then only have their text replaced,
    /// which is what keeps a control under the pointer attached while samples arrive. The
    /// figure and its supporting line come from the core formatter, so both are decided by a
    /// tested rule rather than by this method.
    /// </remarks>
    private bool FillSideCard(RailItem item, RailSample sample)
    {
        var title = TitleFor(KeyFor(item));
        var headline = RailCardText.Headline(item, sample);
        var line = RailCardText.Line(item, sample);
        var rebuilt = !_sideCardBuilt || _sideCardItem != item;

        if (rebuilt)
        {
            _sideCardBuilt = true;
            _sideCardItem = item;

            // The signature belongs to the top card's content; a side card replacing it
            // means the next top card must be drawn again rather than trusted.
            _cardSignature = null;

            _card.Panel.Children.Clear();
            _card.Panel.Padding = new Thickness(
                SideCardPaddingDips,
                SideCardPaddingDips,
                SideCardPaddingDips,
                SideCardPaddingDips);
            _card.Panel.Spacing = SideCardSpacingDips;

            if (_sideCardTitleRow.Children.Count == 0)
            {
                _sideCardMark.Background = _sideCardMarkBrush;
                _sideCardTitleRow.Children.Add(_sideCardMark);
                _sideCardTitleRow.Children.Add(_sideCardTitle);
            }

            _card.Panel.Children.Add(_sideCardTitleRow);
            _card.Panel.Children.Add(_sideCardHeadline);
            _card.Panel.Children.Add(_sideCardLine);
            _card.Panel.Children.Add(_sideCardDetails);
        }

        SetText(_sideCardTitle, title);
        SetText(_sideCardHeadline, headline);

        // The marker is the reading's own colour on this card's surface, or nothing when the
        // theme's colours are the answer. It is repainted on every refresh so a palette change
        // reaches a card that is already open.
        if (_palette.Card(item) is { } mark)
        {
            _sideCardMarkBrush.Color = mark;
            _sideCardMark.Visibility = Visibility.Visible;
        }
        else
        {
            _sideCardMark.Visibility = Visibility.Collapsed;
        }

        var shown = line is { Length: > 0 };

        if (!shown)
        {
            _card.Panel.Children.Remove(_sideCardLine);
        }
        else if (!_card.Panel.Children.Contains(_sideCardLine))
        {
            _card.Panel.Children.Add(_sideCardLine);
        }

        SetText(_sideCardLine, shown ? line! : string.Empty);
        _sideCardLine.Visibility = shown ? Visibility.Visible : Visibility.Collapsed;

        var sizeChanged = rebuilt || shown != _sideCardLineShown;

        _sideCardLineShown = shown;

        return sizeChanged;
    }

    /// <summary>Replaces a block's text only when it has actually changed.</summary>
    private static void SetText(TextBlock block, string text)
    {
        if (!string.Equals(block.Text, text, StringComparison.Ordinal))
        {
            block.Text = text;
        }
    }

    private void AddMediaControls()
    {
        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 8,
            Margin = new Thickness(0, 6, 0, 0),
        };

        row.Children.Add(MediaButton("\uE892", "Previous track", () => _mediaPrevious?.Invoke()));
        row.Children.Add(MediaButton("\uE768", "Play or pause", () => _mediaToggle?.Invoke()));
        row.Children.Add(MediaButton("\uE893", "Next track", () => _mediaNext?.Invoke()));

        _card.Panel.Children.Add(row);
    }

    private static Button MediaButton(string glyph, string name, Action action)
    {
        var button = new Button
        {
            Width = 34,
            Height = 30,
            Padding = new Thickness(0),
            CornerRadius = new CornerRadius(6),
            BorderThickness = new Thickness(0),
            Background = new SolidColorBrush(Colors.Transparent),
            Content = new FontIcon { Glyph = glyph, FontSize = 14 },
        };

        button.Click += (_, _) => action();
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(button, name);

        return button;
    }

    private Action? _mediaToggle;
    private Action? _mediaNext;
    private Action? _mediaPrevious;

    /// <summary>Supplies the media commands the card's buttons use.</summary>
    /// <param name="toggle">Play or pause.</param>
    /// <param name="next">Next track.</param>
    /// <param name="previous">Previous track.</param>
    public void SetMediaCommands(Action toggle, Action next, Action previous)
    {
        _mediaToggle = toggle;
        _mediaNext = next;
        _mediaPrevious = previous;
    }

    private static string TitleFor(Gauge key) => key switch
    {
        Gauge.Media => "Now playing",
        _ => RailItemText.Name(ItemFor(key)),
    };

    /// <summary>The reading a gauge belongs to.</summary>
    private static RailItem ItemFor(Gauge key) => key switch
    {
        Gauge.Cpu => RailItem.Cpu,
        Gauge.Gpu => RailItem.Gpu,
        Gauge.Memory => RailItem.Memory,
        Gauge.Disk => RailItem.Disk,
        _ => RailItem.Battery,
    };

    private static string HeadlineFor(Gauge key, RailSample sample) => key switch
    {
        Gauge.Cpu => Text(sample.Cpu.Total),
        Gauge.Gpu => Text(sample.Gpu.Total),
        Gauge.Memory => sample.Memory.TotalPhysicalBytes == 0
            ? "—"
            : MetricFormat.Percent(
                sample.Memory.UsedPhysicalBytes * 100.0 / sample.Memory.TotalPhysicalBytes),
        Gauge.Disk => Text(sample.Disk.Activity),
        Gauge.Battery => sample.Battery?.Percent is { } percent ? percent + "%" : "—",
        _ => sample.Media?.Title ?? "—",
    };

    private static string Text(MetricReading reading) =>
        reading.Percent is { } percent ? MetricFormat.Percent(percent) : "—";

    private static List<string> LinesFor(Gauge key, RailSample sample)
    {
        switch (key)
        {
            case Gauge.Cpu:
                var lines = new List<string>();

                if (sample.Cpu.Total.UnavailableReason is { } cpuReason)
                {
                    lines.Add(cpuReason);
                }

                if (sample.Cpu.Cores.Count > 0)
                {
                    lines.Add(sample.Cpu.Cores.Count + " logical processors");
                }

                if (sample.Cpu.PerformanceShare is { } share)
                {
                    lines.Add((int)Math.Round(share * 100) + "% performance cores");
                }

                return lines;

            case Gauge.Gpu:
                var gpu = new List<string>();

                if (sample.Gpu.Total.UnavailableReason is { } gpuReason)
                {
                    gpu.Add(gpuReason);
                }

                foreach (var adapter in sample.Gpu.Adapters)
                {
                    gpu.Add(adapter.Name + " — " + MetricFormat.Percent(adapter.Percent));
                }

                if (sample.Gpu.DedicatedUsedBytes is { } used)
                {
                    gpu.Add("Dedicated memory " + MetricFormat.Bytes(used));
                }

                return gpu;

            case Gauge.Memory:
                return
                [
                    MetricFormat.Bytes(sample.Memory.UsedPhysicalBytes)
                        + " of "
                        + MetricFormat.Bytes(sample.Memory.TotalPhysicalBytes)
                        + " in use",
                    MetricFormat.Bytes(sample.Memory.AvailablePhysicalBytes) + " available",
                ];

            case Gauge.Disk:
                var disk = new List<string>();

                if (sample.Disk.Activity.UnavailableReason is { } diskReason)
                {
                    disk.Add(diskReason);
                }

                disk.Add("Read " + MetricFormat.BytesPerSecond(sample.Disk.ReadBytesPerSecond));
                disk.Add("Write " + MetricFormat.BytesPerSecond(sample.Disk.WriteBytesPerSecond));

                foreach (var volume in sample.Disk.Volumes)
                {
                    disk.Add(
                        volume.Name
                        + " — "
                        + (int)Math.Round(volume.PercentUsed)
                        + "% used of "
                        + MetricFormat.Bytes(volume.TotalBytes));
                }

                return disk;

            case Gauge.Battery:
                if (sample.Battery is not { } battery)
                {
                    return ["No battery on this machine"];
                }

                return
                [
                    battery.Charging ? "Charging" : "On battery",
                    battery.Remaining is { } remaining
                        ? MetricFormat.Duration(remaining) + " remaining"
                        : "Time remaining is unknown",
                ];

            default:
                if (sample.Media is not { } media)
                {
                    return ["Nothing is playing"];
                }

                return
                [
                    media.Artist ?? "Unknown artist",
                    media.AlbumTitle ?? string.Empty,
                    MetricFormat.Duration(media.Position)
                        + " / "
                        + MetricFormat.Duration(media.Duration),
                ];
        }
    }

    // ---------------------------------------------------------------------------------
    // The side rail
    //
    // Everything below runs only when the rail is on the left or right edge. A saved top
    // rail keeps the window it has always had: the same strip, the same chevron, the same
    // sheet, and the same centred placement. The two paths share the window, the gauges and
    // the card formatting, and never run at the same time.
    // ---------------------------------------------------------------------------------

    /// <summary>Whether the rail is drawn as a side rail rather than the old top bar.</summary>
    private bool IsSide => _settings.Edge != RailEdge.Top;

    /// <summary>Milliseconds from an arbitrary start, for the side rail's deadlines.</summary>
    private static long Now => Environment.TickCount64;

    /// <summary>The monitor's pixels per DIP, never zero.</summary>
    private double Scale() => _area.Scale <= 0 ? 1 : _area.Scale;

    /// <summary>The text scale the side rail lays out for, where 1 is 100%.</summary>
    private double TextScale
    {
        get
        {
            var scale = _textScaleForCheck > 1
                ? _textScaleForCheck
                : RailPalette.SystemTextScale();

            return double.IsFinite(scale) ? Math.Clamp(scale, 1d, 3d) : 1d;
        }
    }

    /// <summary>Puts the compact block's timings into the interaction state.</summary>
    private void ApplySideOptions()
    {
        var compact = _settings.Compact;

        _side.RevealDelayMs = compact.RevealDelayMs;
        _side.AutoHideEnabled = _settings.AutoHide;
        _side.AutoHideDelayMs = compact.AutoHideDelayMs;
        _side.CardCloseDelayMs = compact.CardCloseDelayMs;

        // The two waits the compact block does not expose yet have the values the handoff
        // gives them: a card opens after a short rest, and an actions bubble the pointer has
        // left survives long enough to cross the gap back into the tab.
        _side.GaugeDwellMs = 180;
        _side.ActionsCloseDelayMs = 650;
    }

    /// <summary>Applies a settings change to the live rail without rebuilding it.</summary>
    /// <param name="settings">The rail settings now in force.</param>
    /// <remarks>
    /// Moving the rail along its edge, changing its reveal delay or reordering its readings
    /// are edits a user makes while looking at it. Stopping the sampler and destroying the
    /// windows for one of those would make the strip vanish and reappear, and would release
    /// a reservation the user asked for.
    /// </remarks>
    public void ApplySettings(RailSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);

        var previous = _settings.Compact;
        _settings = settings.Sanitized();

        if (!IsSide)
        {
            return;
        }

        // A colour change is not a reason to rebuild the strip: the rows and their order are
        // the same, and the only thing that moved is the paint they carry.
        ApplySideColors();

        ApplySideOptions();
        var previousEligible = _sideEligible;
        var previousStart = _sideStart;
        RefreshSideEligible();
        _previewPercent = _settings.Compact.PositionPercent;

        // A battery that came or went changes the rows without changing any saved value, so
        // the strip is rebuilt when the eligible list moves as well as when the settings do.
        if (!SameSideContent(previous, _settings.Compact)
            || !previousEligible.SequenceEqual(_sideEligible))
        {
            BuildSideStrip(previousEligible, previousStart);
        }

        Place();
    }

    /// <summary>Repaints the strip and any open side card after a colour change.</summary>
    /// <remarks>
    /// The palette is resolved against the surfaces again because a theme and a colour can
    /// change together: a pick that passed on the dark panel has to be lifted afresh on the
    /// light one, and a rail that reused the old resolved colour would draw it too faint.
    /// </remarks>
    private void ApplySideColors()
    {
        _palette = ResolvePalette();

        var ink = Ink();

        foreach (var entry in _sideGauges)
        {
            entry.View.ApplyTheme(ink);
            entry.View.ShowAccent(_palette.Strip(entry.Item));
        }

        if (_last is not null && _side.Panel == RailPanel.HoverCard)
        {
            RefreshSideCard();
        }

        if (_last is { } detailSample
            && _side.Panel == RailPanel.Details
            && _side.PanelItem is { } detailItem)
        {
            RefreshSideDetails(detailSample, detailItem);
        }
    }

    /// <summary>Whether two compact blocks draw the same rows in the same order.</summary>
    private static bool SameSideContent(RailCompactSettings left, RailCompactSettings right) =>
        left.Density == right.Density
        && left.Order.SequenceEqual(right.Order)
        && left.EnabledItems.OrderBy(item => item).SequenceEqual(right.EnabledItems.OrderBy(item => item));

    /// <summary>Takes the readings the strip can show from the settings and the last sample.</summary>
    private void RefreshSideEligible() =>
        _sideEligible = _settings.Compact.GetEligibleItems(_last?.Battery is not null);

    /// <summary>Builds the two surfaces the side strip swaps between.</summary>
    private void BuildSideSurface()
    {
        _strip.Orientation = Orientation.Vertical;
        _strip.Spacing = 0;

        _scroller.Content = _strip;
        _scroller.HorizontalScrollMode = ScrollingScrollMode.Disabled;
        _scroller.HorizontalScrollBarVisibility = ScrollingScrollBarVisibility.Hidden;
        _scroller.VerticalScrollMode = ScrollingScrollMode.Enabled;
        _scroller.VerticalScrollBarVisibility = ScrollingScrollBarVisibility.Hidden;
        _scroller.ZoomMode = ScrollingZoomMode.Disabled;
        _scroller.IsTabStop = false;
        _scroller.HorizontalAlignment = HorizontalAlignment.Left;
        _scroller.VerticalAlignment = VerticalAlignment.Top;
        _scroller.ViewChanged += (_, _) => OnSideViewChanged();
        _scroller.LayoutUpdated += (_, _) => ApplyPendingStart();

        _handleBar.CornerRadius = new CornerRadius(7);
        _handleBar.BorderThickness = new Thickness(1);
        _handleBar.Child = new FontIcon { Glyph = "\uE712", FontSize = 10 };
        _handleBar.HorizontalAlignment = HorizontalAlignment.Stretch;
        _handleBar.VerticalAlignment = VerticalAlignment.Stretch;

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(_handleView, "Show rail");

        _handleView.HorizontalAlignment = HorizontalAlignment.Left;
        _handleView.VerticalAlignment = VerticalAlignment.Top;
        _handleView.Children.Add(_handleBar);

        StripSurface.Children.Add(_handleView);
        StripSurface.Children.Add(_scroller);
    }

    /// <summary>Builds one gauge per eligible reading, in the saved order.</summary>
    /// <param name="previous">The readings before a change, when there was a change.</param>
    /// <param name="previousStart">The index that was at the top before the change.</param>
    private void BuildSideStrip(IReadOnlyList<RailItem>? previous = null, int previousStart = -1)
    {
        var before = previous ?? _sideEligible;
        var start = previous is null ? _sideStart : previousStart;
        var anchor = start >= 0 && start < before.Count
            ? before[start]
            : before.Count > 0 ? before[0] : (RailItem?)null;

        _strip.Children.Clear();
        _sideGauges.Clear();

        var metrics = RailGauge.ForDensity(_settings.Compact.Density, TextScale);

        _strip.Width = metrics.SlotWidth;

        foreach (var item in _sideEligible)
        {
            var gauge = new RailGauge(
                LabelForItem(item),
                NameForItem(item),
                metrics,
                item == RailItem.Battery);

            gauge.ApplyTheme(Ink());
            gauge.ShowAccent(_palette.Strip(item));

            var view = gauge.Root;
            var key = item;

            view.PointerEntered += (_, _) => EnterSideGauge(key);
            view.PointerExited += (_, _) => LeaveSideGauge();
            view.PointerPressed += (_, args) => SideGaugePressed(key, args);
            view.PointerReleased += (_, args) => SideGaugeReleased(key, args);

            _strip.Children.Add(view);
            _sideGauges.Add((key, gauge));
        }

        // The strip keeps the reading that was at the top of the viewport. A reading that has
        // gone takes the next surviving one in the old order with it, so a battery appearing
        // or going away does not scroll the rail somewhere the user did not ask for.
        var next = ResolveSideStart(before, start, anchor);

        _sideStart = next;
        _pagingTarget = next;
        _pendingStart = next;
        _sideBuilt = true;
        _cardLayout = null;
        ApplyPendingStart();
    }

    /// <summary>Works out which reading sits at the top after the list changed.</summary>
    /// <param name="previous">The readings the strip held before the change.</param>
    /// <param name="previousStart">The index that was at the top.</param>
    /// <param name="anchor">The reading that was at the top, when there was one.</param>
    /// <returns>The index that should be at the top now.</returns>
    private int ResolveSideStart(
        IReadOnlyList<RailItem> previous,
        int previousStart,
        RailItem? anchor)
    {
        var index = anchor is { } item ? IndexOfRow(item) : -1;

        if (index < 0)
        {
            for (var at = previousStart + 1; at < previous.Count && index < 0; at++)
            {
                index = IndexOfRow(previous[at]);
            }

            for (var at = previousStart - 1; at >= 0 && index < 0; at--)
            {
                index = IndexOfRow(previous[at]);
            }
        }

        if (index < 0)
        {
            index = 0;
        }

        return Math.Clamp(index, 0, SideMaxStart);
    }

    /// <summary>The gauge labels a side strip uses.</summary>
    private static string LabelForItem(RailItem item) => item switch
    {
        RailItem.Cpu => "CPU",
        RailItem.Gpu => "GPU",
        RailItem.Memory => "RAM",
        RailItem.Disk => "DISK",
        _ => "BAT",
    };

    /// <summary>What a screen reader says for each side-strip reading.</summary>
    private static string NameForItem(RailItem item) => item switch
    {
        RailItem.Cpu => "Processor use",
        RailItem.Gpu => "Graphics use",
        RailItem.Memory => "Memory use; click to clean",
        RailItem.Disk => "Disk activity",
        _ => "Battery",
    };

    /// <summary>The legacy gauge a reading is drawn as.</summary>
    private static Gauge KeyFor(RailItem item) => item switch
    {
        RailItem.Cpu => Gauge.Cpu,
        RailItem.Gpu => Gauge.Gpu,
        RailItem.Memory => Gauge.Memory,
        RailItem.Disk => Gauge.Disk,
        _ => Gauge.Battery,
    };

    /// <summary>The reading a row shows, in the percent the gauges draw.</summary>
    private static double? PercentFor(RailItem item, RailSample sample) => item switch
    {
        RailItem.Cpu => sample.Cpu.Total.Percent,
        RailItem.Gpu => sample.Gpu.Total.Percent,
        RailItem.Memory => sample.Memory.TotalPhysicalBytes == 0
            ? null
            : sample.Memory.UsedPhysicalBytes * 100.0 / sample.Memory.TotalPhysicalBytes,
        RailItem.Disk => sample.Disk.Activity.Percent,
        RailItem.Battery => sample.Battery?.Percent,
        _ => null,
    };

    /// <summary>Shows a new set of readings on the side strip.</summary>
    private void UpdateSide(RailSample sample)
    {
        var eligible = _settings.Compact.GetEligibleItems(sample.Battery is not null);

        if (!eligible.SequenceEqual(_sideEligible))
        {
            // A list that changes while the strip is being scrolled or dragged would move the
            // rows out from under the pointer holding one. The values still refresh, and the
            // tree waits for the gesture to end; the last reading is kept so nothing is lost.
            if (_side.Scrolling || _userScrolling || _side.Dragging)
            {
                foreach (var (item, view) in _sideGauges)
                {
                    view.Show(PercentFor(item, sample));
                }

                _pendingSideSample = sample;
                return;
            }

            var previous = _sideEligible;
            var previousStart = _sideStart;

            // A reading that is no longer eligible cannot keep its larger panel open. It is
            // closed before the rows are rebuilt, so the panel never describes a row the
            // returned strip does not hold.
            if (_side.Panel == RailPanel.Details
                && _side.PanelItem is { } openDetail
                && !eligible.Contains(openDetail))
            {
                _side.CloseDetails(Now);
            }

            _sideEligible = eligible;
            BuildSideStrip(previous, previousStart);
            Place();
            return;
        }

        foreach (var (item, view) in _sideGauges)
        {
            view.Show(PercentFor(item, sample));
        }

        // A reading that has gone away cannot keep a panel open: a battery that was removed
        // leaves nothing for its card or its larger panel to describe.
        if (_side.PanelItem is { } open && !eligible.Contains(open))
        {
            _side.LeaveGauge(Now);
            _side.LeaveCard(Now);

            if (_side.Panel == RailPanel.Details)
            {
                _side.CloseDetails(Now);
            }
        }

        SyncSide();
    }

    /// <summary>Builds the small actions tab under the strip.</summary>
    private void BuildTab()
    {
        var button = SideControl("\uE712", "Rail controls");

        button.Click += (_, _) =>
        {
            if (_side.Panel == RailPanel.Actions)
            {
                CloseSideActions();
                return;
            }

            OpenSideActions(keyboard: false);
        };

        _tab.Panel.Children.Add(button);
    }

    /// <summary>Builds the instant-hide button under the tab.</summary>
    private void BuildHideButton()
    {
        var button = SideControl("\uE711", "Hide rail");

        button.Click += (_, _) =>
        {
            if (_side.Hide(Now))
            {
                SyncSide();
            }
        };

        _hideButton.Panel.Children.Add(button);
    }

    /// <summary>Builds the larger reading panel once, empty.</summary>
    /// <remarks>
    /// The heading and its Close are a fixed row outside the scrolling body, so a panel with
    /// a hundred processor tiles or a long volume list still has a reachable Close. The
    /// content itself is one view that replaces its text as readings arrive.
    /// </remarks>
    private void BuildSideDetails()
    {
        _details.ShowSections();
        _details.SectionHeader.Padding = new Thickness(
            SideDetailPaddingDips,
            10,
            SideDetailPaddingDips,
            6);
        _details.SectionBody.Spacing = 8;

        _detailsHeader.ColumnDefinitions.Add(
            new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        _detailsHeader.ColumnDefinitions.Add(
            new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(_detailsTitle, 0);
        Grid.SetColumn(_detailsClose, 1);
        _detailsHeader.Children.Add(_detailsTitle);
        _detailsHeader.Children.Add(_detailsClose);
        _details.SectionHeader.Children.Add(_detailsHeader);
        _details.SectionBody.Children.Add(_detailView.Body);

        _detailsClose.Click += (_, _) => CloseSideDetails();
        _details.KeyDown += OnDetailsKeyDown;
    }

    /// <summary>Opens the larger panel for one reading.</summary>
    /// <param name="item">The reading to describe.</param>
    /// <param name="keyboard">Whether the request came from the keyboard path.</param>
    private void OpenSideDetails(RailItem item, bool keyboard)
    {
        if (!IsSide || _last is null || !_side.OpenDetails(Now, item))
        {
            return;
        }

        _detailOverride = null;
        SyncSide();

        if (keyboard && _side.Panel == RailPanel.Details)
        {
            _details.BeginKeyboard();
            _ = _detailsClose.Focus(FocusState.Programmatic);
        }

        _sideForeground = GetForegroundWindow();
    }

    /// <summary>Closes the larger panel and hands any keyboard it took back.</summary>
    private void CloseSideDetails()
    {
        if (!IsSide || _side.Panel != RailPanel.Details)
        {
            return;
        }

        // The keyboard is handed back before the panel is hidden: a window that is already
        // hidden is not the foreground and has nothing to return.
        _details.EndKeyboard();
        _detailOverride = null;
        _sideForeground = 0;
        _side.CloseDetails(Now);
        SyncSide();
    }

    /// <summary>Closes the larger panel when Escape is pressed while it has the keyboard.</summary>
    private void OnDetailsKeyDown(object? sender, KeyRoutedEventArgs args)
    {
        if (args.Key != VirtualKey.Escape)
        {
            return;
        }

        args.Handled = true;
        CloseSideDetails();
    }

    /// <summary>Fills and places the larger panel for one reading.</summary>
    /// <param name="sample">The observation the panel describes.</param>
    /// <param name="item">The reading.</param>
    /// <param name="layout">The side rail the panel belongs to, or null for the current one.</param>
    private void RefreshSideDetails(
        RailSample sample,
        RailItem item,
        RailSideLayout? layout = null)
    {
        var active = layout ?? _sideLayout;

        if (active is null || _side.PanelItem is not { } shown)
        {
            _detailsFallback = false;
            _details.Hide();
            return;
        }

        var fallback = !TryPopUpWidth(
            active.Strip,
            active.Strip.X <= _area.X,
            RailGeometry.CardGapDips,
            SideDetailWidthDips,
            MinimumSideDetailWidthDips,
            out var widthDips,
            out var widthPixels,
            out var gapPixels);

        if (fallback)
        {
            // The explicit details panel keeps its heading and Close reachable and scrolls its
            // body, so it can use the whole work area when the inward strip is too narrow.
            widthDips = Math.Max(1, _area.Width / Math.Max(1, Scale()));
            widthPixels = _area.Width;
            gapPixels = 0;
        }

        _detailsFallback = fallback;

        var draw = _detailOverride ?? sample;
        var ink = Ink().Text;
        var colour = _palette.Card(shown) ?? _palette.NeutralSeries ?? ink;

        _detailView.Show(
            RailDetailText.Build(shown, draw),
            _history.GetSeries(shown, draw.CapturedAt),
            draw.CapturedAt,
            colour,
            ink);

        if (_textScaleForCheck > 1)
        {
            _details.ScaleTextForCheck(_textScaleForCheck, _detailsTextOriginals);
        }

        _detailView.SetContentWidth(
            Math.Max(1, widthDips - (2 * SideDetailPaddingDips)),
            TextScale);

        SetText(_detailsTitle, RailItemText.Name(shown));

        if (!PlaceSideDetails(active, widthDips, widthPixels, gapPixels, fallback))
        {
            _detailsFallback = false;
            _details.Hide();
            return;
        }

        _details.Show();
    }

    /// <summary>Works out how wide a pop-up may be on the inward side of its anchor.</summary>
    /// <param name="anchor">The strip or tab the pop-up opens beside.</param>
    /// <param name="onLeft">Whether the rail is attached to the left edge.</param>
    /// <param name="gapDips">The gap between the anchor and the pop-up, in DIPs.</param>
    /// <param name="desiredDips">The design width, in DIPs.</param>
    /// <param name="minimumDips">The narrowest usable width, in DIPs.</param>
    /// <param name="widthDips">The width the pop-up may take, in DIPs.</param>
    /// <param name="widthPixels">That width in physical pixels.</param>
    /// <param name="gapPixels">The gap in physical pixels.</param>
    /// <returns>True when a usable width fits without covering the anchor.</returns>
    private bool TryPopUpWidth(
        RailLayout anchor,
        bool onLeft,
        double gapDips,
        double desiredDips,
        double minimumDips,
        out double widthDips,
        out int widthPixels,
        out int gapPixels)
    {
        var scale = Math.Max(1, Scale());
        var gap = Pixels(gapDips * TextScale, scale);
        var roomPixels = onLeft
            ? (_area.X + _area.Width) - (anchor.X + anchor.Width + gap)
            : (anchor.X - gap) - _area.X;
        var roomDips = roomPixels / scale;
        var width = Math.Floor(Math.Min(desiredDips, roomDips));

        widthDips = 0;
        widthPixels = 0;
        gapPixels = gap;

        if (!(width >= minimumDips) || roomPixels <= 0)
        {
            return false;
        }

        widthDips = width;
        widthPixels = Math.Min(roomPixels, Math.Max(1, Pixels(width, scale)));

        return widthPixels > 0;
    }

    /// <summary>Measures and places the larger panel inward from the strip.</summary>
    /// <param name="layout">The side rail the panel belongs to.</param>
    /// <param name="widthDips">The panel width, in DIPs.</param>
    /// <param name="widthPixels">The panel width, in physical pixels.</param>
    /// <param name="gapPixels">The gap from the strip, in physical pixels.</param>
    /// <param name="fallback">Whether the panel takes the full work area because inward is too narrow.</param>
    /// <returns>True when the panel was placed; false when its reading has no current row.</returns>
    private bool PlaceSideDetails(
        RailSideLayout? layout,
        double widthDips,
        int widthPixels,
        int gapPixels,
        bool fallback)
    {
        if (layout is null || _side.PanelItem is not { } item)
        {
            _details.Hide();
            return false;
        }

        var index = IndexOfRow(item);

        if (index < 0)
        {
            _details.Hide();
            return false;
        }

        var scale = Math.Max(1, Scale());
        var room = fallback
            ? Math.Max(1, _area.Height / scale)
            : Math.Max(1, (_area.Height / scale) - (2 * WindowPaddingDips));
        var maximum = Math.Min(SideDetailMaximumHeightDips, room);
        var minimum = Math.Min(SideDetailMinimumHeightDips, maximum);
        var height = _details.MeasureContent(widthDips, minimum, maximum);
        var heightPixels = Math.Min(_area.Height, Pixels(height, scale));

        int x;
        int y;

        if (fallback)
        {
            x = _area.X;
            y = _area.Y;
        }
        else
        {
            // A left rail grows inward towards the middle of the screen, so its panel opens to
            // its right. The width was already narrowed to the room inward of the strip, which is
            // what keeps the panel off the source row instead of clamping it over the strip.
            var onLeft = layout.Strip.X <= _area.X;

            x = onLeft
                ? layout.Strip.X + layout.Strip.Width + gapPixels
                : layout.Strip.X - gapPixels - widthPixels;

            y = layout.Viewport.Y
                + ((Math.Max(index, 0) - _sideStart) * layout.RowPitch);

            x = Math.Clamp(x, _area.X, Math.Max(_area.X, _area.X + _area.Width - widthPixels));
            y = Math.Clamp(y, _area.Y, Math.Max(_area.Y, _area.Y + _area.Height - heightPixels));
        }

        _details.Place(new RailLayout(x, y, widthPixels, heightPixels, Expanded: false, scale));
        return true;
    }

    /// <summary>Fills the actions bubble with every reading the larger panel can describe.</summary>
    /// <remarks>
    /// The list replaces the action rows rather than opening beside them, and it is built from
    /// the same eligible list the strip uses, so its order is the strip's order. A reading that
    /// is not shown cannot be opened.
    /// </remarks>
    private void ShowReadingChooser()
    {
        _sheet.Panel.Children.Clear();
        _sheet.Panel.Padding = new Thickness(10);
        _sheet.Panel.Spacing = 4;

        foreach (var item in _sideEligible)
        {
            _sheet.Panel.Children.Add(
                SheetButton(RailItemText.Name(item), () => ChooseReading(item)));
        }

        _sheet.Panel.Children.Add(SheetButton("Back", () =>
        {
            RebuildActions(_actionsKeyboard);
            SyncSide();
            _sheet.FocusFirst();
        }));

        SyncSide();
        _sheet.FocusFirst();
    }

    /// <summary>Opens one reading from the keyboard list.</summary>
    /// <param name="item">The reading chosen.</param>
    /// <remarks>
    /// The list exists only on the keyboard path, so choosing from it is a keyboard request
    /// even when the build machine refused the foreground handoff to the actions bubble.
    /// </remarks>
    private void ChooseReading(RailItem item) =>
        OpenSideDetails(item, keyboard: _actionsKeyboard);

    /// <summary>One of the strip's small square controls.</summary>
    /// <param name="glyph">The icon on the button.</param>
    /// <param name="name">What a screen reader says for it.</param>
    private Button SideControl(string glyph, string name)
    {
        var zoom = TextScale;
        var button = new Button
        {
            Width = RailGeometry.ControlWidthDips * zoom,
            Height = RailGeometry.ControlHeightDips * zoom,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(0),
            CornerRadius = new CornerRadius(7),
            BorderThickness = new Thickness(1),
            Content = new FontIcon { Glyph = glyph, FontSize = 10 },
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };

        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(button, name);

        return button;
    }

    /// <summary>Opens the actions bubble, optionally taking the keyboard for it.</summary>
    /// <param name="keyboard">Whether this is the deliberate keyboard entry.</param>
    private void OpenSideActions(bool keyboard)
    {
        if (_side.Visibility != RailVisibility.Visible)
        {
            _side.Reveal(Now);
        }

        if (_side.Panel != RailPanel.Actions)
        {
            if (!_side.ToggleActions(Now))
            {
                SyncSide();
                return;
            }

            RebuildActions(keyboard);
        }
        else if (keyboard && !_actionsKeyboard)
        {
            // A bubble opened by the pointer gains the keyboard list when it is deliberately
            // entered from the keyboard, without opening a second surface.
            RebuildActions(keyboard);
        }

        SyncSide();

        if (keyboard)
        {
            _sheet.BeginKeyboard();
            _sheet.FocusFirst();
        }

        _sideForeground = GetForegroundWindow();
    }

    /// <summary>Closes the actions bubble and hands the keyboard back.</summary>
    private void CloseSideActions()
    {
        if (IsSide && _side.Panel != RailPanel.Actions)
        {
            return;
        }

        // The keyboard is given back while the panel is still in front: a window that has
        // already been hidden is no longer the foreground and has nothing to hand over.
        _sheet.EndKeyboard();
        _sideForeground = 0;
        _side.CloseActions(Now);
        SyncSide();
    }

    /// <summary>Fills the actions bubble.</summary>
    /// <param name="keyboard">
    /// Whether this is the deliberate keyboard entry. Only that path offers the list of
    /// readings, because only it can move focus into the larger panel afterwards.
    /// </param>
    private void RebuildActions(bool keyboard)
    {
        _actionsKeyboard = keyboard;
        _sheet.Panel.Children.Clear();
        _sheet.Panel.Padding = new Thickness(10);
        _sheet.Panel.Spacing = 4;
        _pagePrevious = null;
        _pageNext = null;
        _pageLabel = null;

        if (SideMaxStart > 0)
        {
            var pager = new Grid { ColumnSpacing = 4 };
            pager.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            pager.ColumnDefinitions.Add(
                new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            pager.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _pagePrevious = SideControl("\uE70E", "Previous readings");
            _pagePrevious.Click += (_, _) => PageSide(-1);

            _pageNext = SideControl("\uE70D", "Next readings");
            _pageNext.Click += (_, _) => PageSide(1);

            _pageLabel = new TextBlock
            {
                FontSize = 12,
                VerticalAlignment = VerticalAlignment.Center,
                TextAlignment = TextAlignment.Center,
            };

            Grid.SetColumn(_pagePrevious, 0);
            Grid.SetColumn(_pageLabel, 1);
            Grid.SetColumn(_pageNext, 2);

            pager.Children.Add(_pagePrevious);
            pager.Children.Add(_pageLabel);
            pager.Children.Add(_pageNext);
            _sheet.Panel.Children.Add(pager);
        }

        if (keyboard)
        {
            // The larger panel is reachable without a pointer only once it exists, so this
            // row is offered only on the keyboard path and only from the eligible list.
            _sheet.Panel.Children.Add(SheetButton("Reading details", ShowReadingChooser));
        }

        _sheet.Panel.Children.Add(SheetButton("Settings", () =>
        {
            CloseSideActions();
            _openSettings();
        }));

        var music = SheetButton("Music", static () => { });
        music.IsEnabled = false;

        _sheet.Panel.Children.Add(music);
        _sheet.Panel.Children.Add(new TextBlock
        {
            Text = "Coming later",
            FontSize = 11,
            Opacity = 0.7,
            Margin = new Thickness(12, 0, 0, 0),
        });

        _sheet.Panel.Children.Add(SheetButton("Exit", () =>
        {
            CloseSideActions();
            _exit();
        }));

        UpdatePagingControls();
    }

    /// <summary>Shows which readings the viewport is on and which way it can move.</summary>
    private void UpdatePagingControls()
    {
        if (_pageLabel is null || _pagePrevious is null || _pageNext is null)
        {
            return;
        }

        var first = _sideStart + 1;
        var last = _sideStart + RailSideScroll.ShownFrom(
            _sideStart,
            _sideEligible.Count,
            SideVisibleRows);

        _pageLabel.Text = first.ToString(CultureInfo.InvariantCulture)
            + "\u2013" + last.ToString(CultureInfo.InvariantCulture)
            + " of " + _sideEligible.Count.ToString(CultureInfo.InvariantCulture);

        _pagePrevious.IsEnabled = _sideStart > 0;
        _pageNext.IsEnabled = _sideStart < SideMaxStart;
    }

    /// <summary>Records that the pointer entered one of the strip's readings.</summary>
    private void EnterSideGauge(RailItem item)
    {
        _side.EnterGauge(Now, item);
        SyncSide();
    }

    /// <summary>Records that the pointer left the reading it was over.</summary>
    private void LeaveSideGauge()
    {
        _side.LeaveGauge(Now);
        SyncSide();
    }

    /// <summary>Records a press on a reading.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="args">The pointer event.</param>
    private void SideGaugePressed(RailItem item, PointerRoutedEventArgs args)
    {
        var point = args.GetCurrentPoint(Root);

        if (point.Properties.IsMiddleButtonPressed)
        {
            args.Handled = true;
            SideClean();
            return;
        }

        if (!point.Properties.IsLeftButtonPressed)
        {
            return;
        }

        // The press is recorded rather than consumed: the strip's own scroll view still needs
        // it to start a pan. A clean is decided on the release, from a press that matches.
        _snapTarget = null;
        _pressItem = item;
        _pressOffset = _scroller.VerticalOffset;
    }

    /// <summary>Decides whether a release on a reading is a click or the end of a pan.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="args">The pointer event.</param>
    private void SideGaugeReleased(RailItem item, PointerRoutedEventArgs args)
    {
        var matched = _pressItem == item;
        var quiet = Math.Abs(_scroller.VerticalOffset - _pressOffset) < 0.5;
        var visible = IsSideRowFullyVisible(item);

        _pressItem = null;

        if (!matched || !quiet || !visible || item != RailItem.Memory)
        {
            return;
        }

        SideClean();
    }

    /// <summary>Runs the rail's cleanup, unless the strip is moving under the pointer.</summary>
    private void SideClean()
    {
        if (_side.Visibility != RailVisibility.Visible
            || _side.Scrolling
            || _side.Dragging
            || _userScrolling)
        {
            return;
        }

        TriggerClean();
    }

    /// <summary>Records the pointer entering the tab or the Hide button.</summary>
    /// <param name="inActions">Whether it is the tab or actions bubble.</param>
    private void EnterSideControl(bool inActions)
    {
        if (inActions)
        {
            _side.EnterActions(Now);
        }
        else
        {
            _side.EnterStrip(Now);
        }

        SyncSide();
    }

    /// <summary>Records the pointer leaving the tab or the Hide button.</summary>
    /// <param name="inActions">Whether it is the tab or actions bubble.</param>
    private void LeaveSideControl(bool inActions)
    {
        if (inActions)
        {
            _side.LeaveActions(Now);

            // The tab and the bubble are rail surfaces of their own. Leaving them for the
            // desktop is a departure from every surface, so the idle wait is armed here as
            // well; a pointer that lands back on the strip cancels it again on entry. It
            // leaves an open bubble alone, because that is the panel's own grace period.
            _side.LeaveStrip(Now);
        }
        else
        {
            _side.LeaveStrip(Now);
        }

        SyncSide();
    }

    /// <summary>Records a left press that may become a drag.</summary>
    private void SidePointerPressed(PointerRoutedEventArgs args)
    {
        // A press that landed on a reading belongs to that reading and to the strip's own
        // scrolling. The rail's drag starts only from the strip's padding or its handle.
        if (_pressItem is not null)
        {
            return;
        }

        var point = args.GetCurrentPoint(Root);

        if (point.Properties.IsMiddleButtonPressed)
        {
            args.Handled = true;
            SideClean();
            return;
        }

        // A reserved strip is part of the desktop and has nowhere to move to; a press turns
        // into a drag only for a floating rail. Taking the pointer anyway would swallow the
        // clicks of the program underneath it.
        if (!point.Properties.IsLeftButtonPressed || _positionSaving || _side.Docked)
        {
            return;
        }

        _snapTarget = null;
        var fromHandle = _side.Visibility == RailVisibility.Handle;
        var cursor = CursorPosition();

        _pressNeutral = true;
        _pressScreenY = cursor.Y;
        _dragStartY = _sideLayout?.Strip.Y ?? 0;
        _previewPercent = _settings.Compact.PositionPercent;

        _side.Press(Now, fromHandle);

        _ = Root.CapturePointer(args.Pointer);
        args.Handled = true;
    }

    /// <summary>Moves the rail as a drag preview, without saving anything.</summary>
    /// <param name="deltaPixels">How far the pointer has travelled since the press.</param>
    private void PreviewSideDrag(int deltaPixels)
    {
        if (_sideLayout is not { } layout)
        {
            return;
        }

        // The assembly is everything the rail draws: the strip and, unless they sit beside
        // it, the two controls. Its height is what the saved percentage moves it through.
        var bottom = layout.Hide is { } hide ? hide.Y + hide.Height : layout.Tab.Y + layout.Tab.Height;
        var assembly = Math.Max(bottom - layout.Strip.Y, layout.Strip.Height);
        var travel = Math.Max(0, _area.Height - assembly);

        if (travel <= 0)
        {
            return;
        }

        var top = Math.Clamp(_dragStartY + deltaPixels, _area.Y, _area.Y + travel);
        _previewPercent = (int)Math.Round(
            (top - _area.Y) * 100d / travel,
            MidpointRounding.AwayFromZero);

        var preview = _settings with
        {
            Compact = _settings.Compact with { PositionPercent = _previewPercent },
        };

        var moved = RailGeometry.PlaceSide(
            _area,
            preview,
            Math.Max(_sideEligible.Count, 1),
            TextScale,
            ModeInForce);

        if (moved is not null)
        {
            _sideLayout = moved;
            SyncSide();
        }
    }

    /// <summary>Saves the position a drag finished on, if the drag still owns the placement.</summary>
    private async Task SaveSidePositionAsync()
    {
        if (_positionSaving)
        {
            return;
        }

        var percent = _previewPercent;
        var expectedPercent = _settings.Compact.PositionPercent;
        var expectedEdge = _settings.Edge;
        var generation = _placementGeneration;
        _positionSaving = true;

        var saved = false;

        try
        {
            saved = await _changePosition(
                percent,
                expectedPercent,
                expectedEdge,
                () => generation == _placementGeneration).ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // The write failed, so the rail goes back to where it was committed. The error
            // itself is the settings page's to show; the strip only stops pretending.
            Debug.WriteLine("rail: the position was not saved: " + exception.Message);
        }
        finally
        {
            _positionSaving = false;
        }

        if (!saved)
        {
            // A superseded drag is not a placement: drop the preview so the rail shows what
            // is committed rather than where the pointer left it.
            _previewPercent = _settings.Compact.PositionPercent;
        }

        // A successful write has already placed the rail from the new settings. Only a
        // failure, or a drag that was superseded before it could write, still needs the
        // window moved back. A disposed window has no surfaces left to place.
        if (!_disposed && generation == _placementGeneration)
        {
            Place();
        }
    }

    /// <summary>Shows the side rail for the first time.</summary>
    /// <param name="foreground">The window in front when the rail is being started, or null.</param>
    private void ShowSideRail(ForegroundApp? foreground)
    {
        _side.Start(Now, obscured: false, docked: false);
        ApplySideOptions();

        if (!_sideBuilt)
        {
            RefreshSideEligible();
            BuildSideStrip();
        }

        // The strip is worked out before anything is reserved, so the shell is asked for the
        // strip that will actually be drawn and not for one guessed from defaults.
        RefreshArea();
        _sideLayout = ComputeSideLayout();

        if (_dockMode)
        {
            // The strip is offered to the shell as an appbar. A refusal leaves the request in
            // the settings and floats this window, exactly as the top rail does.
            _ = _dock.Register(_handle);

            if (_sideLayout is null || !_dock.Reserve(_sideLayout.Strip, _settings.Edge, _area))
            {
                _dockMode = false;
                _dock.Release();
            }
        }

        // The policy is applied after the reservation attempt because a refused reservation
        // turns the rail into a floating one, where exclusion and fullscreen rules apply.
        var obscured = foreground is { } app && ShouldHideFor(app);
        _side.Start(Now, obscured, docked: _dockMode);

        _showing = true;
        _sideTimer.Start();
        SyncSide();
        RecordStartup(foreground, hid: obscured);

        // The strip appears shown, not after a collapse. With auto-hide on the idle wait has
        // to start here as well, or a machine nobody touches never hides it.
        if (_settings.AutoHide && RetreatsAllowed)
        {
            _side.LeaveStrip(Now);
        }
    }

    /// <summary>Works out the side rail's rectangles for the current settings.</summary>
    private RailSideLayout? ComputeSideLayout() =>
        RailGeometry.PlaceSide(
            _area,
            _settings,
            Math.Max(_sideEligible.Count, 1),
            TextScale,
            ModeInForce);

    /// <summary>Places the side rail from the settings in force.</summary>
    private void PlaceSide()
    {
        // While the strip is reserved the shell's work area no longer includes it, so reading
        // it again would move the rail inward by its own width. The area from before the
        // reservation is kept, exactly as the top rail keeps its own.
        if (!(_dockMode && _railWindowShown))
        {
            RefreshArea();
        }

        _placementGeneration++;
        _sideLayout = ComputeSideLayout();

        if (_sideLayout is null)
        {
            // A work area that cannot hold one row and its controls is not a smaller rail, it
            // is a column of unreadable pixels. The strip stays off until the area changes.
            HideSideSurfaces();
            return;
        }

        if (_dockMode && _railWindowShown && !_dock.Reserve(_sideLayout.Strip, _settings.Edge, _area))
        {
            _dockMode = false;
            _dock.Release();
            _side.SetDocked(false, Now);
            RefreshArea();
            _sideLayout = ComputeSideLayout();

            if (_sideLayout is null)
            {
                HideSideSurfaces();
                return;
            }

            SyncSide();
            ModeChanged?.Invoke(this, EventArgs.Empty);
            return;
        }

        SyncSide();
    }

    /// <summary>Applies the interaction state to every side surface.</summary>
    /// <remarks>
    /// This is the one place that decides what is on screen. Every pointer handler, deadline
    /// and settings change ends here, so the state machine above stays the only thing that
    /// says whether the rail is shown, hidden or obscured.
    /// </remarks>
    private void SyncSide()
    {
        if (_disposed || !IsSide || !_showing)
        {
            return;
        }

        if (_side.TakeSample())
        {
            _sampleNow();
        }

        if (_sideLayout is not { } layout)
        {
            HideSideSurfaces();
            return;
        }

        // A smaller viewport (a lower visible count, a shorter work area) can leave the top
        // row past the end of the list. The viewport moves back to the last full row instead
        // of showing a strip with blank space under its readings.
        if (_sideStart > SideMaxStart)
        {
            _sideStart = SideMaxStart;
            _pagingTarget = _sideStart;
            _pendingStart = _sideStart;
            UpdatePagingControls();
        }

        var visibility = _side.Visibility;
        var stripVisible = visibility == RailVisibility.Visible;
        var rect = visibility == RailVisibility.Handle ? layout.Handle : layout.Strip;

        if (visibility == RailVisibility.Obscured || rect is null)
        {
            HideSideWindow();
        }
        else
        {
            ApplySideSurface(rect, visibility == RailVisibility.Handle);
            ShowSideWindow();
        }

        SetBubble(_tab, stripVisible, layout.Tab);

        if (layout.Hide is { } hide)
        {
            SetBubble(_hideButton, stripVisible, hide);
        }
        else
        {
            _hideButton.Hide();
        }

        if (stripVisible && _side.Panel == RailPanel.HoverCard)
        {
            RefreshSideCard(layout);
        }
        else
        {
            _card.Hide();
            _cardLayout = null;
            _cardPlaced = false;
        }

        if (stripVisible && _side.Panel == RailPanel.Actions)
        {
            if (PlaceSideActions(layout))
            {
                _sheet.Show();
            }
            else
            {
                _sheetFallback = false;
                _sheet.Hide();
            }
        }
        else if (_sheet.IsOpen)
        {
            // An actions bubble that closes on its own (the pointer left, or a deadline came
            // due) may still hold the keyboard from a right click. It is handed back before
            // the window goes away, or the hidden window would keep the foreground.
            _sheet.EndKeyboard();
            _sheet.Hide();
        }
        else
        {
            _sheetFallback = false;
        }

        if (stripVisible
            && _side.Panel == RailPanel.Details
            && _side.PanelItem is { } detailItem
            && _last is { } detailSample)
        {
            RefreshSideDetails(detailSample, detailItem, layout);
        }
        else if (_details.IsOpen)
        {
            if (_side.Panel != RailPanel.Details)
            {
                _details.EndKeyboard();
            }

            _details.Hide();
        }

        if (_side.Panel is not (RailPanel.Actions or RailPanel.Details))
        {
            _sideForeground = 0;
        }

        SetSideAttentive(stripVisible && (_side.PointerInStrip || _side.Panel != RailPanel.None));
    }

    /// <summary>Places and shows or hides one of the strip's small windows.</summary>
    private static void SetBubble(RailBubbleWindow bubble, bool show, RailLayout layout)
    {
        bubble.Place(layout);

        if (show)
        {
            bubble.Show();
        }
        else
        {
            bubble.Hide();
        }
    }

    /// <summary>Moves the strip window to a side rectangle and swaps its content.</summary>
    /// <param name="visible">The visible rectangle, in physical pixels.</param>
    /// <param name="handle">Whether the handle rather than the strip is being drawn.</param>
    private void ApplySideSurface(RailLayout visible, bool handle)
    {
        var scale = Scale();
        var (left, right, top) = Bleed();
        var leftPixels = Pixels(left, scale);
        var rightPixels = Pixels(right, scale);
        var topPixels = Pixels(top, scale);

        var window = new RectInt32(
            visible.X - leftPixels,
            visible.Y - topPixels,
            visible.Width + leftPixels + rightPixels,
            visible.Height + topPixels);

        var widthDips = (visible.Width / scale) + left + right;
        var heightDips = (visible.Height / scale) + top;

        if (SameRect(window, _sideWindow)
            && _sideWidthDips == widthDips
            && _sideHeightDips == heightDips
            && _sideHandleState == handle)
        {
            return;
        }

        _sideWindow = window;
        _sideWidthDips = widthDips;
        _sideHeightDips = heightDips;
        _sideHandleState = handle;

        PlaceWindow(window);

        StripSurface.Width = widthDips;
        StripSurface.Height = heightDips;

        Canvas.SetLeft(StripSurface, 0);
        Canvas.SetTop(StripSurface, 0);

        if (handle)
        {
            _scroller.Visibility = Visibility.Collapsed;
            _handleView.Visibility = Visibility.Visible;

            _handleView.Width = visible.Width / scale;
            _handleView.Height = visible.Height / scale;
            _handleView.Margin = new Thickness(left, top, 0, 0);
            return;
        }

        _handleView.Visibility = Visibility.Collapsed;
        _scroller.Visibility = Visibility.Visible;

        var padDips = RailGeometry.StripPaddingDips * TextScale;
        var viewportWidth = visible.Width / scale;
        var viewportHeight = Math.Max((visible.Height / scale) - (2 * padDips), 0);

        _scroller.Width = viewportWidth;
        _scroller.Height = viewportHeight;
        _scroller.Margin = new Thickness(left, top + padDips, 0, 0);

        // The scroll view owns the offset; the strip sits at the top of its content and never
        // carries a negative margin of its own.
        _strip.Margin = new Thickness(0);

        ApplyPendingStart();
    }

    /// <summary>The distance one row of the strip moves, in DIPs.</summary>
    private double SidePitch =>
        Math.Max(1, RailGeometry.RowPitchDips(_settings.Compact.Density) * TextScale);

    /// <summary>How many readings the viewport shows at once.</summary>
    private int SideVisibleRows =>
        Math.Max(1, _sideLayout?.VisibleRows ?? _settings.Compact.VisibleItemCount);

    /// <summary>The last index at which the viewport can be full.</summary>
    private int SideMaxStart => RailSideScroll.MaxStart(_sideEligible.Count, SideVisibleRows);

    /// <summary>The offset that puts a reading at the top of the viewport.</summary>
    /// <param name="index">The reading's place in the saved order.</param>
    private double SideOffset(int index) =>
        RailSideScroll.Offset(index, SidePitch, _sideEligible.Count, SideVisibleRows);

    /// <summary>Moves the viewport to the row a rebuild or a settings change settled on.</summary>
    private void ApplyPendingStart()
    {
        if (_pendingStart is not { } start
            || !IsSide
            || _scroller.Visibility != Visibility.Visible
            || _pendingQueued)
        {
            return;
        }

        var target = SideOffset(start);

        if (Math.Abs(_scroller.VerticalOffset - target) < 0.5)
        {
            _pendingStart = null;
            return;
        }

        // A scroll asked for from inside a layout pass runs in the next one, so the rows have
        // been measured and the offset has somewhere to go. A queue that refuses the work
        // leaves the move pending rather than pretending it was made.
        _pendingQueued = DispatcherQueue.TryEnqueue(ScrollToPendingStart);
    }

    /// <summary>Applies the move the last rebuild asked for.</summary>
    private void ScrollToPendingStart()
    {
        _pendingQueued = false;

        if (_disposed || _pendingStart is not { } start)
        {
            return;
        }

        var target = SideOffset(start);

        // The content is measured by the pass that runs after the rows are added. A scroll
        // asked for before that has nowhere to go; the next layout pass tries again.
        if (_strip.ActualHeight < target + _scroller.ActualHeight - 0.5)
        {
            return;
        }

        _pendingStart = null;
        _snapTarget = target;
        _snapStartedAt = Now;

        _scroller.ScrollTo(
            0,
            target,
            new ScrollingScrollOptions(ScrollingAnimationMode.Disabled));
    }

    /// <summary>Follows the viewport as it moves under the pointer, the wheel or inertia.</summary>
    private void OnSideViewChanged()
    {
        var offset = _scroller.VerticalOffset;

        // A rebuild that kept a reading at the top owns the viewport until it gets there. The
        // initial layout of new rows reports an offset of zero, and reading that as the user's
        // scroll would throw the kept row away.
        if (_pendingStart is { } pending)
        {
            var pendingTarget = SideOffset(pending);

            if (Math.Abs(offset - pendingTarget) < 0.5)
            {
                _pendingStart = null;
                SettleAt(pending);
            }
            else
            {
                ApplyPendingStart();
            }

            return;
        }

        if (_snapTarget is { } snap)
        {
            // A move this window asked for is not the user's gesture. Settle only when the
            // view has actually arrived; a replaced target simply moves the one to reach.
            if (Math.Abs(offset - snap) < 0.5)
            {
                _snapTarget = null;
                SettleAt(RailSideScroll.Settle(
                    snap,
                    SidePitch,
                    _sideEligible.Count,
                    SideVisibleRows));
            }

            return;
        }

        if (Math.Abs(offset - (_sideStart * SidePitch)) < 0.5)
        {
            return;
        }

        _pendingStart = null;
        _pressItem = null;

        if (!_userScrolling)
        {
            _userScrolling = true;
            _side.ScrollStarted(Now);
        }

        _scrollIdleAt = Now + ScrollSettleMs;
        SyncSide();
    }

    /// <summary>Settles the strip on a row once the gesture and its inertia have stopped.</summary>
    private void SettleSideScroll()
    {
        _userScrolling = false;
        _scrollIdleAt = 0;

        var index = RailSideScroll.Settle(
            _scroller.VerticalOffset,
            SidePitch,
            _sideEligible.Count,
            SideVisibleRows);

        if (Math.Abs(_scroller.VerticalOffset - SideOffset(index)) > 0.5)
        {
            ScrollToRow(index, animate: true);
            return;
        }

        SettleAt(index);
    }

    /// <summary>Takes a row as the top of the viewport and restores the pointer's dwell.</summary>
    /// <param name="index">The row now at the top.</param>
    private void SettleAt(int index)
    {
        _sideStart = Math.Clamp(index, 0, SideMaxStart);
        _pagingTarget = _sideStart;
        _pendingStart = null;

        _side.ScrollSettled();
        FlushPendingSideSample();
        UpdatePagingControls();
        HitTestSideRow();
        SyncSide();
    }

    /// <summary>Moves the viewport to a row, by request rather than by gesture.</summary>
    /// <param name="index">The row to put at the top.</param>
    /// <param name="animate">Whether the move may be animated.</param>
    private void ScrollToRow(int index, bool animate)
    {
        _sideStart = Math.Clamp(index, 0, SideMaxStart);
        _pagingTarget = _sideStart;
        _snapTarget = SideOffset(_sideStart);
        _snapStartedAt = Now;
        _userScrolling = false;
        _scrollIdleAt = 0;

        // The state is told a scroll is under way for the same reason a gesture tells it: a
        // card belongs to a row that is moving, and no card opens until the row has settled.
        _side.ScrollStarted(Now);
        UpdatePagingControls();

        _scroller.ScrollTo(
            0,
            _snapTarget.Value,
            new ScrollingScrollOptions(
                animate ? ScrollingAnimationMode.Auto : ScrollingAnimationMode.Disabled));

        SyncSide();
    }

    /// <summary>Moves the viewport one row towards the start or the end of the list.</summary>
    /// <param name="delta">-1 for the previous reading, 1 for the next.</param>
    private void PageSide(int delta)
    {
        var next = RailSideScroll.Page(
            _pagingTarget,
            delta,
            _sideEligible.Count,
            SideVisibleRows);

        if (next == _pagingTarget)
        {
            return;
        }

        ScrollToRow(next, animate: true);
    }

    /// <summary>Whether a reading is entirely inside the viewport.</summary>
    /// <param name="item">The reading.</param>
    private bool IsSideRowFullyVisible(RailItem item)
    {
        var index = IndexOfRow(item);

        return index >= _sideStart
            && index < _sideStart + RailSideScroll.ShownFrom(
                _sideStart,
                _sideEligible.Count,
                SideVisibleRows);
    }

    /// <summary>Puts a fresh dwell on whatever row the pointer is resting on after a scroll.</summary>
    private void HitTestSideRow()
    {
        if (_sideLayout is not { } layout || _side.Visibility != RailVisibility.Visible)
        {
            return;
        }

        var cursor = CursorPosition();
        var top = layout.Viewport.Y;
        var height = layout.Viewport.Height;

        if (cursor.Y < top || cursor.Y >= top + height)
        {
            return;
        }

        var row = _sideStart + (int)((cursor.Y - top) / Math.Max(1, layout.RowPitch));

        if (row < 0 || row >= _sideEligible.Count)
        {
            return;
        }

        _side.EnterGauge(Now, _sideEligible[row]);
    }

    /// <summary>Applies a reading that arrived while the strip was being scrolled or dragged.</summary>
    private void FlushPendingSideSample()
    {
        if (_pendingSideSample is not { } sample)
        {
            return;
        }

        _pendingSideSample = null;
        UpdateSide(sample);
    }

    /// <summary>Shows the strip window without taking the keyboard.</summary>
    private void ShowSideWindow()
    {
        if (_railWindowShown || _side.Visibility == RailVisibility.Obscured)
        {
            return;
        }

        _railWindowShown = true;

        var foreground = GetForegroundWindow();

        AppWindow.Show();
        Activate();

        if (foreground != 0 && foreground != _handle && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(foreground);
        }
    }

    /// <summary>Takes the strip window off the screen, keeping it ready to return.</summary>
    private void HideSideWindow()
    {
        if (!_railWindowShown)
        {
            return;
        }

        _railWindowShown = false;
        AppWindow.Hide();
    }

    /// <summary>Hides every side surface.</summary>
    private void HideSideSurfaces()
    {
        _sheet.EndKeyboard();
        _details.EndKeyboard();
        HideSideWindow();
        _tab.Hide();
        _hideButton.Hide();
        _card.Hide();
        _sheet.Hide();
        _details.Hide();
        _cardLayout = null;
        _cardPlaced = false;
        _detailsFallback = false;
        _sheetFallback = false;
        _sideForeground = 0;
    }

    /// <summary>Fills and places the hover card for the open reading.</summary>
    /// <param name="layout">The side rail the card belongs to.</param>
    private void RefreshSideCard(RailSideLayout layout)
    {
        if (_last is not { } sample || _side.PanelItem is not { } item)
        {
            _cardPlaced = false;
            _card.Hide();
            return;
        }

        var changed = FillSideCard(item, sample);

        if (changed || !_cardPlaced || !ReferenceEquals(_cardLayout, layout))
        {
            _cardLayout = layout;
            _cardPlaced = PlaceSideCard(layout);
        }

        // A card that could not fit its title, value and width beside the source row is
        // skipped rather than shown at its previous or default rectangle over the strip.
        if (_cardPlaced)
        {
            _card.Show();
        }
        else
        {
            _card.Hide();
        }
    }

    /// <summary>Fills and places the hover card for the reading it is showing.</summary>
    private void RefreshSideCard()
    {
        if (_sideLayout is { } layout)
        {
            RefreshSideCard(layout);
        }
    }

    /// <summary>Measures the card and places it beside the row it describes.</summary>
    /// <param name="layout">The side rail the card belongs to.</param>
    /// <returns>True when the card fits; false when it must be skipped.</returns>
    private bool PlaceSideCard(RailSideLayout layout)
    {
        if (_side.PanelItem is not { } item)
        {
            _card.Hide();
            return false;
        }

        var index = IndexOfRow(item);

        if (index < 0)
        {
            _card.Hide();
            return false;
        }

        if (!TryPopUpWidth(
            layout.Strip,
            layout.Strip.X <= _area.X,
            RailGeometry.CardGapDips,
            SideCardWidthDips,
            MinimumSideCardWidthDips,
            out var widthDips,
            out var widthPixels,
            out var gapPixels))
        {
            _card.Hide();
            return false;
        }

        if (_textScaleForCheck > 1)
        {
            _card.ScaleTextForCheck(_textScaleForCheck, _cardTextOriginals);
        }

        var scale = Math.Max(1, Scale());
        var room = Math.Max(1, (_area.Height / scale) - (2 * WindowPaddingDips));
        var minimum = Math.Min(MinimumSideCardHeightDips, room);
        var height = _card.MeasureContent(widthDips, minimum, room);
        var heightPixels = Math.Min(_area.Height, Pixels(height, scale));

        // A left rail grows towards the middle of the screen, so its card opens to its right.
        var onLeft = layout.Strip.X <= _area.X;

        var x = onLeft
            ? layout.Strip.X + layout.Strip.Width + gapPixels
            : layout.Strip.X - gapPixels - widthPixels;

        var y = layout.Viewport.Y
            + ((Math.Max(index, 0) - _sideStart) * layout.RowPitch);

        x = Math.Clamp(x, _area.X, Math.Max(_area.X, _area.X + _area.Width - widthPixels));
        y = Math.Clamp(y, _area.Y, Math.Max(_area.Y, _area.Y + _area.Height - heightPixels));

        _card.Place(new RailLayout(x, y, widthPixels, heightPixels, Expanded: false, scale));
        return true;
    }

    /// <summary>Measures the actions bubble and places it beside the tab.</summary>
    /// <param name="layout">The side rail the bubble belongs to.</param>
    /// <returns>True when the bubble fits inside the work area.</returns>
    private bool PlaceSideActions(RailSideLayout layout)
    {
        var scale = Math.Max(1, Scale());
        var fallback = !TryPopUpWidth(
            layout.Tab,
            layout.Strip.X <= _area.X,
            RailGeometry.ControlGapDips,
            SheetWidthDips,
            MinimumSheetWidthDips,
            out var widthDips,
            out var widthPixels,
            out var gapPixels);

        if (fallback)
        {
            // The explicit actions bubble is the last way to reach Settings and Exit from the
            // rail, so it uses the whole work area when there is no room beside the tab. Its
            // body scrolls inside the panel and Escape still closes it.
            widthDips = Math.Max(1, _area.Width / scale);
            widthPixels = _area.Width;
            gapPixels = 0;
        }

        _sheetFallback = fallback;

        if (_textScaleForCheck > 1)
        {
            _sheet.ScaleTextForCheck(_textScaleForCheck, _sheetTextOriginals);
        }

        var room = fallback
            ? Math.Max(1, _area.Height / scale)
            : Math.Max(1, (_area.Height / scale) - (2 * WindowPaddingDips));
        var minimum = Math.Min(MinimumSheetHeightDips, room);
        var height = _sheet.MeasureContent(widthDips, minimum, room);
        var heightPixels = Math.Min(_area.Height, Pixels(height, scale));

        int x;
        int y;

        if (fallback)
        {
            x = _area.X;
            y = _area.Y;
        }
        else
        {
            var onLeft = layout.Strip.X <= _area.X;

            x = onLeft
                ? layout.Tab.X + layout.Tab.Width + gapPixels
                : layout.Tab.X - gapPixels - widthPixels;

            y = layout.Tab.Y;

            x = Math.Clamp(x, _area.X, Math.Max(_area.X, _area.X + _area.Width - widthPixels));
            y = Math.Clamp(y, _area.Y, Math.Max(_area.Y, _area.Y + _area.Height - heightPixels));
        }

        _sheet.Place(new RailLayout(x, y, widthPixels, heightPixels, Expanded: false, scale));
        return true;
    }

    /// <summary>Where a reading sits in the saved order, or -1 when it is not shown.</summary>
    /// <param name="item">The reading.</param>
    private int IndexOfRow(RailItem item)
    {
        for (var index = 0; index < _sideEligible.Count; index++)
        {
            if (_sideEligible[index] == item)
            {
                return index;
            }
        }

        return -1;
    }

    /// <summary>Applies a deadline that has come due.</summary>
    private void OnSideTimerTick(object? sender, object args)
    {
        if (_disposed || !IsSide)
        {
            return;
        }

        if (_history.ObserveWallClock(DateTimeOffset.Now, _captureWatermark()))
        {
            // The history was on a timeline that no longer exists. A reading now starts the
            // new one rather than waiting for the next idle tick.
            _sampleNow();
        }

        ObserveSideForeground();

        if (_userScrolling && _scrollIdleAt != 0 && Now >= _scrollIdleAt)
        {
            SettleSideScroll();
        }

        // A move the scroll view never reported back from is not a move. The rows are taken
        // from where the view really is, so the state and the picture agree even if the
        // scroll view dropped the request instead of refusing it.
        if (_snapTarget is not null && !_userScrolling && Now - _snapStartedAt > 750)
        {
            _snapTarget = null;
            SettleAt(RailSideScroll.Settle(
                _scroller.VerticalOffset,
                SidePitch,
                _sideEligible.Count,
                SideVisibleRows));
        }

        if (_side.Advance(Now))
        {
            SyncSide();
        }
    }

    /// <summary>Closes an open panel when another program comes to the front.</summary>
    /// <remarks>
    /// The larger panel stays while the user works beside the rail, but it belongs to the
    /// moment they were using the rail. Once a different program is in front it yields, and
    /// the keyboard it handed back is not restored because that program already has it.
    /// </remarks>
    private void ObserveSideForeground()
    {
        if (_side.Panel is not (RailPanel.Actions or RailPanel.Details))
        {
            _sideForeground = 0;
            return;
        }

        var foreground = GetForegroundWindow();

        if (foreground == 0)
        {
            return;
        }

        if (IsRailWindow(foreground))
        {
            _sideForeground = foreground;
            return;
        }

        if (_sideForeground == 0)
        {
            _sideForeground = foreground;
            return;
        }

        if (foreground == _sideForeground)
        {
            return;
        }

        if (_side.Panel == RailPanel.Details)
        {
            CloseSideDetails();
        }
        else
        {
            CloseSideActions();
        }
    }

    /// <summary>Whether a native handle belongs to one of the rail's own windows.</summary>
    /// <param name="handle">The window handle to test.</param>
    private bool IsRailWindow(nint handle) =>
        handle == _handle
        || handle == _card.Handle
        || handle == _sheet.Handle
        || handle == _tab.Handle
        || handle == _hideButton.Handle
        || handle == _details.Handle;

    /// <summary>Closes the actions bubble when Escape is pressed while it has the keyboard.</summary>
    private void OnSheetKeyDown(object? sender, KeyRoutedEventArgs args)
    {
        if (args.Key != VirtualKey.Escape)
        {
            return;
        }

        args.Handled = true;

        if (IsSide)
        {
            CloseSideActions();
            return;
        }

        CloseSheet();
    }

    /// <summary>Tells the sampler whether the side rail is being looked at.</summary>
    /// <param name="attentive">Whether the strip is hovered or a panel is open.</param>
    private void SetSideAttentive(bool attentive)
    {
        if (_sideAttentive == attentive)
        {
            return;
        }

        _sideAttentive = attentive;
        _setAttentive(attentive);
    }

    /// <summary>Whether two rectangles describe the same place.</summary>
    private static bool SameRect(RectInt32 left, RectInt32 right) =>
        left.X == right.X
        && left.Y == right.Y
        && left.Width == right.Width
        && left.Height == right.Height;

    /// <summary>The pointer's position on the screen, in physical pixels.</summary>
    private static NativePoint CursorPosition() => GetCursorPos(out var point) ? point : default;

    /// <summary>A point in the form the pointer API returns.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint
    {
        /// <summary>Horizontal position.</summary>
        public int X;

        /// <summary>Vertical position.</summary>
        public int Y;
    }

    private nint OnWindowMessage(nint handle, uint message, nint wParam, nint lParam, nuint id, nint data)
    {
        if (message == RailDock.NotifyMessage)
        {
            // The taskbar moved, or another appbar took part of the edge. Ask for the strip
            // again; if the whole of it is no longer free, give the reservation back and
            // float, because the rail must not cover whatever took the space. The other
            // notification codes are not about this strip's position.
            if ((int)wParam == RailDock.PositionChanged
                && _dockMode
                && _showing
                && !_dock.Reapply())
            {
                _dockMode = false;
                _dock.Release();

                if (!_disposed)
                {
                    Place();
                }

                ModeChanged?.Invoke(this, EventArgs.Empty);
            }

            return 0;
        }

        if (message == WmRightButtonDown && IsSide && _showing)
        {
            // Right click is the deliberate keyboard entry to the actions bubble. It is put on
            // the queue so the panel exists and is placed before it is given the keyboard, and
            // the queue is checked because the rail may be gone by the time it runs.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (!_disposed)
                {
                    OpenSideActions(keyboard: true);
                }
            });

            return 0;
        }

        if (message == WmMouseActivate)
        {
            var hitTest = (int)(lParam & 0xFFFF);
            var mouseMessage = (int)((lParam >> 16) & 0xFFFF);

            // The side rail never takes the keyboard from a click. A drag, a clean, the tab and
            // the Hide button all leave whatever the user was working in front of them. The
            // deliberate keyboard entry is a right click, and that hands the keyboard to the
            // actions bubble rather than to the strip, so Escape can give it back.
            if (IsSide)
            {
                return MaNoActivate;
            }

            // A left or right button is deliberate: it is the click that opens the sheet and
            // has to carry the keyboard. A middle click is the clean gesture, and taking the
            // focus away from whatever is being used to free memory is not part of it.
            var deliberate = hitTest == HtClient
                && (mouseMessage == WmLeftButtonDown || mouseMessage == WmRightButtonDown);

            if (!deliberate)
            {
                return MaNoActivate;
            }

            MakeActivatable();

            return MaActivate;
        }

        if (message == WmColourisationChanged || message == WmSettingChange)
        {
            // The accent and the system theme are read rather than stored, and Windows tells a
            // top-level window when either moves. A repaint here keeps a neutral chart line and
            // the high contrast answer current without a settings write or a rail restart.
            var relevant = message == WmColourisationChanged
                || (lParam != 0 && string.Equals(
                    Marshal.PtrToStringUni(lParam),
                    "ImmersiveColorSet",
                    StringComparison.Ordinal));

            if (relevant)
            {
                QueueRestyle();
            }
        }

        if (message == WmPowerBroadcast)
        {
            var powerEvent = (int)wParam;

            if (powerEvent == PbtApmSuspend
                || powerEvent == PbtApmResumeSuspend
                || powerEvent == PbtApmResumeAutomatic)
            {
                // Sleep and wake break the line: no measurement was taken across the gap, and
                // a chart that joined the readings either side would claim one was.
                _history.MarkBreak();

                if (powerEvent != PbtApmSuspend && !_disposed)
                {
                    _sampleNow();
                }
            }
        }

        if (message == WmDisplayChange || message == WmDpiChanged)
        {
            // A monitor was added, removed, rearranged or given a new scale. The work area,
            // the scale and the edge the rail hugs can all change at once, and the geometry
            // worked out at launch is now for a display that is no longer there. The answer is
            // read again and the window placed from it, after the window manager has finished
            // its own handling of the message: re-placing inside the handler would work from
            // the old scale, and the platform may move the window again afterwards.
            DispatcherQueue.TryEnqueue(() =>
            {
                if (!_disposed)
                {
                    Place();
                }
            });
        }

        return DefSubclassProc(handle, message, wParam, lParam);
    }

    /// <summary>
    /// Lets a deliberate click activate the rail so Escape and Tab reach the sheet.
    /// </summary>
    /// <remarks>
    /// <see cref="WsExNoActivate"/> wins over any answer to the activation question: a window
    /// carrying it is never made foreground. Returning <c>MA_ACTIVATE</c> is therefore not
    /// enough on its own, and the style has to come off first. Asking for the foreground
    /// directly is the other half: the user has just pressed a button on this window, so the
    /// process is allowed to claim it. Hover never clicks, so it is still unable to take the
    /// keyboard.
    /// </remarks>
    private void MakeActivatable()
    {
        if (_activatable || _handle == 0)
        {
            return;
        }

        _activatable = true;

        var foreground = GetForegroundWindow();

        if (foreground != 0 && foreground != _handle)
        {
            _previousForeground = foreground;
        }

        SetNoActivate(false);
        _ = SetForegroundWindow(_handle);
    }

    /// <summary>Restores the no-activate style and hands the keyboard back.</summary>
    private void ReleaseKeyboard()
    {
        if (!_activatable || _handle == 0)
        {
            return;
        }

        _activatable = false;
        SetNoActivate(true);

        if (_previousForeground != 0 && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(_previousForeground);
        }

        _previousForeground = 0;
    }

    private void SetNoActivate(bool noActivate)
    {
        var styles = GetWindowLongPtrW(_handle, GwlExStyle);
        var updated = noActivate
            ? (long)styles | WsExNoActivate
            : (long)styles & ~WsExNoActivate;

        _ = SetWindowLongPtrW(_handle, GwlExStyle, (nint)updated);
        _ = SetWindowPos(
            _handle,
            0,
            0,
            0,
            0,
            0,
            SwpNoMove | SwpNoSize | SwpNoZOrder | SwpNoActivate | SwpFrameChanged);
    }

    private enum Gauge
    {
        Cpu,
        Gpu,
        Memory,
        Disk,
        Battery,
        Media,
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate nint SubclassProc(
        nint handle,
        uint message,
        nint wParam,
        nint lParam,
        nuint id,
        nint data);

    [LibraryImport("dwmapi.dll", SetLastError = true)]
    private static partial int DwmSetWindowAttribute(
        nint handle,
        uint attribute,
        ref int value,
        int size);

    [LibraryImport("user32.dll", EntryPoint = "GetWindowLongPtrW", SetLastError = true)]
    private static partial nint GetWindowLongPtrW(nint handle, int index);

    [LibraryImport("user32.dll", EntryPoint = "SetWindowLongPtrW", SetLastError = true)]
    private static partial nint SetWindowLongPtrW(nint handle, int index, nint value);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetWindowPos(
        nint handle,
        nint insertAfter,
        int x,
        int y,
        int width,
        int height,
        uint flags);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetCursorPos(out NativePoint point);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint handle);

    [DllImport("comctl32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetWindowSubclass(
        nint handle,
        SubclassProc procedure,
        nuint id,
        nint data);

    [LibraryImport("comctl32.dll")]
    private static partial nint DefSubclassProc(nint handle, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsWindowVisible(nint handle);

    [LibraryImport("dwmapi.dll", SetLastError = true)]
    private static partial int DwmGetWindowAttribute(nint handle, uint attribute, out int value, int size);
}
