using NorlithCleaner.Core.Operations;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class CleanupPresetCatalogTests
{
    [Fact]
    public void The_conservative_preset_holds_only_the_cheapest_operations()
    {
        var selection = CleanupPresetCatalog.SelectionFor(CleanupPreset.Conservative);

        Assert.All(
            selection,
            operation => Assert.Equal(OperationRisk.Low, MemoryOperationCatalog.GetInfo(operation).Risk));
    }

    [Fact]
    public void The_advanced_preset_holds_every_operation()
    {
        var selection = CleanupPresetCatalog.SelectionFor(CleanupPreset.Advanced);

        Assert.Equal(MemoryOperationCatalog.All.Count, selection.Count);
        Assert.Equal(
            MemoryOperationCatalog.All.Select(info => info.Operation).Order(),
            selection.Order());
    }

    [Fact]
    public void A_selection_matching_a_preset_is_named_for_it()
    {
        Assert.Equal(
            CleanupPreset.Conservative,
            CleanupPresetCatalog.NameFor(CleanupPresetCatalog.SelectionFor(CleanupPreset.Conservative)));

        Assert.Equal(
            CleanupPreset.Advanced,
            CleanupPresetCatalog.NameFor(CleanupPresetCatalog.SelectionFor(CleanupPreset.Advanced)));
    }

    [Fact]
    public void A_selection_that_matches_no_preset_is_custom()
    {
        Assert.Equal(
            CleanupPreset.Custom,
            CleanupPresetCatalog.NameFor(
            [
                MemoryOperation.StandbyList,
                MemoryOperation.RegistryCache,
            ]));
    }

    [Fact]
    public void The_order_the_selection_is_given_in_does_not_change_its_name()
    {
        var reversed = CleanupPresetCatalog.SelectionFor(CleanupPreset.Advanced).Reverse();

        Assert.Equal(CleanupPreset.Advanced, CleanupPresetCatalog.NameFor(reversed));
    }
}
