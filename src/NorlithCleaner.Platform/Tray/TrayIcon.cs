using System.ComponentModel;
using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Tray;

/// <summary>A request to show a menu, with the screen position the click came from.</summary>
/// <param name="X">Screen X, in pixels.</param>
/// <param name="Y">Screen Y, in pixels.</param>
public readonly record struct TrayMenuRequest(int X, int Y);

/// <summary>
/// The notification-area icon, its hidden window and the messages between them.
/// </summary>
/// <remarks>
/// <para>
/// The instance must be created on the thread that runs the interface, because the window
/// belongs to that thread and its messages are dispatched by that thread's message loop.
/// </para>
/// <para>
/// The icon is added again when Explorer broadcasts that it has restarted. Without that,
/// the icon would disappear from the notification area the first time Explorer was
/// restarted, and the program would still be running with no way to reach it.
/// </para>
/// </remarks>
public sealed unsafe class TrayIcon : IDisposable
{
    private const string WindowClassName = "NorlithCleaner.TrayWindow";

    private readonly NativeTrayMethods.WindowProcedure _procedure;
    private readonly nint _window;
    private readonly nint _icon;
    private readonly uint _taskbarCreated;
    private readonly uint _identifier;
    private readonly bool _ownsWindowClass;
    private bool _added;
    private bool _disposed;

    /// <summary>Creates the icon, hidden until <see cref="Show"/> is called.</summary>
    /// <param name="toolTip">The text shown when the pointer rests on the icon.</param>
    public TrayIcon(string toolTip)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(toolTip);

        ToolTip = toolTip;
        _identifier = unchecked((uint)Environment.ProcessId);
        _procedure = OnWindowMessage;

        var instance = NativeTrayMethods.GetModuleHandle(null);

        var windowClass = new NativeTrayMethods.WindowClass
        {
            Size = (uint)Marshal.SizeOf<NativeTrayMethods.WindowClass>(),
            WindowProcedure = Marshal.GetFunctionPointerForDelegate(_procedure),
            Instance = instance,
            Cursor = NativeTrayMethods.LoadCursor(0, (nint)NativeTrayMethods.IdcArrow),
            ClassName = WindowClassName,
        };

        if (NativeTrayMethods.RegisterClassEx(ref windowClass) == 0)
        {
            var error = Marshal.GetLastWin32Error();

            // A class already registered by a living instance is not an error: two copies
            // of the program in one session are prevented elsewhere, and this only has to
            // work once.
            if (error != 1410)
            {
                throw new Win32Exception(error, "The notification-area window class could not be registered.");
            }

            _ownsWindowClass = false;
        }
        else
        {
            _ownsWindowClass = true;
        }

        _window = NativeTrayMethods.CreateWindowEx(
            0,
            WindowClassName,
            "Norlith Cleaner notification area",
            NativeTrayMethods.WindowStylePopup,
            0,
            0,
            0,
            0,
            0,
            0,
            instance,
            0);

        if (_window == 0)
        {
            // A constructor that throws leaves nothing to dispose, so a half-made icon has to
            // put back what it registered before it fails. Otherwise the class stays until the
            // process ends, and a later attempt to build an icon in the same process finds it
            // already there.
            var error = Marshal.GetLastWin32Error();
            ReleaseWindowClass(_ownsWindowClass);

            throw new Win32Exception(
                error,
                "The notification-area window could not be created.");
        }

        _taskbarCreated = NativeTrayMethods.RegisterWindowMessage("TaskbarCreated");

        if (_taskbarCreated == 0)
        {
            var error = Marshal.GetLastWin32Error();

            _ = NativeTrayMethods.DestroyWindow(_window);
            _window = 0;
            ReleaseWindowClass(_ownsWindowClass);

            throw new Win32Exception(
                error,
                "The Explorer-restart message could not be registered.");
        }

        // This window belongs to an elevated process and Explorer runs at medium integrity.
        // Windows blocks a message sent from a lower-integrity process to a higher one, so
        // Explorer's broadcast would never arrive here and the icon would not come back after
        // a real Explorer restart. Allowing this one message is what makes the recovery below
        // reachable in practice; the probe's own message cannot show the difference, because
        // it is sent from this process to this process.
        if (!NativeTrayMethods.ChangeWindowMessageFilterEx(
                _window,
                _taskbarCreated,
                NativeTrayMethods.MessageFilterAllow,
                0))
        {
            // Not fatal: the icon still appears and still takes clicks. What is lost is the
            // recovery from an Explorer restart, so the failure is recorded and the probe
            // reports it instead of passing a check it did not really run.
            SetupFailure = new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The Explorer-restart message could not be allowed through the integrity filter.");
        }

        _icon = LoadIcon();
    }

    /// <summary>Unregisters the window class when this object registered it.</summary>
    private static void ReleaseWindowClass(bool registeredHere)
    {
        if (!registeredHere)
        {
            return;
        }

        _ = NativeTrayMethods.UnregisterClass(
            WindowClassName,
            NativeTrayMethods.GetModuleHandle(null));
    }

    /// <summary>Whether the icon is currently in the notification area.</summary>
    public bool IsShowing => _added;

    /// <summary>
    /// Why the icon could not be set up to hear Explorer's restart broadcast, or null.
    /// </summary>
    /// <remarks>
    /// The icon still works when this is set. What does not work is coming back after a real
    /// Explorer restart, which is the one event that removes a working icon without telling
    /// its owner.
    /// </remarks>
    public Exception? SetupFailure { get; private set; }

    /// <summary>Raised when the icon is clicked with the left button.</summary>
    public event EventHandler? Activated;

    /// <summary>Raised when the icon is clicked with the right button.</summary>
    public event EventHandler<TrayMenuRequest>? MenuRequested;

    /// <summary>The text shown when the pointer rests on the icon.</summary>
    public string ToolTip { get; private set; }

    /// <summary>The command the user chose from the icon's menu.</summary>
    public static class Command
    {
        /// <summary>Show the window.</summary>
        public const int Open = 1;

        /// <summary>Run the selected operations.</summary>
        public const int Clean = 2;

        /// <summary>Close the program.</summary>
        public const int Exit = 3;
    }

    /// <summary>
    /// Shows the icon's menu at a screen position and returns the command chosen.
    /// </summary>
    /// <param name="x">Screen X, in pixels.</param>
    /// <param name="y">Screen Y, in pixels.</param>
    /// <returns>The chosen command, or zero if the menu was dismissed.</returns>
    public int ShowMenu(int x, int y)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        var menu = NativeTrayMethods.CreatePopupMenu();

        if (menu == 0)
        {
            return 0;
        }

        try
        {
            _ = NativeTrayMethods.AppendMenu(menu, NativeTrayMethods.MenuString, Command.Open, "Open Norlith Cleaner");
            _ = NativeTrayMethods.AppendMenu(menu, NativeTrayMethods.MenuString, Command.Clean, "Clean now");
            _ = NativeTrayMethods.AppendMenu(menu, NativeTrayMethods.MenuSeparator, 0, null);
            _ = NativeTrayMethods.AppendMenu(menu, NativeTrayMethods.MenuString, Command.Exit, "Exit");

            // The menu only closes when it is clicked away from if its owner is in front,
            // which is what makes the next message necessary.
            _ = NativeTrayMethods.SetForegroundWindow(_window);

            var command = NativeTrayMethods.TrackPopupMenu(
                menu,
                NativeTrayMethods.TrackPopupRightButton | NativeTrayMethods.TrackPopupReturnCommand,
                x,
                y,
                0,
                _window,
                0);

            _ = NativeTrayMethods.PostMessage(_window, NativeTrayMethods.WindowNull, 0, 0);

            return command;
        }
        finally
        {
            _ = NativeTrayMethods.DestroyMenu(menu);
        }
    }

    /// <summary>Puts the icon in the notification area.</summary>
    /// <exception cref="Win32Exception">Windows refused to add the icon.</exception>
    public void Show()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        if (_added)
        {
            return;
        }

        var data = CreateIconData(NativeTrayMethods.NotifyFlagIcon
            | NativeTrayMethods.NotifyFlagTip
            | NativeTrayMethods.NotifyFlagMessage);

        if (!NativeTrayMethods.ShellNotifyIcon(NativeTrayMethods.NotifyAdd, ref data))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The notification-area icon could not be added.");
        }

        _added = true;
    }

    /// <summary>
    /// Sends the message Explorer broadcasts when it restarts, to prove the icon comes back.
    /// </summary>
    /// <remarks>
    /// Explorer restarted is the one event that removes a working icon without telling the
    /// program that owns it, and the recovery is a message handler that nothing else can
    /// exercise. Sending the same registered message to the same window is what Explorer
    /// does; the difference is that this call happens on purpose and can be checked.
    /// </remarks>
    /// <returns>
    /// Whether the icon is showing again after the message. False when the icon could not be
    /// taken away in the first place, because then nothing about the recovery was tested.
    /// </returns>
    public bool RestoreAfterShellRestart()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        // Explorer's restart takes every icon with it, so the state the handler is written for
        // is "the icon is gone". Removing it first reproduces that. Adding a second icon under
        // an identifier the shell already holds would fail for a reason that has nothing to do
        // with the recovery being tested, and would pass this check without the handler ever
        // having to add anything back.
        if (!Remove())
        {
            return false;
        }

        // The message this sends is the same one Explorer broadcasts, but it is sent from this
        // process and so is not subject to the integrity filter a real broadcast meets. Without
        // the filter in place there is nothing to prove, and a pass here would be a claim the
        // check cannot make.
        if (SetupFailure is not null)
        {
            return false;
        }

        // A failure trapped by an earlier click belongs to that click, not to this.
        LastFailure = null;

        _ = NativeTrayMethods.SendMessage(_window, _taskbarCreated, 0, 0);

        return IsShowing && LastFailure is null;
    }

    /// <summary>Takes the icon out of the notification area, if it is there.</summary>
    /// <returns>Whether the icon is gone, including when it was already gone.</returns>
    private bool Remove()
    {
        if (!_added)
        {
            return true;
        }

        var data = CreateIconData(NativeTrayMethods.NotifyFlagIcon);

        // The shell's answer decides whether the icon is gone. Clearing the flag regardless
        // would record a removal that did not happen: the tool tip would stop updating and
        // Dispose would not try again, while the icon stayed on screen.
        if (!NativeTrayMethods.ShellNotifyIcon(NativeTrayMethods.NotifyDelete, ref data))
        {
            return false;
        }

        _added = false;

        return true;
    }

    /// <summary>Changes the text shown when the pointer rests on the icon.</summary>
    /// <param name="toolTip">The new text.</param>
    public void UpdateToolTip(string toolTip)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(toolTip);
        ObjectDisposedException.ThrowIf(_disposed, this);

        if (string.Equals(ToolTip, toolTip, StringComparison.Ordinal))
        {
            return;
        }

        ToolTip = toolTip;

        if (!_added)
        {
            return;
        }

        var data = CreateIconData(NativeTrayMethods.NotifyFlagTip);

        // A failed tool tip update is not worth a dialog: the icon is still there and still
        // clickable, and the figure on it is a convenience.
        _ = NativeTrayMethods.ShellNotifyIcon(NativeTrayMethods.NotifyModify, ref data);
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        // Best effort: this is the end of the icon either way, and the shell removes an icon
        // whose window has gone when the process ends.
        _ = Remove();

        if (_icon != 0)
        {
            _ = NativeTrayMethods.DestroyIcon(_icon);
        }

        if (_window != 0)
        {
            _ = NativeTrayMethods.DestroyWindow(_window);
        }

        ReleaseWindowClass(_ownsWindowClass);
    }

    private nint OnWindowMessage(nint window, uint message, nint wParam, nint lParam)
    {
        if (message == _taskbarCreated)
        {
            // Explorer restarted and took every icon with it. Adding the icon again is what
            // keeps this program reachable.
            _added = false;

            try
            {
                Show();
            }
            catch (Win32Exception exception)
            {
                // The shell was not ready to take the icon back. An exception thrown out of
                // a window procedure cannot be handled by anyone and ends the process, so the
                // failure is recorded and announced instead. The announcement is what lets the
                // window come back if it was hidden: with no icon and no window there would be
                // nothing left to reach.
                LastFailure = exception;

                try
                {
                    RecoveryFailed?.Invoke(this, EventArgs.Empty);
                }
                catch (Exception handlerFailure) when (handlerFailure is not OutOfMemoryException)
                {
                    LastFailure = handlerFailure;
                }
            }

            return 0;
        }

        if (message != NativeTrayMethods.IconMessage)
        {
            return NativeTrayMethods.DefWindowProc(window, message, wParam, lParam);
        }

        try
        {
            switch ((int)(lParam & 0xFFFF))
            {
                case NativeTrayMethods.WindowLeftButtonUp:
                    Activated?.Invoke(this, EventArgs.Empty);
                    return 0;

                case NativeTrayMethods.WindowRightButtonUp:
                    if (NativeTrayMethods.GetCursorPos(out var point))
                    {
                        MenuRequested?.Invoke(this, new TrayMenuRequest(point.X, point.Y));
                    }

                    return 0;

                default:
                    return 0;
            }
        }
        catch (Exception exception) when (exception is not OutOfMemoryException)
        {
            // The same rule as the restart above: an exception let out of a window procedure
            // reaches nobody and ends the program. A click that did not do what it should is
            // recoverable by clicking again; the program disappearing while it holds memory
            // rights is not, so the failure is kept and the message is swallowed.
            LastFailure = exception;

            return 0;
        }
    }

    /// <summary>Raised when the icon could not be put back after an Explorer restart.</summary>
    /// <remarks>
    /// The window has to know: an icon that is gone while the window is hidden leaves the
    /// program with nothing on screen and no way back to it.
    /// </remarks>
    public event EventHandler? RecoveryFailed;

    /// <summary>The last failure a window message produced, or null.</summary>
    /// <remarks>
    /// Nothing in the window procedure is allowed to throw, so a failure is recorded here
    /// instead of being lost silently.
    /// </remarks>
    public Exception? LastFailure { get; private set; }

    private NativeTrayMethods.NotifyIconData CreateIconData(uint flags)
    {
        var data = new NativeTrayMethods.NotifyIconData
        {
            Size = (uint)sizeof(NativeTrayMethods.NotifyIconData),
            Window = _window,
            Id = _identifier,
            Flags = flags,
            CallbackMessage = NativeTrayMethods.IconMessage,
            Icon = _icon,
        };

        // The buffer lives in a local structure, so it is already fixed and its address can
        // be taken directly.
        SetText(data.Tip, ToolTip);

        return data;
    }

    private static void SetText(char* destination, string value)
    {
        var length = Math.Min(value.Length, 127);

        for (var index = 0; index < length; index++)
        {
            destination[index] = value[index];
        }

        destination[length] = '\0';
    }

    private static nint LoadIcon()
    {
        var path = Environment.ProcessPath;

        if (!string.IsNullOrEmpty(path)
            && NativeTrayMethods.ExtractIconEx(path, 0, out var large, out var small, 1) > 0)
        {
            if (small != 0)
            {
                if (large != 0)
                {
                    _ = NativeTrayMethods.DestroyIcon(large);
                }

                return small;
            }

            if (large != 0)
            {
                return large;
            }
        }

        // A program with no icon of its own still needs something in the notification area.
        return NativeTrayMethods.LoadIcon(0, (nint)32512);
    }
}
