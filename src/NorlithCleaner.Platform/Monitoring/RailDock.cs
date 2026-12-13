using System.Runtime.InteropServices;
using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Reserves a strip of the desktop for the rail, the way the taskbar reserves its own.
/// </summary>
/// <remarks>
/// <para>
/// Windows already has a mechanism for this: an appbar registers a rectangle and the shell
/// keeps maximised windows and the work area clear of it. Using it means the rail does not
/// have to watch for other programs maximising and move them itself.
/// </para>
/// <para>
/// A reservation can fail. The shell may refuse the rectangle, another program may already
/// hold that edge, or the message may not be answered at all. Every call here reports that
/// rather than throwing, and the rail falls back to its overlay behaviour, which needs
/// nothing from the shell.
/// </para>
/// </remarks>
public sealed partial class RailDock : IDisposable
{
    private const int AppBarNew = 0;
    private const int AppBarRemove = 1;
    private const int AppBarQueryPos = 2;
    private const int AppBarSetPos = 3;

    private nint _window;
    private bool _registered;
    private bool _disposed;

    /// <summary>Registers a window as an appbar.</summary>
    /// <param name="window">The rail's window handle.</param>
    /// <returns>True when the shell accepted the registration.</returns>
    /// <remarks>
    /// The callback message is zero on purpose: this is a fixed strip, not one that docks and
    /// undocks with the pointer, so the shell has nothing to tell it. The shell moves other
    /// windows and keeps their work areas clear of the reservation itself; a strip that asked
    /// to be told about every change would only have to answer that nothing had changed.
    /// </remarks>
    public bool Register(nint window)
    {
        if (_registered || _disposed || window == 0)
        {
            return _registered;
        }

        var data = new AppBarData
        {
            Size = Marshal.SizeOf<AppBarData>(),
            Window = window,
            CallbackMessage = 0,
        };

        _window = window;
        _registered = SHAppBarMessage(AppBarNew, ref data) != 0;

        return _registered;
    }

    /// <summary>Reserves a strip at one edge.</summary>
    /// <param name="layout">The strip to reserve, in physical pixels.</param>
    /// <param name="edge">The edge it is attached to.</param>
    /// <param name="workArea">The display's work area, which is what the shell adjusts.</param>
    /// <returns>True when the reservation is in force.</returns>
    /// <remarks>
    /// The rectangle is offered to the shell, which answers with the part of it that is still
    /// free. The strip is then pinned to the edge it belongs to, while its extent along that
    /// edge follows the shell's answer: a taskbar or another reserved strip already there is
    /// kept clear of, and the rail is flush with the screen edge instead of floating a few
    /// pixels in from it.
    /// </remarks>
    public bool Reserve(RailLayout layout, RailEdge edge, RailMonitorArea workArea)
    {
        if (!_registered || _disposed)
        {
            return false;
        }

        var data = new AppBarData
        {
            Size = Marshal.SizeOf<AppBarData>(),
            Window = _window,
            CallbackMessage = 0,
            Edge = EdgeNumber(edge),
            Rectangle = new Rect
            {
                Left = layout.X,
                Top = layout.Y,
                Right = layout.X + layout.Width,
                Bottom = layout.Y + layout.Height,
            },
        };

        _ = SHAppBarMessage(AppBarQueryPos, ref data);

        // The shell may have narrowed either side; the reserved strip follows its answer.
        var answer = data.Rectangle;

        if (edge == RailEdge.Left)
        {
            answer.Right = workArea.X + layout.Width;
        }
        else if (edge == RailEdge.Right)
        {
            answer.Left = workArea.X + workArea.Width - layout.Width;
        }
        else
        {
            answer.Bottom = workArea.Y + layout.Height;
        }

        data.Rectangle = answer;

        return SHAppBarMessage(AppBarSetPos, ref data) != 0;
    }

    /// <summary>Gives the reserved strip back.</summary>
    public void Release()
    {
        if (!_registered)
        {
            return;
        }

        var data = new AppBarData
        {
            Size = Marshal.SizeOf<AppBarData>(),
            Window = _window,
        };

        _ = SHAppBarMessage(AppBarRemove, ref data);
        _registered = false;
    }

    /// <inheritdoc />
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        Release();
    }

    private static uint EdgeNumber(RailEdge edge) => edge switch
    {
        RailEdge.Left => AppBarEdgeLeft,
        RailEdge.Top => AppBarEdgeTop,
        _ => AppBarEdgeRight,
    };

    private const uint AppBarEdgeLeft = 0;
    private const uint AppBarEdgeTop = 1;
    private const uint AppBarEdgeRight = 2;

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect
    {
        public int Left;

        public int Top;

        public int Right;

        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct AppBarData
    {
        public int Size;

        public nint Window;

        public uint CallbackMessage;

        public uint Edge;

        public Rect Rectangle;

        public nint Parameter;
    }

    [LibraryImport("shell32.dll", EntryPoint = "SHAppBarMessage")]
    private static partial nint SHAppBarMessage(int message, ref AppBarData data);
}
