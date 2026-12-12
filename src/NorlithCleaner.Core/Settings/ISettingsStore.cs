namespace NorlithCleaner.Core.Settings;

/// <summary>
/// Reads and writes the settings the program remembers.
/// </summary>
/// <remarks>
/// <see cref="LoadAsync"/> never throws for a bad file: it returns the default settings
/// and a warning instead. <see cref="SaveAsync"/> does throw, because a settings change
/// that cannot be written is something the user needs to know about before they close the
/// window and expect it to be remembered.
/// </remarks>
public interface ISettingsStore
{
    /// <summary>Reads the settings, falling back to the defaults.</summary>
    ValueTask<SettingsLoadResult> LoadAsync(CancellationToken cancellationToken = default);

    /// <summary>Writes the settings so that they survive a crash part-way through.</summary>
    /// <exception cref="IOException">The settings could not be written.</exception>
    /// <exception cref="UnauthorizedAccessException">The settings could not be written.</exception>
    ValueTask SaveAsync(CleanerSettings settings, CancellationToken cancellationToken = default);
}
