using System.Globalization;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// One colour the rail paints a reading in, as it is written in the settings file.
/// </summary>
/// <remarks>
/// <para>
/// Six hex digits behind a hash, and nothing else: no alpha, no shorthand, no name. The rail
/// draws on an opaque surface, so a colour with alpha would mean something different from what
/// the file says, and a value this type refuses is a value the rail never has to explain.
/// </para>
/// <para>
/// The arithmetic here is the WCAG contrast rule, because the floor a colour has to clear is
/// stated in those terms. Failing a floor is not a refusal: the colour is moved towards the
/// theme's own text colour until it passes, which is what keeps a deliberate dark blue readable
/// on a dark panel instead of silently dropping the user's choice.
/// </para>
/// </remarks>
public readonly record struct RailColor
{
    /// <summary>The fewest characters a colour can be written with, hash included.</summary>
    private const int TextLength = 7;

    /// <summary>The lowest contrast a meaningful stroke, icon or indicator has to reach.</summary>
    public const double StrokeContrastFloor = 3.0;

    /// <summary>How many steps a lift may take before it gives up and uses the text colour.</summary>
    /// <remarks>
    /// Fixed rather than a threshold, so the same pick always resolves to the same colour on
    /// every machine: a loop that stopped at the first passing candidate would do that too, but
    /// this way the result does not depend on floating-point luck near a boundary.
    /// </remarks>
    private const int LiftSteps = 20;

    /// <summary>Creates a colour from its three parts.</summary>
    /// <param name="red">The red part, 0 to 255.</param>
    /// <param name="green">The green part, 0 to 255.</param>
    /// <param name="blue">The blue part, 0 to 255.</param>
    public RailColor(byte red, byte green, byte blue)
    {
        Red = red;
        Green = green;
        Blue = blue;
    }

    /// <summary>The red part, 0 to 255.</summary>
    public byte Red { get; }

    /// <summary>The green part, 0 to 255.</summary>
    public byte Green { get; }

    /// <summary>The blue part, 0 to 255.</summary>
    public byte Blue { get; }

    /// <summary>Reads a colour written as <c>#RRGGBB</c>.</summary>
    /// <param name="text">The text from the settings file or from a picker.</param>
    /// <param name="color">The colour, or the default colour when the text is not one.</param>
    /// <returns>True when the text was a colour this type can write back unchanged.</returns>
    /// <remarks>
    /// A leading hash is required and the length is exact, so an eight-digit value carrying an
    /// alpha channel is refused rather than read as its first six digits.
    /// </remarks>
    public static bool TryParse(string? text, out RailColor color)
    {
        color = default;

        if (text is null
            || text.Length != TextLength
            || text[0] != '#')
        {
            return false;
        }

        // AllowHexSpecifier alone, without the whitespace flags HexNumber carries, so a pair
        // with a space in it is refused rather than read as the digits around it.
        if (!byte.TryParse(text.AsSpan(1, 2), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var red)
            || !byte.TryParse(text.AsSpan(3, 2), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var green)
            || !byte.TryParse(text.AsSpan(5, 2), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var blue))
        {
            return false;
        }

        color = new RailColor(red, green, blue);
        return true;
    }

    /// <summary>The relative brightness of the colour, as WCAG defines it.</summary>
    /// <returns>A number from zero for black to one for white.</returns>
    public double Luminance =>
        (0.2126 * Linear(Red)) + (0.7152 * Linear(Green)) + (0.0722 * Linear(Blue));

    /// <summary>The contrast between two colours, as WCAG defines it.</summary>
    /// <param name="first">One colour.</param>
    /// <param name="second">The other.</param>
    /// <returns>A ratio from 1 for identical colours to 21 for black on white.</returns>
    public static double Contrast(RailColor first, RailColor second)
    {
        var high = Math.Max(first.Luminance, second.Luminance);
        var low = Math.Min(first.Luminance, second.Luminance);

        return (high + 0.05) / (low + 0.05);
    }

    /// <summary>Mixes two colours.</summary>
    /// <param name="from">The colour at zero.</param>
    /// <param name="to">The colour at one.</param>
    /// <param name="amount">How far to move, clamped to zero through one.</param>
    /// <returns>The mixed colour, with full opacity.</returns>
    public static RailColor Mix(RailColor from, RailColor to, double amount)
    {
        var t = Math.Clamp(amount, 0, 1);

        return new RailColor(
            Part(from.Red, to.Red, t),
            Part(from.Green, to.Green, t),
            Part(from.Blue, to.Blue, t));
    }

    /// <summary>
    /// The colour, moved towards the text colour until it stands out from the surface.
    /// </summary>
    /// <param name="background">The opaque surface the colour is drawn on.</param>
    /// <param name="ink">The theme's own text colour, which the rail knows is readable.</param>
    /// <param name="floor">The contrast the colour has to reach.</param>
    /// <returns>The colour as it is when it passes, or the nearest mix that does.</returns>
    /// <remarks>
    /// The text colour is the destination rather than white or black because it is the one
    /// colour the theme already guarantees: on a dark panel that is light ink, on a light one it
    /// is dark, and in high contrast it is the system's chosen pair.
    /// </remarks>
    public RailColor Lifted(RailColor background, RailColor ink, double floor)
    {
        if (Contrast(this, background) >= floor)
        {
            return this;
        }

        for (var step = 1; step <= LiftSteps; step++)
        {
            var candidate = Mix(this, ink, (double)step / LiftSteps);

            if (Contrast(candidate, background) >= floor)
            {
                return candidate;
            }
        }

        return ink;
    }

    /// <summary>The colour written the way the settings file holds it.</summary>
    /// <returns>Six uppercase hex digits behind a hash.</returns>
    public override string ToString() => string.Create(
        CultureInfo.InvariantCulture,
        $"#{Red:X2}{Green:X2}{Blue:X2}");

    /// <summary>One channel of the WCAG brightness curve.</summary>
    private static double Linear(byte value)
    {
        var share = value / 255.0;

        return share <= 0.04045
            ? share / 12.92
            : Math.Pow((share + 0.055) / 1.055, 2.4);
    }

    private static byte Part(byte from, byte to, double amount) =>
        (byte)Math.Round(from + ((to - from) * amount), MidpointRounding.AwayFromZero);
}
