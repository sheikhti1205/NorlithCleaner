using NorlithCleaner.Core.Startup;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class WindowsVersionTests
{
    [Theory]
    [InlineData(19045, false)]
    [InlineData(21999, false)]
    [InlineData(22000, true)]
    [InlineData(22621, true)]
    [InlineData(26100, true)]
    public void Windows_11_is_the_floor(int build, bool supported) =>
        Assert.Equal(supported, WindowsVersion.IsSupported(build));
}
