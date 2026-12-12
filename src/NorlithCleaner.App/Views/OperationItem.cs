using System.ComponentModel;
using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Views;

/// <summary>
/// One row in the cleanup list: what the operation does, what it costs, and whether it is
/// selected.
/// </summary>
public sealed class OperationItem : INotifyPropertyChanged
{
    private bool? _isSelected;

    public OperationItem(MemoryOperationInfo info, bool isSelected)
    {
        ArgumentNullException.ThrowIfNull(info);

        Info = info;
        _isSelected = isSelected;
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    public MemoryOperationInfo Info { get; }

    public MemoryOperation Operation => Info.Operation;

    public string DisplayName => Info.DisplayName;

    public string Description => Info.Description;

    public string TradeOff => Info.TradeOff;

    public string RiskLabel => Info.Risk switch
    {
        OperationRisk.Low => "Low impact on running programs",
        OperationRisk.Moderate => "Moderate impact on running programs",
        _ => "High impact on running programs",
    };

    /// <summary>
    /// Whether the operation is selected.
    /// </summary>
    /// <remarks>
    /// Nullable because it is the state of a check box, which has three. This program never
    /// sets the third state: a row is either in or out of the selection.
    /// </remarks>
    public bool? IsSelected
    {
        get => _isSelected;
        set
        {
            if (_isSelected == value)
            {
                return;
            }

            _isSelected = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(IsSelected)));
        }
    }

    /// <summary>Whether this row is in the selection, without the nullable.</summary>
    public bool IsChosen => _isSelected == true;
}
