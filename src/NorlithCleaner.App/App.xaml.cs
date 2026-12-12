using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Diagnostics;
using NorlithCleaner.Platform.Import;
using NorlithCleaner.Platform.Memory;
using NorlithCleaner.Platform.Settings;
using NorlithCleaner.Platform.Startup;
using NorlithCleaner.Services;

namespace NorlithCleaner;

public partial class App : Application
{
    private Window? _window;
    private SingleInstanceGuard? _instance;
    private TrayPresenter? _tray;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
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

        var selfCheckFolder = SelfCheck.FolderFrom(Environment.GetCommandLineArgs());
        var window = new MainWindow(state, selfCheckFolder);
        _window = window;
        window.Closed += OnWindowClosed;

        instance.ActivationRequested += (_, _) =>
            window.DispatcherQueue.TryEnqueue(window.BringToFront);
        instance.Listen();

        var tray = new TrayPresenter(
            state,
            window.BringToFront,
            window.ShowIfHidden,
            window.CleanNow,
            window.ExitFromTray);

        // The icon is created now, but whether it is there is asked again each time it
        // matters: an Explorer restart the program could not recover from leaves it gone.
        _ = tray.Start();
        window.TrayCreated = tray.IsShowing;
        window.TraySetupFailure = tray.SetupFailure;
        window.TrayAvailable = () => tray.IsShowing;
        _tray = tray;

        // The self-check is the only caller that asks for this: proving the icon comes back
        // after an Explorer restart needs the icon to exist, and nothing else can make that
        // happen on a machine nobody is sitting at.
        if (selfCheckFolder is not null)
        {
            window.TrayRestartProven = tray.RestoreAfterShellRestart();
        }

        window.Activate();
    }

    private void OnWindowClosed(object sender, WindowEventArgs args)
    {
        _tray?.Dispose();
        _tray = null;
        _instance?.Dispose();
        _instance = null;
        _window = null;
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
