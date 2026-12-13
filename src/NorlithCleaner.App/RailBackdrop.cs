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
/// controller here is given a configuration whose theme comes from the rail instead.
/// </para>
/// <para>
/// The configuration is this class's own rather than the one the framework maintains, and the
/// framework's configuration-changed callback is left unhandled. Its base implementation raises
/// an argument error when the element theme changes, which ends the program: the target it is
/// handed can be null while the theme is being re-applied. Nothing is lost by not calling it,
/// because the default configuration is not used here.
/// </para>
/// <para>
/// The panel in front of this layer is a theme brush, so at full opacity this only supplies
/// the blur that the opacity setting uncovers. Where acrylic is not available the window shows
/// its own theme-coloured base instead, and the rail still looks right.
/// </para>
/// </remarks>
internal sealed class RailBackdrop : SystemBackdrop, IDisposable
{
    private readonly SystemBackdropConfiguration _configuration = new()
    {
        // The rail never takes the keyboard on hover, and a window drawn as an inactive one
        // would show the material's duller state. The strip is meant to look the same whether
        // or not something else has the keyboard.
        IsInputActive = true,
    };

    private DesktopAcrylicController? _controller;

    /// <summary>Creates the backdrop for a theme.</summary>
    /// <param name="theme">The theme the rail is in.</param>
    public RailBackdrop(AppTheme theme) => _configuration.Theme = ThemeFor(theme);

    /// <summary>Changes the theme the backdrop is tinted with.</summary>
    /// <param name="theme">The new theme.</param>
    /// <remarks>
    /// The controller reads this configuration on every repaint, so the theme takes effect
    /// without rebuilding the window.
    /// </remarks>
    public void SetTheme(AppTheme theme) => _configuration.Theme = ThemeFor(theme);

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

    /// <inheritdoc />
    protected override void OnDefaultSystemBackdropConfigurationChanged(
        ICompositionSupportsSystemBackdrop target,
        XamlRoot xamlRoot)
    {
        // Deliberately not calling the base method. It raises "the parameter is incorrect"
        // from the framework when the element theme changes, which ends the program, and this
        // class does not use the default configuration it would have updated.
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

    private static SystemBackdropTheme ThemeFor(AppTheme theme) => theme switch
    {
        AppTheme.Light => SystemBackdropTheme.Light,
        AppTheme.Dark => SystemBackdropTheme.Dark,
        _ => SystemBackdropTheme.Default,
    };

    private void ReleaseController()
    {
        _controller?.Dispose();
        _controller = null;
    }
}
