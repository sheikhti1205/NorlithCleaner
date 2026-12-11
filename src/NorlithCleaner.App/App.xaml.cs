using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Platform.Memory;
using NorlithCleaner.Platform.Settings;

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
        var provider = new WindowsMemorySnapshotProvider();
        var coordinator = new CleanupCoordinator(
            provider,
            new WindowsMemoryOperationExecutor(),
            TimeProvider.System);

        var settings = new JsonSettingsStore(SettingsFileLocation.DefaultPath);

        _window = new MainWindow(provider, coordinator, settings);
        _window.Activate();
    }
}
