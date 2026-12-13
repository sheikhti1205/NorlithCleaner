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
        Assert.Equal(100, settings.OpacityPercent);
        Assert.Null(settings.DisplayDeviceName);
        Assert.Empty(settings.ExcludedApps);
    }

    [Theory]
    [InlineData(20, 60)]
    [InlineData(59, 60)]
    [InlineData(60, 60)]
    [InlineData(80, 80)]
    [InlineData(100, 100)]
    [InlineData(101, 100)]
    [InlineData(400, 100)]
    public void Opacity_is_clamped_to_a_readable_range(int given, int expected)
    {
        var settings = new RailSettings { OpacityPercent = given };

        Assert.Equal(expected, settings.Sanitized().OpacityPercent);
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
            OpacityPercent = 90,
            DisplayDeviceName = "DISPLAY1",
        };

        var sanitized = settings.Sanitized();

        Assert.True(sanitized.Enabled);
        Assert.True(sanitized.AutoHide);
        Assert.Equal(RailEdge.Top, sanitized.Edge);
        Assert.Equal(RailMode.Overlay, sanitized.Mode);
        Assert.True(sanitized.FullEdge);
        Assert.True(sanitized.HideInFullscreen);
        Assert.Equal(90, sanitized.OpacityPercent);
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
        Assert.False(sanitized.RetreatsAllowed);
    }

    [Fact]
    public void A_floating_rail_may_step_out_of_the_way()
    {
        Assert.True(new RailSettings { Mode = RailMode.Overlay }.RetreatsAllowed);
        Assert.True(new RailSettings().RetreatsAllowed);
    }
}
