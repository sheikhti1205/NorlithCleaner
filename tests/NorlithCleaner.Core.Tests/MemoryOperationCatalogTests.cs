using NorlithCleaner.Core.Operations;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class MemoryOperationCatalogTests
{
    [Fact]
    public void Every_declared_operation_has_a_description()
    {
        foreach (var operation in Enum.GetValues<MemoryOperation>())
        {
            var info = MemoryOperationCatalog.GetInfo(operation);

            Assert.Equal(operation, info.Operation);
            Assert.False(string.IsNullOrWhiteSpace(info.DisplayName));
            Assert.False(string.IsNullOrWhiteSpace(info.Description));
            Assert.False(string.IsNullOrWhiteSpace(info.TradeOff));
        }
    }

    [Fact]
    public void The_catalog_covers_each_operation_exactly_once()
    {
        var declared = Enum.GetValues<MemoryOperation>();

        Assert.Equal(declared.Length, MemoryOperationCatalog.All.Count);
        Assert.Equal(
            declared,
            MemoryOperationCatalog.All.Select(info => info.Operation).ToArray());
    }

    [Fact]
    public void The_catalog_is_listed_in_run_order()
    {
        var infos = MemoryOperationCatalog.All;

        for (var index = 1; index < infos.Count; index++)
        {
            Assert.True(
                infos[index - 1].Order < infos[index].Order,
                "The catalog is not in ascending run order.");
        }
    }

    [Fact]
    public void The_least_disruptive_operations_are_the_ones_selected_by_default()
    {
        // The default has to be something the preset list can name, otherwise the first
        // launch shows "Custom" before the user has customised anything. Every Low-risk
        // operation is in, and nothing else is.
        var lowRisk = MemoryOperationCatalog.All
            .Where(info => info.Risk == OperationRisk.Low)
            .Select(info => info.Operation)
            .ToArray();

        Assert.Equal(lowRisk, MemoryOperationCatalog.DefaultSelection);
        Assert.Equal(CleanupPreset.Conservative, CleanupPresetCatalog.NameFor(MemoryOperationCatalog.DefaultSelection));
    }

    [Fact]
    public void A_selection_is_sorted_into_run_order()
    {
        IReadOnlyList<MemoryOperation> requested =
        [
            MemoryOperation.SystemFileCache,
            MemoryOperation.WorkingSets,
            MemoryOperation.LowPriorityStandbyList,
        ];

        var ordered = MemoryOperationCatalog.InExecutionOrder(requested);

        Assert.Equal(
            [
                MemoryOperation.LowPriorityStandbyList,
                MemoryOperation.WorkingSets,
                MemoryOperation.SystemFileCache,
            ],
            ordered);
    }

    [Fact]
    public void A_repeated_operation_appears_once()
    {
        IReadOnlyList<MemoryOperation> requested =
        [
            MemoryOperation.StandbyList,
            MemoryOperation.StandbyList,
            MemoryOperation.StandbyList,
        ];

        var ordered = MemoryOperationCatalog.InExecutionOrder(requested);

        Assert.Equal([MemoryOperation.StandbyList], ordered);
    }

    [Fact]
    public void An_undeclared_operation_is_rejected()
    {
        Assert.Throws<ArgumentOutOfRangeException>(
            () => MemoryOperationCatalog.GetInfo((MemoryOperation)99));

        Assert.Throws<ArgumentOutOfRangeException>(
            () => MemoryOperationCatalog.InExecutionOrder([(MemoryOperation)(-1)]));
    }
}
