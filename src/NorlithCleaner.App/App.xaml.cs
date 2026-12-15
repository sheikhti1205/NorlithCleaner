using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Diagnostics;
using NorlithCleaner.Platform.Import;
using NorlithCleaner.Platform.Memory;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Platform.Settings;
using NorlithCleaner.Platform.Startup;
using NorlithCleaner.Services;

namespace NorlithCleaner;

public partial class App : Application
{
    private MainWindow? _main;
    private ShellState? _shell;
    private SingleInstanceGuard? _instance;
    private TrayPresenter? _tray;
    private RailWindow? _rail;
    private RailSampler? _sampler;
    private ForegroundWindowWatcher? _foreground;
    private bool _railEnabled;
    private bool _railAttentive;
    private bool _mainVisible;

    public App()
    {
        InitializeComponent();
    }

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        // The rail's input model rests on one platform behaviour no compiler can confirm:
        // whether a window that never activates still receives hover and a click. The spike
        // answers it on the build machine before any rail code exists.
        if (RailInputSpike.TryGetLogPath(Environment.GetCommandLineArgs()) is { } spikeLog)
        {
            _ = RailInputSpike.RunAsync(spikeLog).ContinueWith(
                task => Environment.Exit(task.Result),
                TaskScheduler.Default);
            return;
        }

        var arguments = Environment.GetCommandLineArgs();

        // Windows 11 is the floor. Starting below it would run the operations against APIs
        // that are not there and show a window whose layout was never checked, so the program
        // says why once and leaves instead of failing somewhere less clear.
        if (!WindowsVersion.IsSupported(Environment.OSVersion.Version.Build))
        {
            NativeDialog.Error(
                "Norlith Cleaner needs Windows 11 (build 22000 or later). This copy of Windows is older, so the program will not start.",
                "Norlith Cleaner");
            Environment.Exit(1);
            return;
        }

        var instance = new SingleInstanceGuard(SingleInstanceGuard.DefaultName);

        if (!instance.IsFirstInstance)
        {
            // Another copy is already open. It is asked to come forward and this one leaves
            // without creating a window: two copies would run the same operations against
            // the same memory and disagree about the result.
            instance.SignalOwner();
            instance.Dispose();
            Exit();
            return;
        }

        _instance = instance;

        var snapshots = new WindowsMemorySnapshotProvider();

        var coordinator = new CleanupCoordinator(
            snapshots,
            new WindowsMemoryOperationExecutor(),
            TimeProvider.System);

        var settingsPath = SettingsFileLocation.DefaultPath;
        var settingsStore = new JsonSettingsStore(settingsPath);

        var state = new ShellState(
            snapshots,
            coordinator,
            settingsStore,
            settingsPath,
            CreateAutoStart(),
            new RegistryLegacySettingsSource());

        _shell = state;

        // The settings are read before any window is created, because whether the main window
        // opens at all depends on them: at sign-in with the rail on, only the rail and the
        // notification area appear.
        try
        {
            await state.LoadAsync();
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            state.SetLoadWarning("The settings could not be read: " + exception.Message);
        }

        var selfCheckFolder = SelfCheck.FolderFrom(arguments);
        SelfCheck.WatchForCrash(selfCheckFolder);
        var window = new MainWindow(state, selfCheckFolder);
        _main = window;
        window.Closed += OnWindowClosed;

        instance.ActivationRequested += (_, _) =>
            window.DispatcherQueue.TryEnqueue(window.BringToFront);
        instance.Listen();

        var tray = new TrayPresenter(
            state,
            window.BringToFront,
            window.ShowIfHidden,
            window.CleanNow,
            ExitProgram);

        // The icon is created now, but whether it is there is asked again each time it
        // matters: an Explorer restart the program could not recover from leaves it gone.
        _ = tray.Start();
        window.TrayCreated = tray.IsShowing;
        window.TraySetupFailure = tray.SetupFailure;
        window.TrayAvailable = () => tray.IsShowing;
        _tray = tray;

        ApplyRail(state);

        window.RailEnabled = _railEnabled;
        window.RailSource = () => _rail;

        // Whether the window is on screen is what chooses the sampling cadence, and the
        // window reports it itself, because hide, show, minimize and restore do not all
        // raise the same platform event.
        window.DisplayedChanged += (_, _) =>
        {
            _mainVisible = window.IsDisplayed;
            UpdateAttention();
        };
        _mainVisible = window.IsDisplayed;

        state.SettingsChanged += (_, _) => OnSettingsChanged();

        // The self-check is the only caller that asks for this: proving the icon comes back
        // after an Explorer restart needs the icon to exist, and nothing else can make that
        // happen on a machine nobody is sitting at.
        if (selfCheckFolder is not null)
        {
            window.TrayRestartProven = tray.RestoreAfterShellRestart();
        }

        var startedAtSignIn = HasLogonArgument(arguments);

        if (startedAtSignIn && _railEnabled && selfCheckFolder is null)
        {
            // Signing in with the rail on starts the program as the rail and the icon. The
            // main window is created so every other path can reach it, but it is not shown.
            window.HideForSignIn();
        }
        else
        {
            window.Activate();
        }

        // Activation moves the foreground to the main window. Announcing after it lands makes
        // the rail's first reveal follow that change without waiting for the hook to deliver
        // it first.
        _foreground?.Announce();
    }

    private void OnWindowClosed(object sender, WindowEventArgs args)
    {
        StopRail();
        _tray?.Dispose();
        _tray = null;
        _instance?.Dispose();
        _instance = null;
        _main = null;
        _shell?.Dispose();
        _shell = null;
    }

    /// <summary>
    /// Builds or rebuilds the rail to match the settings in force.
    /// </summary>
    /// <param name="state">The state every part of the rail reads through.</param>
    private void ApplyRail(ShellState state)
    {
        var desired = state.Settings.Rail.Sanitized();

        StopRail();

        _railEnabled = desired.Enabled;

        if (!desired.Enabled || _main is null)
        {
            return;
        }

        var sampler = new RailSampler(
            state,
            state.Snapshots,
            static () => new PdhQuerySource(),
            TimeProvider.System);

        RailWindow rail;

        try
        {
            rail = new RailWindow(
                desired,
                () => _main?.ShowSettings(showRailCategory: true),
                RunCleanFromRail,
                ExitProgram,
                ChangeEdgeAsync,
                ChangePositionAsync,
                SetRailAttentive,
                sampler.RequestSample,
                () => sampler.CaptureWatermark);
        }
        catch (Exception exception) when (
            exception is not OutOfMemoryException and not StackOverflowException)
        {
            // A rail that cannot be created is a feature that does not appear. The program
            // itself still works, and the window the user is looking at says nothing about a
            // component they have not seen yet.
            sampler.Dispose();
            _railEnabled = false;
            return;
        }

        sampler.Sampled += (_, sample) => rail.Apply(sample);

        rail.SetMediaCommands(
            () => _ = sampler.ToggleMediaAsync(),
            () => _ = sampler.NextMediaAsync(),
            () => _ = sampler.PreviousMediaAsync());

        _sampler = sampler;
        _rail = rail;
        _railAttentive = false;
        _mainVisible = _main?.IsDisplayed == true;
        state.RequestMemorySample = sampler.RequestSample;
        state.RailModeInForce = () => _rail?.ModeInForce ?? state.Settings.Rail.Sanitized().Mode;
        state.OpenRailControls = () => _rail?.OpenControlsFromSettings() == true;

        sampler.Start();
        UpdateAttention();
        rail.ApplyTheme(state.Settings.Theme);

        // What is in front is decided before the rail may put any window on screen. Showing
        // first and hiding on the watcher's first announce leaves a flash of rail over an
        // excluded or fullscreen program.
        rail.ShowRail(ForegroundWindowWatcher.Describe());
        StartForegroundWatch(rail, sampler);
    }

    /// <summary>Records that the rail itself is in use and refreshes the cadence.</summary>
    /// <param name="attentive">Whether the rail is hovered or open.</param>
    private void SetRailAttentive(bool attentive)
    {
        _railAttentive = attentive;
        UpdateAttention();
    }

    /// <summary>
    /// Chooses the cadence from every reason to look closely at the machine.
    /// </summary>
    /// <remarks>
    /// The rail being hovered or open is one reason; the main window being on screen is the
    /// other. Neither sets the cadence back to idle on its own, because the other may still
    /// be true. A machine with both closed samples at the quiet rate.
    /// </remarks>
    private void UpdateAttention() => _sampler?.SetAttentive(_railAttentive || _mainVisible);

    private void StartForegroundWatch(RailWindow rail, RailSampler sampler)
    {
        var watcher = new ForegroundWindowWatcher();

        watcher.Changed += (_, app) =>
        {
            var hide = rail.ShouldHideFor(app);

            // Pause first when hiding and resume first when returning, so the reading the
            // rail asks for on its way back is not swallowed by the old paused state.
            sampler.SetPaused(hide);
            rail.SetObscured(hide);
        };

        // A rail that gives up its strip can retreat where it could not a moment ago, so
        // what is in front is judged again at once instead of waiting for a change. The
        // Settings page is told as well, because it may be open and describing the old mode.
        rail.ModeChanged += (_, _) =>
        {
            watcher.Announce();
            _shell?.AnnounceRailMode();
        };

        _foreground = watcher;

        // The announcement reconciles the cadence and any foreground change that happened
        // while the rail was starting. The rail itself already made its first visibility
        // decision from the foreground in front, before it showed anything.
        watcher.Announce();
    }

    /// <summary>Removes the rail and everything that feeds it.</summary>
    private void StopRail()
    {
        if (_shell is { } state)
        {
            state.RequestMemorySample = null;
            state.OpenRailControls = null;
        }

        _foreground?.Dispose();
        _foreground = null;

        _sampler?.Dispose();
        _sampler = null;
        _railAttentive = false;

        if (_rail is not null)
        {
            _rail.Dispose();
            _rail.Close();
            _rail = null;
        }
    }

    private void OnSettingsChanged()
    {
        if (_shell is null)
        {
            return;
        }

        var rails = _shell.Settings.Rail.Sanitized();
        var theme = _shell.Settings.Theme;
        var active = rails.Enabled;

        if (active == _railEnabled && _rail is not null)
        {
            if (SameRail(rails, _rail.Settings))
            {
                // Only the theme can have changed, and rebuilding the rail for that would take
                // the strip away and put it back for a colour.
                _rail.ApplyTheme(theme);
                return;
            }

            // A saved top rail keeps the window it has always had: auto-hide is one of its
            // own timers rather than the side rail's state, so a change to it still rebuilds
            // that window exactly as it used to. Only a side rail applies these in place.
            if (rails.Edge != RailEdge.Top && SameRailShell(rails, _rail.Settings))
            {
                // A change to the compact block, or to auto-hide, is a change to the rail the
                // user is looking at: moving it along its edge or reordering its readings must
                // not release a reserved strip and rebuild every window.
                _rail.ApplyTheme(theme);
                _rail.ApplySettings(rails);
                return;
            }
        }

        ApplyRail(_shell);

        if (_main is not null)
        {
            _main.RailEnabled = _railEnabled;
        }
    }

    /// <summary>Compares two rail settings by value, including the exclusion list.</summary>
    /// <remarks>
    /// The compact block is compared by meaning, not by identity: two lists that hold the
    /// same enabled readings in a different order say the same thing, while two lists that
    /// hold them in a different order in <see cref="RailCompactSettings.Order"/> do not.
    /// </remarks>
    private static bool SameRail(RailSettings left, RailSettings right) =>
        left.Enabled == right.Enabled
        && left.AutoHide == right.AutoHide
        && left.Edge == right.Edge
        && left.Mode == right.Mode
        && left.FullEdge == right.FullEdge
        && left.HideInFullscreen == right.HideInFullscreen
        && string.Equals(left.DisplayDeviceName, right.DisplayDeviceName, StringComparison.OrdinalIgnoreCase)
        && left.ExcludedApps.SequenceEqual(right.ExcludedApps, StringComparer.OrdinalIgnoreCase)
        && SameCompact(left.Compact, right.Compact)
        && SameAppearance(left.Appearance, right.Appearance);

    /// <summary>Compares the settings that decide whether the rail has to be rebuilt.</summary>
    /// <remarks>
    /// Everything except the compact block and auto-hide is here. Those two are applied to
    /// the running window by <see cref="RailWindow.ApplySettings"/>, so a change to them does
    /// not count as a different rail.
    /// </remarks>
    private static bool SameRailShell(RailSettings left, RailSettings right) =>
        left.Enabled == right.Enabled
        && left.Edge == right.Edge
        && left.Mode == right.Mode
        && left.FullEdge == right.FullEdge
        && left.HideInFullscreen == right.HideInFullscreen
        && string.Equals(left.DisplayDeviceName, right.DisplayDeviceName, StringComparison.OrdinalIgnoreCase)
        && left.ExcludedApps.SequenceEqual(right.ExcludedApps, StringComparer.OrdinalIgnoreCase);

    /// <summary>Compares two compact blocks by value.</summary>
    private static bool SameCompact(RailCompactSettings? left, RailCompactSettings? right)
    {
        var first = (left ?? RailCompactSettings.Default).Sanitized();
        var second = (right ?? RailCompactSettings.Default).Sanitized();

        return first.Density == second.Density
            && first.VisibleItemCount == second.VisibleItemCount
            && first.Order.SequenceEqual(second.Order)
            && first.EnabledItems.OrderBy(item => item).SequenceEqual(second.EnabledItems.OrderBy(item => item))
            && first.PositionPercent == second.PositionPercent
            && first.HandleWidthDips == second.HandleWidthDips
            && first.HandleHeightDips == second.HandleHeightDips
            && first.RevealDelayMs == second.RevealDelayMs
            && first.AutoHideDelayMs == second.AutoHideDelayMs
            && first.CardCloseDelayMs == second.CardCloseDelayMs
            && first.ShowHideButton == second.ShowHideButton;
    }

    /// <summary>Compares two appearance blocks by value, as the rail paints them.</summary>
    /// <remarks>
    /// Colours are compared after sanitizing, so a file that wrote a colour in lowercase does
    /// not count as a change when it is written again in capitals, and an unreadable colour
    /// that both blocks drop does not keep repainting the rail.
    /// </remarks>
    private static bool SameAppearance(RailAppearanceSettings? left, RailAppearanceSettings? right)
    {
        var first = (left ?? RailAppearanceSettings.Default).Sanitized();
        var second = (right ?? RailAppearanceSettings.Default).Sanitized();

        return first.Preset == second.Preset
            && string.Equals(first.Cpu, second.Cpu, StringComparison.Ordinal)
            && string.Equals(first.Gpu, second.Gpu, StringComparison.Ordinal)
            && string.Equals(first.Memory, second.Memory, StringComparison.Ordinal)
            && string.Equals(first.Disk, second.Disk, StringComparison.Ordinal)
            && string.Equals(first.Battery, second.Battery, StringComparison.Ordinal);
    }

    private Task ChangeEdgeAsync(RailEdge edge) =>
        _shell?.UpdateAsync(settings => settings with { Rail = settings.Rail with { Edge = edge } })
        ?? Task.CompletedTask;

    /// <summary>
    /// Saves where the rail sits along its edge, if the drag still owns the placement.
    /// </summary>
    /// <param name="percent">The new position, from 0 at the top to 100 at the bottom.</param>
    /// <param name="expectedPercent">The committed position the drag started from.</param>
    /// <param name="expectedEdge">The edge the drag was measured on.</param>
    /// <param name="stillCurrent">Whether no newer placement has superseded the drag.</param>
    /// <returns>True when the position was stored; false when a newer placement won.</returns>
    /// <remarks>
    /// A drag is computed from what was committed when the pointer went down. If another
    /// placement lands before this write reaches the settings gate, the drag is stale and
    /// must leave the newer position alone rather than overwriting it.
    /// </remarks>
    private Task<bool> ChangePositionAsync(
        int percent,
        int expectedPercent,
        RailEdge expectedEdge,
        Func<bool> stillCurrent) =>
        _shell?.TryUpdateAsync(
            settings => stillCurrent()
                && settings.Rail.Edge == expectedEdge
                && (settings.Rail.Compact ?? RailCompactSettings.Default).PositionPercent
                    == expectedPercent,
            settings => settings with
            {
                Rail = settings.Rail with
                {
                    Compact = (settings.Rail.Compact ?? RailCompactSettings.Default)
                        with { PositionPercent = percent },
                },
            })
        ?? Task.FromResult(false);

    /// <summary>Runs the saved cleanup without opening the window.</summary>
    /// <remarks>
    /// The same coordinator the page uses, so a run started from the rail and one started
    /// from the window cannot overlap, and the report reaches whichever page is open.
    /// </remarks>
    private async void RunCleanFromRail()
    {
        if (_shell is not { } state)
        {
            return;
        }

        // With nothing selected the coordinator refuses the run, and this is not the place
        // to raise that: the window's own page is where the selection is made.
        if (state.Settings.Operations.Count == 0)
        {
            _rail?.CleanFinished();
            return;
        }

        try
        {
            var report = await state.Coordinator.RunAsync(
                state.Settings.Operations,
                progress: null,
                CancellationToken.None);

            state.RecordRun(report);
        }
        catch (CleanupAlreadyRunningException)
        {
            // Another run owns the coordinator; the report for it is on its way.
        }
        catch (MemorySnapshotUnavailableException)
        {
            // The rail's own figures will say what is missing; there is nothing to add here.
        }
        finally
        {
            _rail?.CleanFinished();
        }
    }

    /// <summary>Ends the program from the rail, the icon or a second launch.</summary>
    private void ExitProgram()
    {
        if (_main is null)
        {
            StopRail();
            _tray?.Dispose();
            _tray = null;
            _instance?.Dispose();
            _instance = null;
            Exit();
            return;
        }

        StopRail();
        _main.ExitForShutdown();
    }

    private static bool HasLogonArgument(IReadOnlyList<string> arguments)
    {
        foreach (var argument in arguments)
        {
            if (string.Equals(argument, ScheduledTaskDefinition.LogonArgument, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>
    /// Creates the sign-in registration, or a stand-in that explains why it could not be
    /// created.
    /// </summary>
    /// <remarks>
    /// A program that cannot describe itself well enough to register a task can still clean
    /// memory, so this does not stop the launch. The Settings page reports the reason in
    /// place of the toggle's state.
    /// </remarks>
    private static IAutoStartRegistration CreateAutoStart()
    {
        try
        {
            return WindowsAutoStartRegistration.ForCurrentProcess();
        }
        catch (AutoStartRegistrationException exception)
        {
            return new UnavailableAutoStartRegistration(exception.Message);
        }
    }
}
