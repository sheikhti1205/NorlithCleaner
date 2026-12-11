using NorlithCleaner.Core.Operations;
using NorlithCleaner.Core.Settings;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class JsonSettingsStoreTests : IDisposable
{
    private readonly string _directory;
    private readonly string _file;

    public JsonSettingsStoreTests()
    {
        _directory = Path.Combine(Path.GetTempPath(), "norlith-tests-" + Guid.NewGuid().ToString("N"));
        _file = Path.Combine(_directory, "settings.json");
    }

    public void Dispose()
    {
        if (Directory.Exists(_directory))
        {
            Directory.Delete(_directory, recursive: true);
        }
    }

    [Fact]
    public async Task A_missing_file_gives_the_defaults_without_a_warning()
    {
        var store = new JsonSettingsStore(_file);

        var result = await store.LoadAsync();

        Assert.Equal(CleanerSettings.Default.Operations, result.Settings.Operations);
        Assert.False(result.Settings.RunAtLogon);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task Settings_survive_a_save_and_a_load()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(new CleanerSettings
        {
            Operations =
            [
                MemoryOperation.WorkingSets,
                MemoryOperation.LowPriorityStandbyList,
            ],
            RunAtLogon = true,
            Theme = AppTheme.Dark,
            CloseToTray = true,
        });

        var result = await store.LoadAsync();

        Assert.Equal(
            [MemoryOperation.LowPriorityStandbyList, MemoryOperation.WorkingSets],
            result.Settings.Operations);
        Assert.True(result.Settings.RunAtLogon);
        Assert.Equal(AppTheme.Dark, result.Settings.Theme);
        Assert.True(result.Settings.CloseToTray);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task Operations_are_written_by_name_so_the_order_of_the_enum_cannot_change_their_meaning()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(new CleanerSettings
        {
            Operations = [MemoryOperation.LowPriorityStandbyList],
            RunAtLogon = false,
            Theme = AppTheme.System,
        });

        var json = await File.ReadAllTextAsync(_file);

        Assert.Contains("\"LowPriorityStandbyList\"", json, StringComparison.Ordinal);
        Assert.DoesNotContain("\"0\"", json, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_save_leaves_no_temporary_file_behind()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(CleanerSettings.Default);

        Assert.True(File.Exists(_file));
        Assert.False(File.Exists(_file + ".tmp"));
    }

    [Fact]
    public async Task A_broken_file_gives_the_defaults_and_a_warning()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(_file, "{ this is not json");

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(CleanerSettings.Default.Operations, result.Settings.Operations);
        Assert.NotNull(result.Warning);
    }

    [Fact]
    public async Task An_operation_this_version_does_not_know_is_ignored_and_the_rest_are_kept()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "version": 1,
              "operations": ["WorkingSets", "PurgeEverything", "SystemFileCache"],
              "runAtLogon": false
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(
            [MemoryOperation.WorkingSets, MemoryOperation.SystemFileCache],
            result.Settings.Operations);
        Assert.NotNull(result.Warning);
        Assert.Contains("PurgeEverything", result.Warning, StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_file_with_no_usable_operations_falls_back_to_the_default_selection()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            { "version": 1, "operations": [], "runAtLogon": true }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(CleanerSettings.Default.Operations, result.Settings.Operations);
        Assert.True(result.Settings.RunAtLogon);
        Assert.NotNull(result.Warning);
    }

    [Fact]
    public async Task An_unknown_theme_falls_back_to_following_the_system()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            { "operations": ["StandbyList"], "theme": "Midnight" }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(AppTheme.System, result.Settings.Theme);
    }

    [Fact]
    public async Task A_hand_edited_file_may_carry_comments_and_trailing_commas()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              // Which operations the button runs.
              "operations": ["StandbyList",],
              "runAtLogon": false,
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal([MemoryOperation.StandbyList], result.Settings.Operations);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_repeated_operation_is_stored_once()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            { "operations": ["StandbyList", "StandbyList"], "runAtLogon": false }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal([MemoryOperation.StandbyList], result.Settings.Operations);
    }

    [Fact]
    public async Task An_empty_file_gives_the_defaults_without_a_warning()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(_file, "   ");

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(CleanerSettings.Default.Operations, result.Settings.Operations);
        Assert.Null(result.Warning);
    }
}
