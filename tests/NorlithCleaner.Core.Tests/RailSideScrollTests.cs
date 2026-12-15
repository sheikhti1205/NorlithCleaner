using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailSideScrollTests
{
    /// <summary>The height of one compact row, in DIPs.</summary>
    private const double Pitch = 42;

    [Fact]
    public void A_viewport_settles_on_whole_rows_only()
    {
        // Between the first and second row, the second is nearer and wins.
        Assert.Equal(1, RailSideScroll.Settle(Pitch * 0.6, Pitch, 5, 3));

        // Past the halfway point the next row wins.
        Assert.Equal(2, RailSideScroll.Settle(Pitch * 1.6, Pitch, 5, 3));

        // Exactly halfway belongs to the row above, so a tie never skips a reading.
        Assert.Equal(1, RailSideScroll.Settle(Pitch * 1.5, Pitch, 5, 3));
    }

    [Fact]
    public void The_top_row_can_be_every_row_that_still_fills_the_viewport()
    {
        Assert.Equal(2, RailSideScroll.MaxStart(5, 3));
        Assert.Equal(0, RailSideScroll.Settle(0, Pitch, 5, 3));
        Assert.Equal(1, RailSideScroll.Settle(Pitch, Pitch, 5, 3));
        Assert.Equal(2, RailSideScroll.Settle(Pitch * 2, Pitch, 5, 3));
    }

    [Fact]
    public void An_offset_past_the_last_full_row_is_pulled_back_to_it()
    {
        // A battery that goes away at the end of a scrolled strip leaves four rows where
        // there were five: the third index no longer fills the viewport.
        Assert.Equal(1, RailSideScroll.Settle(Pitch * 2, Pitch, 4, 3));
    }

    [Fact]
    public void Paging_stops_at_both_ends_and_never_wraps()
    {
        Assert.Equal(2, RailSideScroll.Page(2, 1, 5, 3));
        Assert.Equal(0, RailSideScroll.Page(0, -1, 5, 3));
        Assert.Equal(1, RailSideScroll.Page(0, 1, 5, 3));
        Assert.Equal(2, RailSideScroll.Page(3, -1, 5, 2));
    }

    [Fact]
    public void A_viewport_of_one_reaches_every_reading()
    {
        Assert.Equal(4, RailSideScroll.MaxStart(5, 1));

        for (var index = 0; index <= 4; index++)
        {
            Assert.Equal(index, RailSideScroll.Settle(Pitch * index, Pitch, 5, 1));
        }
    }

    [Fact]
    public void A_viewport_of_two_ends_on_the_last_two_readings_with_no_blank_slot()
    {
        Assert.Equal(3, RailSideScroll.MaxStart(5, 2));
        Assert.Equal(2, RailSideScroll.ShownFrom(3, 5, 2));
    }

    [Fact]
    public void A_strip_that_shows_everything_has_nowhere_to_scroll()
    {
        Assert.Equal(0, RailSideScroll.MaxStart(1, 3));
        Assert.Equal(0, RailSideScroll.MaxStart(3, 3));
        Assert.Equal(0, RailSideScroll.Page(0, 1, 1, 3));

        // A short list fills part of the viewport; the rest is empty space, not a row.
        Assert.Equal(1, RailSideScroll.ShownFrom(0, 1, 3));
    }

    [Fact]
    public void An_empty_strip_reports_one_offset_and_no_rows()
    {
        Assert.Equal(0, RailSideScroll.MaxStart(0, 3));
        Assert.Equal(0, RailSideScroll.Settle(Pitch * 2, Pitch, 0, 3));
        Assert.Equal(0, RailSideScroll.ShownFrom(0, 0, 3));
        Assert.Equal(0d, RailSideScroll.Offset(4, Pitch, 0, 3));
    }

    [Fact]
    public void A_row_height_that_cannot_be_divided_by_does_not_throw()
    {
        Assert.InRange(RailSideScroll.Settle(50, 0, 5, 3), 0, 2);
        Assert.InRange(RailSideScroll.Settle(double.NaN, Pitch, 5, 3), 0, 2);
        Assert.Equal(0d, RailSideScroll.Offset(-3, double.NaN, 5, 3));
    }

    [Fact]
    public void Every_settled_row_round_trips_through_its_offset()
    {
        for (var index = 0; index <= RailSideScroll.MaxStart(5, 2); index++)
        {
            var offset = RailSideScroll.Offset(index, Pitch, 5, 2);

            Assert.Equal(index, RailSideScroll.Settle(offset, Pitch, 5, 2));
        }
    }
}
