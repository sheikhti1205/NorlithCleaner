using System.ComponentModel;
using System.Globalization;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Platform.Tray;
using NorlithCleaner.Services;

namespace NorlithCleaner;

/// <summary>
/// Keeps the notification-area icon in step with the window.
/// </summary>
/// <remarks>
/// The icon is created inside <see cref="Start"/>, not in the constructor, because a tray
/// icon is an addition to a program that works without one. A machine where the icon cannot
/// be created is a machine where the window still opens, and the window saying nothing about
/// a convenience is better than the program failing to start over it.
/// </remarks>
internal sealed class TrayPresenter : IDisposable
{
    private readonly ShellState _state;
    private readonly Action _showWindow;
    private readonly Action _ensureVisible;
    private readonly Action _cleanNow;
    private readonly Action _exit;
    private TrayIcon? _icon;
    private bool _disposed;

    public TrayPresenter(
        ShellState state,
        Action showWindow,
        Action ensureVisible,
        Action cleanNow,
        Action exit)
    {
        ArgumentNullException.ThrowIfNull(state);
        ArgumentNullException.ThrowIfNull(showWindow);
        ArgumentNullException.ThrowIfNull(ensureVisible);
        ArgumentNullException.ThrowIfNull(cleanNow);
        ArgumentNullException.ThrowIfNull(exit);

        _state = state;
        _showWindow = showWindow;
        _ensureVisible = ensureVisible;
        _cleanNow = cleanNow;
        _exit = exit;
    }

    /// <summary>Puts the icon in the notification area, or reports why it could not.</summary>
    /// <returns>Whether the icon is showing.</returns>
    public bool Start()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        if (_icon is not null)
        {
            return true;
        }

        TrayIcon? created = null;

        try
        {
            created = new TrayIcon("Norlith Cleaner");
            created.Show();
        }
        catch (Win32Exception)
        {
            // No icon, no notification area, no close-to-tray. The window is still there.
            created?.Dispose();
            return false;
        }

        var icon = created;

        icon.Activated += OnActivated;
        icon.MenuRequested += OnMenuRequested;
        icon.RecoveryFailed += OnRecoveryFailed;

        _state.MemoryUpdated += OnMemoryUpdated;
        _icon = icon;

        return true;
    }

    /// <summary>
    /// Sends the Explorer-restart message to the icon and says whether it came back.
    /// </summary>
    /// <returns>
    /// Whether the icon is showing again; null when there is no icon to check.
    /// </returns>
    public bool? RestoreAfterShellRestart() => _icon?.RestoreAfterShellRestart();

    /// <summary>Whether the icon is in the notification area right now.</summary>
    public bool IsShowing => _icon?.IsShowing == true;

    /// <summary>
    /// Why the icon could not be set up to hear Explorer's restart broadcast, or null.
    /// </summary>
    public string? SetupFailure => _icon?.SetupFailure?.Message;

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        _state.MemoryUpdated -= OnMemoryUpdated;

        if (_icon is null)
        {
            return;
        }

        _icon.Activated -= OnActivated;
        _icon.MenuRequested -= OnMenuRequested;
        _icon.RecoveryFailed -= OnRecoveryFailed;
        _icon.Dispose();
        _icon = null;
    }

    private void OnActivated(object? sender, EventArgs e) => _showWindow();

    /// <summary>
    /// Shows the window when the icon could not be put back, so nothing is left unreachable.
    /// </summary>
    /// <remarks>
    /// A window that is already on screen is left alone: this is not a request to come
    /// forward, only a guarantee that the program is not left running with neither an icon
    /// nor a window.
    /// </remarks>
    private void OnRecoveryFailed(object? sender, EventArgs e) => _ensureVisible();

    private void OnMenuRequested(object? sender, TrayMenuRequest request)
    {
        if (_icon is null)
        {
            return;
        }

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
        if (_icon is null)
        {
            return;
        }

        var culture = CultureInfo.CurrentCulture;

        // The time is part of the text because the figure is only as fresh as the last time
        // the window showed one. Without it a stale number looks like a wrong one, and with
        // it the tool tip is still telling the truth after the program has sat in the
        // notification area all afternoon.
        _icon.UpdateToolTip(
            "Norlith Cleaner — "
            + MemoryDisplay.FormatBytes(snapshot.UsedPhysicalBytes, culture)
            + " in use of "
            + MemoryDisplay.FormatBytes(snapshot.TotalPhysicalBytes, culture)
            + " at "
            + snapshot.CapturedAt.ToLocalTime().ToString("HH:mm", culture));
    }
}
