using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Platform.Memory;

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

        _window = new MainWindow(provider, coordinator);
        _window.Activate();
    }
}
