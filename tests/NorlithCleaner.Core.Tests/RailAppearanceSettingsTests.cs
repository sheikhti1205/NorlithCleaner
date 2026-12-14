using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailAppearanceSettingsTests
{
    private static readonly RailItem[] EveryItem =
        [RailItem.Cpu, RailItem.Gpu, RailItem.Memory, RailItem.Disk, RailItem.Battery];

    [Fact]
    public void A_rail_starts_on_the_windows_preset_with_nothing_picked()
    {
        var appearance = RailAppearanceSettings.Default;

        Assert.Equal(RailColorPreset.Windows, appearance.Preset);
        Assert.False(appearance.HasOverrides);
        Assert.All(EveryItem, item => Assert.Null(appearance.ColorOf(item)));
    }

    [Fact]
    public void The_distinct_preset_starts_each_reading_from_its_own_colour()
    {
        var appearance = new RailAppearanceSettings { Preset = RailColorPreset.Distinct };

        Assert.Equal("#3B82F6", appearance.SeedOf(RailItem.Cpu)?.ToString());
        Assert.Equal("#A855F7", appearance.SeedOf(RailItem.Gpu)?.ToString());
        Assert.Equal("#0D9488", appearance.SeedOf(RailItem.Memory)?.ToString());
        Assert.Equal("#B45309", appearance.SeedOf(RailItem.Disk)?.ToString());
        Assert.Equal("#15803D", appearance.SeedOf(RailItem.Battery)?.ToString());
    }

    [Fact]
    public void The_windows_preset_has_no_seed_because_the_theme_decides()
    {
        var appearance = new RailAppearanceSettings();

        Assert.Null(appearance.SeedOf(RailItem.Cpu));
        Assert.Null(appearance.SeedOf(RailItem.Battery));
    }

    [Fact]
    public void A_picked_colour_overrides_the_preset_for_that_reading_only()
    {
        var appearance = new RailAppearanceSettings { Preset = RailColorPreset.Distinct }
            .WithColor(RailItem.Gpu, new RailColor(0xFF, 0x00, 0x00));

        Assert.Equal("#FF0000", appearance.SeedOf(RailItem.Gpu)?.ToString());
        Assert.Equal("#3B82F6", appearance.SeedOf(RailItem.Cpu)?.ToString());
        Assert.True(appearance.HasOverrides);
    }

    [Fact]
    public void A_picked_colour_stays_when_the_preset_changes()
    {
        var appearance = new RailAppearanceSettings()
            .WithColor(RailItem.Cpu, new RailColor(0xFF, 0x00, 0x00));

        var switched = appearance with { Preset = RailColorPreset.Distinct };

        // The preset changing does not rewrite what was picked: the two are separate facts,
        // which is what lets the page show a reading as custom.
        Assert.Equal("#FF0000", switched.SeedOf(RailItem.Cpu)?.ToString());
        Assert.Equal("#A855F7", switched.SeedOf(RailItem.Gpu)?.ToString());
        Assert.True(switched.HasOverrides);
    }

    [Fact]
    public void Clearing_a_colour_puts_the_reading_back_on_the_preset()
    {
        var appearance = new RailAppearanceSettings { Preset = RailColorPreset.Distinct }
            .WithColor(RailItem.Disk, new RailColor(0xFF, 0x00, 0x00))
            .WithColor(RailItem.Disk, null);

        Assert.False(appearance.HasOverrides);
        Assert.Equal("#B45309", appearance.SeedOf(RailItem.Disk)?.ToString());
    }

    [Fact]
    public void A_preset_this_version_does_not_know_is_the_windows_one()
    {
        var appearance = new RailAppearanceSettings { Preset = (RailColorPreset)99 }.Sanitized();

        Assert.Equal(RailColorPreset.Windows, appearance.Preset);
    }

    [Fact]
    public void A_colour_that_cannot_be_painted_costs_only_that_reading()
    {
        var appearance = new RailAppearanceSettings
        {
            Preset = RailColorPreset.Distinct,
            Cpu = "not a colour",
            Gpu = "#FF0000",
        }.Sanitized();

        Assert.Null(appearance.Cpu);
        Assert.Equal("#FF0000", appearance.Gpu);
        Assert.Equal("#3B82F6", appearance.SeedOf(RailItem.Cpu)?.ToString());
        Assert.Equal("#FF0000", appearance.SeedOf(RailItem.Gpu)?.ToString());
    }

    [Fact]
    public void A_colour_with_an_alpha_channel_is_not_a_colour()
    {
        var appearance = new RailAppearanceSettings { Memory = "#800D9488" }.Sanitized();

        Assert.Null(appearance.Memory);
    }

    [Fact]
    public void A_lowercase_colour_is_kept_and_written_in_capitals()
    {
        var appearance = new RailAppearanceSettings { Battery = "#15803d" }.Sanitized();

        Assert.Equal("#15803D", appearance.Battery);
    }

    [Fact]
    public void A_colour_padded_by_hand_is_read_after_the_trim()
    {
        var appearance = new RailAppearanceSettings { Disk = "  #b45309  " }.Sanitized();

        Assert.Equal("#B45309", appearance.Disk);
    }

    [Fact]
    public void Resetting_the_rail_colours_clears_every_pick_and_returns_to_windows()
    {
        var picked = new RailAppearanceSettings { Preset = RailColorPreset.Distinct }
            .WithColor(RailItem.Cpu, new RailColor(0x01, 0x02, 0x03))
            .WithColor(RailItem.Battery, new RailColor(0x04, 0x05, 0x06));

        // A full reset is the default block, which is one write and the same value whether it
        // is written by the page or found in a file that has never held a colour.
        var reset = RailAppearanceSettings.Default;

        Assert.True(picked.HasOverrides);
        Assert.False(reset.HasOverrides);
        Assert.Equal(RailColorPreset.Windows, reset.Preset);
        Assert.All(EveryItem, item => Assert.Null(reset.ColorOf(item)));
    }

    [Fact]
    public void Sanitizing_leaves_a_pick_that_is_already_canonical_alone()
    {
        var appearance = new RailAppearanceSettings
        {
            Preset = RailColorPreset.Distinct,
            Cpu = "#3B82F6",
            Battery = "#15803D",
        };

        Assert.Equal(appearance, appearance.Sanitized());
    }
}
