using System.Globalization;
using Microsoft.UI.Xaml;
using NorlithCleaner.Core.Memory;

namespace NorlithCleaner;

public sealed partial class MainWindow : Window
{
    private readonly IMemorySnapshotProvider _provider;

    public MainWindow(IMemorySnapshotProvider provider)
    {
        ArgumentNullException.ThrowIfNull(provider);

        _provider = provider;
        InitializeComponent();

        Title = "Norlith Cleaner";
        AppWindow.Resize(new Windows.Graphics.SizeInt32(520, 420));
    }

    private async void OnRootGridLoaded(object sender, RoutedEventArgs e)
    {
        try
        {
            await RefreshAsync();
        }
        catch (Exception ex)
        {
            ShowFailure(ex);
        }
    }

    private async void OnRefreshClick(object sender, RoutedEventArgs e)
    {
        try
        {
            RefreshButton.IsEnabled = false;
            await RefreshAsync();
        }
        catch (Exception ex)
        {
            ShowFailure(ex);
        }
        finally
        {
            RefreshButton.IsEnabled = true;
        }
    }

    private async Task RefreshAsync()
    {
        var snapshot = await _provider.GetSnapshotAsync();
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

        MessageText.Text =
            "Windows uses spare memory for cache and takes it back when it is needed. "
            + "A lower figure here is not proof of a faster PC.";
    }

    private void ShowFailure(Exception ex)
    {
        UsedText.Text = "Reading unavailable";
        UsedBar.Value = 0;
        MessageText.Text = ex.Message;
    }
}
