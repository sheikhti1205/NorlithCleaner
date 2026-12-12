using System.Diagnostics;
using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>What is in front right now, as far as the rail cares.</summary>
/// <param name="ProcessName">The program's file name, or null when it could not be read.</param>
/// <param name="Left">Left edge of its window, in physical pixels.</param>
/// <param name="Top">Top edge of its window.</param>
/// <param name="Right">Right edge of its window.</param>
/// <param name="Bottom">Bottom edge of its window.</param>
/// <param name="ClassName">Its window class, which is how the shell is told apart.</param>
public sealed record ForegroundApp(
    string? ProcessName,
    int Left,
    int Top,
    int Right,
    int Bottom,
    string? ClassName);

/// <summary>
/// Reports the window that comes to the front.
/// </summary>
/// <remarks>
/// <para>
/// A shell hook is used rather than a timer: the rail has to know the moment a game goes
/// fullscreen, and asking Windows periodically would cost more than the whole sampler.
/// </para>
/// <para>
/// The hook is delivered on the thread that installs it, which must be pumping messages.
/// That is the interface thread, and it is where the rail lives anyway, so the event arrives
/// already on the right thread.
/// </para>
/// </remarks>
public sealed partial class ForegroundWindowWatcher : IDisposable{
    private const uint WinEventOutOfContext = 0;
    private const uint WinEventSkipOwnProcess = 2;
    private const int EventSystemForeground = 0x0003;

    private readonly WinEventDelegate _callback;
    private nint _hook;
    private bool _disposed;

    /// <summary>Installs the hook.</summary>
    public ForegroundWindowWatcher()
    {
        // The delegate is a field so it is not collected while Windows still holds it: that
        // would turn the next foreground change into a crash.
        _callback = OnForegroundChanged;

        try
        {
            _hook = SetWinEventHook(
                EventSystemForeground,
                EventSystemForeground,
                0,
                _callback,
                0,
                0,
                WinEventOutOfContext | WinEventSkipOwnProcess);
        }
        catch (DllNotFoundException)
        {
            _hook = 0;
        }
        catch (EntryPointNotFoundException)
        {
            _hook = 0;
        }
    }

    /// <summary>Raised when a different window comes to the front.</summary>
    /// <remarks>
    /// Also raised once by <see cref="Describe"/> when the rail starts, so the first state is
    /// the same shape as every later one.
    /// </remarks>
    public event EventHandler<ForegroundApp>? Changed;

    /// <summary>Whether the hook is installed.</summary>
    public bool IsListening => _hook != 0;

    /// <summary>Describes whatever is in front now.</summary>
    /// <returns>The window, or null when there is none.</returns>
    public static ForegroundApp? Describe()
    {
        var window = GetForegroundWindow();

        if (window == 0)
        {
            return null;
        }

        return Describe(window);
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;

        if (_hook != 0)
        {
            UnhookWinEvent(_hook);
            _hook = 0;
        }
    }

    /// <summary>Raises the event for the window that is in front now.</summary>
    public void Announce() => OnForegroundChanged(0, EventSystemForeground, 0, 0, 0, 0);

    private void OnForegroundChanged(
        nint hook,
        uint eventType,
        nint window,
        int objectId,
        int childId,
        uint threadId)
    {
        if (_disposed)
        {
            return;
        }

        var described = Describe();

        if (described is not null)
        {
            Changed?.Invoke(this, described);
        }
    }

    private static ForegroundApp Describe(nint window)
    {
        var className = ReadClassName(window);
        string? processName = null;

        _ = GetWindowThreadProcessId(window, out var processId);

        if (processId != 0)
        {
            try
            {
                using var process = Process.GetProcessById((int)processId);
                processName = process.ProcessName + ".exe";
            }
            catch (Exception exception) when (
                exception is ArgumentException
                or InvalidOperationException
                or System.ComponentModel.Win32Exception)
            {
                // An elevated or protected process cannot be opened for its name. That is not
                // a reason to hide the rail, so the name is left out and the rest is kept.
            }
        }

        var rect = default(Rect);

        if (!GetWindowRect(window, ref rect))
        {
            rect = default;
        }

        return new ForegroundApp(processName, rect.Left, rect.Top, rect.Right, rect.Bottom, className);
    }

    private static string? ReadClassName(nint window)
    {
        // A plain character buffer rather than a StringBuilder: the class name is a fixed
        // number of characters, and a buffer is what the interop analysis asks a P/Invoke to
        // take so nothing here depends on a builder being written into.
        var buffer = new char[256];
        var length = GetClassName(window, buffer, buffer.Length);

        if (length <= 0)
        {
            return null;
        }

        var end = Array.IndexOf(buffer, '\0', 0, Math.Min(length, buffer.Length));

        return new string(buffer, 0, end < 0 ? Math.Min(length, buffer.Length) : end);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect
    {
        public int Left;

        public int Top;

        public int Right;

        public int Bottom;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate void WinEventDelegate(
        nint hook,
        uint eventType,
        nint window,
        int objectId,
        int childId,
        uint threadId);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern nint SetWinEventHook(
        int eventMin,
        int eventMax,
        nint module,
        WinEventDelegate callback,
        uint processId,
        uint threadId,
        uint flags);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool UnhookWinEvent(nint hook);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial uint GetWindowThreadProcessId(nint window, out uint processId);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetWindowRect(nint window, ref Rect rect);

    [DllImport("user32.dll", EntryPoint = "GetClassNameW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern int GetClassName(
        nint window,
        [Out] char[] buffer,
        int length);
}
