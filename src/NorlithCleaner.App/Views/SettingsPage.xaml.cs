using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;
using Microsoft.UI.Xaml.Shapes;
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
using Windows.Foundation;

namespace NorlithCleaner.Views;

public sealed partial class SettingsPage : Page, ISettlingPage
{
    /// <summary>How long a slider may stay untouched before the value is saved.</summary>
    /// <remarks>
    /// A slider reports a value for every pixel of a drag. Writing each one would fill the
    /// settings file with intermediate positions and rebuild the rail for every one of them,
    /// so a value is written once the edit has stopped moving.
    /// </remarks>
    private const int SliderCommitDelayMs = 250;

    private ShellState? _state;
    private bool _updating;
    private bool _syncingCategory;
    private double _categoryBarNeeded;
    private Flyout? _openRailPicker;

    /// <summary>The rail sliders whose values are waiting to be written.</summary>
    private readonly HashSet<Slider> _railDirty = new();

    /// <summary>The order controls the scope switch turns off when they do not apply.</summary>
    private readonly List<Control> _railOrderControls = new();

    private readonly DispatcherTimer _railCommitTimer = new()
    {
        Interval = TimeSpan.FromMilliseconds(SliderCommitDelayMs),
    };

    /// <summary>The categories the page is split into.</summary>
    private enum SettingsCategory
    {
        General,
        Rail,
        Diagnostics,
        About,
    }

    public SettingsPage()
    {
        InitializeComponent();

        _railCommitTimer.Tick += OnRailCommitTick;

        // A slider keeps its value inside its range, so applying the range moves the value and
        // raises ValueChanged. In markup that happens while the page is still being built: a
        // handler attached above reads controls that do not exist yet and the page fails to
        // open. Both are therefore applied here, after every control is on the page.
        SetRange(RailPositionSlider, 0, 100);
        SetRange(RailHandleWidthSlider, 10, 24);
        SetRange(RailHandleHeightSlider, 28, 56);
        SetRange(RailRevealSlider, 0.5, 10);
        SetRange(RailAutoHideDelaySlider, 0, 10);
        SetRange(RailCardGraceSlider, 0.2, 2);
        UpdateRailSliderLabels();

        // The selector bar is the shape this page wants, and it only stops fitting when the
        // window is narrow or the text is enlarged. The picker is the same selection in a
        // form that always fits; neither one is a second copy of the page.
        SizeChanged += OnPageSizeChanged;

        // The colour samples are judged against the theme that is in force, so a theme change
        // while the page is open redraws them. The repaint is queued rather than run from the
        // theme pass itself, which is the same rule the rail follows: building content while
        // layout is running is a layout cycle. This writes nothing.
        ActualThemeChanged += (_, _) =>
            _ = DispatcherQueue.TryEnqueue(RepaintAppearanceForTheme);

        ShowCategory(SettingsCategory.General);
    }

    /// <summary>Redraws the colour swatches and samples on the theme now in force.</summary>
    /// <remarks>
    /// A picker that is open keeps its draft: only the page's preview goes back to the saved
    /// colours until the pointer moves in the picker again. Nothing is written.
    /// </remarks>
    private void RepaintAppearanceForTheme()
    {
        if (_updating || _state is null)
        {
            return;
        }

        if (_openRailPicker is not null)
        {
            // The open picker is anchored to a swatch button. Rebuilding the swatch rows
            // would detach that button under the open flyout, so while it is open only the
            // preview is redrawn in the new theme; the full refresh waits for it to close.
            var rail = _state.Settings.Rail.Sanitized();

            RebuildRailPreview(
                (rail.Appearance ?? RailAppearanceSettings.Default).Sanitized(),
                rail.Edge != RailEdge.Top,
                RailPalette.HighContrastInForce());
            return;
        }

        RefreshRailAppearance(_state.Settings.Rail.Sanitized());
    }

    /// <summary>Gives one rail slider its range and then starts listening to it.</summary>
    /// <param name="slider">The slider to set up.</param>
    /// <param name="minimum">Its lowest value, saved as the setting.</param>
    /// <param name="maximum">Its highest value.</param>
    /// <remarks>
    /// The highest bound is applied first so the range is valid at every step, including the
    /// moment between the two writes.
    /// </remarks>
    private void SetRange(Slider slider, double minimum, double maximum)
    {
        slider.Maximum = maximum;
        slider.Minimum = minimum;
        slider.ValueChanged += OnRailSliderChanged;
        slider.PointerCaptureLost += OnRailSliderCommitted;
    }

    /// <summary>
    /// The page's read of the sign-in task, so the self-check can wait for it before it takes
    /// its picture and closes the window.
    /// </summary>
    public Task Settled { get; private set; } = Task.CompletedTask;

    /// <summary>Brings the rail's category forward.</summary>
    /// <remarks>
    /// This is how the rail's own Settings command lands: someone who asked for the rail's
    /// controls from the rail is not looking for the theme and the sign-in task.
    /// </remarks>
    public void ShowRailCategory() => ShowCategory(SettingsCategory.Rail);

    /// <summary>Brings the General category forward, for the self-check's rail command test.</summary>
    /// <remarks>
    /// The rail's own Settings command has to land on the Rail category. Switching to General
    /// first lets the check see that command change the category, and it writes nothing.
    /// </remarks>
    public void ShowGeneralForCheck() => ShowCategory(SettingsCategory.General);

    /// <summary>Brings the appearance section into view for the self-check's picture.</summary>
    /// <remarks>
    /// The appearance controls are below the activation ones, so the page as it opens shows
    /// the top of the category and not the colour controls. This scrolls to them and does not
    /// touch a setting, which is what keeps the picture free of a write.
    /// </remarks>
    public void ShowAppearanceForCheck()
    {
        ShowCategory(SettingsCategory.Rail);
        RailAppearancePanel.StartBringIntoView();
    }

    /// <summary>Whether the rail's category is the one on screen.</summary>
    public bool ShowsRailCategory => RailPanel.Visibility == Visibility.Visible;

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

        // An edit that has not been written is dropped rather than saved by leaving the page:
        // a value nobody confirmed is not a setting. A write that has already started is not
        // cancelled, because it is no longer the page's to abandon.
        _railCommitTimer.Stop();
        _railDirty.Clear();

        base.OnNavigatedFrom(e);
    }

    /// <summary>Updates the rail section when the rail's mode in force changes.</summary>
    /// <remarks>
    /// Only the switches and the captions depend on the mode in force, so only those are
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

    private void OnRailCommitTick(object? sender, object e)
    {
        _railCommitTimer.Stop();
        _ = CommitRailSlidersAsync();
    }

    /// <summary>Swaps the symbol bar for a picker when the bar no longer fits.</summary>
    private void OnPageSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (_categoryBarNeeded <= 0 && CategoryBar.Visibility == Visibility.Visible)
        {
            // Measured once, while the bar is really on screen: a hidden bar measures as
            // nothing, and asking every resize would put a layout pass in the middle of one.
            CategoryBar.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            _categoryBarNeeded = CategoryBar.DesiredSize.Width;
        }

        var available = e.NewSize.Width - 48;

        if (available <= 0 || _categoryBarNeeded <= 0)
        {
            return;
        }

        var narrow = available < 420 || _categoryBarNeeded > available;

        CategoryBar.Visibility = narrow ? Visibility.Collapsed : Visibility.Visible;
        CategoryBox.Visibility = narrow ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnCategoryChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        if (_syncingCategory)
        {
            return;
        }

        ShowCategory(sender.SelectedItem switch
        {
            _ when ReferenceEquals(sender.SelectedItem, RailCategory) => SettingsCategory.Rail,
            _ when ReferenceEquals(sender.SelectedItem, DiagnosticsCategory) => SettingsCategory.Diagnostics,
            _ when ReferenceEquals(sender.SelectedItem, AboutCategory) => SettingsCategory.About,
            _ => SettingsCategory.General,
        });
    }

    private void OnCategoryBoxChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingCategory)
        {
            return;
        }

        ShowCategory(CategoryBox.SelectedIndex switch
        {
            1 => SettingsCategory.Rail,
            2 => SettingsCategory.Diagnostics,
            3 => SettingsCategory.About,
            _ => SettingsCategory.General,
        });
    }

    /// <summary>Shows one category and hides the rest, without writing anything.</summary>
    /// <param name="category">The category to show.</param>
    private void ShowCategory(SettingsCategory category)
    {
        _syncingCategory = true;

        GeneralPanel.Visibility = category == SettingsCategory.General
            ? Visibility.Visible
            : Visibility.Collapsed;
        RailPanel.Visibility = category == SettingsCategory.Rail
            ? Visibility.Visible
            : Visibility.Collapsed;
        DiagnosticsPanel.Visibility = category == SettingsCategory.Diagnostics
            ? Visibility.Visible
            : Visibility.Collapsed;
        AboutPanel.Visibility = category == SettingsCategory.About
            ? Visibility.Visible
            : Visibility.Collapsed;

        CategoryBar.SelectedItem = category switch
        {
            SettingsCategory.Rail => RailCategory,
            SettingsCategory.Diagnostics => DiagnosticsCategory,
            SettingsCategory.About => AboutCategory,
            _ => GeneralCategory,
        };

        CategoryBox.SelectedIndex = (int)category;

        // A category is read from its first line; keeping the old offset would open it half
        // way down as if it continued the one before it.
        if (CategoryScroll.IsLoaded)
        {
            CategoryScroll.ChangeView(null, 0, null, disableAnimation: true);
        }

        _syncingCategory = false;
    }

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
        var compact = rail.Compact;

        // With the rail off nothing is reserved, so there is no docked mode to report.
        var mode = rail.Enabled
            ? _state.RailModeInForce?.Invoke() ?? rail.Mode
            : RailMode.Overlay;

        RailSwitch.IsOn = rail.Enabled;

        LoadRailEdge(rail.Edge);

        // The box holds the setting, so it shows what is stored and stays usable: a rail that
        // is floating because Windows refused the strip must still be able to clear the
        // request. The switches and the caption below report the mode in force.
        RailModeBox.SelectedIndex = rail.Mode == RailMode.Dock ? 1 : 0;

        RailFullEdgeSwitch.IsOn = rail.FullEdge;
        RailAutoHideSwitch.IsOn = rail.AutoHide;
        RailFullscreenSwitch.IsOn = rail.HideInFullscreen;
        RailShowHideSwitch.IsOn = compact.ShowHideButton;

        RailPositionSlider.Value = compact.PositionPercent;
        RailDensityBox.SelectedIndex = compact.Density switch
        {
            RailDensity.Comfortable => 1,
            RailDensity.Large => 2,
            _ => 0,
        };
        RailVisibleCountBox.SelectedIndex = compact.VisibleItemCount
            - RailCompactSettings.MinimumVisibleItemCount;
        RailHandleWidthSlider.Value = compact.HandleWidthDips;
        RailHandleHeightSlider.Value = compact.HandleHeightDips;
        RailRevealSlider.Value = compact.RevealDelayMs / 1000.0;
        RailAutoHideDelaySlider.Value = compact.AutoHideDelayMs / 1000.0;
        RailCardGraceSlider.Value = compact.CardCloseDelayMs / 1000.0;

        RebuildRailOrder(compact);
        RailOrderHint.Text = string.Empty;
        UpdateRailSliderLabels();

        ShowRailRetreats(rail.Enabled, rail.Mode, mode);
        ShowRailScope(rail, mode);
        RailExcludedBox.Text = string.Join(Environment.NewLine, rail.ExcludedApps);

        // Colours are read after the scope, because the appearance controls are side-only and
        // their own caption says so when a saved top rail is in force.
        RefreshRailAppearance(rail);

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
    /// Fills the edge box, keeping a saved top rail as the value it currently is.
    /// </summary>
    /// <remarks>
    /// A strip at the top edge still renders the way it always did, and this version offers
    /// no way to choose it again. It therefore appears as the current value while it is
    /// saved, and the two side edges appear beside it so choosing one is a single step.
    /// </remarks>
    private void LoadRailEdge(RailEdge edge)
    {
        RailEdgeBox.Items.Clear();

        if (edge == RailEdge.Top)
        {
            RailEdgeBox.Items.Add(new ComboBoxItem
            {
                Content = "Top (saved from an earlier version)",
            });
        }

        RailEdgeBox.Items.Add(new ComboBoxItem { Content = "Left" });
        RailEdgeBox.Items.Add(new ComboBoxItem { Content = "Right" });

        var leftIndex = edge == RailEdge.Top ? 1 : 0;

        RailEdgeBox.SelectedIndex = edge switch
        {
            RailEdge.Top => 0,
            RailEdge.Left => leftIndex,
            _ => leftIndex + 1,
        };
    }

    /// <summary>Shows which controls this version can honour and which it keeps for later.</summary>
    /// <param name="rail">The settings in force.</param>
    /// <param name="mode">The mode the running rail is in.</param>
    private void ShowRailScope(RailSettings rail, RailMode mode)
    {
        var side = rail.Edge != RailEdge.Top;

        // A reserved strip has no handle to reach and hides nothing, so its activation
        // settings are kept but cannot be used until the rail floats again.
        var reserved = rail.Enabled && mode == RailMode.Dock;

        // A panel has no enabled state of its own, so each control inside it is turned off
        // and the panel is dimmed: the reason is beside them, and a control that cannot act
        // must not look as though it can.
        RailStripPanel.Opacity = side ? 1 : 0.55;
        RailStripPanel.IsHitTestVisible = side;
        RailActivationPanel.Opacity = side ? 1 : 0.55;
        RailActivationPanel.IsHitTestVisible = side;

        RailPositionSlider.IsEnabled = side;
        RailDensityBox.IsEnabled = side;
        RailVisibleCountBox.IsEnabled = side;

        foreach (var control in _railOrderControls)
        {
            control.IsEnabled = side;
        }

        RailStripCaption.Visibility = side ? Visibility.Collapsed : Visibility.Visible;
        RailStripCaption.Text = side
            ? string.Empty
            : "A saved top rail keeps its older shape, so these controls do not apply to it. Choose a side edge to use them.";

        RailFullEdgeSwitch.IsEnabled = side;

        RailActivationCaption.Visibility = side && reserved ? Visibility.Visible : Visibility.Collapsed;
        RailActivationCaption.Text = "A reserved strip keeps its place, so the handle, the reveal wait, auto-hide and the hide button do not apply while it is reserved. Their saved values return when the rail floats.";

        RailShowHideSwitch.IsEnabled = !reserved;
        RailHandleWidthSlider.IsEnabled = !reserved;
        RailHandleHeightSlider.IsEnabled = !reserved;
        RailRevealSlider.IsEnabled = !reserved;
        RailAutoHideSwitch.IsEnabled = !reserved;
        RailAutoHideDelaySlider.IsEnabled = !reserved && rail.AutoHide;

        var canOpen = rail.Enabled && side;

        OpenRailControlsButton.IsEnabled = canOpen;
        RailControlsCaption.Text = !rail.Enabled
            ? "The rail is off, so it has no controls to open."
            : side
                ? "Opens the rail's own controls with the keyboard, without a pointer and without changing any setting. Escape closes them."
                : "The rail's own controls belong to a side rail. Choose a side edge to reach them from here.";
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

        RailFullscreenSwitch.IsEnabled = retreats;
        RailFullscreenCaption.Visibility = retreats
            ? Visibility.Collapsed
            : Visibility.Visible;

        // Saying only "where Windows will not reserve it, the rail floats" would leave the
        // mode box holding a request the rail is not honouring, with nothing to explain it.
        RailModeCaption.Text = enabled && stored == RailMode.Dock && effective == RailMode.Overlay
            ? "Windows would not reserve a strip here, so the rail is floating and the retreat switches apply. Choose Float above other windows to clear the request."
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
        var mode = rail.Enabled ? _state.RailModeInForce?.Invoke() ?? rail.Mode : RailMode.Overlay;

        ShowRailRetreats(rail.Enabled, rail.Mode, mode);
        ShowRailScope(rail, mode);
    }

    /// <summary>Writes the new position of the values shown under the sliders.</summary>
    private void UpdateRailSliderLabels()
    {
        var position = (int)Math.Round(RailPositionSlider.Value, MidpointRounding.AwayFromZero);

        RailPositionValue.Text = position == 50
            ? "50% (the middle of the edge)"
            : position.ToString(CultureInfo.CurrentCulture) + "% from the top";

        RailHandleWidthValue.Text = Dips(RailHandleWidthSlider.Value);
        RailHandleHeightValue.Text = Dips(RailHandleHeightSlider.Value);

        // Drawn at twice its saved size so a 14 by 36 DIP handle is visible without being
        // mistaken for the strip it belongs to.
        RailHandleSample.Width = RailHandleWidthSlider.Value * 2;
        RailHandleSample.Height = RailHandleHeightSlider.Value * 2;

        RailRevealValue.Text = Seconds(RailRevealSlider.Value);
        RailAutoHideDelayValue.Text = RailAutoHideDelaySlider.Value <= 0
            ? "0.0 s (hides as soon as the pointer leaves)"
            : Seconds(RailAutoHideDelaySlider.Value);
        RailCardGraceValue.Text = Seconds(RailCardGraceSlider.Value);
    }

    private static string Dips(double value) =>
        ((int)Math.Round(value, MidpointRounding.AwayFromZero)).ToString(CultureInfo.CurrentCulture)
        + " DIP";

    private static string Seconds(double value) =>
        value.ToString("0.00", CultureInfo.CurrentCulture) + " s";

    /// <summary>
    /// Rebuilds the ordered list of readings with its on/off checkboxes and move buttons.
    /// </summary>
    /// <param name="compact">The compact settings in force.</param>
    private void RebuildRailOrder(RailCompactSettings compact)
    {
        RailOrderPanel.Children.Clear();
        _railOrderControls.Clear();

        for (var index = 0; index < compact.Order.Count; index++)
        {
            var item = compact.Order[index];

            var row = new Grid
            {
                ColumnSpacing = 8,
                Tag = item,
            };

            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var toggle = new CheckBox
            {
                Content = RailItemText.Name(item),
                IsChecked = compact.EnabledItems.Contains(item),
                Tag = item,
                MinWidth = 0,
            };

            AutomationProperties.SetName(toggle, RailItemText.Name(item) + " reading is shown");
            toggle.Checked += OnRailItemToggled;
            toggle.Unchecked += OnRailItemToggled;
            Grid.SetColumn(toggle, 0);
            row.Children.Add(toggle);
            _railOrderControls.Add(toggle);

            var up = new Button
            {
                Content = "↑",
                Name = "MoveUp",
                Tag = item,
                IsEnabled = index > 0,
            };

            AutomationProperties.SetName(up, "Move " + RailItemText.Name(item) + " up");
            ToolTipService.SetToolTip(up, "Move " + RailItemText.Name(item) + " up");
            up.Click += async (_, _) => await MoveRailItemAsync(item, -1);
            Grid.SetColumn(up, 1);
            row.Children.Add(up);
            _railOrderControls.Add(up);

            var down = new Button
            {
                Content = "↓",
                Name = "MoveDown",
                Tag = item,
                IsEnabled = index < compact.Order.Count - 1,
            };

            AutomationProperties.SetName(down, "Move " + RailItemText.Name(item) + " down");
            ToolTipService.SetToolTip(down, "Move " + RailItemText.Name(item) + " down");
            down.Click += async (_, _) => await MoveRailItemAsync(item, 1);
            Grid.SetColumn(down, 2);
            row.Children.Add(down);
            _railOrderControls.Add(down);

            RailOrderPanel.Children.Add(row);
        }
    }

    /// <summary>Turns one reading on or off, refusing to leave nothing to show.</summary>
    private async void OnRailItemToggled(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null || sender is not CheckBox box || box.Tag is not RailItem item)
        {
            return;
        }

        var on = box.IsChecked == true;

        // A strip whose only reading is a battery has nothing to say on a machine without one,
        // so the last reading a desktop can show stays on and the list says why. The rule
        // itself lives with the settings; this only says it in words.
        if (!on && _state.Settings.Rail.Compact.Sanitized().WithoutItem(item).EnabledItems.Contains(item))
        {
            _updating = true;
            box.IsChecked = true;
            _updating = false;
            RailOrderHint.Text =
                "One of Processor, Graphics, Memory or Disk has to stay on: a strip of only "
                + "a battery has nothing to show on a machine without one.";
            return;
        }

        RailOrderHint.Text = string.Empty;

        await ChangeRailAsync(rail =>
        {
            var current = rail.Compact.Sanitized();

            return rail with
            {
                Compact = on ? current.WithItem(item) : current.WithoutItem(item),
            };
        });
    }

    /// <summary>Moves one reading up or down the saved order.</summary>
    /// <param name="item">The reading to move.</param>
    /// <param name="delta">Negative to move up, positive to move down.</param>
    private async Task MoveRailItemAsync(RailItem item, int delta)
    {
        if (_updating || _state is null)
        {
            return;
        }

        var moved = await ChangeRailAsync(rail =>
            rail with { Compact = rail.Compact.Sanitized().Moved(item, delta) });

        if (!moved)
        {
            return;
        }

        // The rows are rebuilt in their saved order, so the buttons are new and the keyboard
        // has to be put back on the one that did the moving.
        RebuildRailOrder(_state.Settings.Rail.Compact.Sanitized());
        RefreshRailRetreats();
        FocusRailMoveButton(item, delta);
    }

    /// <summary>Puts the keyboard back on the button that moved a reading.</summary>
    /// <remarks>
    /// The rows are rebuilt so their order matches the saved one, which leaves the focused
    /// button behind. Someone reordering with the keyboard would otherwise be moved back to
    /// the top of the page after every step.
    /// </remarks>
    private void FocusRailMoveButton(RailItem item, int delta)
    {
        var wanted = delta < 0 ? "MoveUp" : "MoveDown";

        foreach (var row in RailOrderPanel.Children.OfType<Grid>())
        {
            if (row.Tag is not RailItem rowItem || rowItem != item)
            {
                continue;
            }

            foreach (var button in row.Children.OfType<Button>())
            {
                if (string.Equals(button.Name, wanted, StringComparison.Ordinal))
                {
                    button.Focus(FocusState.Programmatic);
                    return;
                }
            }
        }
    }

    /// <summary>Previews a slider's value and schedules the write it will make.</summary>
    private void OnRailSliderChanged(object sender, RangeBaseValueChangedEventArgs e)
    {
        UpdateRailSliderLabels();

        if (_updating || _state is null || sender is not Slider slider)
        {
            return;
        }

        // Every slider that was edited is remembered until one write stores them together.
        // Keeping only the last one would drop an edit made a moment before, because the
        // controls mean the same setting between them.
        _railDirty.Add(slider);
        _railCommitTimer.Stop();
        _railCommitTimer.Start();
    }

    /// <summary>Writes the sliders a pointer has just released.</summary>
    private void OnRailSliderCommitted(object sender, PointerRoutedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        _railCommitTimer.Stop();
        _ = CommitRailSlidersAsync();
    }

    /// <summary>Writes the slider values that were edited since the last write.</summary>
    /// <remarks>
    /// Only the edited sliders are written. Writing all of them would round a value loaded from
    /// the file — a reveal wait of 3.7 seconds is shown on a slider that steps by half a
    /// second — and store that rounded figure as if the user had asked for it.
    /// </remarks>
    private async Task CommitRailSlidersAsync()
    {
        if (_updating || _state is null || _railDirty.Count == 0)
        {
            return;
        }

        var edited = _railDirty.ToList();
        _railDirty.Clear();

        await ChangeRailAsync(rail => rail with
        {
            Compact = ApplySliderValues(rail.Compact, edited),
        });
    }

    /// <summary>Applies the values of the given sliders to the compact settings.</summary>
    /// <param name="compact">The settings in force.</param>
    /// <param name="sliders">The sliders whose values are to be stored.</param>
    /// <returns>The settings with those values, and every other value untouched.</returns>
    private static RailCompactSettings ApplySliderValues(
        RailCompactSettings compact,
        IEnumerable<Slider> sliders)
    {
        foreach (var slider in sliders)
        {
            var value = slider.Value;

            compact = slider.Name switch
            {
                nameof(RailPositionSlider) => compact with
                {
                    PositionPercent = (int)Math.Round(value, MidpointRounding.AwayFromZero),
                },
                nameof(RailHandleWidthSlider) => compact with
                {
                    HandleWidthDips = (int)Math.Round(value, MidpointRounding.AwayFromZero),
                },
                nameof(RailHandleHeightSlider) => compact with
                {
                    HandleHeightDips = (int)Math.Round(value, MidpointRounding.AwayFromZero),
                },
                nameof(RailRevealSlider) => compact with
                {
                    RevealDelayMs = (int)Math.Round(value * 1000, MidpointRounding.AwayFromZero),
                },
                nameof(RailAutoHideDelaySlider) => compact with
                {
                    AutoHideDelayMs = (int)Math.Round(value * 1000, MidpointRounding.AwayFromZero),
                },
                nameof(RailCardGraceSlider) => compact with
                {
                    CardCloseDelayMs = (int)Math.Round(value * 1000, MidpointRounding.AwayFromZero),
                },
                _ => compact,
            };
        }

        return compact;
    }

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
        if (_updating || _state is null)
        {
            return;
        }

        var storedTop = _state.Settings.Rail.Sanitized().Edge == RailEdge.Top;

        // The saved top rail is shown as the value it is. Choosing it again is not a change.
        if (storedTop && RailEdgeBox.SelectedIndex == 0)
        {
            return;
        }

        var leftIndex = storedTop ? 1 : 0;
        var edge = RailEdgeBox.SelectedIndex == leftIndex ? RailEdge.Left : RailEdge.Right;

        if (await ChangeRailAsync(rail => rail with { Edge = edge }))
        {
            // A top rail spans the screen already, so there is no side edge left to fill.
            _updating = true;
            LoadRailSection();
            _updating = false;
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

    private async void OnRailDensityChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var density = RailDensityBox.SelectedIndex switch
        {
            1 => RailDensity.Comfortable,
            2 => RailDensity.Large,
            _ => RailDensity.Compact,
        };

        await ChangeRailAsync(rail => rail with
        {
            Compact = rail.Compact with { Density = density },
        });
    }

    private async void OnRailVisibleCountChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        var count = RailVisibleCountBox.SelectedIndex + RailCompactSettings.MinimumVisibleItemCount;

        await ChangeRailAsync(rail => rail with
        {
            Compact = rail.Compact with { VisibleItemCount = count },
        });
    }

    private async void OnRailAutoHideToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        if (await ChangeRailAsync(rail => rail with { AutoHide = RailAutoHideSwitch.IsOn }))
        {
            RailAutoHideDelaySlider.IsEnabled = RailAutoHideSwitch.IsOn;
        }
    }

    private async void OnRailFullscreenToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        await ChangeRailAsync(rail => rail with { HideInFullscreen = RailFullscreenSwitch.IsOn });
    }

    private async void OnRailShowHideToggled(object sender, RoutedEventArgs e)
    {
        if (_updating)
        {
            return;
        }

        await ChangeRailAsync(rail => rail with
        {
            Compact = rail.Compact with { ShowHideButton = RailShowHideSwitch.IsOn },
        });
    }

    /// <summary>Opens the rail's own controls, which is how a keyboard reaches it.</summary>
    private void OnOpenRailControlsClick(object sender, RoutedEventArgs e)
    {
        if (_state?.OpenRailControls is not { } open)
        {
            StatusText.Text = "The rail is not running, so it has no controls to open.";
            return;
        }

        StatusText.Text = open()
            ? "The rail's controls are open. Escape closes them."
            : "The rail could not open its controls. It may be hidden behind a fullscreen program.";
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

    /// <summary>The light surface the preview and the swatches are judged against.</summary>
    private static readonly Windows.UI.Color PreviewLightSurface =
        Windows.UI.Color.FromArgb(0xFF, 0xF3, 0xF3, 0xF3);

    /// <summary>The dark surface the preview and the swatches are judged against.</summary>
    private static readonly Windows.UI.Color PreviewDarkSurface =
        Windows.UI.Color.FromArgb(0xFF, 0x20, 0x20, 0x20);

    /// <summary>The light card surface.</summary>
    private static readonly Windows.UI.Color PreviewLightCard =
        Windows.UI.Color.FromArgb(0xFF, 0xFB, 0xFB, 0xFB);

    /// <summary>The dark card surface.</summary>
    private static readonly Windows.UI.Color PreviewDarkCard =
        Windows.UI.Color.FromArgb(0xFF, 0x2C, 0x2C, 0x2C);

    /// <summary>The ink a light preview is written in.</summary>
    private static readonly Windows.UI.Color PreviewLightInk =
        Windows.UI.Color.FromArgb(0xFF, 0x1A, 0x1A, 0x1A);

    /// <summary>The ink a dark preview is written in.</summary>
    private static readonly Windows.UI.Color PreviewDarkInk =
        Windows.UI.Color.FromArgb(0xFF, 0xF0, 0xF0, 0xF0);

    /// <summary>How many readings a strip sample shows.</summary>
    private static readonly RailItem[] SampleItems =
        [RailItem.Cpu, RailItem.Gpu, RailItem.Memory];

    /// <summary>Reads the appearance controls from the stored settings.</summary>
    /// <param name="rail">The rail settings in force.</param>
    /// <remarks>
    /// The preset is written as soon as it is chosen, because it is a choice and not an edit
    /// in progress. A colour is different: the picker previews locally and only Apply writes,
    /// so a cancelled pick leaves the file exactly as it was.
    /// </remarks>
    private void RefreshRailAppearance(RailSettings rail)
    {
        var appearance = (rail.Appearance ?? RailAppearanceSettings.Default).Sanitized();
        var side = rail.Edge != RailEdge.Top;
        var highContrast = RailPalette.HighContrastInForce();
        var wasUpdating = _updating;

        _updating = true;

        RailPresetBox.SelectedIndex = appearance.Preset == RailColorPreset.Distinct ? 1 : 0;
        RailPresetBox.IsEnabled = side && !highContrast;

        RebuildRailColors(appearance, side, highContrast);
        RebuildRailPreview(appearance, side, highContrast);

        ResetRailColorsButton.IsEnabled = side
            && !highContrast
            && (appearance.HasOverrides || appearance.Preset != RailColorPreset.Windows);

        // A saved top rail cannot use these controls, so they are not interactive and the
        // caption says why. The text itself stays at full strength: dimming it would take the
        // one explanation of the disabled state below the contrast a reader needs.
        RailAppearancePanel.IsHitTestVisible = side;

        RailAppearanceCaption.Text = !side
            ? "A saved top rail keeps the theme's own colours, so these controls do not apply to it. Choose a side edge to use them."
            : highContrast
                ? "Windows high contrast is on, so the rail uses the system's own colours. The colours saved here return when high contrast is off."
                : "The rail uses the theme's colours until one is picked here. A picked colour marks one reading on the strip and on its card, and is blended towards the text colour when the panel would make it too faint to see. The reading's number and the ring's urgency colours never change.";

        _updating = wasUpdating;
    }

    /// <summary>Builds one swatch per reading, in the rail's own order.</summary>
    /// <param name="appearance">The appearance in force.</param>
    /// <param name="side">Whether side-rail colours apply at all.</param>
    /// <param name="highContrast">Whether the system is in high contrast.</param>
    private void RebuildRailColors(
        RailAppearanceSettings appearance,
        bool side,
        bool highContrast)
    {
        RailColorRows.Children.Clear();

        var surface = ActualTheme == ElementTheme.Dark ? PreviewDarkSurface : PreviewLightSurface;
        var ink = ActualTheme == ElementTheme.Dark ? PreviewDarkInk : PreviewLightInk;

        var palette = RailPalette.Resolve(
            appearance,
            surface,
            surface,
            ink,
            RailPalette.SystemAccent(),
            highContrast);

        foreach (var item in RailCompactSettings.Default.Order)
        {
            var row = new Grid { ColumnSpacing = 10 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var swatch = new Border
            {
                Width = 36,
                Height = 24,
                CornerRadius = new CornerRadius(4),
                BorderThickness = new Thickness(1),
                BorderBrush = new SolidColorBrush(
                    Windows.UI.Color.FromArgb(0x60, 0x80, 0x80, 0x80)),
                Background = palette.Strip(item) is { } color
                    ? new SolidColorBrush(color)
                    : null,
            };

            var pick = new Button
            {
                Content = swatch,
                Tag = item,
                IsEnabled = side && !highContrast,
                Padding = new Thickness(2),
            };

            var name = RailItemText.Name(item);

            AutomationProperties.SetName(pick, name + " colour");
            ToolTipService.SetToolTip(pick, "Choose the colour for " + name);
            pick.Click += OnRailColorClick;
            Grid.SetColumn(pick, 0);
            row.Children.Add(pick);

            var label = new TextBlock
            {
                Text = name,
                VerticalAlignment = VerticalAlignment.Center,
            };

            Grid.SetColumn(label, 1);
            row.Children.Add(label);

            // "Custom" is the difference between a colour the user picked and one the preset
            // supplied. It is a word rather than a second colour, so it survives a palette the
            // user cannot tell apart from the swatch beside it.
            var state = new TextBlock
            {
                Text = appearance.Override(item) is not null
                    ? "Custom"
                    : appearance.SeedOf(item) is null ? "Theme" : "Colour set",
                Opacity = 0.75,
                FontSize = 12,
                VerticalAlignment = VerticalAlignment.Center,
            };

            Grid.SetColumn(state, 2);
            row.Children.Add(state);

            RailColorRows.Children.Add(row);
        }
    }

    /// <summary>Builds the strip-and-card preview in both themes.</summary>
    /// <param name="appearance">The appearance to show, including any local draft.</param>
    /// <param name="side">Whether side-rail colours apply at all.</param>
    /// <param name="highContrast">Whether the system is in high contrast.</param>
    private void RebuildRailPreview(
        RailAppearanceSettings appearance,
        bool side,
        bool highContrast)
    {
        RailColorPreview.Children.Clear();

        AddPreview("Light", PreviewLightSurface, PreviewLightCard, PreviewLightInk, note: null);
        AddPreview("Dark", PreviewDarkSurface, PreviewDarkCard, PreviewDarkInk, note: null);

        // The third sample is painted with the pair the system itself reports, which is the
        // pair high contrast uses. CI cannot switch high contrast on, so this is how the same
        // card is shown in it: the palette is resolved as high contrast resolves it, which
        // means no saved colour and the system's own text.
        var system = RailPalette.SystemColours();

        AddPreview(
            "High contrast (system colours)",
            system.Background,
            system.Background,
            system.Foreground,
            note: "Drawn with the system's own background and text, which is what high contrast uses. Saved colours are not painted in it.");

        void AddPreview(
            string name,
            Windows.UI.Color surface,
            Windows.UI.Color card,
            Windows.UI.Color ink,
            string? note)
        {
            var palette = RailPalette.Resolve(
                appearance,
                surface,
                card,
                ink,
                RailPalette.SystemAccent(),
                highContrast || !side || note is not null);

            var body = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                Spacing = 14,
            };

            body.Children.Add(BuildStripSample(palette, ink));
            body.Children.Add(BuildCardSample(palette, ink));

            var frame = new Border
            {
                Background = new SolidColorBrush(surface),
                Padding = new Thickness(10),
                CornerRadius = new CornerRadius(6),
                Child = body,
            };

            var panel = new StackPanel { Spacing = 4 };
            panel.Children.Add(new TextBlock
            {
                Text = name,
                FontSize = 12,
                Opacity = 0.75,
            });
            panel.Children.Add(frame);

            if (note is not null)
            {
                panel.Children.Add(new TextBlock
                {
                    Text = note,
                    FontSize = 11,
                    Opacity = 0.75,
                    TextWrapping = TextWrapping.Wrap,
                    MaxWidth = 320,
                });
            }

            RailColorPreview.Children.Add(panel);
        }
    }

    /// <summary>Draws three rows of a strip the way the rail draws them.</summary>
    private static Border BuildStripSample(RailPalette palette, Windows.UI.Color ink)
    {
        var strip = new StackPanel
        {
            Width = 44,
            Spacing = 4,
            Padding = new Thickness(4),
        };

        foreach (var item in SampleItems)
        {
            var row = new Grid { Width = 36, Height = 34 };

            row.Children.Add(new Ellipse
            {
                Width = 26,
                Height = 26,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Top,
                Stroke = new SolidColorBrush(
                    Windows.UI.Color.FromArgb(0x50, ink.R, ink.G, ink.B)),
                StrokeThickness = 3,
            });

            if (palette.Strip(item) is { } accent)
            {
                row.Children.Add(new Ellipse
                {
                    Width = 5,
                    Height = 5,
                    Fill = new SolidColorBrush(accent),
                    HorizontalAlignment = HorizontalAlignment.Left,
                    VerticalAlignment = VerticalAlignment.Top,
                    Margin = new Thickness(2),
                });
            }

            row.Children.Add(new TextBlock
            {
                Text = RailItemText.Name(item),
                FontSize = 8,
                Foreground = new SolidColorBrush(ink),
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Bottom,
            });

            strip.Children.Add(row);
        }

        return new Border
        {
            BorderBrush = new SolidColorBrush(
                Windows.UI.Color.FromArgb(0x30, ink.R, ink.G, ink.B)),
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(6),
            Child = strip,
        };
    }

    /// <summary>Draws the card the side rail opens, in one palette.</summary>
    private static Border BuildCardSample(RailPalette palette, Windows.UI.Color ink)
    {
        var title = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 6,
        };

        if (palette.Card(RailItem.Gpu) is { } mark)
        {
            title.Children.Add(new Border
            {
                Width = 6,
                Height = 6,
                CornerRadius = new CornerRadius(3),
                VerticalAlignment = VerticalAlignment.Center,
                Background = new SolidColorBrush(mark),
            });
        }

        title.Children.Add(new TextBlock
        {
            Text = "Graphics",
            FontSize = 13,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Foreground = new SolidColorBrush(ink),
        });

        var panel = new StackPanel { Spacing = 4 };
        panel.Children.Add(title);
        panel.Children.Add(new TextBlock
        {
            Text = "42%",
            FontSize = 20,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Foreground = new SolidColorBrush(ink),
        });
        panel.Children.Add(new TextBlock
        {
            Text = "Intel Arc Graphics",
            FontSize = 12,
            Opacity = 0.85,
            Foreground = new SolidColorBrush(ink),
        });

        return new Border
        {
            Width = 168,
            Padding = new Thickness(10),
            CornerRadius = new CornerRadius(6),
            BorderBrush = new SolidColorBrush(
                Windows.UI.Color.FromArgb(0x30, ink.R, ink.G, ink.B)),
            BorderThickness = new Thickness(1),
            VerticalAlignment = VerticalAlignment.Top,
            Child = panel,
        };
    }

    /// <summary>Saves the colour set the user picked, keeping any colours already chosen.</summary>
    private async void OnRailPresetChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        var preset = RailPresetBox.SelectedIndex == 1
            ? RailColorPreset.Distinct
            : RailColorPreset.Windows;

        var saved = await ChangeRailAsync(rail => rail with
        {
            Appearance = (rail.Appearance ?? RailAppearanceSettings.Default).Sanitized()
                with { Preset = preset },
        });

        if (!saved)
        {
            return;
        }

        RefreshRailAppearance(_state.Settings.Rail.Sanitized());
        StatusText.Text = preset == RailColorPreset.Distinct
            ? "Each reading now starts from its own colour. Colours picked by hand are kept."
            : "The rail now uses the Windows colours. Colours picked by hand are kept.";
    }

    /// <summary>Puts every reading back on the Windows colours and clears every pick.</summary>
    private async void OnResetRailColorsClick(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        if (!await ChangeRailAsync(rail => rail with { Appearance = RailAppearanceSettings.Default }))
        {
            return;
        }

        RefreshRailAppearance(_state.Settings.Rail.Sanitized());
        StatusText.Text = "The rail uses the Windows colours again and no reading has a colour of its own.";
    }

    /// <summary>Opens the visual picker for one reading's colour.</summary>
    private void OnRailColorClick(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null || sender is not Button { Tag: RailItem item } button)
        {
            return;
        }

        var appearance = (_state.Settings.Rail.Appearance ?? RailAppearanceSettings.Default)
            .Sanitized();

        var seed = appearance.SeedOf(item)
            ?? RailColorPalette.Seed(RailColorPreset.Distinct, item)
            ?? new RailColor(0x80, 0x80, 0x80);

        var side = _state.Settings.Rail.Sanitized().Edge != RailEdge.Top;
        var highContrast = RailPalette.HighContrastInForce();

        Action<RailColor?> preview = draft =>
        {
            var shown = appearance.WithColor(item, draft);
            RebuildRailPreview(shown, side, highContrast);
        };

        var flyout = BuildColourPicker(item, seed, appearance, preview);
        _openRailPicker = flyout;
        flyout.ShowAt(button);
    }

    /// <summary>Builds the visual picker: a hue and brightness field, and Apply, Cancel, Reset.</summary>
    /// <param name="item">The reading being painted.</param>
    /// <param name="start">The colour the picker opens on.</param>
    /// <param name="appearance">The appearance in force, which Reset and Apply change.</param>
    /// <param name="preview">Shows a draft colour in the page's own preview.</param>
    /// <returns>The flyout, which is shown by the caller.</returns>
    /// <remarks>
    /// There is no hex, RGB or opacity entry anywhere: the field and its strength slider are
    /// the whole input, and the chip is the only spelling of the colour the user sees. A value
    /// is not saved while the pointer moves; Apply is the single write, and closing the flyout
    /// any other way discards the draft.
    /// </remarks>
    private Flyout BuildColourPicker(
        RailItem item,
        RailColor start,
        RailAppearanceSettings appearance,
        Action<RailColor?> preview)
    {
        const double fieldWidth = 220;
        const double fieldHeight = 116;

        var flyout = new Flyout();
        var draft = start;
        var field = new Canvas
        {
            Width = fieldWidth,
            Height = fieldHeight,
            Background = new SolidColorBrush(Windows.UI.Color.FromArgb(0xFF, 0x00, 0x00, 0x00)),
        };

        var hue = new Rectangle
        {
            Width = fieldWidth,
            Height = fieldHeight,
            IsHitTestVisible = false,
            Fill = HueBrush(),
        };

        var shade = new Rectangle
        {
            Width = fieldWidth,
            Height = fieldHeight,
            IsHitTestVisible = false,
            Fill = ShadeBrush(),
        };

        var marker = new Ellipse
        {
            Width = 14,
            Height = 14,
            Stroke = new SolidColorBrush(Microsoft.UI.Colors.White),
            StrokeThickness = 2,
            IsHitTestVisible = false,
            Visibility = Visibility.Collapsed,
        };

        field.Children.Add(hue);
        field.Children.Add(shade);
        field.Children.Add(marker);

        var chip = new Border
        {
            Width = 44,
            Height = 22,
            CornerRadius = new CornerRadius(4),
            Background = new SolidColorBrush(RailPalette.ToWindows(draft)),
            BorderThickness = new Thickness(1),
            BorderBrush = new SolidColorBrush(
                Windows.UI.Color.FromArgb(0x60, 0x80, 0x80, 0x80)),
            VerticalAlignment = VerticalAlignment.Center,
        };

        var chipText = new TextBlock
        {
            Text = "The colour you picked. The preview below shows how the rail paints it on a light panel and a dark one.",
            VerticalAlignment = VerticalAlignment.Center,
            TextWrapping = TextWrapping.Wrap,
            MaxWidth = 150,
            FontSize = 12,
        };

        var strength = new Slider
        {
            Header = "Strength",
            Minimum = 0,
            Maximum = 100,
            Value = 100,
            StepFrequency = 1,
            SmallChange = 1,
            LargeChange = 10,
            Width = fieldWidth,
        };

        void Draw(double x, double y)
        {
            var hueValue = Math.Clamp(x / fieldWidth, 0, 1) * 360;
            var brightness = 1 - Math.Clamp(y / fieldHeight, 0, 1);

            draft = FromHsv(hueValue, strength.Value / 100, Math.Max(brightness, 0.04));

            chip.Background = new SolidColorBrush(RailPalette.ToWindows(draft));
            marker.Visibility = Visibility.Visible;
            Canvas.SetLeft(marker, x - 7);
            Canvas.SetTop(marker, y - 7);
            preview(draft);
        }

        field.PointerPressed += (_, args) =>
        {
            _ = field.CapturePointer(args.Pointer);
            var at = args.GetCurrentPoint(field).Position;
            Draw(at.X, at.Y);
            args.Handled = true;
        };

        field.PointerMoved += (_, args) =>
        {
            if (!args.Pointer.IsInContact)
            {
                return;
            }

            var at = args.GetCurrentPoint(field).Position;
            Draw(at.X, at.Y);
        };

        field.PointerReleased += (_, args) =>
        {
            field.ReleasePointerCapture(args.Pointer);
            args.Handled = true;
        };

        strength.ValueChanged += (_, _) =>
        {
            if (marker.Visibility != Visibility.Visible)
            {
                return;
            }

            var x = Canvas.GetLeft(marker) + 7;
            var y = Canvas.GetTop(marker) + 7;
            Draw(x, y);
        };

        var chipRow = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 10,
        };

        chipRow.Children.Add(chip);
        chipRow.Children.Add(chipText);

        var buttons = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 8,
        };

        var apply = new Button { Content = "Apply" };
        var cancel = new Button { Content = "Cancel" };
        var reset = new Button { Content = "Reset colour" };

        apply.Click += async (_, _) =>
        {
            flyout.Hide();
            await SaveRailColorAsync(item, draft);
        };

        cancel.Click += (_, _) => flyout.Hide();

        reset.Click += async (_, _) =>
        {
            flyout.Hide();
            await SaveRailColorAsync(item, null);
        };

        buttons.Children.Add(apply);
        buttons.Children.Add(cancel);
        buttons.Children.Add(reset);

        var content = new StackPanel
        {
            Spacing = 10,
            Width = fieldWidth,
        };

        content.Children.Add(new TextBlock
        {
            Text = RailItemText.Name(item) + " colour",
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });
        content.Children.Add(field);
        content.Children.Add(strength);
        content.Children.Add(chipRow);
        content.Children.Add(buttons);

        flyout.Content = content;
        flyout.Closed += (_, _) =>
        {
            preview(null);

            if (ReferenceEquals(_openRailPicker, flyout))
            {
                _openRailPicker = null;
            }

            // A theme change while the picker was open only redrew the preview; the swatches
            // and caption catch up now that the button is no longer anchoring a flyout.
            RepaintAppearanceForTheme();
        };

        return flyout;
    }

    /// <summary>Saves or clears one reading's colour.</summary>
    /// <param name="item">The reading.</param>
    /// <param name="color">The colour, or null to follow the colour set again.</param>
    private async Task SaveRailColorAsync(RailItem item, RailColor? color)
    {
        if (_state is null)
        {
            return;
        }

        var saved = await ChangeRailAsync(rail => rail with
        {
            Appearance = (rail.Appearance ?? RailAppearanceSettings.Default).Sanitized()
                .WithColor(item, color),
        });

        if (!saved || _state is null)
        {
            return;
        }

        RefreshRailAppearance(_state.Settings.Rail.Sanitized());
        StatusText.Text = color is null
            ? RailItemText.Name(item) + " follows the colour set again."
            : RailItemText.Name(item) + " now has its own colour.";
    }

    /// <summary>Turns a draft colour into words the panel can draw.</summary>
    private static RailColor FromHsv(double hue, double saturation, double value)
    {
        var h = ((((hue % 360) + 360) % 360) / 60);
        var c = Math.Clamp(value, 0, 1) * Math.Clamp(saturation, 0, 1);
        var x = c * (1 - Math.Abs((h % 2) - 1));
        var m = Math.Clamp(value, 0, 1) - c;

        var (red, green, blue) = h switch
        {
            < 1 => (c, x, 0d),
            < 2 => (x, c, 0d),
            < 3 => (0d, c, x),
            < 4 => (0d, x, c),
            < 5 => (x, 0d, c),
            _ => (c, 0d, x),
        };

        return new RailColor(Part(red + m), Part(green + m), Part(blue + m));
    }

    private static byte Part(double share) =>
        (byte)Math.Round(Math.Clamp(share, 0, 1) * 255, MidpointRounding.AwayFromZero);

    /// <summary>The hue strip the picker's field is drawn on.</summary>
    private static LinearGradientBrush HueBrush()
    {
        var brush = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(1, 0),
        };

        Add(0.000, new RailColor(0xFF, 0x00, 0x00));
        Add(0.167, new RailColor(0xFF, 0xFF, 0x00));
        Add(0.333, new RailColor(0x00, 0xFF, 0x00));
        Add(0.500, new RailColor(0x00, 0xFF, 0xFF));
        Add(0.667, new RailColor(0x00, 0x00, 0xFF));
        Add(0.833, new RailColor(0xFF, 0x00, 0xFF));
        Add(1.000, new RailColor(0xFF, 0x00, 0x00));

        return brush;

        void Add(double offset, RailColor color) =>
            brush.GradientStops.Add(new GradientStop
            {
                Offset = offset,
                Color = RailPalette.ToWindows(color),
            });
    }

    /// <summary>The darkening over the picker's field, which carries brightness.</summary>
    private static LinearGradientBrush ShadeBrush()
    {
        var brush = new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(0, 1),
        };

        brush.GradientStops.Add(new GradientStop
        {
            Offset = 0,
            Color = Windows.UI.Color.FromArgb(0x00, 0x00, 0x00, 0x00),
        });
        brush.GradientStops.Add(new GradientStop
        {
            Offset = 1,
            Color = Windows.UI.Color.FromArgb(0xFF, 0x00, 0x00, 0x00),
        });

        return brush;
    }
}
