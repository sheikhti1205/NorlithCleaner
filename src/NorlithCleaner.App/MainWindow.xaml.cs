using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media.Animation;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Services;
using NorlithCleaner.Views;

namespace NorlithCleaner;

public sealed partial class MainWindow : Window, IDisposable
{
    private readonly ShellState _state;
    private bool _disposed;
    private bool _navigated;

    public MainWindow(ShellState state)
    {
        ArgumentNullException.ThrowIfNull(state);

        _state = state;

        InitializeComponent();

        Title = "Norlith Cleaner";
        AppWindow.Resize(new Windows.Graphics.SizeInt32(760, 620));

        _state.SettingsChanged += OnSettingsChanged;

        Closed += OnClosed;
        RootGrid.Loaded += OnRootGridLoaded;
    }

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
        GC.SuppressFinalize(this);
    }

    private void OnClosed(object sender, WindowEventArgs args) => Dispose();

    /// <summary>
    /// Brings the window back after a second launch asked for it.
    /// </summary>
    /// <remarks>
    /// Restoring first matters because a minimized or hidden window that is merely
    /// activated stays where it is. Windows may still refuse to move focus to a program
    /// that did not itself receive the user's last input, which is a platform rule rather
    /// than something this code can decide.
    /// </remarks>
    public void BringToFront()
    {
        AppWindow.Show();
        Activate();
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
    }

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

        var page = (item.Tag as string) switch
        {
            "cleanup" => typeof(CleanupPage),
            "settings" => typeof(SettingsPage),
            _ => typeof(OverviewPage),
        };

        if (ContentFrame.CurrentSourcePageType == page)
        {
            return;
        }

        ContentFrame.Navigate(page, _state, new EntranceNavigationTransitionInfo());
    }
}
