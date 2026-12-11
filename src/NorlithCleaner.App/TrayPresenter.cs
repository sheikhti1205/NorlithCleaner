using System.Globalization;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Platform.Tray;
using NorlithCleaner.Services;

namespace NorlithCleaner;

/// <summary>
/// Keeps the notification-area icon in step with the window.
/// </summary>
/// <remarks>
/// The icon is created after the window, because a tray icon is an addition to a program
/// that works without one: if Windows refuses it, the program runs with its window and says
/// nothing, rather than failing to start over a convenience.
/// </remarks>
internal sealed class TrayPresenter : IDisposable
{
    private readonly ShellState _state;
    private readonly TrayIcon _icon;
    private readonly Action _showWindow;
    private readonly Action _cleanNow;
    private readonly Action _exit;
    private bool _disposed;

    public TrayPresenter(
        ShellState state,
        Action showWindow,
        Action cleanNow,
        Action exit)
    {
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(showWindow);
        ArgumentNullException.ThrowIfNull(cleanNow);
        ArgumentNullException.ThrowIfNull(exit);

        _state = state;
        _showWindow = showWindow;
        _cleanNow = cleanNow;
        _exit = exit;

        _icon = new TrayIcon("Norlith Cleaner");

        _icon.Activated += OnActivated;
        _icon.MenuRequested += OnMenuRequested;
        _state.MemoryUpdated += OnMemoryUpdated;
    }

    /// <summary>Puts the icon in the notification area, or reports why it could not.</summary>
    /// <returns>Whether the icon is showing.</returns>
    public bool Start()
    {
        try
        {
            _icon.Show();
            return true;
        }
        catch (System.ComponentModel.Win32Exception)
        {
            return false;
        }
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        _state.MemoryUpdated -= OnMemoryUpdated;
        _icon.Activated -= OnActivated;
        _icon.MenuRequested -= OnMenuRequested;
        _icon.Dispose();
    }

    private void OnActivated(object? sender, EventArgs e) => _showWindow();

    private void OnMenuRequested(object? sender, TrayMenuRequest request)
    {
        switch (_icon.ShowMenu(request.X, request.Y))
        {
            case TrayIcon.Command.Open:
                _showWindow();
                break;

            case TrayIcon.Command.Clean:
                _showWindow();
                _cleanNow();
                break;

            case TrayIcon.Command.Exit:
                _exit();
                break;

            default:
                break;
        }
    }

    private void OnMemoryUpdated(object? sender, MemorySnapshot snapshot)
    {
        var culture = CultureInfo.CurrentCulture;

        _icon.UpdateToolTip(
            "Norlith Cleaner — "
            + MemoryDisplay.FormatBytes(snapshot.UsedPhysicalBytes, culture)
            + " in use of "
            + MemoryDisplay.FormatBytes(snapshot.TotalPhysicalBytes, culture));
    }
}
