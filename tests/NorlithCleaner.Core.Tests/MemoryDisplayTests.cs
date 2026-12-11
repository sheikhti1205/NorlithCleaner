using System.Globalization;
using NorlithCleaner.Core.Memory;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class MemoryDisplayTests
{
    private static readonly CultureInfo Invariant = CultureInfo.InvariantCulture;

    [Theory]
    [InlineData(0UL, "0 B")]
    [InlineData(1UL, "1 B")]
    [InlineData(512UL, "512 B")]
    [InlineData(1023UL, "1023 B")]
    [InlineData(1024UL, "1 KB")]
    [InlineData(1536UL, "1.5 KB")]
    [InlineData(1048576UL, "1 MB")]
    [InlineData(1073741824UL, "1 GB")]
    [InlineData(17179869184UL, "16 GB")]
    public void FormatBytes_uses_the_units_windows_shows(ulong bytes, string expected)
    {
        Assert.Equal(expected, MemoryDisplay.FormatBytes(bytes, Invariant));
    }

    [Fact]
    public void FormatBytes_rounds_to_one_decimal()
    {
        // 31.8 GB expressed as a whole byte count.
        var bytes = (ulong)(31.8 * 1024 * 1024 * 1024);

        Assert.Equal("31.8 GB", MemoryDisplay.FormatBytes(bytes, Invariant));
    }

    [Fact]
    public void FormatBytes_honours_the_requested_culture()
    {
        var german = CultureInfo.GetCultureInfo("de-DE");

        Assert.Equal("1,5 KB", MemoryDisplay.FormatBytes(1536UL, german));
    }

    [Fact]
    public void PercentOf_returns_a_fraction_of_the_total()
    {
        Assert.Equal(25d, MemoryDisplay.PercentOf(8, 32));
        Assert.Equal(50d, MemoryDisplay.PercentOf(16, 32));
    }

    [Fact]
    public void PercentOf_returns_zero_when_there_is_no_total()
    {
        Assert.Equal(0d, MemoryDisplay.PercentOf(0, 0));
        Assert.Equal(0d, MemoryDisplay.PercentOf(1234, 0));
    }

    [Fact]
    public void PercentOf_clamps_at_one_hundred()
    {
        Assert.Equal(100d, MemoryDisplay.PercentOf(40, 20));
    }

    [Fact]
    public void PercentOf_keeps_fractional_precision()
    {
        Assert.Equal(33.3d, Math.Round(MemoryDisplay.PercentOf(1, 3), 1));
    }
}
