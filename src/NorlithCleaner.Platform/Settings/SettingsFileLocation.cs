namespace NorlithCleaner.Platform.Settings;

/// <summary>
/// Where the settings file lives.
/// </summary>
/// <remarks>
/// The roaming application data folder is deliberately not used. These settings describe
/// this machine's scheduled task and this machine's memory, so copying them to another
/// computer would describe a machine that is not there.
/// </remarks>
public static class SettingsFileLocation
{
    /// <summary>The folder under the local application data directory.</summary>
    public const string FolderName = "Norlith Cleaner";

    /// <summary>The settings file name.</summary>
    public const string FileName = "settings.json";

    /// <summary>The full path of the settings file for the current user.</summary>
    public static string DefaultPath => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        FolderName,
        FileName);
}
