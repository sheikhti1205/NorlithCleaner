using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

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
/// </remarks>
internal sealed class RailBackdrop : SystemBackdrop
{
    private ICompositionSupportsSystemBackdrop? _target;
    private CompositionBrush? _brush;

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

        if (xamlRoot?.Content is not { } content)
        {
            return;
        }

        // A transparent colour brush is what tells the composition surface not to paint its own
        // background. It carries no colour at all, so unlike the acrylic there is nothing here
        // to follow a theme: the theme is applied by the surfaces the rail draws on top.
        var compositor = ElementCompositionPreview.GetElementVisual(content).Compositor;
        _brush = compositor.CreateColorBrush(Color.FromArgb(0, 0, 0, 0));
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
