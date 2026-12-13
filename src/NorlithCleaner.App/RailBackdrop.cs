using Microsoft.UI.Composition;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace NorlithCleaner;

/// <summary>
/// The rail's translucent layer, which follows the rail's own theme.
/// </summary>
/// <remarks>
/// <para>
/// The built-in <see cref="DesktopAcrylicBackdrop"/> follows the system theme. The rail is a
/// window of its own, told separately whether to be light or dark, so a rail set to dark on a
/// light desktop kept a white backdrop and painted a white panel beside its black strip.
/// </para>
/// <para>
/// The default configuration this controller is given is the rail's own: its theme comes from
/// the element theme of the target, which is what the rail sets. Nothing is assigned to that
/// configuration here. Assigning the theme while the element theme changes as well is a known
/// failure in the framework — it raises an argument error from the backdrop callback and ends
/// the program — and it is also unnecessary, because the default configuration tracks the
/// element theme by itself.
/// </para>
/// <para>
/// The panel in front of this layer is a theme brush, so at full opacity this only supplies
/// the blur that the opacity setting uncovers. Where acrylic is not available the window shows
/// its own theme-coloured base instead, and the rail still looks right.
/// </para>
/// </remarks>
internal sealed class RailBackdrop : SystemBackdrop, IDisposable
{
    private DesktopAcrylicController? _controller;

    /// <inheritdoc />
    protected override void OnTargetConnected(
        ICompositionSupportsSystemBackdrop connectedTarget,
        XamlRoot xamlRoot)
    {
        base.OnTargetConnected(connectedTarget, xamlRoot);

        if (!DesktopAcrylicController.IsSupported())
        {
            return;
        }

        _controller = new DesktopAcrylicController();
        _controller.SetSystemBackdropConfiguration(
            GetDefaultSystemBackdropConfiguration(connectedTarget, xamlRoot));
        _ = _controller.AddSystemBackdropTarget(connectedTarget);
    }

    /// <inheritdoc />
    protected override void OnTargetDisconnected(ICompositionSupportsSystemBackdrop disconnectedTarget)
    {
        base.OnTargetDisconnected(disconnectedTarget);

        _controller?.RemoveSystemBackdropTarget(disconnectedTarget);
        ReleaseController();
    }

    /// <summary>Releases the acrylic controller.</summary>
    /// <remarks>
    /// The window's own disconnect releases it, and this is here as well because a controller is
    /// disposable and a type that owns one says so. Releasing twice is safe: the field is
    /// cleared after the first call.
    /// </remarks>
    public void Dispose()
    {
        ReleaseController();
        GC.SuppressFinalize(this);
    }

    private void ReleaseController()
    {
        _controller?.Dispose();
        _controller = null;
    }
}
