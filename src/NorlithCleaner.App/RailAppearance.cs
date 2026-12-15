using NorlithCleaner.Core.Monitoring;
using Windows.UI.ViewManagement;

namespace NorlithCleaner;

/// <summary>
/// The colours one rail is painted with, resolved for the surface it is drawn on.
/// </summary>
/// <remarks>
/// <para>
/// A saved colour is a seed, not a paint: the same dark blue that reads well on a light panel
/// disappears on a dark one. Every colour here has been through the contrast floor in
/// <see cref="RailColor"/> against the actual surface, so a pick that is too dark is lifted
/// towards the theme's own ink rather than drawn unreadable or dropped.
/// </para>
/// <para>
/// The preset supplies a colour only where the user has not picked one, and Windows supplies
/// none at all: its answer is the theme's own colours and the system accent, which the rail
/// reads rather than spells out here.
/// </para>
/// <para>
/// In high contrast every entry is absent, because the system's text and selection colours are
/// the ones that must win. The settings page shows the saved palette as unavailable until
/// normal colours return; nothing rewrites the saved values.
/// </para>
/// </remarks>
internal sealed class RailPalette
{
    private readonly Dictionary<RailItem, Windows.UI.Color> _strip = new();
    private readonly Dictionary<RailItem, Windows.UI.Color> _card = new();

    private RailPalette()
    {
    }

    /// <summary>The palette used before a theme has resolved: theme colours only.</summary>
    public static RailPalette Empty { get; } = new();

    /// <summary>Whether the system is in high contrast, so no pick is painted.</summary>
    public bool HighContrast { get; private init; }

    /// <summary>The accent for a line that has no reading of its own, or null in high contrast.</summary>
    public Windows.UI.Color? NeutralSeries { get; private set; }

    /// <summary>The colour one reading's indicator takes on the strip.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>The colour, or null when the theme's own colour is the answer.</returns>
    public Windows.UI.Color? Strip(RailItem item) =>
        _strip.TryGetValue(item, out var color) ? color : null;

    /// <summary>The colour one reading's indicator takes on a card.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>The colour, or null when the theme's own colour is the answer.</returns>
    public Windows.UI.Color? Card(RailItem item) =>
        _card.TryGetValue(item, out var color) ? color : null;

    /// <summary>Resolves the saved colours against the surfaces they will be drawn on.</summary>
    /// <param name="appearance">The saved appearance, which is sanitized here.</param>
    /// <param name="stripSurface">The colour behind the strip.</param>
    /// <param name="cardSurface">The colour behind a card.</param>
    /// <param name="ink">The theme's own text colour, which is known to be readable.</param>
    /// <param name="accent">The system accent, used when no reading has a colour of its own.</param>
    /// <param name="highContrast">Whether the system is in high contrast.</param>
    /// <returns>The palette to paint with.</returns>
    /// <remarks>
    /// A colour that fails the stroke floor is lifted towards the ink rather than rejected, so
    /// a deliberate dark pick still shows and still reads. Text is never painted with an
    /// accent: the figure and the name keep the theme's own brushes, which carry the
    /// four-and-a-half-to-one floor on their own.
    /// </remarks>
    public static RailPalette Resolve(
        RailAppearanceSettings appearance,
        Windows.UI.Color stripSurface,
        Windows.UI.Color cardSurface,
        Windows.UI.Color ink,
        Windows.UI.Color accent,
        bool highContrast)
    {
        ArgumentNullException.ThrowIfNull(appearance);

        if (highContrast)
        {
            return new RailPalette { HighContrast = true };
        }

        var settings = appearance.Sanitized();
        var strip = FromWindows(stripSurface);
        var card = FromWindows(cardSurface);
        var inkColor = FromWindows(ink);
        var palette = new RailPalette();

        foreach (var item in RailCompactSettings.Default.Order)
        {
            if (settings.SeedOf(item) is not { } seed)
            {
                continue;
            }

            palette._strip[item] = ToWindows(seed.Lifted(strip, inkColor, RailColor.StrokeContrastFloor));
            palette._card[item] = ToWindows(seed.Lifted(card, inkColor, RailColor.StrokeContrastFloor));
        }

        if (settings.Preset == RailColorPreset.Windows)
        {
            // The strip and a card are different surfaces, and the accent has to stand out on
            // both, so it is lifted against the lighter of the two rather than only the strip.
            var neutral = FromWindows(accent).Lifted(strip, inkColor, RailColor.StrokeContrastFloor);

            if (RailColor.Contrast(neutral, card) < RailColor.StrokeContrastFloor)
            {
                neutral = neutral.Lifted(card, inkColor, RailColor.StrokeContrastFloor);
            }

            palette.NeutralSeries = ToWindows(neutral);
        }

        return palette;
    }

    /// <summary>Whether the system's high contrast mode is on.</summary>
    /// <returns>True when the saved colours must give way to the system's own.</returns>
    /// <remarks>
    /// The property is read, not watched: the older accessibility change event needs a core
    /// window, which a desktop process does not have. The rail watches high contrast through
    /// its window's own theme settings; this is the fallback for a window that has none.
    /// </remarks>
    public static bool HighContrastInForce()
    {
        if (SystemAccessibility is not { } settings)
        {
            return false;
        }

        try
        {
            return settings.HighContrast;
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            // A system that cannot answer is treated as a normal theme, which paints the
            // saved colours rather than nothing.
            return false;
        }
    }

    /// <summary>The system accent, which Windows uses for a line with no colour of its own.</summary>
    /// <returns>The accent colour, or a standard blue when the system does not report one.</returns>
    public static Windows.UI.Color SystemAccent()
    {
        if (SystemSettings is not { } settings)
        {
            return FallbackAccent;
        }

        try
        {
            return settings.GetColorValue(UIColorType.Accent);
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            return FallbackAccent;
        }
    }

    /// <summary>The system's own text and surface colours, as high contrast paints them.</summary>
    /// <returns>The background and the foreground the system reports.</returns>
    /// <remarks>
    /// This is what the settings page draws its high contrast sample with: the same pair the
    /// system would use, so the sample is not a guess at what high contrast looks like.
    /// </remarks>
    public static (Windows.UI.Color Background, Windows.UI.Color Foreground) SystemColours()
    {
        if (SystemSettings is not { } settings)
        {
            return (FallbackBackground, FallbackForeground);
        }

        try
        {
            return (
                settings.GetColorValue(UIColorType.Background),
                settings.GetColorValue(UIColorType.Foreground));
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            return (FallbackBackground, FallbackForeground);
        }
    }

    /// <summary>The system text scale, where 1 is 100% and 2 is 200%.</summary>
    /// <returns>The system scale, or 1 when the system does not answer.</returns>
    public static double SystemTextScale()
    {
        if (SystemSettings is not { } settings)
        {
            return 1d;
        }

        try
        {
            var scale = settings.TextScaleFactor;
            return double.IsFinite(scale) && scale > 0 ? scale : 1d;
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            return 1d;
        }
    }

    /// <summary>The colour the system reports before any theme has been asked for.</summary>
    private static readonly Windows.UI.Color FallbackAccent =
        Windows.UI.Color.FromArgb(0xFF, 0x00, 0x78, 0xD4);

    private static readonly Windows.UI.Color FallbackBackground =
        Windows.UI.Color.FromArgb(0xFF, 0x00, 0x00, 0x00);

    private static readonly Windows.UI.Color FallbackForeground =
        Windows.UI.Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF);

    // Both system readings are kept for the life of the process rather than constructed per
    // repaint: they are the same object of enquiry each time, and constructing one per frame
    // would be a COM object per sample.
    private static UISettings? _systemSettings;
    private static AccessibilitySettings? _accessibility;

    /// <summary>The system-wide colour source, or null when this process cannot open one.</summary>
    private static UISettings? SystemSettings => Opened(ref _systemSettings, static () => new UISettings());

    /// <summary>The system accessibility source, or null when it cannot be opened.</summary>
    private static AccessibilitySettings? SystemAccessibility =>
        Opened(ref _accessibility, static () => new AccessibilitySettings());

    /// <summary>Opens one system source once, treating a refusal as an absent source.</summary>
    /// <typeparam name="T">The system source.</typeparam>
    /// <param name="slot">Where the opened source is kept.</param>
    /// <param name="open">How to open it.</param>
    /// <returns>The source, or null when it could not be opened.</returns>
    private static T? Opened<T>(ref T? slot, Func<T> open)
        where T : class
    {
        if (slot is not null)
        {
            return slot;
        }

        try
        {
            return slot = open();
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            // A session without a system colour source paints the fallbacks instead.
            return null;
        }
    }

    /// <summary>Converts a core colour to the colour type the XAML brushes take.</summary>
    /// <param name="color">The colour.</param>
    /// <returns>The same colour with full opacity.</returns>
    public static Windows.UI.Color ToWindows(RailColor color) =>
        Windows.UI.Color.FromArgb(0xFF, color.Red, color.Green, color.Blue);

    /// <summary>Converts a XAML colour to the core colour the contrast rule works on.</summary>
    /// <param name="color">The colour.</param>
    /// <returns>The same colour, with its alpha dropped.</returns>
    public static RailColor FromWindows(Windows.UI.Color color) =>
        new(color.R, color.G, color.B);
}
