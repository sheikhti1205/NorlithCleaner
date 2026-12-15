namespace NorlithCleaner.Platform.Settings;

/// <summary>
/// Where the settings file lives.
/// </summary>
/// <remarks>
/// <para>
/// The roaming application data folder is deliberately not used. These settings describe
/// this machine's scheduled task and this machine's memory, so copying them to another
/// computer would describe a machine that is not there.
/// </para>
/// <para>
/// The folder can be redirected with <see cref="OverrideVariable"/>. That variable exists
/// only so an automated check can run against a temporary folder: nothing in the program
/// sets it, and an unset, empty or nonexistent folder is ignored in favour of the real one.
/// </para>
/// </remarks>
public static class SettingsFileLocation
{
    /// <summary>The folder under the local application data directory.</summary>
    public const string FolderName = "Norlith Cleaner";

    /// <summary>The settings file name.</summary>
    public const string FileName = "settings.json";

    /// <summary>
    /// The environment variable that points the settings folder somewhere else.
    /// </summary>
    public const string OverrideVariable = "NORLITH_SETTINGS_DIR";

    /// <summary>The full path of the settings file for the current user.</summary>
    public static string DefaultPath =>
        System.IO.Path.Combine(OverrideDirectory() ?? DefaultDirectory, FileName);

    private static string DefaultDirectory => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        FolderName);

    private static string? OverrideDirectory() =>
        Environment.GetEnvironmentVariable(OverrideVariable) is { Length: > 0 } directory
        && System.IO.Directory.Exists(directory)
            ? directory
            : null;
}
