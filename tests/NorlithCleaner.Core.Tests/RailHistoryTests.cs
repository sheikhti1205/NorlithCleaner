using NorlithCleaner.Core.Memory;
using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailHistoryTests
{
    private static readonly DateTimeOffset At = new(2026, 12, 14, 12, 0, 0, TimeSpan.Zero);

    [Fact]
    public void HistoryRetainsZeroAndBreaksAcrossMissingData()
    {
        var history = new RailHistory();

        for (var second = 0; second <= 65; second++)
        {
            if (second == 20)
            {
                history.Add(Sample(At.AddSeconds(second), cpu: null));
                continue;
            }

            history.Add(Sample(At.AddSeconds(second), cpu: second == 5 ? 0 : 40));
        }

        // A late delivery from inside the window must not revive a retired bucket or a value.
        history.Add(Sample(At.AddSeconds(50), cpu: 99));

        var now = At.AddSeconds(65);
        var series = history.GetSeries(RailItem.Cpu, now);

        Assert.Equal(61, series.Count);
        Assert.Equal(At.AddSeconds(5), series[0].Timestamp);
        Assert.Equal<double?>(0, series[0].Percent);

        // The missing sample at 20 seconds remains a null point and breaks the next join.
        var missing = series.Single(point => point.Timestamp == At.AddSeconds(20));
        Assert.Null(missing.Percent);

        var afterMissing = series.Single(point => point.Timestamp == At.AddSeconds(21));
        Assert.True(afterMissing.BreakBefore);

        // The late t=50 delivery was rejected.
        var late = series.Single(point => point.Timestamp == At.AddSeconds(50));
        Assert.Equal<double?>(40, late.Percent);

        Assert.Equal(61, history.Count);
        Assert.DoesNotContain(series, point => point.Timestamp < At.AddSeconds(5));
    }

    [Fact]
    public void Idle_two_second_cadence_stays_connected()
    {
        var history = new RailHistory();

        for (var second = 0; second <= 10; second += 2)
        {
            history.Add(Sample(At.AddSeconds(second), cpu: 10 + second));
        }

        var series = history.GetSeries(RailItem.Cpu, At.AddSeconds(10));

        Assert.Equal(6, series.Count);
        Assert.False(series[0].BreakBefore);

        foreach (var point in series.Skip(1))
        {
            Assert.False(point.BreakBefore);
        }
    }

    [Fact]
    public void A_newer_sample_in_the_same_second_supersedes_the_bucket()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddMilliseconds(100), cpu: 10));
        history.Add(Sample(At.AddMilliseconds(900), cpu: 70));

        var series = history.GetSeries(RailItem.Cpu, At.AddSeconds(1));

        var point = Assert.Single(series);
        Assert.Equal(At.AddMilliseconds(900), point.Timestamp);
        Assert.Equal<double?>(70, point.Percent);
        Assert.Equal(1, history.Count);
    }

    [Fact]
    public void An_out_of_order_sample_is_ignored_whole()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(10), cpu: 30));
        history.Add(Sample(At.AddSeconds(9), cpu: 90));

        var series = history.GetSeries(RailItem.Cpu, At.AddSeconds(10));

        var point = Assert.Single(series);
        Assert.Equal(At.AddSeconds(10), point.Timestamp);
        Assert.Equal<double?>(30, point.Percent);
    }

    [Fact]
    public void A_gap_over_four_seconds_breaks_the_line_but_four_does_not()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(0), cpu: 10));
        history.Add(Sample(At.AddSeconds(4), cpu: 20));
        history.Add(Sample(At.AddSeconds(10), cpu: 30));

        var series = history.GetSeries(RailItem.Cpu, At.AddSeconds(10));

        Assert.Equal(3, series.Count);
        Assert.False(series[1].BreakBefore);
        Assert.True(series[2].BreakBefore);
    }

    [Fact]
    public void Pause_and_resume_and_repeated_suspends_each_mark_a_break()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(0), cpu: 10));
        history.MarkBreak();
        history.Add(Sample(At.AddSeconds(1), cpu: 20));
        history.MarkBreak();
        history.MarkBreak();
        history.Add(Sample(At.AddSeconds(2), cpu: 30));

        var series = history.GetSeries(RailItem.Cpu, At.AddSeconds(2));

        Assert.Equal(3, series.Count);
        Assert.False(series[0].BreakBefore);
        Assert.True(series[1].BreakBefore);
        Assert.True(series[2].BreakBefore);
    }

    [Fact]
    public void A_backward_wall_clock_observation_clears_and_restarts_the_history()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(100), cpu: 40, sequence: 7));
        Assert.False(history.ObserveWallClock(At.AddSeconds(100), captureWatermark: 7));
        Assert.False(history.ObserveWallClock(At.AddSeconds(99), captureWatermark: 7));
        Assert.Equal(1, history.Count);

        Assert.True(history.ObserveWallClock(At.AddSeconds(90), captureWatermark: 7));
        Assert.Equal(0, history.Count);
        Assert.Empty(history.GetSeries(RailItem.Cpu, At.AddSeconds(90)));

        // A sample published on the old timeline before the step and delivered after it must
        // not become the first point of the new line, and must not block the current sample.
        history.Add(Sample(At.AddSeconds(99), cpu: 90, sequence: 7));
        Assert.Equal(0, history.Count);

        // A sample older than the reset is not the next current sample either.
        history.Add(Sample(At.AddSeconds(89), cpu: 80, sequence: 7));
        Assert.Equal(0, history.Count);

        Assert.False(history.ObserveWallClock(At.AddSeconds(91), captureWatermark: 7));
        history.Add(Sample(At.AddSeconds(91), cpu: 15, sequence: 8));
        var restarted = history.GetSeries(RailItem.Cpu, At.AddSeconds(91));

        var point = Assert.Single(restarted);
        Assert.Equal(At.AddSeconds(91), point.Timestamp);
        Assert.Equal<double?>(15, point.Percent);
    }

    [Fact]
    public void A_delayed_pre_reset_sample_does_not_enter_the_new_timeline_in_overlapping_time()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(100), cpu: 40, sequence: 7));
        Assert.False(history.ObserveWallClock(At.AddSeconds(100), captureWatermark: 7));
        Assert.True(history.ObserveWallClock(At.AddSeconds(80), captureWatermark: 7));
        Assert.Equal(0, history.Count);

        // The new clock has moved on past the stale sample's timestamp, so it is neither
        // ahead of the wall clock nor before the reset floor. Only its capture timeline
        // shows that it predates the reset.
        Assert.False(history.ObserveWallClock(At.AddSeconds(100), captureWatermark: 7));
        history.Add(Sample(At.AddSeconds(100), cpu: 90, sequence: 7));
        Assert.Equal(0, history.Count);

        // A post-reset capture, even for the same second, starts the new series.
        history.Add(Sample(At.AddSeconds(100), cpu: 15, sequence: 8));
        var point = Assert.Single(history.GetSeries(RailItem.Cpu, At.AddSeconds(100)));
        Assert.Equal<double?>(15, point.Percent);
    }

    [Fact]
    public void An_older_capture_sequence_in_the_same_timeline_is_ignored()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddMilliseconds(900), cpu: 70, sequence: 5));
        history.Add(Sample(At.AddMilliseconds(950), cpu: 20, sequence: 4));

        var point = Assert.Single(history.GetSeries(RailItem.Cpu, At.AddSeconds(1)));
        Assert.Equal<double?>(70, point.Percent);
        Assert.Equal(At.AddMilliseconds(900), point.Timestamp);
    }

    [Fact]
    public void Clear_discards_every_point_and_accepts_a_new_timeline()
    {
        var history = new RailHistory();

        history.Add(Sample(At.AddSeconds(5), cpu: 40));
        history.MarkBreak();
        history.Clear();

        Assert.Equal(0, history.Count);
        Assert.Empty(history.GetSeries(RailItem.Cpu, At.AddSeconds(5)));

        history.Add(Sample(At.AddSeconds(1), cpu: 20));
        var point = Assert.Single(history.GetSeries(RailItem.Cpu, At.AddSeconds(5)));
        Assert.Equal<double?>(20, point.Percent);
        Assert.False(point.BreakBefore);
    }

    [Fact]
    public void Each_reading_uses_the_same_normalised_value_as_the_rail()
    {
        var history = new RailHistory();
        var sample = new RailSample(
            new CpuSample(MetricReading.Of(37), [], At),
            new GpuSample(MetricReading.Of(12), [], null, null, At),
            MemoryAt(At, total: 16UL << 30, available: 4UL << 30),
            new DiskSample(MetricReading.Of(8), null, null, [], At),
            new BatterySample(Present: true, Percent: 64, Charging: false, Remaining: null),
            null,
            At);

        history.Add(sample);

        Assert.Equal<double?>(37, Assert.Single(history.GetSeries(RailItem.Cpu, At)).Percent);
        Assert.Equal<double?>(12, Assert.Single(history.GetSeries(RailItem.Gpu, At)).Percent);
        Assert.Equal<double?>(75, Assert.Single(history.GetSeries(RailItem.Memory, At)).Percent);
        Assert.Equal<double?>(8, Assert.Single(history.GetSeries(RailItem.Disk, At)).Percent);
        Assert.Equal<double?>(64, Assert.Single(history.GetSeries(RailItem.Battery, At)).Percent);
    }

    [Fact]
    public void A_machine_without_a_battery_stores_a_missing_reading_not_zero()
    {
        var history = new RailHistory();

        history.Add(Sample(At, battery: null));

        var point = Assert.Single(history.GetSeries(RailItem.Battery, At));
        Assert.Null(point.Percent);
    }

    [Fact]
    public void The_returned_snapshot_does_not_change_after_later_samples()
    {
        var history = new RailHistory();

        history.Add(Sample(At, cpu: 10));
        var snapshot = history.GetSeries(RailItem.Cpu, At);

        history.Add(Sample(At.AddSeconds(1), cpu: 20));

        var only = Assert.Single(snapshot);
        Assert.Equal<double?>(10, only.Percent);
    }

    private static RailSample Sample(
        DateTimeOffset at,
        double? cpu = 25,
        double? gpu = 10,
        double? memory = 50,
        double? disk = 5,
        int? battery = 80,
        long sequence = 0) => new(
            new CpuSample(Reading(cpu), [], at),
            new GpuSample(Reading(gpu), [], null, null, at),
            memory is { } used
                ? MemoryAt(at, total: 1000, available: (ulong)(1000 - Math.Round(used * 10)))
                : MemoryAt(at, total: 0, available: 0),
            new DiskSample(Reading(disk), null, null, [], at),
            new BatterySample(
                Present: battery.HasValue,
                Percent: battery,
                Charging: false,
                Remaining: null),
            null,
            at,
            sequence);

    private static MetricReading Reading(double? percent) => percent is { } value
        ? MetricReading.Of(value)
        : MetricReading.Unavailable("the counter could not be read");

    private static MemorySnapshot MemoryAt(DateTimeOffset at, ulong total, ulong available)
    {
        var used = total > available ? total - available : 0UL;

        return new MemorySnapshot
        {
            TotalPhysicalBytes = total,
            AvailablePhysicalBytes = available,
            CommitLimitBytes = total,
            CommitChargeBytes = used,
            CapturedAt = at,
        };
    }
}
