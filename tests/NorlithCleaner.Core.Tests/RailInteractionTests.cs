using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailInteractionTests
{
    private static RailInteraction Collapsed() => new();

    [Fact]
    public void Entering_a_gauge_opens_the_rail_on_that_gauge()
    {
        var rail = Collapsed();

        rail.PointerEnteredGauge(2, gaugeCount: 5);

        Assert.Equal(RailSurface.Expanded, rail.Surface);
        Assert.Equal(2, rail.HoveredGauge);
    }

    [Fact]
    public void Leaving_a_gauge_for_its_card_keeps_it_open()
    {
        var rail = Collapsed();
        rail.PointerEnteredGauge(1, gaugeCount: 5);

        rail.PointerLeftGauge();
        rail.PointerEnteredCard();

        Assert.Equal(RailSurface.Expanded, rail.Surface);
        Assert.False(rail.ShouldCollapse);
    }

    [Fact]
    public void Leaving_the_card_asks_for_a_collapse()
    {
        var rail = Collapsed();
        rail.PointerEnteredGauge(1, gaugeCount: 5);
        rail.PointerEnteredCard();

        rail.PointerLeftCard();

        Assert.True(rail.ShouldCollapse);
    }

    [Fact]
    public void Crossing_the_gap_never_asks_for_a_collapse_mid_crossing()
    {
        // The pointer leaves the gauge one message before it enters the card. Reading
        // ShouldCollapse between the two would close the card under the pointer.
        var rail = Collapsed();
        rail.PointerEnteredGauge(0, gaugeCount: 4);

        rail.PointerLeftGauge();

        Assert.True(rail.ShouldCollapse);
        Assert.Equal(RailSurface.Expanded, rail.Surface);
        Assert.Equal(0, rail.HoveredGauge);
    }

    [Fact]
    public void The_chevron_opens_the_sheet()
    {
        var rail = Collapsed();

        rail.ChevronClicked();

        Assert.Equal(RailSurface.Sheet, rail.Surface);
    }

    [Fact]
    public void Dismissing_the_sheet_returns_to_the_card_that_was_open()
    {
        var rail = Collapsed();
        rail.PointerEnteredGauge(3, gaugeCount: 5);
        rail.ChevronClicked();

        rail.Dismissed();

        Assert.Equal(RailSurface.Expanded, rail.Surface);
        Assert.Equal(3, rail.HoveredGauge);
    }

    [Fact]
    public void Dismissing_the_sheet_with_nothing_under_it_collapses()
    {
        var rail = Collapsed();
        rail.ChevronClicked();

        rail.Dismissed();

        Assert.Equal(RailSurface.Collapsed, rail.Surface);
    }

    [Fact]
    public void A_gauge_beyond_the_end_is_ignored()
    {
        var rail = Collapsed();

        rail.PointerEnteredGauge(7, gaugeCount: 5);

        Assert.Equal(RailSurface.Collapsed, rail.Surface);
        Assert.Null(rail.HoveredGauge);
    }

    [Fact]
    public void A_negative_gauge_is_ignored()
    {
        var rail = Collapsed();

        rail.PointerEnteredGauge(-1, gaugeCount: 5);

        Assert.Equal(RailSurface.Collapsed, rail.Surface);
        Assert.Null(rail.HoveredGauge);
    }

    [Fact]
    public void A_gauge_never_closes_a_sheet_that_is_open()
    {
        var rail = Collapsed();
        rail.ChevronClicked();

        rail.PointerEnteredGauge(1, gaugeCount: 5);

        Assert.Equal(RailSurface.Sheet, rail.Surface);
    }

    [Fact]
    public void Collapsing_forgets_the_card()
    {
        var rail = Collapsed();
        rail.PointerEnteredGauge(2, gaugeCount: 5);

        rail.Collapse();

        Assert.Equal(RailSurface.Collapsed, rail.Surface);
        Assert.Null(rail.HoveredGauge);
        Assert.False(rail.ShouldCollapse);
    }
}
