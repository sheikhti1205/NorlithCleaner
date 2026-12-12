using System.Collections.ObjectModel;
using System.Globalization;
using NorlithCleaner.Core.Operations;

namespace NorlithCleaner.Core.Import;

/// <summary>
/// Reads the settings of the program this one replaces and says what they would mean here.
/// </summary>
/// <remarks>
/// <para>
/// The other program keeps its selection as a bit field, <c>MemoryAreas</c>, and one of its
/// bits is the low-priority standby list. Both standby lists are offered here separately,
/// and a full purge makes the low-priority purge that follows it pointless, so the
/// low-priority bit is dropped when the full one is also set. That is what the other program
/// does itself when it reads the value.
/// </para>
/// <para>
/// Everything else it stores — the hotkey, the tray colours, the window position, the
/// update check — has no equivalent here and is listed rather than silently ignored.
/// </para>
/// </remarks>
public static class LegacySettingsImport
{
    /// <summary>The value the other program keeps its operation selection in.</summary>
    public const string MemoryAreasValueName = "MemoryAreas";

    /// <summary>The value the other program keeps its start-with-Windows choice in.</summary>
    public const string RunOnStartupValueName = "RunOnStartup";

    private static readonly ReadOnlyDictionary<int, MemoryOperation> Flags =
        new(new Dictionary<int, MemoryOperation>
        {
            [1] = MemoryOperation.CombinedPageList,
            [2] = MemoryOperation.ModifiedFileCache,
            [4] = MemoryOperation.ModifiedPageList,
            [8] = MemoryOperation.RegistryCache,
            [16] = MemoryOperation.StandbyList,
            [32] = MemoryOperation.LowPriorityStandbyList,
            [64] = MemoryOperation.SystemFileCache,
            [128] = MemoryOperation.WorkingSets,
        });

    /// <summary>
    /// The names the other program uses for its own flags, in case a version wrote the names
    /// instead of the numbers.
    /// </summary>
    /// <remarks>
    /// The value is written as a number by the version this import was written against. Older
    /// builds stored the enumeration's name, and a settings file that cannot be read is worse
    /// than one read by a second path, so both forms are accepted. <c>WorkingSet</c> is the
    /// other program's spelling of what this one calls the working sets.
    /// </remarks>
    private static readonly ReadOnlyDictionary<string, int> FlagNames =
        new(new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase)
        {
            ["CombinedPageList"] = 1,
            ["ModifiedFileCache"] = 2,
            ["ModifiedPageList"] = 4,
            ["RegistryCache"] = 8,
            ["StandbyList"] = 16,
            ["StandbyListLowPriority"] = 32,
            ["SystemFileCache"] = 64,
            ["WorkingSet"] = 128,
        });

    private static readonly ReadOnlyCollection<string> SettingsWithoutEquivalent = Array.AsReadOnly(
    [
        "the optimize hotkey",
        "the tray icon colours and thresholds",
        "the window position and font size",
        "the automatic optimization interval",
        "the process exclusion list",
        "the language",
        "the update check",
        "the compact mode and always-on-top settings",
    ]);

    /// <summary>
    /// Reads the other program's settings.
    /// </summary>
    /// <param name="source">Where its settings live.</param>
    /// <param name="preview">What would be imported, or null when there is nothing to import.</param>
    /// <returns>Whether there is anything to import.</returns>
    public static bool TryRead(ILegacySettingsSource source, out LegacyImportPreview? preview)
    {
        ArgumentNullException.ThrowIfNull(source);

        preview = null;

        if (!source.Exists)
        {
            return false;
        }

        if (!TryReadAreas(source, out var areas))
        {
            return false;
        }

        var operations = new List<MemoryOperation>();

        foreach (var (flag, operation) in Flags)
        {
            if ((areas & flag) != 0)
            {
                operations.Add(operation);
            }
        }

        if (operations.Contains(MemoryOperation.StandbyList))
        {
            operations.Remove(MemoryOperation.LowPriorityStandbyList);
        }

        if (operations.Count == 0)
        {
            return false;
        }

        var runAtLogon = TryReadInt32(source, RunOnStartupValueName, out var runOnStartup)
            && runOnStartup != 0;

        preview = new LegacyImportPreview
        {
            Operations = MemoryOperationCatalog.InExecutionOrder(operations),
            RunAtLogon = runAtLogon,
            NotCarriedOver = SettingsWithoutEquivalent,
        };

        return true;
    }

    /// <summary>Reads the selection, whether it was stored as a number or as flag names.</summary>
    private static bool TryReadAreas(ILegacySettingsSource source, out int areas)
    {
        areas = 0;

        if (!source.TryGetValue(MemoryAreasValueName, out var raw) || raw is null)
        {
            return false;
        }

        if (TryConvertToInt32(raw, out areas))
        {
            return true;
        }

        // "StandbyList, RegistryCache": one name per flag, in any order.
        var names = Convert.ToString(raw, CultureInfo.InvariantCulture)!
            .Split(',', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);

        foreach (var name in names)
        {
            if (!FlagNames.TryGetValue(name, out var flag))
            {
                // A name this build does not know is not a reason to refuse the rest of the
                // selection, which is what the user would notice.
                continue;
            }

            areas |= flag;
        }

        return names.Length > 0;
    }

    private static bool TryReadInt32(ILegacySettingsSource source, string name, out int value)
    {
        value = 0;

        if (!source.TryGetValue(name, out var raw) || raw is null)
        {
            return false;
        }

        return TryConvertToInt32(raw, out value);
    }

    private static bool TryConvertToInt32(object raw, out int value)
    {
        value = 0;

        switch (raw)
        {
            case int number:
                value = number;
                return true;

            // The other program writes its switches as 1 or 0, but a value stored by a
            // different version can be a truth word.
            case bool flag:
                value = flag ? 1 : 0;
                return true;

            case string text when bool.TryParse(text, out var parsedFlag):
                value = parsedFlag ? 1 : 0;
                return true;

            case string text when int.TryParse(
                text,
                NumberStyles.Integer,
                CultureInfo.InvariantCulture,
                out var parsedNumber):
                value = parsedNumber;
                return true;

            default:
                return false;
        }
    }
}
