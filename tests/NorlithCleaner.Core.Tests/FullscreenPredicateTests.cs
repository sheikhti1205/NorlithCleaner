using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class FullscreenPredicateTests
{
    /// <summary>A 1920x1080 monitor at the primary origin.</summary>
    private static RailMonitorArea Monitor() => new("\\\\.\\DISPLAY1", 0, 0, 1920, 1080, 1.0);

    private static bool Covers(
        RailMonitorArea area,
        int left,
        int top,
        int right,
        int bottom,
        string? className = null) =>
        FullscreenPredicate.IsFullscreen(area, left, top, right, bottom, className);

    [Fact]
    public void A_window_on_the_whole_monitor_is_fullscreen() =>
        Assert.True(Covers(Monitor(), 0, 0, 1920, 1080));

    [Theory]
    [InlineData(-2)]
    [InlineData(-1)]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(2)]
    public void A_borderless_window_within_the_tolerance_on_every_side_is_fullscreen(int offset) =>
        Assert.True(Covers(Monitor(), offset, offset, 1920 + offset, 1080 + offset));

    [Theory]
    [InlineData(-3)]
    [InlineData(3)]
    public void A_window_beyond_the_tolerance_on_every_side_is_not_fullscreen(int offset) =>
        Assert.False(Covers(Monitor(), offset, offset, 1920 + offset, 1080 + offset));

    [Fact]
    public void One_edge_beyond_the_tolerance_is_enough_to_not_be_fullscreen() =>
        Assert.False(Covers(Monitor(), 0, 0, 1920, 1080 + FullscreenPredicate.TolerancePixels + 1));

    [Fact]
    public void A_window_covering_only_the_work_area_is_not_fullscreen() =>
        // A 40-pixel taskbar leaves a 1040-pixel work area on this monitor.
        Assert.False(Covers(Monitor(), 0, 0, 1920, 1040));

    [Fact]
    public void A_window_smaller_than_the_monitor_is_not_fullscreen() =>
        Assert.False(Covers(Monitor(), 0, 0, 960, 540));

    [Theory]
    [InlineData("Progman")]
    [InlineData("WorkerW")]
    [InlineData("Shell_TrayWnd")]
    [InlineData("Windows.UI.Core.CoreWindow")]
    [InlineData("progman")]
    [InlineData("WORKERw")]
    [InlineData("shell_traywnd")]
    public void The_shell_is_never_fullscreen_even_when_it_covers_the_monitor(string className) =>
        Assert.False(Covers(Monitor(), 0, 0, 1920, 1080, className));

    [Fact]
    public void A_null_class_name_does_not_by_itself_make_a_full_window_not_fullscreen() =>
        Assert.True(Covers(Monitor(), 0, 0, 1920, 1080, className: null));

    [Fact]
    public void An_empty_class_name_does_not_by_itself_make_a_full_window_not_fullscreen() =>
        Assert.True(Covers(Monitor(), 0, 0, 1920, 1080, className: string.Empty));

    [Fact]
    public void An_ordinary_window_class_does_not_block_fullscreen() =>
        Assert.True(Covers(Monitor(), 0, 0, 1920, 1080, "Notepad"));

    [Fact]
    public void A_window_on_a_second_monitor_is_fullscreen_in_its_own_coordinates()
    {
        var second = new RailMonitorArea("\\\\.\\DISPLAY2", 1920, -540, 2560, 1440, 1.0);

        Assert.True(Covers(second, 1920, -540, 4480, 900, "Chrome_WidgetWin_1"));
    }

    [Fact]
    public void A_window_on_a_second_monitor_short_of_its_bottom_edge_is_not_fullscreen()
    {
        var second = new RailMonitorArea("\\\\.\\DISPLAY2", 1920, -540, 2560, 1440, 1.0);

        Assert.False(Covers(second, 1920, -540, 4480, 860, "Chrome_WidgetWin_1"));
    }

    [Fact]
    public void A_missing_area_is_not_fullscreen() =>
        Assert.False(FullscreenPredicate.IsFullscreen(null!, 0, 0, 1920, 1080, null));
}
