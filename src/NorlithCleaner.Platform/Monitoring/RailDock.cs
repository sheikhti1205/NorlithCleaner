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

    /// <summary>The message the shell sends when the reserved space may have moved.</summary>
    /// <remarks>
    /// The shell tells an appbar when the taskbar changes, or when another appbar on the same
    /// edge appears, disappears or is resized, because any of those can take part of the strip
    /// away. The rail answers it by asking for the strip again rather than assuming its
    /// reservation still stands.
    /// </remarks>
    public const uint NotifyMessage = 0x8000 + 0x101;

    /// <summary>The notification code for a change that may have moved the strip.</summary>
    public const int PositionChanged = 1;

    private nint _window;
    private RailLayout? _requested;
    private RailEdge _requestedEdge;
    private RailMonitorArea? _requestedArea;
    private bool _applying;
    private bool _registered;
    private bool _disposed;

    /// <summary>Registers a window as an appbar.</summary>
    /// <param name="window">The rail's window handle.</param>
    /// <returns>True when the shell accepted the registration.</returns>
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
            CallbackMessage = NotifyMessage,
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
    /// free. The strip counts as reserved only when that answer covers the whole strip the
    /// window occupies: the rail does not shrink itself to a shorter or shifted answer, so any
    /// part taken by a taskbar or another reserved strip is a refusal and the rail floats.
    /// </remarks>
    public bool Reserve(RailLayout layout, RailEdge edge, RailMonitorArea workArea)
    {
        if (!_registered || _disposed || layout is null || workArea is null)
        {
            return false;
        }

        _requested = layout;
        _requestedEdge = edge;
        _requestedArea = workArea;

        return Apply(layout, edge, workArea);
    }

    /// <summary>Asks for the same strip again after the shell reports a change.</summary>
    /// <returns>True when the strip is still reserved.</returns>
    public bool Reapply() =>
        _registered
        && !_disposed
        && _requested is { } layout
        && _requestedArea is { } area
        && Apply(layout, _requestedEdge, area);

    /// <summary>Offers the rectangle and reports whether the whole of it was granted.</summary>
    /// <remarks>
    /// <c>ABM_SETPOS</c> answers TRUE whether or not it granted the rectangle asked for, so its
    /// return value says nothing. The approved rectangle it leaves behind is the answer that
    /// matters: anything short of the strip means part of the reserved space belongs to the
    /// taskbar or to another appbar, and a rail that sat there would cover it.
    /// </remarks>
    private bool Apply(RailLayout layout, RailEdge edge, RailMonitorArea workArea)
    {
        if (_applying)
        {
            // The shell can notify appbars in the middle of setting a position. Answering
            // that notification with another set would keep the two of them talking, so the
            // request is left to the call already in progress.
            return true;
        }

        _applying = true;

        try
        {
            return ApplyCore(layout, edge, workArea);
        }
        finally
        {
            _applying = false;
        }
    }

    private bool ApplyCore(RailLayout layout, RailEdge edge, RailMonitorArea workArea)
    {
        var data = new AppBarData
        {
            Size = Marshal.SizeOf<AppBarData>(),
            Window = _window,
            CallbackMessage = NotifyMessage,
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

        // The shell may have narrowed the offered rectangle at either end. Its answer is what
        // is asked for, with the side that faces the screen edge put back so the strip stays
        // flush; the window is not resized to a shorter answer, so `Covers` below decides.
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

        _ = SHAppBarMessage(AppBarSetPos, ref data);

        var granted = data.Rectangle;

        // The shell answers TRUE either way, so the rectangle it left behind is the answer:
        // part of the strip may belong to the taskbar or to another appbar, and a rail that
        // sat there would cover it. `Covers` decides that with a pixel of slack.
        return RailGeometry.Covers(layout, granted.Left, granted.Top, granted.Right, granted.Bottom);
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
        _requested = null;
        _requestedArea = null;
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
