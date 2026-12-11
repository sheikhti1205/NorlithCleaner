using NorlithCleaner.Core.Import;
using NorlithCleaner.Core.Operations;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class LegacySettingsImportTests
{
    [Fact]
    public void Nothing_is_offered_when_the_other_program_was_never_installed()
    {
        var source = new FakeSource(exists: false);

        Assert.False(LegacySettingsImport.TryRead(source, out var preview));
        Assert.Null(preview);
    }

    [Fact]
    public void Nothing_is_offered_when_the_other_program_has_no_selection()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 0));

        Assert.False(LegacySettingsImport.TryRead(source, out _));
    }

    [Fact]
    public void Every_flag_maps_to_the_operation_it_names()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 1 | 2 | 4 | 8 | 16 | 64 | 128));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal(
            [
                MemoryOperation.StandbyList,
                MemoryOperation.WorkingSets,
                MemoryOperation.ModifiedPageList,
                MemoryOperation.CombinedPageList,
                MemoryOperation.RegistryCache,
                MemoryOperation.ModifiedFileCache,
                MemoryOperation.SystemFileCache,
            ],
            preview.Operations);
    }

    [Fact]
    public void The_low_priority_flag_is_dropped_when_the_full_standby_list_is_also_selected()
    {
        // 16 is the full standby list, 32 the low-priority one. Purging everything and then
        // purging what is left of the low-priority list is one purge and one no-op.
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 16 | 32));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal([MemoryOperation.StandbyList], preview.Operations);
    }

    [Fact]
    public void The_low_priority_flag_alone_is_kept()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 32));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal([MemoryOperation.LowPriorityStandbyList], preview.Operations);
    }

    [Fact]
    public void A_flag_this_build_does_not_know_is_ignored_rather_than_failing_the_import()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 32 | 4096));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal([MemoryOperation.LowPriorityStandbyList], preview.Operations);
    }

    [Fact]
    public void Starting_with_windows_is_carried_over()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 32),
            (LegacySettingsImport.RunOnStartupValueName, 1));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.True(preview.RunAtLogon);
    }

    [Fact]
    public void A_value_stored_as_text_is_still_read()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, "32"),
            (LegacySettingsImport.RunOnStartupValueName, "1"));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal([MemoryOperation.LowPriorityStandbyList], preview.Operations);
        Assert.True(preview.RunAtLogon);
    }

    [Fact]
    public void A_selection_stored_as_flag_names_is_still_read()
    {
        // An older version wrote the enumeration's name rather than its number. A user
        // upgrading from that build should not find the import empty.
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, "StandbyList, RegistryCache"));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.Equal(
            [MemoryOperation.StandbyList, MemoryOperation.RegistryCache],
            preview.Operations);
    }

    [Fact]
    public void A_switch_stored_as_a_truth_word_is_still_read()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 32),
            (LegacySettingsImport.RunOnStartupValueName, "True"));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.True(preview.RunAtLogon);
    }

    [Fact]
    public void The_settings_that_have_no_equivalent_here_are_named()
    {
        var source = new FakeSource(
            exists: true,
            (LegacySettingsImport.MemoryAreasValueName, 32));

        Assert.True(LegacySettingsImport.TryRead(source, out var preview));
        Assert.NotNull(preview);
        Assert.NotEmpty(preview.NotCarriedOver);
        Assert.Contains(
            preview.NotCarriedOver,
            item => item.Contains("exclusion list", StringComparison.Ordinal));
    }

    private sealed class FakeSource : ILegacySettingsSource
    {
        private readonly Dictionary<string, object?> _values;

        public FakeSource(bool exists, params (string Name, object? Value)[] values)
        {
            Exists = exists;
            _values = values.ToDictionary(pair => pair.Name, pair => pair.Value, StringComparer.Ordinal);
        }

        public bool Exists { get; }

        public bool TryGetValue(string name, out object? value) => _values.TryGetValue(name, out value);
    }
}
