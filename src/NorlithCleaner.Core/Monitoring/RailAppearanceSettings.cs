namespace NorlithCleaner.Core.Monitoring;

/// <summary>Which set of colours the rail paints its readings in.</summary>
public enum RailColorPreset
{
    /// <summary>The theme's own colours and the Windows accent, and nothing picked.</summary>
    Windows,

    /// <summary>One colour per reading, so two rings can be told apart at a glance.</summary>
    Distinct,
}

/// <summary>
/// The colours the rail paints its readings in, and the ones the user picked.
/// </summary>
/// <remarks>
/// <para>
/// A preset is a starting point, not a lock: a colour picked for one reading stays that colour
/// when the preset changes, and the page says so. That is why the picked colours are stored one
/// per reading rather than as a list with a preset that claims to describe them.
/// </para>
/// <para>
/// A value from the file goes through <see cref="Sanitized"/> before it is used. Each reading is
/// held to its own value, so one unreadable colour costs that colour and not the rest, and a
/// colour that is not exactly six hex digits behind a hash is not a colour the rail will paint.
/// </para>
/// </remarks>
public sealed record RailAppearanceSettings
{
    /// <summary>The colours a rail starts with, which are the theme's.</summary>
    public static RailAppearanceSettings Default { get; } = new();

    /// <summary>Which set of colours is in force.</summary>
    public RailColorPreset Preset { get; init; } = RailColorPreset.Windows;

    /// <summary>The colour picked for the processor, or null to follow the preset.</summary>
    public string? Cpu { get; init; }

    /// <summary>The colour picked for the graphics reading, or null to follow the preset.</summary>
    public string? Gpu { get; init; }

    /// <summary>The colour picked for memory, or null to follow the preset.</summary>
    public string? Memory { get; init; }

    /// <summary>The colour picked for the disk, or null to follow the preset.</summary>
    public string? Disk { get; init; }

    /// <summary>The colour picked for the battery, or null to follow the preset.</summary>
    public string? Battery { get; init; }

    /// <summary>Whether any reading has a colour of its own.</summary>
    public bool HasOverrides =>
        Cpu is not null || Gpu is not null || Memory is not null || Disk is not null || Battery is not null;

    /// <summary>The colour picked for one reading.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>The colour as stored, or null when the reading follows the preset.</returns>
    public string? Override(RailItem item) => item switch
    {
        RailItem.Cpu => Cpu,
        RailItem.Gpu => Gpu,
        RailItem.Memory => Memory,
        RailItem.Disk => Disk,
        RailItem.Battery => Battery,
        _ => null,
    };

    /// <summary>The colour picked for one reading, read back as a colour.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>The colour, or null when the reading follows the preset.</returns>
    public RailColor? ColorOf(RailItem item) =>
        RailColor.TryParse(Override(item), out var color) ? color : null;

    /// <summary>Sets or clears the colour picked for one reading.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="color">The colour, or null to follow the preset again.</param>
    /// <returns>A copy with that one reading changed.</returns>
    public RailAppearanceSettings WithColor(RailItem item, RailColor? color)
    {
        var text = color?.ToString();

        return item switch
        {
            RailItem.Cpu => this with { Cpu = text },
            RailItem.Gpu => this with { Gpu = text },
            RailItem.Memory => this with { Memory = text },
            RailItem.Disk => this with { Disk = text },
            RailItem.Battery => this with { Battery = text },
            _ => this,
        };
    }

    /// <summary>Returns a copy in which every value can be painted.</summary>
    /// <returns>A copy that differs from this one only where a value had to be corrected.</returns>
    /// <remarks>
    /// A preset this version does not know becomes <see cref="RailColorPreset.Windows"/>, and a
    /// colour that is not six hex digits behind a hash is dropped, each on its own: a file with
    /// one bad colour keeps the other four, and a colour written in lowercase is kept because
    /// it is the same colour.
    /// </remarks>
    public RailAppearanceSettings Sanitized() => this with
    {
        Preset = Enum.IsDefined(Preset) ? Preset : RailColorPreset.Windows,
        Cpu = Canonical(Cpu),
        Gpu = Canonical(Gpu),
        Memory = Canonical(Memory),
        Disk = Canonical(Disk),
        Battery = Canonical(Battery),
    };

    /// <summary>The colour a reading is painted in before the theme decides how bright it may be.</summary>
    /// <param name="item">The reading.</param>
    /// <returns>The picked colour, or the preset's seed, or null for the theme's own choice.</returns>
    public RailColor? SeedOf(RailItem item) => ColorOf(item) ?? RailColorPalette.Seed(Preset, item);

    private static string? Canonical(string? text) =>
        RailColor.TryParse(text?.Trim(), out var color) ? color.ToString() : null;
}

/// <summary>The colours a preset starts each reading from.</summary>
/// <remarks>
/// Seeds only: the rail decides how bright a colour may be on the surface it is drawn on, and a
/// seed that is too dark for the current theme is lifted rather than replaced. Windows has no
/// seed, because its answer is the system accent, which the rail reads rather than spells here.
/// </remarks>
public static class RailColorPalette
{
    /// <summary>The colour one preset starts a reading from.</summary>
    /// <param name="preset">The preset in force.</param>
    /// <param name="item">The reading.</param>
    /// <returns>The seed colour, or null when the theme's own colour is the answer.</returns>
    public static RailColor? Seed(RailColorPreset preset, RailItem item) => preset switch
    {
        RailColorPreset.Distinct => item switch
        {
            RailItem.Cpu => Hex(0x3B, 0x82, 0xF6),
            RailItem.Gpu => Hex(0xA8, 0x55, 0xF7),
            RailItem.Memory => Hex(0x0D, 0x94, 0x88),
            RailItem.Disk => Hex(0xB4, 0x53, 0x09),
            RailItem.Battery => Hex(0x15, 0x80, 0x3D),
            _ => null,
        },
        _ => null,
    };

    private static RailColor Hex(byte red, byte green, byte blue) => new(red, green, blue);
}
