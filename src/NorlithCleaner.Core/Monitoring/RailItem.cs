namespace NorlithCleaner.Core.Monitoring;

/// <summary>One reading the side rail can show.</summary>
/// <remarks>
/// <para>
/// The value is the identity: the settings file stores its name, and the rail matches a row
/// to it. A position in the strip is never saved, so reordering the rail or turning one
/// reading off cannot change what an older file means.
/// </para>
/// <para>
/// The numbers are part of the file format in the sense that an unknown name is ignored
/// rather than shifted onto the nearest reading, and no reading is ever added to the end
/// without being named in <see cref="RailCompactSettings.DefaultItems"/>.
/// </para>
/// </remarks>
public enum RailItem
{
    /// <summary>Processor use.</summary>
    Cpu,

    /// <summary>Graphics use.</summary>
    Gpu,

    /// <summary>Physical memory use.</summary>
    Memory,

    /// <summary>Disk activity.</summary>
    Disk,

    /// <summary>Battery charge, on a machine that has a battery.</summary>
    Battery,
}

/// <summary>How much room one reading takes on a side rail.</summary>
/// <remarks>
/// The names are the file format, as with <see cref="RailItem"/>. A size this version does
/// not draw becomes <see cref="Compact"/> on load.
/// </remarks>
public enum RailDensity
{
    /// <summary>The smallest strip: three readings fit inside a thumb's width.</summary>
    Compact,

    /// <summary>A middle size for a machine where the rail is read often.</summary>
    Comfortable,

    /// <summary>The largest side strip, with the largest rings.</summary>
    Large,
}
