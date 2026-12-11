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

        if (!TryReadInt32(source, MemoryAreasValueName, out var areas))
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

    private static bool TryReadInt32(ILegacySettingsSource source, string name, out int value)
    {
        value = 0;

        if (!source.TryGetValue(name, out var raw) || raw is null)
        {
            return false;
        }

        switch (raw)
        {
            case int number:
                value = number;
                return true;

            case string text when int.TryParse(
                text,
                NumberStyles.Integer,
                CultureInfo.InvariantCulture,
                out var parsed):
                value = parsed;
                return true;

            default:
                return false;
        }
    }
}
