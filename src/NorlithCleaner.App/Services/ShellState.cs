using NorlithCleaner.Core.Import;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Core.Startup;

namespace NorlithCleaner.Services;

/// <summary>
/// The services and the current settings that every page works through.
/// </summary>
/// <remarks>
/// One instance is created at launch and handed to each page by the frame, which keeps the
/// pages free of static state and makes what each one depends on visible in its signature.
/// </remarks>
public sealed class ShellState
{
    public ShellState(
        IMemorySnapshotProvider snapshots,
        CleanupCoordinator coordinator,
        ISettingsStore settingsStore,
        string settingsFilePath,
        IAutoStartRegistration autoStart,
        ILegacySettingsSource legacySettings)
    {
        ArgumentNullException.ThrowIfNull(snapshots);
        ArgumentNullException.ThrowIfNull(coordinator);
        ArgumentNullException.ThrowIfNull(settingsStore);
        ArgumentException.ThrowIfNullOrWhiteSpace(settingsFilePath);
        ArgumentNullException.ThrowIfNull(autoStart);
        ArgumentNullException.ThrowIfNull(legacySettings);

        Snapshots = snapshots;
        Coordinator = coordinator;
        SettingsStore = settingsStore;
        SettingsFilePath = settingsFilePath;
        AutoStart = autoStart;
        LegacySettings = legacySettings;
    }

    public IMemorySnapshotProvider Snapshots { get; }

    public CleanupCoordinator Coordinator { get; }

    public ISettingsStore SettingsStore { get; }

    /// <summary>Where the settings are kept, shown in the window so it can be found.</summary>
    public string SettingsFilePath { get; }

    public IAutoStartRegistration AutoStart { get; }

    /// <summary>The settings of the program this one replaces, if it is installed.</summary>
    public ILegacySettingsSource LegacySettings { get; }

    /// <summary>The settings in force.</summary>
    public CleanerSettings Settings { get; private set; } = CleanerSettings.Default;

    /// <summary>What was wrong with the stored settings, shown once at startup.</summary>
    public string? LoadWarning { get; private set; }

    /// <summary>Records a problem with the stored settings that was found before loading.</summary>
    /// <param name="warning">A sentence describing the problem.</param>
    public void SetLoadWarning(string warning)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(warning);

        LoadWarning = warning;
    }

    /// <summary>Raised after the settings have been saved and replaced.</summary>
    public event EventHandler? SettingsChanged;

    /// <summary>
    /// Raised on the interface thread whenever a new memory reading has been displayed.
    /// </summary>
    /// <remarks>
    /// The reading is published rather than polled, so the notification-area icon shows
    /// the same figure as the window instead of sampling the machine on a timer of its own.
    /// </remarks>
    public event EventHandler<MemorySnapshot>? MemoryUpdated;

    /// <summary>Publishes a reading that the window has just shown.</summary>
    /// <param name="snapshot">The reading.</param>
    public void PublishMemory(MemorySnapshot snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);

        MemoryUpdated?.Invoke(this, snapshot);
    }

    /// <summary>The most recent cleanup run, or null if none has finished.</summary>
    public CleanupReport? LastRun { get; private set; }

    /// <summary>Remembers the run that just finished, for the diagnostics report.</summary>
    /// <param name="report">The run's report.</param>
    public void RecordRun(CleanupReport report)
    {
        ArgumentNullException.ThrowIfNull(report);

        LastRun = report;
    }

    /// <summary>Reads the stored settings. Never throws for a bad file.</summary>
    public async Task LoadAsync()
    {
        var loaded = await SettingsStore.LoadAsync();

        Settings = loaded.Settings;
        LoadWarning = loaded.Warning;
    }

    /// <summary>
    /// Saves the settings and then makes them current.
    /// </summary>
    /// <remarks>
    /// The save happens first. A change the user made and that could not be written must be
    /// reported, not applied in memory and silently forgotten when the window closes.
    /// </remarks>
    /// <exception cref="IOException">The settings could not be written.</exception>
    /// <exception cref="UnauthorizedAccessException">The settings could not be written.</exception>
    public async Task UpdateAsync(CleanerSettings settings)
    {
        ArgumentNullException.ThrowIfNull(settings);

        await SettingsStore.SaveAsync(settings);

        Settings = settings;
        SettingsChanged?.Invoke(this, EventArgs.Empty);
    }
}
