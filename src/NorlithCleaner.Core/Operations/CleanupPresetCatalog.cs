using System.Collections.ObjectModel;

namespace NorlithCleaner.Core.Operations;

/// <summary>A named selection of operations.</summary>
public enum CleanupPreset
{
    /// <summary>Only the operations that affect cached pages Windows considers expendable.</summary>
    Conservative,

    /// <summary>Every operation in the catalog, including the ones that affect other programs.</summary>
    Advanced,

    /// <summary>Whatever the user has chosen.</summary>
    Custom,
}

/// <summary>
/// The selections behind the preset names, and the rule for naming a selection.
/// </summary>
/// <remarks>
/// A preset is a starting point, not a mode. Choosing one replaces the selection and then
/// the user is free to change it, at which point the name becomes <see
/// cref="CleanupPreset.Custom"/> because that is what it now is.
/// </remarks>
public static class CleanupPresetCatalog
{
    private static readonly ReadOnlyCollection<MemoryOperation> ConservativeSelection =
        Array.AsReadOnly(
        [
            MemoryOperation.LowPriorityStandbyList,
            MemoryOperation.CombinedPageList,
        ]);

    private static readonly ReadOnlyCollection<MemoryOperation> AdvancedSelection =
        Array.AsReadOnly(MemoryOperationCatalog.All.Select(info => info.Operation).ToArray());

    /// <summary>The operations a preset selects.</summary>
    /// <param name="preset">The preset to expand.</param>
    /// <exception cref="ArgumentOutOfRangeException">The preset is not a declared value.</exception>
    public static IReadOnlyList<MemoryOperation> SelectionFor(CleanupPreset preset) => preset switch
    {
        CleanupPreset.Conservative => ConservativeSelection,
        CleanupPreset.Advanced => AdvancedSelection,
        CleanupPreset.Custom => MemoryOperationCatalog.DefaultSelection,
        _ => throw new ArgumentOutOfRangeException(nameof(preset), preset, "Not a declared preset."),
    };

    /// <summary>
    /// Names a selection, so the list can show which preset it currently matches.
    /// </summary>
    /// <param name="operations">The selected operations.</param>
    /// <exception cref="ArgumentNullException"><paramref name="operations"/> is null.</exception>
    public static CleanupPreset NameFor(IEnumerable<MemoryOperation> operations)
    {
        ArgumentNullException.ThrowIfNull(operations);

        var selected = operations.Distinct().Order().ToArray();

        if (selected.SequenceEqual(ConservativeSelection.Order()))
        {
            return CleanupPreset.Conservative;
        }

        if (selected.SequenceEqual(AdvancedSelection.Order()))
        {
            return CleanupPreset.Advanced;
        }

        return CleanupPreset.Custom;
    }
}
