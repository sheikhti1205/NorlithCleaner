using System.Collections.ObjectModel;

namespace NorlithCleaner.Core.Operations;

/// <summary>
/// The fixed description of every operation, and the rules for ordering a selection.
/// </summary>
/// <remarks>
/// This is data, not policy: the coordinator decides when an operation runs, and the
/// interface decides how it is presented. Both read the same table so a new operation
/// cannot be added without a name, a description and a stated cost.
/// </remarks>
public static class MemoryOperationCatalog
{
    private static readonly ReadOnlyCollection<MemoryOperationInfo> Infos = Array.AsReadOnly<MemoryOperationInfo>(
    [
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.LowPriorityStandbyList,
            DisplayName = "Standby list, low priority",
            Description =
                "Asks Windows to drop the cached pages it would give up first.",
            Risk = OperationRisk.Low,
            TradeOff =
                "Files that were just read may need to be read again. Windows already "
                + "treats these pages as the cheapest to lose, so little else changes.",
            SelectedByDefault = true,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.StandbyList,
            DisplayName = "Standby list, all",
            Description =
                "Asks Windows to drop every cached page, including the ones it kept "
                + "because it expected to use them again.",
            Risk = OperationRisk.Moderate,
            TradeOff =
                "Programs you switch back to may open more slowly while their files are "
                + "read from disk again.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.WorkingSets,
            DisplayName = "Working sets",
            Description =
                "Asks every running program to hand back the memory it has not touched "
                + "recently.",
            Risk = OperationRisk.High,
            TradeOff =
                "Every program on the machine is affected, not just this one. They stay "
                + "running, but the next thing each of them does can stall while its "
                + "memory is read back from disk.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.ModifiedPageList,
            DisplayName = "Modified page list",
            Description =
                "Writes changes that are waiting in memory out to disk so the memory "
                + "holding them can be reused.",
            Risk = OperationRisk.Moderate,
            TradeOff =
                "This writes to disk, so it can take a moment and it uses the drives.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.CombinedPageList,
            DisplayName = "Combined page list",
            Description =
                "Asks Windows to merge identical pages that are held in memory more than "
                + "once.",
            Risk = OperationRisk.Low,
            TradeOff =
                "Pages that were separate are shared, so changing one is slightly more "
                + "work for Windows afterwards. The saving is only as large as the "
                + "duplication that exists.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.RegistryCache,
            DisplayName = "Registry cache",
            Description =
                "Flushes and releases the registry data Windows keeps in memory.",
            Risk = OperationRisk.Moderate,
            TradeOff =
                "The registry is read from disk again on the next access, which slows the "
                + "first program that needs it. Nothing in the registry is changed.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.ModifiedFileCache,
            DisplayName = "Modified file cache",
            Description =
                "Flushes what is waiting to be written to each fixed drive.",
            Risk = OperationRisk.Moderate,
            TradeOff =
                "Every fixed drive is flushed, so this can wait on slow or busy disks. "
                + "Data that was already written is not affected.",
            SelectedByDefault = false,
        },
        new MemoryOperationInfo
        {
            Operation = MemoryOperation.SystemFileCache,
            DisplayName = "System file cache",
            Description =
                "Shrinks the cache Windows uses for file reads.",
            Risk = OperationRisk.High,
            TradeOff =
                "File reads across the whole system lose their cache, so everything that "
                + "reads files afterwards is slower until the cache fills again.",
            SelectedByDefault = false,
        },
    ]);

    private static readonly ReadOnlyCollection<MemoryOperation> Defaults = Array.AsReadOnly(
        Infos.Where(info => info.SelectedByDefault)
             .Select(info => info.Operation)
             .ToArray());

    /// <summary>Every operation, in the order they run.</summary>
    public static IReadOnlyList<MemoryOperationInfo> All => Infos;

    /// <summary>Every operation, in the order they run.</summary>
    public static IReadOnlyList<MemoryOperation> DefaultSelection => Defaults;

    /// <summary>Gets the description of one operation.</summary>
    /// <param name="operation">The operation to describe.</param>
    /// <exception cref="ArgumentOutOfRangeException">
    /// The value is not one of the declared operations.
    /// </exception>
    public static MemoryOperationInfo GetInfo(MemoryOperation operation)
    {
        var index = (int)operation;

        if (index < 0 || index >= Infos.Count)
        {
            throw new ArgumentOutOfRangeException(
                nameof(operation),
                operation,
                "Not a declared memory operation.");
        }

        return Infos[index];
    }

    /// <summary>
    /// Puts a selection into the order operations must run, with each operation present
    /// once.
    /// </summary>
    /// <param name="operations">The operations the caller asked for.</param>
    /// <exception cref="ArgumentNullException"><paramref name="operations"/> is null.</exception>
    /// <exception cref="ArgumentOutOfRangeException">
    /// The selection contains a value that is not a declared operation.
    /// </exception>
    public static IReadOnlyList<MemoryOperation> InExecutionOrder(
        IEnumerable<MemoryOperation> operations)
    {
        ArgumentNullException.ThrowIfNull(operations);

        var ordered = new List<MemoryOperation>();

        foreach (var operation in operations.Distinct().Order())
        {
            _ = GetInfo(operation);
            ordered.Add(operation);
        }

        return ordered.AsReadOnly();
    }
}
