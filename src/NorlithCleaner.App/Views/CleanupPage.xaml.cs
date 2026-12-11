using System.ComponentModel;
using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Services;

namespace NorlithCleaner.Views;

public sealed partial class CleanupPage : Page
{
    private ShellState? _state;
    private OperationItem[] _items = [];
    private bool _updating;

    public CleanupPage()
    {
        InitializeComponent();
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);

        _state = e.Parameter as ShellState;

        if (_state is null)
        {
            return;
        }

        _updating = true;

        _items = MemoryOperationCatalog.All
            .Select(info => new OperationItem(
                info,
                _state.Settings.Operations.Contains(info.Operation)))
            .ToArray();

        foreach (var item in _items)
        {
            item.PropertyChanged += OnItemChanged;
        }

        OperationsList.ItemsSource = _items;

        ShowPreset(CleanupPresetCatalog.NameFor(_state.Settings.Operations));

        _updating = false;

        UpdateStatus();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        base.OnNavigatedFrom(e);

        foreach (var item in _items)
        {
            item.PropertyChanged -= OnItemChanged;
        }
    }

    private void OnPresetChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_updating || _state is null)
        {
            return;
        }

        // The list reads low, middle, high, which is also the order the preset values are
        // declared in.
        var preset = PresetBox.SelectedIndex switch
        {
            0 => CleanupPreset.Conservative,
            2 => CleanupPreset.Advanced,
            _ => CleanupPreset.Custom,
        };

        if (preset == CleanupPreset.Custom)
        {
            // Custom is what the name becomes when the selection matches no preset; it is
            // not something the user picks to change the selection. Choosing it snaps the
            // list back to the name the current selection actually has, so the box never
            // shows a name that is not true.
            ShowPreset(CleanupPresetCatalog.NameFor(Selected()));
            return;
        }

        Apply(CleanupPresetCatalog.SelectionFor(preset));
        ShowPreset(preset);
        UpdateStatus();
        _ = SaveAsync();
    }

    private async void OnRestoreClick(object sender, RoutedEventArgs e)
    {
        if (_state is null)
        {
            return;
        }

        Apply(CleanupPresetCatalog.SelectionFor(CleanupPreset.Conservative));
        ShowPreset(CleanupPreset.Conservative);
        UpdateStatus();
        await SaveAsync();
    }

    private void OnItemChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (_updating || e.PropertyName != nameof(OperationItem.IsSelected))
        {
            return;
        }

        ShowPreset(CleanupPresetCatalog.NameFor(Selected()));
        UpdateStatus();
        _ = SaveAsync();
    }

    /// <summary>
    /// Sets every checkbox to match a selection, without treating the change as the user
    /// having made it.
    /// </summary>
    private void Apply(IReadOnlyList<MemoryOperation> selection)
    {
        var wanted = selection.ToHashSet();

        _updating = true;

        foreach (var item in _items)
        {
            item.IsSelected = wanted.Contains(item.Operation);
        }

        _updating = false;
    }

    private void ShowPreset(CleanupPreset preset)
    {
        var index = preset switch
        {
            CleanupPreset.Conservative => 0,
            CleanupPreset.Advanced => 2,
            _ => 1,
        };

        if (PresetBox.SelectedIndex == index)
        {
            return;
        }

        _updating = true;
        PresetBox.SelectedIndex = index;
        _updating = false;
    }

    private MemoryOperation[] Selected() =>
        _items.Where(item => item.IsChosen).Select(item => item.Operation).ToArray();

    private async Task SaveAsync()
    {
        if (_state is null)
        {
            return;
        }

        var selected = Selected();

        if (selected.Length == 0)
        {
            // Nothing is not a selection. The stored one stays until something is chosen
            // again, so the Clean button never has an empty list to run.
            StatusText.Text =
                "Choose at least one operation. The previous selection is still in use.";
            return;
        }

        try
        {
            await _state.UpdateAsync(settings => settings with
            {
                Operations = MemoryOperationCatalog.InExecutionOrder(selected),
            });
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // The page must not keep showing a selection that will not run. What runs is what
            // the file says, so the controls go back to it and the status line explains why
            // the change did not take. Without this the checkboxes and the Overview page's
            // "The Clean button runs:" line disagree with each other after a failed save.
            Apply(_state.Settings.Operations);
            ShowPreset(CleanupPresetCatalog.NameFor(_state.Settings.Operations));

            StatusText.Text = "The selection could not be saved, so the previous one is still in use: "
                + exception.Message;
            return;
        }

        UpdateStatus();
    }

    private void UpdateStatus()
    {
        var selected = Selected().Length;
        var total = MemoryOperationCatalog.All.Count;

        StatusText.Text = selected.ToString(CultureInfo.CurrentCulture)
            + " of "
            + total.ToString(CultureInfo.CurrentCulture)
            + " operations selected.";
    }
}
