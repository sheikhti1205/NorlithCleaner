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
/// tree uses. A brush from the XAML compositor does not convert to it.
/// </para>
/// </remarks>
internal sealed class RailBackdrop : SystemBackdrop
{
    private static Windows.UI.Composition.Compositor? _compositor;

    private ICompositionSupportsSystemBackdrop? _target;
    private Windows.UI.Composition.CompositionBrush? _brush;

    /// <summary>
    /// Whether the transparent brush is in place on the window's composition surface.
    /// </summary>
    /// <remarks>
    /// False either before the target connects or when the surface could not be given a
    /// compositor, in which case the window keeps its own opaque background. The self-check
    /// reads this so a build whose surface is not transparent is caught rather than shipped.
    /// </remarks>
    public bool IsTransparent => _brush is not null;

    /// <inheritdoc />
    protected override void OnTargetConnected(
        ICompositionSupportsSystemBackdrop connectedTarget,
        XamlRoot xamlRoot)
    {
        base.OnTargetConnected(connectedTarget, xamlRoot);

        _target = connectedTarget;

        // One compositor is enough for every rail window this process shows, and it is created
        // on the UI thread, which already owns the dispatcher queue it needs. A colour brush
        // with zero alpha paints nothing at all, so the transport is there and the pixels are
        // not: that is the see-through surface, with no blur and no tint to follow a theme.
        _compositor ??= new Windows.UI.Composition.Compositor();
        _brush = _compositor.CreateColorBrush(Windows.UI.Color.FromArgb(0, 0, 0, 0));
        connectedTarget.SystemBackdrop = _brush;
    }

    /// <inheritdoc />
    protected override void OnTargetDisconnected(ICompositionSupportsSystemBackdrop disconnectedTarget)
    {
        base.OnTargetDisconnected(disconnectedTarget);

        if (_target is not null && ReferenceEquals(_target, disconnectedTarget))
        {
            _target.SystemBackdrop = null;
            _target = null;
        }

        _brush?.Dispose();
        _brush = null;
    }
}
