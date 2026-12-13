using Microsoft.UI.Composition;
using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using NorlithCleaner.Core.Settings;

namespace NorlithCleaner;

/// <summary>
/// The rail's translucent layer, tinted for the theme the rail is actually in.
/// </summary>
/// <remarks>
/// <para>
/// The built-in <see cref="DesktopAcrylicBackdrop"/> follows the system theme. The rail is a
/// window of its own, told separately whether to be light or dark, so a rail set to dark on a
/// light desktop kept a white backdrop and painted a white panel beside its black strip. The
/// controller here takes the theme from the rail instead.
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
    private SystemBackdropConfiguration? _configuration;
    private AppTheme _theme;

    /// <summary>Creates the backdrop for a theme.</summary>
    /// <param name="theme">The theme the rail is in.</param>
    public RailBackdrop(AppTheme theme) => _theme = theme;

    /// <summary>Changes the theme the backdrop is tinted with.</summary>
    /// <param name="theme">The new theme.</param>
    /// <remarks>
    /// The configuration is what the controller reads on every repaint, so setting the theme
    /// on a connected backdrop takes effect without rebuilding the window.
    /// </remarks>
    public void SetTheme(AppTheme theme)
    {
        _theme = theme;

        if (_configuration is not null)
        {
            _configuration.Theme = ThemeFor(theme);
        }
    }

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

        _configuration = GetDefaultSystemBackdropConfiguration(connectedTarget, xamlRoot);
        _configuration.Theme = ThemeFor(_theme);

        _controller = new DesktopAcrylicController();
        _controller.SetSystemBackdropConfiguration(_configuration);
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
        _configuration = null;
    }

    private static SystemBackdropTheme ThemeFor(AppTheme theme) => theme switch
    {
        AppTheme.Light => SystemBackdropTheme.Light,
        AppTheme.Dark => SystemBackdropTheme.Dark,
        _ => SystemBackdropTheme.Default,
    };
}
