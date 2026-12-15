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
    public void A_card_on_a_narrow_top_rail_is_narrowed_to_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 180, 140, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Top, false, area, 5);
        var card = RailGeometry.CardBounds(expanded, area, 0, 120, 240);

        Assert.Equal(180, card.Width);
        Assert.Equal(120, card.Height);
        Assert.Equal(0, card.X);
        Assert.InRange(card.Y, 0, 20);
        Assert.True(card.X >= area.X && card.X + card.Width <= area.X + area.Width);
        Assert.True(card.Y >= area.Y && card.Y + card.Height <= area.Y + area.Height);
    }

    [Fact]
    public void A_card_on_a_short_left_rail_stays_inside_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 400, 300, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Left, false, area, 5);
        var card = RailGeometry.CardBounds(expanded, area, 0, 120, 140);

        Assert.Equal(140, card.Width);
        Assert.Equal(62, card.X);
        Assert.Equal(0, card.Y);
        Assert.True(card.X >= area.X && card.X + card.Width <= area.X + area.Width);
        Assert.True(card.Y >= area.Y && card.Y + card.Height <= area.Y + area.Height);
    }

    [Fact]
    public void A_card_on_a_short_right_rail_stays_inside_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 400, 300, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Right, false, area, 5);
        var card = RailGeometry.CardBounds(expanded, area, 0, 120, 140);

        Assert.Equal(140, card.Width);
        Assert.Equal(198, card.X);
        Assert.Equal(0, card.Y);
        Assert.True(card.X >= area.X && card.X + card.Width <= area.X + area.Width);
        Assert.True(card.Y >= area.Y && card.Y + card.Height <= area.Y + area.Height);
    }

    [Fact]
    public void The_legacy_sheet_keeps_its_place_at_normal_width()
    {
        var expanded = RailGeometry.Expand(RailEdge.Top, false, WorkArea, 5);
        var sheet = RailGeometry.SheetBounds(RailEdge.Top, expanded, WorkArea, 96, 200);

        Assert.Equal(6, sheet.X);
        Assert.Equal(58, sheet.Y);
        Assert.Equal(200, sheet.Width);
        Assert.Equal(96, sheet.Height);
    }

    [Fact]
    public void The_legacy_sheet_on_a_narrow_top_rail_is_narrowed_and_inside()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 180, 140, 1d);
        var expanded = RailGeometry.Expand(RailEdge.Top, false, area, 5);
        var sheet = RailGeometry.SheetBounds(RailEdge.Top, expanded, area, 96, 200);

        Assert.Equal(180, sheet.Width);
        Assert.Equal(0, sheet.X);
        Assert.True(sheet.Y >= area.Y && sheet.Y + sheet.Height <= area.Y + area.Height);
    }

    [Fact]
    public void The_legacy_sheet_on_a_narrow_side_rail_stays_inside_the_work_area()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 260, 400, 1d);

        foreach (var edge in new[] { RailEdge.Left, RailEdge.Right })
        {
            var expanded = RailGeometry.Expand(edge, false, area, 5);
            var sheet = RailGeometry.SheetBounds(edge, expanded, area, 96, 200);

            Assert.Equal(200, sheet.Width);
            Assert.True(sheet.X >= area.X && sheet.X + sheet.Width <= area.X + area.Width);
            Assert.True(sheet.Y >= area.Y && sheet.Y + sheet.Height <= area.Y + area.Height);
        }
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

    [Fact]
    public void A_compact_right_rail_is_thirty_eight_by_one_hundred_and_thirty_six()
    {
        var layout = RailGeometry.PlaceSide(
            WorkArea,
            new RailSettings(),
            5,
            1d,
            RailMode.Overlay)!;

        Assert.Equal(1882, layout.Strip.X);
        Assert.Equal(422, layout.Strip.Y);
        Assert.Equal(38, layout.Strip.Width);
        Assert.Equal(136, layout.Strip.Height);
        Assert.Equal(3, layout.VisibleRows);
        Assert.Equal(42, layout.RowPitch);
        Assert.Equal(28, layout.RingDiameter);
        Assert.False(layout.ControlsInward);
    }

    [Fact]
    public void The_viewport_and_the_controls_sit_where_the_strip_and_its_padding_leave_them()
    {
        var layout = RailGeometry.PlaceSide(
            WorkArea,
            new RailSettings(),
            5,
            1d,
            RailMode.Overlay)!;

        Assert.Equal(427, layout.Viewport.Y);
        Assert.Equal(126, layout.Viewport.Height);
        Assert.Equal(1888, layout.Tab.X);
        Assert.Equal(564, layout.Tab.Y);
        Assert.Equal(26, layout.Tab.Width);
        Assert.Equal(24, layout.Tab.Height);
        Assert.Equal(594, layout.Hide!.Y);

        var handle = layout.Handle!;

        Assert.Equal(1894, handle.X);
        Assert.Equal(472, handle.Y);
        Assert.Equal(14, handle.Width);
        Assert.Equal(36, handle.Height);
    }

    [Fact]
    public void A_compact_left_rail_mirrors_the_right_one()
    {
        var layout = RailGeometry.PlaceSide(
            WorkArea,
            new RailSettings { Edge = RailEdge.Left },
            5,
            1d,
            RailMode.Overlay)!;

        Assert.Equal(0, layout.Strip.X);
        Assert.Equal(6, layout.Tab.X);
        Assert.Equal(12, layout.Handle!.X);
    }

    [Fact]
    public void A_compact_rail_doubles_its_measurements_at_two_hundred_percent()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 3840, 2080, 2d);

        var layout = RailGeometry.PlaceSide(area, new RailSettings(), 5, 1d, RailMode.Overlay)!;

        Assert.Equal(3764, layout.Strip.X);
        Assert.Equal(844, layout.Strip.Y);
        Assert.Equal(76, layout.Strip.Width);
        Assert.Equal(272, layout.Strip.Height);
        Assert.Equal(84, layout.RowPitch);
        Assert.Equal(56, layout.RingDiameter);
    }

    [Fact]
    public void The_rail_starts_at_the_work_area_top_and_ends_at_its_bottom()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", -1600, 80, 1600, 900, 1d);

        var atTop = RailGeometry.PlaceSide(
            area,
            new RailSettings { Compact = RailCompactSettings.Default with { PositionPercent = 0 } },
            5,
            1d,
            RailMode.Overlay)!;

        var atBottom = RailGeometry.PlaceSide(
            area,
            new RailSettings { Compact = RailCompactSettings.Default with { PositionPercent = 100 } },
            5,
            1d,
            RailMode.Overlay)!;

        // The whole assembly is the strip, a gap, the tab, a gap and the hide button: 196
        // DIPs of travel, so both endpoints are reachable on a work area of 900.
        Assert.Equal(80, atTop.Strip.Y);

        var bottom = atBottom.Hide!;

        Assert.Equal(980, bottom.Y + bottom.Height);
        Assert.Equal(-38, atBottom.Strip.X);
    }

    [Fact]
    public void A_reserved_rail_is_placed_without_a_handle_or_a_hide_button()
    {
        var layout = RailGeometry.PlaceSide(
            WorkArea,
            new RailSettings { Mode = RailMode.Dock },
            5,
            1d,
            RailMode.Dock)!;

        Assert.Null(layout.Handle);
        Assert.Null(layout.Hide);
        Assert.NotNull(layout.Tab);
        Assert.Equal(3, layout.VisibleRows);
    }

    [Fact]
    public void A_work_area_too_short_for_one_reading_has_no_placement()
    {
        var area = new RailMonitorArea(@"\\.\DISPLAY1", 0, 0, 1920, 40, 1d);

        Assert.Null(RailGeometry.PlaceSide(area, new RailSettings(), 5, 1d, RailMode.Overlay));
    }

    [Fact]
    public void Fewer_readings_than_the_visible_count_shorten_the_strip()
    {
        var layout = RailGeometry.PlaceSide(WorkArea, new RailSettings(), 2, 1d, RailMode.Overlay)!;

        Assert.Equal(2, layout.VisibleRows);
        Assert.Equal(94, layout.Strip.Height);
    }

    [Fact]
    public void Larger_text_grows_the_rows_instead_of_squeezing_them()
    {
        var layout = RailGeometry.PlaceSide(WorkArea, new RailSettings(), 5, 2d, RailMode.Overlay)!;

        Assert.Equal(76, layout.Strip.Width);
        Assert.Equal(272, layout.Strip.Height);
        Assert.Equal(84, layout.RowPitch);
        Assert.Equal(56, layout.RingDiameter);
    }

    [Fact]
    public void A_saved_top_rail_has_no_side_placement()
    {
        Assert.Null(RailGeometry.PlaceSide(
            WorkArea,
            new RailSettings { Edge = RailEdge.Top },
            5,
            1d,
            RailMode.Overlay));
    }

    [Fact]
    public void A_drag_moves_the_position_by_the_travelled_fraction()
    {
        Assert.Equal(50, RailGeometry.PositionFromDrag(50, 0, 704));
        Assert.Equal(75, RailGeometry.PositionFromDrag(50, 176, 704));
        Assert.Equal(25, RailGeometry.PositionFromDrag(50, -176, 704));
        Assert.Equal(100, RailGeometry.PositionFromDrag(50, 10_000, 704));
        Assert.Equal(0, RailGeometry.PositionFromDrag(50, -10_000, 704));
    }

    [Fact]
    public void A_drag_on_a_work_area_with_no_travel_leaves_the_position_alone()
    {
        Assert.Equal(50, RailGeometry.PositionFromDrag(50, 40, 0));
        Assert.Equal(50, RailGeometry.PositionFromDrag(50, 40, -12));
        Assert.Equal(50, RailGeometry.PositionFromDrag(50, double.NaN, 704));
    }

    [Fact]
    public void A_stored_position_outside_the_range_is_clamped_before_the_drag_is_added()
    {
        Assert.Equal(100, RailGeometry.PositionFromDrag(140, 0, 704));
        Assert.Equal(0, RailGeometry.PositionFromDrag(-20, 0, 704));
    }

    [Fact]
    public void A_half_percent_during_a_drag_rounds_away_from_zero()
    {
        // 0.5% of 704 is 3.52 DIPs. The saved position is whole percent, so 50.5 becomes 51
        // rather than 50: a drag that has moved has moved.
        Assert.Equal(51, RailGeometry.PositionFromDrag(50, 3.52, 704));
    }
}
