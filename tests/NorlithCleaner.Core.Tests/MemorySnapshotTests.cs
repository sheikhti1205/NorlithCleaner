using NorlithCleaner.Core.Memory;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class MemorySnapshotTests
{
    private static MemorySnapshot Create(ulong total, ulong available) => new()
    {
        TotalPhysicalBytes = total,
        AvailablePhysicalBytes = available,
        CommitLimitBytes = total * 2,
        CommitChargeBytes = total / 2,
        CapturedAt = DateTimeOffset.UnixEpoch,
    };

    [Fact]
    public void UsedPhysicalBytes_is_total_minus_available()
    {
        var snapshot = Create(32_000, 12_000);

        Assert.Equal(20_000UL, snapshot.UsedPhysicalBytes);
    }

    [Fact]
    public void UsedPhysicalBytes_never_underflows()
    {
        // Available should never exceed total, but a bad native sample must not wrap
        // around to an enormous number on screen.
        var snapshot = Create(12_000, 32_000);

        Assert.Equal(0UL, snapshot.UsedPhysicalBytes);
    }

    [Fact]
    public void An_idle_machine_reports_zero_used()
    {
        var snapshot = Create(16_000, 16_000);

        Assert.Equal(0UL, snapshot.UsedPhysicalBytes);
    }

    [Fact]
    public void Snapshots_with_identical_values_are_equal()
    {
        // Immutable records are compared by value when deciding whether the UI needs
        // to redraw, so equality has to work.
        Assert.Equal(Create(32_000, 12_000), Create(32_000, 12_000));
    }
}
