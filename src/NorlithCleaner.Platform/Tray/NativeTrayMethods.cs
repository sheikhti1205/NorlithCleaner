using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Tray;

/// <summary>
/// The Windows calls behind a notification-area icon.
/// </summary>
/// <remarks>
/// The icon needs a window to receive its clicks, and the window must be an ordinary hidden
/// window rather than a message-only one: message-only windows are excluded from broadcast
/// messages, and the one broadcast that matters here is the one Explorer sends when it
/// restarts, which is how the icon gets put back.
/// </remarks>
internal static unsafe partial class NativeTrayMethods
{
    internal const uint WindowMessageApp = 0x8000;

    /// <summary>The message Explorer broadcasts when it has restarted.</summary>
    internal const uint TaskbarCreatedMessageId = 0;

    /// <summary>
    /// <c>MSGFLT_ALLOW</c> for <c>ChangeWindowMessageFilterEx</c>: let this message through
    /// from a process at a lower integrity level.
    /// </summary>
    internal const uint MessageFilterAllow = 1;

    internal const int IconMessage = (int)WindowMessageApp + 1;

    internal const uint NotifyAdd = 0;
    internal const uint NotifyModify = 1;
    internal const uint NotifyDelete = 2;

    internal const uint NotifyFlagMessage = 0x00000001;
    internal const uint NotifyFlagIcon = 0x00000002;
    internal const uint NotifyFlagTip = 0x00000004;

    internal const int WindowLeftButtonUp = 0x0202;
    internal const int WindowRightButtonUp = 0x0205;

    internal const int IdcArrow = 32512;

    internal const uint WindowStylePopup = 0x80000000;

    internal const uint TrackPopupRightButton = 0x0002;
    internal const uint TrackPopupReturnCommand = 0x0100;
    internal const uint MenuString = 0x00000000;
    internal const uint MenuSeparator = 0x00000800;

    internal const uint WindowNull = 0x0000;

    /// <summary>The window procedure the hidden window is created with.</summary>
    internal delegate nint WindowProcedure(nint window, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll", EntryPoint = "LoadIconW", SetLastError = true)]
    internal static partial nint LoadIcon(nint instance, nint name);

    [LibraryImport("user32.dll", EntryPoint = "CreatePopupMenu", SetLastError = true)]
    internal static partial nint CreatePopupMenu();

    [LibraryImport("user32.dll", EntryPoint = "DestroyMenu", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool DestroyMenu(nint menu);

    [LibraryImport("user32.dll", EntryPoint = "AppendMenuW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool AppendMenu(nint menu, uint flags, nint item, string? text);

    [LibraryImport("user32.dll", EntryPoint = "TrackPopupMenu", SetLastError = true)]
    internal static partial int TrackPopupMenu(
        nint menu,
        uint flags,
        int x,
        int y,
        int reserved,
        nint window,
        nint rectangle);

    [LibraryImport("user32.dll", EntryPoint = "SetForegroundWindow", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool SetForegroundWindow(nint window);

    [LibraryImport("user32.dll", EntryPoint = "PostMessageW", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool PostMessage(nint window, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll", EntryPoint = "SendMessageW", SetLastError = true)]
    internal static partial nint SendMessage(nint window, uint message, nint wParam, nint lParam);

    /// <summary>
    /// Changes which messages a window accepts from processes at a lower integrity level.
    /// </summary>
    /// <remarks>
    /// The last parameter is optional to Windows and null is what the documented call passes
    /// when it only wants the filter changed.
    /// </remarks>
    [LibraryImport("user32.dll", EntryPoint = "ChangeWindowMessageFilterEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool ChangeWindowMessageFilterEx(
        nint window,
        uint message,
        uint action,
        nint changeFilter);

    [LibraryImport("shell32.dll", EntryPoint = "Shell_NotifyIconW", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool ShellNotifyIcon(uint message, ref NotifyIconData data);

    [LibraryImport("user32.dll", EntryPoint = "UnregisterClassW", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool UnregisterClass(
        [MarshalAs(UnmanagedType.LPWStr)] string className,
        nint instance);

    // Declaration through DllImport rather than the source generator, because the class
    // structure carries two strings and the generator accepts only unmanaged structures.
    [DllImport("user32.dll", EntryPoint = "RegisterClassExW", CharSet = CharSet.Unicode, SetLastError = true)]
    internal static extern ushort RegisterClassEx(ref WindowClass windowClass);

    [LibraryImport("user32.dll", EntryPoint = "CreateWindowExW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    internal static partial nint CreateWindowEx(
        uint extendedStyle,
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
        nint parameter);

    [LibraryImport("user32.dll", EntryPoint = "DestroyWindow", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool DestroyWindow(nint window);

    [LibraryImport("user32.dll", EntryPoint = "DefWindowProcW")]
    internal static partial nint DefWindowProc(nint window, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll", EntryPoint = "RegisterWindowMessageW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial uint RegisterWindowMessage(string message);

    [LibraryImport("user32.dll", EntryPoint = "LoadCursorW", SetLastError = true)]
    internal static partial nint LoadCursor(nint instance, nint cursor);

    [LibraryImport("user32.dll", EntryPoint = "GetCursorPos", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool GetCursorPos(out Point point);

    [LibraryImport("shell32.dll", EntryPoint = "ExtractIconExW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial uint ExtractIconEx(
        string file,
        int index,
        out nint large,
        out nint small,
        uint count);

    [LibraryImport("user32.dll", EntryPoint = "DestroyIcon", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static partial bool DestroyIcon(nint icon);

    [LibraryImport("kernel32.dll", EntryPoint = "GetModuleHandleW", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial nint GetModuleHandle(string? name);

    /// <summary>A screen position, in pixels.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct Point
    {
        internal int X;
        internal int Y;
    }

    /// <summary>The data one notification-area icon is described by.</summary>
    /// <remarks>
    /// The layout is the 64-bit one, 976 bytes: the tool tip, the balloon text and the
    /// title are fixed character buffers, and the padding after the first field is what
    /// makes the window handle land on its required eight-byte boundary. The size is
    /// written into <see cref="Size"/> because that is how this structure is versioned.
    /// </remarks>
    [StructLayout(LayoutKind.Sequential)]
    internal struct NotifyIconData
    {
        internal uint Size;
        internal nint Window;
        internal uint Id;
        internal uint Flags;
        internal uint CallbackMessage;
        internal nint Icon;
        internal fixed char Tip[128];
        internal uint State;
        internal uint StateMask;
        internal fixed char Info[256];
        internal uint TimeoutOrVersion;
        internal fixed char InfoTitle[64];
        internal uint InfoFlags;
        internal Guid Item;
        internal nint BalloonIcon;
    }

    /// <summary>The class one hidden window is registered from.</summary>
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    internal struct WindowClass
    {
        internal uint Size;
        internal uint Style;
        internal nint WindowProcedure;
        internal int ClassExtra;
        internal int WindowExtra;
        internal nint Instance;
        internal nint Icon;
        internal nint Cursor;
        internal nint Background;

        [MarshalAs(UnmanagedType.LPWStr)]
        internal string? MenuName;

        [MarshalAs(UnmanagedType.LPWStr)]
        internal string ClassName;

        internal nint SmallIcon;
    }
}
