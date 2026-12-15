using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailItemTextTests
{
    [Fact]
    public void Every_reading_has_its_own_name()
    {
        var names = Enum.GetValues<RailItem>().Select(RailItemText.Name).ToList();

        Assert.Equal(names.Count, names.Distinct(StringComparer.Ordinal).Count());
        Assert.All(names, name => Assert.False(string.IsNullOrWhiteSpace(name)));
    }

    [Fact]
    public void The_processor_is_called_a_processor_everywhere()
    {
        Assert.Equal("Processor", RailItemText.Name(RailItem.Cpu));
        Assert.Equal("Graphics", RailItemText.Name(RailItem.Gpu));
        Assert.Equal("Memory", RailItemText.Name(RailItem.Memory));
        Assert.Equal("Disk", RailItemText.Name(RailItem.Disk));
        Assert.Equal("Battery", RailItemText.Name(RailItem.Battery));
    }

    [Fact]
    public void The_battery_is_the_only_reading_a_desktop_can_do_without()
    {
        foreach (var item in Enum.GetValues<RailItem>())
        {
            Assert.Equal(item != RailItem.Battery, RailCompactSettings.IsRequired(item));
        }
    }
}
