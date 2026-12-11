using System.Reflection;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using NorlithCleaner.Core.Settings;
using NorlithCleaner.Core.Startup;
using NorlithCleaner.Services;

namespace NorlithCleaner.Views;

public sealed partial class SettingsPage : Page
{
    private ShellState? _state;
    private bool _updating;

    public SettingsPage()
    {
        InitializeComponent();
    }

    protected override async void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);

        _state = e.Parameter as ShellState;

        if (_state is null)
        {
            return;
        }

        _updating = true;
        ThemeBox.SelectedIndex = _state.Settings.Theme switch
        {
            AppTheme.Light => 1,
            AppTheme.Dark => 2,
            _ => 0,
        };
        _updating = false;

        VersionText.Text = DescribeVersion();
        SettingsPathText.Text = "Settings file: " + _state.SettingsFilePath;

        await RefreshAutoStartAsync();
    }

    private static string DescribeVersion()
    {
        var assembly = Assembly.GetEntryAssembly();

        var version = assembly?
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>()?
            .InformationalVersion
            ?? assembly?.GetName().Version?.ToString()
            ?? "unknown";

        // The informational version can carry a source revision suffix, which is useful in
        // a log and noise in a window.
        var plus = version.IndexOf('+', StringComparison.Ordinal);

        if (plus > 0)
        {
            version = version[..plus];
        }

        return "Norlith Cleaner " + version;
    }

    private async Task RefreshAutoStartAsync()
    {
        if (_state is null)
        {
            return;
        }

        AutoStartState state;

        try
        {
            state = await _state.AutoStart.GetStateAsync();
        }
        catch (AutoStartRegistrationException exception)
        {
            AutoStartStateText.Text = exception.Message;
            AutoStartSwitch.IsEnabled = false;
            return;
        }

        _updating = true;
        AutoStartSwitch.IsOn = state != AutoStartState.NotRegistered;
        _updating = false;

        AutoStartStateText.Text = state switch
        {
            AutoStartState.Registered => "Registered for this account.",
            AutoStartState.RegisteredElsewhere =>
                "A sign-in entry exists but points at a different copy of the program. "
                + "Turn this off and on again to point it at this one.",
            _ => "Not registered.",
        };
    }

    private async void OnAutoStartToggled(object sender, RoutedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        var wanted = AutoStartSwitch.IsOn;

        AutoStartSwitch.IsEnabled = false;

        try
        {
            await _state.AutoStart.SetEnabledAsync(wanted);

            await _state.UpdateAsync(_state.Settings with { RunAtLogon = wanted });

            StatusText.Text = wanted
                ? "Norlith Cleaner will start when you sign in."
                : "Norlith Cleaner will not start when you sign in.";
        }
        catch (AutoStartRegistrationException exception)
        {
            StatusText.Text = exception.Message;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The change was made but could not be saved: " + exception.Message;
        }
        finally
        {
            AutoStartSwitch.IsEnabled = true;

            // Whatever happened, the switch shows what the machine now says rather than
            // what was asked for.
            await RefreshAutoStartAsync();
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
            await _state.UpdateAsync(_state.Settings with { Theme = theme });
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            StatusText.Text = "The theme could not be saved: " + exception.Message;
        }
    }
}
