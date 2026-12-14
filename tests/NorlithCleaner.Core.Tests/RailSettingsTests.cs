using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailSettingsTests
{
    [Fact]
    public void Default_is_an_off_rail_on_the_right_drawn_as_an_overlay()
    {
        var settings = RailSettings.Default;

        Assert.False(settings.Enabled);
        Assert.False(settings.AutoHide);
        Assert.Equal(RailEdge.Right, settings.Edge);
        Assert.Equal(RailMode.Overlay, settings.Mode);
        Assert.False(settings.FullEdge);
        Assert.True(settings.HideInFullscreen);
        Assert.Null(settings.DisplayDeviceName);
        Assert.Empty(settings.ExcludedApps);
    }

    [Fact]
    public void An_edge_number_outside_the_enum_becomes_the_right_edge()
    {
        var settings = new RailSettings { Edge = (RailEdge)99 };

        Assert.Equal(RailEdge.Right, settings.Sanitized().Edge);
    }

    [Fact]
    public void A_mode_number_outside_the_enum_becomes_overlay()
    {
        var settings = new RailSettings { Mode = (RailMode)42 };

        Assert.Equal(RailMode.Overlay, settings.Sanitized().Mode);
    }

    [Fact]
    public void Exclusions_are_trimmed_and_blank_entries_are_dropped()
    {
        var settings = new RailSettings
        {
            ExcludedApps = [" Code.exe ", "   ", "Game.exe"],
        };

        Assert.Equal(["Code.exe", "Game.exe"], settings.Sanitized().ExcludedApps);
    }

    [Fact]
    public void Duplicate_exclusions_are_removed_ignoring_case_and_the_first_spelling_is_kept()
    {
        var settings = new RailSettings
        {
            ExcludedApps = ["Code.exe", "code.EXE", "CODE.EXE"],
        };

        Assert.Equal(["Code.exe"], settings.Sanitized().ExcludedApps);
    }

    [Fact]
    public void No_more_than_one_hundred_exclusions_are_kept()
    {
        var names = Enumerable.Range(0, 150).Select(index => "app" + index + ".exe").ToList();

        var sanitized = new RailSettings { ExcludedApps = names }.Sanitized();

        Assert.Equal(100, sanitized.ExcludedApps.Count);
        Assert.Equal("app0.exe", sanitized.ExcludedApps[0]);
        Assert.Equal("app99.exe", sanitized.ExcludedApps[99]);
    }

    [Fact]
    public void A_long_exclusion_is_cut_at_two_hundred_and_sixty_characters()
    {
        var longName = new string('a', 300) + ".exe";

        var sanitized = new RailSettings { ExcludedApps = [longName] }.Sanitized();

        var entry = Assert.Single(sanitized.ExcludedApps);
        Assert.Equal(260, entry.Length);
    }

    [Fact]
    public void Sanitizing_copies_the_exclusion_list_instead_of_reusing_it()
    {
        var given = new List<string> { "Code.exe" };

        var sanitized = new RailSettings { ExcludedApps = given }.Sanitized();

        Assert.NotSame(given, sanitized.ExcludedApps);
        Assert.Equal(["Code.exe"], sanitized.ExcludedApps);
    }

    [Theory]
    [InlineData("  DISPLAY2  ", "DISPLAY2")]
    [InlineData("DISPLAY1", "DISPLAY1")]
    [InlineData("   ", null)]
    [InlineData(null, null)]
    public void The_display_name_is_trimmed_and_a_blank_one_becomes_null(
        string? given,
        string? expected)
    {
        var settings = new RailSettings { DisplayDeviceName = given };

        Assert.Equal(expected, settings.Sanitized().DisplayDeviceName);
    }

    [Fact]
    public void Values_outside_the_rules_pass_through_unchanged()
    {
        var settings = new RailSettings
        {
            Enabled = true,
            AutoHide = true,
            Edge = RailEdge.Top,
            Mode = RailMode.Overlay,
            FullEdge = true,
            HideInFullscreen = true,
            DisplayDeviceName = "DISPLAY1",
        };

        var sanitized = settings.Sanitized();

        Assert.True(sanitized.Enabled);
        Assert.True(sanitized.AutoHide);
        Assert.Equal(RailEdge.Top, sanitized.Edge);
        Assert.Equal(RailMode.Overlay, sanitized.Mode);
        Assert.True(sanitized.FullEdge);
        Assert.True(sanitized.HideInFullscreen);
        Assert.Equal("DISPLAY1", sanitized.DisplayDeviceName);
    }

    [Fact]
    public void A_reserved_rail_keeps_the_retreat_switches_the_user_stored()
    {
        var settings = new RailSettings
        {
            Mode = RailMode.Dock,
            AutoHide = true,
            HideInFullscreen = true,
        };

        var sanitized = settings.Sanitized();

        Assert.Equal(RailMode.Dock, sanitized.Mode);

        // The rail does not shrink or hide while its strip is reserved, but that is a rule
        // applied where the rail runs, not a rewrite of what the user chose: returning to a
        // floating rail must bring both switches back as they were.
        Assert.True(sanitized.AutoHide);
        Assert.True(sanitized.HideInFullscreen);
    }

    [Fact]
    public void The_compact_block_defaults_to_three_compact_rows_in_the_documented_order()
    {
        var compact = RailSettings.Default.Compact;

        Assert.Equal(RailDensity.Compact, compact.Density);
        Assert.Equal(3, compact.VisibleItemCount);
        Assert.Equal(
            [RailItem.Cpu, RailItem.Gpu, RailItem.Memory, RailItem.Disk, RailItem.Battery],
            compact.Order);
        Assert.Equal(compact.Order, compact.EnabledItems);
        Assert.Equal(50, compact.PositionPercent);
        Assert.Equal(14, compact.HandleWidthDips);
        Assert.Equal(36, compact.HandleHeightDips);
        Assert.Equal(3_000, compact.RevealDelayMs);
        Assert.Equal(4_000, compact.AutoHideDelayMs);
        Assert.Equal(400, compact.CardCloseDelayMs);
        Assert.True(compact.ShowHideButton);
    }

    [Fact]
    public void Sanitizing_the_rail_sanitizes_its_compact_block()
    {
        var settings = new RailSettings
        {
            Compact = new RailCompactSettings { VisibleItemCount = 40 },
        };

        Assert.Equal(3, settings.Sanitized().Compact.VisibleItemCount);
    }

    [Fact]
    public void A_visible_count_outside_one_to_three_is_clamped()
    {
        Assert.Equal(3, new RailCompactSettings { VisibleItemCount = 99 }.Sanitized().VisibleItemCount);
        Assert.Equal(1, new RailCompactSettings { VisibleItemCount = 0 }.Sanitized().VisibleItemCount);
        Assert.Equal(1, new RailCompactSettings { VisibleItemCount = -4 }.Sanitized().VisibleItemCount);
    }

    [Fact]
    public void An_unknown_density_becomes_compact()
    {
        var compact = new RailCompactSettings { Density = (RailDensity)9 }.Sanitized();

        Assert.Equal(RailDensity.Compact, compact.Density);
    }

    [Fact]
    public void Timing_and_handle_limits_are_enforced()
    {
        var compact = new RailCompactSettings
        {
            RevealDelayMs = 10,
            AutoHideDelayMs = 60_000,
            CardCloseDelayMs = 5,
            HandleWidthDips = 2,
            HandleHeightDips = 400,
            PositionPercent = 140,
        }.Sanitized();

        Assert.Equal(500, compact.RevealDelayMs);
        Assert.Equal(10_000, compact.AutoHideDelayMs);
        Assert.Equal(200, compact.CardCloseDelayMs);
        Assert.Equal(10, compact.HandleWidthDips);
        Assert.Equal(56, compact.HandleHeightDips);
        Assert.Equal(100, compact.PositionPercent);
    }

    [Fact]
    public void A_battery_on_its_own_does_not_keep_a_strip_without_memory()
    {
        var compact = new RailCompactSettings { EnabledItems = [RailItem.Battery] }.Sanitized();

        Assert.Equal([RailItem.Battery, RailItem.Memory], compact.EnabledItems);
    }

    [Fact]
    public void An_empty_enabled_list_gains_memory_and_nothing_else()
    {
        var compact = new RailCompactSettings { EnabledItems = [] }.Sanitized();

        Assert.Equal([RailItem.Memory], compact.EnabledItems);
    }

    [Fact]
    public void An_order_that_names_some_readings_gains_the_rest_in_default_order()
    {
        var compact = new RailCompactSettings
        {
            Order = [RailItem.Disk, RailItem.Disk, (RailItem)99, RailItem.Cpu],
        }.Sanitized();

        Assert.Equal(
            [RailItem.Disk, RailItem.Cpu, RailItem.Gpu, RailItem.Memory, RailItem.Battery],
            compact.Order);
    }

    [Fact]
    public void The_eligible_readings_follow_the_order_and_skip_a_missing_battery()
    {
        var compact = new RailCompactSettings
        {
            Order = [RailItem.Disk, RailItem.Battery, RailItem.Cpu],
            EnabledItems = [RailItem.Cpu, RailItem.Battery, RailItem.Disk, RailItem.Gpu],
        }.Sanitized();

        // Gpu is enabled but the saved order never mentions it, so it is appended after the
        // named readings. The strip follows the order, not the enabled list's own order.
        Assert.Equal(
            [RailItem.Disk, RailItem.Battery, RailItem.Cpu, RailItem.Gpu],
            compact.GetEligibleItems(batteryPresent: true));
        Assert.Equal(
            [RailItem.Disk, RailItem.Cpu, RailItem.Gpu],
            compact.GetEligibleItems(batteryPresent: false));
    }

    [Fact]
    public void Sanitizing_copies_the_lists_instead_of_reusing_them()
    {
        var enabled = new List<RailItem> { RailItem.Cpu };

        var compact = new RailCompactSettings { EnabledItems = enabled }.Sanitized();

        enabled.Add(RailItem.Disk);

        Assert.Equal([RailItem.Cpu], compact.EnabledItems);
    }

    [Fact]
    public void A_reading_can_be_turned_off_while_another_required_one_stays_on()
    {
        var compact = new RailCompactSettings
        {
            EnabledItems = [RailItem.Cpu, RailItem.Memory],
        }.WithoutItem(RailItem.Cpu);

        Assert.Equal([RailItem.Memory], compact.EnabledItems);
    }

    [Fact]
    public void The_last_required_reading_cannot_be_turned_off()
    {
        var compact = new RailCompactSettings
        {
            EnabledItems = [RailItem.Disk, RailItem.Battery],
        };

        var refused = compact.WithoutItem(RailItem.Disk);

        // The settings come back as they were rather than repaired, so the caller can say why
        // and cannot save a strip whose only row is a battery.
        Assert.Same(compact, refused);
        Assert.Equal([RailItem.Disk, RailItem.Battery], refused.EnabledItems);
    }

    [Fact]
    public void The_battery_can_be_turned_off_while_a_required_reading_stays_on()
    {
        var compact = new RailCompactSettings
        {
            EnabledItems = [RailItem.Memory, RailItem.Battery],
        }.WithoutItem(RailItem.Battery);

        Assert.Equal([RailItem.Memory], compact.EnabledItems);
    }

    [Fact]
    public void Turning_a_reading_on_twice_changes_nothing()
    {
        var compact = new RailCompactSettings { EnabledItems = [RailItem.Cpu] };

        var once = compact.WithItem(RailItem.Disk);
        var twice = once.WithItem(RailItem.Disk);

        Assert.Equal([RailItem.Cpu, RailItem.Disk], once.EnabledItems);
        Assert.Same(once, twice);
    }

    [Fact]
    public void Moving_a_reading_swaps_it_with_its_neighbour()
    {
        var compact = new RailCompactSettings
        {
            Order = [RailItem.Cpu, RailItem.Gpu, RailItem.Memory, RailItem.Disk, RailItem.Battery],
        };

        Assert.Equal(
            [RailItem.Gpu, RailItem.Cpu, RailItem.Memory, RailItem.Disk, RailItem.Battery],
            compact.Moved(RailItem.Cpu, 1).Order);
        Assert.Equal(
            [RailItem.Cpu, RailItem.Memory, RailItem.Gpu, RailItem.Disk, RailItem.Battery],
            compact.Moved(RailItem.Gpu, 1).Order);
        Assert.Equal(
            [RailItem.Cpu, RailItem.Memory, RailItem.Gpu, RailItem.Disk, RailItem.Battery],
            compact.Moved(RailItem.Memory, -1).Order);
    }

    [Fact]
    public void A_reading_at_an_end_of_the_order_stays_where_it_is()
    {
        var compact = new RailCompactSettings();

        Assert.Same(compact, compact.Moved(RailItem.Cpu, -1));
        Assert.Same(compact, compact.Moved(RailItem.Battery, 1));
        Assert.Same(compact, compact.Moved(RailItem.Gpu, 0));
        Assert.Same(compact, compact.Moved(RailItem.Gpu, 9));
    }
}
