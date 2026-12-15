using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailDisplaySelectionTests
{
    private static readonly RailMonitorArea Primary =
        new(@"\\.\DISPLAY1", 0, 0, 1920, 1040, 1d);

    private static readonly RailMonitorArea Secondary =
        new(@"\\.\DISPLAY2", 1920, 0, 2560, 1400, 1d);

    [Fact]
    public void The_stored_display_is_chosen()
    {
        var index = RailDisplaySelection.SelectIndex(
            [Primary, Secondary],
            @"\\.\DISPLAY2");

        Assert.Equal(1, index);
    }

    [Fact]
    public void The_display_name_is_matched_ignoring_case()
    {
        var index = RailDisplaySelection.SelectIndex(
            [Primary, Secondary],
            @"\\.\display2");

        Assert.Equal(1, index);
    }

    [Fact]
    public void A_display_that_is_no_longer_connected_falls_back_to_the_primary()
    {
        var index = RailDisplaySelection.SelectIndex(
            [Primary, Secondary],
            @"\\.\DISPLAY9");

        Assert.Equal(0, index);
    }

    [Fact]
    public void No_stored_display_falls_back_to_the_primary()
    {
        var index = RailDisplaySelection.SelectIndex([Primary, Secondary], null);

        Assert.Equal(0, index);
    }

    [Fact]
    public void An_empty_list_returns_the_primary_index()
    {
        var index = RailDisplaySelection.SelectIndex([], @"\\.\DISPLAY1");

        Assert.Equal(0, index);
    }
}
