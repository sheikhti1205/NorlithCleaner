using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Core.Settings;

/// <summary>
/// What the program remembers between launches.
/// </summary>
/// <remarks>
/// A value that fails validation never reaches this type: the store either produces a
/// valid instance or falls back to <see cref="Default"/>, so the rest of the program can
/// rely on every property being usable.
/// </remarks>
public sealed record CleanerSettings
{
    /// <summary>The operations the Clean button runs, in catalog order.</summary>
    public required IReadOnlyList<MemoryOperation> Operations { get; init; }

    /// <summary>
    /// Whether the program is registered to start when the user signs in, elevated and
    /// without a prompt.
    /// </summary>
    public required bool RunAtLogon { get; init; }

    /// <summary>Which colour scheme the window uses.</summary>
    public required AppTheme Theme { get; init; }

    /// <summary>
    /// Whether closing the window leaves the program running in the notification area.
    /// </summary>
    /// <remarks>
    /// Off by default. A program that keeps running after its window is closed is a
    /// surprise unless it was asked for.
    /// </remarks>
    public bool CloseToTray { get; init; }

    /// <summary>Where the rail sits and how it is drawn.</summary>
    /// <remarks>
    /// Never null. A file written before the rail existed, or one with no rail block, loads
    /// <see cref="RailSettings.Default"/> so the rest of the program has one object to read
    /// and does not have to ask whether the feature was ever configured.
    /// </remarks>
    public RailSettings Rail { get; init; } = RailSettings.Default;

    /// <summary>The selection offered on first launch.</summary>
    public static CleanerSettings Default { get; } = new()
    {
        Operations = MemoryOperationCatalog.DefaultSelection,
        RunAtLogon = false,
        Theme = AppTheme.System,
        CloseToTray = false,
    };
}
