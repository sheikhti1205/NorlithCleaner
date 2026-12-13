using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailGeometryTests
{
    private static readonly RailMonitorArea WorkArea =
        new(@"\\.\DISPLAY1", 0, 0, 1920, 1040, 1d);

    [Fact]
    public void A_left_rail_is_flush_left_and_centred_on_the_height()
    {
        var layout = RailGeometry.Collapse(RailEdge.Left, false, WorkArea, 5);

        Assert.Equal(0, layout.X);
        Assert.Equal(56, layout.Width);
        Assert.Equal(322, layout.Height);
        Assert.Equal(359, layout.Y);
        Assert.False(layout.Expanded);
        Assert.Equal(1d, layout.Scale);
    }

    [Fact]
    public void A_right_rail_is_flush_right_when_collapsed_and_when_open()
    {
        var collapsed = RailGeometry.Collapse(RailEdge.Right, false, WorkArea, 5);
        var expanded = RailGeometry.Expand(RailEdge.Right, false, WorkArea, 5);

        Assert.Equal(1920 - 56, collapsed.X);
        Assert.Equal(1920 - 302, expanded.X);
        Assert.Equal(302, expanded.Width);
        Assert.True(expanded.Expanded);
    }

    [Fact]
    public void A_top_rail_spans_the_work_area()
    {
        var collapsed = RailGeometry.Collapse(RailEdge.Top, false, WorkArea, 5);
        var expanded = RailGeometry.Expand(RailEdge.Top, false, WorkArea, 5);

        Assert.Equal(0, collapsed.X);
        Assert.Equal(0, collapsed.Y);
        Assert.Equal(1920, collapsed.Width);
        Assert.Equal(52, collapsed.Height);
        Assert.Equal(258, expanded.Height);
        Assert.Equal(1920, expanded.Width);
        Assert.Equal(0, expanded.Y);
    }

    [Fact]
    public void A_top_rail_ignores_the_full_edge_setting()
    {
        var withoutFullEdge = RailGeometry.Collapse(RailEdge.Top, false, WorkArea, 5);
        var withFullEdge = RailGeometry.Collapse(RailEdge.Top, true, WorkArea, 5);

        Assert.Equal(withoutFullEdge, withFullEdge);
    }

    [Fact]
    public void A_full_edge_side_rail_runs_the_whole_height()
    {
        var layout = RailGeometry.Collapse(RailEdge.Left, true, WorkArea, 5);

        Assert.Equal(1040, layout.Height);
        Assert.Equal(0, layout.Y);
    }

    [Fact]
    public void A_scale_of_two_doubles_every_measurement()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 3840, 2080, 2d);

        var collapsed = RailGeometry.Collapse(RailEdge.Left, false, area, 1);
        var expanded = RailGeometry.Expand(RailEdge.Left, false, area, 1);
        var first = RailGeometry.CardBounds(expanded, area, 0);
        var second = RailGeometry.CardBounds(expanded, area, 1);

        Assert.Equal(112, collapsed.Width);
        Assert.Equal(148, collapsed.Height);
        Assert.Equal(604, expanded.Width);
        Assert.Equal(124, second.Y - first.Y);
    }

    [Fact]
    public void A_card_sits_beside_its_gauge_in_a_left_rail()
    {
        var expanded = RailGeometry.Expand(RailEdge.Left, false, WorkArea, 5);
        var card = RailGeometry.CardBounds(expanded, WorkArea, 0);

        Assert.Equal(expanded.X + 62, card.X);
        Assert.Equal(expanded.Y + 6, card.Y);
        Assert.Equal(240, card.Width);
        Assert.Equal(200, card.Height);
        Assert.False(card.Expanded);
        Assert.Equal(1d, card.Scale);
    }

    [Fact]
    public void A_card_on_a_right_rail_sits_before_the_strip()
    {
        var expanded = RailGeometry.Expand(RailEdge.Right, false, WorkArea, 5);
        var card = RailGeometry.CardBounds(expanded, WorkArea, 0);

        // The strip is the last 56 of the expanded window, and the card ends one gap before it.
        Assert.Equal(expanded.X, card.X);
        Assert.Equal(expanded.X + expanded.Width - 62, card.X + card.Width);
        Assert.True(card.X + card.Width <= expanded.X + expanded.Width - 62);
    }

    [Fact]
    public void A_card_below_the_last_gauge_is_pushed_back_inside_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 1920, 400, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Left, false, area, 5);

        var card = RailGeometry.CardBounds(expanded, area, 3);

        Assert.Equal(400 - 200, card.Y);
        Assert.True(card.Y + card.Height <= 400);
        Assert.True(card.Y >= 0);
    }

    [Fact]
    public void A_card_of_its_own_height_takes_the_height_it_was_given()
    {
        var expanded = RailGeometry.Expand(RailEdge.Left, false, WorkArea, 5);

        var card = RailGeometry.CardBounds(expanded, WorkArea, 0, 148);

        // The card is a window of its own, so the height is the one its content measured and
        // not the fixed 200 the shared window used to make room for.
        Assert.Equal(240, card.Width);
        Assert.Equal(148, card.Height);
    }

    [Fact]
    public void A_tall_card_near_the_bottom_is_pushed_back_inside_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 1920, 400, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Left, false, area, 5);

        var card = RailGeometry.CardBounds(expanded, area, 3, 260);

        Assert.Equal(400 - 260, card.Y);
        Assert.True(card.Y >= 0);
        Assert.True(card.Y + card.Height <= 400);
    }

    [Fact]
    public void A_card_on_the_top_edge_hangs_below_the_rail()
    {
        var expanded = RailGeometry.Expand(RailEdge.Top, false, WorkArea, 5);

        var card = RailGeometry.CardBounds(expanded, WorkArea, 0);

        Assert.Equal(6, card.X);
        Assert.Equal(52 + 6, card.Y);
        Assert.Equal(240, card.Width);
        Assert.Equal(200, card.Height);
    }

    [Fact]
    public void A_card_near_the_right_end_of_a_top_rail_is_clamped_inside_the_work_area()
    {
        var expanded = RailGeometry.Expand(RailEdge.Top, false, WorkArea, 5);

        var card = RailGeometry.CardBounds(expanded, WorkArea, 24);

        Assert.Equal(1920 - 240, card.X);
        Assert.True(card.X + card.Width <= 1920);
    }

    [Fact]
    public void A_grant_that_matches_the_strip_is_accepted()
    {
        var strip = RailGeometry.Collapse(RailEdge.Right, false, WorkArea, 5);

        Assert.True(RailGeometry.Covers(
            strip,
            strip.X,
            strip.Y,
            strip.X + strip.Width,
            strip.Y + strip.Height));
    }

    [Fact]
    public void A_grant_a_pixel_short_is_still_accepted()
    {
        // A scaled display can land a fraction of a pixel out, which is rounding, not a
        // refusal. Anything bigger is a real shortfall.
        var strip = RailGeometry.Collapse(RailEdge.Right, false, WorkArea, 5);

        Assert.True(RailGeometry.Covers(
            strip,
            strip.X,
            strip.Y,
            strip.X + strip.Width - 1,
            strip.Y + strip.Height - 1));
    }

    [Fact]
    public void A_grant_short_of_the_strip_is_refused()
    {
        var strip = RailGeometry.Collapse(RailEdge.Right, false, WorkArea, 5);

        Assert.False(RailGeometry.Covers(
            strip,
            strip.X,
            strip.Y,
            strip.X + strip.Width - 2,
            strip.Y + strip.Height));
    }

    [Fact]
    public void A_grant_shifted_off_the_strip_is_refused()
    {
        // The taskbar moving to the rail's own edge shortens the shell's answer, and a strip
        // of the right size in the wrong place covers something else.
        var strip = RailGeometry.Collapse(RailEdge.Left, true, WorkArea, 5);

        Assert.False(RailGeometry.Covers(
            strip,
            strip.X,
            strip.Y + 48,
            strip.X + strip.Width,
            strip.Y + strip.Height + 48));
    }

    [Fact]
    public void A_grant_larger_than_the_strip_is_accepted()
    {
        var strip = RailGeometry.Collapse(RailEdge.Top, false, WorkArea, 5);

        Assert.True(RailGeometry.Covers(
            strip,
            strip.X - 40,
            strip.Y - 40,
            strip.X + strip.Width + 40,
            strip.Y + strip.Height + 40));
    }
}
