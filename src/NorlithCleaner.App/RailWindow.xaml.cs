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
/// The window is the rail. It is resized rather than animated, so there is one hit area at any
/// moment and the part of it that takes a click is the part that is drawn.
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

    /// <summary>Whether the window is drawn with its dark title bar and backdrop.</summary>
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
    private const int WmDisplayChange = 0x007E;
    private const int WmDpiChanged = 0x02E0;
    private const int WmLeftButtonDown = 0x0201;
    private const int WmRightButtonDown = 0x0204;
    private const int WmMiddleButtonDown = 0x0207;
    private const int MaActivate = 1;
    private const int MaNoActivate = 3;
    private const int HtClient = 1;
    private const int RgnOr = 2;
    private const int RgnWinding = 2;

    private const double CollapsedWidthDips = RailGeometry.CollapsedWidthDips;
    private const double TopHeightDips = RailGeometry.TopHeightDips;
    private const double CardWidthDips = RailGeometry.CardWidthDips;
    private const double CardHeightDips = RailGeometry.CardHeightDips;
    private const double CardGapDips = RailGeometry.CardGapDips;
    private const double WidgetHeightDips = RailGeometry.WidgetHeightDips;
    private const double TopWidgetWidthDips = RailGeometry.TopWidgetWidthDips;
    private const double WindowPaddingDips = RailGeometry.WindowPaddingDips;
    private const double SheetWidthDips = 200;
    private const double SheetHeightDips = 152;
    private const double CardCornerDips = 12;
    private const double StripDips = 6;

    private readonly Action _openSettings;
    private readonly Action _cleanNow;
    private readonly Action _exit;
    private readonly Func<RailEdge, Task> _changeEdge;
    private readonly Action<bool> _setAttentive;
    private readonly Action _sampleNow;
    private readonly RailInteraction _interaction = new();
    private readonly RailDock _dock = new();
    private readonly List<(Gauge Key, RailGauge View)> _gauges = [];
    private readonly DispatcherTimer _closeTimer;
    private readonly DispatcherTimer _openTimer;
    private readonly DispatcherTimer _autoHideTimer;
    private readonly StackPanel _strip = new();
    private readonly StackPanel _cardBody = new();
    private readonly StackPanel _sheetBody = new();
    private readonly SubclassProc _subclass;

    private RailSettings _settings;
    private AppTheme _theme = AppTheme.System;
    private RailMonitorArea _area = new(string.Empty, 0, 0, 1920, 1040, 1);
    private RailLayout _collapsed = new(0, 0, 0, 0, false, 1);
    private RailLayout _expanded = new(0, 0, 0, 0, true, 1);
    private RailSample? _last;
    private nint _handle;
    private string? _cardSignature;
    private Button? _chevron;
    private bool _dockMode;
    private bool _pointerInside;
    private bool _autoHidden;
    private bool _obscured;
    private bool _disposed;
    private bool _showing;
    private bool _activatable;
    private nint _previousForeground;

    /// <summary>Creates the rail window for the given settings.</summary>
    /// <param name="settings">The rail settings in force.</param>
    /// <param name="openSettings">Shows the main window on its Settings page.</param>
    /// <param name="cleanNow">Runs the saved cleanup selection.</param>
    /// <param name="exit">Ends the program.</param>
    /// <param name="changeEdge">Saves a new edge.</param>
    /// <param name="setAttentive">Tells the sampler how often to read.</param>
    /// <param name="sampleNow">Asks the sampler for a reading immediately.</param>
    public RailWindow(
        RailSettings settings,
        Action openSettings,
        Action cleanNow,
        Action exit,
        Func<RailEdge, Task> changeEdge,
        Action<bool> setAttentive,
        Action sampleNow)
    {
        ArgumentNullException.ThrowIfNull(settings);
        ArgumentNullException.ThrowIfNull(openSettings);
        ArgumentNullException.ThrowIfNull(cleanNow);
        ArgumentNullException.ThrowIfNull(exit);
        ArgumentNullException.ThrowIfNull(changeEdge);
        ArgumentNullException.ThrowIfNull(setAttentive);
        ArgumentNullException.ThrowIfNull(sampleNow);

        _settings = settings.Sanitized();
        _dockMode = _settings.Mode == RailMode.Dock;
        _openSettings = openSettings;
        _cleanNow = cleanNow;
        _exit = exit;
        _changeEdge = changeEdge;
        _setAttentive = setAttentive;
        _sampleNow = sampleNow;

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

        ConfigureWindow();

        Root.PointerEntered += OnRootPointerEntered;
        Root.PointerExited += OnRootPointerExited;
        Root.PointerPressed += OnRootPointerPressed;

        CardSurface.Children.Add(_cardBody);
        CardSurface.PointerEntered += (_, _) => _interaction.PointerEnteredCard();
        CardSurface.PointerExited += (_, _) =>
        {
            _interaction.PointerLeftCard();
            _closeTimer.Start();
        };

        SheetSurface.Children.Add(_sheetBody);

        StripSurface.Children.Add(_strip);

        Root.ActualThemeChanged += (_, _) => QueueRestyle();

        RebuildStrip();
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
        // A dispatcher that is shutting down reports false, and then there is nothing left
        // to repaint.
        _ = DispatcherQueue.TryEnqueue(Restyle);
    }

    /// <summary>Repaints the code-built parts in the theme that is now in force.</summary>
    private void Restyle()
    {
        var ink = Ink();

        foreach (var entry in _gauges)
        {
            entry.View.ApplyTheme(ink);
        }

        if (_chevron is not null)
        {
            var grey = Windows.UI.Color.FromArgb(0xFF, 0x80, 0x80, 0x80);
            _chevron.Background = new SolidColorBrush(Colour(SwatchControl, grey));
            _chevron.BorderBrush = new SolidColorBrush(Colour(SwatchStroke, grey));
        }

        // The strip's orientation, margin and sheet buttons do not depend on the theme, so
        // they are built when the layout changes and not from a repaint.
        if (_last is not null && CardSurface.Visibility == Visibility.Visible)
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
    /// Whether the window's composition surface is transparent, so only the surfaces paint.
    /// </summary>
    /// <remarks>
    /// This is the property the fix for the pale panel rests on: with an acrylic or the
    /// platform's own background the space around the strip and card is painted, and with a
    /// transparent surface it is the desktop. The self-check reads it directly, because a
    /// white build desktop cannot tell a near-white blur from a see-through gap by colour.
    /// </remarks>
    public bool BackdropIsTransparent => SystemBackdrop is RailBackdrop { IsTransparent: true };

    /// <summary>Why the window's surface is not transparent, when it is not.</summary>
    /// <remarks>Reported by the self-check so a failed run names the reason, not only the symptom.</remarks>
    public string? BackdropError => (SystemBackdrop as RailBackdrop)?.Error;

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

        foreach (var entry in _gauges)
        {
            if (entry.View.Root.ActualWidth > 0 && entry.View.Root.ActualHeight > 0)
            {
                drawn++;
            }
        }

        return "root=" + Size(Root.ActualWidth, Root.ActualHeight)
            + " strip=" + Size(StripSurface.ActualWidth, StripSurface.ActualHeight)
            + " left=" + Canvas.GetLeft(StripSurface).ToString("0", CultureInfo.InvariantCulture)
            + " gauges=" + drawn.ToString(CultureInfo.InvariantCulture)
            + "/" + _gauges.Count.ToString(CultureInfo.InvariantCulture)
            + " card=" + (CardSurface.Visibility == Visibility.Visible ? "yes" : "no")
            + " sheet=" + (SheetSurface.Visibility == Visibility.Visible ? "yes" : "no")
            + " showing=" + (_showing ? "yes" : "no")
            + " activatable=" + (_activatable ? "yes" : "no")
            + " backdrop=" + (BackdropIsTransparent ? "transparent" : "opaque")
            + (BackdropError is { Length: > 0 } fault ? " backdrop-error=" + fault : string.Empty)
            + " visible=" + (IsWindowVisible(_handle) ? "yes" : "no")
            + " cloaked=" + (IsCloaked(_handle) ? "yes" : "no")
            + " style=" + ((long)GetWindowLongPtrW(_handle, GwlStyle)).ToString("X8", CultureInfo.InvariantCulture)
            + " exstyle=" + ((long)GetWindowLongPtrW(_handle, GwlExStyle)).ToString("X8", CultureInfo.InvariantCulture);
    }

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
        _interaction.Collapse();
        _interaction.PointerEnteredGauge(index, _gauges.Count);
        SheetSurface.Visibility = Visibility.Collapsed;
        ShowExpanded();
        RefreshCard();
        CardSurface.Visibility = Visibility.Visible;
        UpdateSurfaceRegion();
    }

    /// <summary>Opens the control sheet so the self-check can photograph it.</summary>
    public void ShowSheetForCheck()
    {
        _interaction.ChevronClicked();
        CardSurface.Visibility = Visibility.Collapsed;
        SheetSurface.Visibility = Visibility.Visible;
        ShowExpanded();
    }

    /// <summary>Closes the rail so the self-check can photograph it at rest.</summary>
    public void CollapseForCheck() => Collapse();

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
    /// <remarks>
    /// <see cref="Window.Activate"/> is called because it is the call that brings a WinUI
    /// window's content to the screen: a window that has only been shown through the window
    /// manager can stay blank until it has been activated once. The foreground is asked back
    /// afterwards, so opening the rail from the Settings page does not leave the keyboard in
    /// the rail, and the style that keeps a hover from activating it is never removed here.
    /// </remarks>
    public void ShowRail()
    {
        if (_disposed || _showing)
        {
            return;
        }

        _showing = true;

        if (_dockMode && !ReserveDock())
        {
            // The shell will not hold the edge for this window. A rail that cannot reserve
            // its strip floats instead: reserving desktop space for a window that is not
            // keeping it there is worse than not reserving at all. The request stays in the
            // settings as the user made it, because Windows may hold the edge on the next
            // launch and the choice is still theirs; this window is floating until then. The
            // foreground watch is started after this call and announces itself, so it judges
            // the state that results from here rather than needing a signal now.
            _dockMode = false;
            _dock.Release();
        }

        var foreground = GetForegroundWindow();

        AppWindow.Show();
        Activate();

        if (foreground != 0 && foreground != _handle && GetForegroundWindow() == _handle)
        {
            _ = SetForegroundWindow(foreground);
        }

        // The rail is shown collapsed, not after a collapse. With auto-hide on, the idle timer
        // has to start here as well, or the strip only shrinks after the pointer has visited it
        // and left, which on a machine nobody touches means never.
        if (_settings.AutoHide && RetreatsAllowed)
        {
            _autoHideTimer.Start();
        }
    }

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
        if (_obscured == obscured || _disposed || !RetreatsAllowed)
        {
            return;
        }

        _obscured = obscured;

        if (obscured)
        {
            Collapse();
            AppWindow.Hide();
            return;
        }

        // The rail comes back closed and not attended: the pointer is somewhere else, and
        // the figures should be as fresh as the moment they reappear.
        _setAttentive(false);
        AppWindow.Show();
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

        _ = DispatcherQueue.TryEnqueue(() =>
        {
            // A reading can arrive after the window was replaced or closed: the sampler is
            // stopped, but the queue may already hold this call. There is no window to draw
            // on by then.
            if (!_disposed)
            {
                UpdateCore(sample);
            }
        });
    }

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
        _dock.Dispose();
        _strip.Children.Clear();
        _gauges.Clear();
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
        // to. PlaceWindow measures the frame and corrects for it; nothing here paints it.
        //
        // The window manager drew a one-pixel outline around the window when its frame was
        // extended into the client area. Nothing is drawn there now, and the border colour is
        // turned off as well, so no outline traces the rail or the card.
        var noBorder = DwmwaColorNone;
        _ = DwmSetWindowAttribute(_handle, DwmaBorderColor, ref noBorder, sizeof(int));

        try
        {
            // The composition surface is made transparent rather than given a blur. The blur
            // was what painted a pale rounded panel over the desktop in every pixel the rail's
            // surfaces did not cover; a transparent surface paints nothing there instead.
            SystemBackdrop = new RailBackdrop();
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            // Without the transparent surface the window falls back to its own opaque themed
            // background, which is the pale rectangle the rail was reported for. It is logged
            // rather than hidden, because the self-check's background comparison fails on it.
            Debug.WriteLine("rail: transparent surface unavailable: " + exception.Message);
        }

        _ = SetWindowSubclass(_handle, _subclass, 1, 0);
    }

    private void Place()
    {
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

        // Gauges can appear and disappear while the rail is open (a battery is reported, a
        // track ends). Rebuilding must not snap the window shut under the pointer that is
        // using it, so the layout in force is the one that is applied again.
        if (_interaction.Surface == RailSurface.Collapsed)
        {
            ShowCollapsed();
        }
        else if (CardSurface.Visibility == Visibility.Visible
            || SheetSurface.Visibility == Visibility.Visible)
        {
            ShowExpanded();
        }
        else
        {
            Show(_collapsed);
        }

        if (fellBack)
        {
            ModeChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>Reads the work area of the display the rail belongs on.</summary>
    private void RefreshArea()
    {
        var displays = RailDisplays.Read();
        var index = RailDisplaySelection.SelectIndex(displays, _settings.DisplayDeviceName);

        if (displays.Count > 0)
        {
            _area = displays[Math.Clamp(index, 0, displays.Count - 1)];
        }
    }

    private void ApplySurface()
    {
        var opacity = Math.Clamp(_settings.OpacityPercent, 60, 100) / 100.0;

        // The panel colours are the theme's own, so the rail is dark on a dark desktop and
        // light on a light one. Only the share of the panel the user asked for is applied
        // here, and only to the backdrop: the readings and their names stay at full strength.
        StripBackdrop.Opacity = opacity;
        CardBackdrop.Opacity = opacity;
        SheetBackdrop.Opacity = opacity;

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

    /// <summary>Shows the rail with the card for the gauge under the pointer.</summary>
    private void ShowExpanded()
    {
        Show(_expanded);
        _setAttentive(true);
    }

    /// <summary>Places the window as one layout and draws that layout's surfaces.</summary>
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
    /// <remarks>
    /// <see cref="AppWindow.MoveAndResize"/> positions the window including its invisible
    /// frame. The strip is laid out against the client area, so placing the window at the
    /// requested rectangle leaves the content inset by the frame: a pale edge on screen and
    /// a strip that is a few pixels short of the edge it belongs to. The window is moved once,
    /// measured, and moved again with the frame added to the outside and taken off the origin.
    /// The extra frame ends up off the screen edge, where nothing can see it.
    /// </remarks>
    private void PlaceWindow(RectInt32 target)
    {
        AppWindow.MoveAndResize(target);

        if (_handle == 0)
        {
            return;
        }

        var window = default(WindowRect);
        var client = default(WindowRect);

        if (!GetWindowRect(_handle, ref window) || !GetClientRect(_handle, ref client))
        {
            return;
        }

        var origin = default(NativePoint);

        if (!ClientToScreen(_handle, ref origin))
        {
            return;
        }

        var insetLeft = origin.X - window.Left;
        var insetTop = origin.Y - window.Top;
        var extraWidth = (window.Right - window.Left) - client.Right;
        var extraHeight = (window.Bottom - window.Top) - client.Bottom;

        if (insetLeft == 0 && insetTop == 0 && extraWidth == 0 && extraHeight == 0)
        {
            return;
        }

        AppWindow.MoveAndResize(new RectInt32(
            target.X - insetLeft,
            target.Y - insetTop,
            target.Width + extraWidth,
            target.Height + extraHeight));
    }

    /// <summary>Sizes and places the strip inside the window for a layout.</summary>
    /// <param name="layout">The visible rectangle the rail takes.</param>
    private void SurfaceRect(RailLayout layout)
    {
        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var (leftBleed, rightBleed, topBleed) = Bleed();
        var topEdge = _settings.Edge == RailEdge.Top;

        var windowWidth = (layout.Width / scale) + leftBleed + rightBleed;
        var windowHeight = (layout.Height / scale) + topBleed;

        double width;
        double height;
        double left;

        if (topEdge)
        {
            width = windowWidth;
            height = TopHeightDips + topBleed;
            left = 0;
        }
        else
        {
            width = CollapsedWidthDips + (_settings.Edge == RailEdge.Left ? leftBleed : rightBleed);
            height = windowHeight;
            left = _settings.Edge == RailEdge.Right ? windowWidth - width : 0;
        }

        PlaceStrip(width, height, left);

        PositionCard(windowWidth, windowHeight);
    }

    /// <summary>Sizes the strip and pins it to the edge of the window it is drawn in.</summary>
    /// <param name="width">Width of the strip, in DIPs, including the part past the edge.</param>
    /// <param name="height">Height of the strip, in DIPs.</param>
    /// <param name="left">Distance of the strip from the window's left edge, in DIPs.</param>
    private void PlaceStrip(double width, double height, double left)
    {
        StripSurface.Width = width;
        StripSurface.Height = height;

        Canvas.SetLeft(StripSurface, left);
        Canvas.SetTop(StripSurface, 0);
    }

    /// <summary>Places the card and the sheet beside the strip.</summary>
    /// <param name="windowWidth">Width of the window, in DIPs.</param>
    /// <param name="windowHeight">Height of the window, in DIPs.</param>
    private void PositionCard(double windowWidth, double windowHeight)
    {
        var (leftBleed, rightBleed, topBleed) = Bleed();
        var topEdge = _settings.Edge == RailEdge.Top;
        var index = _interaction.HoveredGauge ?? 0;

        // The strip is at the left of a left rail and at the right of a right rail, so the card
        // starts after the strip on one edge and ends before it on the other. Either way it is
        // one gap away from the strip, never over it. The strip's off-screen part is subtracted,
        // so the gap is measured from the edge the user can actually see.
        var beside = _settings.Edge == RailEdge.Right
            ? windowWidth - rightBleed - CollapsedWidthDips - CardGapDips
            : leftBleed + CollapsedWidthDips + CardGapDips;

        var left = topEdge
            ? Math.Min(
                leftBleed + WindowPaddingDips + (index * TopWidgetWidthDips),
                Math.Max(
                    leftBleed + WindowPaddingDips,
                    windowWidth - rightBleed - CardWidthDips - WindowPaddingDips))
            : _settings.Edge == RailEdge.Right
                ? beside - CardWidthDips
                : beside;

        var top = topEdge
            ? topBleed + TopHeightDips + CardGapDips
            : WindowPaddingDips + (index * WidgetHeightDips);

        var height = topEdge
            ? CardHeightDips
            : Math.Min(
                CardHeightDips,
                Math.Max(120, windowHeight - top - WindowPaddingDips));

        CardSurface.Width = CardWidthDips;
        CardSurface.Height = height;

        Canvas.SetLeft(CardSurface, left);
        Canvas.SetTop(CardSurface, top);

        SheetSurface.Width = SheetWidthDips;
        SheetSurface.Height = SheetHeightDips;

        var sheetLeft = topEdge
            ? leftBleed + WindowPaddingDips
            : _settings.Edge == RailEdge.Right
                ? beside - SheetWidthDips
                : beside;

        Canvas.SetLeft(SheetSurface, sheetLeft);
        Canvas.SetTop(
            SheetSurface,
            topEdge ? topBleed + TopHeightDips + CardGapDips : WindowPaddingDips);

        UpdateSurfaceRegion();
    }

    /// <summary>
    /// Shapes the window to the surfaces the rail actually draws.
    /// </summary>
    /// <remarks>
    /// <para>
    /// The open rail is one window holding the strip, a gap and a card, and the space beside
    /// them is empty. Left alone, that empty space belongs to this window: it paints the
    /// window's translucent backdrop over whatever is underneath and swallows the clicks meant
    /// for it. Answering the hit test with <c>HTTRANSPARENT</c> does not fix it, because that
    /// answer only passes the click on to another window on the same thread, and everything
    /// under the rail belongs to somebody else. A window region takes the space out of the
    /// window at the window manager's level, so the click is never sent here at all.
    /// </para>
    /// <para>
    /// The region follows the shapes that are drawn, not their bounding boxes. The same rounded
    /// rectangle that paints a surface also shapes the window, so a click on an empty part of
    /// the window belongs to the desktop. Nothing is grown or padded: a point that is not drawn
    /// is not ours.
    /// </para>
    /// </remarks>
    private void UpdateSurfaceRegion()
    {
        if (_handle == 0)
        {
            return;
        }

        var origin = default(NativePoint);
        var frame = default(WindowRect);

        if (!ClientToScreen(_handle, ref origin) || !GetWindowRect(_handle, ref frame))
        {
            return;
        }

        var scale = _area.Scale <= 0 ? 1 : _area.Scale;
        var insetX = origin.X - frame.Left;
        var insetY = origin.Y - frame.Top;
        var region = CreateRectRgn(0, 0, 0, 0);

        if (region == 0)
        {
            return;
        }

        var any = false;
        var failed = false;

        // The region is measured from the window's own corner, which sits a few pixels outside
        // the client area the surfaces are laid out in. The inset is that difference.
        void Include(FrameworkElement element, Point[] outline)
        {
            // A negative test catches NaN as well: a surface that has not been laid out yet
            // has no outline to add, and must not be measured.
            if (!(element.Width > 0) || !(element.Height > 0))
            {
                return;
            }

            var (left, top, _, _) = SurfaceBounds(element);

            if (double.IsNaN(left) || double.IsNaN(top) || outline.Length < 3)
            {
                return;
            }

            // The outline is in the surface's own DIPs; adding its corner puts it in the
            // client area, and the inset puts that inside the window the region belongs to.
            var points = new NativePoint[outline.Length];
            var lowestX = int.MaxValue;
            var lowestY = int.MaxValue;
            var highestX = int.MinValue;
            var highestY = int.MinValue;

            for (var index = 0; index < outline.Length; index++)
            {
                var x = insetX + Pixels(left + outline[index].X, scale);
                var y = insetY + Pixels(top + outline[index].Y, scale);

                points[index] = new NativePoint { X = x, Y = y };
                lowestX = Math.Min(lowestX, x);
                lowestY = Math.Min(lowestY, y);
                highestX = Math.Max(highestX, x);
                highestY = Math.Max(highestY, y);
            }

            if (highestX <= lowestX || highestY <= lowestY)
            {
                return;
            }

            var piece = CreatePolygonRgn(points, points.Length, RgnWinding);

            if (piece == 0)
            {
                failed = true;
                return;
            }

            if (CombineRgn(region, region, piece, RgnOr) == 0)
            {
                failed = true;
            }
            else
            {
                any = true;
            }

            _ = DeleteObject(piece);
        }

        Include(StripSurface, RailShape.Strip(_settings.Edge, StripSurface.Width, StripSurface.Height));

        if (CardSurface.Visibility == Visibility.Visible)
        {
            Include(CardSurface, RailShape.Rounded(CardSurface.Width, CardSurface.Height, CardCornerDips));
        }

        if (SheetSurface.Visibility == Visibility.Visible)
        {
            Include(SheetSurface, RailShape.Rounded(SheetSurface.Width, SheetSurface.Height, CardCornerDips));
        }

        if (!any || failed)
        {
            // Nothing has been laid out yet, or a surface would be missing from the union. A
            // window with an empty or clipped region would be invisible or partly impossible
            // to hit, so this puts the whole window back instead. That is a visible fallback:
            // the window then paints its client area, which is why it is recorded rather than
            // passed over.
            Debug.WriteLine("rail: window region kept whole (any=" + any + " failed=" + failed + ")");
            _ = DeleteObject(region);
            _ = SetWindowRgn(_handle, 0, 1);

            return;
        }

        // The system owns the region once it accepts it; only a refused one is deleted here.
        if (SetWindowRgn(_handle, region, 1) == 0)
        {
            Debug.WriteLine("rail: the window region was refused (error " + Marshal.GetLastWin32Error() + ")");
            _ = DeleteObject(region);
        }
    }

    /// <summary>The edges of a laid-out surface, in DIPs inside the window's client area.</summary>
    private static (double Left, double Top, double Right, double Bottom) SurfaceBounds(
        FrameworkElement element)
    {
        var left = Canvas.GetLeft(element);
        var top = Canvas.GetTop(element);
        var width = element.Width;
        var height = element.Height;

        if (double.IsNaN(left))
        {
            left = 0;
        }

        if (double.IsNaN(top))
        {
            top = 0;
        }

        if (double.IsNaN(width))
        {
            width = element.ActualWidth;
        }

        if (double.IsNaN(height))
        {
            height = element.ActualHeight;
        }

        return (left, top, left + width, top + height);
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
        CardSurface.Visibility = Visibility.Collapsed;
        SheetSurface.Visibility = Visibility.Visible;
        ShowExpanded();
        _autoHideTimer.Stop();
    }

    private void CloseSheet()
    {
        SheetSurface.Visibility = Visibility.Collapsed;
        _interaction.Dismissed();

        if (_interaction.Surface == RailSurface.Expanded && _interaction.HoveredGauge.HasValue)
        {
            SurfaceRect(_expanded);
            RefreshCard();
            CardSurface.Visibility = Visibility.Visible;
        }
        else if (_interaction.Surface == RailSurface.Collapsed)
        {
            // The sheet was opened from the strip and nothing is underneath it. Waiting for
            // the pointer to leave would leave the window at its expanded size with nothing
            // drawn in it, holding the keyboard the sheet took: the height and the focus both
            // have to go back now, not on the next pointer event.
            Collapse();
        }
        else
        {
            _closeTimer.Start();
        }

        // Whatever the sheet was covering is not drawn any more, so the window stops covering
        // it too.
        UpdateSurfaceRegion();
    }

    private void RebuildSheet()
    {
        _sheetBody.Children.Clear();
        _sheetBody.Padding = new Thickness(10);
        _sheetBody.Spacing = 4;

        // The sheet is three actions beside the rail. A heading that repeats where the sheet
        // came from costs height on a rail that is meant to be short, so there is none.
        _sheetBody.Children.Add(SheetButton(EdgeLabel() + " - change", CycleEdge));
        _sheetBody.Children.Add(SheetButton("Settings", _openSettings));
        _sheetBody.Children.Add(SheetButton("Exit", _exit));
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
            Height = 38,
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

        if (SheetSurface.Visibility == Visibility.Visible)
        {
            return;
        }

        if (CardSurface.Visibility == Visibility.Visible)
        {
            // A card is already open: switching gauges is one movement, not a close and a
            // wait for the same delay again, and the window has to stay wide enough for the
            // card that is still on it.
            ShowExpanded();
            RefreshCard();
            return;
        }

        // The window does not widen until the card is actually drawn. A strip with a band of
        // backdrop beside it was what the pointer crossed on the way in, and the band was
        // empty space the window painted for a card that did not exist yet.
        _openTimer.Start();
    }

    private void OnOpenTimerTick(object? sender, object args)
    {
        _openTimer.Stop();

        if (_disposed
            || SheetSurface.Visibility == Visibility.Visible
            || _interaction.Surface != RailSurface.Expanded
            || !_interaction.IsOnGauge
            || _interaction.HoveredGauge is null)
        {
            return;
        }

        // The window only grows to a card's width when the card is there: the space between a
        // strip and a card it has not drawn yet belongs to the desktop, not to the rail.
        ShowExpanded();
        RefreshCard();
        CardSurface.Visibility = Visibility.Visible;
        UpdateSurfaceRegion();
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
        CardSurface.Visibility = Visibility.Collapsed;
        SheetSurface.Visibility = Visibility.Collapsed;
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
        ShowVisible(visible, StripDips, scale);
    }

    /// <summary>Places the window around a visible rectangle, bleed included.</summary>
    /// <param name="visible">The part of the rail that stays on the screen, in pixels.</param>
    /// <param name="thicknessDips">How thick the strip is drawn, in DIPs.</param>
    /// <param name="scale">Pixels per DIP.</param>
    private void ShowVisible(RectInt32 visible, double thicknessDips, double scale)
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

        var windowWidth = window.Width / scale;
        var windowHeight = window.Height / scale;

        if (_settings.Edge == RailEdge.Top)
        {
            PlaceStrip(windowWidth, thicknessDips + topBleed, 0);
        }
        else
        {
            var width = thicknessDips + (_settings.Edge == RailEdge.Left ? leftBleed : rightBleed);

            PlaceStrip(
                width,
                windowHeight,
                _settings.Edge == RailEdge.Right ? windowWidth - width : 0);
        }

        UpdateSurfaceRegion();
    }

    private void OnRootPointerEntered(object sender, PointerRoutedEventArgs args)
    {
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
        var point = args.GetCurrentPoint(Root);

        if (point.Properties.IsMiddleButtonPressed)
        {
            args.Handled = true;
            TriggerClean();
        }
    }

    private void OnRootKeyDown(object sender, KeyRoutedEventArgs args)
    {
        if (args.Key != VirtualKey.Escape)
        {
            return;
        }

        if (SheetSurface.Visibility == Visibility.Visible)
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
        _cleanNow();
    }

    /// <summary>Records that a cleanup the rail started has finished.</summary>
    public void CleanFinished()
    {
        IsCleaning = false;
        RefreshCard();

        // The figures behind the ring are the reason the cleanup was run; asking for one
        // reading now shows what it did instead of waiting for the next tick.
        _sampleNow();
    }

    private void UpdateCore(RailSample sample)
    {
        _last = sample;
        EnsureGaugesFor(sample);

        foreach (var (key, view) in _gauges)
        {
            view.Show(PercentFor(key, sample));
        }

        if (CardSurface.Visibility == Visibility.Visible)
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

        var key = _gauges[index].Key;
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

        if (signature == _cardSignature && _cardBody.Children.Count > 0)
        {
            return;
        }

        _cardSignature = signature;
        _cardBody.Children.Clear();
        _cardBody.Padding = new Thickness(14, 12, 14, 12);
        _cardBody.Spacing = 6;

        _cardBody.Children.Add(new TextBlock
        {
            Text = title,
            FontSize = 14,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });

        _cardBody.Children.Add(new TextBlock
        {
            Text = headline,
            FontSize = 22,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Margin = new Thickness(0, 0, 0, 2),
        });

        foreach (var line in lines)
        {
            _cardBody.Children.Add(new TextBlock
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
    }

    private void ClearCard()
    {
        _cardSignature = null;

        if (_cardBody.Children.Count > 0)
        {
            _cardBody.Children.Clear();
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

        _cardBody.Children.Add(row);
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
        Gauge.Cpu => "Processor",
        Gauge.Gpu => "Graphics",
        Gauge.Memory => "Memory",
        Gauge.Disk => "Disk",
        Gauge.Battery => "Battery",
        _ => "Now playing",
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

        if (message == WmMouseActivate)
        {
            var hitTest = (int)(lParam & 0xFFFF);
            var mouseMessage = (int)((lParam >> 16) & 0xFFFF);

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

    /// <summary>A rectangle in screen coordinates.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct WindowRect
    {
        /// <summary>Left edge.</summary>
        public int Left;

        /// <summary>Top edge.</summary>
        public int Top;

        /// <summary>Right edge.</summary>
        public int Right;

        /// <summary>Bottom edge.</summary>
        public int Bottom;
    }

    /// <summary>A point in screen coordinates.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint
    {
        /// <summary>Horizontal position.</summary>
        public int X;

        /// <summary>Vertical position.</summary>
        public int Y;
    }

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetWindowRect(nint handle, ref WindowRect rect);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetClientRect(nint handle, ref WindowRect rect);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ClientToScreen(nint handle, ref NativePoint point);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial int SetWindowRgn(nint handle, nint region, int redraw);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    private static partial nint CreateRectRgn(int left, int top, int right, int bottom);

    [DllImport("gdi32.dll", SetLastError = true)]
    private static extern nint CreatePolygonRgn(
        [In] NativePoint[] points,
        int count,
        int mode);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    private static partial int CombineRgn(nint destination, nint source1, nint source2, int mode);

    [LibraryImport("gdi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeleteObject(nint gdiObject);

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
