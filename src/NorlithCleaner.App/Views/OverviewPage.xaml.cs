using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Navigation;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Services;

namespace NorlithCleaner.Views;

public sealed partial class OverviewPage : Page
{
    private ShellState? _state;

    public OverviewPage()
    {
        InitializeComponent();

        // Keyboard routes to the same two actions as the buttons, registered on the buttons
        // themselves so a disabled button cannot be fired by its shortcut either. They are
        // added here rather than declared in XAML so the key and modifier types are checked
        // by the compiler.
        AddAccelerator(CleanButton, Windows.System.VirtualKey.Enter, Windows.System.VirtualKeyModifiers.Control, OnCleanClick);
        AddAccelerator(RefreshButton, Windows.System.VirtualKey.R, Windows.System.VirtualKeyModifiers.Control, OnRefreshClick);
    }

    private void AddAccelerator(
        Control target,
        Windows.System.VirtualKey key,
        Windows.System.VirtualKeyModifiers modifiers,
        RoutedEventHandler handler)
    {
        var accelerator = new KeyboardAccelerator
        {
            Key = key,
            Modifiers = modifiers,
        };

        accelerator.Invoked += (_, args) =>
        {
            args.Handled = true;

            // An accelerator belongs to its element's scope, and whether a disabled button
            // still owns its shortcut is not worth depending on. The check makes the
            // shortcut and the button follow the same rule.
            if (!target.IsEnabled)
            {
                return;
            }

            handler(this, new RoutedEventArgs());
        };

        target.KeyboardAccelerators.Add(accelerator);
    }

    /// <summary>The states this page can be in, named rather than inferred.</summary>
    private enum PageState
    {
        Idle,
        Running,
        Completed,
        PartiallyCompleted,
        Failed,
    }

    /// <summary>
    /// The report this page has already displayed, so a refresh shows the explanation again
    /// instead of repeating a result the reader has seen.
    /// </summary>
    private CleanupReport? _shownReport;

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);

        _state = e.Parameter as ShellState;

        if (_state is not null)
        {
            _state.SettingsChanged += OnSettingsChanged;
            _state.RunRecorded += OnRunRecorded;
            _state.MemoryUpdated += OnMemoryUpdated;
            ShowSelection();
        }

        // A run started from the notification area, or started here before the page was left,
        // is still going. The page shows that rather than an idle one with both buttons
        // enabled, which would look like nothing is happening and would fail on the click.
        SetState(_state?.Coordinator.IsRunning == true ? PageState.Running : PageState.Idle);
        _ = RefreshAsync();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        base.OnNavigatedFrom(e);

        if (_state is not null)
        {
            _state.SettingsChanged -= OnSettingsChanged;
            _state.RunRecorded -= OnRunRecorded;
            _state.MemoryUpdated -= OnMemoryUpdated;
        }
    }

    private void OnMemoryUpdated(object? sender, MemorySnapshot snapshot)
    {
        // Published from wherever the reading was taken, which is not this thread when the
        // rail is sampling.
        if (DispatcherQueue.HasThreadAccess)
        {
            Show(snapshot);
            return;
        }

        _ = DispatcherQueue.TryEnqueue(() => Show(snapshot));
    }

    private void OnSettingsChanged(object? sender, EventArgs e) => ShowSelection();

    private void OnRunRecorded(object? sender, CleanupReport report)
    {
        _shownReport = report;
        _state?.PublishMemory(report.After);
        Show(report.After);
        SetState(report.AllSucceeded ? PageState.Completed : PageState.PartiallyCompleted);
        StatusText.Text = DescribeReport(report);
    }

    private async void OnRefreshClick(object sender, RoutedEventArgs e) => await RefreshAsync();

    private async void OnCleanClick(object sender, RoutedEventArgs e) => await StartCleanAsync();

    /// <summary>
    /// Runs the selected operations and reports what happened.
    /// </summary>
    /// <remarks>
    /// Called by the button and by the notification-area menu. Both paths reach the same
    /// place, and the coordinator refuses a second run while the first is going, so
    /// clicking twice is harmless.
    /// </remarks>
    public async Task StartCleanAsync()
    {
        if (_state is null)
        {
            return;
        }

        SetState(PageState.Running);
        StatusText.Text = "Preparing…";

        var progress = new Progress<CleanupProgress>(ShowProgress);

        try
        {
            var report = await _state.Coordinator.RunAsync(
                _state.Settings.Operations,
                progress,
                CancellationToken.None);

            _state.RecordRun(report);

            Show(report.After);
            SetState(report.AllSucceeded ? PageState.Completed : PageState.PartiallyCompleted);
            StatusText.Text = DescribeReport(report);
        }
        catch (CleanupAlreadyRunningException exception)
        {
            // Either a run is still going, or a native call from an earlier run has not
            // returned. In the first case the page stays in the running state it already set:
            // going idle here would enable both buttons over a run that is still in progress,
            // and the report for that run ends the state when it arrives. In the second case
            // no report is coming, so the buttons come back and the message says which
            // operation is still out there.
            if (_state.Coordinator.IsRunning)
            {
                SetState(PageState.Running);
                StatusText.Text = "A cleanup is already running.";
            }
            else
            {
                SetState(PageState.Idle);
                StatusText.Text = exception.Message;
            }
        }
        catch (MemorySnapshotUnavailableException exception)
        {
            SetState(PageState.Failed);
            StatusText.Text = exception.Message;
        }
    }

    private void ShowProgress(CleanupProgress progress)
    {
        StatusText.Text = progress.Stage switch
        {
            CleanupStage.Preparing => "Reading memory before the cleanup…",
            CleanupStage.Running when progress.Operation is { } operation =>
                "Working on "
                + MemoryOperationCatalog.GetInfo(operation).DisplayName
                + " ("
                + (progress.Position + 1).ToString(CultureInfo.CurrentCulture)
                + " of "
                + progress.Total.ToString(CultureInfo.CurrentCulture)
                + ")",
            CleanupStage.Finishing => "Reading memory again…",
            _ => StatusText.Text,
        };
    }

    private async Task RefreshAsync()
    {
        if (_state is null)
        {
            return;
        }

        try
        {
            var requestSample = _state.RequestMemorySample;
            var snapshot = _state.LastMemory;

            if (requestSample is null)
            {
                // With no rail there is no sampler, so this page takes the reading itself.
                snapshot = await _state.Snapshots.GetSnapshotAsync();
                _state.PublishMemory(snapshot);
            }
            else
            {
                // The rail's sampler is the one timer in the program while it is on. A
                // refresh asks it for a reading instead of opening a second one, and the
                // reading arrives through MemoryUpdated. Until the first one lands there is
                // nothing to show but the last published reading, if there is one.
                requestSample();
            }

            if (snapshot is not null)
            {
                Show(snapshot);
            }

            var message =
                "Windows uses spare memory for cache and takes it back when it is needed. "
                + "Releasing memory changes a figure; it is not by itself a speed increase.";

            if (_state.LoadWarning is { Length: > 0 } warning)
            {
                message = warning + " " + message;
            }

            if (_state.Coordinator.IsRunning)
            {
                // The reading is shown, but the page stays in the running state: enabling the
                // buttons would only lead to a refusal. The report arrives when the run ends.
                StatusText.Text = "A cleanup is running. The figures update when it finishes.";
                return;
            }

            // A run that finished while another page was on screen has no page left to tell.
            // Its outcome is shown here, over the fresh figures, rather than a page that looks
            // as though nothing has been run since the last time it was opened. Once it has
            // been shown, refreshing goes back to the explanation of what cleaning does.
            if (_state.LastRun is { } lastRun && !ReferenceEquals(_shownReport, lastRun))
            {
                _shownReport = lastRun;
                SetState(lastRun.AllSucceeded ? PageState.Completed : PageState.PartiallyCompleted);
                StatusText.Text = DescribeReport(lastRun);
                return;
            }

            SetState(PageState.Idle);
            StatusText.Text = message;
        }
        catch (MemorySnapshotUnavailableException exception)
        {
            UsedText.Text = "Reading unavailable";
            UsedBar.Value = 0;
            SetState(PageState.Failed);
            StatusText.Text = exception.Message;
        }
    }

    private void ShowSelection()
    {
        if (_state is null)
        {
            return;
        }

        var names = _state.Settings.Operations
            .Select(operation => MemoryOperationCatalog.GetInfo(operation).DisplayName);

        SelectionText.Text = "The Clean button runs: " + string.Join(", ", names) + ".";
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

        AvailableText.Text = "Available: "
            + MemoryDisplay.FormatBytes(snapshot.AvailablePhysicalBytes, culture);

        CommitText.Text = "Committed: "
            + MemoryDisplay.FormatBytes(snapshot.CommitChargeBytes, culture)
            + " of "
            + MemoryDisplay.FormatBytes(snapshot.CommitLimitBytes, culture);

        UpdatedText.Text = "Updated "
            + snapshot.CapturedAt.ToLocalTime().ToString("HH:mm:ss", culture);
    }

    private void SetState(PageState state)
    {
        var running = state == PageState.Running;

        CleanButton.IsEnabled = !running;
        RefreshButton.IsEnabled = !running;
        RunProgress.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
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

        return change + " These operations did not complete: " + string.Join(", ", failures) + ".";
    }
}
