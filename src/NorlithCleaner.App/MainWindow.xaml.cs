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
        RootGrid.Loaded += OnRootGridLoaded;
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

    /// <summary>Closes the program from the notification-area menu, whatever the setting says.</summary>
    public void ExitFromTray()
    {
        _exitRequested = true;
        Dispose();
        Close();
    }

    private void OnAppWindowClosing(Microsoft.UI.Windowing.AppWindow sender, Microsoft.UI.Windowing.AppWindowClosingEventArgs args)
    {
        if (_exitRequested || TrayAvailable?.Invoke() != true || !_state.Settings.CloseToTray)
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
                TraySetupFailure);
            Close();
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
    }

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
