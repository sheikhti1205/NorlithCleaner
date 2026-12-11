namespace NorlithCleaner.Core.Settings;

/// <summary>
/// The result of reading the settings file.
/// </summary>
/// <remarks>
/// A settings file that cannot be read must not stop the program from starting, so the
/// fallback is the default settings plus a sentence saying what was wrong. The window
/// shows that sentence once; it is not an error dialog, because nothing is broken.
/// </remarks>
public sealed record SettingsLoadResult
{
    /// <summary>The settings to use. Never null and always valid.</summary>
    public required CleanerSettings Settings { get; init; }

    /// <summary>
    /// What was wrong with the stored settings, or null when they were read cleanly or did
    /// not exist.
    /// </summary>
    public string? Warning { get; init; }
}
