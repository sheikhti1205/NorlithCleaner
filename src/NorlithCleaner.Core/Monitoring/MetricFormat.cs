using System.Globalization;

namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// Turns readings into the short strings the rail and its cards show.
/// </summary>
/// <remarks>
/// <para>
/// Every string here is short enough for a card that is 300 DIPs wide, and every one of them
/// is built with the current culture's separators but invariant digits, so a machine set to
/// a comma decimal separator reads "1,2 MB/s" rather than "1.2 MB/s" while the count itself
/// does not change.
/// </para>
/// <para>
/// Sizes are binary: a gigabyte here is 1024 megabytes, which is what Windows shows in Task
/// Manager and in Explorer's properties, so the rail agrees with the rest of the system
/// rather than with a disk maker's marketing.
/// </para>
/// </remarks>
public static class MetricFormat
{
    private static readonly string[] ByteUnits = ["B", "KB", "MB", "GB", "TB", "PB"];

    /// <summary>Formats a percentage with no decimal place.</summary>
    /// <param name="percent">The value, already clamped.</param>
    /// <returns>The percentage, such as <c>42%</c>.</returns>
    public static string Percent(double percent)
    {
        if (double.IsNaN(percent) || double.IsInfinity(percent))
        {
            return "—";
        }

        var clamped = Math.Clamp(percent, 0, 100);
        var rounded = (int)Math.Round(clamped, MidpointRounding.AwayFromZero);

        return rounded.ToString(CultureInfo.CurrentCulture) + "%";
    }

    /// <summary>Formats a transfer rate.</summary>
    /// <param name="bytesPerSecond">Bytes per second, or null when there is no reading.</param>
    /// <returns>The rate, such as <c>12.4 MB/s</c>, or an em dash when there is none.</returns>
    public static string BytesPerSecond(double? bytesPerSecond)
    {
        if (bytesPerSecond is not { } value
            || double.IsNaN(value)
            || double.IsInfinity(value)
            || value <= 0)
        {
            return value is 0 ? "0 B/s" : "—";
        }

        return Size(value) + "/s";
    }

    /// <summary>Formats a size.</summary>
    /// <param name="bytes">The size in bytes, or null when there is no reading.</param>
    /// <returns>The size, such as <c>12.4 GB</c>, or an em dash when there is none.</returns>
    public static string Bytes(ulong? bytes) =>
        bytes is { } value ? Size(value) : "—";

    /// <summary>Formats a duration as hours, minutes and seconds.</summary>
    /// <param name="duration">The duration, or null when it is unknown.</param>
    /// <returns>The duration, such as <c>1:04:09</c> or <c>4:09</c>.</returns>
    public static string Duration(TimeSpan? duration)
    {
        if (duration is not { } value || value < TimeSpan.Zero)
        {
            return "—";
        }

        return value.TotalHours >= 1
            ? string.Create(
                CultureInfo.CurrentCulture,
                $"{(int)value.TotalHours}:{value.Minutes:00}:{value.Seconds:00}")
            : string.Create(
                CultureInfo.CurrentCulture,
                $"{value.Minutes}:{value.Seconds:00}");
    }

    /// <summary>Formats a count of bytes with a binary unit.</summary>
    /// <param name="bytes">The count, which may be fractional.</param>
    /// <returns>The size with its unit.</returns>
    private static string Size(double bytes)
    {
        var unit = 0;
        var value = bytes;

        while (value >= 1024 && unit < ByteUnits.Length - 1)
        {
            value /= 1024;
            unit++;
        }

        // Whole numbers keep no decimal place, because "1.0 GB" reads as false precision on
        // a figure that is only ever approximate.
        var text = Math.Abs(value - Math.Round(value)) < 0.05 || value >= 100
            ? value.ToString("0", CultureInfo.CurrentCulture)
            : value.ToString("0.#", CultureInfo.CurrentCulture);

        return text + " " + ByteUnits[unit];
    }
}
