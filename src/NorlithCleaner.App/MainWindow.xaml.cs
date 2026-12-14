using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Animation;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Diagnostics;
using NorlithCleaner.Services;
using NorlithCleaner.Views;

namespace NorlithCleaner;

public sealed partial class MainWindow : Window, IDisposable
{
    private readonly ShellState _state;
    private readonly string? _selfCheckFolder;
    private bool _disposed;
    private bool _navigated;
    private bool _exitRequested;

    public MainWindow(ShellState state, string? selfCheckFolder = null)
    {
        ArgumentNullException.ThrowIfNull(state);

        _state = state;
        _selfCheckFolder = selfCheckFolder;

        InitializeComponent();

        Title = "Norlith Cleaner";
        AppWindow.Resize(new Windows.Graphics.SizeInt32(760, 620));

        _state.SettingsChanged += OnSettingsChanged;

        Closed += OnClosed;
        AppWindow.Closing += OnAppWindowClosing;
        AppWindow.Changed += OnAppWindowChanged;
        VisibilityChanged += OnWindowVisibilityChanged;
        RootGrid.Loaded += OnRootGridLoaded;
        _displayed = IsDisplayed;
    }

    private bool _displayed;

    /// <summary>Whether the window is on screen and not minimized.</summary>
    /// <remarks>
    /// <see cref="Microsoft.UI.Windowing.AppWindow.IsVisible"/> stays true while the window is
    /// minimized, so it is not the same question as "is anything of this window on screen". A
    /// minimized window has nothing to show, and the sampling cadence should not stay high for
    /// it. A hidden window has nothing on screen either.
    /// </remarks>
    public bool IsDisplayed =>
        AppWindow.IsVisible
        && (AppWindow.Presenter is not OverlappedPresenter presenter
            || presenter.State != OverlappedPresenterState.Minimized);

    /// <summary>Raised when the window starts or stops being displayed.</summary>
    /// <remarks>
    /// Two platform events are needed, not because the code wants two: hide and show raise
    /// <see cref="Microsoft.UI.Windowing.AppWindow.Changed"/> but not the window's own
    /// visibility event on current Windows App SDK versions, and minimize and restore are the
    /// other way round. Reading the present state on either event covers all four.
    /// </remarks>
    public event EventHandler? DisplayedChanged;

    private void OnAppWindowChanged(AppWindow sender, AppWindowChangedEventArgs args)
    {
        if (args.DidVisibilityChange || args.DidPresenterChange)
        {
            RaiseDisplayedChanged();
        }
    }

    private void OnWindowVisibilityChanged(object? sender, WindowVisibilityChangedEventArgs args) =>
        RaiseDisplayedChanged();

    private void RaiseDisplayedChanged()
    {
        var displayed = IsDisplayed;

        if (displayed == _displayed)
        {
            return;
        }

        _displayed = displayed;
        DisplayedChanged?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>
    /// Whether the program has a notification-area icon to come back from, asked at the moment
    /// it matters.
    /// </summary>
    /// <remarks>
    /// Closing to the notification area is only allowed when the icon is there. Hiding the
    /// window without one would leave a program running that the user cannot reach. The answer
    /// is a function rather than a value captured at launch, because the icon can be lost
    /// afterwards: an Explorer restart that the program could not recover from leaves no icon,
    /// and a window hidden at that moment could not be brought back except by launching the
    /// program again.
    /// </remarks>
    public Func<bool>? TrayAvailable { get; set; }

    /// <summary>
    /// Whether the notification-area icon was created at launch.
    /// </summary>
    /// <remarks>
    /// Read once, before the restart check takes the icon away and puts it back. The check's
    /// report distinguishes "the icon was never created" from "the icon did not come back",
    /// and asking the live state after the check would report a failed re-add as the former.
    /// </remarks>
    public bool TrayCreated { get; set; }

    /// <summary>
    /// Whether the notification-area icon came back after a simulated Explorer restart, or
    /// null when there is no icon to ask about.
    /// </summary>
    public bool? TrayRestartProven { get; set; }

    /// <summary>
    /// Why the icon could not be set up to hear Explorer's restart broadcast, or null.
    /// </summary>
    /// <remarks>
    /// The icon still works when this is set; only its recovery from a real Explorer restart
    /// is lost. Recorded so the self-check reports the reason instead of an unexplained
    /// failure.
    /// </remarks>
    public string? TraySetupFailure { get; set; }

    /// <summary>Whether the rail is enabled, asked at the moment the window is closed.</summary>
    /// <remarks>
    /// With the rail on, this window is not the program: the rail and the notification area
    /// are. Closing it hides it, because a program whose only visible part is a strip at the
    /// screen edge must not end when a window nobody is using is closed.
    /// </remarks>
    public bool RailEnabled { get; set; }

    /// <summary>
    /// The rail window, or null when the rail is off.
    /// </summary>
    /// <remarks>
    /// Read when the self-check captures the rail. The rail can be rebuilt while the program
    /// runs, so this is a function rather than a handle captured at launch.
    /// </remarks>
    public Func<RailWindow?>? RailSource { get; set; }

    /// <summary>Releases the coordinator this window owns.</summary>
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _state.SettingsChanged -= OnSettingsChanged;
        _state.Coordinator.Dispose();
        _state.Dispose();
        GC.SuppressFinalize(this);
    }

    private void OnClosed(object sender, WindowEventArgs args) => Dispose();

    /// <summary>
    /// Keeps the window out of the way when the program starts as the rail at sign-in.
    /// </summary>
    /// <remarks>
    /// The window still exists, so every way back to it works; it is simply not shown. It is
    /// hidden explicitly rather than relying on the platform never showing a window that has
    /// not been activated, because the rail is the whole of the program at that moment.
    /// </remarks>
    public void HideForSignIn() => AppWindow.Hide();

    /// <summary>
    /// Brings the window back after a second launch asked for it.
    /// </summary>
    /// <remarks>
    /// A minimized window is restored first, because showing or activating one that is
    /// minimized leaves it minimized: the icon and a second launch would look like they did
    /// nothing. Windows may still refuse to move focus to a program that did not itself
    /// receive the user's last input, which is a platform rule rather than something this
    /// code can decide.
    /// </remarks>
    public void BringToFront()
    {
        if (AppWindow.Presenter is OverlappedPresenter presenter
            && presenter.State == OverlappedPresenterState.Minimized)
        {
            presenter.Restore();
        }

        AppWindow.Show();
        Activate();
    }

    /// <summary>
    /// Brings the window back if it is hidden, and leaves it alone if it is not.
    /// </summary>
    /// <remarks>
    /// Used when the notification-area icon is gone: a hidden window with no icon has nothing
    /// on screen to bring it back, but a window the user is already looking at must not be
    /// pulled forward or given the keyboard by something it did not ask for.
    /// </remarks>
    public void ShowIfHidden()
    {
        if (AppWindow.IsVisible)
        {
            return;
        }

        AppWindow.Show();
        Activate();
    }

    /// <summary>Runs the selected operations from the notification-area menu.</summary>
    public void CleanNow()
    {
        BringToFront();

        Nav.SelectedItem = OverviewItem;

        if (ContentFrame.Content is OverviewPage page)
        {
            _ = page.StartCleanAsync();
        }
    }

    /// <summary>Brings the window up on its Settings page.</summary>
    /// <param name="showRailCategory">
    /// True when the rail itself asked for this page, which brings its own controls forward
    /// instead of the theme and sign-in settings that come first.
    /// </param>
    public void ShowSettings(bool showRailCategory = false)
    {
        BringToFront();
        Nav.SelectedItem = SettingsItem;

        // The frame navigates with the selection, so the page it holds is the one just made.
        if (showRailCategory && ContentFrame.Content is SettingsPage settings)
        {
            settings.ShowRailCategory();
        }
    }

    /// <summary>Ends the program from outside the notification-area menu.</summary>
    /// <remarks>
    /// The flag is set before the close so the close is not turned into a hide by the rail
    /// or by the close-to-tray setting: this is the one path that means the program ends.
    /// </remarks>
    public void ExitForShutdown()
    {
        _exitRequested = true;
        Dispose();
        Close();
    }

    /// <summary>Closes the program from the notification-area menu, whatever the setting says.</summary>
    public void ExitFromTray() => ExitForShutdown();

    private void OnAppWindowClosing(Microsoft.UI.Windowing.AppWindow sender, Microsoft.UI.Windowing.AppWindowClosingEventArgs args)
    {
        if (_exitRequested)
        {
            return;
        }

        // The rail is the program while it is on: the main window is one way in, not the
        // only one, so closing it leaves the strip and the icon running.
        if (RailEnabled)
        {
            args.Cancel = true;
            AppWindow.Hide();
            return;
        }

        if (TrayAvailable?.Invoke() != true || !_state.Settings.CloseToTray)
        {
            return;
        }

        // Cancelling the close leaves the program running, which is what the setting asks
        // for; the icon in the notification area is the way back.
        args.Cancel = true;
        AppWindow.Hide();
    }

    /// <summary>
    /// Reads the stored settings and only then shows a page, so the first thing the window
    /// displays already reflects what was saved rather than the defaults.
    /// </summary>
    private async void OnRootGridLoaded(object sender, RoutedEventArgs e)
    {
        if (_navigated)
        {
            return;
        }

        _navigated = true;

        try
        {
            await _state.LoadAsync();
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // LoadAsync already turns a bad file into defaults and a warning; this is the
            // case where even the fallback could not be produced, and the window opens with
            // the defaults rather than not opening.
            _state.SetLoadWarning("The settings could not be read: " + exception.Message);
        }

        ApplyTheme(_state.Settings.Theme);

        // Selecting the first item is what navigates: there is one path into the frame, so a
        // page cannot be shown without the navigation view agreeing with it.
        Nav.SelectedItem = OverviewItem;

        if (_selfCheckFolder is not null)
        {
            Environment.ExitCode = await SelfCheck.RunAsync(
                Nav,
                this,
                _selfCheckFolder,
                TrayCreated,
                TrayRestartProven,
                TraySetupFailure,
                RailSource?.Invoke());

            // The self-check is a launch that ends when the pictures are written. ExitForShutdown
            // rather than Close, because with the rail on a plain close means "hide this window"
            // and the process would stay alive with nobody watching it.
            ExitForShutdown();
        }
    }

    /// <summary>The page a navigation tag shows.</summary>
    /// <param name="tag">The tag on a navigation item.</param>
    internal static Type PageFor(string? tag) => tag switch
    {
        "cleanup" => typeof(CleanupPage),
        "settings" => typeof(SettingsPage),
        _ => typeof(OverviewPage),
    };

    private void OnSettingsChanged(object? sender, EventArgs e) => ApplyTheme(_state.Settings.Theme);

    private void ApplyTheme(AppTheme theme)
    {
        RootGrid.RequestedTheme = theme switch
        {
            AppTheme.Light => ElementTheme.Light,
            AppTheme.Dark => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };

        // The element tree follows the app's setting, but the window frame and title bar are
        // drawn by the window manager from the system theme. Left alone, a dark window on a
        // light system keeps a white title bar, and a light window on a dark system keeps a
        // black one, with the caption buttons in the wrong colour for what is behind them.
        ApplyFrameTheme(theme);
    }

    /// <summary>Makes the window frame and title bar follow the app's theme.</summary>
    /// <param name="theme">The app's theme setting.</param>
    /// <remarks>
    /// On <see cref="AppTheme.System"/> the frame is set to whatever the system is now rather
    /// than left alone. Skipping the call would leave a frame that had been forced light or
    /// dark by an earlier choice stuck there after the user chose "system" again, because the
    /// platform has no "follow the system" value to restore: only light or dark.
    /// </remarks>
    private void ApplyFrameTheme(AppTheme theme)
    {
        if (_handle == 0)
        {
            _handle = WinRT.Interop.WindowNative.GetWindowHandle(this);
        }

        if (_handle == 0)
        {
            return;
        }

        var dark = theme switch
        {
            AppTheme.Light => 0,
            AppTheme.Dark => 1,
            _ => Application.Current?.RequestedTheme == ApplicationTheme.Dark ? 1 : 0,
        };

        _ = DwmSetWindowAttribute(_handle, DwmaUseImmersiveDarkMode, ref dark, sizeof(int));
    }

    private const uint DwmaUseImmersiveDarkMode = 20;

    private nint _handle;

    [LibraryImport("dwmapi.dll", SetLastError = true)]
    private static partial int DwmSetWindowAttribute(
        nint handle,
        uint attribute,
        ref int value,
        int size);

    private void OnNavSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItem is not NavigationViewItem item)
        {
            return;
        }

        var page = MainWindow.PageFor(item.Tag as string);

        if (ContentFrame.CurrentSourcePageType == page)
        {
            return;
        }

        ContentFrame.Navigate(page, _state, new EntranceNavigationTransitionInfo());
    }
}
