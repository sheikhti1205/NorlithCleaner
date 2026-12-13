using System.Runtime.InteropServices;
using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace NorlithCleaner;

/// <summary>
/// Makes the rail's composition surface transparent, so only what the rail draws is painted and
/// the desktop shows through everywhere else.
/// </summary>
/// <remarks>
/// <para>
/// WinUI puts an opaque, theme-coloured background on every window's composition surface. An
/// acrylic backdrop replaced it with a translucent blur, but the blur covers the whole window
/// rectangle, so the empty space between the strip and the card read as a pale panel floating
/// over the desktop. That panel is the shape the rail was reported for: it follows the theme of
/// the blur, never the surfaces, and no amount of opacity on the surfaces removed it.
/// </para>
/// <para>
/// A fully transparent colour brush removes the surface background without adding a material.
/// What is left is the rail and nothing else: the strip, the card and the sheet are the only
/// pixels the window paints, and the space around them is the desktop, clipped out of the window
/// by its region as well.
/// </para>
/// <para>
/// The brush is a <see cref="Windows.UI.Composition.CompositionBrush"/>, not a
/// <see cref="Microsoft.UI.Composition.CompositionBrush"/>. The system backdrop is drawn by the
/// system compositor, and the interface the platform hands this class declares the property in
/// the <c>Windows.UI.Composition</c> projection, which is a different type from the one the XAML
/// tree uses. That compositor needs a dispatcher queue on its thread, which is created here when
/// the WinUI one is not visible through the older projection.
/// </para>
/// </remarks>
internal sealed partial class RailBackdrop : SystemBackdrop
{
    private const int ThreadCurrent = 2;
    private const int ApartmentSta = 2;

    private static readonly object Gate = new();

    private static Windows.UI.Composition.Compositor? _compositor;
    private static nint _dispatcherQueueController;

    private ICompositionSupportsSystemBackdrop? _target;
    private Windows.UI.Composition.CompositionBrush? _brush;
    private string? _error;

    /// <summary>
    /// Whether the transparent brush is in place on the window's composition surface.
    /// </summary>
    /// <remarks>
    /// False either before the target connects or when the surface could not be given a
    /// compositor, in which case the window keeps its own opaque background. The self-check
    /// reads this so a build whose surface is not transparent is caught rather than shipped.
    /// </remarks>
    public bool IsTransparent => _brush is not null;

    /// <summary>Why the surface is not transparent, when it is not.</summary>
    /// <remarks>
    /// Reported by the self-check beside the flag so a failed run names the reason instead of
    /// only the symptom. Null when the brush is in place or nothing has been tried yet.
    /// </remarks>
    public string? Error => _error;

    /// <inheritdoc />
    protected override void OnTargetConnected(
        ICompositionSupportsSystemBackdrop connectedTarget,
        XamlRoot xamlRoot)
    {
        _target = connectedTarget;

        try
        {
            // A colour brush with zero alpha paints nothing at all, so the transport is there
            // and the pixels are not: that is the see-through surface, with no blur and no tint
            // to follow a theme. The brush is set on the surface before it is kept, so a surface
            // that refused it is not reported as transparent.
            var brush = Compositor().CreateColorBrush(Windows.UI.Color.FromArgb(0, 0, 0, 0));

            connectedTarget.SystemBackdrop = brush;

            _brush = brush;
            _error = null;
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            _error = exception.GetType().Name + ": " + exception.Message;
        }

        base.OnTargetConnected(connectedTarget, xamlRoot);
    }

    /// <inheritdoc />
    protected override void OnTargetDisconnected(ICompositionSupportsSystemBackdrop disconnectedTarget)
    {
        var backdrop = disconnectedTarget.SystemBackdrop;

        disconnectedTarget.SystemBackdrop = null;

        if (_target is not null && ReferenceEquals(_target, disconnectedTarget))
        {
            _target = null;
        }

        backdrop?.Dispose();

        _brush = null;

        base.OnTargetDisconnected(disconnectedTarget);
    }

    /// <summary>The one system compositor every rail window in this process shares.</summary>
    private static Windows.UI.Composition.Compositor Compositor()
    {
        lock (Gate)
        {
            if (_compositor is not null)
            {
                return _compositor;
            }

            EnsureDispatcherQueueController();

            return _compositor = new Windows.UI.Composition.Compositor();
        }
    }

    /// <summary>Gives this thread the dispatcher queue the system compositor asks for.</summary>
    /// <remarks>
    /// WinUI 3 runs on its own dispatcher queue, which the older <c>Windows.System</c> projection
    /// does not always see. When it does not, one is created on the current thread, at the UI
    /// apartment, which is where the rail's window is shown.
    /// </remarks>
    private static void EnsureDispatcherQueueController()
    {
        if (Windows.System.DispatcherQueue.GetForCurrentThread() is not null
            || _dispatcherQueueController != 0)
        {
            return;
        }

        var options = new DispatcherQueueOptions
        {
            Size = Marshal.SizeOf<DispatcherQueueOptions>(),
            ThreadType = ThreadCurrent,
            ApartmentType = ApartmentSta,
        };

        _ = CreateDispatcherQueueController(options, out _dispatcherQueueController);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct DispatcherQueueOptions
    {
        public int Size;

        public int ThreadType;

        public int ApartmentType;
    }

    [LibraryImport("CoreMessaging.dll")]
    private static partial int CreateDispatcherQueueController(
        DispatcherQueueOptions options,
        out nint dispatcherQueueController);
}
