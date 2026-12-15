using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Windows.Graphics;

namespace NorlithCleaner;

/// <summary>
/// Sizes and places a borderless window so its client area is exactly the rectangle asked for.
/// </summary>
/// <remarks>
/// <para>
/// <see cref="AppWindow.MoveAndResize"/> positions a window including its invisible frame.
/// Every surface here is laid out against the client area, so placing the window at the
/// requested rectangle leaves the content inset by that frame: a pale edge on screen, and a
/// panel a few pixels away from where it was meant to sit. The window is moved once,
/// measured, and moved again with the frame added to the outside and taken off the origin.
/// </para>
/// <para>
/// The rail and the panels beside it each go through this, so the two cannot disagree about
/// where the client area of a window is.
/// </para>
/// </remarks>
internal static partial class RailWindowPlacement
{
    /// <summary>Moves a window so its client area is the rectangle given.</summary>
    /// <param name="appWindow">The window to move.</param>
    /// <param name="handle">The window's native handle, or zero before it exists.</param>
    /// <param name="target">The client rectangle, in physical pixels.</param>
    public static void PlaceClient(AppWindow appWindow, nint handle, RectInt32 target)
    {
        ArgumentNullException.ThrowIfNull(appWindow);

        appWindow.MoveAndResize(target);

        if (handle == 0)
        {
            return;
        }

        var window = default(WindowRect);
        var client = default(WindowRect);

        if (!GetWindowRect(handle, ref window) || !GetClientRect(handle, ref client))
        {
            return;
        }

        var origin = default(NativePoint);

        if (!ClientToScreen(handle, ref origin))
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

        appWindow.MoveAndResize(new RectInt32(
            target.X - insetLeft,
            target.Y - insetTop,
            target.Width + extraWidth,
            target.Height + extraHeight));
    }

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
}
