using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using NorlithCleaner.Core.Diagnostics;
using NorlithCleaner.Core.Import;
using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Platform.Diagnostics;
using NorlithCleaner.Platform.Monitoring;
using NorlithCleaner.Services;
using Windows.ApplicationModel.DataTransfer;

namespace NorlithCleaner.Views;

public sealed partial class SettingsPage : Page, ISettlingPage
{
    private ShellState? _state;
    private bool _updating;

    public SettingsPage()
    {
        InitializeComponent();
    }

    /// <summary>
    /// The page's read of the sign-in task, so the self-check can wait for it before it takes
    /// its picture and closes the window.
    /// </summary>
    public Task Settled { get; private set; } = Task.CompletedTask;

    protected override async void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);

        _state = e.Parameter as ShellState;

        if (_state is null)
        {
            return;
        }

        _updating = true;
        ThemeBox.SelectedIndex = IndexOf(_state.Settings.Theme);
        CloseToTraySwitch.IsOn = _state.Settings.CloseToTray;
        LoadRailSection();
        _updating = false;

        // A strip can be refused while this page is open — the taskbar moves, another appbar
        // takes the edge — and the section would otherwise keep describing the old mode.
        _state.RailModeChanged += OnRailModeInForceChanged;

        VersionText.Text = DescribeVersion();
        SettingsPathText.Text = "Settings file: " + _state.SettingsFilePath;

        // Recorded before it is awaited so anything watching the page sees the same work, and
        // awaited here rather than left as a task nobody observes: a failure belongs in the
        // page's caller, which is where an unhandled one has always ended up.
        Settled = RefreshAutoStartAsync();
        await Settled;
    }

    /// <inheritdoc />
    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        if (_state is not null)
        {
            _state.RailModeChanged -= OnRailModeInForceChanged;
        }

        base.OnNavigatedFrom(e);
    }

    /// <summary>Updates the rail section when the rail's mode in force changes.</summary>
    /// <remarks>
    /// Only the switches and the caption depend on the mode in force, so only those are
    /// refreshed: the rest of the section, including anything the user is editing, is left
    /// exactly as it is.
    /// </remarks>
    private void OnRailModeInForceChanged(object? sender, EventArgs e)
    {
        if (_updating)
        {
            return;
        }

        RefreshRailRetreats();
    }

    private static string DescribeVersion() => "Norlith Cleaner " + DiagnosticsEnvironment.AppVersion;

    private async Task RefreshAutoStartAsync()
    {
        var state = _state;

        if (state is null)
        {
            return;
        }

        // The switch is out of reach until the machine has answered. A toggle that ran while
        // this read was still in flight would reconcile against a state the machine has already
        // left, and could put the older answer back over the newer one.
        AutoStartSwitch.IsEnabled = false;

        // The file records what this program was last told; the machine is what is true.
        // Opening the page is when the two can be compared without asking the user to do
        // anything, so the stored value follows the machine. Without this, deleting the task
        // in Task Scheduler leaves the file, and the copied diagnostics, claiming an entry
        // that no longer exists.
        var result = await SignInCapture.CaptureAsync(
            state.AutoStart,
            state.Settings.RunAtLogon,
            runAtLogon => state.UpdateAsync(settings => settings with { RunAtLogon = runAtLogon }));

        if (result.Problem == SignInCaptureProblem.MachineUnreadable)
        {
            // The machine cannot be read, so the switch can only show what the settings file
            // holds. Leaving it where the user put it would show a state the machine never
            // agreed to, which is the disagreement this page exists to prevent.
            _updating = true;
            AutoStartSwitch.IsOn = result.RunAtLogon;
            _updating = false;
            AutoStartStateText.Text = result.Detail ?? "The sign-in task could not be read.";
            return;
        }

        if (result.Machine is not { } machine)
        {
            // The capture always reports one of the three problems, and the unreadable one
            // has already returned. A null machine here is a contract violation, so the
            // switch stays out of reach rather than showing a guess.
            return;
        }

        // The machine decides whether the program starts, so the switch shows the machine even
        // when the file could not be written to match it. Showing the stale file instead would
        // hide an entry that is really there.
        _updating = true;
        AutoStartSwitch.IsOn = machine == AutoStartState.Registered;
        _updating = false;

        AutoStartStateText.Text = DescribeAutoStart(machine);

        if (result.Problem == SignInCaptureProblem.SaveFailed)
        {
            StatusText.Text =
                "The saved sign-in setting could not be brought in line with the machine: "
                + result.Detail;
        }

        AutoStartSwitch.IsEnabled = true;
    }

    private static string DescribeAutoStart(AutoStartState state) => state switch
    {
        AutoStartState.Registered => "Registered for this account.",
        AutoStartState.RegisteredElsewhere =>
            "A sign-in entry exists but would not start this copy of the program the way the "
            + "setting promises. Turn this on to replace it.",
        _ => "Not registered.",
    };

    /// <summary>
    /// Copies a description of the current state, which is what a bug report needs and what
    /// this program is willing to publish about the machine.
    /// </summary>
    private async void OnCopyDiagnosticsClick(object sender, RoutedEventArgs e)
    {
        if (_state is null)
        {
            return;
        }

        CopyDiagnosticsButton.IsEnabled = false;

        try
        {
            string autoStart;

            try
            {
                autoStart = DescribeAutoStart(await _state.AutoStart.GetStateAsync());
            }
            catch (AutoStartRegistrationException)
            {
                // The reason names the task and its file, and this text is copied to the
                // clipboard and pasted into a bug report, which promises no path and no
                // account name. The state line on the page above still says why.
                autoStart = "Could not be read.";
            }

            MemorySnapshot? memory;

            try
            {
                memory = await _state.Snapshots.GetSnapshotAsync();
            }
            catch (MemorySnapshotUnavailableException)
            {
                memory = null;
            }

            var text = DiagnosticsReport.Build(new DiagnosticsInput
            {
                AppVersion = DiagnosticsEnvironment.AppVersion,
                OperatingSystem = DiagnosticsEnvironment.OperatingSystem,
                OperatingSystemVersion = DiagnosticsEnvironment.OperatingSystemVersion,
                Architecture = DiagnosticsEnvironment.Architecture,
                RuntimeVersion = DiagnosticsEnvironment.RuntimeVersion,
                Settings = _state.Settings,
                AutoStartState = autoStart,
                Memory = memory,
                LastRun = _state.LastRun,
                GeneratedAt = DateTimeOffset.Now,
            });

            var package = new DataPackage();
            package.SetText(text);
            Clipboard.SetContent(package);

            StatusText.Text = "The diagnostics were copied to the clipboard.";
        }
        catch (Exception exception) when (exception is System.Runtime.InteropServices.COMException or InvalidOperationException)
        {
            StatusText.Text = "The diagnostics could not be copied: " + exception.Message;
        }
        finally
        {
            CopyDiagnosticsButton.IsEnabled = true;
        }
    }

    private async void OnAutoStartToggled(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        var wanted = AutoStartSwitch.IsOn;

        // The value the file holds now, not the switch's previous position: the two can
        // disagree, and the file is what the restore has to go back to.
        var before = _state.Settings.RunAtLogon;

        AutoStartSwitch.IsEnabled = false;

        try
        {
            // The setting is written first, so the file and the window agree on what was
            // asked for before the machine is touched. If the machine then refuses, the
            // stored value is put back to what the machine reports: a file that says "start
            // at sign-in" over a task that does not exist is the same disagreement in the
            // other direction, and the copied diagnostics read the file.
            await _state.UpdateAsync(settings => settings with { RunAtLogon = wanted });

            var result = await SignInReconciliation.ReconcileAsync(
                _state.AutoStart,
                wanted,
                before);

            var message = result.Problem switch
            {
                SignInProblem.None => result.RunAtLogon
                    ? "Norlith Cleaner will start when you sign in."
                    : "Norlith Cleaner will not start when you sign in.",
                _ => "The sign-in entry could not be changed: " + result.Detail,
            };

            if (result.RunAtLogon != wanted)
            {
                message += await RestoreAutoStartSettingAsync(_state, result.RunAtLogon);
            }

            StatusText.Text = message;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The change could not be saved, so nothing was changed: " + exception.Message;
        }
        finally
        {
            AutoStartSwitch.IsEnabled = true;

            // Whatever happened, the switch shows the machine's state, or the stored setting
            // when the machine cannot be read.
            await RefreshAutoStartAsync();
        }
    }

    /// <summary>
    /// Puts the saved sign-in setting back after the machine refused a change, and says so if
    /// that write fails too.
    /// </summary>
    /// <returns>A sentence to append, or an empty string.</returns>
    private static async Task<string> RestoreAutoStartSettingAsync(ShellState state, bool value)
    {
        try
        {
            await state.UpdateAsync(settings => settings with { RunAtLogon = value });
            return string.Empty;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return " The saved setting could not be put back either: " + exception.Message;
        }
    }

    /// <summary>
    /// Shows what the other program's settings would become here, and applies them only if
    /// the user says so.
    /// </summary>
    private async void OnImportClick(object sender, RoutedEventArgs e)
    {
        if (_state is null)
        {
            return;
        }

        if (!LegacySettingsImport.TryRead(_state.LegacySettings, out var preview) || preview is null)
        {
            StatusText.Text =
                "No settings from Windows Memory Cleaner were found on this PC, so there is nothing to import.";
            return;
        }

        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            Title = "Import from Windows Memory Cleaner",
            Content = BuildPreview(preview),
            PrimaryButtonText = "Import",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        };

        ContentDialogResult answer;

        try
        {
            answer = await dialog.ShowAsync();
        }
        catch (InvalidOperationException)
        {
            // Only one content dialog can be open at a time. A second request is reported
            // instead of ending the process on an exception nobody asked to see.
            StatusText.Text = "Another dialog is open. Close it, then try the import again.";
            return;
        }

        if (answer != ContentDialogResult.Primary)
        {
            StatusText.Text = "Nothing was imported.";
            return;
        }

        await ApplyImportAsync(preview);
    }

    private static StackPanel BuildPreview(LegacyImportPreview preview)
    {
        var panel = new StackPanel { Spacing = 8 };

        panel.Children.Add(new TextBlock
        {
            Text = "The current selection would be replaced with:",
        });

        foreach (var operation in preview.Operations)
        {
            panel.Children.Add(new TextBlock
            {
                Text = "• " + MemoryOperationCatalog.GetInfo(operation).DisplayName,
                TextWrapping = TextWrapping.Wrap,
            });
        }

        panel.Children.Add(new TextBlock
        {
            Text = preview.RunAtLogon
                ? "Windows Memory Cleaner started with Windows, so this program would too."
                : "Windows Memory Cleaner did not start with Windows, so this program will not either.",
            TextWrapping = TextWrapping.Wrap,
        });

        panel.Children.Add(new TextBlock
        {
            Text = "Not carried over, because this program has no equivalent: "
                + string.Join(", ", preview.NotCarriedOver)
                + ". Windows Memory Cleaner itself is left exactly as it is.",
            TextWrapping = TextWrapping.Wrap,
        });

        return panel;
    }

    private async Task ApplyImportAsync(LegacyImportPreview preview)
    {
        if (_state is null)
        {
            return;
        }

        // What the file holds now, used if the machine cannot be read at all: the import must
        // not store a sign-in claim that nothing could be checked against.
        var before = _state.Settings.RunAtLogon;

        try
        {
            // The same order as the toggle above: the file is written first, so what is
            // stored, and what the copied diagnostics read, is the selection being imported.
            // The machine is changed after, and put back if it refuses.
            await _state.UpdateAsync(settings => settings with
            {
                Operations = preview.Operations,
                RunAtLogon = preview.RunAtLogon,
            });
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The selection could not be saved, so nothing was imported: " + exception.Message;
            await RefreshAutoStartAsync();
            return;
        }

        // The machine is reconciled with the imported value rather than compared with the
        // saved one. They can disagree without the saved value changing: the task can be
        // deleted in Task Scheduler or left pointing at an older copy, or a settings file
        // can be restored from a backup. The preview says what will happen at sign-in, so
        // the machine has to match it afterwards, not just the file.
        var result = await SignInReconciliation.ReconcileAsync(
            _state.AutoStart,
            preview.RunAtLogon,
            before);

        var message = result.Problem switch
        {
            SignInProblem.None => "The selection was imported.",
            SignInProblem.MachineUnreadable =>
                "The operations were imported, but the sign-in state could not be read, so the "
                + "sign-in setting was left as it was: " + result.Detail,
            SignInProblem.ChangeRefused =>
                "The operations were imported, but the sign-in entry could not be changed: "
                + result.Detail,
            _ =>
                "The operations were imported, but the sign-in entry could not be changed and "
                + "the result could not be read, so the sign-in setting was left as it was: "
                + result.Detail,
        };

        // The operations are already stored and are worth keeping; only the sign-in setting
        // goes back, so the file never claims an entry that does not exist. The value comes
        // from the reconciliation, which reads the machine again after a refusal instead of
        // trusting what it said before the attempt.
        if (result.RunAtLogon != preview.RunAtLogon)
        {
            message += await RestoreAutoStartSettingAsync(_state, result.RunAtLogon);
        }

        StatusText.Text = message;

        await RefreshAutoStartAsync();
    }

    private async void OnCloseToTrayToggled(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        try
        {
            await _state.UpdateAsync(settings => settings with
            {
                CloseToTray = CloseToTraySwitch.IsOn,
            });
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The change could not be saved: " + exception.Message;

            // The switch must show what is stored, not what was asked for.
            _updating = true;
            CloseToTraySwitch.IsOn = _state.Settings.CloseToTray;
            _updating = false;
        }
    }

    private async void OnThemeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        var theme = ThemeBox.SelectedIndex switch
        {
            1 => AppTheme.Light,
            2 => AppTheme.Dark,
            _ => AppTheme.System,
        };

        try
        {
            await _state.UpdateAsync(settings => settings with { Theme = theme });
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The theme could not be saved: " + exception.Message;

            // The box must show what is stored, not what was asked for.
            _updating = true;
            ThemeBox.SelectedIndex = IndexOf(_state.Settings.Theme);
            _updating = false;
        }
    }

    /// <summary>The position of a theme in the box, which reads system, light, dark.</summary>
    private static int IndexOf(AppTheme theme) => theme switch
    {
        AppTheme.Light => 1,
        AppTheme.Dark => 2,
        _ => 0,
    };

    /// <summary>Fills the rail section from the settings in force.</summary>
    private void LoadRailSection()
    {
        if (_state is null)
        {
            return;
        }

        var rail = _state.Settings.Rail.Sanitized();

        // With the rail off nothing is reserved, so there is no docked mode to report.
        var mode = rail.Enabled
            ? _state.RailModeInForce?.Invoke() ?? rail.Mode
            : RailMode.Overlay;

        RailSwitch.IsOn = rail.Enabled;

        RailEdgeBox.SelectedIndex = rail.Edge switch
        {
            RailEdge.Left => 0,
            RailEdge.Top => 1,
            _ => 2,
        };

        // The box holds the setting, so it shows what is stored and stays usable: a rail that
        // is floating because Windows refused the strip must still be able to clear the
        // request. The switches and the caption below report the mode in force.
        RailModeBox.SelectedIndex = rail.Mode == RailMode.Dock ? 1 : 0;

        RailFullEdgeSwitch.IsOn = rail.FullEdge;
        RailFullEdgeSwitch.IsEnabled = rail.Edge != RailEdge.Top;
        RailAutoHideSwitch.IsOn = rail.AutoHide;
        RailFullscreenSwitch.IsOn = rail.HideInFullscreen;

        ShowRailRetreats(rail.Enabled, rail.Mode, mode);
        RailOpacityBox.SelectedIndex = OpacityIndex(rail.OpacityPercent);
        RailExcludedBox.Text = string.Join(Environment.NewLine, rail.ExcludedApps);

        RailDisplayBox.Items.Clear();

        var displays = RailDisplays.Read();

        for (var index = 0; index < displays.Count; index++)
        {
            RailDisplayBox.Items.Add(new ComboBoxItem
            {
                Content = "Display " + (index + 1) + (index == 0 ? " (primary)" : string.Empty),
                Tag = displays[index].DeviceName,
            });
        }

        RailDisplayBox.SelectedIndex = displays.Count == 0
            ? -1
            : RailDisplaySelection.SelectIndex(displays, rail.DisplayDeviceName);
    }

    /// <summary>
    /// Reports the mode in force against the stored request.
    /// </summary>
    /// <param name="enabled">Whether the rail is running.</param>
    /// <param name="stored">The mode the settings ask for.</param>
    /// <param name="effective">The mode the running rail is in.</param>
    private void ShowRailRetreats(bool enabled, RailMode stored, RailMode effective)
    {
        var retreats = !enabled || effective == RailMode.Overlay;

        RailAutoHideSwitch.IsEnabled = retreats;
        RailFullscreenSwitch.IsEnabled = retreats;
        RailFullscreenCaption.Visibility = retreats
            ? Visibility.Collapsed
            : Visibility.Visible;

        // Saying only "where Windows will not reserve it, the rail floats" would leave the
        // mode box holding a request the rail is not honouring, with nothing to explain it.
        RailModeCaption.Text = enabled && stored == RailMode.Dock && effective == RailMode.Overlay
            ? "Windows would not reserve a strip here, so the rail is floating and the two retreat switches apply. Choose Float above other windows to clear the request."
            : "A reserved strip keeps other windows clear of the rail. Where Windows will not reserve it, the rail floats instead.";
    }

    /// <summary>Reads the mode in force again after a rail setting has been saved.</summary>
    private void RefreshRailRetreats()
    {
        if (_state is null)
        {
            return;
        }

        var rail = _state.Settings.Rail.Sanitized();

        ShowRailRetreats(
            rail.Enabled,
            rail.Mode,
            rail.Enabled ? _state.RailModeInForce?.Invoke() ?? rail.Mode : RailMode.Overlay);
    }

    private static int OpacityIndex(int percent) => percent switch
    {
        >= 95 => 0,
        >= 85 => 1,
        >= 75 => 2,
        >= 65 => 3,
        _ => 4,
    };

    private static int OpacityValue(int index) => index switch
    {
        1 => 90,
        2 => 80,
        3 => 70,
        4 => 60,
        _ => 100,
    };

    /// <summary>
    /// Applies one rail change and reports a save that failed.
    /// </summary>
    /// <param name="change">The change, applied to the rail settings in force.</param>
    /// <returns>True when the change was stored.</returns>
    private async Task<bool> ChangeRailAsync(Func<RailSettings, RailSettings> change)
    {
        if (_state is null)
        {
            return false;
        }

        try
        {
            await _state.UpdateAsync(
                settings => settings with { Rail = change(settings.Rail).Sanitized() });

            // The rail may have been rebuilt by this save and lost its strip, so the switches
            // and the caption are read again rather than left as they were before the change.
            RefreshRailRetreats();
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The rail setting could not be saved: " + exception.Message;

            // The controls must show what is stored, not what was asked for.
            _updating = true;
            LoadRailSection();
            _updating = false;
            return false;
        }
    }

    private async void OnRailToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var wanted = RailSwitch.IsOn;

        if (await ChangeRailAsync(rail => rail with { Enabled = wanted }))
        {
            StatusText.Text = wanted
                ? "The rail is on. It appears at the chosen edge with its own close and settings controls."
                : "The rail is off.";
        }
    }

    private async void OnRailEdgeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var edge = RailEdgeBox.SelectedIndex switch
        {
            0 => RailEdge.Left,
            1 => RailEdge.Top,
            _ => RailEdge.Right,
        };

        if (await ChangeRailAsync(rail => rail with { Edge = edge }))
        {
            // A top rail spans the screen already, so there is no side edge left to fill.
            RailFullEdgeSwitch.IsEnabled = edge != RailEdge.Top;
        }
    }

    private async void OnRailDisplayChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating || RailDisplayBox.SelectedItem is not ComboBoxItem item)
        {
            return;
        }

        var name = item.Tag as string;

        // The primary display is stored as no choice at all, so unplugging the display the
        // rail was on puts it back on the primary one rather than nowhere.
        var stored = RailDisplayBox.SelectedIndex == 0 ? null : name;

        await ChangeRailAsync(rail => rail with { DisplayDeviceName = stored });
    }

    private async void OnRailModeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var mode = RailModeBox.SelectedIndex == 1 ? RailMode.Dock : RailMode.Overlay;

        if (await ChangeRailAsync(rail => rail with { Mode = mode }))
        {
            // The stored switches keep their values; only their use depends on the mode.
            // Reloading the section shows what is actually stored instead of the request.
            _updating = true;
            LoadRailSection();
            _updating = false;
        }
    }

    private async void OnRailFullEdgeToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        await ChangeRailAsync(rail => rail with { FullEdge = RailFullEdgeSwitch.IsOn });
    }

    private async void OnRailAutoHideToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        await ChangeRailAsync(rail => rail with { AutoHide = RailAutoHideSwitch.IsOn });
    }

    private async void OnRailFullscreenToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        await ChangeRailAsync(rail => rail with { HideInFullscreen = RailFullscreenSwitch.IsOn });
    }

    private async void OnRailOpacityChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var opacity = OpacityValue(RailOpacityBox.SelectedIndex);

        await ChangeRailAsync(rail => rail with { OpacityPercent = opacity });
    }

    private async void OnRailExcludedClick(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var names = RailExcludedBox.Text
            .Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .ToList();

        if (await ChangeRailAsync(rail => rail with { ExcludedApps = names }))
        {
            StatusText.Text = names.Count == 0
                ? "No programs keep the rail out of the way."
                : names.Count + " program(s) keep the rail out of the way.";
        }
    }
}
