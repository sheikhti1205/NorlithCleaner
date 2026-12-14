using System.Globalization;
using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailColorTests
{
    [Fact]
    public void A_colour_is_read_from_six_hex_digits_behind_a_hash()
    {
        Assert.True(RailColor.TryParse("#3B82F6", out var color));
        Assert.Equal(0x3B, color.Red);
        Assert.Equal(0x82, color.Green);
        Assert.Equal(0xF6, color.Blue);
        Assert.Equal("#3B82F6", color.ToString());
    }

    [Fact]
    public void A_lowercase_colour_is_the_same_colour_and_is_written_in_capitals()
    {
        Assert.True(RailColor.TryParse("#3b82f6", out var color));
        Assert.Equal("#3B82F6", color.ToString());
    }

    [Fact]
    public void Surrounding_space_is_not_part_of_a_colour()
    {
        // The settings file trims a value before it is judged, so the parser itself can be
        // exact: a stray space here is a value the file's trim has not run on yet.
        Assert.False(RailColor.TryParse("  #15803D ", out var color));
        Assert.Equal(default, color);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("3B82F6")]
    [InlineData("#3B82F")]
    [InlineData("#3B82F6FF")]
    [InlineData("#FFF")]
    [InlineData("rgb(59,130,246)")]
    [InlineData("#GG82F6")]
    [InlineData("#3B82F6 ")]
    [InlineData("#3B 2F6")]
    public void A_value_that_is_not_exactly_six_hex_digits_behind_a_hash_is_refused(string? text)
    {
        Assert.False(RailColor.TryParse(text, out var color));
        Assert.Equal(default, color);
    }

    [Fact]
    public void Black_and_white_are_the_ends_of_the_brightness_scale()
    {
        Assert.True(new RailColor(0, 0, 0).Luminance < 1e-9);
        Assert.True(Math.Abs(new RailColor(255, 255, 255).Luminance - 1.0) < 1e-9);
    }

    [Fact]
    public void Black_on_white_is_the_highest_contrast_there_is()
    {
        var black = new RailColor(0, 0, 0);
        var white = new RailColor(255, 255, 255);

        Assert.True(Math.Abs(RailColor.Contrast(black, white) - 21.0) < 1e-9);
        Assert.True(Math.Abs(RailColor.Contrast(black, black) - 1.0) < 1e-9);
    }

    [Fact]
    public void Contrast_does_not_care_which_colour_is_asked_for_first()
    {
        var first = new RailColor(0x3B, 0x82, 0xF6);
        var second = new RailColor(0x20, 0x20, 0x20);

        Assert.True(
            Math.Abs(RailColor.Contrast(first, second) - RailColor.Contrast(second, first)) < 1e-12);
    }

    [Fact]
    public void A_colour_that_already_stands_out_is_left_alone()
    {
        var ink = new RailColor(0xFF, 0xFF, 0xFF);
        var swatch = new RailColor(0x3B, 0x82, 0xF6);

        Assert.Equal(swatch.ToString(), swatch.Lifted(ink, ink, 3.0).ToString());
    }

    [Fact]
    public void A_colour_that_is_too_dark_is_lifted_until_it_passes_the_floor()
    {
        var panel = new RailColor(0x1F, 0x1F, 0x1F);
        var ink = new RailColor(0xEA, 0xEA, 0xEA);
        var swatch = new RailColor(0x10, 0x10, 0x10);

        var lifted = swatch.Lifted(panel, ink, 3.0);

        Assert.True(RailColor.Contrast(lifted, panel) >= 3.0);
        Assert.NotEqual(swatch.ToString(), lifted.ToString());
    }

    [Fact]
    public void A_floor_that_no_mix_can_reach_falls_back_to_the_ink()
    {
        // Twenty-one is black against white and nothing else. A colour that cannot get there
        // is drawn in the theme's own text colour rather than in a shade nobody can see.
        var panel = new RailColor(0x1F, 0x1F, 0x1F);
        var ink = new RailColor(0xEA, 0xEA, 0xEA);

        var lifted = panel.Lifted(panel, ink, 21.0);

        Assert.Equal(ink.ToString(), lifted.ToString());
    }

    [Fact]
    public void Mixing_between_two_colours_moves_by_the_share_asked_for()
    {
        var black = new RailColor(0, 0, 0);
        var white = new RailColor(255, 255, 255);

        Assert.Equal(new RailColor(128, 128, 128), RailColor.Mix(black, white, 0.5));
        Assert.Equal(black, RailColor.Mix(black, white, -1));
        Assert.Equal(white, RailColor.Mix(black, white, 2));
    }

    [Fact]
    public void A_colour_written_back_is_read_back_as_the_same_colour()
    {
        var color = new RailColor(0x0D, 0x94, 0x88);

        Assert.True(RailColor.TryParse(color.ToString(), out var read));
        Assert.Equal(color, read);
    }

    [Fact]
    public void Hex_digits_are_written_without_culture_and_without_a_hash_of_their_own()
    {
        var text = new RailColor(1, 2, 3).ToString();

        Assert.Equal("#010203", text);
        Assert.Equal(text, text.ToUpper(CultureInfo.InvariantCulture));
    }
}
