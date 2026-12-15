using System.Runtime.InteropServices;

namespace NorlithCleaner.Probe;

/// <summary>
/// Holds a top-level window in front while the program starts, as an excluded program, and
/// records whether a rail window appears before the foreground leaves the held window.
/// </summary>
/// <remarks>
/// The window lives on its own thread with a message pump so it stays responsive while the
/// program initialises. Watching stops when the foreground leaves the held window, because
/// that is the moment the policy allows the rail; a rail window seen before that is a leak.
/// If the program has not taken the foreground once its main window is on screen, the watcher
/// hands the foreground to that window, or destroys the held window as a last resort. The
/// window is destroyed before the check ends.
/// </remarks>
internal sealed partial class StartupWatch : IDisposable
{
    private const uint WsOverlappedWindow = 0x00CF0000;
    private const uint WsVisible = 0x10000000;
    private const int SwShow = 5;
    private const uint PmRemove = 0x0001;
    private const uint VkMenu = 0x12;
    private const uint KeyEventKeyUp = 0x0002;
    private const int WmMainSeenSettleMs = 250;

    private readonly Thread _thread;
    private readonly ManualResetEventSlim _ready = new(false);
    private volatile bool _stop;
    private volatile int _processId;
    private nint _window;
    private bool _foreground;

    /// <summary>Creates the watcher and waits for its window to be in front.</summary>
    public StartupWatch()
    {
        _thread = new Thread(Run)
        {
            IsBackground = true,
            Name = "NorlithCleaner excluded foreground",
        };
        _thread.Start();
        _ = _ready.Wait(TimeSpan.FromSeconds(10));
    }

    /// <summary>Whether the excluded window was the foreground window when the program started.</summary>
    public bool Foreground => _foreground;

    /// <summary>Whether the rail was seen visible while the excluded window was still in front.</summary>
    public bool Leaked { get; private set; }

    /// <summary>Whether the foreground left the excluded window during the run.</summary>
    public bool Allowed { get; private set; }

    /// <summary>Whether the program's main window came on screen while the excluded window was in front.</summary>
    public bool MainSeen { get; private set; }

    /// <summary>Whether the excluded window had to be destroyed to release the foreground.</summary>
    public bool Released { get; private set; }

    /// <summary>Names the program process whose rail windows are watched.</summary>
    /// <param name="processId">The process id returned by starting the program.</param>
    public void Attach(int processId) => _processId = processId;

    /// <summary>Stops the watcher thread and waits for its window to be gone.</summary>
    public void Stop()
    {
        _stop = true;

        if (_thread.IsAlive)
        {
            _ = _thread.Join(TimeSpan.FromSeconds(5));
        }
    }

    /// <summary>Reports what the watcher observed.</summary>
    /// <returns>The observation as one line of fields.</returns>
    public string Describe() =>
        "foreground=" + (Foreground ? "yes" : "no")
        + " allowed=" + (Allowed ? "yes" : "no")
        + " leaked=" + (Leaked ? "yes" : "no")
        + " main=" + (MainSeen ? "yes" : "no")
        + " released=" + (Released ? "yes" : "no");

    /// <inheritdoc />
    public void Dispose()
    {
        Stop();
        _ready.Dispose();
    }

    private void Run()
    {
        _window = CreateWindowExW(
            0,
            "STATIC",
            "Excluded foreground check",
            WsOverlappedWindow | WsVisible,
            40,
            40,
            360,
            140,
            0,
            0,
            0,
            0);

        if (_window == 0)
        {
            _ready.Set();
            return;
        }

        _ = ShowWindow(_window, SwShow);
        Pump();
        _ = SetForegroundWindow(_window);
        Pump();

        if (GetForegroundWindow() != _window)
        {
            // The alt tap releases the foreground lock on the interactive desktop so this
            // process may put its own window in front.
            KeybdEvent(VkMenu, 0, 0);
            KeybdEvent(VkMenu, 0, KeyEventKeyUp);
            Pump();
            _ = SetForegroundWindow(_window);
            Pump();
        }

        _foreground = GetForegroundWindow() == _window;
        _ready.Set();

        if (_foreground)
        {
            Loop();
        }

        if (_window != 0)
        {
            _ = DestroyWindow(_window);
            _window = 0;
            Pump();
        }
    }

    private void Loop()
    {
        long mainSeenAt = 0;

        while (!_stop)
        {
            Pump();

            var pid = _processId;

            if (pid != 0)
            {
                if (GetForegroundWindow() != _window)
                {
                    ObserveForegroundChange(pid);
                    Allowed = true;
                    return;
                }

                var state = Inspect(pid);

                if (state.RailVisible)
                {
                    Leaked = true;
                }

                if (state.MainHandle == 0)
                {
                    Thread.Sleep(5);
                    continue;
                }

                MainSeen = true;

                if (mainSeenAt == 0)
                {
                    mainSeenAt = Environment.TickCount64;
                    Thread.Sleep(5);
                    continue;
                }

                if (Environment.TickCount64 - mainSeenAt < WmMainSeenSettleMs)
                {
                    Thread.Sleep(5);
                    continue;
                }

                // The main window is up, so the rail's startup decision was made with this
                // excluded window in front. Hand the foreground to the program so the policy
                // allows the rail; if Windows refuses, destroy this window to release it.
                _ = SetForegroundWindow(state.MainHandle);

                for (var attempt = 0; attempt < 30; attempt++)
                {
                    Pump();

                    if (GetForegroundWindow() != _window)
                    {
                        ObserveForegroundChange(pid);
                        Allowed = true;
                        return;
                    }

                    if (Inspect(pid).RailVisible)
                    {
                        Leaked = true;
                    }

                    Thread.Sleep(10);
                }

                Released = true;
                var previous = _window;
                _ = DestroyWindow(previous);
                _window = 0;
                Pump();
                Allowed = GetForegroundWindow() != previous;
                return;
            }

            Thread.Sleep(5);
        }
    }

    /// <summary>Records what took the foreground when the held window lost it.</summary>
    /// <param name="processId">The program process whose rail windows are watched.</param>
    /// <remarks>
    /// A rail window that took the foreground from the excluded window is a leak: it appeared
    /// while the policy still had to hold it hidden, and the early foreground-loss return used
    /// to miss exactly that case. A transition to the program's own main window is the normal
    /// startup path and records the main window so the probe can require that handoff. The
    /// foreground window is classified from its own process and title rather than from the
    /// last enumeration, because the main window can become foreground just before Windows
    /// reports it visible to an enumeration and that race used to leave the handoff unproven.
    /// </remarks>
    private void ObserveForegroundChange(int processId)
    {
        var foreground = GetForegroundWindow();

        if (foreground == 0 || foreground == _window)
        {
            return;
        }

        GetWindowThreadProcessId(foreground, out var owner);

        if (owner != (uint)processId)
        {
            return;
        }

        var title = ReadTitle(foreground);

        if (string.Equals(title, "Norlith Cleaner", StringComparison.Ordinal))
        {
            MainSeen = true;
        }
        else if (IsRailTitle(title) && IsWindowVisible(foreground))
        {
            Leaked = true;
        }
    }

    private static bool IsRailTitle(string title) =>
        title.StartsWith("Norlith Rail", StringComparison.Ordinal)
        || title.StartsWith("Norlith rail", StringComparison.Ordinal);

    private static WindowState Inspect(int processId)
    {
        nint main = 0;
        var railVisible = false;

        _ = EnumWindows(
            (window, data) =>
            {
                GetWindowThreadProcessId(window, out var owner);

                if (owner != (uint)processId || !IsWindowVisible(window))
                {
                    return true;
                }

                var title = ReadTitle(window);

                if (title == "Norlith Cleaner")
                {
                    main = window;
                }
                else if (IsRailTitle(title))
                {
                    railVisible = true;
                }

                return true;
            },
            0);

        return new WindowState(main, railVisible);
    }

    private static string ReadTitle(nint window)
    {
        var buffer = new char[256];
        var length = GetWindowTextW(window, buffer, buffer.Length);

        return length > 0 ? new string(buffer, 0, Math.Min(length, buffer.Length)) : string.Empty;
    }

    private static void Pump()
    {
        var message = default(NativeMessage);

        while (PeekMessageW(ref message, 0, 0, 0, PmRemove))
        {
            _ = TranslateMessage(ref message);
            _ = DispatchMessageW(ref message);
        }
    }

    private readonly record struct WindowState(nint MainHandle, bool RailVisible);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeMessage
    {
        public nint Handle;
        public uint Message;
        public nuint WParam;
        public nint LParam;
        public uint Time;
        public int X;
        public int Y;
        public uint Private;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private delegate bool EnumWindowsProc(nint window, nint data);

    [LibraryImport("user32.dll", EntryPoint = "CreateWindowExW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateWindowExW(
        uint exStyle,
        string className,
        string windowName,
        uint style,
        int x,
        int y,
        int width,
        int height,
        nint parent,
        nint menu,
        nint instance,
        nint param);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ShowWindow(nint window, int command);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint window);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DestroyWindow(nint window);

    [LibraryImport("user32.dll", EntryPoint = "keybd_event")]
    private static partial void KeybdEventNative(byte virtualKey, byte scanCode, uint flags, nuint extra);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PeekMessageW(
        ref NativeMessage message,
        nint window,
        uint filterMin,
        uint filterMax,
        uint remove);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool TranslateMessage(ref NativeMessage message);

    [LibraryImport("user32.dll")]
    private static partial nint DispatchMessageW(ref NativeMessage message);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumWindowsProc callback, nint data);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsWindowVisible(nint window);

    [LibraryImport("user32.dll")]
    private static partial uint GetWindowThreadProcessId(nint window, out uint processId);

    [DllImport("user32.dll", EntryPoint = "GetWindowTextW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern int GetWindowTextW(nint window, [Out] char[] buffer, int length);

    private static void KeybdEvent(uint virtualKey, uint scanCode, uint flags) =>
        KeybdEventNative((byte)virtualKey, (byte)scanCode, flags, 0);
}
