using NorlithCleaner.Core.Monitoring;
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

    [Fact]
    public async Task An_older_file_with_no_rail_block_keeps_the_default_rail_without_a_warning()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            { "operations": ["StandbyList"], "runAtLogon": false }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.False(result.Settings.Rail.Enabled);
        Assert.Equal(RailEdge.Right, result.Settings.Rail.Edge);
        Assert.Equal(RailMode.Overlay, result.Settings.Rail.Mode);
        Assert.True(result.Settings.Rail.HideInFullscreen);
        Assert.Empty(result.Settings.Rail.ExcludedApps);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task The_rail_settings_survive_a_save_and_a_load()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(CleanerSettings.Default with
        {
            Rail = new RailSettings
            {
                Enabled = true,
                AutoHide = true,
                Edge = RailEdge.Top,
                Mode = RailMode.Overlay,
                FullEdge = true,
                DisplayDeviceName = @"\\.\DISPLAY2",
                ExcludedApps = ["Code.exe"],
            },
        });

        var result = await store.LoadAsync();

        Assert.True(result.Settings.Rail.Enabled);
        Assert.True(result.Settings.Rail.AutoHide);
        Assert.Equal(RailEdge.Top, result.Settings.Rail.Edge);
        Assert.Equal(RailMode.Overlay, result.Settings.Rail.Mode);
        Assert.True(result.Settings.Rail.FullEdge);
        Assert.True(result.Settings.Rail.HideInFullscreen);
        Assert.Equal(@"\\.\DISPLAY2", result.Settings.Rail.DisplayDeviceName);
        Assert.Equal(["Code.exe"], result.Settings.Rail.ExcludedApps);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task An_unknown_rail_edge_is_corrected_on_load()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "edge": "bottom" }
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.Equal(RailEdge.Right, result.Settings.Rail.Edge);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_file_that_still_carries_the_old_opacity_setting_loads_and_is_written_without_it()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "enabled": true, "opacityPercent": 70 }
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        // Nothing is see-through any more, so the setting is gone. A file written by a
        // version that still had it is a normal file: it loads, and the next save drops it.
        Assert.True(result.Settings.Rail.Enabled);
        Assert.Null(result.Warning);

        await store.SaveAsync(result.Settings);

        var written = await File.ReadAllTextAsync(_file);

        Assert.DoesNotContain("opacityPercent", written);
    }

    [Fact]
    public async Task A_rail_block_without_hide_in_fullscreen_still_hides_in_fullscreen()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "enabled": true, "edge": "Top" }
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.True(result.Settings.Rail.Enabled);
        Assert.Equal(RailEdge.Top, result.Settings.Rail.Edge);
        Assert.True(result.Settings.Rail.HideInFullscreen);
    }

    [Fact]
    public async Task An_explicit_hide_in_fullscreen_false_is_kept()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "hideInFullscreen": false }
            }
            """);

        var store = new JsonSettingsStore(_file);
        var result = await store.LoadAsync();

        Assert.False(result.Settings.Rail.HideInFullscreen);
    }

    [Fact]
    public async Task The_compact_block_survives_a_save_and_a_load()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(CleanerSettings.Default with
        {
            Rail = new RailSettings
            {
                Enabled = true,
                Compact = new RailCompactSettings
                {
                    Density = RailDensity.Large,
                    VisibleItemCount = 2,
                    Order =
                    [
                        RailItem.Disk,
                        RailItem.Cpu,
                        RailItem.Gpu,
                        RailItem.Memory,
                        RailItem.Battery,
                    ],
                    EnabledItems = [RailItem.Cpu, RailItem.Disk],
                    PositionPercent = 83,
                    HandleWidthDips = 18,
                    HandleHeightDips = 44,
                    RevealDelayMs = 1_500,
                    AutoHideDelayMs = 0,
                    CardCloseDelayMs = 250,
                    ShowHideButton = false,
                },
            },
        });

        var result = await store.LoadAsync();
        var compact = result.Settings.Rail.Compact;

        Assert.Equal(RailDensity.Large, compact.Density);
        Assert.Equal(2, compact.VisibleItemCount);
        Assert.Equal(
            [RailItem.Disk, RailItem.Cpu, RailItem.Gpu, RailItem.Memory, RailItem.Battery],
            compact.Order);
        Assert.Equal([RailItem.Cpu, RailItem.Disk], compact.EnabledItems);
        Assert.Equal(83, compact.PositionPercent);
        Assert.Equal(18, compact.HandleWidthDips);
        Assert.Equal(44, compact.HandleHeightDips);
        Assert.Equal(1_500, compact.RevealDelayMs);
        Assert.Equal(0, compact.AutoHideDelayMs);
        Assert.Equal(250, compact.CardCloseDelayMs);
        Assert.False(compact.ShowHideButton);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_file_without_a_compact_block_keeps_its_rail_and_gains_the_defaults()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": {
                "enabled": true,
                "edge": "Right",
                "mode": "Dock",
                "fullEdge": true,
                "hideInFullscreen": false,
                "displayDeviceName": "\\\\.\\DISPLAY2",
                "excludedApps": ["Code.exe"]
              }
            }
            """);

        var before = await File.ReadAllTextAsync(_file);
        var result = await new JsonSettingsStore(_file).LoadAsync();
        var rail = result.Settings.Rail;

        Assert.True(rail.Enabled);
        Assert.Equal(RailMode.Dock, rail.Mode);
        Assert.True(rail.FullEdge);
        Assert.False(rail.HideInFullscreen);
        Assert.Equal(@"\\.\DISPLAY2", rail.DisplayDeviceName);
        Assert.Equal(["Code.exe"], rail.ExcludedApps);
        Assert.Equal(3, rail.Compact.VisibleItemCount);
        Assert.Equal(3_000, rail.Compact.RevealDelayMs);
        Assert.Null(result.Warning);

        // Reading a file is not a reason to rewrite it.
        Assert.Equal(before, await File.ReadAllTextAsync(_file));
    }

    [Fact]
    public async Task Invalid_compact_members_are_corrected_independently()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": {
                "compact": {
                  "handleWidthDips": "wide",
                  "visibleItemCount": 99,
                  "positionPercent": 83,
                  "showHideButton": false,
                  "order": ["Cpu", "Cpu", "Bogus", "Disk"],
                  "enabledItems": ["Battery"]
                }
              }
            }
            """);

        var result = await new JsonSettingsStore(_file).LoadAsync();
        var compact = result.Settings.Rail.Compact;

        Assert.Equal(14, compact.HandleWidthDips);
        Assert.Equal(3, compact.VisibleItemCount);
        Assert.Equal(83, compact.PositionPercent);
        Assert.False(compact.ShowHideButton);
        Assert.Equal(
            [RailItem.Cpu, RailItem.Disk, RailItem.Gpu, RailItem.Memory, RailItem.Battery],
            compact.Order);
        Assert.Equal([RailItem.Battery, RailItem.Memory], compact.EnabledItems);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_wrongly_typed_compact_block_leaves_the_defaults()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": {
                "edge": "Left",
                "compact": "wide"
              }
            }
            """);

        var result = await new JsonSettingsStore(_file).LoadAsync();

        Assert.Equal(RailEdge.Left, result.Settings.Rail.Edge);
        Assert.Equal(RailDensity.Compact, result.Settings.Rail.Compact.Density);
        Assert.Equal(3, result.Settings.Rail.Compact.VisibleItemCount);
        Assert.True(result.Settings.Rail.Compact.ShowHideButton);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_numeric_density_name_is_refused()
    {
        // Enum.TryParse would read "2" as Large. The file format is the names, so a number
        // is a file written by something that guessed, and it falls back instead.
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "compact": { "density": "2" } }
            }
            """);

        var result = await new JsonSettingsStore(_file).LoadAsync();

        Assert.Equal(RailDensity.Compact, result.Settings.Rail.Compact.Density);
    }

    [Fact]
    public async Task The_rail_colours_survive_a_save_and_a_load()
    {
        var store = new JsonSettingsStore(_file);

        await store.SaveAsync(CleanerSettings.Default with
        {
            Rail = new RailSettings
            {
                Appearance = new RailAppearanceSettings
                {
                    Preset = RailColorPreset.Distinct,
                    Gpu = "#A855F7",
                    Battery = "#15803D",
                },
            },
        });

        var result = await store.LoadAsync();

        Assert.Equal(RailColorPreset.Distinct, result.Settings.Rail.Appearance.Preset);
        Assert.Equal("#A855F7", result.Settings.Rail.Appearance.Gpu);
        Assert.Equal("#15803D", result.Settings.Rail.Appearance.Battery);
        Assert.Null(result.Settings.Rail.Appearance.Cpu);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_malformed_rail_colour_is_dropped_and_the_others_are_kept()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": {
                "appearance": {
                  "preset": "Distinct",
                  "cpu": "blue",
                  "memory": "#0d9488",
                  "disk": "#B45309FF"
                }
              }
            }
            """);

        var result = await new JsonSettingsStore(_file).LoadAsync();

        Assert.Equal(RailColorPreset.Distinct, result.Settings.Rail.Appearance.Preset);
        Assert.Null(result.Settings.Rail.Appearance.Cpu);
        Assert.Equal("#0D9488", result.Settings.Rail.Appearance.Memory);
        Assert.Null(result.Settings.Rail.Appearance.Disk);
        Assert.Null(result.Warning);
    }

    [Fact]
    public async Task A_colour_block_that_is_not_an_object_is_the_default_appearance()
    {
        Directory.CreateDirectory(_directory);
        await File.WriteAllTextAsync(
            _file,
            """
            {
              "operations": ["StandbyList"],
              "rail": { "appearance": "distinct" }
            }
            """);

        var result = await new JsonSettingsStore(_file).LoadAsync();

        Assert.Equal(RailAppearanceSettings.Default, result.Settings.Rail.Appearance);
        Assert.Null(result.Warning);
    }
}
