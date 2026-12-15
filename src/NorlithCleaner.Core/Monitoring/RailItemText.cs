namespace NorlithCleaner.Core.Monitoring;

/// <summary>
/// The name each rail reading goes by where a person reads or hears it.
/// </summary>
/// <remarks>
/// The settings page lists the readings in the order they appear and the rail labels the card
/// that belongs to one, so both need the same word for the same value. Keeping the names here
/// means a reading cannot be called one thing in Settings and another on the rail.
/// </remarks>
public static class RailItemText
{
    /// <summary>The reading's name, as a person reads it.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>A short name such as <c>Processor</c>.</returns>
    public static string Name(RailItem item) => item switch
    {
        RailItem.Cpu => "Processor",
        RailItem.Gpu => "Graphics",
        RailItem.Memory => "Memory",
        RailItem.Disk => "Disk",
        RailItem.Battery => "Battery",
        _ => "Reading",
    };
}
