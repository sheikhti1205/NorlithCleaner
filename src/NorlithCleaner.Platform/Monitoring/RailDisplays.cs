using System.Runtime.InteropServices;
using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Lists the displays the rail can attach to.
/// </summary>
/// <remarks>
/// <para>
/// The work area is used rather than the full monitor rectangle, so a rail never sits under
/// the taskbar. The primary display is first in the list, because that is where a rail goes
/// when the display it was last put on has been unplugged.
/// </para>
/// <para>
/// Nothing here throws for a machine with one display, a display that disappears between
/// being listed and being asked for its size, or a remote session. A failing call simply
/// leaves that display out, and the caller falls back to the primary one.
/// </para>
/// </remarks>
public static partial class RailDisplays
{
    private const uint MonitorInfoPrimary = 0x00000001;
    private const int MonitorDefaultToNearest = 0x00000002;
    private const int MdtEffectiveDpi = 0;

    private static readonly MonitorEnumProc Collector = Collect;
    private static List<(RailMonitorArea Area, bool IsPrimary)>? _found;

    /// <summary>Reads every display, with the primary one first.</summary>
    /// <returns>The work areas, in physical pixels. Never null; may be empty.</returns>
    public static IReadOnlyList<RailMonitorArea> Read()
    {
        var found = new List<(RailMonitorArea Area, bool IsPrimary)>();
        _found = found;

        try
        {
            _ = EnumDisplayMonitors(0, 0, Collector, 0);
        }
        catch (DllNotFoundException)
        {
            return [];
        }
        catch (EntryPointNotFoundException)
        {
            return [];
        }
        finally
        {
            _found = null;
        }

        var ordered = new List<RailMonitorArea>(found.Count);

        ordered.AddRange(found.Where(display => display.IsPrimary).Select(display => display.Area));
        ordered.AddRange(found.Where(display => !display.IsPrimary).Select(display => display.Area));

        return ordered;
    }

    /// <summary>Asks for the display whose rectangle contains a point.</summary>
    /// <param name="x">Screen X.</param>
    /// <param name="y">Screen Y.</param>
    /// <returns>The display's device name, or null when there is none there.</returns>
    public static string? DeviceNameAt(int x, int y)
    {
        var monitor = MonitorFromPoint(new Point { X = x, Y = y }, MonitorDefaultToNearest);

        if (monitor == 0)
        {
            return null;
        }

        var info = new MonitorInfoEx { Size = Marshal.SizeOf<MonitorInfoEx>() };

        return GetMonitorInfo(monitor, ref info) ? info.DeviceName : null;
    }

    private static bool Collect(nint monitor, nint deviceContext, ref Rect rectangle, nint data)
    {
        _ = deviceContext;
        _ = rectangle;
        _ = data;

        var info = new MonitorInfoEx { Size = Marshal.SizeOf<MonitorInfoEx>() };

        if (!GetMonitorInfo(monitor, ref info))
        {
            return true;
        }

        var scale = 1.0;

        if (GetDpiForMonitor(monitor, MdtEffectiveDpi, out var dpiX, out _) == 0 && dpiX > 0)
        {
            scale = dpiX / 96.0;
        }

        var area = new RailMonitorArea(
            info.DeviceName ?? string.Empty,
            info.WorkArea.Left,
            info.WorkArea.Top,
            info.WorkArea.Right - info.WorkArea.Left,
            info.WorkArea.Bottom - info.WorkArea.Top,
            scale);

        _found?.Add((area, (info.Flags & MonitorInfoPrimary) != 0));

        return true;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Point
    {
        public int X;

        public int Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect
    {
        public int Left;

        public int Top;

        public int Right;

        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct MonitorInfoEx
    {
        public int Size;

        public Rect Monitor;

        public Rect WorkArea;

        public uint Flags;

        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string DeviceName;
    }

    private delegate bool MonitorEnumProc(nint monitor, nint deviceContext, ref Rect rectangle, nint data);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumDisplayMonitors(
        nint deviceContext,
        nint clip,
        MonitorEnumProc callback,
        nint data);

    [DllImport("user32.dll", EntryPoint = "GetMonitorInfoW", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetMonitorInfo(nint monitor, ref MonitorInfoEx info);

    [LibraryImport("user32.dll")]
    private static partial nint MonitorFromPoint(Point point, int flags);

    [LibraryImport("shcore.dll")]
    private static partial int GetDpiForMonitor(nint monitor, int dpiType, out uint dpiX, out uint dpiY);
}
