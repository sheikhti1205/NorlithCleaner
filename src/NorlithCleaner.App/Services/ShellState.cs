using NorlithCleaner.Core.Import;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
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
public sealed class ShellState : IDisposable
{
    private string? _loadWarning;
    private bool _disposed;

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
        SettingsSession = new SettingsSession(settingsStore);

        SettingsSession.Changed += OnSettingsSessionChanged;
    }

    private void OnSettingsSessionChanged(object? sender, EventArgs e) =>
        SettingsChanged?.Invoke(this, EventArgs.Empty);

    public IMemorySnapshotProvider Snapshots { get; }

    public CleanupCoordinator Coordinator { get; }

    public ISettingsStore SettingsStore { get; }

    /// <summary>Where the settings are kept, shown in the window so it can be found.</summary>
    public string SettingsFilePath { get; }

    public IAutoStartRegistration AutoStart { get; }

    /// <summary>The settings of the program this one replaces, if it is installed.</summary>
    public ILegacySettingsSource LegacySettings { get; }

    /// <summary>The settings in force, and the one place that writes them.</summary>
    public SettingsSession SettingsSession { get; }

    /// <summary>The settings in force.</summary>
    public CleanerSettings Settings => SettingsSession.Current;

    /// <summary>What was wrong with the stored settings, shown once at startup.</summary>
    public string? LoadWarning => _loadWarning ?? SettingsSession.LoadWarning;

    /// <summary>Records a problem with the stored settings that was found before loading.</summary>
    /// <param name="warning">A sentence describing the problem.</param>
    public void SetLoadWarning(string warning)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(warning);

        _loadWarning = warning;
    }

    /// <summary>Raised after the settings have been saved and replaced.</summary>
    public event EventHandler? SettingsChanged;

    /// <summary>Raised when the rail takes or gives up a reserved strip.</summary>
    /// <remarks>
    /// The settings keep the mode the user asked for; this event says the mode in force has
    /// changed, which happens when Windows refuses the strip while the program is already
    /// running. A page that shows the rail's state listens for it so it does not keep
    /// describing a dock that is no longer held.
    /// </remarks>
    public event EventHandler? RailModeChanged;

    /// <summary>Tells listeners that the rail's mode in force has changed.</summary>
    public void AnnounceRailMode() => RailModeChanged?.Invoke(this, EventArgs.Empty);

    /// <summary>
    /// Raised whenever a new memory reading has been published.
    /// </summary>
    /// <remarks>
    /// The reading is published rather than polled, so the notification-area icon, the rail
    /// and the overview show the same figure instead of each sampling the machine on a timer
    /// of its own. The rail publishes from the thread that took the reading, so a handler
    /// that draws must marshal to its own thread.
    /// </remarks>
    public event EventHandler<MemorySnapshot>? MemoryUpdated;

    /// <summary>The most recent reading any part of the program has published.</summary>
    public MemorySnapshot? LastMemory { get; private set; }

    /// <summary>
    /// Asks the program for a fresh memory reading, or null when nothing is sampling.
    /// </summary>
    /// <remarks>
    /// Set while the rail is on: its sampler is then the one timer in the program, and a
    /// page that wants a new reading asks it rather than opening a second one.
    /// </remarks>
    public Action? RequestMemorySample { get; set; }

    /// <summary>
    /// Reads the mode the rail is actually in, or null when nothing has set it.
    /// </summary>
    /// <remarks>
    /// The settings hold what was asked for; this holds what happened. A request to reserve a
    /// strip that Windows would not grant leaves the rail floating, and the Settings page reports
    /// the mode in force beside the stored request so the two are never confused.
    /// </remarks>
    public Func<RailMode>? RailModeInForce { get; set; }

    /// <summary>
    /// Opens the rail's own controls, or null when no rail is running.
    /// </summary>
    /// <remarks>
    /// The keyboard path from Settings needs to reach the rail without a pointer. The call
    /// answers whether the controls actually opened, so a page can report a rail that could
    /// not be shown instead of leaving a button that looks like it did nothing.
    /// </remarks>
    public Func<bool>? OpenRailControls { get; set; }

    /// <summary>Publishes a reading that the window has just shown.</summary>
    /// <param name="snapshot">The reading.</param>
    public void PublishMemory(MemorySnapshot snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);

        if (_disposed)
        {
            return;
        }

        LastMemory = snapshot;
        MemoryUpdated?.Invoke(this, snapshot);
    }

    /// <summary>The most recent cleanup run, or null if none has finished.</summary>
    public CleanupReport? LastRun { get; private set; }

    /// <summary>Raised on the interface thread when a cleanup run's report is recorded.</summary>
    /// <remarks>
    /// A run can be started from the window or from the notification area, and the page that
    /// started it may be gone by the time it finishes. Announcing the result lets whichever
    /// page is on screen show it, instead of staying in a running state that has already
    /// ended.
    /// </remarks>
    public event EventHandler<CleanupReport>? RunRecorded;

    /// <summary>Remembers the run that just finished, for the diagnostics report.</summary>
    /// <param name="report">The run's report.</param>
    public void RecordRun(CleanupReport report)
    {
        ArgumentNullException.ThrowIfNull(report);

        if (_disposed)
        {
            return;
        }

        LastRun = report;

        RunRecorded?.Invoke(this, report);
    }

    /// <summary>Reads the stored settings. Never throws for a bad file.</summary>
    public Task LoadAsync() => SettingsSession.LoadAsync();

    /// <summary>
    /// Applies a change to the settings, writes it, and then makes it current.
    /// </summary>
    /// <remarks>
    /// The change is a function rather than a finished object on purpose. Two pages can
    /// change two different settings at the same time, and the second one must be applied to
    /// the result of the first instead of to a copy taken before it.
    /// </remarks>
    /// <param name="change">The change, applied to the settings in force.</param>
    /// <exception cref="IOException">The settings could not be written.</exception>
    /// <exception cref="UnauthorizedAccessException">The settings could not be written.</exception>
    public Task UpdateAsync(Func<CleanerSettings, CleanerSettings> change) =>
        SettingsSession.ChangeAsync(change);

    /// <summary>
    /// Applies a change only if the settings still satisfy a condition, under the same gate.
    /// </summary>
    /// <param name="stillApplies">Checked against the settings in force before the change.</param>
    /// <param name="change">The change, applied when the condition still holds.</param>
    /// <returns>True when the change was stored; false when a newer change superseded it.</returns>
    public Task<bool> TryUpdateAsync(
        Func<CleanerSettings, bool> stillApplies,
        Func<CleanerSettings, CleanerSettings> change) =>
        SettingsSession.ChangeIfAsync(stillApplies, change);

    /// <summary>Releases the settings session.</summary>
    /// <remarks>
    /// The coordinator is disposed by the window, which owns it; this type owns only the
    /// settings.
    /// </remarks>
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        SettingsSession.Changed -= OnSettingsSessionChanged;

        // Every subscriber is dropped, not just the settings one. A run that finishes or a
        // reading that arrives after disposal must not reach a page whose window is gone.
        SettingsChanged = null;
        RunRecorded = null;
        MemoryUpdated = null;
        RailModeChanged = null;
        RequestMemorySample = null;
        RailModeInForce = null;
        OpenRailControls = null;

        SettingsSession.Dispose();
        GC.SuppressFinalize(this);
    }
}
