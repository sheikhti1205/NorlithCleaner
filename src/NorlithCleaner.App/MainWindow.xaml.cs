using System.Globalization;
using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;

namespace NorlithCleaner;

public sealed partial class MainWindow : Window, IDisposable
{
    private readonly IMemorySnapshotProvider _snapshots;
    private readonly CleanupCoordinator _coordinator;
    private readonly ISettingsStore _settingsStore;
    private CleanerSettings _settings = CleanerSettings.Default;
    private bool _disposed;

    public MainWindow(
        IMemorySnapshotProvider snapshots,
        CleanupCoordinator coordinator,
        ISettingsStore settingsStore)
    {
        ArgumentNullException.ThrowIfNull(snapshots);
        ArgumentNullException.ThrowIfNull(coordinator);
        ArgumentNullException.ThrowIfNull(settingsStore);

        _snapshots = snapshots;
        _coordinator = coordinator;
        _settingsStore = settingsStore;

        InitializeComponent();

        Title = "Norlith Cleaner";
        AppWindow.Resize(new Windows.Graphics.SizeInt32(520, 460));
        Closed += OnClosed;
    }

    /// <summary>Releases the coordinator this window owns.</summary>
    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }

        _disposed = true;
        _coordinator.Dispose();
        GC.SuppressFinalize(this);
    }

    private void OnClosed(object sender, WindowEventArgs args) => Dispose();

    private async void OnRootGridLoaded(object sender, RoutedEventArgs e)
    {
        try
        {
            var loaded = await _settingsStore.LoadAsync();
            _settings = loaded.Settings;

            await RefreshAsync();

            if (loaded.Warning is { Length: > 0 } warning)
            {
                MessageText.Text = warning;
            }
        }
        catch (Exception exception)
        {
            ShowFailure(exception);
        }
    }

    private async void OnRefreshClick(object sender, RoutedEventArgs e)
    {
        await RunExclusiveAsync(RefreshAsync);
    }

    private async void OnCleanClick(object sender, RoutedEventArgs e)
    {
        await RunExclusiveAsync(async () =>
        {
            var report = await _coordinator.RunAsync(_settings.Operations);
            Show(report.After);
            MessageText.Text = DescribeReport(report);
        });
    }

    /// <summary>
    /// Runs one piece of work with both buttons disabled, so a click cannot start a second
    /// run while the first is still going.
    /// </summary>
    private async Task RunExclusiveAsync(Func<Task> work)
    {
        CleanButton.IsEnabled = false;
        RefreshButton.IsEnabled = false;

        try
        {
            await work();
        }
        catch (CleanupAlreadyRunningException)
        {
            MessageText.Text = "A cleanup is already running.";
        }
        catch (Exception exception)
        {
            ShowFailure(exception);
        }
        finally
        {
            CleanButton.IsEnabled = true;
            RefreshButton.IsEnabled = true;
        }
    }

    private async Task RefreshAsync()
    {
        var snapshot = await _snapshots.GetSnapshotAsync();

        Show(snapshot);

        MessageText.Text =
            "Windows uses spare memory for cache and takes it back when it is needed. "
            + "A lower figure here is not proof of a faster PC.";
    }

    private void Show(MemorySnapshot snapshot)
    {
        var culture = CultureInfo.CurrentCulture;

        UsedText.Text = MemoryDisplay.FormatBytes(snapshot.UsedPhysicalBytes, culture)
            + " of "
            + MemoryDisplay.FormatBytes(snapshot.TotalPhysicalBytes, culture);

        UsedBar.Value = MemoryDisplay.PercentOf(
            snapshot.UsedPhysicalBytes,
            snapshot.TotalPhysicalBytes);

        TotalText.Text = "Available: "
            + MemoryDisplay.FormatBytes(snapshot.AvailablePhysicalBytes, culture);

        CommitText.Text = "Committed: "
            + MemoryDisplay.FormatBytes(snapshot.CommitChargeBytes, culture)
            + " of "
            + MemoryDisplay.FormatBytes(snapshot.CommitLimitBytes, culture);

        UpdatedText.Text = "Updated "
            + snapshot.CapturedAt.ToLocalTime().ToString("HH:mm:ss", culture);
    }

    private static string DescribeReport(CleanupReport report)
    {
        var culture = CultureInfo.CurrentCulture;

        var change = "Available memory changed from "
            + MemoryDisplay.FormatBytes(report.Before.AvailablePhysicalBytes, culture)
            + " to "
            + MemoryDisplay.FormatBytes(report.After.AvailablePhysicalBytes, culture)
            + ".";

        var failures = report.Outcomes
            .Where(outcome => !outcome.Succeeded)
            .Select(outcome => MemoryOperationCatalog.GetInfo(outcome.Operation).DisplayName)
            .ToArray();

        if (failures.Length == 0)
        {
            return change + " Every operation completed.";
        }

        return change
            + " These operations did not complete: "
            + string.Join(", ", failures)
            + ".";
    }

    private void ShowFailure(Exception exception)
    {
        UsedText.Text = "Reading unavailable";
        UsedBar.Value = 0;
        MessageText.Text = exception.Message;
    }
}
