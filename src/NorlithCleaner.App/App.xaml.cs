using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Platform.Memory;
using NorlithCleaner.Platform.Settings;
using NorlithCleaner.Platform.Startup;
using NorlithCleaner.Services;

namespace NorlithCleaner;

public partial class App : Application
{
    private Window? _window;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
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
            CreateAutoStart());

        _window = new MainWindow(state);
        _window.Activate();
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
