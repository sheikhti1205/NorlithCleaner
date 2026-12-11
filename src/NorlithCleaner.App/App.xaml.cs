using Microsoft.UI.Xaml;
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
        _window = new MainWindow(provider);
        _window.Activate();
    }
}
