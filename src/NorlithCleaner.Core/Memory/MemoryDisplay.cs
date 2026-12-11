namespace NorlithCleaner.Core.Memory;

/// <summary>
/// Turns raw byte counts into the short labels shown in the window.
/// </summary>
/// <remarks>
/// Sizes are divided by 1024 and labelled KB, MB and GB, which is what Windows itself
/// shows and what the people using this program expect to see. The strict binary
/// prefixes (KiB, MiB, GiB) would be more accurate and less readable, so the labels
/// stay conventional.
/// </remarks>
public static class MemoryDisplay
{
    private const ulong Kilobyte = 1024UL;
    private const ulong Megabyte = Kilobyte * 1024UL;
    private const ulong Gigabyte = Megabyte * 1024UL;

    /// <summary>Formats a byte count as a short human-readable label.</summary>
    /// <param name="bytes">The count to format.</param>
    /// <param name="provider">
    /// Culture used for the decimal separator. There is no default: each caller states
    /// which culture it means, so a screen showing the user's own memory uses the
    /// user's culture and a test uses an invariant one.
    /// </param>
    public static string FormatBytes(ulong bytes, IFormatProvider provider)
    {
        ArgumentNullException.ThrowIfNull(provider);

        if (bytes < Kilobyte)
        {
            return bytes.ToString("0", provider) + " B";
        }

        if (bytes < Megabyte)
        {
            return ((double)bytes / Kilobyte).ToString("0.#", provider) + " KB";
        }

        if (bytes < Gigabyte)
        {
            return ((double)bytes / Megabyte).ToString("0.#", provider) + " MB";
        }

        return ((double)bytes / Gigabyte).ToString("0.#", provider) + " GB";
    }

    /// <summary>
    /// Returns <paramref name="part"/> as a percentage of <paramref name="total"/>.
    /// </summary>
    /// <remarks>
    /// Returns 0 when the total is 0, which happens before the first sample lands, and
    /// clamps at 100 so a nonsensical sample cannot produce a bar wider than the screen.
    /// </remarks>
    public static double PercentOf(ulong part, ulong total)
    {
        if (total == 0)
        {
            return 0d;
        }

        var value = ((double)part / total) * 100d;
        return value > 100d ? 100d : value;
    }
}
