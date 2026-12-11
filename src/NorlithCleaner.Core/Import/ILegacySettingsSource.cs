namespace NorlithCleaner.Core.Import;

/// <summary>
/// The settings of the program this one replaces, as values.
/// </summary>
/// <remarks>
/// The values are read as objects rather than as registry values, so the mapping between the
/// two programs can be tested without a registry and without the other program installed.
/// </remarks>
public interface ILegacySettingsSource
{
    /// <summary>Whether the other program's settings exist on this PC at all.</summary>
    bool Exists { get; }

    /// <summary>Reads one value.</summary>
    /// <param name="name">The value name, exactly as the other program writes it.</param>
    /// <param name="value">The stored value, as an integer or a string.</param>
    bool TryGetValue(string name, out object? value);
}
